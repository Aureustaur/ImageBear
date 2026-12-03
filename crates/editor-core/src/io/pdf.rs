//! Minimal dependency-free PDF 1.4 writer for a single flattened image page.
//!
//! The page is sized in PostScript points from the document's DPI, and the flattened artwork is
//! embedded as one baseline RGB JPEG (`DCTDecode`), composited over white so transparent areas
//! print as paper rather than as a hole in the page.

use std::io::Cursor;
use std::path::Path;

use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;

use super::write_file_atomic;
use crate::document::CanvasDoc;

/// JPEG quality used for the embedded page image. High enough to survive print without turning
/// a PDF export into a multi-megabyte file.
const PDF_JPEG_QUALITY: u8 = 95;

/// Fallback resolution when a document carries no usable DPI.
const DEFAULT_DPI: f32 = 72.0;

/// Encodes `doc` as a single-page PDF whose page is sized from `dpi`.
pub fn export_pdf_bytes(doc: &CanvasDoc, dpi: f32) -> Result<Vec<u8>, String> {
    let dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi
    } else {
        DEFAULT_DPI
    };

    let jpeg = encode_white_matted_jpeg(doc)?;
    let page_width = doc.width as f32 / dpi * 72.0;
    let page_height = doc.height as f32 / dpi * 72.0;
    let content = format!(
        "q\n{} 0 0 {} 0 0 cm\n/Im0 Do\nQ\n",
        format_points(page_width),
        format_points(page_height)
    );

    // Object ids: 1 catalog, 2 pages tree, 3 page, 4 content stream, 5 image XObject.
    let mut writer = PdfWriter::new();
    writer.begin_object(1);
    writer
        .bytes
        .extend_from_slice(b"<< /Type /Catalog /Pages 2 0 R >>\n");
    writer.end_object();

    writer.begin_object(2);
    writer
        .bytes
        .extend_from_slice(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>\n");
    writer.end_object();

    writer.begin_object(3);
    writer.bytes.extend_from_slice(
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] \
             /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>\n",
            format_points(page_width),
            format_points(page_height)
        )
        .as_bytes(),
    );
    writer.end_object();

    writer.begin_object(4);
    writer
        .bytes
        .extend_from_slice(format!("<< /Length {} >>\nstream\n", content.len()).as_bytes());
    writer.bytes.extend_from_slice(content.as_bytes());
    writer.bytes.extend_from_slice(b"endstream\n");
    writer.end_object();

    writer.begin_object(5);
    writer.bytes.extend_from_slice(
        format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} \
             /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\n\
             stream\n",
            doc.width,
            doc.height,
            jpeg.len()
        )
        .as_bytes(),
    );
    writer.bytes.extend_from_slice(&jpeg);
    writer.bytes.extend_from_slice(b"\nendstream\n");
    writer.end_object();

    let xref_offset = writer.bytes.len();
    writer.bytes.extend_from_slice(b"xref\n0 6\n");
    writer.bytes.extend_from_slice(b"0000000000 65535 f \n");
    for offset in &writer.offsets {
        writer
            .bytes
            .extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    writer.bytes.extend_from_slice(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
    );

    Ok(writer.bytes)
}

/// Encodes the document as a PDF and writes it through the crash-safe atomic writer.
pub fn save_pdf_file(doc: &CanvasDoc, path: &Path, dpi: f32) -> Result<(), String> {
    let bytes = export_pdf_bytes(doc, dpi)?;
    write_file_atomic(path, &bytes).map_err(|e| format!("failed to save PDF: {e}"))
}

/// Flattens the document over white and encodes it as a baseline JPEG.
fn encode_white_matted_jpeg(doc: &CanvasDoc) -> Result<Vec<u8>, String> {
    let rgba = doc.export_flattened_rgba8();
    let mut rgb = Vec::with_capacity(doc.width as usize * doc.height as usize * 3);
    for px in rgba.as_chunks::<4>().0 {
        let alpha = u32::from(px[3]);
        let inverse = 255 - alpha;
        for channel in &px[..3] {
            // Round-half-up alpha compositing over a white page.
            let value = (u32::from(*channel) * alpha + 255 * inverse + 127) / 255;
            rgb.push(value as u8);
        }
    }

    let mut out = Cursor::new(Vec::new());
    let mut encoder = JpegEncoder::new_with_quality(&mut out, PDF_JPEG_QUALITY);
    encoder
        .encode(&rgb, doc.width, doc.height, ExtendedColorType::Rgb8)
        .map_err(|e| format!("PDF image encode failed: {e}"))?;
    Ok(out.into_inner())
}

/// Formats a point measurement compactly while keeping enough precision for print sizes.
fn format_points(points: f32) -> String {
    let mut text = format!("{points:.4}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// Accumulates PDF objects and their byte offsets for the cross-reference table.
struct PdfWriter {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
}

impl PdfWriter {
    fn new() -> Self {
        Self {
            bytes: b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            offsets: Vec::new(),
        }
    }

    fn begin_object(&mut self, id: u32) {
        self.offsets.push(self.bytes.len());
        self.bytes
            .extend_from_slice(format!("{id} 0 obj\n").as_bytes());
    }

    fn end_object(&mut self) {
        self.bytes.extend_from_slice(b"endobj\n");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::color::ColorRgba8;

    static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn document(width: u32, height: u32, fill: Option<ColorRgba8>) -> CanvasDoc {
        CanvasDoc::new_blank("PdfTest", width, height, fill)
    }

    #[test]
    fn pdf_has_header_page_and_eof() {
        let doc = document(64, 48, Some(ColorRgba8::from_rgba(20, 60, 120, 255)));
        let bytes = export_pdf_bytes(&doc, 144.0).expect("encode pdf");

        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(bytes.ends_with(b"%%EOF\n"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Type /Page "), "missing page object");
        assert!(text.contains("/Filter /DCTDecode"));
        assert!(text.contains("/MediaBox [0 0 32 24]"), "{text}");
    }

    #[test]
    fn xref_offset_points_at_the_table() {
        let doc = document(8, 8, Some(ColorRgba8::WHITE));
        let bytes = export_pdf_bytes(&doc, 72.0).expect("encode pdf");
        let text = String::from_utf8_lossy(&bytes);
        let start = text.rfind("startxref\n").expect("startxref") + "startxref\n".len();
        let end = text[start..].find('\n').expect("startxref value");
        let offset: usize = text[start..start + end].parse().expect("numeric offset");
        assert!(bytes[offset..].starts_with(b"xref\n0 6\n"));
    }

    #[test]
    fn transparent_one_pixel_document_exports() {
        let doc = document(1, 1, None);
        let bytes = export_pdf_bytes(&doc, 0.0).expect("encode pdf");
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(String::from_utf8_lossy(&bytes).contains("/Type /Page "));
        assert!(String::from_utf8_lossy(&bytes).contains("/MediaBox [0 0 1 1]"));
    }

    #[test]
    fn writes_a_non_empty_file_that_parses_back() {
        let sequence = TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "photobear-pdf-test-{}-{sequence}.pdf",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);

        let doc = document(12, 10, Some(ColorRgba8::from_rgba(200, 30, 30, 255)));
        save_pdf_file(&doc, &path, 300.0).expect("save pdf");

        let read = fs::read(&path).expect("read written pdf");
        assert!(!read.is_empty());
        assert!(read.starts_with(b"%PDF-1.4"));
        assert!(read.ends_with(b"%%EOF\n"));
        assert!(String::from_utf8_lossy(&read).contains("/Subtype /Image"));

        let _ = fs::remove_file(&path);
        let mut backup = path.into_os_string();
        backup.push(".bak");
        let _ = fs::remove_file(backup);
    }
}
