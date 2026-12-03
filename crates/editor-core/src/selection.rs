//! Selection masks, Marquee/Lasso/Magic Wand operations, Feather, Morphology,
//! Sobel edge-snapping, and merged marching-ants contour extraction.

use std::collections::VecDeque;

use crate::color::ColorRgba8;
use crate::compositor::{CompositorScratch, FilterLayerCache, composite_tile_subrect_with_cache};
use crate::document::CanvasDoc;
use crate::tile::{MaskTileGrid, PixelRect, TILE_SIZE, TileCoord};

/// How a new selection combines with an existing selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SelectionOp {
    Replace,
    Add,
    Subtract,
    Intersect,
}

/// Marquee shape variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MarqueeMode {
    Rectangular,
    Elliptical,
    SingleRow,
    SingleColumn,
}

/// Lasso selection variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LassoMode {
    Freehand,
    Polygonal,
    Magnetic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MarqueeSettings {
    pub mode: MarqueeMode,
}

impl Default for MarqueeSettings {
    fn default() -> Self {
        Self {
            mode: MarqueeMode::Rectangular,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LassoSettings {
    pub mode: LassoMode,
    pub magnetic_radius: i32,
}

impl Default for LassoSettings {
    fn default() -> Self {
        Self {
            mode: LassoMode::Freehand,
            magnetic_radius: 10,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MagicWandSettings {
    pub tolerance: u8,
    pub contiguous: bool,
}

impl Default for MagicWandSettings {
    fn default() -> Self {
        Self {
            tolerance: 32,
            contiguous: true,
        }
    }
}

/// Sparse 256x256 selection mask with cached bounding box and merged contour segments.
#[derive(Clone, Debug)]
pub struct SelectionMask {
    mask: MaskTileGrid,
    bounds: PixelRect,
    active: bool,
    contour_runs: Vec<([i32; 2], [i32; 2])>,
    revision: u64,
}

impl Default for SelectionMask {
    fn default() -> Self {
        Self::empty()
    }
}

impl SelectionMask {
    pub fn empty() -> Self {
        Self {
            mask: MaskTileGrid::new(0),
            bounds: PixelRect::EMPTY,
            active: false,
            contour_runs: Vec::new(),
            revision: 0,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        !self.active || self.bounds.is_empty()
    }

    #[inline]
    pub fn bounds(&self) -> PixelRect {
        self.bounds
    }

    #[inline]
    pub fn contour_runs(&self) -> &[([i32; 2], [i32; 2])] {
        &self.contour_runs
    }

    /// Monotonic version used by UI overlays to avoid rebuilding cached mask textures.
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[inline]
    pub(crate) fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    #[inline]
    pub fn sample(&self, x: i32, y: i32) -> u8 {
        if !self.active {
            return 0;
        }
        self.mask.sample(x, y)
    }

    pub fn clear(&mut self) {
        self.mask = MaskTileGrid::new(0);
        self.bounds = PixelRect::EMPTY;
        self.active = false;
        self.contour_runs.clear();
        self.bump_revision();
    }

    pub fn select_all(&mut self, doc_w: u32, doc_h: u32) {
        self.mask = MaskTileGrid::new(255);
        self.bounds = PixelRect::new(0, 0, doc_w, doc_h);
        self.active = doc_w > 0 && doc_h > 0;
        let w = doc_w as i32;
        let h = doc_h as i32;
        self.contour_runs = if self.active {
            vec![
                ([0, 0], [w, 0]),
                ([0, h], [w, h]),
                ([0, 0], [0, h]),
                ([w, 0], [w, h]),
            ]
        } else {
            Vec::new()
        };
        self.bump_revision();
    }

    pub fn invert(&mut self, doc_w: u32, doc_h: u32) {
        if self.is_empty() {
            self.select_all(doc_w, doc_h);
            return;
        }
        self.mask.invert();
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Moves the selection border by `(dx, dy)` document pixels.
    ///
    /// Parts that leave the document are clipped, matching the rest of the selection model.
    /// Returns `false` only when there is no selection to move.
    pub fn translate(&mut self, dx: i32, dy: i32, doc_w: u32, doc_h: u32) -> bool {
        if self.is_empty() {
            return false;
        }
        if dx == 0 && dy == 0 {
            return true;
        }

        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        let dest = PixelRect::new(
            self.bounds.x.saturating_add(dx),
            self.bounds.y.saturating_add(dy),
            self.bounds.w,
            self.bounds.h,
        )
        .intersect(doc_bounds);

        if dest.is_empty() {
            self.clear();
            return true;
        }

        let mut moved = MaskTileGrid::new(0);
        let solid = self.mask.tiles.is_empty()
            && self.mask.default_value == 255
            && self.bounds == doc_bounds;
        if solid {
            // A rectangular selection shifts as one solid block; fill whole tiles and build the
            // four contour edges directly so holding an arrow key never walks every pixel.
            moved.fill_rect(dest, 255);
            let (x0, y0, x1, y1) = (dest.x, dest.y, dest.right(), dest.bottom());
            self.contour_runs = vec![
                ([x0, y0], [x1, y0]),
                ([x0, y1], [x1, y1]),
                ([x0, y0], [x0, y1]),
                ([x1, y0], [x1, y1]),
            ];
        } else {
            moved = self.mask.translated(dx, dy, dest);
            self.contour_runs.clear();
        }

        self.mask = moved;
        self.active = true;
        self.bounds = dest;
        if !solid {
            self.rebuild_contour(doc_w, doc_h);
        } else {
            self.bump_revision();
        }
        true
    }

    /// Applies a Marquee selection (`Rectangular`, `Elliptical`, `SingleRow`, or `SingleColumn`).
    pub fn apply_marquee(
        &mut self,
        mode: MarqueeMode,
        rect: PixelRect,
        op: SelectionOp,
        doc_w: u32,
        doc_h: u32,
    ) {
        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        let shape_rect = match mode {
            MarqueeMode::Rectangular | MarqueeMode::Elliptical => rect.intersect(doc_bounds),
            MarqueeMode::SingleRow => PixelRect::new(0, rect.y, doc_w, 1).intersect(doc_bounds),
            MarqueeMode::SingleColumn => PixelRect::new(rect.x, 0, 1, doc_h).intersect(doc_bounds),
        };

        if shape_rect.is_empty() {
            if matches!(op, SelectionOp::Replace | SelectionOp::Intersect) {
                self.clear();
            }
            return;
        }

        let eval_alpha = |x: i32, y: i32| -> u8 {
            match mode {
                MarqueeMode::Rectangular | MarqueeMode::SingleRow | MarqueeMode::SingleColumn => {
                    255
                }
                MarqueeMode::Elliptical => {
                    let rx = (shape_rect.w as f32 * 0.5).max(0.5);
                    let ry = (shape_rect.h as f32 * 0.5).max(0.5);
                    let cx = shape_rect.x as f32 + rx;
                    let cy = shape_rect.y as f32 + ry;
                    let nx = ((x as f32 + 0.5) - cx) / rx;
                    let ny = ((y as f32 + 0.5) - cy) / ry;
                    let d = (nx * nx + ny * ny).sqrt();
                    let px_span = (1.0 / rx.min(ry)).min(0.35);
                    if d <= 1.0 - px_span {
                        255
                    } else if d >= 1.0 + px_span {
                        0
                    } else {
                        let t = 1.0 - (d - (1.0 - px_span)) / (2.0 * px_span);
                        (t.clamp(0.0, 1.0) * 255.0).round() as u8
                    }
                }
            }
        };

        self.apply_region_eval(shape_rect, op, doc_w, doc_h, eval_alpha);
    }

    /// Applies a closed polygon selection using even-odd scanline rasterization.
    pub fn apply_polygon(
        &mut self,
        points: &[(f32, f32)],
        op: SelectionOp,
        doc_w: u32,
        doc_h: u32,
    ) {
        if points.len() < 3 {
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &(x, y) in points {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }

        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        let x0 = min_x.floor() as i32;
        let y0 = min_y.floor() as i32;
        let x1 = max_x.ceil() as i32;
        let y1 = max_y.ceil() as i32;
        let poly_rect = PixelRect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
            .intersect(doc_bounds);

        if poly_rect.is_empty() {
            if matches!(op, SelectionOp::Replace | SelectionOp::Intersect) {
                self.clear();
            }
            return;
        }

        let w = poly_rect.w as usize;
        let h = poly_rect.h as usize;
        let mut bitmap = vec![0_u8; w * h];
        let mut intersections = Vec::with_capacity(32);
        let n = points.len();

        for row in 0..h {
            let py = poly_rect.y as f32 + row as f32 + 0.5;
            intersections.clear();
            for i in 0..n {
                let (x_a, y_a) = points[i];
                let (x_b, y_b) = points[(i + 1) % n];
                if (y_a <= py && y_b > py) || (y_b <= py && y_a > py) {
                    let t = (py - y_a) / (y_b - y_a);
                    intersections.push(x_a + t * (x_b - x_a));
                }
            }
            intersections.sort_by(f32::total_cmp);
            for pair in intersections.as_chunks::<2>().0 {
                let sx0 = (pair[0] - 0.5).ceil().max(poly_rect.x as f32) as i32;
                let sx1 = (pair[1] - 0.5).floor().min((poly_rect.right() - 1) as f32) as i32;
                if sx1 >= sx0 {
                    for x in sx0..=sx1 {
                        bitmap[row * w + (x - poly_rect.x) as usize] = 255;
                    }
                }
            }
        }

        self.apply_region_eval(poly_rect, op, doc_w, doc_h, |x, y| {
            bitmap[(y - poly_rect.y) as usize * w + (x - poly_rect.x) as usize]
        });
    }

    /// Applies Magic Wand color-tolerance selection on the composited document image.
    pub fn apply_magic_wand(
        &mut self,
        doc: &CanvasDoc,
        start_x: i32,
        start_y: i32,
        tolerance: u8,
        contiguous: bool,
        op: SelectionOp,
    ) {
        let flat = doc.export_flattened_rgba8();
        self.apply_magic_wand_rgba(
            &flat, doc.width, doc.height, start_x, start_y, tolerance, contiguous, op,
        );
    }

    /// Applies Magic Wand color-tolerance selection on a pre-flattened RGBA8 buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_magic_wand_rgba(
        &mut self,
        flat: &[u8],
        doc_w: u32,
        doc_h: u32,
        start_x: i32,
        start_y: i32,
        tolerance: u8,
        contiguous: bool,
        op: SelectionOp,
    ) {
        if start_x < 0 || start_y < 0 || start_x >= doc_w as i32 || start_y >= doc_h as i32 {
            return;
        }
        let w = doc_w as usize;
        let h = doc_h as usize;
        if flat.len() < w * h * 4 {
            return;
        }
        let seed_idx = (start_y as usize * w + start_x as usize) * 4;
        let seed = [
            flat[seed_idx],
            flat[seed_idx + 1],
            flat[seed_idx + 2],
            flat[seed_idx + 3],
        ];
        let tol = tolerance as i32;

        let matches_seed = |idx: usize| -> bool {
            let dr = (flat[idx] as i32 - seed[0] as i32).abs();
            let dg = (flat[idx + 1] as i32 - seed[1] as i32).abs();
            let db = (flat[idx + 2] as i32 - seed[2] as i32).abs();
            let da = (flat[idx + 3] as i32 - seed[3] as i32).abs();
            dr <= tol && dg <= tol && db <= tol && da <= tol
        };

        let mut selected = vec![0_u8; w * h];
        let mut min_x = w as i32;
        let mut min_y = h as i32;
        let mut max_x = -1_i32;
        let mut max_y = -1_i32;

        if contiguous {
            let mut visited = vec![false; w * h];
            let mut queue = VecDeque::new();
            let start_p = start_y as usize * w + start_x as usize;
            visited[start_p] = true;
            queue.push_back((start_x, start_y));

            while let Some((cx, cy)) = queue.pop_front() {
                let p = cy as usize * w + cx as usize;
                if !matches_seed(p * 4) {
                    continue;
                }
                selected[p] = 255;
                min_x = min_x.min(cx);
                min_y = min_y.min(cy);
                max_x = max_x.max(cx);
                max_y = max_y.max(cy);

                let neighbors = [(cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)];
                for (nx, ny) in neighbors {
                    if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                        let np = ny as usize * w + nx as usize;
                        if !visited[np] {
                            visited[np] = true;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }
        } else {
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let p = y as usize * w + x as usize;
                    if matches_seed(p * 4) {
                        selected[p] = 255;
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
        }

        if max_x < min_x || max_y < min_y {
            if matches!(op, SelectionOp::Replace | SelectionOp::Intersect) {
                self.clear();
            }
            return;
        }

        let wand_rect = PixelRect::new(
            min_x,
            min_y,
            (max_x - min_x + 1) as u32,
            (max_y - min_y + 1) as u32,
        );
        self.apply_region_eval(wand_rect, op, doc_w, doc_h, |x, y| {
            selected[y as usize * w + x as usize]
        });
    }

    /// Selects pixels whose RGB values are within `tolerance` of `target` on the composited image.
    /// Unlike Magic Wand this is not seeded by a click, so it can select a color globally.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_color_range_rgba(
        &mut self,
        flat: &[u8],
        doc_w: u32,
        doc_h: u32,
        target: ColorRgba8,
        tolerance: u8,
        contiguous: bool,
        op: SelectionOp,
    ) {
        let w = doc_w as usize;
        let h = doc_h as usize;
        if w == 0 || h == 0 || flat.len() < w * h * 4 {
            return;
        }
        let tol = tolerance as i32;
        let matches = |idx: usize| -> bool {
            (flat[idx] as i32 - target.r as i32).abs() <= tol
                && (flat[idx + 1] as i32 - target.g as i32).abs() <= tol
                && (flat[idx + 2] as i32 - target.b as i32).abs() <= tol
        };

        let mut selected = vec![0_u8; w * h];
        let mut min_x = w as i32;
        let mut min_y = h as i32;
        let mut max_x = -1_i32;
        let mut max_y = -1_i32;
        if contiguous {
            let mut visited = vec![false; w * h];
            for sy in 0..h as i32 {
                for sx in 0..w as i32 {
                    let start = sy as usize * w + sx as usize;
                    if visited[start] || !matches(start * 4) {
                        continue;
                    }
                    let mut queue = VecDeque::new();
                    queue.push_back((sx, sy));
                    visited[start] = true;
                    while let Some((x, y)) = queue.pop_front() {
                        let p = y as usize * w + x as usize;
                        if !matches(p * 4) {
                            continue;
                        }
                        selected[p] = 255;
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                        for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                            if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                                let np = ny as usize * w + nx as usize;
                                if !visited[np] {
                                    visited[np] = true;
                                    queue.push_back((nx, ny));
                                }
                            }
                        }
                    }
                }
            }
        } else {
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let p = y as usize * w + x as usize;
                    if matches(p * 4) {
                        selected[p] = 255;
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
        }

        if max_x < min_x || max_y < min_y {
            if matches!(op, SelectionOp::Replace | SelectionOp::Intersect) {
                self.clear();
            }
            return;
        }
        let rect = PixelRect::new(
            min_x,
            min_y,
            (max_x - min_x + 1) as u32,
            (max_y - min_y + 1) as u32,
        );
        self.apply_region_eval(rect, op, doc_w, doc_h, |x, y| {
            selected[y as usize * w + x as usize]
        });
    }

    /// Applies a translation/scale/rotation about the selection bounds centre.
    #[allow(clippy::too_many_arguments)]
    pub fn transform_affine(
        &mut self,
        offset_x: f32,
        offset_y: f32,
        scale_x: f32,
        scale_y: f32,
        angle_deg: f32,
        doc_w: u32,
        doc_h: u32,
    ) -> bool {
        if self.is_empty() {
            return false;
        }
        let bounds = self.bounds;
        let cx = bounds.x as f32 + bounds.w as f32 * 0.5;
        let cy = bounds.y as f32 + bounds.h as f32 * 0.5;
        let sx = if scale_x.is_finite() {
            scale_x.clamp(0.01, 100.0)
        } else {
            1.0
        };
        let sy = if scale_y.is_finite() {
            scale_y.clamp(0.01, 100.0)
        } else {
            1.0
        };
        let angle = if angle_deg.is_finite() {
            angle_deg.to_radians()
        } else {
            0.0
        };
        let (sin, cos) = angle.sin_cos();
        let map = |x: f32, y: f32| -> (f32, f32) {
            let dx = (x - cx) * sx;
            let dy = (y - cy) * sy;
            (
                cx + dx * cos - dy * sin + offset_x,
                cy + dx * sin + dy * cos + offset_y,
            )
        };

        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for (x, y) in [
            (bounds.x as f32, bounds.y as f32),
            (bounds.right() as f32, bounds.y as f32),
            (bounds.right() as f32, bounds.bottom() as f32),
            (bounds.x as f32, bounds.bottom() as f32),
        ] {
            let (tx, ty) = map(x, y);
            min_x = min_x.min(tx);
            min_y = min_y.min(ty);
            max_x = max_x.max(tx);
            max_y = max_y.max(ty);
        }
        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        let out = PixelRect::new(
            min_x.floor() as i32,
            min_y.floor() as i32,
            (max_x.ceil() - min_x.floor()).max(1.0) as u32,
            (max_y.ceil() - min_y.floor()).max(1.0) as u32,
        )
        .intersect(doc_bounds);
        if out.is_empty() {
            self.clear();
            return true;
        }

        let sample = |x: i32, y: i32| -> f32 {
            if x < 0 || y < 0 || x >= doc_w as i32 || y >= doc_h as i32 {
                0.0
            } else {
                self.sample(x, y) as f32
            }
        };
        let mut new_mask = MaskTileGrid::new(0);
        for y in out.y..out.bottom() {
            for x in out.x..out.right() {
                let dx = x as f32 + 0.5 - cx - offset_x;
                let dy = y as f32 + 0.5 - cy - offset_y;
                let source_x = cx + (dx * cos + dy * sin) / sx;
                let source_y = cy + (-dx * sin + dy * cos) / sy;
                let fx = source_x - 0.5;
                let fy = source_y - 0.5;
                let x0f = fx.floor();
                let y0f = fy.floor();
                let tx = fx - x0f;
                let ty = fy - y0f;
                let x0 = x0f as i32;
                let y0 = y0f as i32;
                let v = sample(x0, y0) * (1.0 - tx) * (1.0 - ty)
                    + sample(x0 + 1, y0) * tx * (1.0 - ty)
                    + sample(x0, y0 + 1) * (1.0 - tx) * ty
                    + sample(x0 + 1, y0 + 1) * tx * ty;
                let v = v.round().clamp(0.0, 255.0) as u8;
                if v > 0 {
                    new_mask.set_pixel(x, y, v);
                }
            }
        }
        self.mask = new_mask;
        self.active = true;
        self.rebuild_contour(doc_w, doc_h);
        true
    }

    /// Adjusts selection-edge contrast around the 50% alpha midpoint.
    pub fn contrast(&mut self, amount: f32, doc_w: u32, doc_h: u32) {
        if self.is_empty() || !amount.is_finite() || amount.abs() < 1e-3 {
            return;
        }
        let factor = (1.0 + amount * 3.0).clamp(0.05, 4.0);
        let bounds = self.bounds.intersect(PixelRect::new(0, 0, doc_w, doc_h));
        let mut new_mask = MaskTileGrid::new(0);
        for y in bounds.y..bounds.bottom() {
            for x in bounds.x..bounds.right() {
                let t = self.sample(x, y) as f32 / 255.0;
                let v = (((t - 0.5) * factor + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                if v > 0 {
                    new_mask.set_pixel(x, y, v);
                }
            }
        }
        self.mask = new_mask;
        self.active = true;
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Refine Edge: shift the edge, smooth the contour, feather, then increase edge contrast.
    #[allow(clippy::too_many_arguments)]
    pub fn refine(
        &mut self,
        smooth: u32,
        feather: f32,
        contrast: f32,
        shift: i32,
        doc_w: u32,
        doc_h: u32,
    ) {
        if self.is_empty() {
            return;
        }
        if shift != 0 {
            self.expand_contract(shift, doc_w, doc_h);
        }
        if smooth > 0 {
            self.smooth(smooth, doc_w, doc_h);
        }
        if feather > 0.05 {
            self.feather(feather, doc_w, doc_h);
        }
        if contrast.abs() > 1e-3 {
            self.contrast(contrast, doc_w, doc_h);
        }
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Feathers the selection using a separable 1D Gaussian blur of standard deviation `radius`.
    pub fn feather(&mut self, radius: f32, doc_w: u32, doc_h: u32) {
        if self.is_empty() || radius <= 0.05 {
            return;
        }
        let sigma = radius.clamp(0.5, 100.0);
        let k_rad = (sigma * 2.5).ceil() as i32;
        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        let work_rect = self.bounds.expand(k_rad).intersect(doc_bounds);
        if work_rect.is_empty() {
            return;
        }

        let mut kernel = Vec::with_capacity((k_rad * 2 + 1) as usize);
        let mut sum = 0.0_f32;
        for i in -k_rad..=k_rad {
            let v = (-(i as f32 * i as f32) / (2.0 * sigma * sigma)).exp();
            kernel.push(v);
            sum += v;
        }
        for v in &mut kernel {
            *v /= sum;
        }

        let w = work_rect.w as usize;
        let h = work_rect.h as usize;
        let mut src = vec![0.0_f32; w * h];
        let mut horiz = vec![0.0_f32; w * h];

        for row in 0..h {
            let y = work_rect.y + row as i32;
            for col in 0..w {
                let x = work_rect.x + col as i32;
                src[row * w + col] = self.sample(x, y) as f32;
            }
        }

        // Horizontal pass
        for row in 0..h {
            for col in 0..w {
                let mut acc = 0.0_f32;
                for (ki, &kw) in kernel.iter().enumerate() {
                    let sc = (col as i32 + ki as i32 - k_rad).clamp(0, w as i32 - 1) as usize;
                    acc += src[row * w + sc] * kw;
                }
                horiz[row * w + col] = acc;
            }
        }

        // Vertical pass & writeback
        let mut new_mask = if self.mask.default_value > 0 {
            self.mask.clone()
        } else {
            MaskTileGrid::new(0)
        };
        for row in 0..h {
            let y = work_rect.y + row as i32;
            for col in 0..w {
                let x = work_rect.x + col as i32;
                let mut acc = 0.0_f32;
                for (ki, &kw) in kernel.iter().enumerate() {
                    let sr = (row as i32 + ki as i32 - k_rad).clamp(0, h as i32 - 1) as usize;
                    acc += horiz[sr * w + col] * kw;
                }
                let val = acc.round().clamp(0.0, 255.0) as u8;
                new_mask.set_pixel(x, y, val);
            }
        }

        self.mask = new_mask;
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Populates this selection directly from `(x, y, alpha)` coordinates.
    pub fn apply_alpha_points(&mut self, pts: &[(i32, i32, u8)], doc_w: u32, doc_h: u32) {
        let mut new_mask = MaskTileGrid::new(0);
        for &(x, y, a) in pts {
            if x >= 0 && y >= 0 && x < doc_w as i32 && y < doc_h as i32 && a > 0 {
                new_mask.set_pixel(x, y, a);
            }
        }
        self.mask = new_mask;
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Expands (`delta > 0`) or contracts (`delta < 0`) the selection mask by a circular disk.
    pub fn expand_contract(&mut self, delta: i32, doc_w: u32, doc_h: u32) {
        if self.is_empty() || delta == 0 {
            return;
        }
        let rad = delta.abs().min(100);
        let rad_sq = rad * rad;
        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        let work_rect = if delta > 0 {
            self.bounds.expand(rad).intersect(doc_bounds)
        } else {
            self.bounds.intersect(doc_bounds)
        };
        if work_rect.is_empty() {
            return;
        }

        let mut offsets = Vec::new();
        for dy in -rad..=rad {
            for dx in -rad..=rad {
                if dx * dx + dy * dy <= rad_sq {
                    offsets.push((dx, dy));
                }
            }
        }

        let w = work_rect.w as usize;
        let h = work_rect.h as usize;
        let mut out = vec![0_u8; w * h];

        if delta > 0 {
            for row in 0..h {
                let y = work_rect.y + row as i32;
                for col in 0..w {
                    let x = work_rect.x + col as i32;
                    let mut best = 0_u8;
                    for &(dx, dy) in &offsets {
                        let sx = x + dx;
                        let sy = y + dy;
                        if sx >= 0 && sy >= 0 && sx < doc_w as i32 && sy < doc_h as i32 {
                            best = best.max(self.sample(sx, sy));
                            if best == 255 {
                                break;
                            }
                        }
                    }
                    out[row * w + col] = best;
                }
            }
        } else {
            for row in 0..h {
                let y = work_rect.y + row as i32;
                for col in 0..w {
                    let x = work_rect.x + col as i32;
                    let mut best = 255_u8;
                    for &(dx, dy) in &offsets {
                        let sx = x + dx;
                        let sy = y + dy;
                        let v = if sx >= 0 && sy >= 0 && sx < doc_w as i32 && sy < doc_h as i32 {
                            self.sample(sx, sy)
                        } else {
                            0
                        };
                        best = best.min(v);
                        if best == 0 {
                            break;
                        }
                    }
                    out[row * w + col] = best;
                }
            }
        }

        let mut new_mask = MaskTileGrid::new(0);
        for row in 0..h {
            let y = work_rect.y + row as i32;
            for col in 0..w {
                let x = work_rect.x + col as i32;
                let v = out[row * w + col];
                if v > 0 {
                    new_mask.set_pixel(x, y, v);
                }
            }
        }
        self.mask = new_mask;
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Replaces the selection with the band of pixels within `width` of its border.
    /// Corresponds to Select > Modify > Border.
    pub fn border(&mut self, width: u32, doc_w: u32, doc_h: u32) {
        if self.is_empty() || width == 0 {
            return;
        }
        let outer = self.clone();
        let mut inner = self.clone();
        inner.expand_contract(-(width.min(100) as i32), doc_w, doc_h);
        let bounds = outer.bounds;
        let mut new_mask = MaskTileGrid::new(0);
        for y in bounds.y..bounds.bottom() {
            for x in bounds.x..bounds.right() {
                let v = outer.sample(x, y).saturating_sub(inner.sample(x, y));
                if v > 0 {
                    new_mask.set_pixel(x, y, v);
                }
            }
        }
        self.mask = new_mask;
        self.active = true;
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Averages selection alpha over a square window of `radius`, softening jagged
    /// marching-ant edges (Select > Modify > Smooth). Uses a summed-area table so the
    /// cost is independent of the radius.
    pub fn smooth(&mut self, radius: u32, doc_w: u32, doc_h: u32) {
        let r = radius.min(50) as i32;
        if self.is_empty() || r == 0 {
            return;
        }
        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        let work = self.bounds.expand(r).intersect(doc_bounds);
        if work.is_empty() {
            return;
        }
        let w = work.w as usize;
        let h = work.h as usize;
        let stride = w + 1;
        let mut sat = vec![0.0_f32; (w + 1) * (h + 1)];
        for row in 0..h {
            let y = work.y + row as i32;
            let mut row_sum = 0.0_f32;
            for col in 0..w {
                let x = work.x + col as i32;
                row_sum += self.sample(x, y) as f32;
                sat[(row + 1) * stride + col + 1] = sat[row * stride + col + 1] + row_sum;
            }
        }
        let mut new_mask = MaskTileGrid::new(0);
        for row in 0..h {
            let y = work.y + row as i32;
            let y0 = row.saturating_sub(r as usize);
            let y1 = (row + r as usize + 1).min(h);
            for col in 0..w {
                let x = work.x + col as i32;
                let x0 = col.saturating_sub(r as usize);
                let x1 = (col + r as usize + 1).min(w);
                let sum = sat[y1 * stride + x1] - sat[y0 * stride + x1] - sat[y1 * stride + x0]
                    + sat[y0 * stride + x0];
                let count = ((x1 - x0) * (y1 - y0)).max(1) as f32;
                let v = (sum / count).round().clamp(0.0, 255.0) as u8;
                if v > 0 {
                    new_mask.set_pixel(x, y, v);
                }
            }
        }
        self.mask = new_mask;
        self.active = true;
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Remaps every selected pixel through `map` (used by Rotate/Flip Canvas).
    pub fn remap<F>(&mut self, doc_w: u32, doc_h: u32, new_w: u32, new_h: u32, map: F)
    where
        F: Fn(i32, i32) -> (i32, i32),
    {
        if self.is_empty() {
            return;
        }
        let full = PixelRect::new(0, 0, doc_w, doc_h);
        let mut new_mask = MaskTileGrid::new(0);
        for coord in full.covered_tiles() {
            let Some(tile) = self.mask.get_tile(coord) else {
                continue;
            };
            let (ox, oy) = coord.pixel_origin();
            let overlap = full.intersect(coord.pixel_rect());
            for ly in overlap.y..overlap.bottom() {
                for lx in overlap.x..overlap.right() {
                    let v = tile.get((lx - ox) as u32, (ly - oy) as u32);
                    if v == 0 {
                        continue;
                    }
                    let (nx, ny) = map(lx, ly);
                    if nx >= 0 && ny >= 0 && nx < new_w as i32 && ny < new_h as i32 {
                        new_mask.set_pixel(nx, ny, v);
                    }
                }
            }
        }
        self.mask = new_mask;
        self.active = true;
        self.rebuild_contour(new_w, new_h);
    }

    /// Adds `(x, y, alpha)` samples to the selection (union), keeping existing coverage.
    pub fn add_points(&mut self, pts: &[(i32, i32, u8)], doc_w: u32, doc_h: u32) {
        if pts.is_empty() {
            return;
        }
        for &(x, y, a) in pts {
            if a == 0 || x < 0 || y < 0 || x >= doc_w as i32 || y >= doc_h as i32 {
                continue;
            }
            let old = self.mask.sample(x, y);
            let v = old.max(a);
            if v != old {
                self.mask.set_pixel(x, y, v);
            }
        }
        self.active = true;
        self.rebuild_contour(doc_w, doc_h);
    }

    /// Paints a quick-mask dab directly into this mask. Add uses a union of coverage; erase
    /// subtracts coverage. Returns whether any pixel changed.
    pub fn paint_dab(
        &mut self,
        pts: &[(i32, i32, u8)],
        erase: bool,
        doc_w: u32,
        doc_h: u32,
    ) -> bool {
        let mut changed = false;
        for &(x, y, amount) in pts {
            if amount == 0 || x < 0 || y < 0 || x >= doc_w as i32 || y >= doc_h as i32 {
                continue;
            }
            let old = self.mask.sample(x, y);
            let new = if erase {
                old.saturating_sub(amount)
            } else {
                old.max(amount)
            };
            if new != old {
                self.mask.set_pixel(x, y, new);
                changed = true;
            }
        }
        if changed {
            self.active = true;
            self.rebuild_contour(doc_w, doc_h);
        }
        changed
    }

    fn apply_region_eval<F>(
        &mut self,
        region: PixelRect,
        op: SelectionOp,
        doc_w: u32,
        doc_h: u32,
        eval: F,
    ) where
        F: Fn(i32, i32) -> u8,
    {
        let effective_op = if self.is_empty() && matches!(op, SelectionOp::Add) {
            SelectionOp::Replace
        } else {
            op
        };

        match effective_op {
            SelectionOp::Replace => {
                let mut new_mask = MaskTileGrid::new(0);
                for y in region.y..region.bottom() {
                    for x in region.x..region.right() {
                        let v = eval(x, y);
                        if v > 0 {
                            new_mask.set_pixel(x, y, v);
                        }
                    }
                }
                self.mask = new_mask;
            }
            SelectionOp::Add => {
                self.active = true;
                for y in region.y..region.bottom() {
                    for x in region.x..region.right() {
                        let v = eval(x, y);
                        if v > 0 {
                            let old = self.mask.sample(x, y);
                            self.mask.set_pixel(x, y, old.max(v));
                        }
                    }
                }
            }
            SelectionOp::Subtract => {
                if self.is_empty() {
                    return;
                }
                for y in region.y..region.bottom() {
                    for x in region.x..region.right() {
                        let v = eval(x, y);
                        if v > 0 {
                            let old = self.mask.sample(x, y);
                            if old > 0 {
                                let rem = ((old as f32) * (1.0 - v as f32 / 255.0))
                                    .round()
                                    .clamp(0.0, 255.0)
                                    as u8;
                                self.mask.set_pixel(x, y, rem);
                            }
                        }
                    }
                }
            }
            SelectionOp::Intersect => {
                if self.is_empty() {
                    self.clear();
                    return;
                }
                let inter = self.bounds.intersect(region);
                let mut new_mask = MaskTileGrid::new(0);
                for y in inter.y..inter.bottom() {
                    for x in inter.x..inter.right() {
                        let old = self.mask.sample(x, y);
                        if old > 0 {
                            let v = eval(x, y);
                            if v > 0 {
                                let combined = ((old as u16 * v as u16 + 127) / 255) as u8;
                                if combined > 0 {
                                    new_mask.set_pixel(x, y, combined);
                                }
                            }
                        }
                    }
                }
                self.mask = new_mask;
            }
        }

        self.rebuild_contour(doc_w, doc_h);
    }

    /// Recomputes tight non-zero bounds and merged horizontal/vertical marching-ants segments.
    pub fn rebuild_contour(&mut self, doc_w: u32, doc_h: u32) {
        self.bump_revision();
        self.contour_runs.clear();
        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        if doc_bounds.is_empty() {
            self.clear();
            return;
        }

        // Compute tight bounding box across allocated tiles (or full doc if default_value > 0).
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;

        if self.mask.default_value > 0 {
            min_x = 0;
            min_y = 0;
            max_x = doc_w as i32 - 1;
            max_y = doc_h as i32 - 1;
        } else {
            let mut coords_to_prune = Vec::new();
            for (&coord, tile) in &self.mask.tiles {
                if tile.is_uniform(0) {
                    coords_to_prune.push(coord);
                    continue;
                }
                let overlap = coord.pixel_rect().intersect(doc_bounds);
                if overlap.is_empty() {
                    continue;
                }
                let first = tile.get(0, 0);
                if tile.is_uniform(first) {
                    min_x = min_x.min(overlap.x);
                    min_y = min_y.min(overlap.y);
                    max_x = max_x.max(overlap.right() - 1);
                    max_y = max_y.max(overlap.bottom() - 1);
                    continue;
                }
                let (ox, oy) = coord.pixel_origin();
                for y in overlap.y..overlap.bottom() {
                    let ly = (y - oy) as u32;
                    for x in overlap.x..overlap.right() {
                        let lx = (x - ox) as u32;
                        if tile.get(lx, ly) > 0 {
                            min_x = min_x.min(x);
                            min_y = min_y.min(y);
                            max_x = max_x.max(x);
                            max_y = max_y.max(y);
                        }
                    }
                }
            }
            for c in coords_to_prune {
                self.mask.tiles.remove(&c);
            }
        }

        if max_x < min_x || max_y < min_y {
            self.clear();
            return;
        }

        self.active = true;
        self.bounds = PixelRect::new(
            min_x,
            min_y,
            (max_x - min_x + 1) as u32,
            (max_y - min_y + 1) as u32,
        );

        let b = self.bounds;
        // Horizontal boundary edges
        for y in b.y..=b.bottom() {
            let mut run_start: Option<i32> = None;
            for x in b.x..b.right() {
                let above = y > 0 && self.mask.sample(x, y - 1) >= 128;
                let below = y < doc_h as i32 && self.mask.sample(x, y) >= 128;
                if above != below {
                    if run_start.is_none() {
                        run_start = Some(x);
                    }
                } else if let Some(sx) = run_start.take() {
                    self.contour_runs.push(([sx, y], [x, y]));
                }
            }
            if let Some(sx) = run_start {
                self.contour_runs.push(([sx, y], [b.right(), y]));
            }
        }

        // Vertical boundary edges
        for x in b.x..=b.right() {
            let mut run_start: Option<i32> = None;
            for y in b.y..b.bottom() {
                let left = x > 0 && self.mask.sample(x - 1, y) >= 128;
                let right = x < doc_w as i32 && self.mask.sample(x, y) >= 128;
                if left != right {
                    if run_start.is_none() {
                        run_start = Some(y);
                    }
                } else if let Some(sy) = run_start.take() {
                    self.contour_runs.push(([x, sy], [x, y]));
                }
            }
            if let Some(sy) = run_start {
                self.contour_runs.push(([x, sy], [x, b.bottom()]));
            }
        }
    }
}

/// Composites an arbitrary document sub-rectangle across tiles into tightly packed RGBA8.
pub(crate) fn composite_doc_rect(doc: &CanvasDoc, rect: PixelRect) -> Vec<u8> {
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let clipped = rect.intersect(doc_bounds);
    if clipped.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0_u8; clipped.w as usize * clipped.h as usize * 4];
    let mut scratch = CompositorScratch::new();
    let cache = FilterLayerCache::new();
    for coord in clipped.covered_tiles() {
        let tile_doc = clipped.intersect(coord.pixel_rect());
        if tile_doc.is_empty() {
            continue;
        }
        let (ox, oy) = coord.pixel_origin();
        let local = PixelRect::new(tile_doc.x - ox, tile_doc.y - oy, tile_doc.w, tile_doc.h);
        let bytes = composite_tile_subrect_with_cache(doc, coord, local, &mut scratch, &cache);
        for row in 0..tile_doc.h as usize {
            let dy = (tile_doc.y - clipped.y) as usize + row;
            let dx = (tile_doc.x - clipped.x) as usize;
            let dst_i = (dy * clipped.w as usize + dx) * 4;
            let src_i = row * tile_doc.w as usize * 4;
            let row_len = tile_doc.w as usize * 4;
            out[dst_i..dst_i + row_len].copy_from_slice(&bytes[src_i..src_i + row_len]);
        }
    }
    out
}

/// Deterministic Sobel gradient edge snapping for the Magnetic Lasso tool.
pub fn magnetic_snap_point(doc: &CanvasDoc, pos: (f32, f32), search_radius: i32) -> (f32, f32) {
    let rad = search_radius.clamp(2, 32);
    let pad = rad + 1;
    let cx = pos.0.round() as i32;
    let cy = pos.1.round() as i32;
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let patch_rect = PixelRect::new(
        cx - pad,
        cy - pad,
        (pad * 2 + 1) as u32,
        (pad * 2 + 1) as u32,
    )
    .intersect(doc_bounds);

    if patch_rect.w < 3 || patch_rect.h < 3 {
        return pos;
    }

    let rgba = composite_doc_rect(doc, patch_rect);
    let w = patch_rect.w as usize;
    let h = patch_rect.h as usize;

    let luma_at = |lx: usize, ly: usize| -> f32 {
        let i = (ly * w + lx) * 4;
        0.299 * rgba[i] as f32 + 0.587 * rgba[i + 1] as f32 + 0.114 * rgba[i + 2] as f32
    };

    let mut best_score = 0.0_f32;
    let mut best_pt = pos;

    for ly in 1..h - 1 {
        let py = patch_rect.y + ly as i32;
        for lx in 1..w - 1 {
            let px = patch_rect.x + lx as i32;
            let dx_c = (px as f32 + 0.5) - pos.0;
            let dy_c = (py as f32 + 0.5) - pos.1;
            let dist = (dx_c * dx_c + dy_c * dy_c).sqrt();
            if dist > rad as f32 {
                continue;
            }

            let tl = luma_at(lx - 1, ly - 1);
            let tc = luma_at(lx, ly - 1);
            let tr = luma_at(lx + 1, ly - 1);
            let ml = luma_at(lx - 1, ly);
            let mr = luma_at(lx + 1, ly);
            let bl = luma_at(lx - 1, ly + 1);
            let bc = luma_at(lx, ly + 1);
            let br = luma_at(lx + 1, ly + 1);

            let gx = -tl + tr - 2.0 * ml + 2.0 * mr - bl + br;
            let gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
            let mag = (gx * gx + gy * gy).sqrt();
            if mag < 18.0 {
                continue;
            }
            let score = mag / (1.0 + 0.08 * dist);
            if score > best_score {
                best_score = score;
                best_pt = (px as f32 + 0.5, py as f32 + 0.5);
            }
        }
    }

    best_pt
}

/// Ensures `TileCoord` and `TILE_SIZE` imports stay linked cleanly if needed later.
const _: u32 = TILE_SIZE;
const _: TileCoord = TileCoord::new(0, 0);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::ColorRgba8;

    #[test]
    fn marquee_ops_and_contour_runs() {
        let mut sel = SelectionMask::empty();
        assert!(sel.is_empty());

        sel.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(10, 10, 20, 20),
            SelectionOp::Replace,
            100,
            100,
        );
        assert_eq!(sel.bounds(), PixelRect::new(10, 10, 20, 20));
        assert_eq!(sel.sample(15, 15), 255);
        assert_eq!(sel.sample(9, 15), 0);
        // Simple 20x20 rect has 4 merged contour segments!
        assert_eq!(sel.contour_runs().len(), 4);

        // Add overlapping rect
        sel.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(20, 10, 20, 20),
            SelectionOp::Add,
            100,
            100,
        );
        assert_eq!(sel.bounds(), PixelRect::new(10, 10, 30, 20));
        assert_eq!(sel.sample(35, 15), 255);

        // Subtract left slice
        sel.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(10, 10, 10, 20),
            SelectionOp::Subtract,
            100,
            100,
        );
        assert_eq!(sel.sample(15, 15), 0);
        assert_eq!(sel.sample(25, 15), 255);

        // Intersect bottom half
        sel.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(0, 20, 100, 30),
            SelectionOp::Intersect,
            100,
            100,
        );
        assert_eq!(sel.sample(25, 15), 0);
        assert_eq!(sel.sample(25, 25), 255);

        // Single row & column
        sel.apply_marquee(
            MarqueeMode::SingleRow,
            PixelRect::new(0, 42, 0, 0),
            SelectionOp::Replace,
            100,
            100,
        );
        assert_eq!(sel.bounds(), PixelRect::new(0, 42, 100, 1));
    }

    #[test]
    fn polygon_feather_and_expand_contract() {
        let mut sel = SelectionMask::empty();
        sel.apply_polygon(
            &[(20.0, 20.0), (50.0, 20.0), (50.0, 50.0), (20.0, 50.0)],
            SelectionOp::Replace,
            100,
            100,
        );
        assert_eq!(sel.sample(35, 35), 255);
        assert_eq!(sel.sample(10, 10), 0);

        sel.expand_contract(3, 100, 100);
        assert_eq!(sel.sample(18, 35), 255);

        sel.expand_contract(-3, 100, 100);
        assert_eq!(sel.sample(18, 35), 0);

        sel.feather(4.0, 100, 100);
        let edge_val = sel.sample(20, 35);
        assert!(
            edge_val > 20 && edge_val < 235,
            "feathered boundary should be soft, got {edge_val}"
        );
    }

    #[test]
    fn magic_wand_contiguous_vs_non_contiguous() {
        let mut doc = CanvasDoc::new_blank("Wand", 40, 20, Some(ColorRgba8::BLACK));
        let tiles = &mut doc
            .active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles;
        tiles.fill_rect(
            PixelRect::new(2, 2, 6, 6),
            ColorRgba8::from_rgba(255, 0, 0, 255),
        );
        tiles.fill_rect(
            PixelRect::new(25, 2, 6, 6),
            ColorRgba8::from_rgba(250, 0, 0, 255),
        );

        let mut sel = SelectionMask::empty();
        sel.apply_magic_wand(&doc, 4, 4, 10, true, SelectionOp::Replace);
        assert_eq!(sel.sample(4, 4), 255);
        assert_eq!(sel.sample(27, 4), 0);

        sel.apply_magic_wand(&doc, 4, 4, 10, false, SelectionOp::Replace);
        assert_eq!(sel.sample(4, 4), 255);
        assert_eq!(sel.sample(27, 4), 255);
    }

    #[test]
    fn magnetic_snap_finds_vertical_edge() {
        let mut doc = CanvasDoc::new_blank("Edge", 40, 40, Some(ColorRgba8::BLACK));
        doc.active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(PixelRect::new(20, 0, 20, 40), ColorRgba8::WHITE);

        let snapped = magnetic_snap_point(&doc, (16.0, 20.0), 8);
        assert!(
            (snapped.0 - 20.0).abs() <= 1.6,
            "expected snap near x=20, got {snapped:?}"
        );
    }
}
