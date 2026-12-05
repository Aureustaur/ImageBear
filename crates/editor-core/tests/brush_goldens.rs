//! Golden-image regression tests: every house brush paints the same stroke into the same small
//! document, and the pixels must match the checked-in images. A change to the stroke engine or to
//! a preset that alters what a brush lays down fails here instead of quietly changing every
//! painting.
//!
//! Regenerate deliberately with
//! `UPDATE_GOLDENS=1 cargo test -p imagebear-editor-core --test brush_goldens`.

use std::fs;
use std::path::{Path, PathBuf};

use editor_core::{
    BUILTIN_BRUSH_PRESETS, BrushSettings, CanvasDoc, ColorRgba8, StrokeMode, StrokeSession,
    decode_image_bytes_rgba, encode_png_rgba8,
};

const GOLDEN_W: u32 = 128;
const GOLDEN_H: u32 = 96;
/// Dark enough to read against the white page the goldens are painted on.
const INK: ColorRgba8 = ColorRgba8::from_rgba(28, 30, 46, 255);
/// Largest per-channel difference a golden tolerates, so another machine's rounding does not fail
/// the gate while a real change to a stroke still does.
const TOLERANCE: u8 = 2;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join("brushes")
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dashed = false;
    for ch in name.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            dashed = false;
        } else if !dashed && !out.is_empty() {
            out.push('-');
            dashed = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "brush".to_string()
    } else {
        out
    }
}

/// One stroke with a bend across a fixed page, so size, hardness, texture, roundness, spacing and
/// wet pickup all reach the image.
fn render(settings: BrushSettings) -> Vec<u8> {
    let mut doc = CanvasDoc::new_blank("Golden", GOLDEN_W, GOLDEN_H, Some(ColorRgba8::WHITE));
    if let Some(mut session) =
        StrokeSession::begin(&mut doc, (10.0, 66.0), StrokeMode::Brush(INK), settings)
    {
        session.continue_to(&mut doc, (40.0, 24.0));
        session.continue_to(&mut doc, (70.0, 66.0));
        session.continue_to(&mut doc, (GOLDEN_W as f32 - 10.0, 40.0));
        session.finish(&mut doc);
    }
    doc.export_flattened_rgba8()
}

/// Pixels differing by more than [`TOLERANCE`] on any channel, and the largest difference seen.
fn difference(expected: &[u8], actual: &[u8]) -> (usize, u8) {
    let mut mismatched = 0;
    let mut worst = 0;
    let (expected_px, _) = expected.as_chunks::<4>();
    let (actual_px, _) = actual.as_chunks::<4>();
    for (expected_px, actual_px) in expected_px.iter().zip(actual_px) {
        let delta = expected_px
            .iter()
            .zip(actual_px)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        worst = worst.max(delta);
        if delta > TOLERANCE {
            mismatched += 1;
        }
    }
    (mismatched, worst)
}

fn check(cases: &[(&str, BrushSettings)]) {
    let dir = golden_dir();
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    if update {
        fs::create_dir_all(&dir).expect("golden folder should be creatable");
    }

    let mut failures = Vec::new();
    for (name, settings) in cases {
        let rendered = render(*settings);
        assert!(
            rendered
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[0] != 255 || px[1] != 255 || px[2] != 255),
            "{name} painted nothing"
        );

        let path = dir.join(format!("{}.png", slug(name)));
        if update {
            let bytes = encode_png_rgba8(GOLDEN_W, GOLDEN_H, &rendered).expect("png encode");
            fs::write(&path, bytes).expect("golden should be writable");
            continue;
        }

        let bytes = fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "missing golden {}: {e}; regenerate with UPDATE_GOLDENS=1",
                path.display()
            )
        });
        let (w, h, expected) = decode_image_bytes_rgba(&bytes).expect("golden should decode");
        assert_eq!(
            (w, h),
            (GOLDEN_W, GOLDEN_H),
            "{} changed size",
            path.display()
        );

        let (mismatched, worst) = difference(&expected, &rendered);
        if mismatched > 0 {
            failures.push(format!(
                "{name} ({}): {mismatched} pixels differ, largest channel change {worst}",
                path.display()
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "brush goldens changed:\n{}\nIf the change is intended, regenerate with UPDATE_GOLDENS=1",
        failures.join("\n")
    );
}

#[test]
fn every_builtin_brush_matches_its_golden() {
    let cases: Vec<(&str, BrushSettings)> = BUILTIN_BRUSH_PRESETS
        .iter()
        .map(|preset| (preset.name, preset.settings))
        .collect();
    check(&cases);
}

#[test]
fn the_golden_folder_matches_the_brush_names() {
    // The update pass writes the folder while the other tests run, so it is not checked then.
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        return;
    }
    let mut expected: Vec<String> = BUILTIN_BRUSH_PRESETS
        .iter()
        .map(|preset| format!("{}.png", slug(preset.name)))
        .collect();
    expected.sort();

    let mut found: Vec<String> = fs::read_dir(golden_dir())
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".png"))
                .collect()
        })
        .unwrap_or_default();
    found.sort();

    assert_eq!(
        found, expected,
        "goldens should match the brushes one to one; regenerate with UPDATE_GOLDENS=1"
    );
}

#[test]
fn rendering_a_brush_twice_is_identical() {
    for preset in BUILTIN_BRUSH_PRESETS {
        assert_eq!(
            render(preset.settings),
            render(preset.settings),
            "{} should render deterministically",
            preset.name
        );
    }
}
