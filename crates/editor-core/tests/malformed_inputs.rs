//! Malformed file input must be rejected, never panic.
//!
//! Every case runs through `catch_unwind` so a panic is reported with the reader and case name
//! instead of aborting the whole test binary. The valid fixtures are produced at runtime by the
//! project's own writers, so the truncations below exercise the real format layout rather than
//! hand-maintained byte blobs.

use std::any::Any;
use std::fs;
use std::io::{Cursor, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use editor_core::{
    CanvasDoc, ColorRgba8, decode_image_bytes_rgba, encode_png_rgba8, open_svg_file,
    read_psd_bytes, read_rpsd_bytes, write_psd_bytes, write_rpsd_bytes,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A removable directory under the system temp folder, unique per test invocation.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let unique = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "imagebear-malformed-{}-{label}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create malformed-input test directory");
        Self { path }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path.join(name);
        fs::write(&path, bytes).expect("write malformed-input fixture");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "<non-string panic payload>".to_string())
}

/// Runs `read` and insists on a clean `Err`. A returned `Ok` or a panic both fail the test.
fn assert_rejected<T>(label: &str, read: impl FnOnce() -> Result<T, String>) {
    match catch_unwind(AssertUnwindSafe(read)) {
        Ok(Ok(_)) => panic!("{label}: malformed input was accepted"),
        Ok(Err(_)) => {}
        Err(payload) => panic!(
            "{label}: reader panicked instead of returning Err: {}",
            panic_text(payload.as_ref())
        ),
    }
}

fn sample_doc() -> CanvasDoc {
    let mut doc = CanvasDoc::new_blank(
        "MalformedInput",
        17,
        13,
        Some(ColorRgba8::from_rgba(40, 120, 200, 255)),
    );
    let paint = doc.add_raster_layer("Paint");
    doc.add_layer_mask(paint, true);
    doc
}

fn valid_psd() -> Vec<u8> {
    write_psd_bytes(&sample_doc()).expect("write valid PSD fixture")
}

fn valid_rpsd() -> Vec<u8> {
    write_rpsd_bytes(&sample_doc()).expect("write valid RPSD fixture")
}

fn valid_png() -> Vec<u8> {
    let doc = sample_doc();
    encode_png_rgba8(doc.width, doc.height, &doc.export_flattened_rgba8())
        .expect("write valid PNG fixture")
}

fn valid_svg() -> &'static str {
    r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
       <rect x="1" y="1" width="14" height="14" fill="#3366cc"/>
     </svg>"##
}

/// Deterministic zip archive builder for RPSD edge cases.
fn zip_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in entries {
            zip.start_file(*name, opts).expect("start zip entry");
            zip.write_all(bytes).expect("write zip entry");
        }
        zip.finish().expect("finish zip");
    }
    buf.into_inner()
}

/// Cut points that always include the small header offsets plus evenly spaced truncations.
fn truncation_lengths(len: usize) -> Vec<usize> {
    let mut out = vec![0, 1, 2, 3, 4, 7, 8, 15, 16, 25, 26, 27, 31, 32];
    for part in 1..=7 {
        out.push(len * part / 8);
    }
    out.retain(|&cut| cut < len);
    out.sort_unstable();
    out.dedup();
    out
}

fn be_u32(bytes: &[u8], at: usize) -> usize {
    u32::from_be_bytes(
        bytes[at..at + 4]
            .try_into()
            .expect("PSD length field is four bytes"),
    ) as usize
}

/// Locates the layer-count field and the end of the layer/mask section in a written PSD.
/// The layered reader consumes everything up to `layers_end` and deliberately ignores the
/// flattened composite that follows, so truncation coverage stops there.
fn psd_layout(bytes: &[u8]) -> (usize, usize) {
    let color_len = be_u32(bytes, 26);
    let after_color = 30 + color_len;
    let resources_len = be_u32(bytes, after_color);
    let after_resources = after_color + 4 + resources_len;
    let layers_len = be_u32(bytes, after_resources);
    let layers_start = after_resources + 4;
    let layers_end = layers_start + layers_len;
    let count_at = layers_start + 4; // section byte length, then the i16 layer count
    (count_at, layers_end)
}

fn fixed_junk() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("deadbeef", (0..64).map(|i| (i * 37 + 11) as u8).collect()),
        (
            "alternating",
            (0..256)
                .map(|i| if i % 2 == 0 { 0xAA } else { 0x55 })
                .collect(),
        ),
        (
            "ascii",
            b"this is definitely not a layered image document".to_vec(),
        ),
        ("psd-magic-zeros", {
            let mut bytes = b"8BPS".to_vec();
            bytes.extend_from_slice(&[0_u8; 64]);
            bytes
        }),
        ("zip-magic-zeros", {
            let mut bytes = b"PK\x03\x04".to_vec();
            bytes.extend_from_slice(&[0_u8; 64]);
            bytes
        }),
        ("png-magic-zeros", {
            let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
            bytes.extend_from_slice(&[0_u8; 64]);
            bytes
        }),
    ]
}

#[test]
fn runtime_fixtures_decode_successfully() {
    // Guards the malformed cases below: if a fixture stopped being valid, truncation tests would
    // pass for the wrong reason.
    read_psd_bytes(&valid_psd(), "valid.psd").expect("valid PSD is accepted");
    read_rpsd_bytes(&valid_rpsd()).expect("valid RPSD is accepted");
    decode_image_bytes_rgba(&valid_png()).expect("valid PNG is accepted");

    let dir = TempDir::new("valid-svg");
    let path = dir.write("valid.svg", valid_svg().as_bytes());
    open_svg_file(&path).expect("valid SVG is accepted");
}

#[test]
fn empty_inputs_are_rejected() {
    assert_rejected("PSD empty", || read_psd_bytes(b"", "empty.psd"));
    assert_rejected("RPSD empty", || read_rpsd_bytes(b""));
    assert_rejected("image empty", || decode_image_bytes_rgba(b""));

    let dir = TempDir::new("empty-svg");
    let path = dir.write("empty.svg", b"");
    assert_rejected("SVG empty", || open_svg_file(&path));
}

#[test]
fn fixed_junk_is_rejected_by_every_reader() {
    for (name, bytes) in fixed_junk() {
        assert_rejected(&format!("PSD junk {name}"), || {
            read_psd_bytes(&bytes, "junk.psd")
        });
        assert_rejected(&format!("RPSD junk {name}"), || read_rpsd_bytes(&bytes));
        assert_rejected(&format!("image junk {name}"), || {
            decode_image_bytes_rgba(&bytes)
        });

        let dir = TempDir::new(&format!("junk-svg-{name}"));
        let path = dir.write("junk.svg", &bytes);
        assert_rejected(&format!("SVG junk {name}"), || open_svg_file(&path));
    }
}

#[test]
fn truncated_psd_is_rejected() {
    let bytes = valid_psd();
    assert!(!bytes.is_empty());
    let (_, layers_end) = psd_layout(&bytes);
    assert!(layers_end < bytes.len(), "fixture has a composite section");
    let mut cuts = truncation_lengths(layers_end);
    cuts.retain(|&cut| cut + 8 <= layers_end);
    assert!(cuts.len() >= 8, "enough layer-section truncations");
    for cut in cuts {
        assert_rejected(
            &format!("PSD truncated to {cut}/{layers_end} layer-section bytes"),
            || read_psd_bytes(&bytes[..cut], "truncated.psd"),
        );
    }
}

#[test]
fn truncated_rpsd_is_rejected() {
    let bytes = valid_rpsd();
    assert!(!bytes.is_empty());
    for cut in truncation_lengths(bytes.len()) {
        assert_rejected(
            &format!("RPSD truncated to {cut}/{} bytes", bytes.len()),
            || read_rpsd_bytes(&bytes[..cut]),
        );
    }
}

#[test]
fn truncated_png_is_rejected() {
    let bytes = valid_png();
    assert!(!bytes.is_empty());
    for cut in truncation_lengths(bytes.len()) {
        assert_rejected(
            &format!("PNG truncated to {cut}/{} bytes", bytes.len()),
            || decode_image_bytes_rgba(&bytes[..cut]),
        );
    }
}

#[test]
fn rpsd_zip_without_manifest_is_rejected() {
    // A tiny archive carrying a highly compressible blob, but no `manifest.json`. This is the
    // shape of an RPSD someone stripped or built by hand; it must fail before touching the blob.
    let blob = vec![0_u8; 256 * 1024];
    let missing = zip_archive(&[("tiles/0_0.raw", &blob)]);
    assert_rejected("RPSD zip missing manifest", || read_rpsd_bytes(&missing));

    let empty = zip_archive(&[]);
    assert_rejected("RPSD empty zip", || read_rpsd_bytes(&empty));
}

fn rpsd_manifest_with_layer_id(layer_id: u64) -> Vec<u8> {
    format!(
        r#"{{
          "version": 3,
          "name": "Hostile",
          "width": 8,
          "height": 8,
          "dpi": 72.0,
          "linear_blending": false,
          "foreground": [0, 0, 0, 255],
          "background": [255, 255, 255, 255],
          "guides": [],
          "layers": [{{
            "id": {layer_id},
            "name": "Layer",
            "visible": true,
            "opacity": 1.0,
            "fill_opacity": 1.0,
            "blend_mode": 0,
            "lock_alpha": false,
            "clipping_mask": false,
            "mask": null,
            "mask_enabled": true,
            "kind": {{"Raster": {{"offset_x": 0, "offset_y": 0, "tiles": []}}}}
          }}]
        }}"#
    )
    .into_bytes()
}

#[test]
fn rpsd_layer_id_overflow_is_rejected() {
    // `deserialize_layers` advances the next id with `id + 1`; a hostile manifest must not be
    // able to overflow that arithmetic in debug builds.
    let manifest = rpsd_manifest_with_layer_id(u64::MAX);
    let archive = zip_archive(&[("manifest.json", &manifest)]);
    assert_rejected("RPSD layer id u64::MAX", || read_rpsd_bytes(&archive));
}

#[test]
fn rpsd_with_invalid_manifest_is_rejected() {
    let blob = vec![0_u8; 1024];
    for (label, manifest) in [
        ("empty JSON object", &b"{}"[..]),
        ("empty bytes", &b""[..]),
        ("truncated JSON", &b"{\"name\":\"x\""[..]),
        ("wrong JSON type", &b"[]"[..]),
        ("null JSON", &b"null"[..]),
    ] {
        let archive = zip_archive(&[("manifest.json", manifest), ("tiles/0_0.raw", &blob)]);
        assert_rejected(&format!("RPSD manifest {label}"), || {
            read_rpsd_bytes(&archive)
        });
    }
}

#[test]
fn malformed_svg_files_are_rejected() {
    let cases: &[(&str, &[u8])] = &[
        ("whitespace", b"   \n\t "),
        ("not xml", b"this is not svg"),
        (
            "truncated tag",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"",
        ),
        ("unclosed root", b"<svg><rect width=\"10\" height=\"10\">"),
        ("invalid utf8", &[0xff, 0xfe, 0x00, 0x3c, 0x73, 0x76, 0x67]),
        (
            "mismatched tags",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"10\" height=\"10\"></svg>",
        ),
    ];

    let dir = TempDir::new("bad-svg");
    for (label, bytes) in cases {
        let path = dir.write(&format!("{}.svg", label.replace(' ', "-")), bytes);
        assert_rejected(&format!("SVG {label}"), || open_svg_file(&path));
    }
}

#[test]
fn malformed_image_headers_are_rejected() {
    let cases: &[(&str, &[u8])] = &[
        ("png signature only", b"\x89PNG\r\n\x1a\n"),
        ("jpeg soi only", b"\xff\xd8\xff"),
        ("gif header only", b"GIF89a"),
        ("webp riff header only", b"RIFF\x20\x00\x00\x00WEBPVP8 "),
        ("png bad ihdr", {
            // Signature, IHDR length, IHDR tag, then deliberately invalid width/height data.
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\xff\xff\xff\xff\xff\xff\xff\xff\x08\x06\x00\x00\x00"
        }),
    ];

    for (label, bytes) in cases {
        assert_rejected(&format!("image {label}"), || decode_image_bytes_rgba(bytes));
    }
}

#[test]
fn malformed_psd_headers_are_rejected() {
    let cases: &[(&str, Vec<u8>)] = &[
        ("bad signature", b"8BPSX".to_vec()),
        ("unsupported version", {
            let mut bytes = b"8BPS".to_vec();
            bytes.extend_from_slice(&2_u16.to_be_bytes());
            bytes.extend_from_slice(&[0_u8; 20]);
            bytes
        }),
        ("unsupported depth", {
            let mut bytes = b"8BPS".to_vec();
            bytes.extend_from_slice(&1_u16.to_be_bytes());
            bytes.extend_from_slice(&[0_u8; 6]);
            bytes.extend_from_slice(&4_u16.to_be_bytes());
            bytes.extend_from_slice(&16_u32.to_be_bytes());
            bytes.extend_from_slice(&16_u32.to_be_bytes());
            bytes.extend_from_slice(&16_u16.to_be_bytes());
            bytes.extend_from_slice(&3_u16.to_be_bytes());
            bytes
        }),
        ("zero-length layer section", {
            let mut bytes = b"8BPS".to_vec();
            bytes.extend_from_slice(&1_u16.to_be_bytes());
            bytes.extend_from_slice(&[0_u8; 6]);
            bytes.extend_from_slice(&4_u16.to_be_bytes());
            bytes.extend_from_slice(&16_u32.to_be_bytes());
            bytes.extend_from_slice(&16_u32.to_be_bytes());
            bytes.extend_from_slice(&8_u16.to_be_bytes());
            bytes.extend_from_slice(&3_u16.to_be_bytes());
            bytes.extend_from_slice(&0_u32.to_be_bytes()); // color mode data
            bytes.extend_from_slice(&0_u32.to_be_bytes()); // image resources
            bytes
        }),
    ];

    for (label, bytes) in cases {
        assert_rejected(&format!("PSD header {label}"), || {
            read_psd_bytes(bytes, "header.psd")
        });
    }
}

#[test]
fn corrupt_psd_layer_count_is_rejected_without_panic() {
    // Claim thousands of layer records in a file that has two. The reader must report EOF while
    // reading the first missing record rather than indexing past the buffer.
    let mut bytes = valid_psd();
    let (count_at, _) = psd_layout(&bytes);
    bytes[count_at..count_at + 2].copy_from_slice(&i16::MAX.to_be_bytes());
    assert_rejected("PSD corrupt layer count", || {
        read_psd_bytes(&bytes, "corrupt.psd")
    });
}
