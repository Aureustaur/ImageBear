//! Gradient (Linear, Radial, Angle, Reflected, Diamond), Paint Bucket, and Smart Fill tools.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::blend::{BlendMode, blend_pixel_at};
use crate::color::ColorF32;
use crate::compositor::{CompositorScratch, FilterLayerCache, composite_tile_subrect_with_cache};
use crate::document::{CanvasDoc, FillOutcome, FillRefusal, FillTarget};
use crate::history::{HistoryAction, HistoryEntry, LayerTileDiff};
use crate::tile::{PixelRect, Tile, TileCoord};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FillToolMode {
    Gradient,
    PaintBucket,
    SmartFill,
    /// Drag out a box and fill it with the foreground colour.
    Rect,
}

fn default_smart_gap() -> u32 {
    2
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
    #[serde(default = "default_smart_gap")]
    pub smart_gap: u32,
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
            smart_gap: default_smart_gap(),
        }
    }
}

/// Applies a 2-stop gradient from `start` to `end` onto the active raster layer.
pub fn apply_gradient(
    doc: &mut CanvasDoc,
    start: (f32, f32),
    end: (f32, f32),
    settings: GradientSettings,
) -> Result<FillOutcome, FillRefusal> {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-2 {
        return Err(FillRefusal::EmptyDrag);
    }
    let len = len_sq.sqrt();

    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let has_sel = !doc.selection.is_empty();
    let region = if has_sel {
        doc.selection.bounds().intersect(doc_bounds)
    } else {
        doc_bounds
    };
    if let Some(refusal) = doc.fill_refusal(FillTarget::Rect(Some(region)), settings.opacity) {
        return Err(refusal);
    }

    let fg = doc.foreground.to_f32();
    let bg = if settings.fg_to_transparent {
        ColorF32::new(fg.r, fg.g, fg.b, 0.0)
    } else {
        doc.background.to_f32()
    };
    let (c0, c1) = if settings.reverse { (bg, fg) } else { (fg, bg) };
    let opacity = settings.opacity.clamp(0.0, 1.0);

    let linear_blending = doc.linear_blending;
    let sel_clone = if has_sel {
        Some(doc.selection.clone())
    } else {
        None
    };

    let layer_id = doc.active_layer_id;
    let Some(layer) = doc.layer_mut(layer_id) else {
        return Err(FillRefusal::NoRasterLayer);
    };
    let lock_alpha = layer.lock_alpha;
    let Some(raster) = layer.as_raster_mut() else {
        return Err(FillRefusal::NoRasterLayer);
    };
    let ox = raster.offset_x;
    let oy = raster.offset_y;

    let layer_rect = PixelRect::new(region.x - ox, region.y - oy, region.w, region.h);
    let mut before_tiles: HashMap<TileCoord, Option<Arc<Tile>>> = HashMap::new();
    let mut changed = false;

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
                let orig8 = tile_mut.get_pixel(tx, ty);
                let orig = orig8.to_f32();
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
                let out = blended.to_rgba8();
                if out != orig8 {
                    changed = true;
                }
                tile_mut.set_pixel(tx, ty, out);
            }
        }
    }

    // get_tile_mut allocates a tile for every covered coordinate, so drop the ones
    // this drag left holding nothing, whether or not paint landed elsewhere.
    for (&coord, before) in &before_tiles {
        if before.is_none() {
            raster.tiles.prune_empty_tile(coord);
        }
    }

    if !changed {
        return Ok(FillOutcome::Unchanged);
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
    Ok(FillOutcome::Painted)
}

/// Applies tolerance-based Paint Bucket flood fill onto the active raster layer.
pub fn apply_paint_bucket(
    doc: &mut CanvasDoc,
    start_x: i32,
    start_y: i32,
    settings: GradientSettings,
) -> Result<FillOutcome, FillRefusal> {
    if let Some(refusal) = doc.fill_refusal(FillTarget::Seed((start_x, start_y)), settings.opacity)
    {
        return Err(refusal);
    }

    let opacity = settings.opacity.clamp(0.0, 1.0);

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
        return Err(FillRefusal::NoRasterLayer);
    };
    let lock_alpha = layer.lock_alpha;
    let Some(raster) = layer.as_raster_mut() else {
        return Err(FillRefusal::NoRasterLayer);
    };
    let ox = raster.offset_x;
    let oy = raster.offset_y;

    let seed = raster.tiles.get_pixel(start_x - ox, start_y - oy);
    if lock_alpha && seed.a == 0 {
        return Err(FillRefusal::LockedAlpha);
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
        return Ok(FillOutcome::Unchanged);
    }

    let dirty_rect = PixelRect::new(
        min_x,
        min_y,
        (max_x - min_x + 1) as u32,
        (max_y - min_y + 1) as u32,
    );

    let mut before_tiles: HashMap<TileCoord, Option<Arc<Tile>>> = HashMap::new();
    let mut changed = false;
    for &(dx, dy) in &targets {
        let lx = dx - ox;
        let ly = dy - oy;
        let coord = TileCoord::from_pixel(lx, ly);
        if let std::collections::hash_map::Entry::Vacant(e) = before_tiles.entry(coord) {
            e.insert(raster.tiles.get_tile(coord).cloned());
        }
        let orig8 = raster.tiles.get_pixel(lx, ly);
        let orig = orig8.to_f32();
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
        let out = blended.to_rgba8();
        if out != orig8 {
            changed = true;
        }
        raster.tiles.set_pixel(lx, ly, out);
    }

    if !changed {
        return Ok(FillOutcome::Unchanged);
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
    Ok(FillOutcome::Painted)
}

const SMART_FILL_MAX_PIXELS: u64 = 24_000_000;

/// Flood-fills the active raster layer using the full visible document composite as its boundary.
///
/// When `settings.smart_gap > 0`, hairline gaps in the visible outlines are closed with a
/// morphological dilation/erosion pass before filling so colour stays inside line art drawn on
/// other layers.
pub fn apply_smart_fill(
    doc: &mut CanvasDoc,
    seed_pos: (f32, f32),
    settings: GradientSettings,
) -> Result<FillOutcome, FillRefusal> {
    let layer_id = doc.active_layer_id;
    let x0 = seed_pos.0.floor() as i32;
    let y0 = seed_pos.1.floor() as i32;
    // The same rules as the other fills, in this command's own words: it is also
    // called directly, without a pre-flighted click.
    if let Some(refusal) = doc.fill_refusal(FillTarget::Seed((x0, y0)), settings.opacity) {
        return Err(refusal);
    }

    let opacity = settings.opacity.clamp(0.0, 1.0);
    let selection_empty = doc.selection.is_empty();

    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let bounds = if selection_empty {
        doc_bounds
    } else {
        doc.selection.bounds().intersect(doc_bounds)
    };
    if bounds.is_empty() {
        return Ok(FillOutcome::Unchanged);
    }
    if u64::from(bounds.w) * u64::from(bounds.h) > SMART_FILL_MAX_PIXELS {
        return Err(FillRefusal::TooLarge);
    }

    let (width, height) = (bounds.w as usize, bounds.h as usize);
    let mut composite = vec![0_u8; width * height * 4];
    let mut scratch = CompositorScratch::new();
    let cache = FilterLayerCache::new();
    for coord in bounds.covered_tiles() {
        let tile_doc = coord.pixel_rect().intersect(bounds);
        if tile_doc.is_empty() {
            continue;
        }
        let (ox, oy) = coord.pixel_origin();
        let local = PixelRect::new(tile_doc.x - ox, tile_doc.y - oy, tile_doc.w, tile_doc.h);
        let tile_bytes = composite_tile_subrect_with_cache(doc, coord, local, &mut scratch, &cache);
        let row_bytes = tile_doc.w as usize * 4;
        for row in 0..tile_doc.h as usize {
            let dst_y = (tile_doc.y - bounds.y) as usize + row;
            let dst_x = (tile_doc.x - bounds.x) as usize;
            let dst_i = (dst_y * width + dst_x) * 4;
            let src_i = row * row_bytes;
            composite[dst_i..dst_i + row_bytes]
                .copy_from_slice(&tile_bytes[src_i..src_i + row_bytes]);
        }
    }

    let sx = (x0 - bounds.x) as usize;
    let sy = (y0 - bounds.y) as usize;
    let seed_idx = (sy * width + sx) * 4;
    let seed = [
        composite[seed_idx],
        composite[seed_idx + 1],
        composite[seed_idx + 2],
        composite[seed_idx + 3],
    ];
    let tolerance = i32::from(settings.bucket_tolerance);
    let mut barrier: Vec<bool> = composite
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| {
            (i32::from(px[0]) - i32::from(seed[0])).abs() > tolerance
                || (i32::from(px[1]) - i32::from(seed[1])).abs() > tolerance
                || (i32::from(px[2]) - i32::from(seed[2])).abs() > tolerance
                || (i32::from(px[3]) - i32::from(seed[3])).abs() > tolerance
        })
        .collect();

    if settings.smart_gap > 0 {
        let radius = (settings.smart_gap as usize).div_ceil(2).max(1);
        let dilated = spread_mask(&barrier, width, height, radius, true);
        barrier = spread_mask(&dilated, width, height, radius, false);
    }

    let start_index = sy * width + sx;
    if barrier[start_index] {
        return Err(FillRefusal::OnOutline);
    }

    let mut filled = vec![false; width * height];
    let mut stack = vec![start_index];
    filled[start_index] = true;
    while let Some(at) = stack.pop() {
        let x = (at % width) as i32;
        let y = (at / width) as i32;
        for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                continue;
            }
            let next = ny as usize * width + nx as usize;
            if filled[next] || barrier[next] {
                continue;
            }
            if !selection_empty && doc.selection.sample(bounds.x + nx, bounds.y + ny) == 0 {
                continue;
            }
            filled[next] = true;
            stack.push(next);
        }
    }

    let linear_blending = doc.linear_blending;
    let mut fill_col = doc.foreground.to_f32();
    fill_col.a *= opacity;
    let sel_clone = if selection_empty {
        None
    } else {
        Some(doc.selection.clone())
    };

    let Some(layer) = doc.layer_mut(layer_id) else {
        return Ok(FillOutcome::Unchanged);
    };
    let lock_alpha = layer.lock_alpha;
    let Some(raster) = layer.as_raster_mut() else {
        return Ok(FillOutcome::Unchanged);
    };
    let ox = raster.offset_x;
    let oy = raster.offset_y;

    let mut before_tiles: HashMap<TileCoord, Option<Arc<Tile>>> = HashMap::new();
    let mut changed = 0usize;
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for (at, &seen) in filled.iter().enumerate() {
        if !seen {
            continue;
        }
        let doc_x = bounds.x + (at % width) as i32;
        let doc_y = bounds.y + (at / width) as i32;
        let lx = doc_x - ox;
        let ly = doc_y - oy;
        let coord = TileCoord::from_pixel(lx, ly);
        if let std::collections::hash_map::Entry::Vacant(e) = before_tiles.entry(coord) {
            e.insert(raster.tiles.get_tile(coord).cloned());
        }
        let existing = raster.tiles.get_pixel(lx, ly);
        let orig = existing.to_f32();
        if lock_alpha && orig.a <= 0.0 {
            continue;
        }
        let sel_a = match &sel_clone {
            Some(s) => s.sample(doc_x, doc_y) as f32 / 255.0,
            None => 1.0,
        };
        let mut src = fill_col;
        src.a *= sel_a;
        let mut blended =
            blend_pixel_at(orig, src, BlendMode::Normal, linear_blending, doc_x, doc_y);
        if lock_alpha {
            blended.a = orig.a;
        }
        let out = blended.to_rgba8();
        if out == existing {
            continue;
        }
        raster.tiles.set_pixel(lx, ly, out);
        changed += 1;
        min_x = min_x.min(doc_x);
        min_y = min_y.min(doc_y);
        max_x = max_x.max(doc_x);
        max_y = max_y.max(doc_y);
    }

    if changed == 0 {
        return Ok(FillOutcome::Unchanged);
    }

    let mut after_tiles = HashMap::with_capacity(before_tiles.len());
    for &coord in before_tiles.keys() {
        raster.tiles.prune_empty_tile(coord);
        after_tiles.insert(coord, raster.tiles.get_tile(coord).cloned());
    }

    let dirty_rect = PixelRect::new(
        min_x,
        min_y,
        (max_x - min_x + 1) as u32,
        (max_y - min_y + 1) as u32,
    );
    doc.dirty.mark_rect(dirty_rect);
    doc.history.push(HistoryEntry {
        label: "Smart Fill".to_string(),
        action: HistoryAction::TileEdit(LayerTileDiff {
            layer_id,
            before: before_tiles,
            after: after_tiles,
        }),
        dirty_rect,
    });
    Ok(FillOutcome::Painted)
}

/// Grows (`dilate`) or shrinks (`erode`) a boolean mask by a square radius,
/// horizontally then vertically, closing hairline gaps in fill boundaries.
fn spread_mask(
    mask: &[bool],
    width: usize,
    height: usize,
    radius: usize,
    dilate: bool,
) -> Vec<bool> {
    let mut horizontal = vec![false; mask.len()];
    for y in 0..height {
        for x in 0..width {
            let at = y * width + x;
            let mut value = mask[at];
            for offset in 1..=radius {
                if x >= offset {
                    let other = mask[at - offset];
                    value = if dilate {
                        value || other
                    } else {
                        value && other
                    };
                }
                if x + offset < width {
                    let other = mask[at + offset];
                    value = if dilate {
                        value || other
                    } else {
                        value && other
                    };
                }
            }
            horizontal[at] = value;
        }
    }
    let mut vertical = vec![false; mask.len()];
    for x in 0..width {
        for y in 0..height {
            let at = y * width + x;
            let mut value = horizontal[at];
            for offset in 1..=radius {
                if y >= offset {
                    let other = horizontal[(y - offset) * width + x];
                    value = if dilate {
                        value || other
                    } else {
                        value && other
                    };
                }
                if y + offset < height {
                    let other = horizontal[(y + offset) * width + x];
                    value = if dilate {
                        value || other
                    } else {
                        value && other
                    };
                }
            }
            vertical[at] = value;
        }
    }
    vertical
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

        assert_eq!(
            apply_gradient(
                &mut doc,
                (0.0, 16.0),
                (32.0, 16.0),
                GradientSettings::default()
            ),
            Ok(FillOutcome::Painted)
        );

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
    fn gradient_refuses_a_click_and_a_no_op_leaves_no_tiles_or_history() {
        let mut doc = CanvasDoc::new_blank("Grad", 32, 32, Some(ColorRgba8::WHITE));
        assert_eq!(
            apply_gradient(
                &mut doc,
                (10.0, 10.0),
                (10.0, 10.0),
                GradientSettings::default()
            ),
            Err(FillRefusal::EmptyDrag),
            "a press without a drag has no direction to paint"
        );

        // A transparent layer that locks alpha cannot take a gradient at all, and
        // asking must leave the tile map and the history exactly as they were.
        let mut doc = CanvasDoc::new_blank("Clear", 32, 32, Some(ColorRgba8::TRANSPARENT));
        doc.active_layer_mut().unwrap().lock_alpha = true;
        let coord = TileCoord::from_pixel(0, 0);
        assert!(
            doc.active_layer()
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_tile(coord)
                .is_none()
        );
        assert_eq!(
            apply_gradient(
                &mut doc,
                (0.0, 0.0),
                (32.0, 32.0),
                GradientSettings::default()
            ),
            Ok(FillOutcome::Unchanged)
        );
        assert!(
            doc.active_layer()
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_tile(coord)
                .is_none(),
            "a no-op gradient must not leave allocated tiles behind"
        );
        assert!(!doc.undo(), "a no-op gradient must not push history");
    }

    #[test]
    fn a_gradient_leaves_no_tile_where_the_selection_has_a_hole() {
        let mut doc = CanvasDoc::new_blank("Hole", 512, 512, Some(ColorRgba8::TRANSPARENT));
        doc.select_all();
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(0, 0, 256, 256),
            SelectionOp::Subtract,
        );
        assert_eq!(
            apply_gradient(
                &mut doc,
                (0.0, 0.0),
                (512.0, 512.0),
                GradientSettings::default()
            ),
            Ok(FillOutcome::Painted)
        );
        let tiles = &doc.active_layer().unwrap().as_raster().unwrap().tiles;
        assert!(
            tiles.get_tile(TileCoord::from_pixel(0, 0)).is_none(),
            "a tile the drag never wrote keeps no allocation"
        );
        assert!(
            tiles.get_tile(TileCoord::from_pixel(256, 0)).is_some(),
            "the painted half is kept"
        );
    }

    #[test]
    fn a_smart_fill_over_its_own_colour_is_a_no_op() {
        let mut doc = CanvasDoc::new_blank("SmartSame", 32, 32, Some(ColorRgba8::WHITE));
        doc.foreground = ColorRgba8::WHITE;
        assert_eq!(
            apply_smart_fill(&mut doc, (10.0, 10.0), GradientSettings::default()),
            Ok(FillOutcome::Unchanged),
            "spreading white over white changes no pixel"
        );
        assert!(
            !doc.undo(),
            "a smart fill that changes nothing must not push history"
        );
    }

    #[test]
    fn a_bucket_over_its_own_colour_is_a_no_op() {
        let mut doc = CanvasDoc::new_blank("Same", 16, 16, Some(ColorRgba8::WHITE));
        doc.foreground = ColorRgba8::WHITE;
        assert_eq!(
            apply_paint_bucket(&mut doc, 4, 4, GradientSettings::default()),
            Ok(FillOutcome::Unchanged),
            "filling white over white changes no pixel"
        );
        assert!(
            !doc.undo(),
            "a bucket that changes nothing must not push history"
        );
    }

    #[test]
    fn bucket_refuses_a_locked_transparent_seed() {
        let mut doc = CanvasDoc::new_blank("Locked", 16, 16, Some(ColorRgba8::TRANSPARENT));
        doc.active_layer_mut().unwrap().lock_alpha = true;
        assert_eq!(
            apply_paint_bucket(&mut doc, 4, 4, GradientSettings::default()),
            Err(FillRefusal::LockedAlpha)
        );
        assert!(!doc.undo(), "a refused bucket must not push history");
    }

    #[test]
    fn smart_fill_refuses_zero_opacity_like_the_other_modes() {
        let mut doc = CanvasDoc::new_blank("Smart", 32, 32, Some(ColorRgba8::WHITE));
        let cfg = GradientSettings {
            opacity: 0.0,
            ..Default::default()
        };
        assert_eq!(
            apply_smart_fill(&mut doc, (10.0, 10.0), cfg),
            Err(FillRefusal::ZeroOpacity),
            "every mode refuses a zero opacity the same way"
        );
        assert!(!doc.undo(), "a refused smart fill must not push history");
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
        assert_eq!(
            apply_paint_bucket(&mut doc, 5, 5, cfg),
            Ok(FillOutcome::Painted)
        );

        let t = &doc.active_layer().unwrap().as_raster().unwrap().tiles;
        assert_eq!(t.get_pixel(5, 5), ColorRgba8::from_rgba(255, 0, 0, 255));
        assert_eq!(t.get_pixel(30, 5), ColorRgba8::WHITE);

        assert!(doc.undo());
        cfg.bucket_contiguous = false;
        assert_eq!(
            apply_paint_bucket(&mut doc, 5, 5, cfg),
            Ok(FillOutcome::Painted)
        );
        let t2 = &doc.active_layer().unwrap().as_raster().unwrap().tiles;
        assert_eq!(t2.get_pixel(30, 5), ColorRgba8::from_rgba(255, 0, 0, 255));
    }

    #[test]
    fn smart_fill_stays_inside_line_art_on_another_layer_and_undoes() {
        let mut doc = CanvasDoc::new_blank("Smart", 64, 64, Some(ColorRgba8::WHITE));
        let line_id = doc.active_layer_id;
        {
            let tiles = &mut doc
                .layer_mut(line_id)
                .unwrap()
                .as_raster_mut()
                .unwrap()
                .tiles;
            tiles.fill_rect(PixelRect::new(16, 16, 32, 2), ColorRgba8::BLACK);
            tiles.fill_rect(PixelRect::new(16, 46, 32, 2), ColorRgba8::BLACK);
            tiles.fill_rect(PixelRect::new(16, 16, 2, 32), ColorRgba8::BLACK);
            tiles.fill_rect(PixelRect::new(46, 16, 2, 32), ColorRgba8::BLACK);
        }
        let paint_id = doc.add_raster_layer("Colour");
        doc.active_layer_id = paint_id;
        doc.foreground = ColorRgba8::from_rgba(0, 120, 255, 255);

        let cfg = GradientSettings {
            mode: FillToolMode::SmartFill,
            smart_gap: 0,
            ..Default::default()
        };
        let filled = apply_smart_fill(&mut doc, (30.0, 30.0), cfg).unwrap();
        assert_eq!(filled, FillOutcome::Painted);
        let paint_tiles = &doc.layer(paint_id).unwrap().as_raster().unwrap().tiles;
        assert_eq!(
            paint_tiles.get_pixel(30, 30),
            ColorRgba8::from_rgba(0, 120, 255, 255)
        );
        assert_eq!(paint_tiles.get_pixel(5, 5), ColorRgba8::TRANSPARENT);

        assert!(doc.undo());
        let paint_tiles_after = &doc.layer(paint_id).unwrap().as_raster().unwrap().tiles;
        assert_eq!(paint_tiles_after.get_pixel(30, 30), ColorRgba8::TRANSPARENT);
    }

    #[test]
    fn smart_fill_gap_tolerance_closes_hairline_break() {
        let mut doc = CanvasDoc::new_blank("SmartGap", 64, 64, Some(ColorRgba8::WHITE));
        let line_id = doc.active_layer_id;
        {
            let tiles = &mut doc
                .layer_mut(line_id)
                .unwrap()
                .as_raster_mut()
                .unwrap()
                .tiles;
            tiles.fill_rect(PixelRect::new(16, 16, 32, 2), ColorRgba8::BLACK);
            tiles.fill_rect(PixelRect::new(16, 46, 32, 2), ColorRgba8::BLACK);
            tiles.fill_rect(PixelRect::new(16, 16, 2, 32), ColorRgba8::BLACK);
            // Leave a 2 px gap at y=30..32 in the right wall.
            tiles.fill_rect(PixelRect::new(46, 16, 2, 14), ColorRgba8::BLACK);
            tiles.fill_rect(PixelRect::new(46, 32, 2, 16), ColorRgba8::BLACK);
        }
        let paint_id = doc.add_raster_layer("Colour");
        doc.active_layer_id = paint_id;
        doc.foreground = ColorRgba8::from_rgba(255, 80, 0, 255);

        let cfg = GradientSettings {
            mode: FillToolMode::SmartFill,
            smart_gap: 3,
            ..Default::default()
        };
        let filled = apply_smart_fill(&mut doc, (30.0, 30.0), cfg).unwrap();
        assert_eq!(filled, FillOutcome::Painted);
        let paint_tiles = &doc.layer(paint_id).unwrap().as_raster().unwrap().tiles;
        assert_eq!(
            paint_tiles.get_pixel(30, 30),
            ColorRgba8::from_rgba(255, 80, 0, 255)
        );
        assert_eq!(paint_tiles.get_pixel(55, 30), ColorRgba8::TRANSPARENT);
    }
}
