//! Golden-image regression tests: every house brush paints the same stroke into the same document,
//! and the pixels must match the checked-in images. A change to the stroke engine or to a preset
//! that alters what a brush lays down fails here instead of quietly changing every painting.
//!
//! Three sets are kept. `brushes/` paints every brush into 128x96, which is quick and catches most
//! engine changes. `brushes/scaled/` gives each brush a page sized from its own diameter, so the
//! brush covers the same fraction of the page whatever its width: a 46 px brush is judged on a
//! 460 px page rather than filling a fifth of a 128 px one, where its hairs cross the stroke at a
//! steep angle and the golden flatters or slanders it depending on size. That page is capped, which
//! only matters for a brush wider than a tenth of [`MAX_PAGE_W`]; see [`scaled_page`].
//! `brushes/document/` paints every brush at its shipped diameter on one fixed 1600x1200 page, so a
//! full-width fur brush and a hair-thin liner appear at the size they would on a real canvas: the
//! scaled set can say a brush is intact, but only this one can say it reads.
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
/// Page width in brush diameters for the scaled set.
///
/// This is a judging ratio, not a document ratio. What a golden has to show is whatever is measured
/// in brush diameters: a hair's width in pixels, the two-diameter tail stamped past the lift, the
/// length of a strand. Any ratio makes those the same relative size for every brush; the number
/// only decides how much page each image spends. Ten diameters is the smallest page the bend and
/// that tail both fit in, so it is what the set pays for.
///
/// A realistic canvas ratio is thirty to forty diameters, a 40 px brush on a 1600 px page, and it
/// would cost nine to sixteen times the pixels for a page the brush has already been judged on:
/// more stroke, not more information about the brush. It would also fight the cap below, turning
/// every wide preset into a page at the limit. This set answers "does the brush still look like
/// this?"; how it reads on a document belongs to [`DOCUMENT_W`] and its own set.
const PAGE_DIAMETERS_ACROSS: f32 = 10.0;
/// Widest page the scaled set paints on, so a preset with an enormous diameter cannot add a
/// multi-megabyte golden.
const MAX_PAGE_W: f32 = 1024.0;
/// The one page the document set paints every brush on, at whatever diameter it ships with.
///
/// 1600 px is a page a painter actually works on, and it is thirty-five diameters for a 46 px brush
/// and twenty-five for the widest preset, so every brush meets the canvas at document scale. The
/// page does not depend on the brush: that is the point of the set, and it is why the same bend
/// covers a different fraction of it for each brush.
const DOCUMENT_W: u32 = 1600;
const DOCUMENT_H: u32 = 1200;

/// One rendered golden: the page it was painted on and its RGBA pixels.
type Painting = (u32, u32, Vec<u8>);

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join("brushes")
}

/// The set that judges each brush at a fixed brush-to-page ratio.
fn scaled_golden_dir() -> PathBuf {
    golden_dir().join("scaled")
}

/// The set that paints each brush at its shipped diameter on one document-sized page.
fn document_golden_dir() -> PathBuf {
    golden_dir().join("document")
}

/// The `.png` names in a golden folder, whatever order the filesystem lists them.
fn golden_names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".png"))
                .collect()
        })
        .unwrap_or_default()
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

/// One stroke with a bend across the fixed page, so size, hardness, texture, roundness, spacing and
/// wet pickup all reach the image.
fn render(settings: BrushSettings) -> Painting {
    let mut doc = CanvasDoc::new_blank("Golden", GOLDEN_W, GOLDEN_H, Some(ColorRgba8::WHITE));
    if let Some(mut session) =
        StrokeSession::begin(&mut doc, (10.0, 66.0), StrokeMode::Brush(INK), settings)
    {
        session.continue_to(&mut doc, (40.0, 24.0));
        session.continue_to(&mut doc, (70.0, 66.0));
        session.continue_to(&mut doc, (GOLDEN_W as f32 - 10.0, 40.0));
        session.finish(&mut doc);
    }
    (GOLDEN_W, GOLDEN_H, doc.export_flattened_rgba8())
}

/// The page the scaled set paints a brush on: ten diameters wide, three quarters as tall.
///
/// Ten is a judging ratio rather than a document one; [`PAGE_DIAMETERS_ACROSS`] explains why it is
/// not thirty.
///
/// The page is capped at [`MAX_PAGE_W`] square-ish, so the fixed brush-to-page ratio holds exactly
/// for every brush up to a diameter of `MAX_PAGE_W / PAGE_DIAMETERS_ACROSS` (102 px today). Past that
/// the page stops growing while the brush does not: the brush covers more than a tenth of the page
/// and its golden becomes a closer view rather than a same-scale one. The cap keeps the set's size
/// bounded, which is the trade here, and no current preset comes near it: the widest is 76 px and
/// gets its full 760x570 page.
fn scaled_page(settings: BrushSettings) -> (u32, u32) {
    let width = (settings.diameter * PAGE_DIAMETERS_ACROSS).clamp(64.0, MAX_PAGE_W);
    let height = (width * 0.75).max(48.0);
    (width.round() as u32, height.round() as u32)
}

/// The bend the ratio and document sets share, laid out as fractions of whatever page it gets, so
/// the two sets differ only in page size and never in where the stroke goes.
fn bend(w: f32, h: f32) -> [(f32, f32); 4] {
    [
        (w * 0.08, h * 0.69),
        (w * 0.31, h * 0.25),
        (w * 0.55, h * 0.69),
        (w * 0.92, h * 0.42),
    ]
}

/// Paints the shared bend on a page of the given size.
fn paint_bend(w: u32, h: u32, settings: BrushSettings) -> Painting {
    let mut doc = CanvasDoc::new_blank("Golden", w, h, Some(ColorRgba8::WHITE));
    let points = bend(w as f32, h as f32);
    if let Some(mut session) =
        StrokeSession::begin(&mut doc, points[0], StrokeMode::Brush(INK), settings)
    {
        for point in &points[1..] {
            session.continue_to(&mut doc, *point);
        }
        session.finish(&mut doc);
    }
    (w, h, doc.export_flattened_rgba8())
}

/// The same bend as the fixed page, laid out as fractions of the page the ratio gives.
fn render_scaled(settings: BrushSettings) -> Painting {
    let (w, h) = scaled_page(settings);
    paint_bend(w, h, settings)
}

/// The same bend at the brush's shipped diameter on the fixed document page.
fn render_document(settings: BrushSettings) -> Painting {
    paint_bend(DOCUMENT_W, DOCUMENT_H, settings)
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

/// Compares every house brush against its golden in `dir`, painting it with `paint` and checking
/// the stored image is the page that painter reports.
fn check(dir: PathBuf, paint: fn(BrushSettings) -> Painting) {
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    if update {
        fs::create_dir_all(&dir).expect("golden folder should be creatable");
    }

    let mut failures = Vec::new();
    for preset in BUILTIN_BRUSH_PRESETS {
        let name = preset.name;
        let (w, h, rendered) = paint(preset.settings);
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
            let bytes = encode_png_rgba8(w, h, &rendered).expect("png encode");
            fs::write(&path, bytes).expect("golden should be writable");
            continue;
        }

        let bytes = fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "missing golden {}: {e}; regenerate with UPDATE_GOLDENS=1",
                path.display()
            )
        });
        let (found_w, found_h, expected) =
            decode_image_bytes_rgba(&bytes).expect("golden should decode");
        assert_eq!(
            (found_w, found_h),
            (w, h),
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
    check(golden_dir(), render);
}

#[test]
fn the_scaled_page_is_capped() {
    let page = |diameter: f32| {
        scaled_page(BrushSettings {
            diameter,
            ..BrushSettings::DEFAULT_INIT
        })
    };
    assert_eq!(page(46.0), (460, 345));
    assert_eq!(page(200.0), (1024, 768));
    assert_eq!(page(4.0), (64, 48));
}

#[test]
fn every_builtin_brush_matches_its_scaled_golden() {
    check(scaled_golden_dir(), render_scaled);
}

#[test]
fn every_builtin_brush_matches_its_document_golden() {
    check(document_golden_dir(), render_document);
}

/// The scaled page only holds its ten-diameter ratio below the cap, so a preset wider than that
/// silently becomes a closer view instead of a same-scale one. Fail here instead, where the reason
/// is obvious, rather than puzzling over a golden that looks zoomed in.
#[test]
fn no_preset_is_wider_than_the_scaled_page_can_hold() {
    let widest = MAX_PAGE_W / PAGE_DIAMETERS_ACROSS;
    for preset in BUILTIN_BRUSH_PRESETS {
        assert!(
            preset.settings.diameter <= widest,
            "{} is {} px, past the {widest} px the scaled set can judge at {PAGE_DIAMETERS_ACROSS} \
             diameters across; raise MAX_PAGE_W with it",
            preset.name,
            preset.settings.diameter
        );
    }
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

    for dir in [golden_dir(), scaled_golden_dir(), document_golden_dir()] {
        let mut found = golden_names(&dir);
        found.sort();
        assert_eq!(
            found,
            expected,
            "goldens in {} should match the brushes one to one; regenerate with UPDATE_GOLDENS=1",
            dir.display()
        );
    }
}

/// Determinism is a property of the stroke engine, not of the page, so this paints the cheapest set
/// twice. The other two sets are compared against their goldens on every run, which catches anything
/// that varies between runs; re-rendering them here only repeated that work at 1600x1200, and cost
/// more than every golden comparison put together.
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
