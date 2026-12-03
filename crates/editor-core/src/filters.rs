//! Deterministic Image Filters (Gaussian, Box, Motion, Radial, Unsharp Mask, High Pass,
//! Add Noise, Median) with live preview and CoW undo commits.

use std::collections::HashMap;
use std::sync::Arc;

use rayon::prelude::*;

use crate::color::ColorF32;
use crate::document::CanvasDoc;
use crate::history::{HistoryAction, HistoryEntry, LayerTileDiff};
use crate::layer::LayerId;
use crate::tile::{PixelRect, TILE_PIXELS, Tile, TileCoord, TileGrid};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum FilterOp {
    GaussianBlur {
        radius: f32,
    },
    BoxBlur {
        radius: u32,
    },
    MotionBlur {
        angle_deg: f32,
        distance: f32,
    },
    RadialBlur {
        amount: f32,
        spin: bool,
    },
    UnsharpMask {
        amount: f32,
        radius: f32,
        threshold: u8,
    },
    HighPass {
        radius: f32,
    },
    AddNoise {
        amount: f32,
        monochrome: bool,
        seed: u32,
    },
    Median {
        radius: u32,
    },
    PixelateMosaic {
        cell_size: u32,
    },
    Emboss {
        angle_deg: f32,
        height: u32,
        amount: f32,
    },
    Vignette {
        amount: f32,
        midpoint: f32,
    },
    Sharpen {
        amount: f32,
    },
    SharpenEdges,
    FindEdges,
    ReduceNoise {
        strength: f32,
    },
    Solarize {
        threshold: u8,
    },
    Pinch {
        amount: f32,
    },
    Twirl {
        angle_deg: f32,
    },
    Spherize {
        amount: f32,
    },
    Clouds {
        seed: u32,
    },
    DifferenceClouds {
        seed: u32,
    },
}

impl FilterOp {
    /// Halo (in pixels) a region needs around it for the filter to see the same neighbourhood it
    /// would see when filtering the whole document. Used to re-composite non-destructive filter
    /// layers tile-by-tile without seams.
    pub fn pad(self) -> i32 {
        match self {
            Self::GaussianBlur { radius }
            | Self::UnsharpMask { radius, .. }
            | Self::HighPass { radius } => (radius.clamp(0.4, 32.0) * 2.5).ceil() as i32,
            Self::BoxBlur { radius } | Self::Median { radius } => radius.min(16) as i32,
            Self::MotionBlur { distance, .. } => distance.clamp(1.0, 64.0).ceil() as i32,
            Self::RadialBlur { .. } => 12,
            Self::AddNoise { .. } | Self::Vignette { .. } => 0,
            Self::PixelateMosaic { cell_size } => cell_size.clamp(2, 64) as i32,
            Self::Emboss { height, .. } => height.clamp(1, 10) as i32,
            Self::Sharpen { .. }
            | Self::SharpenEdges
            | Self::FindEdges
            | Self::ReduceNoise { .. } => 1,
            Self::Solarize { .. }
            | Self::Pinch { .. }
            | Self::Twirl { .. }
            | Self::Spherize { .. }
            | Self::Clouds { .. }
            | Self::DifferenceClouds { .. } => 0,
        }
    }

    /// Halo needed when the filter is evaluated over a sub-rectangle of a larger frame.
    /// Neighbourhood filters know their own radius; displacement/warp filters can sample from
    /// anywhere in the frame, so they ask for the whole frame.
    pub fn pad_for_frame(self, frame: PixelRect) -> i32 {
        let long = frame.w.max(frame.h) as f32;
        match self {
            Self::Pinch { .. } | Self::Spherize { .. } => (long * 2.0).ceil() as i32,
            Self::Twirl { .. } => (long * 1.5).ceil() as i32,
            Self::RadialBlur { .. } => (long * 0.3).ceil() as i32,
            _ => self.pad(),
        }
    }

    /// `true` when the filter's geometry depends on the whole frame rather than a bounded
    /// neighbourhood, so a sub-rectangle evaluation has to read the entire document.
    pub const fn needs_full_frame(self) -> bool {
        matches!(
            self,
            Self::Pinch { .. }
                | Self::Twirl { .. }
                | Self::Spherize { .. }
                | Self::RadialBlur { .. }
        )
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::GaussianBlur { .. } => "Gaussian Blur",
            Self::BoxBlur { .. } => "Box Blur",
            Self::MotionBlur { .. } => "Motion Blur",
            Self::RadialBlur { .. } => "Radial Blur",
            Self::UnsharpMask { .. } => "Unsharp Mask",
            Self::HighPass { .. } => "High Pass",
            Self::AddNoise { .. } => "Add Noise",
            Self::Median { .. } => "Median",
            Self::PixelateMosaic { .. } => "Mosaic",
            Self::Emboss { .. } => "Emboss",
            Self::Vignette { .. } => "Vignette",
            Self::Sharpen { .. } => "Sharpen",
            Self::SharpenEdges => "Sharpen Edges",
            Self::FindEdges => "Find Edges",
            Self::ReduceNoise { .. } => "Reduce Noise",
            Self::Solarize { .. } => "Solarize",
            Self::Pinch { .. } => "Pinch",
            Self::Twirl { .. } => "Twirl",
            Self::Spherize { .. } => "Spherize",
            Self::Clouds { .. } => "Clouds",
            Self::DifferenceClouds { .. } => "Difference Clouds",
        }
    }
}

fn separable_blur_rgba(
    src: &[ColorF32],
    w: usize,
    h: usize,
    kernel: &[f32],
    k_rad: i32,
) -> Vec<ColorF32> {
    let mut horiz = vec![ColorF32::TRANSPARENT; w * h];
    let mut out = vec![ColorF32::TRANSPARENT; w * h];

    for row in 0..h {
        for col in 0..w {
            let (mut r, mut g, mut b, mut a) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            for (ki, &kw) in kernel.iter().enumerate() {
                let sc = (col as i32 + ki as i32 - k_rad).clamp(0, w as i32 - 1) as usize;
                let p = src[row * w + sc];
                r += p.r * p.a * kw;
                g += p.g * p.a * kw;
                b += p.b * p.a * kw;
                a += p.a * kw;
            }
            horiz[row * w + col] = if a > 1e-6 {
                ColorF32::new(r / a, g / a, b / a, a)
            } else {
                ColorF32::TRANSPARENT
            };
        }
    }

    for row in 0..h {
        for col in 0..w {
            let (mut r, mut g, mut b, mut a) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            for (ki, &kw) in kernel.iter().enumerate() {
                let sr = (row as i32 + ki as i32 - k_rad).clamp(0, h as i32 - 1) as usize;
                let p = horiz[sr * w + col];
                r += p.r * p.a * kw;
                g += p.g * p.a * kw;
                b += p.b * p.a * kw;
                a += p.a * kw;
            }
            out[row * w + col] = if a > 1e-6 {
                ColorF32::new(
                    (r / a).clamp(0.0, 1.0),
                    (g / a).clamp(0.0, 1.0),
                    (b / a).clamp(0.0, 1.0),
                    a.clamp(0.0, 1.0),
                )
            } else {
                ColorF32::TRANSPARENT
            };
        }
    }
    out
}

fn gaussian_kernel(sigma: f32) -> (Vec<f32>, i32) {
    let s = sigma.clamp(0.4, 32.0);
    let k_rad = (s * 2.5).ceil() as i32;
    let mut k = Vec::with_capacity((k_rad * 2 + 1) as usize);
    let mut sum = 0.0_f32;
    for i in -k_rad..=k_rad {
        let v = (-(i as f32 * i as f32) / (2.0 * s * s)).exp();
        k.push(v);
        sum += v;
    }
    for v in &mut k {
        *v /= sum;
    }
    (k, k_rad)
}

#[inline]
fn noise_hash(x: i32, y: i32, ch: u32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d)
        ^ (y as u32).wrapping_mul(0x85eb_ca6b)
        ^ ch.wrapping_mul(0x9e37_79b9)
        ^ seed;
    h ^= h >> 15;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    ((h & 0xFFFF) as f32 / 32767.5) - 1.0
}

/// Smooth value noise in `-1..=1` (bilinear lattice interpolation).
#[inline]
fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let fx = x - xi as f32;
    let fy = y - yi as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let n00 = noise_hash(xi, yi, 0, seed);
    let n10 = noise_hash(xi + 1, yi, 0, seed);
    let n01 = noise_hash(xi, yi + 1, 0, seed);
    let n11 = noise_hash(xi + 1, yi + 1, 0, seed);
    let a = n00 + (n10 - n00) * sx;
    let b = n01 + (n11 - n01) * sx;
    a + (b - a) * sy
}

/// Fractal (multi-octave) value noise in `-1..=1`, used by the Clouds filters.
fn fbm_noise(x: f32, y: f32, seed: u32, octaves: u32) -> f32 {
    let mut amp = 0.5_f32;
    let mut freq = 1.0_f32;
    let mut sum = 0.0_f32;
    let mut norm = 0.0_f32;
    for o in 0..octaves {
        sum += value_noise(
            x * freq,
            y * freq,
            seed.wrapping_add(o.wrapping_mul(0x9e37_79b9)),
        ) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    if norm > 0.0 { sum / norm } else { 0.0 }
}

/// Rendered area a destructive filter preview/commit should touch.
fn selection_region(doc: &CanvasDoc) -> PixelRect {
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    if doc.selection.is_empty() {
        doc_bounds
    } else {
        doc.selection.bounds().intersect(doc_bounds)
    }
}

/// Fills a filter's output region row by row.
///
/// Document-sized regions (non-destructive global filter layers) spread over the rayon pool;
/// small regions such as a tile or a selection stay serial so scheduling never costs more than
/// the work itself.
fn fill_filter_rows<F>(out: &mut [ColorF32], rw: usize, f: F)
where
    F: Fn(usize, usize) -> ColorF32 + Sync,
{
    if out.len() >= TILE_PIXELS {
        out.par_chunks_mut(rw).enumerate().for_each(|(row, dst)| {
            for (col, px) in dst.iter_mut().enumerate() {
                *px = f(row, col);
            }
        });
    } else {
        for (row, dst) in out.chunks_mut(rw).enumerate() {
            for (col, px) in dst.iter_mut().enumerate() {
                *px = f(row, col);
            }
        }
    }
}

/// Applies `op` to `region` of a tile buffer.
///
/// `respect_selection` blends the result through the document selection; a non-destructive
/// filter layer passes `false`, because it is evaluated over the whole backdrop rather than the
/// current selection.
// The source grid, its origin, the requested region, the filter frame and selection behaviour
// are all distinct inputs; bundling them would only rename the same values.
#[allow(clippy::too_many_arguments)]
/// Filters `region` of `base_tiles` (layer-local pixels at `offset_x`/`offset_y`).
///
/// `frame` is the geometry global filters normalize against, while `bounds` clamps the work
/// rectangle. The two differ for proxy previews, which filter a downscaled frame smaller than the
/// document.
pub(crate) fn run_filter_region(
    doc: &CanvasDoc,
    base_tiles: &TileGrid,
    offset_x: i32,
    offset_y: i32,
    op: FilterOp,
    region: PixelRect,
    frame: PixelRect,
    bounds: PixelRect,
    respect_selection: bool,
) -> (TileGrid, PixelRect, HashMap<TileCoord, Option<Arc<Tile>>>) {
    let region = region.intersect(bounds);
    let frame = frame.intersect(bounds);
    if region.is_empty() || frame.is_empty() {
        return (base_tiles.clone(), PixelRect::EMPTY, HashMap::new());
    }

    let work_rect = region.expand(op.pad_for_frame(frame)).intersect(bounds);
    let ww = work_rect.w as usize;
    let wh = work_rect.h as usize;

    let mut src_buf = vec![ColorF32::TRANSPARENT; ww * wh];
    let copy_src_row = |row: usize, dst: &mut [ColorF32]| {
        let dy = work_rect.y + row as i32;
        for (col, px) in dst.iter_mut().enumerate() {
            let dx = work_rect.x + col as i32;
            *px = base_tiles.get_pixel(dx - offset_x, dy - offset_y).to_f32();
        }
    };
    if ww * wh >= TILE_PIXELS {
        src_buf
            .par_chunks_mut(ww)
            .enumerate()
            .for_each(|(row, dst)| copy_src_row(row, dst));
    } else {
        for (row, dst) in src_buf.chunks_mut(ww).enumerate() {
            copy_src_row(row, dst);
        }
    }

    let rw = region.w as usize;
    let rh = region.h as usize;
    let ox_in_work = (region.x - work_rect.x) as usize;
    let oy_in_work = (region.y - work_rect.y) as usize;

    let filtered_region: Vec<ColorF32> = match op {
        FilterOp::GaussianBlur { radius } => {
            let (k, k_rad) = gaussian_kernel(radius);
            let full = separable_blur_rgba(&src_buf, ww, wh, &k, k_rad);
            crop_work_to_region(&full, ww, ox_in_work, oy_in_work, rw, rh)
        }
        FilterOp::BoxBlur { radius } => {
            let r = radius.clamp(1, 32) as i32;
            let len = (r * 2 + 1) as usize;
            let k = vec![1.0 / len as f32; len];
            let full = separable_blur_rgba(&src_buf, ww, wh, &k, r);
            crop_work_to_region(&full, ww, ox_in_work, oy_in_work, rw, rh)
        }
        FilterOp::UnsharpMask {
            amount,
            radius,
            threshold,
        } => {
            let (k, k_rad) = gaussian_kernel(radius);
            let blurred = separable_blur_rgba(&src_buf, ww, wh, &k, k_rad);
            let thresh = threshold as f32 / 255.0;
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                for col in 0..rw {
                    let wi = (oy_in_work + row) * ww + (ox_in_work + col);
                    let o = src_buf[wi];
                    let b = blurred[wi];
                    let apply_ch = |oc: f32, bc: f32| -> f32 {
                        let diff = oc - bc;
                        if diff.abs() >= thresh {
                            (oc + amount * diff).clamp(0.0, 1.0)
                        } else {
                            oc
                        }
                    };
                    out[row * rw + col] = ColorF32::new(
                        apply_ch(o.r, b.r),
                        apply_ch(o.g, b.g),
                        apply_ch(o.b, b.b),
                        o.a,
                    );
                }
            }
            out
        }
        FilterOp::HighPass { radius } => {
            let (k, k_rad) = gaussian_kernel(radius);
            let blurred = separable_blur_rgba(&src_buf, ww, wh, &k, k_rad);
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                for col in 0..rw {
                    let wi = (oy_in_work + row) * ww + (ox_in_work + col);
                    let o = src_buf[wi];
                    let b = blurred[wi];
                    out[row * rw + col] = ColorF32::new(
                        (0.5 + (o.r - b.r)).clamp(0.0, 1.0),
                        (0.5 + (o.g - b.g)).clamp(0.0, 1.0),
                        (0.5 + (o.b - b.b)).clamp(0.0, 1.0),
                        o.a,
                    );
                }
            }
            out
        }
        FilterOp::MotionBlur {
            angle_deg,
            distance,
        } => {
            let rad = angle_deg.to_radians();
            let (sin_a, cos_a) = rad.sin_cos();
            let half = distance.clamp(1.0, 64.0) * 0.5;
            let steps = (half.ceil() as i32 * 2 + 1).clamp(3, 65);
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                let wy = (oy_in_work + row) as f32;
                for col in 0..rw {
                    let wx = (ox_in_work + col) as f32;
                    let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
                    for s in 0..steps {
                        let t = (s as f32 / (steps - 1) as f32) * 2.0 - 1.0;
                        let sx =
                            (wx + cos_a * half * t).round().clamp(0.0, (ww - 1) as f32) as usize;
                        let sy =
                            (wy + sin_a * half * t).round().clamp(0.0, (wh - 1) as f32) as usize;
                        let p = src_buf[sy * ww + sx];
                        r += p.r * p.a;
                        g += p.g * p.a;
                        b += p.b * p.a;
                        a += p.a;
                    }
                    let inv = 1.0 / steps as f32;
                    a *= inv;
                    out[row * rw + col] = if a > 1e-6 {
                        ColorF32::new(
                            (r * inv / a).clamp(0.0, 1.0),
                            (g * inv / a).clamp(0.0, 1.0),
                            (b * inv / a).clamp(0.0, 1.0),
                            a.clamp(0.0, 1.0),
                        )
                    } else {
                        ColorF32::TRANSPARENT
                    };
                }
            }
            out
        }
        FilterOp::RadialBlur { amount, spin } => {
            let cx = doc.width as f32 * 0.5;
            let cy = doc.height as f32 * 0.5;
            let strength = amount.clamp(0.01, 1.0);
            let steps = 9_usize;
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            fill_filter_rows(&mut out, rw, |row, col| {
                let doc_y = (region.y + row as i32) as f32 + 0.5;
                let doc_x = (region.x + col as i32) as f32 + 0.5;
                let vx = doc_x - cx;
                let vy = doc_y - cy;
                let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
                for s in 0..steps {
                    let t = (s as f32 / (steps - 1) as f32) - 0.5;
                    let (sx_doc, sy_doc) = if spin {
                        let ang = t * strength * 0.35;
                        let (sa, ca) = ang.sin_cos();
                        (cx + vx * ca - vy * sa, cy + vx * sa + vy * ca)
                    } else {
                        let scale = 1.0 + t * strength * 0.25;
                        (cx + vx * scale, cy + vy * scale)
                    };
                    let wx = (sx_doc - work_rect.x as f32)
                        .round()
                        .clamp(0.0, (ww - 1) as f32) as usize;
                    let wy = (sy_doc - work_rect.y as f32)
                        .round()
                        .clamp(0.0, (wh - 1) as f32) as usize;
                    let p = src_buf[wy * ww + wx];
                    r += p.r * p.a;
                    g += p.g * p.a;
                    b += p.b * p.a;
                    a += p.a;
                }
                let inv = 1.0 / steps as f32;
                a *= inv;
                if a > 1e-6 {
                    ColorF32::new(
                        (r * inv / a).clamp(0.0, 1.0),
                        (g * inv / a).clamp(0.0, 1.0),
                        (b * inv / a).clamp(0.0, 1.0),
                        a.clamp(0.0, 1.0),
                    )
                } else {
                    ColorF32::TRANSPARENT
                }
            });
            out
        }
        FilterOp::AddNoise {
            amount,
            monochrome,
            seed,
        } => {
            let amt = amount.clamp(0.0, 1.0) * 0.5;
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                let doc_y = region.y + row as i32;
                for col in 0..rw {
                    let doc_x = region.x + col as i32;
                    let o = src_buf[(oy_in_work + row) * ww + (ox_in_work + col)];
                    if o.a <= 0.0 {
                        continue;
                    }
                    let nr = noise_hash(doc_x, doc_y, 0, seed) * amt;
                    let (ng, nb) = if monochrome {
                        (nr, nr)
                    } else {
                        (
                            noise_hash(doc_x, doc_y, 1, seed) * amt,
                            noise_hash(doc_x, doc_y, 2, seed) * amt,
                        )
                    };
                    out[row * rw + col] = ColorF32::new(
                        (o.r + nr).clamp(0.0, 1.0),
                        (o.g + ng).clamp(0.0, 1.0),
                        (o.b + nb).clamp(0.0, 1.0),
                        o.a,
                    );
                }
            }
            out
        }
        FilterOp::Median { radius } => {
            let r = radius.clamp(1, 6) as i32;
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            let mut vr = Vec::with_capacity(((r * 2 + 1) * (r * 2 + 1)) as usize);
            let mut vg = Vec::with_capacity(vr.capacity());
            let mut vb = Vec::with_capacity(vr.capacity());
            for row in 0..rh {
                let wy = oy_in_work as i32 + row as i32;
                for col in 0..rw {
                    let wx = ox_in_work as i32 + col as i32;
                    let o = src_buf[wy as usize * ww + wx as usize];
                    vr.clear();
                    vg.clear();
                    vb.clear();
                    for dy in -r..=r {
                        let sy = (wy + dy).clamp(0, wh as i32 - 1) as usize;
                        for dx in -r..=r {
                            let sx = (wx + dx).clamp(0, ww as i32 - 1) as usize;
                            let p = src_buf[sy * ww + sx];
                            vr.push(p.r);
                            vg.push(p.g);
                            vb.push(p.b);
                        }
                    }
                    vr.sort_by(f32::total_cmp);
                    vg.sort_by(f32::total_cmp);
                    vb.sort_by(f32::total_cmp);
                    let mid = vr.len() / 2;
                    out[row * rw + col] = ColorF32::new(vr[mid], vg[mid], vb[mid], o.a);
                }
            }
            out
        }
        FilterOp::PixelateMosaic { cell_size } => {
            let cs = cell_size.clamp(2, 64) as i32;
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            // Blocks are anchored to the filter frame, not the requested region, so a filter
            // layer renders the same mosaic no matter which tile is being composited.
            let first_bx = (region.x - frame.x).div_euclid(cs);
            let last_bx = (region.right() - 1 - frame.x).div_euclid(cs);
            let first_by = (region.y - frame.y).div_euclid(cs);
            let last_by = (region.bottom() - 1 - frame.y).div_euclid(cs);
            for by in first_by..=last_by {
                let gy0 = frame.y + by * cs;
                let gy1 = gy0 + cs;
                for bx in first_bx..=last_bx {
                    let gx0 = frame.x + bx * cs;
                    let gx1 = gx0 + cs;
                    let sx0 = gx0.max(work_rect.x);
                    let sx1 = gx1.min(work_rect.right());
                    let sy0 = gy0.max(work_rect.y);
                    let sy1 = gy1.min(work_rect.bottom());
                    let (mut sr, mut sg, mut sb, mut sa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                    let mut count = 0.0f32;
                    if sx1 > sx0 && sy1 > sy0 {
                        for sy in sy0..sy1 {
                            for sx in sx0..sx1 {
                                let p = src_buf[(sy - work_rect.y) as usize * ww
                                    + (sx - work_rect.x) as usize];
                                sr += p.r * p.a;
                                sg += p.g * p.a;
                                sb += p.b * p.a;
                                sa += p.a;
                                count += 1.0;
                            }
                        }
                    }
                    let avg = if sa > 1e-6 && count > 0.0 {
                        ColorF32::new(
                            (sr / sa).clamp(0.0, 1.0),
                            (sg / sa).clamp(0.0, 1.0),
                            (sb / sa).clamp(0.0, 1.0),
                            (sa / count).clamp(0.0, 1.0),
                        )
                    } else {
                        ColorF32::TRANSPARENT
                    };
                    let ox0 = gx0.max(region.x);
                    let ox1 = gx1.min(region.right());
                    let oy0 = gy0.max(region.y);
                    let oy1 = gy1.min(region.bottom());
                    for y in oy0..oy1 {
                        for x in ox0..ox1 {
                            out[(y - region.y) as usize * rw + (x - region.x) as usize] = avg;
                        }
                    }
                }
            }
            out
        }
        FilterOp::Emboss {
            angle_deg,
            height,
            amount,
        } => {
            let rad = angle_deg.to_radians();
            let dist = height.clamp(1, 10) as f32;
            let dx = (rad.cos() * dist).round() as i32;
            let dy = (rad.sin() * dist).round() as i32;
            let amt = amount.clamp(0.1, 5.0);
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                let wy = oy_in_work as i32 + row as i32;
                for col in 0..rw {
                    let wx = ox_in_work as i32 + col as i32;
                    let center = src_buf[wy as usize * ww + wx as usize];
                    let sx_p = (wx + dx).clamp(0, ww as i32 - 1) as usize;
                    let sy_p = (wy + dy).clamp(0, wh as i32 - 1) as usize;
                    let sx_n = (wx - dx).clamp(0, ww as i32 - 1) as usize;
                    let sy_n = (wy - dy).clamp(0, wh as i32 - 1) as usize;
                    let p_pos = src_buf[sy_p * ww + sx_p];
                    let p_neg = src_buf[sy_n * ww + sx_n];
                    let l_pos = 0.299 * p_pos.r + 0.587 * p_pos.g + 0.114 * p_pos.b;
                    let l_neg = 0.299 * p_neg.r + 0.587 * p_neg.g + 0.114 * p_neg.b;
                    let v = (0.5 + (l_pos - l_neg) * amt).clamp(0.0, 1.0);
                    out[row * rw + col] = ColorF32::new(v, v, v, center.a);
                }
            }
            out
        }
        FilterOp::Vignette { amount, midpoint } => {
            let amt = amount.clamp(-1.0, 1.0);
            let mid = midpoint.clamp(0.1, 1.0);
            let cx = frame.x as f32 + frame.w as f32 * 0.5;
            let cy = frame.y as f32 + frame.h as f32 * 0.5;
            let rx_half = (frame.w as f32 * 0.5).max(1.0);
            let ry_half = (frame.h as f32 * 0.5).max(1.0);
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                let py = region.y as f32 + row as f32 + 0.5;
                let ny = (py - cy) / ry_half;
                for col in 0..rw {
                    let px = region.x as f32 + col as f32 + 0.5;
                    let nx = (px - cx) / rx_half;
                    let p = src_buf[(oy_in_work + row) * ww + (ox_in_work + col)];
                    let r_norm = (nx * nx + ny * ny).sqrt() / std::f32::consts::SQRT_2;
                    let t = ((r_norm - mid) / (1.0 - mid).max(0.05)).clamp(0.0, 1.0);
                    let falloff = t * t * (3.0 - 2.0 * t);
                    let factor = 1.0 + amt * falloff;
                    out[row * rw + col] = ColorF32::new(
                        (p.r * factor).clamp(0.0, 1.0),
                        (p.g * factor).clamp(0.0, 1.0),
                        (p.b * factor).clamp(0.0, 1.0),
                        p.a,
                    );
                }
            }
            out
        }
        FilterOp::Sharpen { amount } => {
            let amt = amount.clamp(0.0, 5.0);
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                let wy = oy_in_work + row;
                for col in 0..rw {
                    let wx = ox_in_work + col;
                    let c = src_buf[wy * ww + wx];
                    let l = src_buf[wy * ww + wx.saturating_sub(1)];
                    let r = src_buf[wy * ww + (wx + 1).min(ww - 1)];
                    let u = src_buf[wy.saturating_sub(1) * ww + wx];
                    let d = src_buf[(wy + 1).min(wh - 1) * ww + wx];
                    let sharp = |cc: f32, lf: f32, rt: f32, up: f32, dn: f32| {
                        (cc + amt * (4.0 * cc - lf - rt - up - dn)).clamp(0.0, 1.0)
                    };
                    out[row * rw + col] = ColorF32::new(
                        sharp(c.r, l.r, r.r, u.r, d.r),
                        sharp(c.g, l.g, r.g, u.g, d.g),
                        sharp(c.b, l.b, r.b, u.b, d.b),
                        c.a,
                    );
                }
            }
            out
        }
        FilterOp::SharpenEdges | FilterOp::FindEdges => {
            let find = matches!(op, FilterOp::FindEdges);
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                let wy = oy_in_work + row;
                for col in 0..rw {
                    let wx = ox_in_work + col;
                    let x0 = wx.saturating_sub(1);
                    let x2 = (wx + 1).min(ww - 1);
                    let y0 = wy.saturating_sub(1);
                    let y2 = (wy + 1).min(wh - 1);
                    let lum = |xx: usize, yy: usize| {
                        let p = src_buf[yy * ww + xx];
                        0.299 * p.r + 0.587 * p.g + 0.114 * p.b
                    };
                    let gx = (lum(x2, y0) + 2.0 * lum(x2, wy) + lum(x2, y2))
                        - (lum(x0, y0) + 2.0 * lum(x0, wy) + lum(x0, y2));
                    let gy = (lum(x0, y2) + 2.0 * lum(wx, y2) + lum(x2, y2))
                        - (lum(x0, y0) + 2.0 * lum(wx, y0) + lum(x2, y0));
                    let edge = ((gx * gx + gy * gy).sqrt() * 0.6).clamp(0.0, 1.0);
                    let c = src_buf[wy * ww + wx];
                    if find {
                        let v = 1.0 - edge;
                        out[row * rw + col] = ColorF32::new(v, v, v, c.a);
                    } else {
                        let avg = ColorF32::new(
                            (src_buf[wy * ww + x0].r
                                + src_buf[wy * ww + x2].r
                                + src_buf[y0 * ww + wx].r
                                + src_buf[y2 * ww + wx].r)
                                * 0.25,
                            (src_buf[wy * ww + x0].g
                                + src_buf[wy * ww + x2].g
                                + src_buf[y0 * ww + wx].g
                                + src_buf[y2 * ww + wx].g)
                                * 0.25,
                            (src_buf[wy * ww + x0].b
                                + src_buf[wy * ww + x2].b
                                + src_buf[y0 * ww + wx].b
                                + src_buf[y2 * ww + wx].b)
                                * 0.25,
                            c.a,
                        );
                        let mix = |cc: f32, aa: f32| (cc + edge * (cc - aa)).clamp(0.0, 1.0);
                        out[row * rw + col] =
                            ColorF32::new(mix(c.r, avg.r), mix(c.g, avg.g), mix(c.b, avg.b), c.a);
                    }
                }
            }
            out
        }
        FilterOp::ReduceNoise { strength } => {
            let amt = strength.clamp(0.0, 1.0);
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                let wy = oy_in_work + row;
                for col in 0..rw {
                    let wx = ox_in_work + col;
                    let c = src_buf[wy * ww + wx];
                    let (mut sr, mut sg, mut sb, mut n) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let sx = (wx as i32 + dx).clamp(0, ww as i32 - 1) as usize;
                            let sy = (wy as i32 + dy).clamp(0, wh as i32 - 1) as usize;
                            let p = src_buf[sy * ww + sx];
                            sr += p.r;
                            sg += p.g;
                            sb += p.b;
                            n += 1.0;
                        }
                    }
                    let inv = 1.0 / n;
                    out[row * rw + col] = ColorF32::new(
                        (c.r + (sr * inv - c.r) * amt).clamp(0.0, 1.0),
                        (c.g + (sg * inv - c.g) * amt).clamp(0.0, 1.0),
                        (c.b + (sb * inv - c.b) * amt).clamp(0.0, 1.0),
                        c.a,
                    );
                }
            }
            out
        }
        FilterOp::Solarize { threshold } => {
            let t = threshold as f32 / 255.0;
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                for col in 0..rw {
                    let p = src_buf[(oy_in_work + row) * ww + (ox_in_work + col)];
                    let l = 0.299 * p.r + 0.587 * p.g + 0.114 * p.b;
                    out[row * rw + col] = if l >= t {
                        ColorF32::new(1.0 - p.r, 1.0 - p.g, 1.0 - p.b, p.a)
                    } else {
                        p
                    };
                }
            }
            out
        }
        FilterOp::Pinch { amount } => {
            let amt = amount.clamp(-1.0, 1.0);
            let rx = (frame.w as f32 * 0.5).max(1.0);
            let ry = (frame.h as f32 * 0.5).max(1.0);
            let cx = frame.x as f32 + rx;
            let cy = frame.y as f32 + ry;
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            fill_filter_rows(&mut out, rw, |row, col| {
                let px = region.x as f32 + col as f32 + 0.5;
                let py = region.y as f32 + row as f32 + 0.5;
                let dx = px - cx;
                let dy = py - cy;
                let nx = dx / rx;
                let ny = dy / ry;
                let r = (nx * nx + ny * ny).sqrt();
                let scale = if r > 1e-4 && r <= 1.0 {
                    (r.powf(1.0 + amt * 0.9) / r).min(4.0)
                } else {
                    1.0
                };
                let sx = (cx + dx * scale - work_rect.x as f32)
                    .round()
                    .clamp(0.0, (ww - 1) as f32) as usize;
                let sy = (cy + dy * scale - work_rect.y as f32)
                    .round()
                    .clamp(0.0, (wh - 1) as f32) as usize;
                src_buf[sy * ww + sx]
            });
            out
        }
        FilterOp::Twirl { angle_deg } => {
            let rx = (frame.w as f32 * 0.5).max(1.0);
            let ry = (frame.h as f32 * 0.5).max(1.0);
            let cx = frame.x as f32 + rx;
            let cy = frame.y as f32 + ry;
            let max_angle = angle_deg.to_radians();
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            fill_filter_rows(&mut out, rw, |row, col| {
                let px = region.x as f32 + col as f32 + 0.5;
                let py = region.y as f32 + row as f32 + 0.5;
                let dx = px - cx;
                let dy = py - cy;
                let r = ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt();
                let (sx, sy) = if r <= 1.0 {
                    let ang = max_angle * (1.0 - r).powi(2);
                    let (sa, ca) = ang.sin_cos();
                    let rx_ = dx * ca - dy * sa;
                    let ry_ = dx * sa + dy * ca;
                    (
                        (cx + rx_ - work_rect.x as f32)
                            .round()
                            .clamp(0.0, (ww - 1) as f32) as usize,
                        (cy + ry_ - work_rect.y as f32)
                            .round()
                            .clamp(0.0, (wh - 1) as f32) as usize,
                    )
                } else {
                    (
                        (px - work_rect.x as f32)
                            .round()
                            .clamp(0.0, (ww - 1) as f32) as usize,
                        (py - work_rect.y as f32)
                            .round()
                            .clamp(0.0, (wh - 1) as f32) as usize,
                    )
                };
                src_buf[sy * ww + sx]
            });
            out
        }
        FilterOp::Spherize { amount } => {
            let amt = amount.clamp(-1.0, 1.0);
            let rx = (frame.w as f32 * 0.5).max(1.0);
            let ry = (frame.h as f32 * 0.5).max(1.0);
            let cx = frame.x as f32 + rx;
            let cy = frame.y as f32 + ry;
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            fill_filter_rows(&mut out, rw, |row, col| {
                let px = region.x as f32 + col as f32 + 0.5;
                let py = region.y as f32 + row as f32 + 0.5;
                let dx = px - cx;
                let dy = py - cy;
                let nx = dx / rx;
                let ny = dy / ry;
                let r = (nx * nx + ny * ny).sqrt();
                let scale = if r > 1e-4 && r <= 1.0 {
                    (r.powf(1.0 - amt * 0.6) / r).min(4.0)
                } else {
                    1.0
                };
                let sx = (cx + dx * scale - work_rect.x as f32)
                    .round()
                    .clamp(0.0, (ww - 1) as f32) as usize;
                let sy = (cy + dy * scale - work_rect.y as f32)
                    .round()
                    .clamp(0.0, (wh - 1) as f32) as usize;
                src_buf[sy * ww + sx]
            });
            out
        }
        FilterOp::Clouds { seed } => {
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                for col in 0..rw {
                    let dx = (region.x + col as i32) as f32;
                    let dy = (region.y + row as i32) as f32;
                    let v =
                        (0.5 + 0.5 * fbm_noise(dx * 0.015, dy * 0.015, seed, 5)).clamp(0.0, 1.0);
                    out[row * rw + col] = ColorF32::new(v, v, v, 1.0);
                }
            }
            out
        }
        FilterOp::DifferenceClouds { seed } => {
            let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
            for row in 0..rh {
                for col in 0..rw {
                    let dx = (region.x + col as i32) as f32;
                    let dy = (region.y + row as i32) as f32;
                    let n =
                        (0.5 + 0.5 * fbm_noise(dx * 0.015, dy * 0.015, seed, 5)).clamp(0.0, 1.0);
                    let p = src_buf[(oy_in_work + row) * ww + (ox_in_work + col)];
                    out[row * rw + col] =
                        ColorF32::new((p.r - n).abs(), (p.g - n).abs(), (p.b - n).abs(), p.a);
                }
            }
            out
        }
    };

    let has_sel = respect_selection && !doc.selection.is_empty();
    let layer_rect = PixelRect::new(region.x - offset_x, region.y - offset_y, region.w, region.h);

    if !respect_selection {
        // A non-destructive filter layer ignores the selection and is never committed, so the
        // filtered region is the whole result. Build only the tiles that cover it instead of
        // cloning the base grid and re-reading every pixel for a blend that would be an identity.
        let tiles: Vec<(TileCoord, Tile)> = layer_rect
            .covered_tiles()
            .collect::<Vec<_>>()
            .par_iter()
            .map(|&coord| {
                let overlap = layer_rect.intersect(coord.pixel_rect());
                let (ox, oy) = coord.pixel_origin();
                let mut tile = Tile::new_transparent();
                for ly in overlap.y..overlap.bottom() {
                    let ry = (ly + offset_y - region.y) as usize;
                    let ty = (ly - oy) as u32;
                    for lx in overlap.x..overlap.right() {
                        let rx = (lx + offset_x - region.x) as usize;
                        let tx = (lx - ox) as u32;
                        tile.set_pixel(tx, ty, filtered_region[ry * rw + rx].to_rgba8());
                    }
                }
                (coord, tile)
            })
            .collect();
        let mut out_tiles = TileGrid::new();
        for (coord, tile) in tiles {
            out_tiles.set_tile(coord, Some(Arc::new(tile)));
        }
        return (out_tiles, region, HashMap::new());
    }

    let mut out_tiles = base_tiles.clone();
    let mut before_map = HashMap::new();

    for coord in layer_rect.covered_tiles() {
        before_map.insert(coord, base_tiles.get_tile(coord).cloned());
        let overlap = layer_rect.intersect(coord.pixel_rect());
        let (ox, oy) = coord.pixel_origin();
        let tile_mut = out_tiles.get_tile_mut(coord);

        for ly in overlap.y..overlap.bottom() {
            let doc_y = ly + offset_y;
            let ry = (doc_y - region.y) as usize;
            let ty = (ly - oy) as u32;
            for lx in overlap.x..overlap.right() {
                let doc_x = lx + offset_x;
                let rx = (doc_x - region.x) as usize;
                let tx = (lx - ox) as u32;
                let rgba = if has_sel {
                    let sel_a = doc.selection.sample(doc_x, doc_y) as f32 / 255.0;
                    if sel_a <= 0.0 {
                        continue;
                    }
                    let orig = base_tiles.get_pixel(lx, ly).to_f32();
                    let f = filtered_region[ry * rw + rx];
                    ColorF32::new(
                        orig.r + (f.r - orig.r) * sel_a,
                        orig.g + (f.g - orig.g) * sel_a,
                        orig.b + (f.b - orig.b) * sel_a,
                        orig.a + (f.a - orig.a) * sel_a,
                    )
                    .to_rgba8()
                } else {
                    filtered_region[ry * rw + rx].to_rgba8()
                };
                tile_mut.set_pixel(tx, ty, rgba);
            }
        }
        out_tiles.prune_empty_tile(coord);
    }

    (out_tiles, region, before_map)
}

fn crop_work_to_region(
    work: &[ColorF32],
    ww: usize,
    ox: usize,
    oy: usize,
    rw: usize,
    rh: usize,
) -> Vec<ColorF32> {
    let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
    for row in 0..rh {
        let src_start = (oy + row) * ww + ox;
        out[row * rw..(row + 1) * rw].copy_from_slice(&work[src_start..src_start + rw]);
    }
    out
}

/// Per-row cache for sampling a below-stack grid during a native-resolution global filter band.
struct NativeSourceSampler<'a> {
    grid: &'a TileGrid,
    coord: Option<TileCoord>,
    tile: Option<Arc<Tile>>,
}

impl<'a> NativeSourceSampler<'a> {
    fn new(grid: &'a TileGrid) -> Self {
        Self {
            grid,
            coord: None,
            tile: None,
        }
    }

    #[inline]
    fn sample(&mut self, x: i32, y: i32) -> ColorF32 {
        let coord = TileCoord::from_pixel(x, y);
        if self.coord != Some(coord) {
            self.coord = Some(coord);
            self.tile = self.grid.get_tile(coord).cloned();
        }
        let Some(tile) = &self.tile else {
            return ColorF32::TRANSPARENT;
        };
        let (ox, oy) = coord.pixel_origin();
        tile.get_pixel((x - ox) as u32, (y - oy) as u32).to_f32()
    }
}

/// Evaluates one native-resolution band of a global-geometry filter directly from the below-stack
/// grid.
///
/// Above the compositor's filter-frame pixel budget this replaces a document-sized `src_buf` and
/// filtered frame: only the requested band is allocated, and source pixels are read on demand from
/// the sparse below grid. The band uses the same geometry and sampling rules as a whole-document
/// evaluation, so the committed pixels stay at the document's native resolution.
pub(crate) fn run_global_filter_region_native(
    doc: &CanvasDoc,
    base_tiles: &TileGrid,
    op: FilterOp,
    region: PixelRect,
    frame: PixelRect,
) -> Vec<ColorF32> {
    debug_assert!(op.needs_full_frame());
    let region = region.intersect(frame);
    if region.is_empty() {
        return Vec::new();
    }
    let rw = region.w as usize;
    let rh = region.h as usize;
    let mut out = vec![ColorF32::TRANSPARENT; rw * rh];
    let frame_x1 = (frame.right() - 1) as f32;
    let frame_y1 = (frame.bottom() - 1) as f32;
    let frame_x0 = frame.x as f32;
    let frame_y0 = frame.y as f32;

    let pixel = |row: usize, col: usize, src: &mut NativeSourceSampler<'_>| -> ColorF32 {
        let sample_x = |x: f32| x.round().clamp(frame_x0, frame_x1) as i32;
        let sample_y = |y: f32| y.round().clamp(frame_y0, frame_y1) as i32;
        match op {
            FilterOp::Pinch { amount } => {
                let amt = amount.clamp(-1.0, 1.0);
                let rx = (frame.w as f32 * 0.5).max(1.0);
                let ry = (frame.h as f32 * 0.5).max(1.0);
                let cx = frame.x as f32 + rx;
                let cy = frame.y as f32 + ry;
                let px = region.x as f32 + col as f32 + 0.5;
                let py = region.y as f32 + row as f32 + 0.5;
                let dx = px - cx;
                let dy = py - cy;
                let nx = dx / rx;
                let ny = dy / ry;
                let r = (nx * nx + ny * ny).sqrt();
                let scale = if r > 1e-4 && r <= 1.0 {
                    (r.powf(1.0 + amt * 0.9) / r).min(4.0)
                } else {
                    1.0
                };
                src.sample(sample_x(cx + dx * scale), sample_y(cy + dy * scale))
            }
            FilterOp::Twirl { angle_deg } => {
                let rx = (frame.w as f32 * 0.5).max(1.0);
                let ry = (frame.h as f32 * 0.5).max(1.0);
                let cx = frame.x as f32 + rx;
                let cy = frame.y as f32 + ry;
                let max_angle = angle_deg.to_radians();
                let px = region.x as f32 + col as f32 + 0.5;
                let py = region.y as f32 + row as f32 + 0.5;
                let dx = px - cx;
                let dy = py - cy;
                let r = ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt();
                let (sx, sy) = if r <= 1.0 {
                    let ang = max_angle * (1.0 - r).powi(2);
                    let (sa, ca) = ang.sin_cos();
                    let rx_ = dx * ca - dy * sa;
                    let ry_ = dx * sa + dy * ca;
                    (cx + rx_, cy + ry_)
                } else {
                    (px, py)
                };
                src.sample(sample_x(sx), sample_y(sy))
            }
            FilterOp::Spherize { amount } => {
                let amt = amount.clamp(-1.0, 1.0);
                let rx = (frame.w as f32 * 0.5).max(1.0);
                let ry = (frame.h as f32 * 0.5).max(1.0);
                let cx = frame.x as f32 + rx;
                let cy = frame.y as f32 + ry;
                let px = region.x as f32 + col as f32 + 0.5;
                let py = region.y as f32 + row as f32 + 0.5;
                let dx = px - cx;
                let dy = py - cy;
                let nx = dx / rx;
                let ny = dy / ry;
                let r = (nx * nx + ny * ny).sqrt();
                let scale = if r > 1e-4 && r <= 1.0 {
                    (r.powf(1.0 - amt * 0.6) / r).min(4.0)
                } else {
                    1.0
                };
                src.sample(sample_x(cx + dx * scale), sample_y(cy + dy * scale))
            }
            FilterOp::RadialBlur { amount, spin } => {
                let cx = doc.width as f32 * 0.5;
                let cy = doc.height as f32 * 0.5;
                let strength = amount.clamp(0.01, 1.0);
                let steps = 9_usize;
                let doc_y = (region.y + row as i32) as f32 + 0.5;
                let doc_x = (region.x + col as i32) as f32 + 0.5;
                let vx = doc_x - cx;
                let vy = doc_y - cy;
                let (mut r, mut g, mut b, mut a) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
                for s in 0..steps {
                    let t = (s as f32 / (steps - 1) as f32) - 0.5;
                    let (sx_doc, sy_doc) = if spin {
                        let ang = t * strength * 0.35;
                        let (sa, ca) = ang.sin_cos();
                        (cx + vx * ca - vy * sa, cy + vx * sa + vy * ca)
                    } else {
                        let scale = 1.0 + t * strength * 0.25;
                        (cx + vx * scale, cy + vy * scale)
                    };
                    let p = src.sample(sample_x(sx_doc), sample_y(sy_doc));
                    r += p.r * p.a;
                    g += p.g * p.a;
                    b += p.b * p.a;
                    a += p.a;
                }
                let inv = 1.0 / steps as f32;
                a *= inv;
                if a > 1e-6 {
                    ColorF32::new(
                        (r * inv / a).clamp(0.0, 1.0),
                        (g * inv / a).clamp(0.0, 1.0),
                        (b * inv / a).clamp(0.0, 1.0),
                        a.clamp(0.0, 1.0),
                    )
                } else {
                    ColorF32::TRANSPARENT
                }
            }
            _ => {
                debug_assert!(false, "only global-geometry filters use a native band");
                ColorF32::TRANSPARENT
            }
        }
    };

    if rw * rh >= TILE_PIXELS {
        out.par_chunks_mut(rw).enumerate().for_each(|(row, dst)| {
            let mut src = NativeSourceSampler::new(base_tiles);
            for (col, px) in dst.iter_mut().enumerate() {
                *px = pixel(row, col, &mut src);
            }
        });
    } else {
        let mut src = NativeSourceSampler::new(base_tiles);
        for (row, dst) in out.chunks_mut(rw).enumerate() {
            for (col, px) in dst.iter_mut().enumerate() {
                *px = pixel(row, col, &mut src);
            }
        }
    }
    out
}

pub fn apply_filter_preview(
    doc: &mut CanvasDoc,
    layer_id: LayerId,
    base_tiles: &TileGrid,
    op: FilterOp,
) {
    let Some(raster) = doc.layer(layer_id).and_then(|l| l.as_raster()) else {
        return;
    };
    let (ox, oy) = (raster.offset_x, raster.offset_y);
    let region = selection_region(doc);
    let bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let (new_tiles, region, _) =
        run_filter_region(doc, base_tiles, ox, oy, op, region, region, bounds, true);
    if let Some(l) = doc.layer_mut(layer_id)
        && let Some(r) = l.as_raster_mut()
    {
        r.tiles = new_tiles;
    }
    doc.dirty.mark_rect(region);
}

pub fn apply_filter_commit(doc: &mut CanvasDoc, layer_id: LayerId, op: FilterOp) -> bool {
    let Some(raster) = doc.layer(layer_id).and_then(|l| l.as_raster()) else {
        return false;
    };
    let base_tiles = raster.tiles.clone();
    let (ox, oy) = (raster.offset_x, raster.offset_y);
    let region = selection_region(doc);
    let bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let (new_tiles, region, before_map) =
        run_filter_region(doc, &base_tiles, ox, oy, op, region, region, bounds, true);
    if before_map.is_empty() {
        return false;
    }
    let mut after_map = HashMap::with_capacity(before_map.len());
    for &coord in before_map.keys() {
        after_map.insert(coord, new_tiles.get_tile(coord).cloned());
    }
    if let Some(l) = doc.layer_mut(layer_id)
        && let Some(r) = l.as_raster_mut()
    {
        r.tiles = new_tiles;
    }
    doc.dirty.mark_rect(region);
    doc.history.push(HistoryEntry {
        label: op.label().to_string(),
        action: HistoryAction::TileEdit(LayerTileDiff {
            layer_id,
            before: before_map,
            after: after_map,
        }),
        dirty_rect: region,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::ColorRgba8;

    #[test]
    fn high_pass_uniform_gives_mid_gray_and_median_removes_spike() {
        let mut doc = CanvasDoc::new_blank(
            "Filt",
            32,
            32,
            Some(ColorRgba8::from_rgba(40, 120, 200, 255)),
        );
        let lid = doc.active_layer_id;

        assert!(apply_filter_commit(
            &mut doc,
            lid,
            FilterOp::HighPass { radius: 3.0 }
        ));
        let hp = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(16, 16);
        assert!(
            (hp.r as i32 - 128).abs() <= 2
                && (hp.g as i32 - 128).abs() <= 2
                && (hp.b as i32 - 128).abs() <= 2,
            "uniform HighPass must produce mid-gray 128, got {hp:?}"
        );

        assert!(doc.undo());
        // Add a single white salt spike at (16, 16) -> Median(radius=1) cleans it back to (40,120,200).
        doc.layer_mut(lid)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .set_pixel(16, 16, ColorRgba8::WHITE);

        assert!(apply_filter_commit(
            &mut doc,
            lid,
            FilterOp::Median { radius: 1 }
        ));
        let cleaned = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(16, 16);
        assert_eq!(cleaned, ColorRgba8::from_rgba(40, 120, 200, 255));
    }

    #[test]
    fn new_filters_mosaic_emboss_vignette() {
        let mut doc = CanvasDoc::new_blank(
            "NF",
            32,
            32,
            Some(ColorRgba8::from_rgba(120, 120, 120, 255)),
        );
        let lid = doc.active_layer_id;
        doc.layer_mut(lid)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .set_pixel(0, 0, ColorRgba8::from_rgba(240, 0, 0, 255));
        assert!(apply_filter_commit(
            &mut doc,
            lid,
            FilterOp::PixelateMosaic { cell_size: 8 }
        ));
        let p0 = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(0, 0);
        let p7 = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(7, 7);
        assert_eq!(p0, p7, "Mosaic cell pixels should match");

        assert!(doc.undo());
        assert!(apply_filter_commit(
            &mut doc,
            lid,
            FilterOp::Emboss {
                angle_deg: 135.0,
                height: 1,
                amount: 1.0
            }
        ));
        let flat = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(20, 20);
        assert!((flat.r as i32 - 128).abs() <= 2);

        assert!(doc.undo());
        assert!(apply_filter_commit(
            &mut doc,
            lid,
            FilterOp::Vignette {
                amount: -0.75,
                midpoint: 0.3
            }
        ));
        let center = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(16, 16);
        let corner = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(0, 0);
        assert!(corner.g < center.g);
    }
}
