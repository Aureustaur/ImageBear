//! How much ink each fur preset lays down on a document page.
//!
//! The goldens answer "did this brush change?"; they cannot answer "did it get heavier?", and
//! `UPDATE_GOLDENS=1` accepts whatever the engine now paints. That is how the Bristle falloff bug
//! doubled every fur preset's weight without a test noticing: the images were regenerated as a
//! matter of course. This test holds the weight itself as a number, so a change to the stroke
//! engine or to a preset has to move it deliberately and say so here.
//!
//! There is no environment variable that rewrites these constants. To move one, edit it, and put
//! the reason in the commit that does: a brush that got heavier by accident and a brush that was
//! retuned on purpose look identical in a diff otherwise.

use editor_core::{
    BUILTIN_BRUSH_PRESETS, BrushSettings, BrushTipShape, CanvasDoc, ColorRgba8, StrokeMode,
    StrokeSession,
};

/// The page the weight is judged on: the same one the document goldens use, so the number matches
/// what a painter sees at a full canvas rather than on a thumbnail.
const DOCUMENT_W: u32 = 1600;
const DOCUMENT_H: u32 = 1200;
/// Dark enough that the stroke reads against the white page.
const INK: ColorRgba8 = ColorRgba8::from_rgba(28, 30, 46, 255);
/// How far a preset may drift before this fails. Three percent is a visible change in weight, and
/// far wider than the ±2 per channel the goldens already allow another machine's rounding.
const TOLERANCE_PERCENT: f64 = 3.0;

/// Ink sum, as `sum(255 - red)` over the page, for one stroke of each fur preset.
///
/// Recorded from the presets as they ship. Scaling flow and opacity together on the four fur
/// brushes took them back to the weight they carried before the falloff fix; these are that
/// weight, and a brush may only leave it by a decision recorded next to its number.
const EXPECTED_INK: [(&str, f64); 4] = [
    ("Fine Fur", 2_116_800.0),
    ("Long Fur", 2_144_300.0),
    ("Fluff", 2_858_400.0),
    ("Cross Hatch", 239_000.0),
];

/// Paints the golden document stroke and returns its ink sum.
///
/// The points are the ones the document goldens use, so this measures the same stroke those images
/// show: one bend across a 1600x1200 page, at whatever diameter the preset ships with.
fn document_ink(settings: BrushSettings) -> f64 {
    let mut doc = CanvasDoc::new_blank("Weight", DOCUMENT_W, DOCUMENT_H, Some(ColorRgba8::WHITE));
    let (fw, fh) = (DOCUMENT_W as f32, DOCUMENT_H as f32);
    let points = [
        (fw * 0.08, fh * 0.69),
        (fw * 0.31, fh * 0.25),
        (fw * 0.55, fh * 0.69),
        (fw * 0.92, fh * 0.42),
    ];
    if let Some(mut session) =
        StrokeSession::begin(&mut doc, points[0], StrokeMode::Brush(INK), settings)
    {
        for point in &points[1..] {
            session.continue_to(&mut doc, *point);
        }
        session.finish(&mut doc);
    }
    doc.export_flattened_rgba8()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| (255 - px[0]) as f64)
        .sum()
}

#[test]
fn fur_presets_hold_their_document_weight() {
    for (name, expected) in EXPECTED_INK {
        let preset = BUILTIN_BRUSH_PRESETS
            .iter()
            .find(|preset| preset.name == name)
            .unwrap_or_else(|| panic!("{name} is listed here but is not a shipped preset"));
        assert_eq!(
            preset.settings.tip_shape,
            BrushTipShape::Bristle,
            "{name} is weighed here as a fur brush, so it should still be a Bristle tip"
        );
        let measured = document_ink(preset.settings);
        let drift = (measured / expected - 1.0) * 100.0;
        assert!(
            drift.abs() <= TOLERANCE_PERCENT,
            "{name} lays down {measured:.0} ink on the document page where {expected:.0} was \
             recorded, {drift:+.1}% away, past the {TOLERANCE_PERCENT}% this test allows. If that \
             is the retune you meant, change the constant; if it is not, find what moved the \
             stroke."
        );
    }
}

/// Every Bristle preset in the house set is weighed above. A new fur brush that nobody adds to
/// [`EXPECTED_INK`] would otherwise ship with no weight guard at all, which is the exact hole this
/// test exists to close.
#[test]
fn every_bristle_preset_is_weighed() {
    let bristle: Vec<&str> = BUILTIN_BRUSH_PRESETS
        .iter()
        .filter(|preset| preset.settings.tip_shape == BrushTipShape::Bristle)
        .map(|preset| preset.name)
        .collect();
    assert_eq!(
        bristle.len(),
        EXPECTED_INK.len(),
        "{} Bristle presets ship ({bristle:?}) but {} are weighed; add the new one to \
         EXPECTED_INK with its document ink sum",
        bristle.len(),
        EXPECTED_INK.len()
    );
    for name in bristle {
        assert!(
            EXPECTED_INK.iter().any(|(weighed, _)| *weighed == name),
            "{name} is a Bristle preset with no entry in EXPECTED_INK"
        );
    }
}
