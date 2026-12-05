//! Multi-format exporter (PNG, JPEG, lossless WebP, TIFF, BMP, TGA, ICO, SVG, PSD, RPSD)
//! with live in-memory encoding for file-size estimation.

use std::io::Cursor;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, RgbaImage};

use super::write_file_atomic;
use crate::color::ColorRgba8;
use crate::document::{CanvasDoc, export_document_svg};
use crate::icc::attach_png_icc;
use crate::io::animation_io::{encode_animated_webp, encode_gif_frames};
use crate::io::psd::write_psd_bytes;
use crate::io::rpsd::write_rpsd_bytes;
use crate::transform::{ResampleFilter, resize_rgba8};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExportFormat {
    Png,
    Jpeg,
    WebP,
    Gif,
    Tiff,
    Bmp,
    Tga,
    Ico,
    Svg,
    Psd,
    Rpsd,
}

impl ExportFormat {
    pub const ALL: [Self; 11] = [
        Self::Png,
        Self::Jpeg,
        Self::WebP,
        Self::Gif,
        Self::Tiff,
        Self::Bmp,
        Self::Tga,
        Self::Ico,
        Self::Svg,
        Self::Psd,
        Self::Rpsd,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG (Lossless RGBA)",
            Self::Jpeg => "JPEG (Lossy RGB)",
            Self::WebP => "WebP (Static / Animated)",
            Self::Gif => "GIF (Static / Animated)",
            Self::Tiff => "TIFF (Lossless RGBA)",
            Self::Bmp => "BMP",
            Self::Tga => "TGA",
            Self::Ico => "ICO (<=256px Icon)",
            Self::Svg => "SVG (Vector & Text Layers)",
            Self::Psd => "PSD (Layered)",
            Self::Rpsd => "RPSD (Native Lossless)",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Gif => "gif",
            Self::Tiff => "tif",
            Self::Bmp => "bmp",
            Self::Tga => "tga",
            Self::Ico => "ico",
            Self::Svg => "svg",
            Self::Psd => "psd",
            Self::Rpsd => "rpsd",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub jpeg_quality: u8,
    pub jpeg_matte: ColorRgba8,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Png,
            jpeg_quality: 90,
            jpeg_matte: ColorRgba8::WHITE,
        }
    }
}

/// Encodes `doc` into an in-memory byte buffer for the requested `ExportOptions`.
pub fn encode_export_bytes(doc: &CanvasDoc, opts: ExportOptions) -> Result<Vec<u8>, String> {
    match opts.format {
        ExportFormat::Svg => Ok(export_document_svg(doc).into_bytes()),
        ExportFormat::Psd => write_psd_bytes(doc),
        ExportFormat::Rpsd => write_rpsd_bytes(doc),
        ExportFormat::Jpeg => {
            let rgba = doc.export_flattened_rgba8();
            let mut rgb = Vec::with_capacity(doc.width as usize * doc.height as usize * 3);
            let m = opts.jpeg_matte;
            for px in rgba.as_chunks::<4>().0 {
                let a = px[3] as f32 / 255.0;
                let inv = 1.0 - a;
                rgb.push(
                    (px[0] as f32 * a + m.r as f32 * inv)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
                rgb.push(
                    (px[1] as f32 * a + m.g as f32 * inv)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
                rgb.push(
                    (px[2] as f32 * a + m.b as f32 * inv)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
            }
            let mut out = Cursor::new(Vec::new());
            let mut enc = JpegEncoder::new_with_quality(&mut out, opts.jpeg_quality.clamp(1, 100));
            enc.encode(&rgb, doc.width, doc.height, image::ExtendedColorType::Rgb8)
                .map_err(|e| format!("JPEG encode failed: {e}"))?;
            Ok(out.into_inner())
        }
        ExportFormat::Ico => {
            let rgba = doc.export_flattened_rgba8();
            let (w, h, pixels) = if doc.width > 256 || doc.height > 256 {
                let scale = (256.0 / doc.width as f32).min(256.0 / doc.height as f32);
                let nw = ((doc.width as f32 * scale).round() as u32).clamp(1, 256);
                let nh = ((doc.height as f32 * scale).round() as u32).clamp(1, 256);
                let resized = resize_rgba8(
                    &rgba,
                    doc.width,
                    doc.height,
                    nw,
                    nh,
                    ResampleFilter::Lanczos3,
                )?;
                (nw, nh, resized)
            } else {
                (doc.width, doc.height, rgba)
            };
            let img = RgbaImage::from_raw(w, h, pixels)
                .ok_or_else(|| "failed to build ICO image".to_string())?;
            let mut out = Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(img)
                .write_to(&mut out, ImageFormat::Ico)
                .map_err(|e| format!("ICO encode failed: {e}"))?;
            Ok(out.into_inner())
        }
        ExportFormat::Gif => {
            let frames = doc.export_animation_frames_rgba8();
            let refs: Vec<(&[u8], u32)> = frames.iter().map(|(b, d)| (b.as_slice(), *d)).collect();
            let (bytes, _) = encode_gif_frames(
                &refs,
                doc.width,
                doc.height,
                256,
                88,
                true,
                None,
                doc.timeline.loop_mode,
            )?;
            Ok(bytes)
        }
        ExportFormat::WebP if doc.timeline.is_animated() => {
            let frames = doc.export_animation_frames_rgba8();
            let refs: Vec<(&[u8], u32)> = frames.iter().map(|(b, d)| (b.as_slice(), *d)).collect();
            encode_animated_webp(
                &refs,
                doc.width,
                doc.height,
                true,
                ColorRgba8::WHITE,
                doc.timeline.loop_mode,
            )
        }
        other => {
            let rgba = doc.export_flattened_rgba8();
            let img = RgbaImage::from_raw(doc.width, doc.height, rgba)
                .ok_or_else(|| "failed to build RGBA image".to_string())?;
            let fmt = match other {
                ExportFormat::Png => ImageFormat::Png,
                ExportFormat::WebP => ImageFormat::WebP,
                ExportFormat::Tiff => ImageFormat::Tiff,
                ExportFormat::Bmp => ImageFormat::Bmp,
                ExportFormat::Tga => ImageFormat::Tga,
                ExportFormat::Gif
                | ExportFormat::Jpeg
                | ExportFormat::Ico
                | ExportFormat::Svg
                | ExportFormat::Psd
                | ExportFormat::Rpsd => unreachable!(),
            };
            let mut out = Cursor::new(Vec::new());
            let dyn_img = if other == ExportFormat::Bmp {
                DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(img).to_rgb8())
            } else {
                DynamicImage::ImageRgba8(img)
            };
            dyn_img
                .write_to(&mut out, fmt)
                .map_err(|e| format!("export encode failed: {e}"))?;
            let bytes = out.into_inner();
            if other == ExportFormat::Png
                && let Some(profile) = doc.icc_profile()
            {
                return attach_png_icc(&bytes, profile)
                    .map_err(|e| format!("PNG ICC embed failed: {e}"));
            }
            Ok(bytes)
        }
    }
}

pub fn export_document_to_file(
    doc: &CanvasDoc,
    path: &Path,
    opts: ExportOptions,
) -> Result<(), String> {
    let bytes = encode_export_bytes(doc, opts)?;
    write_file_atomic(path, &bytes).map_err(|e| format!("failed to write export file: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_export_embeds_the_document_icc_profile() {
        let raw = crate::icc::tests::synthetic_profile("Export ICC");
        let profile = crate::icc::IccProfile::from_bytes(&raw).unwrap();
        let mut doc = CanvasDoc::new_blank("Icc", 8, 6, Some(ColorRgba8::WHITE));
        doc.set_icc_profile(Some(profile));
        let png = encode_export_bytes(
            &doc,
            ExportOptions {
                format: ExportFormat::Png,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(crate::icc::png_icc_profile(&png).unwrap(), raw);
        image::load_from_memory(&png).unwrap();
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    fn with_xmp_text_chunk(png: &[u8]) -> Vec<u8> {
        let iend = png.len() - 12;
        assert_eq!(&png[iend + 4..iend + 8], b"IEND");

        let data = b"XML:com.adobe.xmp\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"></x:xmpmeta>";
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"tEXt");
        chunk.extend_from_slice(data);
        let mut crc_input = Vec::from(&b"tEXt"[..]);
        crc_input.extend_from_slice(data);
        chunk.extend_from_slice(&crc32(&crc_input).to_be_bytes());

        let mut tagged = Vec::with_capacity(png.len() + chunk.len());
        tagged.extend_from_slice(&png[..iend]);
        tagged.extend_from_slice(&chunk);
        tagged.extend_from_slice(&png[iend..]);
        tagged
    }

    #[test]
    fn png_export_does_not_copy_xmp_metadata() {
        let clean = crate::document::encode_png_rgba8(1, 1, &[255, 0, 0, 255]).unwrap();
        let tagged = with_xmp_text_chunk(&clean);
        assert!(
            tagged
                .windows(b"XML:com.adobe.xmp".len())
                .any(|window| window == b"XML:com.adobe.xmp")
        );

        let decoded = image::load_from_memory(&tagged).unwrap().to_rgba8();
        let reencoded =
            crate::document::encode_png_rgba8(decoded.width(), decoded.height(), decoded.as_raw())
                .unwrap();
        assert!(
            !reencoded
                .windows(b"XML:com.adobe.xmp".len())
                .any(|window| window == b"XML:com.adobe.xmp")
        );
    }

    #[test]
    fn all_10_export_formats_encode_cleanly() {
        let doc = CanvasDoc::new_blank(
            "ExportAll",
            32,
            32,
            Some(ColorRgba8::from_rgba(80, 160, 220, 255)),
        );
        for &fmt in &ExportFormat::ALL {
            let bytes = encode_export_bytes(
                &doc,
                ExportOptions {
                    format: fmt,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("format {fmt:?} failed: {e}"));
            assert!(!bytes.is_empty(), "format {fmt:?} produced empty output");
        }
    }
}
