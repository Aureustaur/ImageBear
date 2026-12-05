//! Stroke latency measurement: how long one pointer sample takes to become paint on an A4 page at
//! 300 dpi, with a brush that exercises scatter and texture and with a wide fur brush, and what one
//! dab costs in each.
//!
//! This is a measurement, not a pass/fail test, so it is `#[ignore]`d and never runs in
//! `make gate`. Run it from a release build so the numbers describe what a painter feels:
//!
//! ```text
//! make bench
//! # or: cargo test --release --offline -p imagebear-editor-core --test stroke_latency -- --ignored --nocapture
//! ```
//!
//! The recorded baseline lives in `docs/PERFORMANCE.md`. Comparing an optimisation means adding
//! a run to that table, not editing the numbers already there.

use std::time::{Duration, Instant};

use editor_core::{BrushSettings, BrushTipShape, CanvasDoc, ColorRgba8, StrokeMode, StrokeSession};

/// A4 at 300 dpi: the biggest page a painter is likely to work on in one stroke.
const W: u32 = 2480;
const H: u32 = 3508;
const INK: ColorRgba8 = ColorRgba8::from_rgba(28, 30, 46, 255);

/// Pointer samples in the measured stroke: roughly four seconds of a 150 Hz pen.
const STROKE_SAMPLES: usize = 600;
/// Independent dabs used for the per-dab measurement.
const DABS: usize = 300;
/// One-pixel moves that are too short to stamp a dab, to isolate the per-sample overhead.
const IDLE_SAMPLES: usize = 600;

/// Scatter and grain both cost work per pixel, so the brush under test is a textured charcoal
/// tip thrown around the stroke path rather than a plain round one.
fn measurement_brush() -> BrushSettings {
    BrushSettings {
        diameter: 48.0,
        hardness: 0.6,
        opacity: 1.0,
        flow: 0.8,
        spacing: 0.12,
        tip_shape: BrushTipShape::Charcoal,
        texture_strength: 0.85,
        scatter: 0.35,
        ..BrushSettings::DEFAULT_INIT
    }
}

/// A wide fur brush: the bristle arm hashes a hair width and a dash per pixel, on top of the dab
/// mask, so its cost is a different shape from the charcoal brush's. The diameter matches the
/// charcoal brush's 48 px, so the two numbers describe the same footprint.
fn bristle_brush() -> BrushSettings {
    BrushSettings {
        diameter: 48.0,
        hardness: 0.5,
        opacity: 1.0,
        flow: 0.8,
        spacing: 0.06,
        tip_shape: BrushTipShape::Bristle,
        curl: 1.0,
        hair_count: 12,
        strand_length: 1.2,
        taper: 1.0,
        hair_coverage: 0.7,
        ..BrushSettings::DEFAULT_INIT
    }
}

fn page() -> CanvasDoc {
    CanvasDoc::new_blank("Bench", W, H, Some(ColorRgba8::WHITE))
}

fn stats(mut samples: Vec<Duration>) -> (f64, f64, f64, f64, f64) {
    samples.sort_unstable();
    let n = samples.len().max(1);
    let mean = samples.iter().map(Duration::as_secs_f64).sum::<f64>() / n as f64;
    let at = |fraction: f64| {
        let index = ((n as f64 * fraction).ceil() as usize).clamp(1, n) - 1;
        samples[index].as_secs_f64()
    };
    let max = samples.last().copied().unwrap_or_default().as_secs_f64();
    (mean, at(0.5), at(0.95), max, mean * n as f64)
}

fn millis(seconds: f64) -> String {
    format!("{:.3} ms", seconds * 1000.0)
}

/// Paints a flat stroke with a meander in it, timing every pointer sample.
fn measure_stroke(settings: BrushSettings) -> (f64, (f64, f64, f64, f64, f64), usize) {
    let mut doc = page();
    let start = Instant::now();
    let mut session = StrokeSession::begin(
        &mut doc,
        (200.0, H as f32 * 0.5),
        StrokeMode::Brush(INK),
        settings,
    )
    .expect("a white page accepts a brush stroke");
    let begin = start.elapsed().as_secs_f64();

    let mut samples = Vec::with_capacity(STROKE_SAMPLES);
    for i in 0..STROKE_SAMPLES {
        let t = i as f32 / (STROKE_SAMPLES - 1) as f32;
        let x = 200.0 + t * (W as f32 - 400.0);
        let y = H as f32 * 0.5 + (t * std::f32::consts::TAU * 4.0).sin() * H as f32 * 0.25;
        let tick = Instant::now();
        session.continue_to(&mut doc, (x, y));
        samples.push(tick.elapsed());
    }
    session.finish(&mut doc);

    // Reading the page back keeps the work above from being optimised away and proves the
    // measurement painted something.
    let painted = doc
        .export_flattened_rgba8()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| **px != [255, 255, 255, 255])
        .count();
    assert!(
        painted > 10_000,
        "the measured stroke painted {painted} pixels"
    );
    (begin, stats(samples), painted)
}

/// Times `dabs` separate dabs, each at its own spot, which is the cost of one dab with none of
/// the path walking around it.
fn measure_dabs(settings: BrushSettings) -> (f64, f64) {
    let mut doc = page();
    let mut session =
        StrokeSession::begin(&mut doc, (100.0, 100.0), StrokeMode::Brush(INK), settings)
            .expect("a white page accepts a brush stroke");

    let mut samples = Vec::with_capacity(DABS);
    for i in 0..DABS {
        let x = 200.0 + (i % 20) as f32 * 100.0;
        let y = 200.0 + (i / 20) as f32 * 200.0;
        let tick = Instant::now();
        session.dab_at(&mut doc, x, y);
        samples.push(tick.elapsed());
    }
    session.finish(&mut doc);
    let (mean, _, p95, _, _) = stats(samples);
    (mean, p95)
}

/// Times samples that move less than one dab spacing, which stamp no paint at all.
fn measure_idle_samples(settings: BrushSettings) -> (f64, f64) {
    let mut doc = page();
    let mut session = StrokeSession::begin(
        &mut doc,
        (200.0, H as f32 * 0.5),
        StrokeMode::Brush(INK),
        settings,
    )
    .expect("a white page accepts a brush stroke");

    let mut samples = Vec::with_capacity(IDLE_SAMPLES);
    let mut x = 200.0_f32;
    for _ in 0..IDLE_SAMPLES {
        x += 1.0;
        let tick = Instant::now();
        session.continue_to(&mut doc, (x, H as f32 * 0.5));
        samples.push(tick.elapsed());
    }
    session.finish(&mut doc);
    let (mean, _, p95, _, _) = stats(samples);
    (mean, p95)
}

/// Runs the three measurements for one brush and prints them in the shape `docs/PERFORMANCE.md`
/// records, so a new case only has to describe its brush.
fn report(title: &str, brush: BrushSettings) {
    // Warm the code paths and the allocator once, so the reported numbers are steady state.
    let _ = measure_stroke(brush);

    let (begin, (mean, p50, p95, max, total), painted) = measure_stroke(brush);
    let (dab_mean, dab_p95) = measure_dabs(brush);
    let (idle_mean, idle_p95) = measure_idle_samples(brush);

    println!("{title}");
    println!(
        "  canvas        {W}x{H} ({:.1} Mpx, A4 at 300 dpi)",
        (W as f64 * H as f64) / 1_000_000.0
    );
    println!(
        "  brush         d{:.0} hardness {:.2} flow {:.2} spacing {:.2} tip {:?} texture {:.2} scatter {:.2}",
        brush.diameter,
        brush.hardness,
        brush.flow,
        brush.spacing,
        brush.tip_shape,
        brush.texture_strength,
        brush.scatter
    );
    if brush.tip_shape == BrushTipShape::Bristle {
        println!(
            "  hairs         {} at coverage {:.2}, curl {:.2}, strand {:.2}, taper {:.2}",
            brush.hair_count, brush.hair_coverage, brush.curl, brush.strand_length, brush.taper
        );
    }
    println!("  stroke        {STROKE_SAMPLES} samples, {painted} pixels painted");
    println!("  first dab     {}", millis(begin));
    println!(
        "  per sample    mean {}  p50 {}  p95 {}  max {}",
        millis(mean),
        millis(p50),
        millis(p95),
        millis(max)
    );
    println!(
        "  stroke total  {}  ({:.0} samples/s at the mean)",
        millis(total),
        1.0 / mean
    );
    println!(
        "  per dab       mean {}  p95 {}",
        millis(dab_mean),
        millis(dab_p95)
    );
    println!(
        "  idle sample   mean {}  p95 {}",
        millis(idle_mean),
        millis(idle_p95)
    );
}

#[test]
#[ignore = "measurement, not a check: run with `make bench`"]
fn measure_stroke_latency() {
    report("stroke latency baseline", measurement_brush());
    println!();
    report("stroke latency, wide fur brush (bristle)", bristle_brush());
}
