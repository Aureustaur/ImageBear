//! Deterministic Image Adjustments with live preview, histogram, and CoW undo commits.

use std::collections::HashMap;
use std::sync::Arc;

use crate::color::ColorF32;
use crate::document::CanvasDoc;
use crate::history::{HistoryAction, HistoryEntry, LayerTileDiff};
use crate::layer::LayerId;
use crate::tile::{PixelRect, Tile, TileCoord, TileGrid};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AdjustmentOp {
    BrightnessContrast {
        brightness: f32, // -1.0..=1.0
        contrast: f32,   // -1.0..=1.0
    },
    Levels {
        in_black: f32,  // 0.0..=1.0
        in_white: f32,  // 0.0..=1.0
        gamma: f32,     // 0.1..=5.0
        out_black: f32, // 0.0..=1.0
        out_white: f32, // 0.0..=1.0
    },
    Curves {
        points: Vec<[f32; 2]>,
    },
    Exposure {
        exposure: f32, // -4.0..=4.0 EV
        offset: f32,   // -0.5..=0.5
        gamma: f32,    // 0.1..=5.0
    },
    HueSaturation {
        hue_deg: f32,    // -180.0..=180.0
        saturation: f32, // -1.0..=1.0
        lightness: f32,  // -1.0..=1.0
    },
    ColorBalance {
        cyan_red: f32,      // -1.0..=1.0
        magenta_green: f32, // -1.0..=1.0
        yellow_blue: f32,   // -1.0..=1.0
    },
    Vibrance {
        vibrance: f32,   // -1.0..=1.0
        saturation: f32, // -1.0..=1.0
    },
    BlackAndWhite {
        r: f32,
        g: f32,
        b: f32,
    },
    Invert,
    Desaturate,
    Threshold {
        level: u8,
    },
    Posterize {
        levels: u8,
    },
    /// CS6 Photo Filter: tints toward a color at `density` (0..=1).
    PhotoFilter {
        color: [u8; 3],
        density: f32,
        preserve_luminosity: bool,
    },
    /// Per-channel input mixing matrix used for conversions and creative grading.
    ChannelMixer {
        rr: f32,
        rg: f32,
        rb: f32,
        gr: f32,
        gg: f32,
        gb: f32,
        br: f32,
        bg: f32,
        bb: f32,
        monochrome: bool,
    },
    /// Maps luminance through a three-stop gradient.
    GradientMap {
        shadow: [u8; 3],
        mid: [u8; 3],
        highlight: [u8; 3],
        mid_pos: f32,
    },
    /// Lifts shadows and recovers highlights with smooth luminance masks.
    ShadowsHighlights {
        shadows: f32,
        highlights: f32,
        tonal_width: f32,
    },
}

impl AdjustmentOp {
    /// Precomputed 256-entry LUT for `Curves`; other operations evaluate directly.
    pub fn curve_lut(&self) -> Option<[f32; 256]> {
        match self {
            Self::Curves { points } => Some(build_curve_lut(points)),
            _ => None,
        }
    }

    pub const fn label(&self) -> &'static str {
        match self {
            Self::BrightnessContrast { .. } => "Brightness/Contrast",
            Self::Levels { .. } => "Levels",
            Self::Curves { .. } => "Curves",
            Self::Exposure { .. } => "Exposure",
            Self::HueSaturation { .. } => "Hue/Saturation",
            Self::ColorBalance { .. } => "Color Balance",
            Self::Vibrance { .. } => "Vibrance",
            Self::BlackAndWhite { .. } => "Black & White",
            Self::Invert => "Invert",
            Self::Desaturate => "Desaturate",
            Self::Threshold { .. } => "Threshold",
            Self::Posterize { .. } => "Posterize",
            Self::PhotoFilter { .. } => "Photo Filter",
            Self::ChannelMixer { .. } => "Channel Mixer",
            Self::GradientMap { .. } => "Gradient Map",
            Self::ShadowsHighlights { .. } => "Shadows/Highlights",
        }
    }
}

/// Computes a 256-bin luminance histogram for the active raster layer inside the document.
pub fn compute_layer_histogram(doc: &CanvasDoc, layer_id: LayerId) -> [u32; 256] {
    let mut bins = [0_u32; 256];
    let Some(raster) = doc.layer(layer_id).and_then(|l| l.as_raster()) else {
        return bins;
    };
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let layer_rect = PixelRect::new(
        doc_bounds.x - raster.offset_x,
        doc_bounds.y - raster.offset_y,
        doc_bounds.w,
        doc_bounds.h,
    );
    for coord in layer_rect.covered_tiles() {
        let Some(tile) = raster.tiles.get_tile(coord) else {
            continue;
        };
        let overlap = layer_rect.intersect(coord.pixel_rect());
        let (ox, oy) = coord.pixel_origin();
        for ly in overlap.y..overlap.bottom() {
            let ty = (ly - oy) as u32;
            for lx in overlap.x..overlap.right() {
                let tx = (lx - ox) as u32;
                let px = tile.get_pixel(tx, ty);
                if px.a == 0 {
                    continue;
                }
                let luma = (0.299 * px.r as f32 + 0.587 * px.g as f32 + 0.114 * px.b as f32)
                    .round()
                    .clamp(0.0, 255.0) as usize;
                bins[luma] += 1;
            }
        }
    }
    bins
}

/// Builds a 256-entry monotone piecewise-cubic Hermite curve LUT from sorted `[x, y]` control points.
pub fn build_curve_lut(points: &[[f32; 2]]) -> [f32; 256] {
    let mut pts = points.to_vec();
    if pts.is_empty() {
        pts = vec![[0.0, 0.0], [1.0, 1.0]];
    }
    for p in &mut pts {
        p[0] = p[0].clamp(0.0, 1.0);
        p[1] = p[1].clamp(0.0, 1.0);
    }
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if pts[0][0] > 0.0 {
        pts.insert(0, [0.0, pts[0][1]]);
    }
    if pts.last().unwrap()[0] < 1.0 {
        let last_y = pts.last().unwrap()[1];
        pts.push([1.0, last_y]);
    }

    let mut lut = [0.0_f32; 256];
    let n = pts.len();
    if n == 1 {
        lut.fill(pts[0][1]);
        return lut;
    }

    // Fritsch-Carlson monotone slopes
    let mut d = vec![0.0_f32; n - 1];
    for i in 0..n - 1 {
        let dx = (pts[i + 1][0] - pts[i][0]).max(1e-5);
        d[i] = (pts[i + 1][1] - pts[i][1]) / dx;
    }
    let mut m = vec![0.0_f32; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for i in 1..n - 1 {
        if d[i - 1] * d[i] <= 0.0 {
            m[i] = 0.0;
        } else {
            m[i] = 0.5 * (d[i - 1] + d[i]);
        }
    }
    for i in 0..n - 1 {
        if d[i].abs() < 1e-6 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
        } else {
            let a = m[i] / d[i];
            let b = m[i + 1] / d[i];
            let s = a * a + b * b;
            if s > 9.0 {
                let tau = 3.0 / s.sqrt();
                m[i] = tau * a * d[i];
                m[i + 1] = tau * b * d[i];
            }
        }
    }

    for (xi, slot) in lut.iter_mut().enumerate() {
        let x = xi as f32 / 255.0;
        let mut seg = n - 2;
        for i in 0..n - 1 {
            if x <= pts[i + 1][0] {
                seg = i;
                break;
            }
        }
        let h = (pts[seg + 1][0] - pts[seg][0]).max(1e-5);
        let t = ((x - pts[seg][0]) / h).clamp(0.0, 1.0);
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        let y = h00 * pts[seg][1] + h10 * h * m[seg] + h01 * pts[seg + 1][1] + h11 * h * m[seg + 1];
        *slot = y.clamp(0.0, 1.0);
    }
    lut
}

fn eval_curve_lut(lut: &[f32; 256], v: f32) -> f32 {
    let f = v.clamp(0.0, 1.0) * 255.0;
    let i0 = (f.floor() as usize).min(255);
    let i1 = (i0 + 1).min(255);
    let t = f - i0 as f32;
    lut[i0] + (lut[i1] - lut[i0]) * t
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min).max(1e-6)
    } else {
        d / (max + min).max(1e-6)
    };
    let mut h = if (max - r).abs() < 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 1e-6 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    (
        hue_to_rgb(p, q, h + 1.0 / 3.0).clamp(0.0, 1.0),
        hue_to_rgb(p, q, h).clamp(0.0, 1.0),
        hue_to_rgb(p, q, h - 1.0 / 3.0).clamp(0.0, 1.0),
    )
}

#[inline]
pub fn apply_adjustment_pixel(
    c: ColorF32,
    op: &AdjustmentOp,
    curve_lut: Option<&[f32; 256]>,
) -> ColorF32 {
    if c.a <= 0.0 {
        return c;
    }
    let (mut r, mut g, mut b) = (c.r, c.g, c.b);
    match op {
        AdjustmentOp::BrightnessContrast {
            brightness,
            contrast,
        } => {
            let factor = if *contrast >= 0.0 {
                1.0 / (1.0 - contrast.clamp(-0.99, 0.99))
            } else {
                1.0 + contrast.clamp(-1.0, 0.0)
            };
            r = ((r + *brightness - 0.5) * factor + 0.5).clamp(0.0, 1.0);
            g = ((g + *brightness - 0.5) * factor + 0.5).clamp(0.0, 1.0);
            b = ((b + *brightness - 0.5) * factor + 0.5).clamp(0.0, 1.0);
        }
        AdjustmentOp::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => {
            let span = (*in_white - *in_black).max(1e-4);
            let inv_g = 1.0 / gamma.clamp(0.1, 5.0);
            let map_ch = |v: f32| -> f32 {
                let n = ((v - *in_black) / span).clamp(0.0, 1.0).powf(inv_g);
                (*out_black + n * (*out_white - *out_black)).clamp(0.0, 1.0)
            };
            r = map_ch(r);
            g = map_ch(g);
            b = map_ch(b);
        }
        AdjustmentOp::Curves { .. } => {
            if let Some(lut) = curve_lut {
                r = eval_curve_lut(lut, r);
                g = eval_curve_lut(lut, g);
                b = eval_curve_lut(lut, b);
            }
        }
        AdjustmentOp::Exposure {
            exposure,
            offset,
            gamma,
        } => {
            let mul = 2.0_f32.powf(*exposure);
            let inv_g = 1.0 / gamma.clamp(0.1, 5.0);
            r = (r * mul + *offset).clamp(0.0, 1.0).powf(inv_g);
            g = (g * mul + *offset).clamp(0.0, 1.0).powf(inv_g);
            b = (b * mul + *offset).clamp(0.0, 1.0).powf(inv_g);
        }
        AdjustmentOp::HueSaturation {
            hue_deg,
            saturation,
            lightness,
        } => {
            let (h, s, l) = rgb_to_hsl(r, g, b);
            let nh = (h + *hue_deg / 360.0).rem_euclid(1.0);
            let ns =
                (s + *saturation * if *saturation > 0.0 { 1.0 - s } else { s }).clamp(0.0, 1.0);
            (r, g, b) = hsl_to_rgb(nh, ns, l);
            if *lightness >= 0.0 {
                r += (1.0 - r) * *lightness;
                g += (1.0 - g) * *lightness;
                b += (1.0 - b) * *lightness;
            } else {
                let k = 1.0 + *lightness;
                r *= k;
                g *= k;
                b *= k;
            }
        }
        AdjustmentOp::ColorBalance {
            cyan_red,
            magenta_green,
            yellow_blue,
        } => {
            r = (r + cyan_red * 0.5).clamp(0.0, 1.0);
            g = (g + magenta_green * 0.5).clamp(0.0, 1.0);
            b = (b + yellow_blue * 0.5).clamp(0.0, 1.0);
        }
        AdjustmentOp::Vibrance {
            vibrance,
            saturation,
        } => {
            let max = r.max(g).max(b);
            let avg = (r + g + b) / 3.0;
            let amt = *vibrance * (1.0 - (max - avg).abs() * 2.0).max(0.0) + *saturation;
            let l = 0.299 * r + 0.587 * g + 0.114 * b;
            let scale = (1.0 + amt).max(0.0);
            r = (l + (r - l) * scale).clamp(0.0, 1.0);
            g = (l + (g - l) * scale).clamp(0.0, 1.0);
            b = (l + (b - l) * scale).clamp(0.0, 1.0);
        }
        AdjustmentOp::BlackAndWhite {
            r: wr,
            g: wg,
            b: wb,
        } => {
            let sum = (wr + wg + wb).max(1e-4);
            let l = ((r * wr + g * wg + b * wb) / sum).clamp(0.0, 1.0);
            r = l;
            g = l;
            b = l;
        }
        AdjustmentOp::Invert => {
            r = 1.0 - r;
            g = 1.0 - g;
            b = 1.0 - b;
        }
        AdjustmentOp::Desaturate => {
            let l = 0.5 * (r.max(g).max(b) + r.min(g).min(b));
            r = l;
            g = l;
            b = l;
        }
        AdjustmentOp::Threshold { level } => {
            let t = *level as f32 / 255.0;
            let l = 0.299 * r + 0.587 * g + 0.114 * b;
            let v = if l >= t { 1.0 } else { 0.0 };
            r = v;
            g = v;
            b = v;
        }
        AdjustmentOp::Posterize { levels } => {
            let n = (*levels).max(2) as f32 - 1.0;
            r = (r * n).round() / n;
            g = (g * n).round() / n;
            b = (b * n).round() / n;
        }
        AdjustmentOp::PhotoFilter {
            color,
            density,
            preserve_luminosity,
        } => {
            let d = density.clamp(0.0, 1.0);
            let (fr, fg, fb) = (
                color[0] as f32 / 255.0,
                color[1] as f32 / 255.0,
                color[2] as f32 / 255.0,
            );
            let before_luma = 0.299 * r + 0.587 * g + 0.114 * b;
            r = r * (1.0 - d) + fr * d;
            g = g * (1.0 - d) + fg * d;
            b = b * (1.0 - d) + fb * d;
            if *preserve_luminosity {
                let after_luma = 0.299 * r + 0.587 * g + 0.114 * b;
                if after_luma > 1e-4 {
                    let scale = before_luma / after_luma;
                    r *= scale;
                    g *= scale;
                    b *= scale;
                }
            }
        }
        AdjustmentOp::ChannelMixer {
            rr,
            rg,
            rb,
            gr,
            gg,
            gb,
            br,
            bg,
            bb,
            monochrome,
        } => {
            let (or, og, ob) = (r, g, b);
            let nr = (rr * or + rg * og + rb * ob).clamp(0.0, 1.0);
            let ng = (gr * or + gg * og + gb * ob).clamp(0.0, 1.0);
            let nb = (br * or + bg * og + bb * ob).clamp(0.0, 1.0);
            if *monochrome {
                let l = (0.299 * nr + 0.587 * ng + 0.114 * nb).clamp(0.0, 1.0);
                r = l;
                g = l;
                b = l;
            } else {
                r = nr;
                g = ng;
                b = nb;
            }
        }
        AdjustmentOp::GradientMap {
            shadow,
            mid,
            highlight,
            mid_pos,
        } => {
            let l = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0);
            let pos = mid_pos.clamp(0.02, 0.98);
            let (a, c, t) = if l <= pos {
                (shadow, mid, l / pos)
            } else {
                (mid, highlight, (l - pos) / (1.0 - pos))
            };
            r = (a[0] as f32 + (c[0] as f32 - a[0] as f32) * t) / 255.0;
            g = (a[1] as f32 + (c[1] as f32 - a[1] as f32) * t) / 255.0;
            b = (a[2] as f32 + (c[2] as f32 - a[2] as f32) * t) / 255.0;
        }
        AdjustmentOp::ShadowsHighlights {
            shadows,
            highlights,
            tonal_width,
        } => {
            let l = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0);
            let tw = tonal_width.clamp(0.1, 1.0);
            let smooth = |t: f32| {
                let t = t.clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            };
            let shadow_mask = smooth(1.0 - l / tw);
            let highlight_mask = smooth((l - (1.0 - tw)) / tw);
            let lift = shadows.clamp(-1.0, 1.0) * shadow_mask;
            let recover = highlights.clamp(-1.0, 1.0) * highlight_mask;
            let apply = |c: f32| -> f32 {
                let c = if lift >= 0.0 {
                    c + lift * (1.0 - c)
                } else {
                    c * (1.0 + lift)
                };
                if recover >= 0.0 {
                    c + recover * (1.0 - c)
                } else {
                    c * (1.0 + recover)
                }
            };
            r = apply(r);
            g = apply(g);
            b = apply(b);
        }
    }
    ColorF32::new(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0), c.a)
}

fn transform_tiles_from_base(
    doc: &CanvasDoc,
    base_tiles: &TileGrid,
    offset_x: i32,
    offset_y: i32,
    op: &AdjustmentOp,
) -> (TileGrid, PixelRect, HashMap<TileCoord, Option<Arc<Tile>>>) {
    let curve_lut = match op {
        AdjustmentOp::Curves { points } => Some(build_curve_lut(points)),
        _ => None,
    };

    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let region = if doc.selection.is_empty() {
        doc_bounds
    } else {
        doc.selection.bounds().intersect(doc_bounds)
    };
    let has_sel = !doc.selection.is_empty();

    let mut out_tiles = base_tiles.clone();
    let mut before_map = HashMap::new();
    let layer_rect = PixelRect::new(region.x - offset_x, region.y - offset_y, region.w, region.h);

    for coord in layer_rect.covered_tiles() {
        let Some(base_tile) = base_tiles.get_tile(coord) else {
            continue;
        };
        before_map.insert(coord, Some(Arc::clone(base_tile)));
        let overlap = layer_rect.intersect(coord.pixel_rect());
        let (ox, oy) = coord.pixel_origin();
        let tile_mut = out_tiles.get_tile_mut(coord);

        for ly in overlap.y..overlap.bottom() {
            let doc_y = ly + offset_y;
            let ty = (ly - oy) as u32;
            for lx in overlap.x..overlap.right() {
                let doc_x = lx + offset_x;
                let tx = (lx - ox) as u32;
                let orig = base_tile.get_pixel(tx, ty).to_f32();
                if orig.a <= 0.0 {
                    continue;
                }
                let sel_a = if has_sel {
                    doc.selection.sample(doc_x, doc_y) as f32 / 255.0
                } else {
                    1.0
                };
                if sel_a <= 0.0 {
                    continue;
                }
                let adj = apply_adjustment_pixel(orig, op, curve_lut.as_ref());
                let blended = ColorF32::new(
                    orig.r + (adj.r - orig.r) * sel_a,
                    orig.g + (adj.g - orig.g) * sel_a,
                    orig.b + (adj.b - orig.b) * sel_a,
                    orig.a,
                );
                tile_mut.set_pixel(tx, ty, blended.to_rgba8());
            }
        }
    }

    (out_tiles, region, before_map)
}

/// Applies an adjustment preview from `base_tiles` onto `layer_id` without pushing history.
pub fn apply_adjustment_preview(
    doc: &mut CanvasDoc,
    layer_id: LayerId,
    base_tiles: &TileGrid,
    op: &AdjustmentOp,
) {
    let Some(raster) = doc.layer(layer_id).and_then(|l| l.as_raster()) else {
        return;
    };
    let (ox, oy) = (raster.offset_x, raster.offset_y);
    let (new_tiles, region, _) = transform_tiles_from_base(doc, base_tiles, ox, oy, op);
    if let Some(l) = doc.layer_mut(layer_id)
        && let Some(r) = l.as_raster_mut()
    {
        r.tiles = new_tiles;
    }
    doc.dirty.mark_rect(region);
}

/// Applies `op` to `layer_id` and records a single CoW `LayerTileDiff` history entry.
pub fn apply_adjustment_commit(doc: &mut CanvasDoc, layer_id: LayerId, op: &AdjustmentOp) -> bool {
    let Some(raster) = doc.layer(layer_id).and_then(|l| l.as_raster()) else {
        return false;
    };
    let base_tiles = raster.tiles.clone();
    let (ox, oy) = (raster.offset_x, raster.offset_y);
    let (new_tiles, region, before_map) = transform_tiles_from_base(doc, &base_tiles, ox, oy, op);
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
    fn adjustments_invert_threshold_posterize_and_curves() {
        let mut doc = CanvasDoc::new_blank(
            "Adj",
            16,
            16,
            Some(ColorRgba8::from_rgba(60, 120, 200, 255)),
        );
        let lid = doc.active_layer_id;

        assert!(apply_adjustment_commit(
            &mut doc,
            lid,
            &AdjustmentOp::Invert
        ));
        let inv = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(4, 4);
        assert_eq!(inv, ColorRgba8::from_rgba(195, 135, 55, 255));

        assert!(doc.undo());
        let orig = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(4, 4);
        assert_eq!(orig, ColorRgba8::from_rgba(60, 120, 200, 255));

        let hist = compute_layer_histogram(&doc, lid);
        let total: u32 = hist.iter().sum();
        assert_eq!(total, 256);

        let lut = build_curve_lut(&[[0.0, 0.0], [0.5, 0.75], [1.0, 1.0]]);
        assert!((lut[0] - 0.0).abs() < 1e-4);
        assert!((lut[128] - 0.75).abs() < 0.02);
        assert!((lut[255] - 1.0).abs() < 1e-4);

        assert!(apply_adjustment_commit(
            &mut doc,
            lid,
            &AdjustmentOp::Threshold { level: 120 }
        ));
        let th = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(4, 4);
        // Luma of (60,120,200) is ~111 < 120 -> black
        assert_eq!(th, ColorRgba8::BLACK);
    }
}
