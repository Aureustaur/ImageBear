//! Tiled GPU texture cache that composites and uploads only visible dirty tiles/rects.

use std::collections::{HashMap, HashSet};

use editor_core::{
    CanvasDoc, FilterLayerCache, FilterPreviewQuality, Layer, LayerId, LayerKind, PixelRect,
    TILE_SIZE, TileCoord, composite_tiles_parallel_with_cache,
};
use egui::{ColorImage, TextureFilter, TextureHandle, TextureOptions, TextureWrapMode};

/// Default soft cap for cached tile textures: 256 MiB, or 1024 full-size 256x256 tiles.
pub const DEFAULT_TILE_TEXTURE_BUDGET_BYTES: usize = 256 * 1024 * 1024;

struct TileTexture {
    handle: TextureHandle,
    width: u32,
    height: u32,
    filter: TextureFilter,
    /// Frame number of the last sync that used this tile, for LRU eviction.
    last_used: u64,
}

impl TileTexture {
    fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

/// Manages per-tile `egui::TextureHandle` instances and the transparency checkerboard.
pub struct CanvasTextureCache {
    tiles: HashMap<TileCoord, TileTexture>,
    /// Sum of `TileTexture::bytes()` for every cached tile, kept in step with `tiles`.
    tile_bytes: usize,
    /// Soft cap for tile textures. Tiles the current frame needs are never evicted, so a
    /// viewport larger than the budget can temporarily exceed it.
    budget_bytes: usize,
    /// Monotonic frame counter used to stamp tile usage for LRU eviction.
    frame: u64,
    checkerboard: Option<TextureHandle>,
    quick_mask: Option<QuickMaskTexture>,
    doc_dims: (u32, u32),
    /// Kept across repaints so a live global-filter drag reuses the below-stack composite and its
    /// proxy downscale instead of rebuilding the whole document every frame.
    filter_cache: FilterLayerCache,
}

struct QuickMaskTexture {
    revision: u64,
    width: u32,
    height: u32,
    handle: TextureHandle,
}

impl Default for CanvasTextureCache {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasTextureCache {
    pub fn new() -> Self {
        let mut cache = Self {
            tiles: HashMap::new(),
            tile_bytes: 0,
            budget_bytes: 0,
            frame: 0,
            checkerboard: None,
            quick_mask: None,
            doc_dims: (0, 0),
            filter_cache: FilterLayerCache::new(),
        };
        cache.set_budget(DEFAULT_TILE_TEXTURE_BUDGET_BYTES);
        cache
    }

    /// Releases cached document-sized filter backdrops, e.g. when the active tab or dialog
    /// changes and the old preview can no longer be reused.
    pub fn clear_filter_cache(&mut self) {
        self.filter_cache = FilterLayerCache::new();
    }

    /// Sets the soft memory cap for cached tile textures.
    pub fn set_budget(&mut self, bytes: usize) {
        self.budget_bytes = bytes;
    }

    /// Bytes currently held by cached tile textures. The checkerboard, Quick Mask overlay and
    /// filter backdrop cache are deliberately excluded: they are document-sized or fixed and are
    /// never evicted.
    #[inline]
    pub fn memory_bytes(&self) -> usize {
        self.tile_bytes
    }

    /// Drops least-recently-used tiles outside `needed` until the cache fits its budget.
    /// Returns the number of textures released.
    pub fn evict_to_budget(&mut self, needed: &HashSet<TileCoord>) -> usize {
        if self.memory_bytes() <= self.budget_bytes {
            return 0;
        }
        let mut candidates: Vec<(TileCoord, u64)> = self
            .tiles
            .iter()
            .filter(|(coord, _)| !needed.contains(coord))
            .map(|(coord, tile)| (*coord, tile.last_used))
            .collect();
        candidates.sort_by_key(|&(_, last_used)| last_used);

        let mut evicted = 0;
        for (coord, _) in candidates {
            if self.memory_bytes() <= self.budget_bytes {
                break;
            }
            if let Some(tile) = self.tiles.remove(&coord) {
                self.tile_bytes = self.tile_bytes.saturating_sub(tile.bytes());
                evicted += 1;
            }
        }
        evicted
    }

    /// Stamps every visible tile as used this frame, then evicts cold tiles above the budget.
    /// Visible tiles are never evicted even when they alone exceed the budget.
    fn touch_and_evict(
        &mut self,
        visible_coords: &[TileCoord],
        visible_set: &HashSet<TileCoord>,
        frame: u64,
    ) {
        for coord in visible_coords {
            if let Some(tile) = self.tiles.get_mut(coord) {
                tile.last_used = frame;
            }
        }
        self.evict_to_budget(visible_set);
    }

    /// Returns the repeating 16x16 transparency checkerboard texture.
    pub fn checkerboard_texture(&mut self, ctx: &egui::Context) -> &TextureHandle {
        self.checkerboard.get_or_insert_with(|| {
            let size = 16;
            let mut rgba = vec![0_u8; size * size * 4];
            for y in 0..size {
                for x in 0..size {
                    let light = ((x / 8) + (y / 8)) % 2 == 0;
                    let v = if light { 210_u8 } else { 170_u8 };
                    let i = (y * size + x) * 4;
                    rgba[i] = v;
                    rgba[i + 1] = v;
                    rgba[i + 2] = v;
                    rgba[i + 3] = 255;
                }
            }
            let img = ColorImage::from_rgba_unmultiplied([size, size], &rgba);
            ctx.load_texture(
                "photobear_checkerboard",
                img,
                TextureOptions {
                    magnification: TextureFilter::Nearest,
                    minification: TextureFilter::Nearest,
                    wrap_mode: TextureWrapMode::Repeat,
                    ..Default::default()
                },
            )
        })
    }

    /// Builds or reuses the red Quick Mask overlay. The texture is capped at 1024px on its long
    /// edge and stretched over the canvas; only the unselected part of `doc.selection` is tinted.
    pub fn quick_mask_texture(
        &mut self,
        ctx: &egui::Context,
        doc: &CanvasDoc,
    ) -> Option<&TextureHandle> {
        if !doc.quick_mask_active {
            return None;
        }
        let revision = doc.selection.revision();
        if self.quick_mask.as_ref().is_some_and(|cached| {
            cached.revision == revision && cached.width == doc.width && cached.height == doc.height
        }) {
            return self.quick_mask.as_ref().map(|cached| &cached.handle);
        }

        let scale = (1024.0 / doc.width.max(doc.height).max(1) as f32).min(1.0);
        let tw = (doc.width as f32 * scale).round().max(1.0) as u32;
        let th = (doc.height as f32 * scale).round().max(1.0) as u32;
        let mut rgba = vec![0_u8; tw as usize * th as usize * 4];
        for y in 0..th {
            let sy = ((y as f32 + 0.5) * doc.height as f32 / th as f32) as i32;
            for x in 0..tw {
                let sx = ((x as f32 + 0.5) * doc.width as f32 / tw as f32) as i32;
                let unselected = 255 - doc.selection.sample(sx, sy) as u32;
                let alpha = (unselected * 140 / 255) as u8;
                let idx = (y as usize * tw as usize + x as usize) * 4;
                rgba[idx] = 235;
                rgba[idx + 1] = 55;
                rgba[idx + 2] = 55;
                rgba[idx + 3] = alpha;
            }
        }
        let image = ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], &rgba);
        let opts = TextureOptions {
            magnification: TextureFilter::Linear,
            minification: TextureFilter::Linear,
            wrap_mode: TextureWrapMode::ClampToEdge,
            ..Default::default()
        };
        if let Some(cached) = self.quick_mask.as_mut() {
            cached.handle.set(image, opts);
            cached.revision = revision;
            cached.width = doc.width;
            cached.height = doc.height;
        } else {
            self.quick_mask = Some(QuickMaskTexture {
                revision,
                width: doc.width,
                height: doc.height,
                handle: ctx.load_texture("photobear_quick_mask", image, opts),
            });
        }
        self.quick_mask.as_ref().map(|cached| &cached.handle)
    }

    /// Synchronizes only `visible_coords`, compositing dirty tiles/rects in parallel
    /// and uploading either a full tile or a `set_partial` sub-rectangle.
    pub fn sync_visible_tiles(
        &mut self,
        ctx: &egui::Context,
        doc: &mut CanvasDoc,
        visible_coords: &[TileCoord],
        use_nearest: bool,
        on_screen_long: f32,
    ) {
        if self.doc_dims != (doc.width, doc.height) {
            self.tiles.clear();
            self.tile_bytes = 0;
            self.doc_dims = (doc.width, doc.height);
            self.filter_cache = FilterLayerCache::new();
        }
        self.frame = self.frame.wrapping_add(1);
        let frame = self.frame;

        // Follow the document's on-screen size: zoomed-in previews get a sharper proxy frame,
        // zoomed-out ones a smaller, faster one. The document only accepts this while a filter
        // dialog preview is active, and marks the canvas dirty when the size changes.
        let doc_long = doc.width.max(doc.height).max(1);
        if let FilterPreviewQuality::Proxy { max_dim } =
            FilterPreviewQuality::for_on_screen_size(doc_long, on_screen_long)
        {
            doc.set_filter_preview_max_dim(max_dim);
        }
        let quality = doc.filter_preview_quality();
        self.filter_cache.set_quality(quality);

        let target_filter = if use_nearest {
            TextureFilter::Nearest
        } else {
            TextureFilter::Linear
        };
        let tex_opts = TextureOptions {
            magnification: target_filter,
            minification: TextureFilter::Linear,
            wrap_mode: TextureWrapMode::ClampToEdge,
            ..Default::default()
        };

        // Always consume dirty notifications for visible tiles so they don't stay stale.
        let dirty_map: HashMap<TileCoord, PixelRect> = doc
            .dirty
            .take_for_tiles(visible_coords, doc.width, doc.height)
            .into_iter()
            .collect();

        // Off-screen tiles stay cached as LRU data: scrolling back reuses them, and any edit made
        // while they were out of view is still queued in `doc.dirty` for the next sync. The memory
        // budget below releases the coldest textures instead of dropping everything off-screen.
        let visible_set: HashSet<TileCoord> = visible_coords.iter().copied().collect();

        let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let mut full_uploads = Vec::new();
        let mut partial_uploads = Vec::new();

        for &coord in visible_coords {
            let tile_doc = coord.pixel_rect().intersect(doc_bounds);
            if tile_doc.is_empty() {
                continue;
            }
            let expected_w = tile_doc.w;
            let expected_h = tile_doc.h;

            let needs_full = match self.tiles.get(&coord) {
                None => true,
                Some(entry) => {
                    entry.width != expected_w
                        || entry.height != expected_h
                        || entry.filter != target_filter
                }
            };

            if needs_full {
                full_uploads.push((coord, PixelRect::new(0, 0, expected_w, expected_h)));
            } else if let Some(&local_rect) = dirty_map.get(&coord) {
                partial_uploads.push((coord, local_rect));
            }
        }

        let mut all_requests = Vec::with_capacity(full_uploads.len() + partial_uploads.len());
        all_requests.extend(full_uploads.iter().copied());
        all_requests.extend(partial_uploads.iter().copied());

        if all_requests.is_empty() {
            self.touch_and_evict(visible_coords, &visible_set, frame);
            return;
        }

        let results = composite_tiles_parallel_with_cache(doc, &all_requests, &self.filter_cache);
        let full_count = full_uploads.len();

        for (idx, (coord, local_rect, bytes)) in results.into_iter().enumerate() {
            if bytes.is_empty() {
                continue;
            }
            let img = ColorImage::from_rgba_unmultiplied(
                [local_rect.w as usize, local_rect.h as usize],
                &bytes,
            );
            if idx < full_count {
                let name = format!("tile_{}_{}", coord.tx, coord.ty);
                let handle = ctx.load_texture(name, img, tex_opts);
                let tile_bytes = local_rect.w as usize * local_rect.h as usize * 4;
                let tile = TileTexture {
                    handle,
                    width: local_rect.w,
                    height: local_rect.h,
                    filter: target_filter,
                    last_used: frame,
                };
                if let Some(previous) = self.tiles.insert(coord, tile) {
                    self.tile_bytes = self.tile_bytes.saturating_sub(previous.bytes());
                }
                self.tile_bytes += tile_bytes;
            } else if let Some(entry) = self.tiles.get_mut(&coord) {
                entry.handle.set_partial(
                    [local_rect.x as usize, local_rect.y as usize],
                    img,
                    tex_opts,
                );
            }
        }

        self.touch_and_evict(visible_coords, &visible_set, frame);
    }

    pub fn get_texture(&self, coord: TileCoord) -> Option<&TextureHandle> {
        self.tiles.get(&coord).map(|t| &t.handle)
    }

    pub fn cached_tile_count(&self) -> usize {
        self.tiles.len()
    }
}

/// Computes the exact document-space rectangle of tile `coord` clamped to `doc_w x doc_h`.
pub fn clamped_tile_doc_rect(coord: TileCoord, doc_w: u32, doc_h: u32) -> PixelRect {
    let (ox, oy) = coord.pixel_origin();
    let w = (doc_w as i32 - ox).clamp(0, TILE_SIZE as i32) as u32;
    let h = (doc_h as i32 - oy).clamp(0, TILE_SIZE as i32) as u32;
    PixelRect::new(ox, oy, w, h)
}

/// Manages live miniature thumbnails for Layer rows (`36x26`) and the Navigator minimap (`180x120`).
#[derive(Default)]
pub struct ThumbnailCache {
    pub layer_thumbs: HashMap<LayerId, TextureHandle>,
    pub nav_thumb: Option<TextureHandle>,
    last_gen: u64,
}

fn collect_non_group_ids(layers: &[Layer], out: &mut Vec<LayerId>) {
    for l in layers {
        if let LayerKind::Group(g) = &l.kind {
            collect_non_group_ids(&g.children, out);
        } else if !l.is_adjustment() && !l.is_filter() {
            // Effect layers have no pixels of their own; the layer row draws their kind icon.
            out.push(l.id);
        }
    }
}

impl ThumbnailCache {
    pub fn sync_if_needed(&mut self, ctx: &egui::Context, doc: &CanvasDoc, current_gen: u64) {
        let rev = current_gen.max(1);
        if self.last_gen == rev && self.nav_thumb.is_some() {
            return;
        }
        self.last_gen = rev;

        let tex_opts = TextureOptions {
            magnification: TextureFilter::Linear,
            minification: TextureFilter::Linear,
            wrap_mode: TextureWrapMode::ClampToEdge,
            ..Default::default()
        };

        let (nw, nh, nbytes) = doc.render_composite_thumbnail_rgba8(180, 120);
        let nimg = ColorImage::from_rgba_unmultiplied([nw as usize, nh as usize], &nbytes);
        if let Some(h) = self.nav_thumb.as_mut() {
            h.set(nimg, tex_opts);
        } else {
            self.nav_thumb = Some(ctx.load_texture("photobear_nav_thumb", nimg, tex_opts));
        }

        let mut ids = Vec::new();
        collect_non_group_ids(&doc.layers, &mut ids);
        self.layer_thumbs.retain(|id, _| ids.contains(id));

        for id in ids {
            let (tw, th, bytes) = doc.render_layer_thumbnail_rgba8(id, 36, 26);
            let img = ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], &bytes);
            if let Some(h) = self.layer_thumbs.get_mut(&id) {
                h.set(img, tex_opts);
            } else {
                let name = format!("photobear_layer_thumb_{}", id.0);
                self.layer_thumbs
                    .insert(id, ctx.load_texture(name, img, tex_opts));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile_texture(
        ctx: &egui::Context,
        coord: TileCoord,
        size: u32,
        last_used: u64,
    ) -> TileTexture {
        let image = ColorImage::from_rgba_unmultiplied(
            [size as usize, size as usize],
            &vec![0_u8; size as usize * size as usize * 4],
        );
        let handle = ctx.load_texture(
            format!("test_tile_{}_{}", coord.tx, coord.ty),
            image,
            TextureOptions {
                magnification: TextureFilter::Nearest,
                minification: TextureFilter::Nearest,
                ..Default::default()
            },
        );
        TileTexture {
            handle,
            width: size,
            height: size,
            filter: TextureFilter::Nearest,
            last_used,
        }
    }

    fn insert(cache: &mut CanvasTextureCache, coord: TileCoord, tile: TileTexture) {
        let bytes = tile.bytes();
        if let Some(previous) = cache.tiles.insert(coord, tile) {
            cache.tile_bytes = cache.tile_bytes.saturating_sub(previous.bytes());
        }
        cache.tile_bytes += bytes;
    }

    #[test]
    fn eviction_releases_least_recently_used_tiles_and_keeps_needed_ones() {
        let ctx = egui::Context::default();
        let mut cache = CanvasTextureCache::new();
        let coords = [
            TileCoord::new(0, 0),
            TileCoord::new(1, 0),
            TileCoord::new(2, 0),
            TileCoord::new(3, 0),
        ];
        for (i, coord) in coords.iter().enumerate() {
            insert(
                &mut cache,
                *coord,
                tile_texture(&ctx, *coord, 4, i as u64 + 1),
            );
        }
        assert_eq!(cache.memory_bytes(), 4 * 64);

        cache.set_budget(2 * 64);
        let needed: HashSet<TileCoord> = [coords[0], coords[3]].into_iter().collect();
        assert_eq!(cache.evict_to_budget(&needed), 2);

        assert_eq!(cache.memory_bytes(), 128);
        assert!(cache.tiles.contains_key(&coords[0]));
        assert!(cache.tiles.contains_key(&coords[3]));
        assert!(!cache.tiles.contains_key(&coords[1]));
        assert!(!cache.tiles.contains_key(&coords[2]));
    }

    #[test]
    fn needed_tiles_are_kept_even_when_they_exceed_the_budget() {
        let ctx = egui::Context::default();
        let mut cache = CanvasTextureCache::new();
        let coords = [TileCoord::new(0, 0), TileCoord::new(1, 0)];
        for coord in coords {
            insert(&mut cache, coord, tile_texture(&ctx, coord, 4, 1));
        }
        cache.set_budget(0);

        let needed: HashSet<TileCoord> = coords.into_iter().collect();
        assert_eq!(cache.evict_to_budget(&needed), 0);
        assert_eq!(cache.tiles.len(), 2);
        assert_eq!(cache.memory_bytes(), 2 * 64);
    }
}
