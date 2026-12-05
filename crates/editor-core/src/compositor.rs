//! Parallel recursive layer, group, and mask compositor with reusable scratch buffers.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rayon::prelude::*;

use crate::adjustments::apply_adjustment_pixel;
use crate::blend::blend_pixel_at;
use crate::color::{ColorF32, ColorRgba8};
use crate::document::CanvasDoc;
use crate::filters::{run_filter_region, run_global_filter_region_native};
use crate::layer::{Layer, LayerId, LayerKind};
use crate::styles::{BevelDirection, StrokePosition};
use crate::tile::{MaskTileGrid, PixelRect, TILE_PIXELS, TILE_SIZE, Tile, TileCoord, TileGrid};

/// Reusable per-thread buffers so compositing never allocates in hot loops.
#[derive(Clone, Debug)]
pub struct CompositorScratch {
    pub stack: Vec<Vec<ColorF32>>,
    pub clip_stack: Vec<Vec<f32>>,
    pub rgba8: Vec<u8>,
}

impl Default for CompositorScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl CompositorScratch {
    pub fn new() -> Self {
        Self {
            stack: vec![
                vec![ColorF32::TRANSPARENT; TILE_PIXELS],
                vec![ColorF32::TRANSPARENT; TILE_PIXELS],
            ],
            clip_stack: vec![vec![0.0_f32; TILE_PIXELS], vec![0.0_f32; TILE_PIXELS]],
            rgba8: vec![0_u8; TILE_PIXELS * 4],
        }
    }

    fn ensure_depth(&mut self, depth: usize) {
        while self.stack.len() <= depth {
            self.stack.push(vec![ColorF32::TRANSPARENT; TILE_PIXELS]);
        }
        while self.clip_stack.len() <= depth {
            self.clip_stack.push(vec![0.0_f32; TILE_PIXELS]);
        }
    }

    /// Grows the buffers up to `depth` so each can index `pixels` elements. Tile requests stay
    /// within `TILE_PIXELS`; whole-document filter passes need a larger buffer.
    fn ensure_pixels(&mut self, depth: usize, pixels: usize) {
        self.ensure_depth(depth);
        for buf in self.stack.iter_mut().take(depth + 1) {
            if buf.len() < pixels {
                buf.resize(pixels, ColorF32::TRANSPARENT);
            }
        }
        for buf in self.clip_stack.iter_mut().take(depth + 1) {
            if buf.len() < pixels {
                buf.resize(pixels, 0.0);
            }
        }
    }
}

/// Absolute ceiling for a live preview's proxy long edge. The canvas derives the size from the
/// document's on-screen size; this only binds for documents larger than 4096 px at high zoom, so
/// preview memory and warp time stay bounded. `FILTER_FRAME_MAX_PIXELS` applies on top of this.
pub const FILTER_PREVIEW_MAX_DIM: u32 = 4096;

/// Largest document-level filter frame the cache materialises, in pixels.
///
/// A full-resolution global filter evaluation holds a source and a filtered `ColorF32` buffer
/// (16 bytes per pixel each) plus an RGBA8 result, so 4 MP keeps the document-sized filter buffers
/// around 160 MB. Above this budget any native-resolution evaluation is done one tile at a time
/// instead of materialising a document-sized frame; zoomed-out proxy previews are capped to the
/// same pixel budget.
pub const FILTER_FRAME_MAX_PIXELS: u64 = 4 * 1024 * 1024;

/// Proxy long edge used when a caller opens a preview without view information. The canvas always
/// supplies a zoom-dependent size instead.
pub const FILTER_PREVIEW_FALLBACK_DIM: u32 = 1024;

/// Smallest proxy long edge used for a live filter preview, so an extremely zoomed-out document
/// still has enough pixels to show the filter's shape while dragging.
pub const FILTER_PREVIEW_MIN_DIM: u32 = 128;

/// Resolution used for live previews of global-geometry filter layers.
///
/// Twirl, Pinch, Spherize and Radial Blur read the whole frame, so their cost grows with the
/// document. While a filter layer's dialog previews live slider edits the warp runs at a reduced
/// resolution (`Proxy`); committed renders ask for `Full`, which always evaluates at the
/// document's native resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilterPreviewQuality {
    #[default]
    Full,
    /// Preview global filters at no more than `max_dim` pixels on the document's long edge. A
    /// zoomed-out preview is also capped by the cache's pixel budget; a native-size preview takes
    /// the exact per-tile path instead of scaling.
    Proxy { max_dim: u32 },
}

impl FilterPreviewQuality {
    /// Proxy quality for a document whose long edge covers `on_screen_long` physical pixels.
    ///
    /// The result is clamped to the document's own resolution (a preview never upsamples past the
    /// source) and to `FILTER_PREVIEW_MIN_DIM` so a zoomed-out preview still has a usable frame.
    pub fn for_on_screen_size(doc_long: u32, on_screen_long: f32) -> Self {
        let doc_long = doc_long.max(1);
        let ceiling = doc_long.min(FILTER_PREVIEW_MAX_DIM);
        let floor = FILTER_PREVIEW_MIN_DIM.min(ceiling);
        let max_dim = (on_screen_long.ceil() as u32).clamp(floor, ceiling);
        Self::Proxy { max_dim }
    }
}

/// Caches document-level results for filter layers whose geometry spans the whole frame.
///
/// Twirl, Pinch, Spherize and Radial Blur can sample from anywhere in the document, so answering a
/// single tile request means compositing and filtering the entire document. Below the pixel budget
/// this cache evaluates each such layer once per batch of requests (one repaint) and hands the same
/// result to every tile, instead of repeating the whole-document work for every tile. Above it, a
/// native-resolution layer is evaluated once per requested tile, without ever materialising a
/// document-sized filtered frame.
///
/// The cache is only valid while the document is unchanged. That holds for a composite batch,
/// because compositing borrows the document immutably. A persistent cache (the canvas keeps one
/// across repaints) detects below-stack changes with a content fingerprint, so the expensive
/// below composite and its downscale survive a slider drag while queued repaints coalesce.
pub struct FilterLayerCache {
    entries: Mutex<HashMap<FilterCacheKey, Arc<OnceLock<Arc<FilteredFrame>>>>>,
    /// Below-stack composites keyed by the filter layer they feed. Kept across batches so the next
    /// drag frame reuses the document-resolution backdrop and its proxy downscale.
    below: Mutex<HashMap<LayerId, Arc<BelowFrame>>>,
    document_evaluations: AtomicUsize,
    below_evaluations: AtomicUsize,
    quality: FilterPreviewQuality,
    /// Largest one-piece document-level filter frame, in pixels. Native-resolution frames above
    /// this use the per-tile fallback; zoomed-out proxy previews are capped to it.
    frame_pixel_budget: u64,
}

impl Default for FilterLayerCache {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            below: Mutex::new(HashMap::new()),
            document_evaluations: AtomicUsize::new(0),
            below_evaluations: AtomicUsize::new(0),
            quality: FilterPreviewQuality::default(),
            frame_pixel_budget: FILTER_FRAME_MAX_PIXELS,
        }
    }
}

impl FilterLayerCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cache that evaluates global-geometry filter layers at `quality`.
    pub fn with_quality(quality: FilterPreviewQuality) -> Self {
        Self {
            quality,
            ..Self::default()
        }
    }

    /// Quality this cache renders global filter layers at.
    pub fn quality(&self) -> FilterPreviewQuality {
        self.quality
    }

    /// Starts one composite batch. Filtered frames are keyed by layer and op only, so they are
    /// rebuilt against the batch's below-stack state; below-stack frames persist for the next
    /// frame of a drag.
    pub fn begin_batch(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.document_evaluations.store(0, Ordering::Relaxed);
        // Below-stack frames only need to persist across the frames of a proxy preview. Outside
        // one, release the document-sized grids between batches so a tab with several global
        // filters does not keep one full-frame backdrop per filter.
        if matches!(self.quality, FilterPreviewQuality::Full) {
            self.below.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.below_evaluations.store(0, Ordering::Relaxed);
        }
    }

    /// Changes the preview quality. Pending filtered frames are dropped; switching back to full
    /// quality also releases the document-sized below-stack frames.
    pub fn set_quality(&mut self, quality: FilterPreviewQuality) {
        if self.quality == quality {
            return;
        }
        self.quality = quality;
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if matches!(quality, FilterPreviewQuality::Full) {
            self.below.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.below_evaluations.store(0, Ordering::Relaxed);
        }
    }

    /// Number of cached whole-document filter evaluations this cache has run. Native-band fallbacks
    /// do not increment this: they evaluate only the requested tiles.
    pub fn document_evaluations(&self) -> usize {
        self.document_evaluations.load(Ordering::Relaxed)
    }

    /// Number of below-stack composites built by this cache. Reused frames do not count.
    pub fn below_evaluations(&self) -> usize {
        self.below_evaluations.load(Ordering::Relaxed)
    }

    /// Long-edge scale a proxy preview is evaluated at (1.0 = full document resolution). `Full`
    /// always returns 1.0. A native-resolution request above the pixel budget takes the per-tile
    /// path rather than scaling; only a preview already below native resolution is capped.
    fn proxy_scale(&self, width: u32, height: u32) -> f32 {
        let FilterPreviewQuality::Proxy { max_dim } = self.quality else {
            return 1.0;
        };
        let long = width.max(height).max(1) as f32;
        let requested = (max_dim.max(1) as f32 / long).min(1.0);
        if requested >= 1.0 {
            return 1.0;
        }
        let pixels = width as u64 * height as u64;
        let budget = self.frame_pixel_budget.max(1);
        if pixels <= budget {
            return requested;
        }
        let budget_scale = (budget as f64 / pixels as f64).sqrt() as f32;
        requested.min(budget_scale)
    }

    /// `true` when a global filter is being requested at native resolution but is too large to
    /// cache as one piece, so it must be evaluated per request at native resolution.
    fn should_band_native_frame(&self, doc: &CanvasDoc) -> bool {
        self.proxy_scale(doc.width, doc.height) >= 1.0
            && doc.width as u64 * doc.height as u64 > self.frame_pixel_budget.max(1)
    }

    /// Slot for one filter layer's document-level result. The mutex is released before the result
    /// is computed, so a filter layer nested below another global filter cannot deadlock.
    fn slot(&self, key: FilterCacheKey) -> Arc<OnceLock<Arc<FilteredFrame>>> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.entry(key).or_default().clone()
    }

    /// Returns the below-stack composite for `layer_id`, rebuilding it only when the layers below
    /// changed. The lock is released before `build` runs so a nested global filter can use the same
    /// cache without deadlocking.
    fn below_frame(
        &self,
        doc: &CanvasDoc,
        layer_id: LayerId,
        below: &[Layer],
        linear_blending: bool,
        build: impl FnOnce() -> TileGrid,
    ) -> Arc<BelowFrame> {
        let fingerprint = below_fingerprint(doc, below, linear_blending);
        {
            let below_frames = self.below.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(frame) = below_frames.get(&layer_id)
                && frame.fingerprint == fingerprint
            {
                return frame.clone();
            }
        }
        self.below_evaluations.fetch_add(1, Ordering::Relaxed);
        let frame = Arc::new(BelowFrame {
            fingerprint,
            grid: Arc::new(build()),
            proxy: Mutex::new(None),
        });
        let mut below_frames = self.below.lock().unwrap_or_else(|e| e.into_inner());
        below_frames.insert(layer_id, frame.clone());
        frame
    }

    /// Returns a cached below-stack frame without building one. Used by the warm pass to tell
    /// whether filters below a proxy prefill layer are already baked into its backdrop.
    fn cached_below_frame(
        &self,
        doc: &CanvasDoc,
        layer_id: LayerId,
        below: &[Layer],
        linear_blending: bool,
    ) -> Option<Arc<BelowFrame>> {
        let fingerprint = below_fingerprint(doc, below, linear_blending);
        let below_frames = self.below.lock().unwrap_or_else(|e| e.into_inner());
        below_frames
            .get(&layer_id)
            .filter(|frame| frame.fingerprint == fingerprint)
            .cloned()
    }
}

/// One filter layer's document-resolution below-stack composite and, when the preview needs it,
/// the downscaled copy the proxy warp samples. Both survive multiple drag frames.
struct BelowFrame {
    fingerprint: u64,
    grid: Arc<TileGrid>,
    proxy: Mutex<Option<(u32, Arc<TileGrid>)>>,
}

impl BelowFrame {
    /// Downscaled below grid for `max_dim`, built at most once per preview size.
    fn proxy_grid(&self, max_dim: u32, build: impl FnOnce() -> TileGrid) -> Arc<TileGrid> {
        let slot = self.proxy.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((dim, grid)) = slot.as_ref()
            && *dim == max_dim
        {
            return grid.clone();
        }
        drop(slot);
        let grid = Arc::new(build());
        *self.proxy.lock().unwrap_or_else(|e| e.into_inner()) = Some((max_dim, grid.clone()));
        grid
    }
}

/// Content fingerprint of everything that contributes pixels to a below-stack composite.
///
/// Tile grids are copy-on-write, so the `Arc` identity changes exactly when a tile's pixels can
/// have changed. Layer metadata (visibility, opacity, blend mode, mask, styles, effects) is hashed
/// too, so edits that do not touch tiles still invalidate the cached backdrop.
fn below_fingerprint(doc: &CanvasDoc, below: &[Layer], linear_blending: bool) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    doc.width.hash(&mut hasher);
    doc.height.hash(&mut hasher);
    linear_blending.hash(&mut hasher);
    hash_layer_stack(&mut hasher, below);
    hasher.finish()
}

fn hash_layer_stack(hasher: &mut impl Hasher, layers: &[Layer]) {
    layers.len().hash(hasher);
    for layer in layers {
        hash_layer(hasher, layer);
    }
}

fn hash_layer(hasher: &mut impl Hasher, layer: &Layer) {
    layer.id.hash(hasher);
    layer.visible.hash(hasher);
    layer.opacity.to_bits().hash(hasher);
    layer.fill_opacity.to_bits().hash(hasher);
    format!("{:?}", layer.blend_mode).hash(hasher);
    layer.clipping_mask.hash(hasher);
    layer.mask_enabled.hash(hasher);
    format!("{:?}", layer.styles).hash(hasher);
    if let Some(mask) = &layer.mask {
        mask.default_value.hash(hasher);
        mask.tiles.len().hash(hasher);
        for (coord, tile) in &mask.tiles {
            coord.hash(hasher);
            std::ptr::hash(Arc::as_ptr(tile), hasher);
        }
    }
    match &layer.kind {
        LayerKind::Raster(raster) => {
            raster.offset_x.hash(hasher);
            raster.offset_y.hash(hasher);
            hash_tile_grid(hasher, &raster.tiles);
        }
        LayerKind::Vector(vector) => {
            hash_tile_grid(hasher, &vector.cached_tiles);
            format!("{:?}", vector.transform).hash(hasher);
        }
        LayerKind::Text(text) => {
            hash_tile_grid(hasher, &text.cached_tiles);
            text.text.hash(hasher);
            text.font_family.hash(hasher);
            text.font_size.to_bits().hash(hasher);
            text.rotation.to_bits().hash(hasher);
            text.pos[0].to_bits().hash(hasher);
            text.pos[1].to_bits().hash(hasher);
        }
        LayerKind::Group(group) => {
            group.expanded.hash(hasher);
            group.pass_through.hash(hasher);
            hash_layer_stack(hasher, &group.children);
        }
        LayerKind::Adjustment(op) => format!("{op:?}").hash(hasher),
        LayerKind::Filter(op) => format!("{op:?}").hash(hasher),
        LayerKind::SmartObject(smart) => {
            hash_tile_grid(hasher, &smart.cached_tiles);
            hash_tile_grid(hasher, &smart.source.tiles);
            smart.source.offset_x.hash(hasher);
            smart.source.offset_y.hash(hasher);
            smart.source_bounds.x.hash(hasher);
            smart.source_bounds.y.hash(hasher);
            smart.source_bounds.w.hash(hasher);
            smart.source_bounds.h.hash(hasher);
            format!("{:?}", smart.quad).hash(hasher);
        }
    }
}

fn hash_tile_grid(hasher: &mut impl Hasher, grid: &TileGrid) {
    grid.tiles.len().hash(hasher);
    for (coord, tile) in &grid.tiles {
        coord.hash(hasher);
        std::ptr::hash(Arc::as_ptr(tile), hasher);
    }
}

/// One global filter layer's document-level result.
///
/// A full-resolution result is a tile grid indexed by document pixel, or a native-resolution region
/// evaluated on demand above the cache's pixel budget. A proxy result keeps the filtered frame at
/// reduced resolution and maps document pixels into it while blending tiles. Proxy pixels are
/// cache-only preview state: they never touch a layer or its history.
enum FilteredFrame {
    Full(TileGrid),
    Region {
        width: u32,
        height: u32,
        pixels: Vec<ColorF32>,
    },
    Proxy {
        width: u32,
        height: u32,
        scale_x: f32,
        scale_y: f32,
        pixels: Vec<ColorF32>,
    },
}

impl FilteredFrame {
    #[inline]
    fn sample(&self, x: i32, y: i32) -> ColorF32 {
        match self {
            Self::Full(grid) => grid.get_pixel(x, y).to_f32(),
            Self::Region {
                width,
                height,
                pixels,
            } => {
                if x < 0 || y < 0 || x >= *width as i32 || y >= *height as i32 {
                    return ColorF32::TRANSPARENT;
                }
                pixels
                    .get(y as usize * *width as usize + x as usize)
                    .copied()
                    .unwrap_or(ColorF32::TRANSPARENT)
            }
            Self::Proxy {
                width,
                height,
                scale_x,
                scale_y,
                pixels,
            } => {
                // Nearest-neighbour keeps the preview sample to one flat array read per document
                // pixel; the reduced resolution is the point of the proxy, and the committed
                // render evaluates the full frame instead.
                let px = ((x as f32 + 0.5) * scale_x).floor() as i32;
                let py = ((y as f32 + 0.5) * scale_y).floor() as i32;
                let px = px.clamp(0, *width as i32 - 1) as usize;
                let py = py.clamp(0, *height as i32 - 1) as usize;
                pixels
                    .get(py * *width as usize + px)
                    .copied()
                    .unwrap_or(ColorF32::TRANSPARENT)
            }
        }
    }
}

/// Nearest-neighbour downscale of the below-stack composite, used as the source of a proxy
/// filter evaluation. Sampling at destination pixel centres keeps the proxy aligned with the
/// document; the result never leaves the preview.
fn downsample_tile_grid(
    src: &TileGrid,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> TileGrid {
    let mut out = TileGrid::new();
    let sx = src_w as f32 / dst_w as f32;
    let sy = src_h as f32 / dst_h as f32;
    let max_x = src_w.saturating_sub(1) as f32;
    let max_y = src_h.saturating_sub(1) as f32;
    let tile_size = TILE_SIZE as i32;
    let dst_bounds = PixelRect::new(0, 0, dst_w, dst_h);
    let mut cached_coord = None;
    let mut cached_tile: Option<&Tile> = None;
    // Build whole destination tiles: one map insert per tile instead of one per pixel.
    for coord in dst_bounds.covered_tiles() {
        let rect = coord.pixel_rect().intersect(dst_bounds);
        let (ox, oy) = coord.pixel_origin();
        let mut tile = Tile::new_transparent();
        for y in rect.y..rect.bottom() {
            let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, max_y);
            let src_y = fy.round() as i32;
            for x in rect.x..rect.right() {
                let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, max_x);
                let src_x = fx.round() as i32;
                let src_coord = TileCoord::from_pixel(src_x, src_y);
                if cached_coord != Some(src_coord) {
                    cached_coord = Some(src_coord);
                    cached_tile = src.get_tile(src_coord).map(|t| t.as_ref());
                }
                let c = cached_tile
                    .map(|t| {
                        t.get_pixel(
                            src_x.rem_euclid(tile_size) as u32,
                            src_y.rem_euclid(tile_size) as u32,
                        )
                    })
                    .unwrap_or(ColorRgba8::TRANSPARENT);
                if c.a > 0 {
                    tile.set_pixel((x - ox) as u32, (y - oy) as u32, c);
                }
            }
        }
        out.set_tile(coord, Some(Arc::new(tile)));
    }
    out
}

/// Flattens a filtered tile grid into a row-major frame in `region`.
fn frame_pixels(grid: &TileGrid, region: PixelRect) -> Vec<ColorF32> {
    let mut out = vec![ColorF32::TRANSPARENT; (region.w * region.h) as usize];
    if region.is_empty() {
        return out;
    }
    let row_len = region.w as usize;
    for (&coord, tile) in &grid.tiles {
        let overlap = region.intersect(coord.pixel_rect());
        if overlap.is_empty() {
            continue;
        }
        let (ox, oy) = coord.pixel_origin();
        for y in overlap.y..overlap.bottom() {
            let row = (y - region.y) as usize * row_len;
            for x in overlap.x..overlap.right() {
                out[row + (x - region.x) as usize] =
                    tile.get_pixel((x - ox) as u32, (y - oy) as u32).to_f32();
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FilterCacheKey {
    layer: LayerId,
    op: u64,
}

impl FilterCacheKey {
    fn new(layer: LayerId, op: crate::filters::FilterOp) -> Self {
        Self {
            layer,
            op: filter_op_signature(op),
        }
    }
}

/// Discriminant plus parameter bits: enough to tell a live edit of a filter layer from the
/// previous settings without formatting the operation.
fn filter_op_signature(op: crate::filters::FilterOp) -> u64 {
    use crate::filters::FilterOp;
    let (tag, a, b) = match op {
        FilterOp::Pinch { amount } => (0_u64, amount.to_bits() as u64, 0),
        FilterOp::Twirl { angle_deg } => (1, angle_deg.to_bits() as u64, 0),
        FilterOp::Spherize { amount } => (2, amount.to_bits() as u64, 0),
        FilterOp::RadialBlur { amount, spin } => (3, amount.to_bits() as u64, u64::from(spin)),
        _ => (4, 0, 0),
    };
    tag.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ a.wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
        ^ b.wrapping_mul(0x1656_67b1_9e37_79f9)
}

#[inline]
fn lerp_premul(dst: ColorF32, src: ColorF32, t: f32) -> ColorF32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return dst;
    }
    if t >= 1.0 {
        return src;
    }
    let out_a = dst.a + (src.a - dst.a) * t;
    if out_a <= 1e-7 {
        return ColorF32::TRANSPARENT;
    }
    let inv_t = 1.0 - t;
    let r = (dst.r * dst.a * inv_t + src.r * src.a * t) / out_a;
    let g = (dst.g * dst.a * inv_t + src.g * src.a * t) / out_a;
    let b = (dst.b * dst.a * inv_t + src.b * src.a * t) / out_a;
    ColorF32::new(
        r.clamp(0.0, 1.0),
        g.clamp(0.0, 1.0),
        b.clamp(0.0, 1.0),
        out_a.clamp(0.0, 1.0),
    )
}

#[inline]
fn sample_mask(mask: Option<&MaskTileGrid>, enabled: bool, lx: i32, ly: i32) -> f32 {
    if !enabled {
        return 1.0;
    }
    match mask {
        Some(m) => m.sample(lx, ly) as f32 / 255.0,
        None => 1.0,
    }
}

#[inline]
fn rgba_arr_to_f32(c: [u8; 4], alpha_mul: f32) -> ColorF32 {
    ColorF32::new(
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        (c[3] as f32 / 255.0) * alpha_mul.clamp(0.0, 1.0),
    )
}

#[inline]
fn luma_f32(c: ColorF32) -> f32 {
    0.299 * c.r + 0.587 * c.g + 0.114 * c.b
}

#[inline]
fn style_noise_hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65535.0
}

fn box_blur_sep_alpha(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let r = radius.min(48);
    let mut cur = src.to_vec();
    let mut tmp = vec![0.0_f32; w * h];
    let mut dst = vec![0.0_f32; w * h];

    // Two separable box-blur passes approximate a clean Gaussian falloff.
    for _ in 0..2 {
        for y in 0..h {
            let row = &cur[y * w..(y + 1) * w];
            let out_row = &mut tmp[y * w..(y + 1) * w];
            let mut sum = 0.0_f32;
            let win = (2 * r + 1) as f32;
            for x in -(r as isize)..=(r as isize) {
                let sx = x.clamp(0, w as isize - 1) as usize;
                sum += row[sx];
            }
            for (x, slot) in out_row.iter_mut().enumerate().take(w) {
                *slot = sum / win;
                let left = (x as isize - r as isize).clamp(0, w as isize - 1) as usize;
                let right = (x as isize + r as isize + 1).clamp(0, w as isize - 1) as usize;
                sum += row[right] - row[left];
            }
        }
        for x in 0..w {
            let mut sum = 0.0_f32;
            let win = (2 * r + 1) as f32;
            for y in -(r as isize)..=(r as isize) {
                let sy = y.clamp(0, h as isize - 1) as usize;
                sum += tmp[sy * w + x];
            }
            for y in 0..h {
                dst[y * w + x] = (sum / win).clamp(0.0, 1.0);
                let top = (y as isize - r as isize).clamp(0, h as isize - 1) as usize;
                let bot = (y as isize + r as isize + 1).clamp(0, h as isize - 1) as usize;
                sum += tmp[bot * w + x] - tmp[top * w + x];
            }
        }
        std::mem::swap(&mut cur, &mut dst);
    }
    cur
}

fn morph_alpha_disc(src: &[f32], w: usize, h: usize, radius: f32, dilate: bool) -> Vec<f32> {
    let r = radius.round().clamp(0.0, 48.0) as isize;
    if r == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let r2 = radius * radius + 0.25;
    let mut offsets = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            if (dx * dx + dy * dy) as f32 <= r2 {
                offsets.push((dx, dy));
            }
        }
    }
    let mut out = vec![if dilate { 0.0 } else { 1.0 }; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = if dilate { 0.0_f32 } else { 1.0_f32 };
            for &(dx, dy) in &offsets {
                let sx = x as isize + dx;
                let sy = y as isize + dy;
                let v = if sx < 0 || sy < 0 || sx >= w as isize || sy >= h as isize {
                    0.0
                } else {
                    src[sy as usize * w + sx as usize]
                };
                acc = if dilate { acc.max(v) } else { acc.min(v) };
            }
            out[y * w + x] = acc;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn composite_styled_tile_grid(
    tiles: &TileGrid,
    offset_x: i32,
    offset_y: i32,
    layer: &Layer,
    mask_ref: Option<&MaskTileGrid>,
    linear_blending: bool,
    req_doc: PixelRect,
    depth: usize,
    clip_in: Option<&[f32]>,
    mut base_alpha_out: Option<&mut [f32]>,
    scratch: &mut CompositorScratch,
) {
    let styles = &layer.styles;
    let pad = styles.max_outset_px();
    let pad_rect = PixelRect::new(
        req_doc.x - pad,
        req_doc.y - pad,
        req_doc.w + (pad as u32) * 2,
        req_doc.h + (pad as u32) * 2,
    );
    let pw = pad_rect.w as usize;
    let ph = pad_rect.h as usize;
    let mut src_rgba = vec![ColorF32::TRANSPARENT; pw * ph];
    let mut src_alpha = vec![0.0_f32; pw * ph];

    for row in 0..ph {
        let doc_y = pad_rect.y + row as i32;
        let ly = doc_y - offset_y;
        for col in 0..pw {
            let doc_x = pad_rect.x + col as i32;
            let lx = doc_x - offset_x;
            let px = tiles.get_pixel(lx, ly);
            if px.a == 0 {
                continue;
            }
            let ma = sample_mask(mask_ref, layer.mask_enabled, lx, ly);
            if ma <= 0.0 {
                continue;
            }
            let a = (px.a as f32 / 255.0) * ma;
            let idx = row * pw + col;
            src_alpha[idx] = a;
            src_rgba[idx] = ColorF32::new(
                px.r as f32 / 255.0,
                px.g as f32 / 255.0,
                px.b as f32 / 255.0,
                a,
            );
        }
    }

    // Precompute Drop Shadow shifted/blurred alpha
    let drop_alpha = if styles.drop_shadow.enabled {
        let ds = &styles.drop_shadow;
        let rad = ds.angle_deg.to_radians();
        let ox = (-rad.cos() * ds.distance).round() as isize;
        let oy = (rad.sin() * ds.distance).round() as isize;
        let mut shifted = vec![0.0_f32; pw * ph];
        for y in 0..ph {
            for x in 0..pw {
                let sx = x as isize - ox;
                let sy = y as isize - oy;
                if sx >= 0 && sy >= 0 && sx < pw as isize && sy < ph as isize {
                    shifted[y * pw + x] = src_alpha[sy as usize * pw + sx as usize];
                }
            }
        }
        let spread_r = ds.size * ds.spread.clamp(0.0, 0.95) * 0.5;
        let grown = if spread_r >= 0.5 {
            morph_alpha_disc(&shifted, pw, ph, spread_r, true)
        } else {
            shifted
        };
        let blur_r = (ds.size * (1.0 - ds.spread.clamp(0.0, 0.95) * 0.65) * 0.5).round() as usize;
        Some(box_blur_sep_alpha(&grown, pw, ph, blur_r))
    } else {
        None
    };

    // Precompute Outer Glow alpha
    let outer_glow_alpha = if styles.outer_glow.enabled {
        let og = &styles.outer_glow;
        let spread_r = og.size * og.spread.clamp(0.0, 0.95) * 0.5;
        let grown = if spread_r >= 0.5 {
            morph_alpha_disc(&src_alpha, pw, ph, spread_r, true)
        } else {
            src_alpha.clone()
        };
        let blur_r = (og.size * (1.0 - og.spread.clamp(0.0, 0.95) * 0.65) * 0.5).round() as usize;
        Some(box_blur_sep_alpha(&grown, pw, ph, blur_r))
    } else {
        None
    };

    // Precompute Outer/Center/Inner Stroke masks
    let (stroke_outer, stroke_inner) = if styles.stroke.enabled && styles.stroke.size > 0.0 {
        let st = &styles.stroke;
        match st.position {
            StrokePosition::Outside => (
                Some(morph_alpha_disc(&src_alpha, pw, ph, st.size, true)),
                None,
            ),
            StrokePosition::Center => (
                Some(morph_alpha_disc(&src_alpha, pw, ph, st.size * 0.5, true)),
                Some(morph_alpha_disc(&src_alpha, pw, ph, st.size * 0.5, false)),
            ),
            StrokePosition::Inside => (
                None,
                Some(morph_alpha_disc(&src_alpha, pw, ph, st.size, false)),
            ),
        }
    } else {
        (None, None)
    };

    // Precompute Inner Shadow alpha
    let inner_shadow_alpha = if styles.inner_shadow.enabled {
        let is_st = &styles.inner_shadow;
        let rad = is_st.angle_deg.to_radians();
        let ox = (rad.cos() * is_st.distance).round() as isize;
        let oy = (-rad.sin() * is_st.distance).round() as isize;
        let mut inv = vec![0.0_f32; pw * ph];
        for y in 0..ph {
            for x in 0..pw {
                let sx = x as isize + ox;
                let sy = y as isize + oy;
                let a = if sx >= 0 && sy >= 0 && sx < pw as isize && sy < ph as isize {
                    src_alpha[sy as usize * pw + sx as usize]
                } else {
                    0.0
                };
                inv[y * pw + x] = 1.0 - a;
            }
        }
        let choke_r = is_st.size * is_st.choke.clamp(0.0, 0.95) * 0.5;
        let grown = if choke_r >= 0.5 {
            morph_alpha_disc(&inv, pw, ph, choke_r, true)
        } else {
            inv
        };
        let blur_r =
            (is_st.size * (1.0 - is_st.choke.clamp(0.0, 0.95) * 0.65) * 0.5).round() as usize;
        Some(box_blur_sep_alpha(&grown, pw, ph, blur_r))
    } else {
        None
    };

    // Precompute Inner Glow alpha
    let inner_glow_alpha = if styles.inner_glow.enabled {
        let ig = &styles.inner_glow;
        let inv: Vec<f32> = src_alpha.iter().map(|&a| 1.0 - a).collect();
        let choke_r = ig.size * ig.choke.clamp(0.0, 0.95) * 0.5;
        let grown = if choke_r >= 0.5 {
            morph_alpha_disc(&inv, pw, ph, choke_r, true)
        } else {
            inv
        };
        let blur_r = (ig.size * (1.0 - ig.choke.clamp(0.0, 0.95) * 0.65) * 0.5).round() as usize;
        Some(box_blur_sep_alpha(&grown, pw, ph, blur_r))
    } else {
        None
    };

    // Precompute Bevel & Emboss heightfield
    let bevel_height = if styles.bevel_emboss.enabled {
        let bev = &styles.bevel_emboss;
        let blur_r = (bev.size * 0.5 + bev.soften * 0.5).round().max(1.0) as usize;
        Some(box_blur_sep_alpha(&src_alpha, pw, ph, blur_r))
    } else {
        None
    };

    let w = req_doc.w as usize;
    let h = req_doc.h as usize;
    let check_blend_if = styles.blend_if.is_active();
    let grad_angle = styles.gradient_overlay.angle_deg.to_radians();
    let (grad_sin, grad_cos) = grad_angle.sin_cos();
    let bev_angle = styles.bevel_emboss.angle_deg.to_radians();
    let (mut light_y, mut light_x) = (-bev_angle.sin(), bev_angle.cos());
    if styles.bevel_emboss.direction == BevelDirection::Down {
        light_x = -light_x;
        light_y = -light_y;
    }

    for row in 0..h {
        let py = row + pad as usize;
        let doc_y = req_doc.y + row as i32;
        for col in 0..w {
            let px = col + pad as usize;
            let doc_x = req_doc.x + col as i32;
            let pidx = py * pw + px;
            let oidx = row * w + col;

            let clip_f = clip_in.map_or(1.0, |buf| buf[oidx]);
            if clip_f <= 0.0 {
                continue;
            }

            let dst = scratch.stack[depth][oidx];
            let mut out = dst;
            let base_a = src_alpha[pidx];
            if let Some(ref mut bout) = base_alpha_out {
                bout[oidx] = (base_a * layer.opacity).clamp(0.0, 1.0);
            }

            // 1. Drop Shadow (behind body, knocked out by layer silhouette like the default)
            if let Some(ds_buf) = &drop_alpha {
                let da = ds_buf[pidx] * (1.0 - base_a) * layer.opacity * clip_f;
                if da > 1e-4 {
                    let c =
                        rgba_arr_to_f32(styles.drop_shadow.color, styles.drop_shadow.opacity * da);
                    out = blend_pixel_at(
                        out,
                        c,
                        styles.drop_shadow.blend_mode,
                        linear_blending,
                        doc_x,
                        doc_y,
                    );
                }
            }

            // 2. Outer Glow (behind body)
            if let Some(og_buf) = &outer_glow_alpha {
                let mut ga = (og_buf[pidx] * (1.0 - base_a)).clamp(0.0, 1.0);
                if styles.outer_glow.noise > 0.0 {
                    let n = 1.0 - styles.outer_glow.noise * style_noise_hash(doc_x, doc_y);
                    ga *= n.clamp(0.0, 1.0);
                }
                ga *= layer.opacity * clip_f;
                if ga > 1e-4 {
                    let c =
                        rgba_arr_to_f32(styles.outer_glow.color, styles.outer_glow.opacity * ga);
                    out = blend_pixel_at(
                        out,
                        c,
                        styles.outer_glow.blend_mode,
                        linear_blending,
                        doc_x,
                        doc_y,
                    );
                }
            }

            // 3. Outer / Center Stroke behind body
            if let Some(ext_buf) = &stroke_outer {
                let sa = match styles.stroke.position {
                    StrokePosition::Outside => (ext_buf[pidx] - base_a).clamp(0.0, 1.0),
                    StrokePosition::Center => {
                        let inner_v = stroke_inner.as_ref().map_or(0.0, |ib| ib[pidx]);
                        (ext_buf[pidx] - inner_v).clamp(0.0, 1.0)
                    }
                    StrokePosition::Inside => 0.0,
                } * layer.opacity
                    * clip_f;
                if sa > 1e-4 {
                    let c = rgba_arr_to_f32(styles.stroke.color, styles.stroke.opacity * sa);
                    out = blend_pixel_at(
                        out,
                        c,
                        styles.stroke.blend_mode,
                        linear_blending,
                        doc_x,
                        doc_y,
                    );
                }
            }

            // 4. Layer Body + interior effects
            if base_a > 1e-4 {
                let mut body = src_rgba[pidx];
                body.a = 1.0;

                if styles.color_overlay.enabled && styles.color_overlay.opacity > 0.0 {
                    let oc =
                        rgba_arr_to_f32(styles.color_overlay.color, styles.color_overlay.opacity);
                    body = blend_pixel_at(
                        body,
                        oc,
                        styles.color_overlay.blend_mode,
                        linear_blending,
                        doc_x,
                        doc_y,
                    );
                }

                if styles.gradient_overlay.enabled && styles.gradient_overlay.opacity > 0.0 {
                    let t = (((doc_x as f32 * grad_cos - doc_y as f32 * grad_sin) / 256.0) + 0.5)
                        .clamp(0.0, 1.0);
                    let s = styles.gradient_overlay.start_color;
                    let e = styles.gradient_overlay.end_color;
                    let gc = ColorF32::new(
                        (s[0] as f32 + (e[0] as f32 - s[0] as f32) * t) / 255.0,
                        (s[1] as f32 + (e[1] as f32 - s[1] as f32) * t) / 255.0,
                        (s[2] as f32 + (e[2] as f32 - s[2] as f32) * t) / 255.0,
                        styles.gradient_overlay.opacity.clamp(0.0, 1.0),
                    );
                    body = blend_pixel_at(
                        body,
                        gc,
                        styles.gradient_overlay.blend_mode,
                        linear_blending,
                        doc_x,
                        doc_y,
                    );
                }

                if let Some(bh) = &bevel_height {
                    let l_x = px.saturating_sub(1);
                    let r_x = (px + 1).min(pw - 1);
                    let u_y = py.saturating_sub(1);
                    let d_y = (py + 1).min(ph - 1);
                    let gx = bh[py * pw + r_x] - bh[py * pw + l_x];
                    let gy = bh[d_y * pw + px] - bh[u_y * pw + px];
                    let shade = ((-gx * light_x - gy * light_y) * 2.5 * styles.bevel_emboss.depth)
                        .clamp(-1.0, 1.0);
                    if shade > 0.01 {
                        let hc = rgba_arr_to_f32(
                            styles.bevel_emboss.highlight_color,
                            shade * styles.bevel_emboss.highlight_opacity,
                        );
                        body = blend_pixel_at(
                            body,
                            hc,
                            styles.bevel_emboss.highlight_mode,
                            linear_blending,
                            doc_x,
                            doc_y,
                        );
                    } else if shade < -0.01 {
                        let sc = rgba_arr_to_f32(
                            styles.bevel_emboss.shadow_color,
                            (-shade) * styles.bevel_emboss.shadow_opacity,
                        );
                        body = blend_pixel_at(
                            body,
                            sc,
                            styles.bevel_emboss.shadow_mode,
                            linear_blending,
                            doc_x,
                            doc_y,
                        );
                    }
                }

                if let Some(is_buf) = &inner_shadow_alpha {
                    let ia = is_buf[pidx];
                    if ia > 1e-4 {
                        let c = rgba_arr_to_f32(
                            styles.inner_shadow.color,
                            ia * styles.inner_shadow.opacity,
                        );
                        body = blend_pixel_at(
                            body,
                            c,
                            styles.inner_shadow.blend_mode,
                            linear_blending,
                            doc_x,
                            doc_y,
                        );
                    }
                }

                if let Some(ig_buf) = &inner_glow_alpha {
                    let mut ia = ig_buf[pidx];
                    if styles.inner_glow.noise > 0.0 {
                        let n = 1.0 - styles.inner_glow.noise * style_noise_hash(doc_x, doc_y);
                        ia *= n.clamp(0.0, 1.0);
                    }
                    if ia > 1e-4 {
                        let c = rgba_arr_to_f32(
                            styles.inner_glow.color,
                            ia * styles.inner_glow.opacity,
                        );
                        body = blend_pixel_at(
                            body,
                            c,
                            styles.inner_glow.blend_mode,
                            linear_blending,
                            doc_x,
                            doc_y,
                        );
                    }
                }

                if styles.stroke.position == StrokePosition::Inside
                    && let Some(in_buf) = &stroke_inner
                {
                    let isa = (base_a - in_buf[pidx]).clamp(0.0, 1.0);
                    if isa > 1e-4 {
                        let c = rgba_arr_to_f32(styles.stroke.color, isa * styles.stroke.opacity);
                        body = blend_pixel_at(
                            body,
                            c,
                            styles.stroke.blend_mode,
                            linear_blending,
                            doc_x,
                            doc_y,
                        );
                    }
                }

                let mut eff_a = base_a * layer.opacity * layer.fill_opacity * clip_f;
                if check_blend_if {
                    eff_a *= styles.blend_if.eval_factor(luma_f32(body), luma_f32(dst));
                }
                if eff_a > 1e-4 {
                    body.a = eff_a.clamp(0.0, 1.0);
                    out =
                        blend_pixel_at(out, body, layer.blend_mode, linear_blending, doc_x, doc_y);
                }
            }

            scratch.stack[depth][oidx] = out;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn composite_tile_grid(
    tiles: &TileGrid,
    offset_x: i32,
    offset_y: i32,
    layer: &Layer,
    mask_ref: Option<&MaskTileGrid>,
    linear_blending: bool,
    req_doc: PixelRect,
    depth: usize,
    clip_in: Option<&[f32]>,
    mut base_alpha_out: Option<&mut [f32]>,
    scratch: &mut CompositorScratch,
) {
    if layer.styles.has_any_effect() {
        composite_styled_tile_grid(
            tiles,
            offset_x,
            offset_y,
            layer,
            mask_ref,
            linear_blending,
            req_doc,
            depth,
            clip_in,
            base_alpha_out,
            scratch,
        );
        return;
    }

    let w = req_doc.w as usize;
    let check_blend_if = layer.styles.blend_if.is_active();
    let layer_req = PixelRect::new(
        req_doc.x - offset_x,
        req_doc.y - offset_y,
        req_doc.w,
        req_doc.h,
    );

    for lcoord in layer_req.covered_tiles() {
        let Some(tile) = tiles.get_tile(lcoord) else {
            continue;
        };
        let overlap = layer_req.intersect(lcoord.pixel_rect());
        if overlap.is_empty() {
            continue;
        }
        let (lox, loy) = lcoord.pixel_origin();

        for ly_doc in overlap.y..overlap.bottom() {
            let doc_y = ly_doc + offset_y;
            let out_y = (ly_doc - layer_req.y) as usize;
            let out_row_base = out_y * w;

            for lx_doc in overlap.x..overlap.right() {
                let tile_x = lx_doc - lox;
                // Compositing currently works in 8 bits; 16-bit tiles are narrowed here.
                let px = tile
                    .get_pixel16(tile_x as u32, (ly_doc - loy) as u32)
                    .to_rgba8();
                let a_u8 = px.a;
                if a_u8 == 0 {
                    continue;
                }

                let mask_alpha = sample_mask(mask_ref, layer.mask_enabled, lx_doc, ly_doc);
                if mask_alpha <= 0.0 {
                    continue;
                }

                let doc_x = lx_doc + offset_x;
                let out_x = (lx_doc - layer_req.x) as usize;
                let oidx = out_row_base + out_x;

                let base_a = (a_u8 as f32 / 255.0) * layer.opacity * mask_alpha;
                if let Some(ref mut bout) = base_alpha_out {
                    bout[oidx] = base_a;
                }

                let clip_f = clip_in.map_or(1.0, |buf| buf[oidx]);
                if clip_f <= 0.0 {
                    continue;
                }

                let mut src = ColorF32::new(
                    px.r as f32 / 255.0,
                    px.g as f32 / 255.0,
                    px.b as f32 / 255.0,
                    base_a * layer.fill_opacity * clip_f,
                );

                if check_blend_if {
                    let factor = layer
                        .styles
                        .blend_if
                        .eval_factor(luma_f32(src), luma_f32(scratch.stack[depth][oidx]));
                    src.a *= factor;
                }
                if src.a <= 0.0 {
                    continue;
                }

                scratch.stack[depth][oidx] = blend_pixel_at(
                    scratch.stack[depth][oidx],
                    src,
                    layer.blend_mode,
                    linear_blending,
                    doc_x,
                    doc_y,
                );
            }
        }
    }
}

/// Applies an adjustment layer to the accumulated backdrop in `scratch.stack[depth]`.
/// Adjustment layers own no pixels: this reads the composite below, transforms each pixel and
/// blends the result back through the layer's mask, opacity and blend mode.
#[allow(clippy::too_many_arguments)]
fn composite_adjustment_layer(
    layer: &Layer,
    op: &crate::adjustments::AdjustmentOp,
    mask_ref: Option<&MaskTileGrid>,
    linear_blending: bool,
    req_doc: PixelRect,
    depth: usize,
    clip_in: Option<&[f32]>,
    scratch: &mut CompositorScratch,
) {
    let w = req_doc.w as usize;
    let h = req_doc.h as usize;
    let lut = op.curve_lut();
    let mut dst = scratch.stack[depth][..w * h].to_vec();
    for row in 0..h {
        let doc_y = req_doc.y + row as i32;
        for col in 0..w {
            let oidx = row * w + col;
            let backdrop = dst[oidx];
            if backdrop.a <= 0.0 {
                continue;
            }
            let doc_x = req_doc.x + col as i32;
            let gate = sample_mask(mask_ref, layer.mask_enabled, doc_x, doc_y)
                * layer.opacity
                * clip_in.map_or(1.0, |buf| buf[oidx]);
            if gate <= 0.0 {
                continue;
            }
            let mut src = apply_adjustment_pixel(backdrop, op, lut.as_ref());
            src.a = backdrop.a * gate.clamp(0.0, 1.0);
            dst[oidx] = blend_pixel_at(
                backdrop,
                src,
                layer.blend_mode,
                linear_blending,
                doc_x,
                doc_y,
            );
        }
    }
    scratch.stack[depth][..w * h].copy_from_slice(&dst);
}

/// Applies a filter layer to the composite of every layer below it.
///
/// Filters with a bounded neighbourhood re-composite the below-stack over the requested rect
/// expanded by the filter's halo, so per-tile work stays proportional to the tile. Filters whose
/// geometry spans the whole frame (see `FilterOp::needs_full_frame`) instead use `cache` to
/// evaluate the document once per batch and sample that result for every tile.
#[allow(clippy::too_many_arguments)]
fn composite_filter_layer(
    doc: &CanvasDoc,
    below: &[Layer],
    layer: &Layer,
    op: crate::filters::FilterOp,
    mask_ref: Option<&MaskTileGrid>,
    linear_blending: bool,
    req_doc: PixelRect,
    depth: usize,
    clip_in: Option<&[f32]>,
    cache: &FilterLayerCache,
    scratch: &mut CompositorScratch,
) {
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    if doc_bounds.is_empty() || req_doc.is_empty() {
        return;
    }

    if op.needs_full_frame() {
        if cache.should_band_native_frame(doc) {
            // The document is too large to cache as one filtered frame. Evaluate just this
            // request's band at native resolution from the cached below stack; the tile pass still
            // sees exact document-resolution pixels.
            let region = req_doc.intersect(doc_bounds);
            if region.is_empty() {
                return;
            }
            let below_frame = cache.below_frame(doc, layer.id, below, linear_blending, || {
                composite_below_stack(doc, below, linear_blending, cache)
            });
            let pixels =
                run_global_filter_region_native(doc, &below_frame.grid, op, region, doc_bounds);
            let filtered = FilteredFrame::Region {
                width: region.w,
                height: region.h,
                pixels,
            };
            blend_filter_result(
                layer,
                mask_ref,
                linear_blending,
                req_doc,
                depth,
                clip_in,
                &filtered,
                region.x,
                region.y,
                scratch,
            );
            return;
        }
        let slot = cache.slot(FilterCacheKey::new(layer.id, op));
        let filtered = slot.get_or_init(|| {
            cache.document_evaluations.fetch_add(1, Ordering::Relaxed);
            let below_frame = cache.below_frame(doc, layer.id, below, linear_blending, || {
                composite_below_stack(doc, below, linear_blending, cache)
            });
            Arc::new(render_filtered_frame(doc, &below_frame, op, cache))
        });
        blend_filter_result(
            layer,
            mask_ref,
            linear_blending,
            req_doc,
            depth,
            clip_in,
            filtered,
            0,
            0,
            scratch,
        );
        return;
    }

    let work = req_doc
        .expand(op.pad_for_frame(doc_bounds))
        .intersect(doc_bounds);
    if work.is_empty() {
        return;
    }
    let ww = work.w as usize;
    let wh = work.h as usize;
    scratch.ensure_pixels(depth + 1, ww * wh);
    scratch.stack[depth + 1][..ww * wh].fill(ColorF32::TRANSPARENT);
    composite_layer_list(
        doc,
        below,
        linear_blending,
        work,
        depth + 1,
        cache,
        scratch,
        0,
    );

    let mut grid = TileGrid::new();
    for row in 0..wh {
        for col in 0..ww {
            let c = scratch.stack[depth + 1][row * ww + col];
            if c.a > 0.0 {
                grid.set_pixel(col as i32, row as i32, c.to_rgba8());
            }
        }
    }
    let (filtered, _, _) = run_filter_region(
        doc, &grid, work.x, work.y, op, req_doc, doc_bounds, doc_bounds, false,
    );

    blend_filter_result(
        layer,
        mask_ref,
        linear_blending,
        req_doc,
        depth,
        clip_in,
        &FilteredFrame::Full(filtered),
        work.x,
        work.y,
        scratch,
    );
}

/// Composites the layers below one global-geometry filter layer over the whole document.
/// Runs in parallel over document tiles with one scratch per worker.
fn composite_below_stack(
    doc: &CanvasDoc,
    below: &[Layer],
    linear_blending: bool,
    cache: &FilterLayerCache,
) -> TileGrid {
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let tiles: Vec<(TileCoord, Tile)> = doc_bounds
        .covered_tiles()
        .collect::<Vec<_>>()
        .par_iter()
        .map_init(CompositorScratch::new, |scratch, &coord| {
            let rect = coord.pixel_rect().intersect(doc_bounds);
            let (ox, oy) = coord.pixel_origin();
            let local = PixelRect::new(rect.x - ox, rect.y - oy, rect.w, rect.h);
            let w = rect.w as usize;
            let pixels = w * rect.h as usize;
            scratch.ensure_pixels(0, pixels);
            scratch.stack[0][..pixels].fill(ColorF32::TRANSPARENT);
            composite_layer_list(doc, below, linear_blending, rect, 0, cache, scratch, 0);

            let mut tile = Tile::new_transparent();
            for row in 0..rect.h as usize {
                for col in 0..w {
                    let c = scratch.stack[0][row * w + col];
                    if c.a > 0.0 {
                        tile.set_pixel(
                            local.x as u32 + col as u32,
                            local.y as u32 + row as u32,
                            c.to_rgba8(),
                        );
                    }
                }
            }
            (coord, tile)
        })
        .collect();

    let mut grid = TileGrid::new();
    for (coord, tile) in tiles {
        if !tile.is_fully_transparent() {
            grid.set_tile(coord, Some(Arc::new(tile)));
        }
    }
    grid
}

/// Filters a cached below-stack composite for one global-geometry filter layer.
///
/// The warp filter evaluates its output rows in parallel. With `FilterPreviewQuality::Proxy` the
/// cached below composite is downscaled (once per preview size) and the warp runs at that size, so
/// a slider drag on a large document never pays for a full-resolution warp. `Full` always uses
/// native resolution and never reaches this function above the cache's pixel budget.
fn render_filtered_frame(
    doc: &CanvasDoc,
    below_frame: &BelowFrame,
    op: crate::filters::FilterOp,
    cache: &FilterLayerCache,
) -> FilteredFrame {
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let grid = &below_frame.grid;
    let scale = cache.proxy_scale(doc.width, doc.height);
    if scale >= 1.0 {
        let (filtered, _, _) = run_filter_region(
            doc, grid, 0, 0, op, doc_bounds, doc_bounds, doc_bounds, false,
        );
        return FilteredFrame::Full(filtered);
    }

    // Warp a downscaled copy of the below-stack composite and let each tile blend sample that
    // smaller result. The proxy result is cache-only and never written into a layer.
    let mut proxy_w = ((doc.width as f32 * scale).round() as u32).clamp(1, doc.width);
    let mut proxy_h = ((doc.height as f32 * scale).round() as u32).clamp(1, doc.height);
    // Rounding can land just over the budget; trim a pixel at a time until the frame fits.
    let budget = cache.frame_pixel_budget.max(1);
    while proxy_w as u64 * proxy_h as u64 > budget && (proxy_w > 1 || proxy_h > 1) {
        if proxy_w >= proxy_h && proxy_w > 1 {
            proxy_w -= 1;
        } else {
            proxy_h -= 1;
        }
    }
    let proxy_long = proxy_w.max(proxy_h).max(1);
    let proxy_grid = below_frame.proxy_grid(proxy_long, || {
        downsample_tile_grid(grid, doc.width, doc.height, proxy_w, proxy_h)
    });
    let proxy_bounds = PixelRect::new(0, 0, proxy_w, proxy_h);
    let (filtered, region, _) = run_filter_region(
        doc,
        &proxy_grid,
        0,
        0,
        op,
        proxy_bounds,
        proxy_bounds,
        proxy_bounds,
        false,
    );
    let pixels = frame_pixels(&filtered, region);
    FilteredFrame::Proxy {
        width: region.w,
        height: region.h,
        scale_x: region.w as f32 / doc.width as f32,
        scale_y: region.h as f32 / doc.height as f32,
        pixels,
    }
}

/// Blends a filtered result into the accumulator, gated by the layer's mask, opacity and any
/// clipping alpha. `filtered` is indexed by subtractive `(offset_x, offset_y)`.
#[allow(clippy::too_many_arguments)]
fn blend_filter_result(
    layer: &Layer,
    mask_ref: Option<&MaskTileGrid>,
    linear_blending: bool,
    req_doc: PixelRect,
    depth: usize,
    clip_in: Option<&[f32]>,
    filtered: &FilteredFrame,
    offset_x: i32,
    offset_y: i32,
    scratch: &mut CompositorScratch,
) {
    let w = req_doc.w as usize;
    let h = req_doc.h as usize;
    let dst = &mut scratch.stack[depth][..w * h];
    for row in 0..h {
        let doc_y = req_doc.y + row as i32;
        for col in 0..w {
            let oidx = row * w + col;
            let doc_x = req_doc.x + col as i32;
            let gate = sample_mask(mask_ref, layer.mask_enabled, doc_x, doc_y)
                * layer.opacity
                * clip_in.map_or(1.0, |buf| buf[oidx]);
            if gate <= 0.0 {
                continue;
            }
            let mut src = filtered.sample(doc_x - offset_x, doc_y - offset_y);
            if src.a <= 0.0 {
                continue;
            }
            src.a = (src.a * gate).clamp(0.0, 1.0);
            let backdrop = dst[oidx];
            dst[oidx] = blend_pixel_at(
                backdrop,
                src,
                layer.blend_mode,
                linear_blending,
                doc_x,
                doc_y,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn composite_layer_list(
    doc: &CanvasDoc,
    layers: &[Layer],
    linear_blending: bool,
    req_doc: PixelRect,
    depth: usize,
    cache: &FilterLayerCache,
    scratch: &mut CompositorScratch,
    start: usize,
) {
    let w = req_doc.w as usize;
    let h = req_doc.h as usize;
    let pixel_count = w * h;
    scratch.ensure_pixels(depth, pixel_count);

    let mut i = start;
    while i < layers.len() {
        let layer = &layers[i];
        let mut has_clipped = false;
        let mut clip_end = i + 1;
        if !layer.clipping_mask {
            while clip_end < layers.len() && layers[clip_end].clipping_mask {
                has_clipped = true;
                clip_end += 1;
            }
        }

        if has_clipped {
            scratch.clip_stack[depth][..pixel_count].fill(0.0);
        }

        if layer.visible && (layer.opacity > 0.0 || has_clipped) {
            let mask_ref = if layer.mask_enabled {
                layer.mask.as_ref()
            } else {
                None
            };

            let mut base_clip_buf = if has_clipped {
                Some(std::mem::take(&mut scratch.clip_stack[depth]))
            } else {
                None
            };

            match &layer.kind {
                LayerKind::Raster(raster) => {
                    composite_tile_grid(
                        &raster.tiles,
                        raster.offset_x,
                        raster.offset_y,
                        layer,
                        mask_ref,
                        linear_blending,
                        req_doc,
                        depth,
                        None,
                        base_clip_buf.as_deref_mut().map(|b| &mut b[..pixel_count]),
                        scratch,
                    );
                }
                LayerKind::Vector(vector) => {
                    composite_tile_grid(
                        &vector.cached_tiles,
                        0,
                        0,
                        layer,
                        mask_ref,
                        linear_blending,
                        req_doc,
                        depth,
                        None,
                        base_clip_buf.as_deref_mut().map(|b| &mut b[..pixel_count]),
                        scratch,
                    );
                }
                LayerKind::Text(text) => {
                    composite_tile_grid(
                        &text.cached_tiles,
                        0,
                        0,
                        layer,
                        mask_ref,
                        linear_blending,
                        req_doc,
                        depth,
                        None,
                        base_clip_buf.as_deref_mut().map(|b| &mut b[..pixel_count]),
                        scratch,
                    );
                }
                LayerKind::SmartObject(smart) => {
                    composite_tile_grid(
                        &smart.cached_tiles,
                        0,
                        0,
                        layer,
                        mask_ref,
                        linear_blending,
                        req_doc,
                        depth,
                        None,
                        base_clip_buf.as_deref_mut().map(|b| &mut b[..pixel_count]),
                        scratch,
                    );
                }
                LayerKind::Adjustment(op) => {
                    composite_adjustment_layer(
                        layer,
                        op,
                        mask_ref,
                        linear_blending,
                        req_doc,
                        depth,
                        None,
                        scratch,
                    );
                    if let Some(ref mut bout) = base_clip_buf {
                        for (idx, px) in scratch.stack[depth][..pixel_count].iter().enumerate() {
                            bout[idx] = px.a * layer.opacity;
                        }
                    }
                }
                LayerKind::Filter(op) => {
                    composite_filter_layer(
                        doc,
                        &layers[..i],
                        layer,
                        *op,
                        mask_ref,
                        linear_blending,
                        req_doc,
                        depth,
                        None,
                        cache,
                        scratch,
                    );
                    if let Some(ref mut bout) = base_clip_buf {
                        for (idx, px) in scratch.stack[depth][..pixel_count].iter().enumerate() {
                            bout[idx] = px.a * layer.opacity;
                        }
                    }
                }
                LayerKind::Group(group) => {
                    if !group.children.is_empty() {
                        if group.pass_through && layer.opacity >= 1.0 && mask_ref.is_none() {
                            composite_layer_list(
                                doc,
                                &group.children,
                                linear_blending,
                                req_doc,
                                depth,
                                cache,
                                scratch,
                                0,
                            );
                        } else if group.pass_through {
                            scratch.ensure_depth(depth + 1);
                            let (lower, upper) = scratch.stack.split_at_mut(depth + 1);
                            upper[0][..pixel_count].copy_from_slice(&lower[depth][..pixel_count]);
                            composite_layer_list(
                                doc,
                                &group.children,
                                linear_blending,
                                req_doc,
                                depth + 1,
                                cache,
                                scratch,
                                0,
                            );
                            let (lower, upper) = scratch.stack.split_at_mut(depth + 1);
                            let dst_buf = &mut lower[depth][..pixel_count];
                            let src_buf = &upper[0][..pixel_count];
                            for row in 0..h {
                                let doc_y = req_doc.y + row as i32;
                                for col in 0..w {
                                    let doc_x = req_doc.x + col as i32;
                                    let oidx = row * w + col;
                                    let mask_alpha =
                                        sample_mask(mask_ref, layer.mask_enabled, doc_x, doc_y);
                                    let factor = (layer.opacity * mask_alpha).clamp(0.0, 1.0);
                                    dst_buf[oidx] =
                                        lerp_premul(dst_buf[oidx], src_buf[oidx], factor);
                                }
                            }
                        } else {
                            scratch.ensure_depth(depth + 1);
                            scratch.stack[depth + 1][..pixel_count].fill(ColorF32::TRANSPARENT);
                            composite_layer_list(
                                doc,
                                &group.children,
                                linear_blending,
                                req_doc,
                                depth + 1,
                                cache,
                                scratch,
                                0,
                            );
                            let (lower, upper) = scratch.stack.split_at_mut(depth + 1);
                            let dst_buf = &mut lower[depth][..pixel_count];
                            let src_buf = &upper[0][..pixel_count];
                            for row in 0..h {
                                let doc_y = req_doc.y + row as i32;
                                for col in 0..w {
                                    let doc_x = req_doc.x + col as i32;
                                    let oidx = row * w + col;
                                    let mut src = src_buf[oidx];
                                    if src.a <= 0.0 {
                                        continue;
                                    }
                                    let mask_alpha =
                                        sample_mask(mask_ref, layer.mask_enabled, doc_x, doc_y);
                                    let base_a = src.a * layer.opacity * mask_alpha;
                                    if let Some(ref mut bout) = base_clip_buf {
                                        bout[oidx] = base_a;
                                    }
                                    src.a = base_a * layer.fill_opacity;
                                    if src.a <= 0.0 {
                                        continue;
                                    }
                                    dst_buf[oidx] = blend_pixel_at(
                                        dst_buf[oidx],
                                        src,
                                        layer.blend_mode,
                                        linear_blending,
                                        doc_x,
                                        doc_y,
                                    );
                                }
                            }
                        }
                    }
                }
            }

            if let Some(clip_buf) = base_clip_buf {
                for clipped in &layers[(i + 1)..clip_end] {
                    if !clipped.visible || clipped.opacity <= 0.0 {
                        continue;
                    }
                    let cmask = if clipped.mask_enabled {
                        clipped.mask.as_ref()
                    } else {
                        None
                    };
                    match &clipped.kind {
                        LayerKind::Raster(r) => composite_tile_grid(
                            &r.tiles,
                            r.offset_x,
                            r.offset_y,
                            clipped,
                            cmask,
                            linear_blending,
                            req_doc,
                            depth,
                            Some(&clip_buf[..pixel_count]),
                            None,
                            scratch,
                        ),
                        LayerKind::Vector(v) => composite_tile_grid(
                            &v.cached_tiles,
                            0,
                            0,
                            clipped,
                            cmask,
                            linear_blending,
                            req_doc,
                            depth,
                            Some(&clip_buf[..pixel_count]),
                            None,
                            scratch,
                        ),
                        LayerKind::Text(t) => composite_tile_grid(
                            &t.cached_tiles,
                            0,
                            0,
                            clipped,
                            cmask,
                            linear_blending,
                            req_doc,
                            depth,
                            Some(&clip_buf[..pixel_count]),
                            None,
                            scratch,
                        ),
                        LayerKind::SmartObject(s) => composite_tile_grid(
                            &s.cached_tiles,
                            0,
                            0,
                            clipped,
                            cmask,
                            linear_blending,
                            req_doc,
                            depth,
                            Some(&clip_buf[..pixel_count]),
                            None,
                            scratch,
                        ),
                        LayerKind::Adjustment(op) => composite_adjustment_layer(
                            clipped,
                            op,
                            cmask,
                            linear_blending,
                            req_doc,
                            depth,
                            Some(&clip_buf[..pixel_count]),
                            scratch,
                        ),
                        LayerKind::Filter(op) => composite_filter_layer(
                            doc,
                            &layers[..i],
                            clipped,
                            *op,
                            cmask,
                            linear_blending,
                            req_doc,
                            depth,
                            Some(&clip_buf[..pixel_count]),
                            cache,
                            scratch,
                        ),
                        LayerKind::Group(_) => {}
                    }
                }
                scratch.clip_stack[depth] = clip_buf;
                i = clip_end;
                continue;
            }
        } else if has_clipped {
            // Base layer hidden: all clipped layers above it are also hidden.
            i = clip_end;
            continue;
        }
        i += 1;
    }
}

/// Composites a sub-rectangle `local_rect` (in tile-local coordinates `0..256`)
/// of document tile `coord`, returning the tightly packed `w * h * 4` straight-alpha RGBA8 slice.
pub fn composite_tile_subrect<'a>(
    doc: &CanvasDoc,
    coord: TileCoord,
    local_rect: PixelRect,
    scratch: &'a mut CompositorScratch,
) -> &'a [u8] {
    composite_tile_subrect_with_cache(doc, coord, local_rect, scratch, &FilterLayerCache::new())
}

/// Composites one tile sub-rectangle, reusing `cache` for whole-document filter results.
///
/// Pass one cache for a batch of tile requests — for example one repaint: a global-geometry filter
/// layer then renders the document once instead of once per tile.
pub fn composite_tile_subrect_with_cache<'a>(
    doc: &CanvasDoc,
    coord: TileCoord,
    local_rect: PixelRect,
    scratch: &'a mut CompositorScratch,
    cache: &FilterLayerCache,
) -> &'a [u8] {
    composite_tile_subrect_inner(doc, coord, local_rect, scratch, cache, None)
}

/// One tile composite with an optional already-composited below-stack backdrop.
///
/// When `prefill` names layer index `start`, the scratch starts as that layer's cached
/// document-resolution below composite and compositing resumes at `start`, instead of rebuilding
/// every layer below the filter for this tile.
fn composite_tile_subrect_inner<'a>(
    doc: &CanvasDoc,
    coord: TileCoord,
    local_rect: PixelRect,
    scratch: &'a mut CompositorScratch,
    cache: &FilterLayerCache,
    prefill: Option<(usize, &Arc<BelowFrame>)>,
) -> &'a [u8] {
    let (tile_ox, tile_oy) = coord.pixel_origin();
    let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
    let req_doc = PixelRect::new(
        tile_ox + local_rect.x,
        tile_oy + local_rect.y,
        local_rect.w,
        local_rect.h,
    )
    .intersect(coord.pixel_rect())
    .intersect(doc_bounds);

    if req_doc.is_empty() {
        return &[];
    }

    let w = req_doc.w as usize;
    let h = req_doc.h as usize;
    let pixel_count = w * h;

    if let Some(solo_id) = doc.solo_mask_layer
        && let Some(layer) = doc.layer(solo_id)
        && let Some(mask) = layer.mask.as_ref()
    {
        let out_bytes = &mut scratch.rgba8[..pixel_count * 4];
        for row in 0..h {
            let py = req_doc.y + row as i32;
            for col in 0..w {
                let px = req_doc.x + col as i32;
                let v = mask.sample(px, py);
                let bi = (row * w + col) * 4;
                out_bytes[bi] = v;
                out_bytes[bi + 1] = v;
                out_bytes[bi + 2] = v;
                out_bytes[bi + 3] = 255;
            }
        }
        return out_bytes;
    }

    scratch.ensure_depth(0);
    scratch.stack[0][..pixel_count].fill(ColorF32::TRANSPARENT);

    let start = match prefill {
        Some((start, below_frame)) if start > 0 => {
            fill_scratch_from_grid(
                &below_frame.grid,
                req_doc,
                &mut scratch.stack[0][..pixel_count],
            );
            start
        }
        _ => 0,
    };

    composite_layer_list(
        doc,
        &doc.layers,
        doc.linear_blending,
        req_doc,
        0,
        cache,
        scratch,
        start,
    );

    let out_bytes = &mut scratch.rgba8[..pixel_count * 4];
    for (i, c) in scratch.stack[0][..pixel_count].iter().enumerate() {
        let rgba = c.to_rgba8().to_array();
        let bi = i * 4;
        out_bytes[bi..bi + 4].copy_from_slice(&rgba);
    }
    out_bytes
}

/// Composites a batch of `(TileCoord, tile_local_rect)` requests in parallel via `rayon`,
/// using one pre-allocated `CompositorScratch` per worker thread.
pub fn composite_tiles_parallel(
    doc: &CanvasDoc,
    requests: &[(TileCoord, PixelRect)],
) -> Vec<(TileCoord, PixelRect, Vec<u8>)> {
    composite_tiles_parallel_with_quality(doc, requests, FilterPreviewQuality::Full)
}

/// Composites a batch of tile requests with global filter layers evaluated at `quality`.
///
/// The canvas passes a proxy quality while a filter layer's dialog previews live slider edits;
/// exports, thumbnails and committed renders use `Full`, which always evaluates global filters at
/// native resolution. Above the frame budget `Full` switches to the native per-tile fallback.
pub fn composite_tiles_parallel_with_quality(
    doc: &CanvasDoc,
    requests: &[(TileCoord, PixelRect)],
    quality: FilterPreviewQuality,
) -> Vec<(TileCoord, PixelRect, Vec<u8>)> {
    let cache = FilterLayerCache::with_quality(quality);
    composite_tiles_parallel_with_cache(doc, requests, &cache)
}

/// Composites a batch of tile requests using a caller-owned `cache`.
///
/// A persistent cache keeps a global filter layer's below-stack composite and proxy downscale
/// across repaints, so consecutive frames of a slider drag only pay for the warp, the proxy
/// flatten and the tile blend.
pub fn composite_tiles_parallel_with_cache(
    doc: &CanvasDoc,
    requests: &[(TileCoord, PixelRect)],
    cache: &FilterLayerCache,
) -> Vec<(TileCoord, PixelRect, Vec<u8>)> {
    if requests.is_empty() {
        return Vec::new();
    }
    cache.begin_batch();
    // Evaluate the document-level filter results before any tile worker starts. If a worker were
    // the first to reach one of these cache slots, the other workers would park on the `OnceLock`
    // while the whole-document warp ran, starving it of the rayon pool.
    warm_global_filters(doc, cache);
    let prefill = proxy_prefill(doc, cache);
    let results: Vec<(TileCoord, PixelRect, Vec<u8>)> = requests
        .par_iter()
        .map_init(CompositorScratch::new, |scratch, &(coord, local_rect)| {
            let prefill = prefill.as_ref().map(|(start, frame)| (*start, frame));
            let slice =
                composite_tile_subrect_inner(doc, coord, local_rect, scratch, cache, prefill);
            (coord, local_rect, slice.to_vec())
        })
        .collect();
    results
}

/// Evaluates the document-level result of the global-geometry filter layers that this tile batch
/// will need before any tile worker starts, bottom-to-top.
///
/// Bottom-to-top order matters: a filter frame composites the layers below it, so warming an
/// earlier filter first means a later filter's below-stack build finds that frame cached instead
/// of initializing it from a parallel below worker. Under proxy preview the layers below the
/// prefill layer are already baked into the cached backdrop, so their filter frames are only
/// warmed when that backdrop is being rebuilt.
fn warm_global_filters(doc: &CanvasDoc, cache: &FilterLayerCache) {
    if doc.solo_mask_layer.is_some() {
        return;
    }
    if !matches!(cache.quality(), FilterPreviewQuality::Proxy { .. }) {
        warm_filter_list(doc, &doc.layers, 0, cache);
        return;
    }
    let Some(start) = proxy_prefill_start(doc) else {
        warm_filter_list(doc, &doc.layers, 0, cache);
        return;
    };
    let below = &doc.layers[..start];
    let layer = &doc.layers[start];
    if cache
        .cached_below_frame(doc, layer.id, below, doc.linear_blending)
        .is_none()
    {
        // The prefill backdrop is being rebuilt this frame; warm the filters that composite into
        // it before the parallel below-stack build starts.
        warm_filter_list(doc, below, 0, cache);
    }
    // Everything from the prefill layer up is composited per tile this frame, so its filter
    // frames are needed even when the backdrop below is cached.
    warm_filter_list(doc, &doc.layers, start, cache);
}

fn warm_filter_list(doc: &CanvasDoc, layers: &[Layer], start: usize, cache: &FilterLayerCache) {
    let mut i = start;
    while i < layers.len() {
        let layer = &layers[i];
        let mut clip_end = i + 1;
        let mut has_clipped = false;
        if !layer.clipping_mask {
            while clip_end < layers.len() && layers[clip_end].clipping_mask {
                has_clipped = true;
                clip_end += 1;
            }
        }

        if layer.visible && (layer.opacity > 0.0 || has_clipped) {
            match &layer.kind {
                LayerKind::Filter(op) => {
                    warm_filter_frame(doc, layer, &layers[..i], *op, cache);
                }
                LayerKind::Group(group) if !group.children.is_empty() => {
                    warm_filter_list(doc, &group.children, 0, cache);
                }
                _ => {}
            }

            if has_clipped {
                // The compositor composites clipped layers against the base layer's accumulated
                // result, so their below stack ends at the base, not at the clipped layer.
                for clipped in &layers[i + 1..clip_end] {
                    if !clipped.visible || clipped.opacity <= 0.0 {
                        continue;
                    }
                    if let LayerKind::Filter(op) = &clipped.kind {
                        warm_filter_frame(doc, clipped, &layers[..i], *op, cache);
                    }
                }
            }
        }

        if has_clipped {
            i = clip_end;
        } else {
            i += 1;
        }
    }
}

fn warm_filter_frame(
    doc: &CanvasDoc,
    layer: &Layer,
    below: &[Layer],
    op: crate::filters::FilterOp,
    cache: &FilterLayerCache,
) {
    if !op.needs_full_frame() {
        return;
    }
    if cache.should_band_native_frame(doc) {
        // No document-sized filtered frame to warm. Build the below backdrop once here so the
        // parallel tile workers do not race to composite it; each worker then filters its own
        // native-resolution band from it.
        cache.below_frame(doc, layer.id, below, doc.linear_blending, || {
            composite_below_stack(doc, below, doc.linear_blending, cache)
        });
        return;
    }
    let slot = cache.slot(FilterCacheKey::new(layer.id, op));
    slot.get_or_init(|| {
        cache.document_evaluations.fetch_add(1, Ordering::Relaxed);
        let below_frame = cache.below_frame(doc, layer.id, below, doc.linear_blending, || {
            composite_below_stack(doc, below, doc.linear_blending, cache)
        });
        Arc::new(render_filtered_frame(doc, &below_frame, op, cache))
    });
}

/// Finds the first visible top-level global filter layer and returns its index plus the cached
/// below-stack composite the layer sits on.
///
/// Proxy preview can then prefill each tile's accumulator with that composite and skip compositing
/// the layers below the filter, which is the largest remaining per-tile cost on a large document.
fn proxy_prefill_start(doc: &CanvasDoc) -> Option<usize> {
    if doc.solo_mask_layer.is_some() {
        return None;
    }
    doc.layers.iter().position(|layer| {
        !layer.clipping_mask
            && layer.visible
            && layer.opacity > 0.0
            && matches!(&layer.kind, LayerKind::Filter(op) if op.needs_full_frame())
    })
}

fn proxy_prefill(doc: &CanvasDoc, cache: &FilterLayerCache) -> Option<(usize, Arc<BelowFrame>)> {
    if matches!(cache.quality(), FilterPreviewQuality::Full) {
        return None;
    }
    let start = proxy_prefill_start(doc)?;
    if start == 0 {
        return None;
    }
    let layer_id = doc.layers[start].id;
    let below = &doc.layers[..start];
    let frame = cache.below_frame(doc, layer_id, below, doc.linear_blending, || {
        composite_below_stack(doc, below, doc.linear_blending, cache)
    });
    Some((start, frame))
}

/// Copies the part of a document-level tile grid covering `req_doc` into a scratch accumulator.
fn fill_scratch_from_grid(grid: &TileGrid, req_doc: PixelRect, dst: &mut [ColorF32]) {
    let w = req_doc.w as usize;
    for coord in req_doc.covered_tiles() {
        let Some(tile) = grid.get_tile(coord) else {
            continue;
        };
        let rect = req_doc.intersect(coord.pixel_rect());
        let (ox, oy) = coord.pixel_origin();
        for y in rect.y..rect.bottom() {
            let row = (y - req_doc.y) as usize * w;
            for x in rect.x..rect.right() {
                dst[row + (x - req_doc.x) as usize] =
                    tile.get_pixel((x - ox) as u32, (y - oy) as u32).to_f32();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adjustments::AdjustmentOp;
    use crate::blend::BlendMode;
    use crate::color::ColorRgba8;
    use crate::filters::FilterOp;
    use crate::layer::PaintTarget;

    #[test]
    fn subrect_matches_full_tile_compositing() {
        let mut doc = CanvasDoc::new_blank("Test", 300, 300, Some(ColorRgba8::WHITE));
        let top_id = doc.add_raster_layer("Top");
        let top = doc.layer_mut(top_id).unwrap();
        top.opacity = 0.5;
        let raster = top.as_raster_mut().unwrap();
        raster.offset_x = 12;
        raster.offset_y = 8;
        raster.tiles.fill_rect(
            PixelRect::new(20, 20, 60, 60),
            ColorRgba8::from_rgba(200, 40, 20, 255),
        );

        let mut full_scratch = CompositorScratch::new();
        let full = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 256, 256),
            &mut full_scratch,
        )
        .to_vec();

        let sub = PixelRect::new(25, 25, 45, 50);
        let mut sub_scratch = CompositorScratch::new();
        let partial = composite_tile_subrect(&doc, TileCoord::new(0, 0), sub, &mut sub_scratch);

        for sy in 0..sub.h as usize {
            for sx in 0..sub.w as usize {
                let fx = sub.x as usize + sx;
                let fy = sub.y as usize + sy;
                let fi = (fy * 256 + fx) * 4;
                let si = (sy * sub.w as usize + sx) * 4;
                assert_eq!(
                    &partial[si..si + 4],
                    &full[fi..fi + 4],
                    "mismatch at ({fx}, {fy})"
                );
            }
        }
    }

    #[test]
    fn srgb_vs_linear_blending_and_mask_clipping() {
        let mut doc = CanvasDoc::new_blank("Blend", 64, 64, Some(ColorRgba8::BLACK));
        let top_id = doc.add_raster_layer("White50");
        let top = doc.layer_mut(top_id).unwrap();
        let raster = top.as_raster_mut().unwrap();
        raster.tiles.fill_rect(
            PixelRect::new(0, 0, 64, 64),
            ColorRgba8::from_rgba(255, 255, 255, 128),
        );
        let mut mask = MaskTileGrid::new(0);
        mask.set_pixel(10, 10, 255);
        top.mask = Some(mask);

        let mut scratch = CompositorScratch::new();
        let out_srgb = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 64, 64),
            &mut scratch,
        )
        .to_vec();

        assert_eq!(&out_srgb[0..4], &[0, 0, 0, 255]);
        let idx10 = (10 * 64 + 10) * 4;
        let srgb_val = out_srgb[idx10];
        assert!(
            srgb_val > 120 && srgb_val < 135,
            "sRGB mid-gray expected, got {srgb_val}"
        );

        doc.linear_blending = true;
        let out_lin = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 64, 64),
            &mut scratch,
        );
        let lin_val = out_lin[idx10];
        assert!(
            lin_val > srgb_val + 40,
            "linear blend ({lin_val}) should differ noticeably from sRGB blend ({srgb_val})"
        );
    }

    #[test]
    fn group_passthrough_vs_isolated_and_nested_group_mask() {
        // Backdrop: mid-gray (128, 128, 128)
        let mut doc = CanvasDoc::new_blank(
            "Groups",
            32,
            32,
            Some(ColorRgba8::from_rgba(128, 128, 128, 255)),
        );
        let outer_id = doc.add_group_layer("Outer");
        let inner_id = doc.add_group_layer("Inner");
        let child_id = doc.add_raster_layer("MultiplyLayer");
        doc.layer_mut(child_id)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 32, 32),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );
        doc.set_layer_blend_mode(child_id, BlendMode::Multiply);

        // PassThrough: Multiply inside groups affects backdrop -> (128, 0, 0)
        let mut scratch = CompositorScratch::new();
        let pass_out = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 32),
            &mut scratch,
        )
        .to_vec();
        assert_eq!(&pass_out[0..4], &[128, 0, 0, 255]);

        // Switch Inner group to isolated Normal -> Multiply applies inside empty group only -> (255, 0, 0)
        doc.set_layer_blend_mode(inner_id, BlendMode::Normal);
        let iso_out = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 32),
            &mut scratch,
        )
        .to_vec();
        assert_eq!(&iso_out[0..4], &[255, 0, 0, 255]);

        // Add a hide-all mask on Outer group with a single revealed pixel at (4, 4).
        doc.add_layer_mask(outer_id, false);
        doc.layer_mut(outer_id)
            .unwrap()
            .mask
            .as_mut()
            .unwrap()
            .set_pixel(4, 4, 255);
        doc.select_layer(outer_id, PaintTarget::LayerMask);

        let masked_out = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 32),
            &mut scratch,
        );
        // Unrevealed pixel (0,0) shows backdrop gray; revealed pixel (4,4) shows red.
        assert_eq!(&masked_out[0..4], &[128, 128, 128, 255]);
        let idx4 = (4 * 32 + 4) * 4;
        assert_eq!(&masked_out[idx4..idx4 + 4], &[255, 0, 0, 255]);
    }

    fn px(bytes: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
        let i = (y * w + x) * 4;
        [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
    }

    #[test]
    fn adjustment_layer_recomposes_live_and_respects_mask_opacity_and_history() {
        let mut doc = CanvasDoc::new_blank(
            "AdjLayer",
            32,
            32,
            Some(ColorRgba8::from_rgba(60, 120, 200, 255)),
        );
        let before = doc.history.entries().len();
        let id = doc.add_adjustment_layer(AdjustmentOp::Invert);
        assert_eq!(
            doc.history.entries().len(),
            before + 1,
            "adding an adjustment layer is exactly one history step"
        );
        assert!(doc.layer(id).is_some_and(|l| l.is_adjustment()));

        let mut scratch = CompositorScratch::new();
        let out = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 32),
            &mut scratch,
        )
        .to_vec();
        assert_eq!(px(&out, 32, 8, 8), [195, 135, 55, 255]);

        // Visibility is live and one step; undo brings the adjustment back.
        let steps = doc.history.entries().len();
        doc.toggle_layer_visible(id);
        assert_eq!(doc.history.entries().len(), steps + 1);
        let hidden = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 32),
            &mut scratch,
        )
        .to_vec();
        assert_eq!(px(&hidden, 32, 8, 8), [60, 120, 200, 255]);
        assert!(doc.undo());

        // Opacity blends the adjusted result over the backdrop rather than replacing it.
        assert!(doc.set_layer_opacity_commit(id, 1.0, 0.5));
        let half = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 32),
            &mut scratch,
        )
        .to_vec();
        let half_px = px(&half, 32, 8, 8);
        assert!(
            (126..=129).contains(&half_px[0]),
            "50% Invert should sit halfway between the backdrop and the inverted color, got {half_px:?}"
        );

        // A hide-all mask with one revealed pixel confines the adjustment to that pixel.
        assert!(doc.add_layer_mask(id, false));
        doc.layer_mut(id)
            .unwrap()
            .mask
            .as_mut()
            .unwrap()
            .set_pixel(4, 4, 255);
        let masked = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 32),
            &mut scratch,
        )
        .to_vec();
        assert_eq!(px(&masked, 32, 8, 8), [60, 120, 200, 255]);
        assert_eq!(px(&masked, 32, 4, 4), [128, 128, 128, 255]);
    }

    #[test]
    fn adjustment_layer_blend_mode_and_edit_history() {
        let mut doc = CanvasDoc::new_blank(
            "AdjBlend",
            32,
            32,
            Some(ColorRgba8::from_rgba(60, 120, 200, 255)),
        );
        let id = doc.add_adjustment_layer(AdjustmentOp::Invert);
        assert!(doc.set_layer_blend_mode(id, BlendMode::Multiply));

        let mut scratch = CompositorScratch::new();
        let out = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 32),
            &mut scratch,
        )
        .to_vec();
        let blended = px(&out, 32, 8, 8);
        assert!(
            blended[0] < 80 && blended[1] < 90 && blended[2] < 80,
            "Multiply against the inverted backdrop should darken, got {blended:?}"
        );

        // Slider-style live changes write no history; the OK commit writes exactly one step.
        let original = doc.layer(id).unwrap().as_adjustment().cloned().unwrap();
        let steps = doc.history.entries().len();
        assert!(doc.set_adjustment_op_live(id, AdjustmentOp::Desaturate));
        assert_eq!(doc.history.entries().len(), steps);
        assert!(doc.commit_adjustment_op(id, &original));
        assert_eq!(doc.history.entries().len(), steps + 1);
        assert!(doc.undo());
        assert_eq!(doc.layer(id).unwrap().as_adjustment(), Some(&original));
    }

    #[test]
    fn proxy_filter_preview_uses_a_reduced_frame_and_full_quality_returns() {
        let mut doc = CanvasDoc::new_blank("ProxyFilter", 512, 512, Some(ColorRgba8::BLACK));
        let base = doc.active_layer_id;
        {
            let tiles = &mut doc.layer_mut(base).unwrap().as_raster_mut().unwrap().tiles;
            for (x, y, r, g, b) in [
                (0, 0, 220, 40, 30),
                (256, 0, 20, 90, 220),
                (0, 256, 240, 220, 40),
                (256, 256, 40, 200, 90),
            ] {
                tiles.fill_rect(
                    PixelRect::new(x, y, 256, 256),
                    ColorRgba8::from_rgba(r, g, b, 255),
                );
            }
        }
        doc.add_filter_layer(FilterOp::Twirl { angle_deg: 120.0 });

        let bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let requests: Vec<(TileCoord, PixelRect)> = bounds
            .covered_tiles()
            .map(|coord| {
                let (ox, oy) = coord.pixel_origin();
                let doc_rect = coord.pixel_rect().intersect(bounds);
                (
                    coord,
                    PixelRect::new(doc_rect.x - ox, doc_rect.y - oy, doc_rect.w, doc_rect.h),
                )
            })
            .collect();

        let full = composite_tiles_parallel(&doc, &requests);
        let proxy = composite_tiles_parallel_with_quality(
            &doc,
            &requests,
            FilterPreviewQuality::Proxy { max_dim: 128 },
        );
        assert_eq!(full.len(), proxy.len());

        let mut differing = 0usize;
        let mut total_diff = 0.0_f64;
        let mut total_px = 0usize;
        for ((_, _, a), (_, _, b)) in full.iter().zip(proxy.iter()) {
            assert!(
                b.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
                "proxy preview must not be blank"
            );
            for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()) {
                let diff = (0..3)
                    .map(|i| (pa[i] as f64 - pb[i] as f64).abs())
                    .sum::<f64>()
                    / 3.0;
                total_diff += diff;
                total_px += 1;
                if diff > 1.0 {
                    differing += 1;
                }
            }
        }
        assert!(
            differing > 0,
            "proxy preview should differ from the full-resolution render"
        );
        let mean_diff = total_diff / total_px as f64;
        assert!(
            mean_diff < 24.0,
            "proxy preview drifted too far from full resolution (mean {mean_diff:.2}/255)"
        );

        // The dialog opens the proxy preview and every exit path returns to full resolution.
        doc.begin_filter_preview();
        assert_eq!(
            doc.filter_preview_quality(),
            FilterPreviewQuality::Proxy {
                max_dim: FILTER_PREVIEW_FALLBACK_DIM
            }
        );
        doc.end_filter_preview();
        assert_eq!(doc.filter_preview_quality(), FilterPreviewQuality::Full);
        let committed = composite_tiles_parallel(&doc, &requests);
        assert_eq!(
            committed, full,
            "after the dialog closes the render must be full resolution again"
        );
    }

    #[test]
    fn full_quality_global_filters_stay_native_above_the_frame_budget() {
        for op in [
            FilterOp::Twirl { angle_deg: 140.0 },
            FilterOp::Pinch { amount: 0.6 },
            FilterOp::Spherize { amount: 0.7 },
            FilterOp::RadialBlur {
                amount: 0.6,
                spin: true,
            },
        ] {
            let mut doc = CanvasDoc::new_blank("NativeBand", 384, 384, Some(ColorRgba8::BLACK));
            let base = doc.active_layer_id;
            {
                let tiles = &mut doc.layer_mut(base).unwrap().as_raster_mut().unwrap().tiles;
                tiles.fill_rect(
                    PixelRect::new(0, 0, 192, 384),
                    ColorRgba8::from_rgba(220, 40, 30, 255),
                );
                tiles.fill_rect(
                    PixelRect::new(192, 0, 192, 384),
                    ColorRgba8::from_rgba(20, 90, 220, 255),
                );
            }
            doc.add_filter_layer(op);

            let bounds = PixelRect::new(0, 0, doc.width, doc.height);
            let requests: Vec<(TileCoord, PixelRect)> = bounds
                .covered_tiles()
                .map(|coord| {
                    let (ox, oy) = coord.pixel_origin();
                    let rect = coord.pixel_rect().intersect(bounds);
                    (
                        coord,
                        PixelRect::new(rect.x - ox, rect.y - oy, rect.w, rect.h),
                    )
                })
                .collect();

            let full = composite_tiles_parallel(&doc, &requests);
            let mut banded = FilterLayerCache::new();
            banded.frame_pixel_budget = 50_000;
            let native = composite_tiles_parallel_with_cache(&doc, &requests, &banded);
            assert_eq!(banded.quality(), FilterPreviewQuality::Full);
            assert_eq!(
                banded.document_evaluations(),
                0,
                "a native band must not build a document-sized filtered frame"
            );
            assert_eq!(banded.below_evaluations(), 1);
            assert_eq!(
                native, full,
                "{op:?} above the frame budget must stay pixel-identical to native full resolution"
            );
            for (_, _, bytes) in &native {
                assert!(
                    bytes.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
                    "{op:?} native band must not be blank"
                );
            }
        }

        // A live preview is allowed to stay proxy, but the preview frame must respect the budget.
        let mut doc = CanvasDoc::new_blank("CappedPreview", 384, 384, Some(ColorRgba8::BLACK));
        let base = doc.active_layer_id;
        let op = FilterOp::Twirl { angle_deg: 140.0 };
        doc.add_filter_layer(op);
        let below = BelowFrame {
            fingerprint: 0,
            grid: Arc::new(doc.layer(base).unwrap().as_raster().unwrap().tiles.clone()),
            proxy: Mutex::new(None),
        };
        let mut preview =
            FilterLayerCache::with_quality(FilterPreviewQuality::Proxy { max_dim: 320 });
        preview.frame_pixel_budget = 50_000;
        match render_filtered_frame(&doc, &below, op, &preview) {
            FilteredFrame::Proxy { width, height, .. } => {
                assert!(
                    width as u64 * height as u64 <= preview.frame_pixel_budget,
                    "preview frame {width}x{height} exceeds the pixel budget"
                );
            }
            FilteredFrame::Full(_) | FilteredFrame::Region { .. } => {
                panic!("expected a proxy preview frame")
            }
        }

        // A preview already at the document's native size is not scaled down by the budget; it
        // takes the same exact per-tile path as a full-quality render.
        let mut native_preview =
            FilterLayerCache::with_quality(FilterPreviewQuality::Proxy { max_dim: 384 });
        native_preview.frame_pixel_budget = 50_000;
        assert!(native_preview.should_band_native_frame(&doc));
    }

    #[test]
    fn persistent_filter_cache_reuses_the_below_stack_across_drag_frames() {
        let mut doc = CanvasDoc::new_blank("PersistentFilter", 512, 512, Some(ColorRgba8::BLACK));
        let base = doc.active_layer_id;
        {
            let tiles = &mut doc.layer_mut(base).unwrap().as_raster_mut().unwrap().tiles;
            tiles.fill_rect(
                PixelRect::new(0, 0, 512, 256),
                ColorRgba8::from_rgba(220, 40, 30, 255),
            );
            tiles.fill_rect(
                PixelRect::new(0, 256, 512, 256),
                ColorRgba8::from_rgba(20, 90, 220, 255),
            );
        }
        let filter = doc.add_filter_layer(FilterOp::Twirl { angle_deg: 30.0 });
        let bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let requests: Vec<(TileCoord, PixelRect)> = bounds
            .covered_tiles()
            .map(|coord| {
                let (ox, oy) = coord.pixel_origin();
                let doc_rect = coord.pixel_rect().intersect(bounds);
                (
                    coord,
                    PixelRect::new(doc_rect.x - ox, doc_rect.y - oy, doc_rect.w, doc_rect.h),
                )
            })
            .collect();

        let mut cache =
            FilterLayerCache::with_quality(FilterPreviewQuality::Proxy { max_dim: 128 });
        let first = composite_tiles_parallel_with_cache(&doc, &requests, &cache);
        assert_eq!(cache.below_evaluations(), 1);
        assert_eq!(cache.document_evaluations(), 1);

        // A slider frame changes only the filter op: the below-stack composite and its proxy
        // downscale are reused, while the filtered frame is rebuilt once.
        doc.set_filter_op_live(filter, FilterOp::Twirl { angle_deg: 120.0 });
        let second = composite_tiles_parallel_with_cache(&doc, &requests, &cache);
        assert_eq!(
            cache.below_evaluations(),
            1,
            "the below stack must survive across drag frames"
        );
        assert_eq!(cache.document_evaluations(), 1);
        assert_ne!(first, second);

        // Editing a layer below the filter invalidates the cached backdrop.
        doc.layer_mut(base).unwrap().opacity = 0.5;
        let _ = composite_tiles_parallel_with_cache(&doc, &requests, &cache);
        assert_eq!(cache.below_evaluations(), 2);

        // Leaving the preview releases the document-sized cache.
        cache.set_quality(FilterPreviewQuality::Full);
        assert_eq!(cache.below_evaluations(), 0);
    }

    #[test]
    fn proxy_size_follows_the_on_screen_document_size() {
        let max_dim = |screen: f32| match FilterPreviewQuality::for_on_screen_size(4096, screen) {
            FilterPreviewQuality::Proxy { max_dim } => max_dim,
            FilterPreviewQuality::Full => panic!("expected proxy quality"),
        };
        assert_eq!(max_dim(0.0), FILTER_PREVIEW_MIN_DIM);
        assert_eq!(max_dim(410.0), 410);
        assert_eq!(max_dim(1024.0), 1024);
        assert_eq!(max_dim(2048.0), 2048);
        assert_eq!(max_dim(4096.0), 4096);
        assert_eq!(
            max_dim(16384.0),
            4096,
            "a preview never upsamples the document"
        );
        assert_eq!(
            FilterPreviewQuality::for_on_screen_size(8192, 16384.0),
            FilterPreviewQuality::Proxy {
                max_dim: FILTER_PREVIEW_MAX_DIM
            },
            "the absolute preview ceiling bounds very large documents"
        );

        // Small documents stay at their own resolution even on a large display.
        assert_eq!(
            FilterPreviewQuality::for_on_screen_size(512, 4096.0),
            FilterPreviewQuality::Proxy { max_dim: 512 }
        );

        // The canvas can update the active preview's proxy size as the zoom changes.
        let mut doc = CanvasDoc::new_blank("ZoomPreview", 512, 512, Some(ColorRgba8::WHITE));
        doc.begin_filter_preview();
        assert_eq!(
            doc.filter_preview_quality(),
            FilterPreviewQuality::Proxy {
                max_dim: FILTER_PREVIEW_FALLBACK_DIM
            }
        );
        doc.set_filter_preview_max_dim(300);
        assert_eq!(
            doc.filter_preview_quality(),
            FilterPreviewQuality::Proxy { max_dim: 300 }
        );
        doc.end_filter_preview();
        doc.set_filter_preview_max_dim(300);
        assert_eq!(doc.filter_preview_quality(), FilterPreviewQuality::Full);
    }

    #[test]
    fn eager_global_filter_warm_matches_lazy_tile_compositing() {
        fn assert_batch_matches_per_tile(doc: &CanvasDoc) {
            let bounds = PixelRect::new(0, 0, doc.width, doc.height);
            let requests: Vec<(TileCoord, PixelRect)> = bounds
                .covered_tiles()
                .map(|coord| {
                    let rect = coord.pixel_rect().intersect(bounds);
                    let (ox, oy) = coord.pixel_origin();
                    (
                        coord,
                        PixelRect::new(rect.x - ox, rect.y - oy, rect.w, rect.h),
                    )
                })
                .collect();
            let batch = composite_tiles_parallel(doc, &requests);
            let mut scratch = CompositorScratch::new();
            for (idx, &(coord, local)) in requests.iter().enumerate() {
                let lazy = composite_tile_subrect(doc, coord, local, &mut scratch);
                assert_eq!(
                    batch[idx].2.as_slice(),
                    lazy,
                    "eagerly warmed filter must match the lazy below stack at {coord:?}"
                );
            }
        }

        // A global filter inside a pass-through group under another global filter: warming the
        // inner filter before the outer one must use the same below stack the compositor uses.
        let mut nested = CanvasDoc::new_blank(
            "WarmNested",
            300,
            300,
            Some(ColorRgba8::from_rgba(30, 60, 90, 255)),
        );
        let group = nested.add_group_layer("Group");
        nested.active_layer_id = group;
        let inner = nested.add_raster_layer("Inner");
        nested
            .layer_mut(inner)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 150, 150),
                ColorRgba8::from_rgba(240, 120, 20, 255),
            );
        nested.add_filter_layer(FilterOp::Twirl { angle_deg: 45.0 });
        nested.layers.push(Layer::new_filter(
            LayerId(9999),
            "Upper",
            FilterOp::Pinch { amount: 0.3 },
        ));
        assert_batch_matches_per_tile(&nested);

        // A clipped global filter is evaluated against the base layer, not against the layers
        // immediately below it in the list; the warm pass must use the same below stack.
        let mut clipped = CanvasDoc::new_blank(
            "WarmClipped",
            300,
            300,
            Some(ColorRgba8::from_rgba(40, 160, 80, 255)),
        );
        let base = clipped.add_raster_layer("Base");
        clipped
            .layer_mut(base)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 300, 300),
                ColorRgba8::from_rgba(200, 60, 30, 255),
            );
        let lower = clipped.add_filter_layer(FilterOp::Twirl { angle_deg: 30.0 });
        clipped.layer_mut(lower).unwrap().clipping_mask = true;
        clipped.add_filter_layer(FilterOp::Pinch { amount: 0.3 });
        assert_batch_matches_per_tile(&clipped);
    }

    #[test]
    fn global_filter_layer_document_work_is_bounded_per_batch() {
        // A global-geometry filter layer (Twirl, Pinch, Spherize, Radial Blur) reads the whole
        // frame, so every tile request used to re-composite and re-filter the document. The
        // document-level result is now computed once per batch and sampled per tile.
        let mut doc = CanvasDoc::new_blank("GlobalPerf", 512, 512, Some(ColorRgba8::BLACK));
        let base = doc.active_layer_id;
        {
            let tiles = &mut doc.layer_mut(base).unwrap().as_raster_mut().unwrap().tiles;
            for y in 0..4 {
                for x in 0..4 {
                    let color = if (x + y) % 2 == 0 {
                        ColorRgba8::from_rgba(220, 40, 30, 255)
                    } else {
                        ColorRgba8::from_rgba(20, 90, 220, 255)
                    };
                    tiles.fill_rect(PixelRect::new(x * 128, y * 128, 128, 128), color);
                }
            }
        }
        doc.add_filter_layer(FilterOp::Twirl { angle_deg: 120.0 });

        let bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let requests: Vec<(TileCoord, PixelRect)> = bounds
            .covered_tiles()
            .map(|coord| {
                let (ox, oy) = coord.pixel_origin();
                let doc_rect = coord.pixel_rect().intersect(bounds);
                (
                    coord,
                    PixelRect::new(doc_rect.x - ox, doc_rect.y - oy, doc_rect.w, doc_rect.h),
                )
            })
            .collect();
        // Previous behaviour: every tile request evaluates the whole document on its own.
        let mut scratch = CompositorScratch::new();
        let started = std::time::Instant::now();
        let per_tile: Vec<Vec<u8>> = requests
            .iter()
            .map(|&(coord, local)| {
                composite_tile_subrect(&doc, coord, local, &mut scratch).to_vec()
            })
            .collect();
        let per_tile_elapsed = started.elapsed();

        // One cache for the whole batch: one document-level evaluation, sampled per tile.
        let cache = FilterLayerCache::new();
        let started = std::time::Instant::now();
        let cached: Vec<Vec<u8>> = requests
            .iter()
            .map(|&(coord, local)| {
                composite_tile_subrect_with_cache(&doc, coord, local, &mut scratch, &cache).to_vec()
            })
            .collect();
        let cached_elapsed = started.elapsed();

        let started = std::time::Instant::now();
        let parallel = composite_tiles_parallel(&doc, &requests);
        let parallel_elapsed = started.elapsed();

        println!(
            "global filter layer, {}x{} in {} tiles: per-tile {} ms, one cache {} ms, rayon batch {} ms",
            doc.width,
            doc.height,
            requests.len(),
            per_tile_elapsed.as_millis(),
            cached_elapsed.as_millis(),
            parallel_elapsed.as_millis()
        );
        assert_eq!(cache.document_evaluations(), 1);
        assert_eq!(per_tile, cached);
        let parallel: Vec<Vec<u8>> = parallel.into_iter().map(|(_, _, bytes)| bytes).collect();
        assert_eq!(per_tile, parallel);
    }

    #[test]
    fn filter_layer_global_geometry_is_tile_consistent() {
        // Mosaic, warp and vignette derive their geometry from the whole frame, not from the
        // requested tile. A filter layer must therefore produce identical pixels for a full
        // request and for two half-width requests.
        for op in [
            FilterOp::PixelateMosaic { cell_size: 8 },
            FilterOp::Twirl { angle_deg: 90.0 },
            FilterOp::Pinch { amount: 0.6 },
            FilterOp::Spherize { amount: 0.6 },
            FilterOp::RadialBlur {
                amount: 20.0,
                spin: false,
            },
            FilterOp::Vignette {
                amount: -0.8,
                midpoint: 0.4,
            },
        ] {
            let mut doc = CanvasDoc::new_blank("GlobalFilter", 64, 64, Some(ColorRgba8::BLACK));
            let base = doc.active_layer_id;
            doc.layer_mut(base)
                .unwrap()
                .as_raster_mut()
                .unwrap()
                .tiles
                .fill_rect(PixelRect::new(0, 0, 32, 32), ColorRgba8::WHITE);
            doc.add_filter_layer(op);

            let mut scratch = CompositorScratch::new();
            let full = composite_tile_subrect(
                &doc,
                TileCoord::new(0, 0),
                PixelRect::new(0, 0, 64, 64),
                &mut scratch,
            )
            .to_vec();
            let left = composite_tile_subrect(
                &doc,
                TileCoord::new(0, 0),
                PixelRect::new(0, 0, 32, 64),
                &mut scratch,
            )
            .to_vec();
            let right = composite_tile_subrect(
                &doc,
                TileCoord::new(0, 0),
                PixelRect::new(32, 0, 32, 64),
                &mut scratch,
            )
            .to_vec();
            for y in 0..64 {
                for x in 0..32 {
                    assert_eq!(
                        px(&left, 32, x, y),
                        px(&full, 64, x, y),
                        "{op:?} left half ({x},{y})"
                    );
                    assert_eq!(
                        px(&right, 32, x, y),
                        px(&full, 64, x + 32, y),
                        "{op:?} right half ({x},{y})"
                    );
                }
            }
        }
    }

    #[test]
    fn filter_layer_recomposes_live_tile_consistently_and_respects_mask() {
        let mut doc = CanvasDoc::new_blank("FilterLayer", 64, 64, Some(ColorRgba8::BLACK));
        let base = doc.active_layer_id;
        doc.layer_mut(base)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(PixelRect::new(32, 0, 32, 64), ColorRgba8::WHITE);

        let steps = doc.history.entries().len();
        let fid = doc.add_filter_layer(FilterOp::GaussianBlur { radius: 4.0 });
        assert_eq!(doc.history.entries().len(), steps + 1);
        assert!(doc.layer(fid).is_some_and(|l| l.is_filter()));

        let mut scratch = CompositorScratch::new();
        let full = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 64, 64),
            &mut scratch,
        )
        .to_vec();
        assert_eq!(px(&full, 64, 0, 32), [0, 0, 0, 255]);
        assert_eq!(px(&full, 64, 63, 32), [255, 255, 255, 255]);
        let edge = px(&full, 64, 31, 32);
        assert!(
            (40..=215).contains(&edge[0]),
            "Gaussian blur should soften the centre edge, got {edge:?}"
        );

        // Two half-width requests must produce exactly the same pixels as one full request:
        // the filter halo may not leave a seam at the tile boundary.
        let left = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 32, 64),
            &mut scratch,
        )
        .to_vec();
        let right = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(32, 0, 32, 64),
            &mut scratch,
        )
        .to_vec();
        for y in 0..64 {
            for x in 0..32 {
                assert_eq!(
                    px(&left, 32, x, y),
                    px(&full, 64, x, y),
                    "left half ({x},{y})"
                );
                assert_eq!(
                    px(&right, 32, x, y),
                    px(&full, 64, x + 32, y),
                    "right half ({x},{y})"
                );
            }
        }

        // Hiding the filter restores the untouched step edge.
        assert!(doc.toggle_layer_visible(fid));
        let hidden = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 64, 64),
            &mut scratch,
        )
        .to_vec();
        assert_eq!(px(&hidden, 64, 31, 32), [0, 0, 0, 255]);
        assert_eq!(px(&hidden, 64, 32, 32), [255, 255, 255, 255]);
        assert!(doc.undo());

        // Masking the filter layer limits where the filtered result is composited.
        assert!(doc.add_layer_mask(fid, false));
        doc.layer_mut(fid)
            .unwrap()
            .mask
            .as_mut()
            .unwrap()
            .set_pixel(32, 32, 255);
        let masked = composite_tile_subrect(
            &doc,
            TileCoord::new(0, 0),
            PixelRect::new(0, 0, 64, 64),
            &mut scratch,
        )
        .to_vec();
        assert_eq!(px(&masked, 64, 40, 40), [255, 255, 255, 255]);
        let revealed = px(&masked, 64, 32, 32);
        assert!(
            (40..=215).contains(&revealed[0]),
            "revealed mask pixel should keep the blurred edge, got {revealed:?}"
        );
    }
}
