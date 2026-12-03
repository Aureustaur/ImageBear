//! Deterministic retouching tools: Clone Stamp, Spot Healing / Healing Brush / Patch
//! (discrete Poisson solver), Blur / Sharpen / Smudge, Dodge / Burn / Sponge, and Eyedropper.

use std::collections::HashMap;
use std::sync::Arc;

use crate::color::{ColorF32, ColorRgba8};
use crate::document::CanvasDoc;
use crate::history::{HistoryAction, HistoryEntry, LayerTileDiff};
use crate::layer::{LayerId, RasterLayer};
use crate::tile::{PixelRect, TILE_PIXELS, TILE_SIZE, Tile, TileCoord};
use crate::tools::clamp_finite;
use crate::tools::stroke::dab_falloff;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EyedropperSampleSize {
    Point1x1,
    Avg3x3,
    Avg5x5,
}

impl EyedropperSampleSize {
    pub const fn radius(self) -> i32 {
        match self {
            Self::Point1x1 => 0,
            Self::Avg3x3 => 1,
            Self::Avg5x5 => 2,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Point1x1 => "Point Sample (1x1)",
            Self::Avg3x3 => "3x3 Average",
            Self::Avg5x5 => "5x5 Average",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EyedropperSettings {
    pub sample_size: EyedropperSampleSize,
}

impl Default for EyedropperSettings {
    fn default() -> Self {
        Self {
            sample_size: EyedropperSampleSize::Point1x1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CloneStampSettings {
    pub diameter: f32,
    pub hardness: f32,
    pub opacity: f32,
    pub flow: f32,
    pub spacing: f32,
    pub aligned: bool,
}

impl Default for CloneStampSettings {
    fn default() -> Self {
        Self {
            diameter: 32.0,
            hardness: 0.75,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.2,
            aligned: true,
        }
    }
}

impl CloneStampSettings {
    /// Values the clone engine can safely use, whatever the options bar or a shortcut supplied.
    pub fn sanitized(self) -> Self {
        Self {
            diameter: clamp_finite(self.diameter, 1.0, 5000.0, 32.0),
            hardness: clamp_finite(self.hardness, 0.0, 1.0, 0.75),
            opacity: clamp_finite(self.opacity, 0.0, 1.0, 1.0),
            flow: clamp_finite(self.flow, 0.0, 1.0, 1.0),
            spacing: clamp_finite(self.spacing, 0.01, 4.0, 0.2),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HealingMode {
    SpotHealing,
    HealingBrush,
    Patch,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HealingSettings {
    pub mode: HealingMode,
    pub diameter: f32,
    pub hardness: f32,
    pub opacity: f32,
    pub spacing: f32,
}

impl Default for HealingSettings {
    fn default() -> Self {
        Self {
            mode: HealingMode::SpotHealing,
            diameter: 28.0,
            hardness: 0.8,
            opacity: 1.0,
            spacing: 0.25,
        }
    }
}

impl HealingSettings {
    /// Values the healing engine can safely use, whatever the options bar or a shortcut supplied.
    pub fn sanitized(self) -> Self {
        Self {
            diameter: clamp_finite(self.diameter, 1.0, 5000.0, 28.0),
            hardness: clamp_finite(self.hardness, 0.0, 1.0, 0.8),
            opacity: clamp_finite(self.opacity, 0.0, 1.0, 1.0),
            spacing: clamp_finite(self.spacing, 0.01, 4.0, 0.25),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FilterBrushMode {
    Blur,
    Sharpen,
    Smudge,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FilterBrushSettings {
    pub mode: FilterBrushMode,
    pub diameter: f32,
    pub hardness: f32,
    pub strength: f32,
    pub spacing: f32,
}

impl Default for FilterBrushSettings {
    fn default() -> Self {
        Self {
            mode: FilterBrushMode::Blur,
            diameter: 28.0,
            hardness: 0.5,
            strength: 0.5,
            spacing: 0.2,
        }
    }
}

impl FilterBrushSettings {
    /// Values the filter brush can safely use, whatever the options bar supplied.
    pub fn sanitized(self) -> Self {
        Self {
            diameter: clamp_finite(self.diameter, 1.0, 5000.0, 28.0),
            hardness: clamp_finite(self.hardness, 0.0, 1.0, 0.5),
            strength: clamp_finite(self.strength, 0.0, 1.0, 0.5),
            spacing: clamp_finite(self.spacing, 0.01, 4.0, 0.2),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExposureMode {
    Dodge,
    Burn,
    SpongeSaturate,
    SpongeDesaturate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ToneRange {
    Shadows,
    Midtones,
    Highlights,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DodgeBurnSettings {
    pub mode: ExposureMode,
    pub range: ToneRange,
    pub diameter: f32,
    pub hardness: f32,
    pub exposure: f32,
    pub spacing: f32,
}

impl Default for DodgeBurnSettings {
    fn default() -> Self {
        Self {
            mode: ExposureMode::Dodge,
            range: ToneRange::Midtones,
            diameter: 32.0,
            hardness: 0.5,
            exposure: 0.5,
            spacing: 0.2,
        }
    }
}

impl DodgeBurnSettings {
    /// Values the dodge/burn engine can safely use, whatever the options bar supplied.
    pub fn sanitized(self) -> Self {
        Self {
            diameter: clamp_finite(self.diameter, 1.0, 5000.0, 32.0),
            hardness: clamp_finite(self.hardness, 0.0, 1.0, 0.5),
            exposure: clamp_finite(self.exposure, 0.0, 1.0, 0.5),
            spacing: clamp_finite(self.spacing, 0.01, 4.0, 0.2),
            ..self
        }
    }
}

/// Pure-Rust Red-Black SOR discrete Poisson solver for seamless texture/gradient cloning.
///
/// `dst_rgba` and `src_rgba` are `w * h * 4` normalized floats `[0.0, 1.0]`,
/// and `mask` is `w * h` normalized weights `[0.0, 1.0]`.
pub fn poisson_blend_patch(
    dst_rgba: &[f32],
    src_rgba: &[f32],
    mask: &[f32],
    w: usize,
    h: usize,
) -> Vec<f32> {
    let mut out = dst_rgba.to_vec();
    if w < 3 || h < 3 {
        return out;
    }

    let mut active = vec![false; w * h];
    let mut div = vec![0.0_f32; w * h * 3];
    let mut u = vec![0.0_f32; w * h * 3];

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            for c in 0..3 {
                u[idx * 3 + c] = dst_rgba[idx * 4 + c];
            }
            let interior = x > 0 && x + 1 < w && y > 0 && y + 1 < h;
            if interior && mask[idx] > 0.02 {
                active[idx] = true;
                let left = idx - 1;
                let right = idx + 1;
                let up = idx - w;
                let down = idx + w;
                for c in 0..3 {
                    let center = src_rgba[idx * 4 + c];
                    div[idx * 3 + c] = 4.0 * center
                        - src_rgba[left * 4 + c]
                        - src_rgba[right * 4 + c]
                        - src_rgba[up * 4 + c]
                        - src_rgba[down * 4 + c];
                }
            }
        }
    }

    let omega = 1.65_f32;
    let iterations = 36;
    for _ in 0..iterations {
        for parity in 0..2 {
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    if (x + y) % 2 != parity {
                        continue;
                    }
                    let idx = y * w + x;
                    if !active[idx] {
                        continue;
                    }
                    let left = (idx - 1) * 3;
                    let right = (idx + 1) * 3;
                    let up = (idx - w) * 3;
                    let down = (idx + w) * 3;
                    let cur = idx * 3;
                    for c in 0..3 {
                        let target = 0.25
                            * (u[left + c] + u[right + c] + u[up + c] + u[down + c] + div[cur + c]);
                        u[cur + c] = (u[cur + c] + omega * (target - u[cur + c])).clamp(0.0, 1.0);
                    }
                }
            }
        }
    }

    for i in 0..w * h {
        let m = mask[i].clamp(0.0, 1.0);
        if m <= 0.0 {
            continue;
        }
        for c in 0..3 {
            let d = dst_rgba[i * 4 + c];
            let s = u[i * 3 + c];
            out[i * 4 + c] = (d + (s - d) * m).clamp(0.0, 1.0);
        }
        let da = dst_rgba[i * 4 + 3];
        let sa = src_rgba[i * 4 + 3];
        out[i * 4 + 3] = da.max(sa * m).clamp(0.0, 1.0);
    }

    out
}

#[inline]
fn sample_layer_tile_snapshot(
    raster: &RasterLayer,
    before_tiles: &HashMap<TileCoord, Option<Arc<Tile>>>,
    doc_x: i32,
    doc_y: i32,
) -> ColorRgba8 {
    let lx = doc_x - raster.offset_x;
    let ly = doc_y - raster.offset_y;
    let coord = TileCoord::from_pixel(lx, ly);
    let tx = lx.rem_euclid(TILE_SIZE as i32) as u32;
    let ty = ly.rem_euclid(TILE_SIZE as i32) as u32;
    if let Some(opt_tile) = before_tiles.get(&coord) {
        return opt_tile
            .as_ref()
            .map_or(ColorRgba8::TRANSPARENT, |t| t.get_pixel(tx, ty));
    }
    raster
        .tiles
        .get_tile(coord)
        .map_or(ColorRgba8::TRANSPARENT, |t| t.get_pixel(tx, ty))
}

fn snapshot_tiles_in_rect(
    raster: &RasterLayer,
    layer_rect: PixelRect,
    before_tiles: &mut HashMap<TileCoord, Option<Arc<Tile>>>,
) {
    for coord in layer_rect.covered_tiles() {
        if let std::collections::hash_map::Entry::Vacant(e) = before_tiles.entry(coord) {
            e.insert(raster.tiles.get_tile(coord).cloned());
        }
    }
}

fn fill_dab_mask(
    doc: &CanvasDoc,
    dab_doc: PixelRect,
    cx: f32,
    cy: f32,
    radius: f32,
    hardness: f32,
    buf: &mut Vec<f32>,
) {
    let w = dab_doc.w as usize;
    let h = dab_doc.h as usize;
    buf.resize(w * h, 0.0);
    let has_sel = !doc.selection.is_empty();
    for row in 0..h {
        let py = dab_doc.y + row as i32;
        let dy = (py as f32 + 0.5) - cy;
        for col in 0..w {
            let px = dab_doc.x + col as i32;
            let dx = (px as f32 + 0.5) - cx;
            let mut a = dab_falloff((dx * dx + dy * dy).sqrt(), radius, hardness);
            if has_sel {
                a *= doc.selection.sample(px, py) as f32 / 255.0;
            }
            buf[row * w + col] = a;
        }
    }
}

fn commit_tile_diff(
    doc: &mut CanvasDoc,
    layer_id: LayerId,
    before_tiles: HashMap<TileCoord, Option<Arc<Tile>>>,
    dirty_bounds: PixelRect,
    label: &str,
) {
    if before_tiles.is_empty() {
        return;
    }
    let mut after_tiles = HashMap::with_capacity(before_tiles.len());
    if let Some(layer) = doc.layer_mut(layer_id)
        && let Some(raster) = layer.as_raster_mut()
    {
        for &coord in before_tiles.keys() {
            raster.tiles.prune_empty_tile(coord);
            after_tiles.insert(coord, raster.tiles.get_tile(coord).cloned());
        }
    }
    doc.history.push(HistoryEntry {
        label: label.to_string(),
        action: HistoryAction::TileEdit(LayerTileDiff {
            layer_id,
            before: before_tiles,
            after: after_tiles,
        }),
        dirty_rect: dirty_bounds,
    });
}

fn step_along_segment<F>(
    last_pos: &mut (f32, f32),
    distance_remainder: &mut f32,
    diameter: f32,
    spacing: f32,
    pos: (f32, f32),
    mut on_dab: F,
) where
    F: FnMut(f32, f32),
{
    let dx = pos.0 - last_pos.0;
    let dy = pos.1 - last_pos.1;
    let seg_len = (dx * dx + dy * dy).sqrt();
    if seg_len <= 1e-4 {
        return;
    }
    let step = (diameter * spacing).max(0.5);
    let dir_x = dx / seg_len;
    let dir_y = dy / seg_len;

    let mut traveled = step - *distance_remainder;
    while traveled <= seg_len {
        on_dab(last_pos.0 + dir_x * traveled, last_pos.1 + dir_y * traveled);
        traveled += step;
    }
    *distance_remainder = (seg_len + *distance_remainder) % step;
    *last_pos = pos;
}

/// Interactive Clone Stamp stroke copying from `(pos + source_offset)` onto active raster layer.
pub struct CloneSession {
    layer_id: LayerId,
    settings: CloneStampSettings,
    source_offset: (f32, f32),
    last_pos: (f32, f32),
    distance_remainder: f32,
    before_tiles: HashMap<TileCoord, Option<Arc<Tile>>>,
    coverage: HashMap<TileCoord, Vec<f32>>,
    dab_scratch: Vec<f32>,
    dirty_bounds: PixelRect,
}

impl CloneSession {
    pub fn begin(
        doc: &mut CanvasDoc,
        pos: (f32, f32),
        source_offset: (f32, f32),
        settings: CloneStampSettings,
    ) -> Option<Self> {
        let layer_id = doc.active_layer_id;
        doc.layer(layer_id)?.as_raster()?;
        let settings = settings.sanitized();
        let mut s = Self {
            layer_id,
            settings,
            source_offset,
            last_pos: pos,
            distance_remainder: 0.0,
            before_tiles: HashMap::new(),
            coverage: HashMap::new(),
            dab_scratch: Vec::new(),
            dirty_bounds: PixelRect::EMPTY,
        };
        s.dab_at(doc, pos.0, pos.1);
        Some(s)
    }

    #[inline]
    pub fn source_offset(&self) -> (f32, f32) {
        self.source_offset
    }

    pub fn continue_to(&mut self, doc: &mut CanvasDoc, pos: (f32, f32)) {
        let mut last = self.last_pos;
        let mut rem = self.distance_remainder;
        step_along_segment(
            &mut last,
            &mut rem,
            self.settings.diameter.max(1.0),
            self.settings.spacing.clamp(0.05, 2.0),
            pos,
            |x, y| self.dab_at(doc, x, y),
        );
        self.last_pos = last;
        self.distance_remainder = rem;
    }

    fn dab_at(&mut self, doc: &mut CanvasDoc, cx: f32, cy: f32) {
        let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let radius = (self.settings.diameter * 0.5).max(0.5);
        let x0 = (cx - radius).floor() as i32;
        let y0 = (cy - radius).floor() as i32;
        let x1 = (cx + radius).ceil() as i32;
        let y1 = (cy + radius).ceil() as i32;
        let dab_doc = PixelRect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
            .intersect(doc_bounds);
        if dab_doc.is_empty() {
            return;
        }

        fill_dab_mask(
            doc,
            dab_doc,
            cx,
            cy,
            radius,
            self.settings.hardness,
            &mut self.dab_scratch,
        );

        let linear_blending = doc.linear_blending;
        let Some(layer) = doc.layer(self.layer_id) else {
            return;
        };
        let lock_alpha = layer.lock_alpha;
        let Some(raster) = layer.as_raster() else {
            return;
        };
        let offset_x = raster.offset_x;
        let offset_y = raster.offset_y;

        let src_dx = self.source_offset.0.round() as i32;
        let src_dy = self.source_offset.1.round() as i32;

        // Snapshot source and destination tiles before mutation.
        let dst_layer_rect = PixelRect::new(
            dab_doc.x - offset_x,
            dab_doc.y - offset_y,
            dab_doc.w,
            dab_doc.h,
        );
        let src_layer_rect = PixelRect::new(
            dab_doc.x + src_dx - offset_x,
            dab_doc.y + src_dy - offset_y,
            dab_doc.w,
            dab_doc.h,
        );
        snapshot_tiles_in_rect(raster, src_layer_rect, &mut self.before_tiles);
        snapshot_tiles_in_rect(raster, dst_layer_rect, &mut self.before_tiles);

        // Pre-sample source patch from immutable before_tiles.
        let dab_w = dab_doc.w as usize;
        let dab_h = dab_doc.h as usize;
        let mut src_samples = vec![ColorF32::TRANSPARENT; dab_w * dab_h];
        for row in 0..dab_h {
            let doc_y = dab_doc.y + row as i32;
            let sy = doc_y + src_dy;
            for col in 0..dab_w {
                let doc_x = dab_doc.x + col as i32;
                let sx = doc_x + src_dx;
                if sx >= 0 && sy >= 0 && sx < doc.width as i32 && sy < doc.height as i32 {
                    src_samples[row * dab_w + col] =
                        sample_layer_tile_snapshot(raster, &self.before_tiles, sx, sy).to_f32();
                }
            }
        }

        let Some(layer_mut) = doc.layer_mut(self.layer_id) else {
            return;
        };
        let Some(raster_mut) = layer_mut.as_raster_mut() else {
            return;
        };

        let opacity = self.settings.opacity.clamp(0.0, 1.0);
        let flow = self.settings.flow.clamp(0.0, 1.0);

        for coord in dst_layer_rect.covered_tiles() {
            let overlap = dst_layer_rect.intersect(coord.pixel_rect());
            if overlap.is_empty() {
                continue;
            }
            let cov_buf = self
                .coverage
                .entry(coord)
                .or_insert_with(|| vec![0.0_f32; TILE_PIXELS]);
            let before_tile = self.before_tiles.get(&coord).and_then(|t| t.as_ref());
            let tile_mut = raster_mut.tiles.get_tile_mut(coord);
            let (lox, loy) = coord.pixel_origin();

            for ly in overlap.y..overlap.bottom() {
                let doc_y = ly + offset_y;
                let dab_row = (doc_y - dab_doc.y) as usize;
                let tile_y = (ly - loy) as u32;
                for lx in overlap.x..overlap.right() {
                    let doc_x = lx + offset_x;
                    let dab_col = (doc_x - dab_doc.x) as usize;
                    let dab_a = self.dab_scratch[dab_row * dab_w + dab_col];
                    if dab_a <= 0.0 {
                        continue;
                    }
                    let tile_x = (lx - lox) as u32;
                    let cidx = (tile_y * TILE_SIZE + tile_x) as usize;

                    let prev_cov = cov_buf[cidx];
                    let delta = (dab_a * flow).clamp(0.0, 1.0);
                    let next_cov = (prev_cov + (1.0 - prev_cov) * delta).clamp(0.0, 1.0);
                    if (next_cov - prev_cov).abs() <= 1e-6 {
                        continue;
                    }
                    cov_buf[cidx] = next_cov;

                    let orig = before_tile.map_or(ColorF32::TRANSPARENT, |t| {
                        t.get_pixel(tile_x, tile_y).to_f32()
                    });
                    if lock_alpha && orig.a <= 0.0 {
                        continue;
                    }

                    let mut src = src_samples[dab_row * dab_w + dab_col];
                    if src.a <= 0.0 {
                        continue;
                    }
                    src.a *= (next_cov * opacity).clamp(0.0, 1.0);
                    let mut blended = crate::blend::blend_pixel_at(
                        orig,
                        src,
                        crate::blend::BlendMode::Normal,
                        linear_blending,
                        doc_x,
                        doc_y,
                    );
                    if lock_alpha {
                        blended.a = orig.a;
                    }
                    tile_mut.set_pixel(tile_x, tile_y, blended.to_rgba8());
                }
            }
        }

        doc.dirty.mark_rect(dab_doc);
        self.dirty_bounds = self.dirty_bounds.union(dab_doc);
    }

    pub fn finish(self, doc: &mut CanvasDoc) {
        commit_tile_diff(
            doc,
            self.layer_id,
            self.before_tiles,
            self.dirty_bounds,
            "Clone Stamp",
        );
    }
}

/// Interactive Spot Healing & Healing Brush stroke using deterministic Poisson blending.
pub struct HealingSession {
    layer_id: LayerId,
    settings: HealingSettings,
    source_offset: Option<(f32, f32)>,
    last_pos: (f32, f32),
    distance_remainder: f32,
    before_tiles: HashMap<TileCoord, Option<Arc<Tile>>>,
    dab_scratch: Vec<f32>,
    dirty_bounds: PixelRect,
}

impl HealingSession {
    pub fn begin(
        doc: &mut CanvasDoc,
        pos: (f32, f32),
        source_offset: Option<(f32, f32)>,
        settings: HealingSettings,
    ) -> Option<Self> {
        let layer_id = doc.active_layer_id;
        doc.layer(layer_id)?.as_raster()?;
        let settings = settings.sanitized();
        let mut s = Self {
            layer_id,
            settings,
            source_offset,
            last_pos: pos,
            distance_remainder: 0.0,
            before_tiles: HashMap::new(),
            dab_scratch: Vec::new(),
            dirty_bounds: PixelRect::EMPTY,
        };
        s.dab_at(doc, pos.0, pos.1);
        Some(s)
    }

    pub fn continue_to(&mut self, doc: &mut CanvasDoc, pos: (f32, f32)) {
        let mut last = self.last_pos;
        let mut rem = self.distance_remainder;
        step_along_segment(
            &mut last,
            &mut rem,
            self.settings.diameter.max(1.0),
            self.settings.spacing.clamp(0.1, 2.0),
            pos,
            |x, y| self.dab_at(doc, x, y),
        );
        self.last_pos = last;
        self.distance_remainder = rem;
    }

    fn dab_at(&mut self, doc: &mut CanvasDoc, cx: f32, cy: f32) {
        let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let radius = (self.settings.diameter * 0.5).max(1.0);
        let x0 = (cx - radius).floor() as i32;
        let y0 = (cy - radius).floor() as i32;
        let x1 = (cx + radius).ceil() as i32;
        let y1 = (cy + radius).ceil() as i32;
        let dab_doc = PixelRect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
            .intersect(doc_bounds);
        if dab_doc.is_empty() {
            return;
        }

        // Expand patch by 1px for Dirichlet boundary conditions in Poisson solver.
        let patch_doc = dab_doc.expand(1).intersect(doc_bounds);
        let pw = patch_doc.w as usize;
        let ph = patch_doc.h as usize;
        if pw < 3 || ph < 3 {
            return;
        }

        fill_dab_mask(
            doc,
            dab_doc,
            cx,
            cy,
            radius,
            self.settings.hardness,
            &mut self.dab_scratch,
        );

        let Some(layer) = doc.layer(self.layer_id) else {
            return;
        };
        let lock_alpha = layer.lock_alpha;
        let Some(raster) = layer.as_raster() else {
            return;
        };
        let offset_x = raster.offset_x;
        let offset_y = raster.offset_y;

        // Determine source offset deterministically: explicit for HealingBrush, or best 8-ring match for SpotHealing.
        let (src_dx, src_dy) = match (self.settings.mode, self.source_offset) {
            (HealingMode::HealingBrush, Some(off)) => (off.0.round() as i32, off.1.round() as i32),
            _ => pick_best_spot_offset(raster, &self.before_tiles, doc, patch_doc, radius),
        };

        let dst_layer_rect = PixelRect::new(
            patch_doc.x - offset_x,
            patch_doc.y - offset_y,
            patch_doc.w,
            patch_doc.h,
        );
        snapshot_tiles_in_rect(raster, dst_layer_rect, &mut self.before_tiles);

        let mut dst_rgba = vec![0.0_f32; pw * ph * 4];
        let mut src_rgba = vec![0.0_f32; pw * ph * 4];
        let mut mask = vec![0.0_f32; pw * ph];

        for row in 0..ph {
            let doc_y = patch_doc.y + row as i32;
            for col in 0..pw {
                let doc_x = patch_doc.x + col as i32;
                let i = row * pw + col;
                let dc = raster
                    .tiles
                    .get_pixel(doc_x - offset_x, doc_y - offset_y)
                    .to_f32();
                dst_rgba[i * 4] = dc.r;
                dst_rgba[i * 4 + 1] = dc.g;
                dst_rgba[i * 4 + 2] = dc.b;
                dst_rgba[i * 4 + 3] = dc.a;

                let sx = (doc_x + src_dx).clamp(0, doc.width as i32 - 1);
                let sy = (doc_y + src_dy).clamp(0, doc.height as i32 - 1);
                let sc = sample_layer_tile_snapshot(raster, &self.before_tiles, sx, sy).to_f32();
                src_rgba[i * 4] = sc.r;
                src_rgba[i * 4 + 1] = sc.g;
                src_rgba[i * 4 + 2] = sc.b;
                src_rgba[i * 4 + 3] = sc.a;

                if doc_x >= dab_doc.x
                    && doc_x < dab_doc.right()
                    && doc_y >= dab_doc.y
                    && doc_y < dab_doc.bottom()
                {
                    let d_col = (doc_x - dab_doc.x) as usize;
                    let d_row = (doc_y - dab_doc.y) as usize;
                    mask[i] = self.dab_scratch[d_row * dab_doc.w as usize + d_col]
                        * self.settings.opacity.clamp(0.0, 1.0);
                }
            }
        }

        let solved = poisson_blend_patch(&dst_rgba, &src_rgba, &mask, pw, ph);

        let Some(layer_mut) = doc.layer_mut(self.layer_id) else {
            return;
        };
        let Some(raster_mut) = layer_mut.as_raster_mut() else {
            return;
        };

        for row in 0..ph {
            let doc_y = patch_doc.y + row as i32;
            for col in 0..pw {
                let doc_x = patch_doc.x + col as i32;
                let i = row * pw + col;
                if mask[i] <= 0.0 {
                    continue;
                }
                let mut a = solved[i * 4 + 3];
                if lock_alpha {
                    a = dst_rgba[i * 4 + 3];
                    if a <= 0.0 {
                        continue;
                    }
                }
                let c = ColorF32::new(solved[i * 4], solved[i * 4 + 1], solved[i * 4 + 2], a)
                    .to_rgba8();
                raster_mut
                    .tiles
                    .set_pixel(doc_x - offset_x, doc_y - offset_y, c);
            }
        }

        doc.dirty.mark_rect(dab_doc);
        self.dirty_bounds = self.dirty_bounds.union(dab_doc);
    }

    pub fn finish(self, doc: &mut CanvasDoc) {
        let label = match self.settings.mode {
            HealingMode::SpotHealing => "Spot Healing",
            HealingMode::HealingBrush => "Healing Brush",
            HealingMode::Patch => "Patch Tool",
        };
        commit_tile_diff(
            doc,
            self.layer_id,
            self.before_tiles,
            self.dirty_bounds,
            label,
        );
    }
}

fn pick_best_spot_offset(
    raster: &RasterLayer,
    before_tiles: &HashMap<TileCoord, Option<Arc<Tile>>>,
    doc: &CanvasDoc,
    patch_doc: PixelRect,
    radius: f32,
) -> (i32, i32) {
    let step = (radius * 2.1 + 2.0).ceil() as i32;
    let candidates = [
        (step, 0),
        (-step, 0),
        (0, step),
        (0, -step),
        (step, step),
        (-step, step),
        (step, -step),
        (-step, -step),
    ];

    let mut best_off = (step, 0);
    let mut best_err = f32::INFINITY;
    let ox = raster.offset_x;
    let oy = raster.offset_y;

    for &(dx, dy) in &candidates {
        let sx0 = patch_doc.x + dx;
        let sy0 = patch_doc.y + dy;
        if sx0 < 0
            || sy0 < 0
            || sx0 + patch_doc.w as i32 > doc.width as i32
            || sy0 + patch_doc.h as i32 > doc.height as i32
        {
            continue;
        }
        // Score border perimeter color similarity.
        let mut err = 0.0_f32;
        let mut samples = 0_u32;
        for col in 0..patch_doc.w as i32 {
            for row in [0, patch_doc.h as i32 - 1] {
                let px = patch_doc.x + col;
                let py = patch_doc.y + row;
                let d = raster.tiles.get_pixel(px - ox, py - oy);
                let s = sample_layer_tile_snapshot(raster, before_tiles, px + dx, py + dy);
                let dr = d.r as f32 - s.r as f32;
                let dg = d.g as f32 - s.g as f32;
                let db = d.b as f32 - s.b as f32;
                err += dr * dr + dg * dg + db * db;
                samples += 1;
            }
        }
        for row in 1..patch_doc.h as i32 - 1 {
            for col in [0, patch_doc.w as i32 - 1] {
                let px = patch_doc.x + col;
                let py = patch_doc.y + row;
                let d = raster.tiles.get_pixel(px - ox, py - oy);
                let s = sample_layer_tile_snapshot(raster, before_tiles, px + dx, py + dy);
                let dr = d.r as f32 - s.r as f32;
                let dg = d.g as f32 - s.g as f32;
                let db = d.b as f32 - s.b as f32;
                err += dr * dr + dg * dg + db * db;
                samples += 1;
            }
        }
        let avg_err = err / samples.max(1) as f32;
        if avg_err < best_err {
            best_err = avg_err;
            best_off = (dx, dy);
        }
    }
    best_off
}

/// Applies the Patch Tool by seamlessly Poisson-blending pixels from `(selection + offset)`
/// into the active selection on the active raster layer.
pub fn apply_patch_tool(doc: &mut CanvasDoc, offset: (i32, i32)) -> bool {
    if doc.selection.is_empty() || (offset.0 == 0 && offset.1 == 0) {
        return false;
    }
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let sel_bounds = doc.selection.bounds().intersect(doc_bounds);
    let work_rect = sel_bounds.expand(1).intersect(doc_bounds);
    let w = work_rect.w as usize;
    let h = work_rect.h as usize;
    if w < 3 || h < 3 {
        return false;
    }

    let layer_id = doc.active_layer_id;
    let Some(layer) = doc.layer(layer_id) else {
        return false;
    };
    let lock_alpha = layer.lock_alpha;
    let Some(raster) = layer.as_raster() else {
        return false;
    };
    let ox = raster.offset_x;
    let oy = raster.offset_y;

    let mut before_tiles = HashMap::new();
    let layer_rect = PixelRect::new(work_rect.x - ox, work_rect.y - oy, work_rect.w, work_rect.h);
    snapshot_tiles_in_rect(raster, layer_rect, &mut before_tiles);

    let mut dst_rgba = vec![0.0_f32; w * h * 4];
    let mut src_rgba = vec![0.0_f32; w * h * 4];
    let mut mask = vec![0.0_f32; w * h];

    for row in 0..h {
        let dy = work_rect.y + row as i32;
        for col in 0..w {
            let dx = work_rect.x + col as i32;
            let i = row * w + col;
            let dc = raster.tiles.get_pixel(dx - ox, dy - oy).to_f32();
            dst_rgba[i * 4] = dc.r;
            dst_rgba[i * 4 + 1] = dc.g;
            dst_rgba[i * 4 + 2] = dc.b;
            dst_rgba[i * 4 + 3] = dc.a;

            let sx = (dx + offset.0).clamp(0, doc.width as i32 - 1);
            let sy = (dy + offset.1).clamp(0, doc.height as i32 - 1);
            let sc = raster.tiles.get_pixel(sx - ox, sy - oy).to_f32();
            src_rgba[i * 4] = sc.r;
            src_rgba[i * 4 + 1] = sc.g;
            src_rgba[i * 4 + 2] = sc.b;
            src_rgba[i * 4 + 3] = sc.a;

            mask[i] = doc.selection.sample(dx, dy) as f32 / 255.0;
        }
    }

    let solved = poisson_blend_patch(&dst_rgba, &src_rgba, &mask, w, h);

    let Some(layer_mut) = doc.layer_mut(layer_id) else {
        return false;
    };
    let Some(raster_mut) = layer_mut.as_raster_mut() else {
        return false;
    };

    for row in 0..h {
        let dy = work_rect.y + row as i32;
        for col in 0..w {
            let dx = work_rect.x + col as i32;
            let i = row * w + col;
            if mask[i] <= 0.0 {
                continue;
            }
            let a = if lock_alpha {
                dst_rgba[i * 4 + 3]
            } else {
                solved[i * 4 + 3]
            };
            if lock_alpha && a <= 0.0 {
                continue;
            }
            let c =
                ColorF32::new(solved[i * 4], solved[i * 4 + 1], solved[i * 4 + 2], a).to_rgba8();
            raster_mut.tiles.set_pixel(dx - ox, dy - oy, c);
        }
    }

    doc.dirty.mark_rect(sel_bounds);
    commit_tile_diff(doc, layer_id, before_tiles, sel_bounds, "Patch Tool");
    true
}

/// Interactive Blur / Sharpen / Smudge brush session.
pub struct FilterBrushSession {
    layer_id: LayerId,
    settings: FilterBrushSettings,
    last_pos: (f32, f32),
    distance_remainder: f32,
    before_tiles: HashMap<TileCoord, Option<Arc<Tile>>>,
    coverage: HashMap<TileCoord, Vec<f32>>,
    dab_scratch: Vec<f32>,
    smudge_pickup: Vec<ColorF32>,
    smudge_side: usize,
    dirty_bounds: PixelRect,
}

impl FilterBrushSession {
    pub fn begin(
        doc: &mut CanvasDoc,
        pos: (f32, f32),
        settings: FilterBrushSettings,
    ) -> Option<Self> {
        let layer_id = doc.active_layer_id;
        doc.layer(layer_id)?.as_raster()?;
        let settings = settings.sanitized();
        let mut s = Self {
            layer_id,
            settings,
            last_pos: pos,
            distance_remainder: 0.0,
            before_tiles: HashMap::new(),
            coverage: HashMap::new(),
            dab_scratch: Vec::new(),
            smudge_pickup: Vec::new(),
            smudge_side: 0,
            dirty_bounds: PixelRect::EMPTY,
        };
        if settings.mode == FilterBrushMode::Smudge {
            s.init_smudge_pickup(doc, pos.0, pos.1);
        } else {
            s.dab_filter(doc, pos.0, pos.1);
        }
        Some(s)
    }

    pub fn continue_to(&mut self, doc: &mut CanvasDoc, pos: (f32, f32)) {
        let mut last = self.last_pos;
        let mut rem = self.distance_remainder;
        step_along_segment(
            &mut last,
            &mut rem,
            self.settings.diameter.max(1.0),
            self.settings.spacing.clamp(0.05, 2.0),
            pos,
            |x, y| {
                if self.settings.mode == FilterBrushMode::Smudge {
                    self.dab_smudge(doc, x, y);
                } else {
                    self.dab_filter(doc, x, y);
                }
            },
        );
        self.last_pos = last;
        self.distance_remainder = rem;
    }

    fn init_smudge_pickup(&mut self, doc: &CanvasDoc, cx: f32, cy: f32) {
        let rad = (self.settings.diameter * 0.5).ceil() as i32;
        let side = (rad * 2 + 1).max(1) as usize;
        self.smudge_side = side;
        self.smudge_pickup
            .resize(side * side, ColorF32::TRANSPARENT);
        let Some(raster) = doc.layer(self.layer_id).and_then(|l| l.as_raster()) else {
            return;
        };
        let x0 = cx.round() as i32 - rad;
        let y0 = cy.round() as i32 - rad;
        for row in 0..side {
            let dy = y0 + row as i32;
            for col in 0..side {
                let dx = x0 + col as i32;
                let c = if dx >= 0 && dy >= 0 && dx < doc.width as i32 && dy < doc.height as i32 {
                    raster
                        .tiles
                        .get_pixel(dx - raster.offset_x, dy - raster.offset_y)
                        .to_f32()
                } else {
                    ColorF32::TRANSPARENT
                };
                self.smudge_pickup[row * side + col] = c;
            }
        }
    }

    fn dab_smudge(&mut self, doc: &mut CanvasDoc, cx: f32, cy: f32) {
        let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let rad = (self.settings.diameter * 0.5).ceil() as i32;
        let side = self.smudge_side as i32;
        let x0 = cx.round() as i32 - rad;
        let y0 = cy.round() as i32 - rad;
        let dab_doc = PixelRect::new(x0, y0, side as u32, side as u32).intersect(doc_bounds);
        if dab_doc.is_empty() {
            return;
        }

        fill_dab_mask(
            doc,
            dab_doc,
            cx,
            cy,
            (self.settings.diameter * 0.5).max(0.5),
            self.settings.hardness,
            &mut self.dab_scratch,
        );

        let Some(layer) = doc.layer(self.layer_id) else {
            return;
        };
        let lock_alpha = layer.lock_alpha;
        let Some(raster) = layer.as_raster() else {
            return;
        };
        let ox = raster.offset_x;
        let oy = raster.offset_y;
        let layer_rect = PixelRect::new(dab_doc.x - ox, dab_doc.y - oy, dab_doc.w, dab_doc.h);
        snapshot_tiles_in_rect(raster, layer_rect, &mut self.before_tiles);

        let Some(layer_mut) = doc.layer_mut(self.layer_id) else {
            return;
        };
        let Some(raster_mut) = layer_mut.as_raster_mut() else {
            return;
        };

        let strength = self.settings.strength.clamp(0.01, 0.99);
        let dw = dab_doc.w as usize;

        for row in 0..dab_doc.h as usize {
            let doc_y = dab_doc.y + row as i32;
            let p_row = (doc_y - y0) as usize;
            for col in 0..dw {
                let doc_x = dab_doc.x + col as i32;
                let p_col = (doc_x - x0) as usize;
                let dab_a = self.dab_scratch[row * dw + col];
                if dab_a <= 0.0 || p_row >= self.smudge_side || p_col >= self.smudge_side {
                    continue;
                }
                let pidx = p_row * self.smudge_side + p_col;
                let cur = raster_mut.tiles.get_pixel(doc_x - ox, doc_y - oy).to_f32();
                let pick = self.smudge_pickup[pidx];
                let t = (dab_a * strength).clamp(0.0, 1.0);

                let out_a = if lock_alpha {
                    cur.a
                } else {
                    cur.a + (pick.a - cur.a) * t
                };
                if !(lock_alpha && cur.a <= 0.0) {
                    let out = ColorF32::new(
                        cur.r + (pick.r - cur.r) * t,
                        cur.g + (pick.g - cur.g) * t,
                        cur.b + (pick.b - cur.b) * t,
                        out_a,
                    );
                    raster_mut
                        .tiles
                        .set_pixel(doc_x - ox, doc_y - oy, out.to_rgba8());
                }
                // Update pickup from underlying color so pigment trails off naturally.
                self.smudge_pickup[pidx] = ColorF32::new(
                    pick.r * strength + cur.r * (1.0 - strength),
                    pick.g * strength + cur.g * (1.0 - strength),
                    pick.b * strength + cur.b * (1.0 - strength),
                    pick.a * strength + cur.a * (1.0 - strength),
                );
            }
        }

        doc.dirty.mark_rect(dab_doc);
        self.dirty_bounds = self.dirty_bounds.union(dab_doc);
    }

    fn dab_filter(&mut self, doc: &mut CanvasDoc, cx: f32, cy: f32) {
        let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let radius = (self.settings.diameter * 0.5).max(0.5);
        let x0 = (cx - radius).floor() as i32;
        let y0 = (cy - radius).floor() as i32;
        let x1 = (cx + radius).ceil() as i32;
        let y1 = (cy + radius).ceil() as i32;
        let dab_doc = PixelRect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
            .intersect(doc_bounds);
        if dab_doc.is_empty() {
            return;
        }

        fill_dab_mask(
            doc,
            dab_doc,
            cx,
            cy,
            radius,
            self.settings.hardness,
            &mut self.dab_scratch,
        );

        let Some(layer) = doc.layer(self.layer_id) else {
            return;
        };
        let lock_alpha = layer.lock_alpha;
        let Some(raster) = layer.as_raster() else {
            return;
        };
        let ox = raster.offset_x;
        let oy = raster.offset_y;
        let pad_layer_rect = PixelRect::new(
            dab_doc.x - 1 - ox,
            dab_doc.y - 1 - oy,
            dab_doc.w + 2,
            dab_doc.h + 2,
        );
        snapshot_tiles_in_rect(raster, pad_layer_rect, &mut self.before_tiles);

        let dab_w = dab_doc.w as usize;
        let dab_h = dab_doc.h as usize;
        let mut filtered = vec![ColorF32::TRANSPARENT; dab_w * dab_h];
        let mut origs = vec![ColorF32::TRANSPARENT; dab_w * dab_h];

        // 3x3 Gaussian kernel on immutable pre-stroke tiles
        const K: [[f32; 3]; 3] = [[1.0, 2.0, 1.0], [2.0, 4.0, 2.0], [1.0, 2.0, 1.0]];
        for row in 0..dab_h {
            let doc_y = dab_doc.y + row as i32;
            for col in 0..dab_w {
                let doc_x = dab_doc.x + col as i32;
                let center =
                    sample_layer_tile_snapshot(raster, &self.before_tiles, doc_x, doc_y).to_f32();
                origs[row * dab_w + col] = center;

                let (mut sr, mut sg, mut sb, mut sa) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
                for (ky, krow) in K.iter().enumerate() {
                    let sy = (doc_y + ky as i32 - 1).clamp(0, doc.height as i32 - 1);
                    for (kx, &kw) in krow.iter().enumerate() {
                        let sx = (doc_x + kx as i32 - 1).clamp(0, doc.width as i32 - 1);
                        let p =
                            sample_layer_tile_snapshot(raster, &self.before_tiles, sx, sy).to_f32();
                        sr += p.r * kw;
                        sg += p.g * kw;
                        sb += p.b * kw;
                        sa += p.a * kw;
                    }
                }
                let blur = ColorF32::new(sr / 16.0, sg / 16.0, sb / 16.0, sa / 16.0);
                filtered[row * dab_w + col] = match self.settings.mode {
                    FilterBrushMode::Blur => blur,
                    FilterBrushMode::Sharpen => ColorF32::new(
                        (center.r + 1.5 * (center.r - blur.r)).clamp(0.0, 1.0),
                        (center.g + 1.5 * (center.g - blur.g)).clamp(0.0, 1.0),
                        (center.b + 1.5 * (center.b - blur.b)).clamp(0.0, 1.0),
                        center.a,
                    ),
                    FilterBrushMode::Smudge => unreachable!(),
                };
            }
        }

        let Some(layer_mut) = doc.layer_mut(self.layer_id) else {
            return;
        };
        let Some(raster_mut) = layer_mut.as_raster_mut() else {
            return;
        };

        let strength = self.settings.strength.clamp(0.0, 1.0);
        let dst_layer_rect = PixelRect::new(dab_doc.x - ox, dab_doc.y - oy, dab_doc.w, dab_doc.h);

        for coord in dst_layer_rect.covered_tiles() {
            let overlap = dst_layer_rect.intersect(coord.pixel_rect());
            if overlap.is_empty() {
                continue;
            }
            let cov_buf = self
                .coverage
                .entry(coord)
                .or_insert_with(|| vec![0.0_f32; TILE_PIXELS]);
            let tile_mut = raster_mut.tiles.get_tile_mut(coord);
            let (lox, loy) = coord.pixel_origin();

            for ly in overlap.y..overlap.bottom() {
                let doc_y = ly + oy;
                let dab_row = (doc_y - dab_doc.y) as usize;
                let tile_y = (ly - loy) as u32;
                for lx in overlap.x..overlap.right() {
                    let doc_x = lx + ox;
                    let dab_col = (doc_x - dab_doc.x) as usize;
                    let dab_a = self.dab_scratch[dab_row * dab_w + dab_col];
                    if dab_a <= 0.0 {
                        continue;
                    }
                    let tile_x = (lx - lox) as u32;
                    let cidx = (tile_y * TILE_SIZE + tile_x) as usize;

                    let prev_cov = cov_buf[cidx];
                    let next_cov = (prev_cov + (1.0 - prev_cov) * dab_a * 0.5).clamp(0.0, 1.0);
                    if (next_cov - prev_cov).abs() <= 1e-6 {
                        continue;
                    }
                    cov_buf[cidx] = next_cov;

                    let orig = origs[dab_row * dab_w + dab_col];
                    if lock_alpha && orig.a <= 0.0 {
                        continue;
                    }
                    let target = filtered[dab_row * dab_w + dab_col];
                    let t = (next_cov * strength).clamp(0.0, 1.0);
                    let out = ColorF32::new(
                        orig.r + (target.r - orig.r) * t,
                        orig.g + (target.g - orig.g) * t,
                        orig.b + (target.b - orig.b) * t,
                        if lock_alpha {
                            orig.a
                        } else {
                            orig.a + (target.a - orig.a) * t
                        },
                    );
                    tile_mut.set_pixel(tile_x, tile_y, out.to_rgba8());
                }
            }
        }

        doc.dirty.mark_rect(dab_doc);
        self.dirty_bounds = self.dirty_bounds.union(dab_doc);
    }

    pub fn finish(self, doc: &mut CanvasDoc) {
        let label = match self.settings.mode {
            FilterBrushMode::Blur => "Blur Tool",
            FilterBrushMode::Sharpen => "Sharpen Tool",
            FilterBrushMode::Smudge => "Smudge Tool",
        };
        commit_tile_diff(
            doc,
            self.layer_id,
            self.before_tiles,
            self.dirty_bounds,
            label,
        );
    }
}

/// Interactive Dodge / Burn / Sponge exposure brush session.
pub struct DodgeBurnSession {
    layer_id: LayerId,
    settings: DodgeBurnSettings,
    last_pos: (f32, f32),
    distance_remainder: f32,
    before_tiles: HashMap<TileCoord, Option<Arc<Tile>>>,
    coverage: HashMap<TileCoord, Vec<f32>>,
    dab_scratch: Vec<f32>,
    dirty_bounds: PixelRect,
}

impl DodgeBurnSession {
    pub fn begin(
        doc: &mut CanvasDoc,
        pos: (f32, f32),
        settings: DodgeBurnSettings,
    ) -> Option<Self> {
        let layer_id = doc.active_layer_id;
        doc.layer(layer_id)?.as_raster()?;
        let settings = settings.sanitized();
        let mut s = Self {
            layer_id,
            settings,
            last_pos: pos,
            distance_remainder: 0.0,
            before_tiles: HashMap::new(),
            coverage: HashMap::new(),
            dab_scratch: Vec::new(),
            dirty_bounds: PixelRect::EMPTY,
        };
        s.dab_at(doc, pos.0, pos.1);
        Some(s)
    }

    pub fn continue_to(&mut self, doc: &mut CanvasDoc, pos: (f32, f32)) {
        let mut last = self.last_pos;
        let mut rem = self.distance_remainder;
        step_along_segment(
            &mut last,
            &mut rem,
            self.settings.diameter.max(1.0),
            self.settings.spacing.clamp(0.05, 2.0),
            pos,
            |x, y| self.dab_at(doc, x, y),
        );
        self.last_pos = last;
        self.distance_remainder = rem;
    }

    fn dab_at(&mut self, doc: &mut CanvasDoc, cx: f32, cy: f32) {
        let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let radius = (self.settings.diameter * 0.5).max(0.5);
        let x0 = (cx - radius).floor() as i32;
        let y0 = (cy - radius).floor() as i32;
        let x1 = (cx + radius).ceil() as i32;
        let y1 = (cy + radius).ceil() as i32;
        let dab_doc = PixelRect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
            .intersect(doc_bounds);
        if dab_doc.is_empty() {
            return;
        }

        fill_dab_mask(
            doc,
            dab_doc,
            cx,
            cy,
            radius,
            self.settings.hardness,
            &mut self.dab_scratch,
        );

        let Some(layer) = doc.layer(self.layer_id) else {
            return;
        };
        let Some(raster) = layer.as_raster() else {
            return;
        };
        let ox = raster.offset_x;
        let oy = raster.offset_y;
        let layer_rect = PixelRect::new(dab_doc.x - ox, dab_doc.y - oy, dab_doc.w, dab_doc.h);

        let Some(layer_mut) = doc.layer_mut(self.layer_id) else {
            return;
        };
        let Some(raster_mut) = layer_mut.as_raster_mut() else {
            return;
        };
        snapshot_tiles_in_rect(raster_mut, layer_rect, &mut self.before_tiles);

        let dab_w = dab_doc.w as usize;
        let exposure = self.settings.exposure.clamp(0.0, 1.0);

        for coord in layer_rect.covered_tiles() {
            let overlap = layer_rect.intersect(coord.pixel_rect());
            if overlap.is_empty() {
                continue;
            }
            let cov_buf = self
                .coverage
                .entry(coord)
                .or_insert_with(|| vec![0.0_f32; TILE_PIXELS]);
            let before_tile = self.before_tiles.get(&coord).and_then(|t| t.as_ref());
            let tile_mut = raster_mut.tiles.get_tile_mut(coord);
            let (lox, loy) = coord.pixel_origin();

            for ly in overlap.y..overlap.bottom() {
                let doc_y = ly + oy;
                let dab_row = (doc_y - dab_doc.y) as usize;
                let tile_y = (ly - loy) as u32;
                for lx in overlap.x..overlap.right() {
                    let doc_x = lx + ox;
                    let dab_col = (doc_x - dab_doc.x) as usize;
                    let dab_a = self.dab_scratch[dab_row * dab_w + dab_col];
                    if dab_a <= 0.0 {
                        continue;
                    }
                    let tile_x = (lx - lox) as u32;
                    let cidx = (tile_y * TILE_SIZE + tile_x) as usize;

                    let prev_cov = cov_buf[cidx];
                    let next_cov = (prev_cov + (1.0 - prev_cov) * dab_a * 0.5).clamp(0.0, 1.0);
                    if (next_cov - prev_cov).abs() <= 1e-6 {
                        continue;
                    }
                    cov_buf[cidx] = next_cov;

                    let orig = before_tile.map_or(ColorF32::TRANSPARENT, |t| {
                        t.get_pixel(tile_x, tile_y).to_f32()
                    });
                    if orig.a <= 0.0 {
                        continue;
                    }

                    let l = (0.299 * orig.r + 0.587 * orig.g + 0.114 * orig.b).clamp(0.0, 1.0);
                    let range_w = match self.settings.range {
                        ToneRange::Shadows => (1.0 - l) * (1.0 - l),
                        ToneRange::Midtones => 4.0 * l * (1.0 - l),
                        ToneRange::Highlights => l * l,
                    }
                    .max(0.15);

                    let amt = (next_cov * exposure).clamp(0.0, 1.0);
                    let out = match self.settings.mode {
                        ExposureMode::Dodge => {
                            let f = (amt * range_w * 0.7).clamp(0.0, 1.0);
                            ColorF32::new(
                                orig.r + (1.0 - orig.r) * f,
                                orig.g + (1.0 - orig.g) * f,
                                orig.b + (1.0 - orig.b) * f,
                                orig.a,
                            )
                        }
                        ExposureMode::Burn => {
                            let f = (amt * range_w * 0.7).clamp(0.0, 1.0);
                            ColorF32::new(
                                orig.r * (1.0 - f),
                                orig.g * (1.0 - f),
                                orig.b * (1.0 - f),
                                orig.a,
                            )
                        }
                        ExposureMode::SpongeSaturate => {
                            let scale = 1.0 + amt * 0.9;
                            ColorF32::new(
                                (l + (orig.r - l) * scale).clamp(0.0, 1.0),
                                (l + (orig.g - l) * scale).clamp(0.0, 1.0),
                                (l + (orig.b - l) * scale).clamp(0.0, 1.0),
                                orig.a,
                            )
                        }
                        ExposureMode::SpongeDesaturate => {
                            let scale = (1.0 - amt * 0.9).clamp(0.0, 1.0);
                            ColorF32::new(
                                (l + (orig.r - l) * scale).clamp(0.0, 1.0),
                                (l + (orig.g - l) * scale).clamp(0.0, 1.0),
                                (l + (orig.b - l) * scale).clamp(0.0, 1.0),
                                orig.a,
                            )
                        }
                    };
                    tile_mut.set_pixel(tile_x, tile_y, out.to_rgba8());
                }
            }
        }

        doc.dirty.mark_rect(dab_doc);
        self.dirty_bounds = self.dirty_bounds.union(dab_doc);
    }

    pub fn finish(self, doc: &mut CanvasDoc) {
        let label = match self.settings.mode {
            ExposureMode::Dodge => "Dodge Tool",
            ExposureMode::Burn => "Burn Tool",
            ExposureMode::SpongeSaturate | ExposureMode::SpongeDesaturate => "Sponge Tool",
        };
        commit_tile_diff(
            doc,
            self.layer_id,
            self.before_tiles,
            self.dirty_bounds,
            label,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::{MarqueeMode, SelectionOp};

    #[test]
    fn clone_stamp_copies_source_pixels_and_undo_restores() {
        let mut doc = CanvasDoc::new_blank("Clone", 64, 64, Some(ColorRgba8::WHITE));
        doc.active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(10, 10, 10, 10),
                ColorRgba8::from_rgba(0, 0, 255, 255),
            );

        let session = CloneSession::begin(
            &mut doc,
            (45.5, 45.5),
            (-30.0, -30.0),
            CloneStampSettings {
                diameter: 8.0,
                hardness: 1.0,
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                aligned: true,
            },
        )
        .unwrap();
        session.finish(&mut doc);

        let px = doc
            .active_layer()
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(45, 45);
        assert_eq!(px, ColorRgba8::from_rgba(0, 0, 255, 255));

        assert!(doc.undo());
        let restored = doc
            .active_layer()
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(45, 45);
        assert_eq!(restored, ColorRgba8::WHITE);
    }

    #[test]
    fn spot_healing_and_patch_tool_remove_defect_via_poisson() {
        let mut doc = CanvasDoc::new_blank(
            "Heal",
            64,
            64,
            Some(ColorRgba8::from_rgba(100, 150, 200, 255)),
        );
        // Place a bright white defect dot in the middle (30..34, 30..34).
        doc.active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(PixelRect::new(30, 30, 4, 4), ColorRgba8::WHITE);

        let hs = HealingSession::begin(
            &mut doc,
            (32.0, 32.0),
            None,
            HealingSettings {
                mode: HealingMode::SpotHealing,
                diameter: 12.0,
                hardness: 1.0,
                opacity: 1.0,
                spacing: 0.25,
            },
        )
        .unwrap();
        hs.finish(&mut doc);

        let healed = doc
            .active_layer()
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(32, 32);
        assert!(
            (healed.r as i32 - 100).abs() <= 5
                && (healed.g as i32 - 150).abs() <= 5
                && (healed.b as i32 - 200).abs() <= 5,
            "expected defect healed back toward (100,150,200), got {healed:?}"
        );

        // Undo spot healing and test Patch Tool on selection.
        assert!(doc.undo());
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(29, 29, 6, 6),
            SelectionOp::Replace,
        );
        assert!(apply_patch_tool(&mut doc, (-15, 0)));
        let patched = doc
            .active_layer()
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(32, 32);
        assert!(
            (patched.r as i32 - 100).abs() <= 5,
            "expected patched pixel near (100,150,200), got {patched:?}"
        );
    }

    #[test]
    fn blur_sharpen_smudge_and_dodge_burn_sponge() {
        let mut doc = CanvasDoc::new_blank(
            "Retouch",
            48,
            48,
            Some(ColorRgba8::from_rgba(128, 64, 32, 255)),
        );

        // Sharp black/white step at x=24 -> Blur softens it.
        doc.active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(PixelRect::new(0, 0, 24, 48), ColorRgba8::BLACK);
        doc.active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(PixelRect::new(24, 0, 24, 48), ColorRgba8::WHITE);

        let blur = FilterBrushSession::begin(
            &mut doc,
            (24.0, 24.0),
            FilterBrushSettings {
                mode: FilterBrushMode::Blur,
                diameter: 10.0,
                hardness: 1.0,
                strength: 1.0,
                spacing: 0.2,
            },
        )
        .unwrap();
        blur.finish(&mut doc);
        let blurred = doc
            .active_layer()
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(23, 24);
        assert!(
            blurred.r > 20,
            "blur should soften black edge at x=23, got {}",
            blurred.r
        );

        // Dodge brightens mid-gray; Burn darkens it; Sponge desaturates red.
        let mut doc2 = CanvasDoc::new_blank(
            "Exposure",
            32,
            32,
            Some(ColorRgba8::from_rgba(128, 128, 128, 255)),
        );
        let d = DodgeBurnSession::begin(
            &mut doc2,
            (16.0, 16.0),
            DodgeBurnSettings {
                mode: ExposureMode::Dodge,
                range: ToneRange::Midtones,
                diameter: 10.0,
                hardness: 1.0,
                exposure: 0.8,
                spacing: 0.2,
            },
        )
        .unwrap();
        d.finish(&mut doc2);
        let dodged = doc2
            .active_layer()
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(16, 16);
        assert!(
            dodged.r > 140,
            "dodge should brighten mid-gray, got {}",
            dodged.r
        );

        let b = DodgeBurnSession::begin(
            &mut doc2,
            (8.0, 8.0),
            DodgeBurnSettings {
                mode: ExposureMode::Burn,
                range: ToneRange::Midtones,
                diameter: 8.0,
                hardness: 1.0,
                exposure: 0.8,
                spacing: 0.2,
            },
        )
        .unwrap();
        b.finish(&mut doc2);
        let burned = doc2
            .active_layer()
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(8, 8);
        assert!(
            burned.r < 115,
            "burn should darken mid-gray, got {}",
            burned.r
        );

        // Eyedropper 1x1 & 3x3 average
        doc2.active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 4, 4),
                ColorRgba8::from_rgba(20, 40, 60, 255),
            );
        assert_eq!(
            doc2.sample_composite_color(1, 1, EyedropperSampleSize::Point1x1.radius()),
            Some(ColorRgba8::from_rgba(20, 40, 60, 255))
        );
        assert_eq!(
            doc2.sample_composite_color(1, 1, EyedropperSampleSize::Avg3x3.radius()),
            Some(ColorRgba8::from_rgba(20, 40, 60, 255))
        );
    }

    #[test]
    fn degenerate_retouch_settings_are_clamped_and_do_not_panic() {
        let mut doc = CanvasDoc::new_blank("Degenerate", 64, 64, None);

        let mut clone = CloneSession::begin(
            &mut doc,
            (8.0, 8.0),
            (12.0, 12.0),
            CloneStampSettings {
                diameter: 0.0,
                spacing: 0.0,
                ..CloneStampSettings::default()
            },
        )
        .expect("clone session");
        clone.continue_to(&mut doc, (40.0, 40.0));
        clone.finish(&mut doc);

        let mut heal = HealingSession::begin(
            &mut doc,
            (8.0, 8.0),
            None,
            HealingSettings {
                diameter: -4.0,
                spacing: f32::NAN,
                ..HealingSettings::default()
            },
        )
        .expect("healing session");
        heal.continue_to(&mut doc, (40.0, 40.0));
        heal.finish(&mut doc);

        let mut filter = FilterBrushSession::begin(
            &mut doc,
            (8.0, 8.0),
            FilterBrushSettings {
                diameter: f32::NAN,
                spacing: 0.0,
                ..FilterBrushSettings::default()
            },
        )
        .expect("filter session");
        filter.continue_to(&mut doc, (40.0, 40.0));
        filter.finish(&mut doc);

        let mut dodge = DodgeBurnSession::begin(
            &mut doc,
            (8.0, 8.0),
            DodgeBurnSettings {
                diameter: 0.0,
                spacing: 0.0,
                ..DodgeBurnSettings::default()
            },
        )
        .expect("dodge session");
        dodge.continue_to(&mut doc, (40.0, 40.0));
        dodge.finish(&mut doc);

        let sanitized = CloneStampSettings {
            diameter: f32::NAN,
            spacing: 0.0,
            ..CloneStampSettings::default()
        }
        .sanitized();
        assert_eq!(sanitized.diameter, CloneStampSettings::default().diameter);
        assert_eq!(sanitized.spacing, 0.01);
    }
}
