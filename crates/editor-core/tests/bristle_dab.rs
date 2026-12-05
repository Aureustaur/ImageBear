//! What a single Bristle dab does, asserted on the pixels it leaves.
//!
//! The golden images say a brush has not changed since the last time they were regenerated;
//! they cannot say what it is supposed to do, and `UPDATE_GOLDENS=1` re-blesses whatever the
//! engine now paints. The Bristle arm once multiplied its alpha by a signed across-hair
//! coordinate, so every pixel on one side of the hair axis came out negative and was clamped
//! away, and half of every dab was silently missing for as long as the goldens stayed current.
//! These tests state the behaviour itself: a dab covers its tip, hardness narrows its edge, and
//! both sides of a hair carry ink. Each is one dab on a small page, so the file costs a few
//! milliseconds rather than a golden regeneration.

use editor_core::{BrushSettings, BrushTipShape, CanvasDoc, ColorRgba8, StrokeMode, StrokeSession};

const PAGE: u32 = 200;
const CENTRE: f32 = PAGE as f32 / 2.0;
const DIAMETER: f32 = 48.0;
const RADIUS: f32 = DIAMETER / 2.0;
/// Dark enough that one full-alpha dab reads against the white page.
const INK: ColorRgba8 = ColorRgba8::from_rgba(28, 30, 46, 255);
/// The ink's red channel, for turning a painted pixel back into coverage.
const INK_RED: f32 = 28.0;
/// A pixel counts as painted at one part in fifty, above the page's own noise.
const PAINTED: f32 = 0.02;

/// One Bristle tip at a size where its hairs are more than a pixel wide.
///
/// Curl and texture are off and the hairs close into a solid band, so what these tests measure is
/// the tip's shape rather than the pattern laid over it; taper is off so the first dab of a stroke
/// arrives at full weight instead of fading up out of nothing.
fn bristle(hardness: f32, hair_angle_deg: Option<f32>) -> BrushSettings {
    BrushSettings {
        diameter: DIAMETER,
        hardness,
        opacity: 1.0,
        flow: 1.0,
        spacing: 0.06,
        tip_shape: BrushTipShape::Bristle,
        roundness: 1.0,
        angle_deg: 0.0,
        scatter: 0.0,
        texture_strength: 0.0,
        curl: 0.0,
        hair_count: 8,
        strand_length: 1.0,
        taper: 0.0,
        hair_coverage: 1.0,
        hair_angle_deg,
        smoothing: 0.0,
        ..BrushSettings::DEFAULT_INIT
    }
}

/// Paints one dab in the middle of a blank page and returns the flattened RGBA pixels.
fn one_dab(settings: BrushSettings) -> Vec<u8> {
    let mut doc = CanvasDoc::new_blank("Dab", PAGE, PAGE, Some(ColorRgba8::WHITE));
    let session =
        StrokeSession::begin(&mut doc, (CENTRE, CENTRE), StrokeMode::Brush(INK), settings)
            .expect("a blank raster layer accepts a brush stroke");
    session.finish(&mut doc);
    doc.export_flattened_rgba8()
}

/// Coverage of one painted pixel, `0.0..=1.0`, recovered from its red channel over white.
fn coverage(px: &[u8; 4]) -> f32 {
    ((255.0 - px[0] as f32) / (255.0 - INK_RED)).clamp(0.0, 1.0)
}

/// Where a painted pixel sits relative to the dab's centre, in radius units, and which way.
fn offset(x: u32, y: u32) -> (f32, f32, f32) {
    let dx = x as f32 + 0.5 - CENTRE;
    let dy = y as f32 + 0.5 - CENTRE;
    (dx, dy, (dx * dx + dy * dy).sqrt() / RADIUS)
}

/// Every painted pixel as `(dx, dy, radius_in_tip_radii, coverage)`.
fn painted(pixels: &[u8]) -> Vec<(f32, f32, f32, f32)> {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, px)| {
            let a = coverage(px);
            if a < PAINTED {
                return None;
            }
            let (dx, dy, radius) = offset(i as u32 % PAGE, i as u32 / PAGE);
            Some((dx, dy, radius, a))
        })
        .collect()
}

/// Mean coverage of the painted pixels whose centre falls in one ring of the tip.
fn ring_mean(painted: &[(f32, f32, f32, f32)], inner: f32, outer: f32) -> f32 {
    let ring: Vec<f32> = painted
        .iter()
        .filter(|(_, _, radius, _)| (inner..outer).contains(radius))
        .map(|(_, _, _, a)| *a)
        .collect();
    ring.iter().sum::<f32>() / ring.len().max(1) as f32
}

/// A dab has to reach the rim of its tip in every direction. A tip that paints only part of
/// itself still looks like a brush stroke, which is why this went unnoticed for so long: the
/// stroke was half its width, not visibly broken.
#[test]
fn a_single_bristle_dab_inks_the_whole_tip() {
    for hardness in [0.2_f32, 0.5, 0.85] {
        let painted = painted(&one_dab(bristle(hardness, None)));
        let tip_area = std::f32::consts::PI * RADIUS * RADIUS;
        let painted_area = painted.len() as f32;
        assert!(
            painted_area > tip_area * 0.5,
            "a dab at hardness {hardness} painted {painted_area} px of a {tip_area} px tip"
        );
        for name in ["left", "right", "above", "below"] {
            let reach = painted
                .iter()
                .filter(|(dx, dy, _, _)| match name {
                    "left" => *dx < 0.0,
                    "right" => *dx > 0.0,
                    "above" => *dy < 0.0,
                    _ => *dy > 0.0,
                })
                .map(|(_, _, radius, _)| *radius)
                .fold(0.0_f32, f32::max);
            assert!(
                reach > 0.8,
                "at hardness {hardness} the dab reaches only {reach:.2} radii {name} of its centre"
            );
        }
    }
}

/// Hardness is the dial that decides how soft the edge is: the same tip at a higher hardness must
/// put more of its ink further out. This is the assertion the falloff bug broke outright, because
/// the dab's mask was a constant wherever it was not cancelled.
#[test]
fn hardness_narrows_the_soft_edge() {
    let hard = [0.15_f32, 0.5, 0.9].map(|hardness| painted(&one_dab(bristle(hardness, None))));
    for (inner, outer) in [(0.6_f32, 0.8_f32), (0.8, 0.93)] {
        let means: Vec<f32> = hard
            .iter()
            .map(|painted| ring_mean(painted, inner, outer))
            .collect();
        assert!(
            means[0] < means[1] && means[1] < means[2],
            "coverage in the {inner:.2}-{outer:.2} radii ring should rise with hardness, got {means:?}"
        );
        assert!(
            means[2] > means[0] * 1.5,
            "hardness 0.9 should fill that ring far more than 0.15, got {means:?}"
        );
    }
    let areas: Vec<f32> = hard.iter().map(|painted| painted.len() as f32).collect();
    assert!(
        areas[0] < areas[1] && areas[1] < areas[2],
        "a harder dab covers more of its tip, got {areas:?}"
    );
}

/// The coordinate across a hair only says which hair a pixel belongs to, so its sign must not
/// matter: both sides of the axis have to carry ink. A signed coordinate culled one side of every
/// dab. The axis is fixed here so the split is known: hair angle 0 runs along the page's x, so the
/// across direction is y, and hair angle 90 the other way round.
#[test]
fn both_sides_of_the_hair_axis_get_ink() {
    for (angle, across_is_y) in [(0.0_f32, true), (90.0, false)] {
        let painted = painted(&one_dab(bristle(0.85, Some(angle))));
        let (mut low, mut high) = (0.0_f32, 0.0_f32);
        for (dx, dy, _, a) in &painted {
            let across = if across_is_y { *dy } else { *dx };
            if across < 0.0 {
                low += a;
            } else if across > 0.0 {
                high += a;
            }
        }
        let total = low + high;
        assert!(total > 0.0, "a dab at hair angle {angle} painted nothing");
        for (side, ink) in [("before", low), ("past", high)] {
            assert!(
                ink / total > 0.3,
                "at hair angle {angle} only {:.0}% of the ink lies {side} the hair axis",
                ink / total * 100.0
            );
        }
        let ratio = low.max(high) / low.min(high).max(1e-6);
        assert!(
            ratio < 2.2,
            "at hair angle {angle} the two sides of the axis differ by {ratio:.2}x ({low:.1} vs {high:.1})"
        );
    }
}
