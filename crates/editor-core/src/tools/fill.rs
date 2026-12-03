//! Gradient (Linear, Radial, Angle, Reflected, Diamond) and Paint Bucket tools.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::blend::{BlendMode, blend_pixel_at};
use crate::color::ColorF32;
use crate::document::CanvasDoc;
use crate::history::{HistoryAction, HistoryEntry, LayerTileDiff};
use crate::tile::{PixelRect, Tile, TileCoord};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FillToolMode {
    Gradient,
    PaintBucket,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GradientType {
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

impl GradientType {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Radial => "Radial",
            Self::Angle => "Angle",
            Self::Reflected => "Reflected",
            Self::Diamond => "Diamond",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GradientSettings {
    pub mode: FillToolMode,
    pub gradient_type: GradientType,
    pub opacity: f32,
    pub reverse: bool,
    pub fg_to_transparent: bool,
    pub bucket_tolerance: u8,
    pub bucket_contiguous: bool,
}

impl Default for GradientSettings {
    fn default() -> Self {
        Self {
            mode: FillToolMode::PaintBucket,
            gradient_type: GradientType::Linear,
            opacity: 1.0,
            reverse: false,
            fg_to_transparent: false,
            bucket_tolerance: 32,
            bucket_contiguous: true,
        }
    }
}

/// Applies a 2-stop gradient from `start` to `end` onto the active raster layer.
pub fn apply_gradient(
    doc: &mut CanvasDoc,
    start: (f32, f32),
    end: (f32, f32),
    settings: GradientSettings,
) -> bool {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-2 {
        return false;
    }
    let len = len_sq.sqrt();

    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let region = if doc.selection.is_empty() {
        doc_bounds
    } else {
        doc.selection.bounds().intersect(doc_bounds)
    };
    if region.is_empty() {
        return false;
    }

    let fg = doc.foreground.to_f32();
    let bg = if settings.fg_to_transparent {
        ColorF32::new(fg.r, fg.g, fg.b, 0.0)
    } else {
        doc.background.to_f32()
    };
    let (c0, c1) = if settings.reverse { (bg, fg) } else { (fg, bg) };
    let opacity = settings.opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return false;
    }

    let linear_blending = doc.linear_blending;
    let has_sel = !doc.selection.is_empty();
    let sel_clone = if has_sel {
        Some(doc.selection.clone())
    } else {
        None
    };

    let layer_id = doc.active_layer_id;
    let Some(layer) = doc.layer_mut(layer_id) else {
        return false;
    };
    let lock_alpha = layer.lock_alpha;
    let Some(raster) = layer.as_raster_mut() else {
        return false;
    };
    let ox = raster.offset_x;
    let oy = raster.offset_y;

    let layer_rect = PixelRect::new(region.x - ox, region.y - oy, region.w, region.h);
    let mut before_tiles: HashMap<TileCoord, Option<Arc<Tile>>> = HashMap::new();

    for coord in layer_rect.covered_tiles() {
        before_tiles.insert(coord, raster.tiles.get_tile(coord).cloned());
        let overlap = layer_rect.intersect(coord.pixel_rect());
        let (lox, loy) = coord.pixel_origin();
        let tile_mut = raster.tiles.get_tile_mut(coord);

        for ly in overlap.y..overlap.bottom() {
            let doc_y = ly + oy;
            let py = doc_y as f32 + 0.5;
            let ty = (ly - loy) as u32;
            for lx in overlap.x..overlap.right() {
                let doc_x = lx + ox;
                let px = doc_x as f32 + 0.5;
                let sel_a = match &sel_clone {
                    Some(s) => s.sample(doc_x, doc_y) as f32 / 255.0,
                    None => 1.0,
                };
                if sel_a <= 0.0 {
                    continue;
                }

                let tx = (lx - lox) as u32;
                let orig = tile_mut.get_pixel(tx, ty).to_f32();
                if lock_alpha && orig.a <= 0.0 {
                    continue;
                }

                let vx = px - start.0;
                let vy = py - start.1;
                let t = match settings.gradient_type {
                    GradientType::Linear => ((vx * dx + vy * dy) / len_sq).clamp(0.0, 1.0),
                    GradientType::Radial => ((vx * vx + vy * vy).sqrt() / len).clamp(0.0, 1.0),
                    GradientType::Angle => {
                        let base_ang = dy.atan2(dx);
                        let pix_ang = vy.atan2(vx);
                        let diff = (pix_ang - base_ang).rem_euclid(std::f32::consts::TAU);
                        (diff / std::f32::consts::TAU).clamp(0.0, 1.0)
                    }
                    GradientType::Reflected => ((vx * dx + vy * dy).abs() / len_sq).clamp(0.0, 1.0),
                    GradientType::Diamond => {
                        let ux = dx / len;
                        let uy = dy / len;
                        let rx = (vx * ux + vy * uy).abs();
                        let ry = (-vx * uy + vy * ux).abs();
                        ((rx + ry) / len).clamp(0.0, 1.0)
                    }
                };

                let mut grad_col = ColorF32::new(
                    c0.r + (c1.r - c0.r) * t,
                    c0.g + (c1.g - c0.g) * t,
                    c0.b + (c1.b - c0.b) * t,
                    c0.a + (c1.a - c0.a) * t,
                );
                grad_col.a *= opacity * sel_a;
                let mut blended = blend_pixel_at(
                    orig,
                    grad_col,
                    BlendMode::Normal,
                    linear_blending,
                    doc_x,
                    doc_y,
                );
                if lock_alpha {
                    blended.a = orig.a;
                }
                tile_mut.set_pixel(tx, ty, blended.to_rgba8());
            }
        }
    }

    let mut after_tiles = HashMap::with_capacity(before_tiles.len());
    for &coord in before_tiles.keys() {
        raster.tiles.prune_empty_tile(coord);
        after_tiles.insert(coord, raster.tiles.get_tile(coord).cloned());
    }

    doc.dirty.mark_rect(region);
    doc.history.push(HistoryEntry {
        label: format!("Gradient ({})", settings.gradient_type.label()),
        action: HistoryAction::TileEdit(LayerTileDiff {
            layer_id,
            before: before_tiles,
            after: after_tiles,
        }),
        dirty_rect: region,
    });
    true
}

/// Applies tolerance-based Paint Bucket flood fill onto the active raster layer.
pub fn apply_paint_bucket(
    doc: &mut CanvasDoc,
    start_x: i32,
    start_y: i32,
    settings: GradientSettings,
) -> bool {
    if start_x < 0 || start_y < 0 || start_x >= doc.width as i32 || start_y >= doc.height as i32 {
        return false;
    }
    if !doc.selection.is_empty() && doc.selection.sample(start_x, start_y) == 0 {
        return false;
    }

    let opacity = settings.opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return false;
    }

    let w = doc.width as usize;
    let h = doc.height as usize;
    let tol = settings.bucket_tolerance as i32;
    let linear_blending = doc.linear_blending;
    let mut fill_col = doc.foreground.to_f32();
    fill_col.a *= opacity;

    let has_sel = !doc.selection.is_empty();
    let sel_clone = if has_sel {
        Some(doc.selection.clone())
    } else {
        None
    };

    let layer_id = doc.active_layer_id;
    let Some(layer) = doc.layer_mut(layer_id) else {
        return false;
    };
    let lock_alpha = layer.lock_alpha;
    let Some(raster) = layer.as_raster_mut() else {
        return false;
    };
    let ox = raster.offset_x;
    let oy = raster.offset_y;

    let seed = raster.tiles.get_pixel(start_x - ox, start_y - oy);
    if lock_alpha && seed.a == 0 {
        return false;
    }

    let matches = |c: crate::color::ColorRgba8| -> bool {
        (c.r as i32 - seed.r as i32).abs() <= tol
            && (c.g as i32 - seed.g as i32).abs() <= tol
            && (c.b as i32 - seed.b as i32).abs() <= tol
            && (c.a as i32 - seed.a as i32).abs() <= tol
    };

    let mut targets = Vec::new();
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    if settings.bucket_contiguous {
        let mut visited = vec![false; w * h];
        let mut queue = VecDeque::new();
        visited[start_y as usize * w + start_x as usize] = true;
        queue.push_back((start_x, start_y));

        while let Some((cx, cy)) = queue.pop_front() {
            if let Some(s) = &sel_clone
                && s.sample(cx, cy) == 0
            {
                continue;
            }
            let px = raster.tiles.get_pixel(cx - ox, cy - oy);
            if !matches(px) {
                continue;
            }
            targets.push((cx, cy));
            min_x = min_x.min(cx);
            min_y = min_y.min(cy);
            max_x = max_x.max(cx);
            max_y = max_y.max(cy);

            for (nx, ny) in [(cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)] {
                if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                    let idx = ny as usize * w + nx as usize;
                    if !visited[idx] {
                        visited[idx] = true;
                        queue.push_back((nx, ny));
                    }
                }
            }
        }
    } else {
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                if let Some(s) = &sel_clone
                    && s.sample(x, y) == 0
                {
                    continue;
                }
                let px = raster.tiles.get_pixel(x - ox, y - oy);
                if matches(px) {
                    targets.push((x, y));
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
    }

    if targets.is_empty() {
        return false;
    }

    let dirty_rect = PixelRect::new(
        min_x,
        min_y,
        (max_x - min_x + 1) as u32,
        (max_y - min_y + 1) as u32,
    );

    let mut before_tiles: HashMap<TileCoord, Option<Arc<Tile>>> = HashMap::new();
    for &(dx, dy) in &targets {
        let lx = dx - ox;
        let ly = dy - oy;
        let coord = TileCoord::from_pixel(lx, ly);
        if let std::collections::hash_map::Entry::Vacant(e) = before_tiles.entry(coord) {
            e.insert(raster.tiles.get_tile(coord).cloned());
        }
        let orig = raster.tiles.get_pixel(lx, ly).to_f32();
        if lock_alpha && orig.a <= 0.0 {
            continue;
        }
        let sel_a = match &sel_clone {
            Some(s) => s.sample(dx, dy) as f32 / 255.0,
            None => 1.0,
        };
        let mut src = fill_col;
        src.a *= sel_a;
        let mut blended = blend_pixel_at(orig, src, BlendMode::Normal, linear_blending, dx, dy);
        if lock_alpha {
            blended.a = orig.a;
        }
        raster.tiles.set_pixel(lx, ly, blended.to_rgba8());
    }

    let mut after_tiles = HashMap::with_capacity(before_tiles.len());
    for &coord in before_tiles.keys() {
        raster.tiles.prune_empty_tile(coord);
        after_tiles.insert(coord, raster.tiles.get_tile(coord).cloned());
    }

    doc.dirty.mark_rect(dirty_rect);
    doc.history.push(HistoryEntry {
        label: "Paint Bucket".to_string(),
        action: HistoryAction::TileEdit(LayerTileDiff {
            layer_id,
            before: before_tiles,
            after: after_tiles,
        }),
        dirty_rect,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::ColorRgba8;
    use crate::selection::{MarqueeMode, SelectionOp};

    #[test]
    fn linear_and_radial_gradients_with_selection_clipping() {
        let mut doc = CanvasDoc::new_blank("Grad", 64, 32, Some(ColorRgba8::WHITE));
        doc.foreground = ColorRgba8::BLACK;
        doc.background = ColorRgba8::WHITE;
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(0, 0, 32, 32),
            SelectionOp::Replace,
        );

        assert!(apply_gradient(
            &mut doc,
            (0.0, 16.0),
            (32.0, 16.0),
            GradientSettings::default(),
        ));

        let tiles = &doc.active_layer().unwrap().as_raster().unwrap().tiles;
        // Start of gradient is near black; outside selection (x=40) stays untouched white.
        assert!(tiles.get_pixel(0, 16).r < 15);
        assert_eq!(tiles.get_pixel(40, 16), ColorRgba8::WHITE);

        assert!(doc.undo());
        assert_eq!(
            doc.active_layer()
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(0, 16),
            ColorRgba8::WHITE
        );
    }

    #[test]
    fn paint_bucket_contiguous_vs_global() {
        let mut doc = CanvasDoc::new_blank("Bucket", 40, 20, Some(ColorRgba8::WHITE));
        let tiles = &mut doc
            .active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles;
        tiles.fill_rect(PixelRect::new(20, 0, 2, 20), ColorRgba8::BLACK);
        doc.foreground = ColorRgba8::from_rgba(255, 0, 0, 255);

        let mut cfg = GradientSettings {
            mode: FillToolMode::PaintBucket,
            bucket_contiguous: true,
            ..Default::default()
        };
        assert!(apply_paint_bucket(&mut doc, 5, 5, cfg));

        let t = &doc.active_layer().unwrap().as_raster().unwrap().tiles;
        assert_eq!(t.get_pixel(5, 5), ColorRgba8::from_rgba(255, 0, 0, 255));
        assert_eq!(t.get_pixel(30, 5), ColorRgba8::WHITE);

        assert!(doc.undo());
        cfg.bucket_contiguous = false;
        assert!(apply_paint_bucket(&mut doc, 5, 5, cfg));
        let t2 = &doc.active_layer().unwrap().as_raster().unwrap().tiles;
        assert_eq!(t2.get_pixel(30, 5), ColorRgba8::from_rgba(255, 0, 0, 255));
    }
}
