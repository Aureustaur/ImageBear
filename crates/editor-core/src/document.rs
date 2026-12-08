//! Top-level CanvasDoc state, hierarchical layer tree ops, masks, guides, history, and raster I/O.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use image::{DynamicImage, ImageDecoder, ImageFormat, RgbaImage};

use crate::adjustments::AdjustmentOp;
use crate::animation::{AnimationFrame, AnimationLoop, AnimationTimeline};
use crate::blend::BlendMode;
use crate::clipboard::{ImageClipboard, PasteMode};
use crate::color::{BitDepth, ColorRgba8};
use crate::compositor::{
    CompositorScratch, FILTER_PREVIEW_FALLBACK_DIM, FilterLayerCache, FilterPreviewQuality,
    composite_tile_subrect_with_cache,
};
use crate::filters::FilterOp;
use crate::history::{HistoryAction, HistoryEntry, HistoryStack, LayerMaskDiff, LayerTileDiff};
use crate::icc::IccProfile;
use crate::io::write_file_atomic;
use crate::layer::{Layer, LayerId, LayerKind, PaintTarget, RasterLayer, SmartObjectLayer};
use crate::selection::{MarqueeMode, SelectionMask, SelectionOp, composite_doc_rect};
use crate::text::TextLayer;
use crate::tile::{DirtyRegion, MaskTileGrid, PixelRect, TILE_SIZE, TileCoord, TileGrid};
use crate::tools::{BrushSettings, StrokeMode, StrokeSession};
use crate::transform::{
    Anchor9, FreeTransformQuad, ResampleFilter, crop_raster_layer, crop_rotated_raster_layer,
    layer_content_bounds, raster_non_empty_bounds, resize_mask_grid, resize_tile_grid_rgba,
    tiles_non_empty_bounds, transform_raster_layer, transform_smart_object, translate_layer_tree,
};
use crate::vector::{
    Affine2D, VectorContent, VectorLayer, VectorPath, path_to_selection_mask,
    sample_vector_path_points,
};

fn upgrade_layer_tiles(layer: &mut Layer) {
    match &mut layer.kind {
        LayerKind::Raster(r) => r.tiles.upgrade_to_16(),
        LayerKind::Group(g) => {
            for child in &mut g.children {
                upgrade_layer_tiles(child);
            }
        }
        LayerKind::Vector(v) => v.cached_tiles.upgrade_to_16(),
        LayerKind::Text(t) => t.cached_tiles.upgrade_to_16(),
        LayerKind::SmartObject(s) => {
            s.cached_tiles.upgrade_to_16();
            s.source.tiles.upgrade_to_16();
        }
        LayerKind::Adjustment(_) | LayerKind::Filter(_) => {}
    }
}

/// Whole-canvas orientation change (Image > Rotate Canvas / Flip Canvas).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasTransform {
    Rotate90CW,
    Rotate90CCW,
    Rotate180,
    FlipHorizontal,
    FlipVertical,
}

impl CanvasTransform {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rotate90CW => "Rotate 90° CW",
            Self::Rotate90CCW => "Rotate 90° CCW",
            Self::Rotate180 => "Rotate 180°",
            Self::FlipHorizontal => "Flip Canvas Horizontal",
            Self::FlipVertical => "Flip Canvas Vertical",
        }
    }

    /// `true` when the transform swaps the document's width and height.
    pub const fn swaps_axes(self) -> bool {
        matches!(self, Self::Rotate90CW | Self::Rotate90CCW)
    }

    /// Maps a document pixel to its destination pixel for a `(w, h)` source canvas.
    pub fn map_pixel(self, w: u32, h: u32, x: i32, y: i32) -> (i32, i32) {
        let (w, h) = (w as i32, h as i32);
        match self {
            Self::Rotate90CW => (h - 1 - y, x),
            Self::Rotate90CCW => (y, w - 1 - x),
            Self::Rotate180 => (w - 1 - x, h - 1 - y),
            Self::FlipHorizontal => (w - 1 - x, y),
            Self::FlipVertical => (x, h - 1 - y),
        }
    }

    /// Affine mapping of continuous document coordinates into the transformed canvas.
    pub fn affine(self, w: u32, h: u32) -> Affine2D {
        let (w, h) = (w as f32, h as f32);
        match self {
            Self::Rotate90CW => Affine2D {
                sx: 0.0,
                kx: -1.0,
                tx: h,
                ky: 1.0,
                sy: 0.0,
                ty: 0.0,
            },
            Self::Rotate90CCW => Affine2D {
                sx: 0.0,
                kx: 1.0,
                tx: 0.0,
                ky: -1.0,
                sy: 0.0,
                ty: w,
            },
            Self::Rotate180 => Affine2D {
                sx: -1.0,
                kx: 0.0,
                tx: w,
                ky: 0.0,
                sy: -1.0,
                ty: h,
            },
            Self::FlipHorizontal => Affine2D {
                sx: -1.0,
                kx: 0.0,
                tx: w,
                ky: 0.0,
                sy: 1.0,
                ty: 0.0,
            },
            Self::FlipVertical => Affine2D {
                sx: 1.0,
                kx: 0.0,
                tx: 0.0,
                ky: 0.0,
                sy: -1.0,
                ty: h,
            },
        }
    }
}

/// Orientation of a canvas snap guide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideAxis {
    Horizontal,
    Vertical,
}

/// Draggable canvas guide line measured in document pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    pub id: u64,
    pub axis: GuideAxis,
    pub position: f32,
}

/// A named selection stored on the document (Select > Save/Load Selection).
#[derive(Clone, Debug)]
pub struct SavedSelection {
    pub name: String,
    pub selection: SelectionMask,
}

/// A named resolution-independent path stored in the Paths panel. Coordinates are in document
/// space, with `transform` applying the same affine used by the source vector layer.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedPath {
    pub name: String,
    pub path: VectorPath,
    pub transform: Affine2D,
}

/// How a Layers-pane click changes the selected-layer set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerSelectionMode {
    /// Select only the clicked layer.
    Replace,
    /// Add the clicked layer, or remove it when it is already selected.
    Toggle,
    /// Select every visible row between the anchor and the clicked layer.
    Extend,
}

/// Which edge or center of the selection's combined bounds layers align to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerAlign {
    Left,
    CenterHorizontal,
    Right,
    Top,
    MiddleVertical,
    Bottom,
}

/// Axis used when spacing selected layers evenly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerDistribute {
    Horizontal,
    Vertical,
}

/// Core multi-layer raster document model with hierarchical groups and layer masks.
#[derive(Clone, Debug)]
pub struct CanvasDoc {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Canonical raster precision. 8-bit tiles remain compact; 16-bit tiles keep full samples.
    pub bit_depth: BitDepth,
    pub dpi: f32,
    /// Uses sRGB `f32` blending by default (`false`) for `.psd` parity;
    /// `true` enables linear-light blending via IEC sRGB transfer.
    pub linear_blending: bool,
    pub layers: Vec<Layer>,
    pub active_layer_id: LayerId,
    /// Layers highlighted in the Layers pane. Always normalized to include the active layer.
    pub selected_layer_ids: Vec<LayerId>,
    /// Deletion lock for the conventional bottom `Background` layer. Unlocking leaves the
    /// layer name and position untouched so it can be edited or deleted like a normal layer.
    pub background_locked: bool,
    pub paint_target: PaintTarget,
    pub selection: SelectionMask,
    pub foreground: ColorRgba8,
    pub background: ColorRgba8,
    /// Optional embedded ICC profile for documents whose tiles are still in that profile's
    /// encoding, such as PSD and RPSD imports. Imported raster files that can be transformed
    /// are converted to sRGB on load and leave this empty, so an export never attaches a
    /// profile to pixels it no longer describes.
    pub icc_profile: Option<Arc<IccProfile>>,
    pub solo_mask_layer: Option<LayerId>,
    pub guides: Vec<Guide>,
    pub saved_selections: Vec<SavedSelection>,
    /// Current temporary Pen/Shape path shown as `Work Path` in the Paths panel.
    pub work_path: Option<SavedPath>,
    /// Named, reusable paths shown below `Work Path`.
    pub saved_paths: Vec<SavedPath>,
    /// Quick Mask editing mode: brush strokes write directly into `selection` and the viewport
    /// renders the unselected area as a red overlay.
    pub quick_mask_active: bool,
    pub timeline: AnimationTimeline,
    next_layer_id: u64,
    next_guide_id: u64,
    pub history: HistoryStack,
    pub dirty: DirtyRegion,
    /// Proxy long edge for live global-filter previews; `None` renders at full resolution.
    filter_preview_max_dim: Option<u32>,
}

impl CanvasDoc {
    /// Creates a new document with a single `Background` (if filled) or `Layer 1` (if transparent).
    pub fn new_blank(
        name: impl Into<String>,
        width: u32,
        height: u32,
        fill: Option<ColorRgba8>,
    ) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        let layer_id = LayerId(1);
        let layer_name = if fill.is_some() {
            "Background"
        } else {
            "Layer 1"
        };
        let mut base = Layer::new_raster(layer_id, layer_name);
        if let Some(color) = fill
            && color.a > 0
            && let Some(raster) = base.as_raster_mut()
        {
            raster
                .tiles
                .fill_rect(PixelRect::new(0, 0, width, height), color);
        }

        let mut dirty = DirtyRegion::new();
        dirty.mark_full();

        Self {
            name: name.into(),
            width,
            height,
            dpi: 72.0,
            linear_blending: false,
            layers: vec![base],
            active_layer_id: layer_id,
            selected_layer_ids: vec![layer_id],
            background_locked: true,
            paint_target: PaintTarget::LayerContent,
            selection: SelectionMask::empty(),
            foreground: ColorRgba8::BLACK,
            background: ColorRgba8::WHITE,
            bit_depth: BitDepth::Eight,
            icc_profile: None,
            solo_mask_layer: None,
            guides: Vec::new(),
            saved_selections: Vec::new(),
            work_path: None,
            saved_paths: Vec::new(),
            quick_mask_active: false,
            timeline: AnimationTimeline::default(),
            next_layer_id: 2,
            next_guide_id: 1,
            history: HistoryStack::default(),
            dirty,
            filter_preview_max_dim: None,
        }
    }

    /// Creates a document populated from a tightly packed RGBA8 buffer (`width * height * 4`).
    pub fn from_rgba_image(
        name: impl Into<String>,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Self, String> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "image dimensions overflow".to_string())?;
        if pixels.len() != expected {
            return Err(format!(
                "expected {expected} RGBA bytes, got {}",
                pixels.len()
            ));
        }

        let mut doc = Self::new_blank(name, width, height, None);
        if let Some(layer) = doc.active_layer_mut() {
            layer.name = "Background".to_string();
            if let Some(raster) = layer.as_raster_mut() {
                for y in 0..height as i32 {
                    let src_row_start = (y as usize * width as usize) * 4;
                    for x in 0..width as i32 {
                        let i = src_row_start + x as usize * 4;
                        let c = ColorRgba8::from_rgba(
                            pixels[i],
                            pixels[i + 1],
                            pixels[i + 2],
                            pixels[i + 3],
                        );
                        if c.a > 0 {
                            raster.tiles.set_pixel(x, y, c);
                        }
                    }
                }
            }
        }
        doc.dirty.mark_full();
        Ok(doc)
    }

    /// Constructs a `CanvasDoc` from parsed file layers (`.psd` / `.rpsd`).
    pub fn from_parsed_parts(
        name: impl Into<String>,
        width: u32,
        height: u32,
        dpi: f32,
        linear_blending: bool,
        layers: Vec<Layer>,
        next_layer_id: u64,
    ) -> Self {
        let active_layer_id = layers.last().map_or(LayerId(1), |l| l.id);
        let mut dirty = DirtyRegion::new();
        dirty.mark_full();
        Self {
            name: name.into(),
            width: width.max(1),
            height: height.max(1),
            dpi: dpi.max(1.0),
            linear_blending,
            layers,
            active_layer_id,
            selected_layer_ids: vec![active_layer_id],
            background_locked: true,
            paint_target: PaintTarget::LayerContent,
            selection: SelectionMask::empty(),
            foreground: ColorRgba8::BLACK,
            background: ColorRgba8::WHITE,
            bit_depth: BitDepth::Eight,
            icc_profile: None,
            solo_mask_layer: None,
            guides: Vec::new(),
            saved_selections: Vec::new(),
            work_path: None,
            saved_paths: Vec::new(),
            quick_mask_active: false,
            timeline: AnimationTimeline::default(),
            next_layer_id: next_layer_id.max(2),
            next_guide_id: 1,
            history: HistoryStack::default(),
            dirty,
            filter_preview_max_dim: None,
        }
    }

    /// Switches document precision. Existing 8-bit tiles are expanded exactly (`v * 257`);
    /// downgrading keeps the 16-bit tiles because narrowing is lossy.
    pub fn set_bit_depth(&mut self, depth: BitDepth) {
        self.bit_depth = depth;
        if depth == BitDepth::Sixteen {
            for layer in &mut self.layers {
                upgrade_layer_tiles(layer);
            }
        }
    }

    #[inline]
    pub fn icc_profile(&self) -> Option<&IccProfile> {
        self.icc_profile.as_deref()
    }

    /// Attaches (or clears) the embedded profile without converting any pixels.
    pub fn set_icc_profile(&mut self, profile: Option<IccProfile>) {
        self.icc_profile = profile.map(Arc::new);
    }

    /// Returns a list of all tile coordinates covering `(0, 0, width, height)`.
    pub fn document_tiles(&self) -> Vec<TileCoord> {
        PixelRect::new(0, 0, self.width, self.height)
            .covered_tiles()
            .collect()
    }

    /// Flattens all visible layers into a tightly packed RGBA8 image buffer.
    pub fn export_flattened_rgba8(&self) -> Vec<u8> {
        let mut out = vec![0_u8; self.width as usize * self.height as usize * 4];
        let mut scratch = CompositorScratch::new();
        let cache = FilterLayerCache::new();
        let doc_rect = PixelRect::new(0, 0, self.width, self.height);

        for coord in self.document_tiles() {
            let tile_doc = coord.pixel_rect().intersect(doc_rect);
            let (ox, oy) = coord.pixel_origin();
            let local = PixelRect::new(tile_doc.x - ox, tile_doc.y - oy, tile_doc.w, tile_doc.h);
            let tile_bytes =
                composite_tile_subrect_with_cache(self, coord, local, &mut scratch, &cache);

            for row in 0..tile_doc.h as usize {
                let dst_y = tile_doc.y as usize + row;
                let dst_x = tile_doc.x as usize;
                let dst_i = (dst_y * self.width as usize + dst_x) * 4;
                let src_i = row * tile_doc.w as usize * 4;
                let row_bytes = tile_doc.w as usize * 4;
                out[dst_i..dst_i + row_bytes]
                    .copy_from_slice(&tile_bytes[src_i..src_i + row_bytes]);
            }
        }
        out
    }

    /// Renders an aspect-preserving RGBA8 thumbnail of layer `id` over a checkerboard backdrop.
    pub fn render_layer_thumbnail_rgba8(
        &self,
        id: LayerId,
        max_w: u32,
        max_h: u32,
    ) -> (u32, u32, Vec<u8>) {
        let (tw, th) = thumb_dims(self.width, self.height, max_w, max_h);
        let mut rgba = vec![0_u8; tw as usize * th as usize * 4];
        let layer_opt = self.layer(id);

        for ty in 0..th {
            let doc_y = ((ty as f32 + 0.5) * self.height as f32 / th as f32).floor() as i32;
            for tx in 0..tw {
                let doc_x = ((tx as f32 + 0.5) * self.width as f32 / tw as f32).floor() as i32;
                let check = if ((tx / 4) + (ty / 4)).is_multiple_of(2) {
                    212.0 / 255.0
                } else {
                    174.0 / 255.0
                };
                let mut bg = crate::color::ColorF32::new(check, check, check, 1.0);
                if let Some(layer) = layer_opt {
                    let fg = sample_single_layer_f32(layer, doc_x, doc_y, self.linear_blending);
                    if fg.a > 0.0 {
                        bg = crate::blend::blend_pixel_at(
                            bg,
                            fg,
                            BlendMode::Normal,
                            self.linear_blending,
                            doc_x,
                            doc_y,
                        );
                    }
                }
                let out_px = bg.to_rgba8().to_array();
                let bi = (ty as usize * tw as usize + tx as usize) * 4;
                rgba[bi..bi + 4].copy_from_slice(&out_px);
            }
        }
        (tw, th, rgba)
    }

    /// Renders a fast aspect-preserving RGBA8 composite minimap thumbnail for the Navigator panel.
    pub fn render_composite_thumbnail_rgba8(&self, max_w: u32, max_h: u32) -> (u32, u32, Vec<u8>) {
        let (tw, th) = thumb_dims(self.width, self.height, max_w, max_h);
        let mut rgba = vec![0_u8; tw as usize * th as usize * 4];

        for ty in 0..th {
            let doc_y = ((ty as f32 + 0.5) * self.height as f32 / th as f32).floor() as i32;
            for tx in 0..tw {
                let doc_x = ((tx as f32 + 0.5) * self.width as f32 / tw as f32).floor() as i32;
                let check = if ((tx / 4) + (ty / 4)).is_multiple_of(2) {
                    212.0 / 255.0
                } else {
                    174.0 / 255.0
                };
                let mut bg = crate::color::ColorF32::new(check, check, check, 1.0);
                let comp =
                    composite_layer_list_point(&self.layers, doc_x, doc_y, self.linear_blending);
                if comp.a > 0.0 {
                    bg = crate::blend::blend_pixel_at(
                        bg,
                        comp,
                        BlendMode::Normal,
                        self.linear_blending,
                        doc_x,
                        doc_y,
                    );
                }
                let out_px = bg.to_rgba8().to_array();
                let bi = (ty as usize * tw as usize + tx as usize) * 4;
                rgba[bi..bi + 4].copy_from_slice(&out_px);
            }
        }
        (tw, th, rgba)
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        find_layer_in_slice(&self.layers, id)
    }

    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        find_layer_in_slice_mut(&mut self.layers, id)
    }

    pub fn active_layer(&self) -> Option<&Layer> {
        self.layer(self.active_layer_id)
    }

    pub fn active_layer_mut(&mut self) -> Option<&mut Layer> {
        self.layer_mut(self.active_layer_id)
    }

    /// The conventional bottom `Background` layer, if this document has one.
    pub fn background_layer_id(&self) -> Option<LayerId> {
        self.layers.first().and_then(|layer| {
            (layer.as_raster().is_some() && layer.name == "Background").then_some(layer.id)
        })
    }

    /// True for the bottom `Background` layer identity. Renaming or reordering it turns it into
    /// a normal layer. Use [`Self::is_background_locked`] for the deletion guard.
    pub fn is_background_layer(&self, id: LayerId) -> bool {
        self.background_layer_id() == Some(id)
    }

    /// Whether `id` is the bottom `Background` and its explicit deletion lock is still on.
    pub fn is_background_locked(&self, id: LayerId) -> bool {
        self.background_locked && self.is_background_layer(id)
    }

    /// Turns the bottom `Background` deletion lock on or off without renaming or moving it.
    pub fn set_background_locked(&mut self, locked: bool) -> bool {
        if self.background_layer_id().is_none() || self.background_locked == locked {
            return false;
        }
        self.background_locked = locked;
        true
    }

    pub fn select_layer(&mut self, id: LayerId, target: PaintTarget) {
        if let Some(layer) = self.layer(id) {
            let valid_target = match target {
                PaintTarget::LayerMask if layer.mask.is_some() => PaintTarget::LayerMask,
                _ => PaintTarget::LayerContent,
            };
            self.active_layer_id = id;
            self.paint_target = valid_target;
            self.selected_layer_ids.clear();
            self.selected_layer_ids.push(id);
        }
    }

    /// The selected layers, normalized so the active layer is always included and stale IDs are
    /// dropped. A UI click sequence can never leave the document with an empty selection.
    pub fn selected_layer_ids(&self) -> Vec<LayerId> {
        let mut ids: Vec<LayerId> = self
            .selected_layer_ids
            .iter()
            .copied()
            .filter(|id| self.layer(*id).is_some())
            .collect();
        if self.layer(self.active_layer_id).is_some() && !ids.contains(&self.active_layer_id) {
            ids.push(self.active_layer_id);
        }
        ids
    }

    /// Selected layers without descendants whose group ancestor is also selected, so a
    /// translation is not applied twice to a child.
    fn top_level_selected_layer_ids(&self) -> Vec<LayerId> {
        let selected = self.selected_layer_ids();
        selected
            .iter()
            .copied()
            .filter(|id| {
                !selected
                    .iter()
                    .any(|other| *other != *id && self.is_descendant(*other, *id))
            })
            .collect()
    }

    #[inline]
    pub fn is_layer_selected(&self, id: LayerId) -> bool {
        self.selected_layer_ids.contains(&id)
            || (self.selected_layer_ids.is_empty() && self.active_layer_id == id)
    }

    /// Applies a Layers-pane click to the selection set. `anchor` is used by `Extend`.
    pub fn select_layer_with(
        &mut self,
        id: LayerId,
        target: PaintTarget,
        mode: LayerSelectionMode,
        anchor: LayerId,
    ) {
        if self.layer(id).is_none() {
            return;
        }
        match mode {
            LayerSelectionMode::Replace => {
                self.select_layer(id, target);
            }
            LayerSelectionMode::Toggle => {
                if self.is_layer_selected(id) {
                    // Never let a toggle empty the selection or the active layer leave it.
                    if self.selected_layer_ids.len() > 1 {
                        self.selected_layer_ids.retain(|selected| *selected != id);
                        if self.active_layer_id == id
                            && let Some(fallback) = self.selected_layer_ids.last().copied()
                        {
                            self.active_layer_id = fallback;
                            self.paint_target = PaintTarget::LayerContent;
                        }
                    }
                } else {
                    self.selected_layer_ids.push(id);
                    self.active_layer_id = id;
                    self.paint_target = PaintTarget::LayerContent;
                }
                if self.selected_layer_ids.is_empty() {
                    self.selected_layer_ids.push(self.active_layer_id);
                }
            }
            LayerSelectionMode::Extend => {
                let order = self.visible_layer_order();
                let Some(clicked) = order.iter().position(|candidate| *candidate == id) else {
                    self.select_layer(id, target);
                    return;
                };
                let anchor = order
                    .iter()
                    .position(|candidate| *candidate == anchor)
                    .unwrap_or(clicked);
                let (start, end) = if anchor <= clicked {
                    (anchor, clicked)
                } else {
                    (clicked, anchor)
                };
                self.selected_layer_ids = order[start..=end].to_vec();
                self.active_layer_id = id;
                self.paint_target = PaintTarget::LayerContent;
            }
        }
    }

    /// Visible Layers-pane order, top-to-bottom, including expanded group children.
    fn visible_layer_order(&self) -> Vec<LayerId> {
        fn walk(layers: &[Layer], out: &mut Vec<LayerId>) {
            for layer in layers.iter().rev() {
                out.push(layer.id);
                if let Some(group) = layer.as_group()
                    && group.expanded
                {
                    walk(&group.children, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.layers, &mut out);
        out
    }

    pub fn find_parent_and_index(&self, id: LayerId) -> Option<(Option<LayerId>, usize)> {
        find_parent_and_index_in(&self.layers, None, id)
    }

    pub fn is_descendant(&self, ancestor_id: LayerId, candidate_id: LayerId) -> bool {
        let Some(ancestor) = self.layer(ancestor_id) else {
            return false;
        };
        let Some(group) = ancestor.as_group() else {
            return false;
        };
        find_layer_in_slice(&group.children, candidate_id).is_some()
    }

    fn alloc_layer_id(&mut self) -> LayerId {
        let id = LayerId(self.next_layer_id);
        self.next_layer_id += 1;
        id
    }

    fn commit_tree_change(
        &mut self,
        label: impl Into<String>,
        before_layers: Vec<Layer>,
        before_active: LayerId,
        before_target: PaintTarget,
        mark_dirty: bool,
    ) {
        let full_rect = if mark_dirty {
            self.dirty.mark_full();
            PixelRect::new(0, 0, self.width, self.height)
        } else {
            PixelRect::EMPTY
        };

        self.history.push(HistoryEntry {
            label: label.into(),
            action: HistoryAction::TreeSnapshot {
                before_layers,
                before_active,
                before_target,
                after_layers: self.layers.clone(),
                after_active: self.active_layer_id,
                after_target: self.paint_target,
            },
            dirty_rect: full_rect,
        });
    }

    fn insert_layer_near_active(
        &mut self,
        layer: Layer,
        label: String,
        mark_dirty: bool,
    ) -> LayerId {
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let new_id = layer.id;

        if self.active_layer().is_some_and(Layer::is_group) {
            if let Some(active) = self.layer_mut(before_active)
                && let Some(group) = active.as_group_mut()
            {
                group.expanded = true;
                group.children.push(layer);
            }
        } else if let Some((parent_id, idx)) = self.find_parent_and_index(before_active) {
            insert_layer_into_tree(&mut self.layers, parent_id, idx + 1, layer);
        } else {
            self.layers.push(layer);
        }

        self.active_layer_id = new_id;
        self.paint_target = PaintTarget::LayerContent;
        self.commit_tree_change(
            label,
            before_layers,
            before_active,
            before_target,
            mark_dirty,
        );
        new_id
    }

    /// Adds a new empty raster layer above the active layer (or inside the active group).
    pub fn add_raster_layer(&mut self, name: impl Into<String>) -> LayerId {
        let id = self.alloc_layer_id();
        let layer = Layer::new_raster(id, name);
        let label = format!("New Layer ({})", layer.name);
        self.insert_layer_near_active(layer, label, false)
    }

    /// Adds a new empty folder group above the active layer (or inside the active group).
    pub fn add_group_layer(&mut self, name: impl Into<String>) -> LayerId {
        let id = self.alloc_layer_id();
        let layer = Layer::new_group(id, name);
        let label = format!("New Group ({})", layer.name);
        self.insert_layer_near_active(layer, label, false)
    }

    /// Adds a live adjustment layer above the active layer (or inside the active group).
    /// The compositor evaluates it against everything below, so no pixels are written.
    pub fn add_adjustment_layer(&mut self, op: AdjustmentOp) -> LayerId {
        let id = self.alloc_layer_id();
        let name = op.label().to_string();
        let layer = Layer::new_adjustment(id, name.clone(), op);
        let label = format!("New {name} Adjustment Layer");
        self.insert_layer_near_active(layer, label, true)
    }

    /// Adds a live filter layer above the active layer (or inside the active group).
    pub fn add_filter_layer(&mut self, op: FilterOp) -> LayerId {
        let id = self.alloc_layer_id();
        let name = op.label().to_string();
        let layer = Layer::new_filter(id, name.clone(), op);
        let label = format!("New {name} Filter Layer");
        self.insert_layer_near_active(layer, label, true)
    }

    /// Converts a Raster, Vector, or Text layer into a Smart Object. The source pixels are kept
    /// verbatim and every later transform re-renders from them, so repeated edits never compound
    /// resampling loss.
    pub fn convert_to_smart_object(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if layer.is_smart_object() {
            return false;
        }
        let Some((source, source_bounds)) = layer_pixel_source(layer) else {
            return false;
        };
        let name = layer.name.clone();
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let smart = SmartObjectLayer::new(source, source_bounds);
        if let Some(l) = self.layer_mut(id) {
            l.kind = LayerKind::SmartObject(smart);
        }
        self.commit_tree_change(
            format!("Convert to Embedded Object ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Swaps a Smart Object's source pixels while keeping its current transform. The new source
    /// is fitted to the existing quad and re-rendered from the new pixels.
    pub fn replace_smart_object_contents(
        &mut self,
        id: LayerId,
        source: RasterLayer,
        source_bounds: PixelRect,
    ) -> bool {
        if source_bounds.is_empty() {
            return false;
        }
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if !layer.is_smart_object() {
            return false;
        }
        let name = layer.name.clone();
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        if let Some(smart) = self.layer_mut(id).and_then(Layer::as_smart_object_mut) {
            smart.source = source;
            smart.source_bounds = source_bounds;
            smart.rerender();
        }
        self.commit_tree_change(
            format!("Replace Contents ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Replaces a Smart Object's contents with the sibling layer directly below it.
    pub fn replace_smart_object_from_layer_below(&mut self, id: LayerId) -> bool {
        let Some((parent_id, idx)) = self.find_parent_and_index(id) else {
            return false;
        };
        if idx == 0 {
            return false;
        }
        let sibling = match parent_id {
            None => self.layers.get(idx - 1),
            Some(pid) => self
                .layer(pid)
                .and_then(Layer::as_group)
                .and_then(|g| g.children.get(idx - 1)),
        };
        let Some((source, bounds)) = sibling.and_then(layer_pixel_source) else {
            return false;
        };
        self.replace_smart_object_contents(id, source, bounds)
    }

    /// Updates an adjustment layer's parameters without writing history (dialog preview).
    pub fn set_adjustment_op_live(&mut self, id: LayerId, op: AdjustmentOp) -> bool {
        let Some(layer) = self.layer_mut(id) else {
            return false;
        };
        if !matches!(layer.kind, LayerKind::Adjustment(_)) {
            return false;
        }
        layer.kind = LayerKind::Adjustment(op);
        self.dirty.mark_full();
        true
    }

    /// Updates a filter layer's parameters without writing history (dialog preview).
    pub fn set_filter_op_live(&mut self, id: LayerId, op: FilterOp) -> bool {
        let Some(layer) = self.layer_mut(id) else {
            return false;
        };
        if !matches!(layer.kind, LayerKind::Filter(_)) {
            return false;
        }
        layer.kind = LayerKind::Filter(op);
        self.dirty.mark_full();
        true
    }

    /// Renders global-geometry filter layers at proxy resolution, for live dialog previews on
    /// large documents. Committing or cancelling the dialog calls `end_filter_preview`.
    pub fn begin_filter_preview(&mut self) {
        if self.filter_preview_max_dim != Some(FILTER_PREVIEW_FALLBACK_DIM) {
            self.filter_preview_max_dim = Some(FILTER_PREVIEW_FALLBACK_DIM);
            self.dirty.mark_full();
        }
    }

    /// Returns to full-resolution rendering and repaints every tile.
    pub fn end_filter_preview(&mut self) {
        if self.filter_preview_max_dim.take().is_some() {
            self.dirty.mark_full();
        }
    }

    /// Updates the proxy size while a preview is active, e.g. when the canvas zoom changes.
    /// Marks every tile dirty on a change so visible tiles are recomposited at the new resolution.
    pub fn set_filter_preview_max_dim(&mut self, max_dim: u32) {
        let max_dim = max_dim.max(1);
        if let Some(current) = self.filter_preview_max_dim
            && current != max_dim
        {
            self.filter_preview_max_dim = Some(max_dim);
            self.dirty.mark_full();
        }
    }

    /// Quality the canvas should composite global filter layers at right now.
    pub fn filter_preview_quality(&self) -> FilterPreviewQuality {
        match self.filter_preview_max_dim {
            Some(max_dim) => FilterPreviewQuality::Proxy { max_dim },
            None => FilterPreviewQuality::Full,
        }
    }

    /// Records the adjustment layer's current parameters as one history step, using `before`
    /// as the pre-edit operation. Live dialog edits call `set_adjustment_op_live` each frame and
    /// this once on OK, so a whole slider drag is a single undo.
    pub fn commit_adjustment_op(&mut self, id: LayerId, before: &AdjustmentOp) -> bool {
        let Some(op) = self.layer(id).and_then(Layer::as_adjustment).cloned() else {
            return false;
        };
        if op == *before {
            return false;
        }
        self.commit_effect_change(id, LayerKind::Adjustment(before.clone()))
    }

    /// Records the filter layer's current parameters as one history step.
    pub fn commit_filter_op(&mut self, id: LayerId, before: &FilterOp) -> bool {
        let Some(op) = self.layer(id).and_then(Layer::as_filter).copied() else {
            return false;
        };
        if op == *before {
            return false;
        }
        self.commit_effect_change(id, LayerKind::Filter(*before))
    }

    fn commit_effect_change(&mut self, id: LayerId, before_kind: LayerKind) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let name = layer.name.clone();
        let after_label = match &layer.kind {
            LayerKind::Adjustment(op) => format!("Edit {} Adjustment Layer", op.label()),
            LayerKind::Filter(op) => format!("Edit {} Filter Layer", op.label()),
            _ => return false,
        };
        let mut before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        if let Some(before_layer) = find_layer_in_slice_mut(&mut before_layers, id) {
            before_layer.kind = before_kind;
        }
        self.commit_tree_change(
            format!("{after_label} ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Adds a resolution-independent Vector / SVG layer above the active layer.
    pub fn add_vector_layer(
        &mut self,
        name: impl Into<String>,
        content: VectorContent,
        transform: Affine2D,
    ) -> LayerId {
        if let VectorContent::Path { path, .. } = &content {
            self.set_work_path(path.clone(), transform);
        }
        let id = self.alloc_layer_id();
        let vec_layer = VectorLayer::new(content, transform, self.width, self.height);
        let layer = Layer::new_vector(id, name, vec_layer);
        let label = format!("Vector Layer ({})", layer.name);
        self.insert_layer_near_active(layer, label, true)
    }

    /// Adds a live editable Text layer above the active layer.
    pub fn add_text_layer(
        &mut self,
        name: impl Into<String>,
        mut text_layer: TextLayer,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        text_layer.rasterize(self.width, self.height);
        let layer = Layer::new_text(id, name, text_layer);
        let label = format!("Type Layer ({})", layer.name);
        self.insert_layer_near_active(layer, label, true)
    }

    /// Mutates a `VectorLayer`, re-rasterizes its tile cache, and records one undoable snapshot.
    pub fn update_vector_layer<F>(&mut self, id: LayerId, label: impl Into<String>, f: F) -> bool
    where
        F: FnOnce(&mut VectorLayer),
    {
        if !self.layer(id).is_some_and(Layer::is_vector) {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let w = self.width;
        let h = self.height;

        if let Some(l) = self.layer_mut(id)
            && let Some(v) = l.as_vector_mut()
        {
            f(v);
            v.rasterize(w, h);
        }
        self.commit_tree_change(label, before_layers, before_active, before_target, true);
        true
    }

    /// Mutates a `TextLayer`, re-rasterizes its glyph cache, and records one undoable snapshot.
    pub fn update_text_layer<F>(&mut self, id: LayerId, label: impl Into<String>, f: F) -> bool
    where
        F: FnOnce(&mut TextLayer),
    {
        if !self.layer(id).is_some_and(Layer::is_text) {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let w = self.width;
        let h = self.height;

        if let Some(l) = self.layer_mut(id)
            && let Some(t) = l.as_text_mut()
        {
            f(t);
            t.rasterize(w, h);
        }
        self.commit_tree_change(label, before_layers, before_active, before_target, true);
        true
    }

    /// Converts a `Vector` or `Text` layer into a mutable `Raster` layer, preserving opacity/mask.
    pub fn rasterize_layer(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let tiles = match &layer.kind {
            LayerKind::Vector(v) => v.cached_tiles.clone(),
            LayerKind::Text(t) => t.cached_tiles.clone(),
            LayerKind::SmartObject(s) => s.cached_tiles.clone(),
            LayerKind::Raster(_) | LayerKind::Group(_) | LayerKind::Adjustment(_) => return false,
            LayerKind::Filter(_) => return false,
        };
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();

        if let Some(l) = self.layer_mut(id) {
            l.kind = LayerKind::Raster(RasterLayer {
                tiles,
                offset_x: 0,
                offset_y: 0,
            });
        }
        // Mark dirty so the canvas repaints and the history entry carries a real repaint rect:
        // the converted layer keeps its pixels, but its bounds and kind changed, and undoing the
        // conversion has to repaint what the text layer draws.
        self.commit_tree_change(
            format!("Rasterize ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        self.dirty.mark_full();
        true
    }

    /// Converts a Vector layer's path into the document's active `SelectionMask`.
    pub fn vector_layer_to_selection(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let Some(vec_layer) = layer.as_vector() else {
            return false;
        };
        let VectorContent::Path { path, .. } = &vec_layer.content else {
            return false;
        };
        let before = self.selection.clone();
        self.selection = path_to_selection_mask(path, vec_layer.transform, self.width, self.height);
        self.selection.bump_revision();
        self.commit_selection_change("Path to Selection", before);
        true
    }

    /// Returns the next unused `Path N` name for the Paths panel.
    pub fn next_path_name(&self) -> String {
        for n in 1.. {
            let candidate = format!("Path {n}");
            if !self.saved_paths.iter().any(|p| p.name == candidate) {
                return candidate;
            }
        }
        unreachable!()
    }

    /// Stores a temporary path as `Work Path`. This is called by the Pen/Shape tools so the Paths
    /// panel always reflects the path just drawn.
    pub fn set_work_path(&mut self, path: VectorPath, transform: Affine2D) {
        self.work_path = Some(SavedPath {
            name: "Work Path".to_string(),
            path,
            transform,
        });
    }

    /// Creates a work path from the active vector layer's editable Bezier geometry.
    pub fn set_work_path_from_vector_layer(&mut self, id: LayerId) -> bool {
        let Some(vec_layer) = self.layer(id).and_then(Layer::as_vector) else {
            return false;
        };
        let VectorContent::Path { path, .. } = &vec_layer.content else {
            return false;
        };
        let path = path.clone();
        let transform = vec_layer.transform;
        self.set_work_path(path, transform);
        true
    }

    pub fn clear_work_path(&mut self) {
        self.work_path = None;
    }

    /// Saves the current work path as a named path. An empty name generates the next `Path N`.
    /// Saving an existing name replaces that path, matching the Paths panel's save workflow.
    pub fn save_work_path_as(&mut self, name: &str) -> Option<String> {
        let source = self.work_path.clone()?;
        let name = if name.trim().is_empty() {
            self.next_path_name()
        } else {
            name.trim().to_string()
        };
        if let Some(existing) = self.saved_paths.iter_mut().find(|p| p.name == name) {
            existing.path = source.path;
            existing.transform = source.transform;
        } else {
            self.saved_paths.push(SavedPath {
                name: name.clone(),
                path: source.path,
                transform: source.transform,
            });
        }
        Some(name)
    }

    /// Duplicates a named path into a uniquely named saved path.
    pub fn duplicate_saved_path(&mut self, name: &str) -> Option<String> {
        let source = self.saved_paths.iter().find(|p| p.name == name)?.clone();
        let base = format!("{} copy", source.name);
        let used = self.saved_paths.iter().map(|p| p.name.as_str());
        let name = Self::unique_name(&base, used);
        self.saved_paths.push(SavedPath {
            name: name.clone(),
            path: source.path,
            transform: source.transform,
        });
        Some(name)
    }

    pub fn delete_saved_path(&mut self, name: &str) -> bool {
        let before = self.saved_paths.len();
        self.saved_paths.retain(|p| p.name != name);
        self.saved_paths.len() != before
    }

    /// Converts a named path into the active selection as one undoable selection change.
    pub fn saved_path_to_selection(&mut self, name: &str) -> bool {
        let Some(path) = self.saved_paths.iter().find(|p| p.name == name).cloned() else {
            return false;
        };
        self.apply_path_as_selection(&path, "Path to Selection")
    }

    pub fn work_path_to_selection(&mut self) -> bool {
        let Some(path) = self.work_path.clone() else {
            return false;
        };
        self.apply_path_as_selection(&path, "Work Path to Selection")
    }

    fn apply_path_as_selection(&mut self, path: &SavedPath, label: &str) -> bool {
        if path.path.subpaths.is_empty() {
            return false;
        }
        let before = self.selection.clone();
        self.selection =
            path_to_selection_mask(&path.path, path.transform, self.width, self.height);
        self.selection.bump_revision();
        self.commit_selection_change(label, before);
        true
    }

    /// Strokes a Vector layer's path onto a new raster layer using the provided Brush settings.
    pub fn stroke_vector_layer_with_brush(&mut self, id: LayerId, brush: BrushSettings) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let name = layer.name.clone();
        let Some(vec_layer) = layer.as_vector() else {
            return false;
        };
        let VectorContent::Path { path, .. } = &vec_layer.content else {
            return false;
        };
        let step = (brush.diameter * brush.spacing).max(1.0);
        let polylines = sample_vector_path_points(path, vec_layer.transform, step);
        if polylines.is_empty() {
            return false;
        }

        self.add_raster_layer(format!("{name} Stroke"));
        let fg = self.foreground;
        for poly in polylines {
            if let Some(mut s) = StrokeSession::begin(self, poly[0], StrokeMode::Brush(fg), brush) {
                for &pt in &poly[1..] {
                    s.continue_to(self, pt);
                }
                s.finish(self);
            }
        }
        true
    }

    /// Duplicates a layer or group via CoW `Arc` sharing with fresh IDs.
    pub fn duplicate_layer(&mut self, id: LayerId) -> Option<LayerId> {
        let (parent_id, idx) = self.find_parent_and_index(id)?;
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let orig = self.layer(id)?.clone();
        let mut copy = orig.clone_with_fresh_ids(&mut self.next_layer_id);
        copy.name = format!("{} copy", orig.name);
        let new_id = copy.id;
        let label = format!("Duplicate ({})", orig.name);

        insert_layer_into_tree(&mut self.layers, parent_id, idx + 1, copy);
        self.active_layer_id = new_id;
        self.paint_target = PaintTarget::LayerContent;
        self.commit_tree_change(label, before_layers, before_active, before_target, true);
        Some(new_id)
    }

    /// Deletes a layer or group if it wouldn't leave the document empty.
    pub fn delete_layer(&mut self, id: LayerId) -> bool {
        let Some((parent_id, index)) = self.find_parent_and_index(id) else {
            return false;
        };
        if parent_id.is_none() && self.layers.len() <= 1 {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let Some(removed) = remove_layer_from_tree(&mut self.layers, id) else {
            return false;
        };

        if self.active_layer_id == id || self.layer(self.active_layer_id).is_none() {
            if let Some(pid) = parent_id {
                let fallback = self
                    .layer(pid)
                    .and_then(Layer::as_group)
                    .and_then(|g| {
                        if g.children.is_empty() {
                            None
                        } else {
                            Some(g.children[index.min(g.children.len() - 1)].id)
                        }
                    })
                    .unwrap_or(pid);
                self.active_layer_id = fallback;
            } else {
                let fallback_idx = index.min(self.layers.len() - 1);
                self.active_layer_id = self.layers[fallback_idx].id;
            }
            self.paint_target = PaintTarget::LayerContent;
        }

        self.commit_tree_change(
            format!("Delete Layer ({})", removed.name),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Moves a layer one step up in display order (higher index in parent).
    pub fn move_layer_up(&mut self, id: LayerId) -> bool {
        let Some((parent_id, idx)) = self.find_parent_and_index(id) else {
            return false;
        };
        let sibling_count = self.siblings_len(parent_id);
        if idx + 1 >= sibling_count {
            return false;
        }
        self.move_layer_to(id, parent_id, idx + 2)
    }

    /// Moves a layer one step down in display order (lower index in parent).
    pub fn move_layer_down(&mut self, id: LayerId) -> bool {
        let Some((parent_id, idx)) = self.find_parent_and_index(id) else {
            return false;
        };
        if idx == 0 {
            return false;
        }
        self.move_layer_to(id, parent_id, idx - 1)
    }

    fn siblings_len(&self, parent_id: Option<LayerId>) -> usize {
        match parent_id {
            None => self.layers.len(),
            Some(pid) => self
                .layer(pid)
                .and_then(Layer::as_group)
                .map_or(0, |g| g.children.len()),
        }
    }

    /// Moves `id` to `(new_parent, new_index)` (where `new_index` is measured before removal).
    /// Rejects moving a group into itself or any descendant.
    pub fn move_layer_to(
        &mut self,
        id: LayerId,
        new_parent: Option<LayerId>,
        new_index: usize,
    ) -> bool {
        let Some((old_parent, old_index)) = self.find_parent_and_index(id) else {
            return false;
        };
        if let Some(pid) = new_parent {
            if pid == id || self.is_descendant(id, pid) {
                return false;
            }
            if !self.layer(pid).is_some_and(Layer::is_group) {
                return false;
            }
        }

        let mut adjusted_index = new_index;
        if old_parent == new_parent {
            if adjusted_index == old_index || adjusted_index == old_index + 1 {
                return false;
            }
            if adjusted_index > old_index {
                adjusted_index -= 1;
            }
        }

        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let Some(layer) = remove_layer_from_tree(&mut self.layers, id) else {
            return false;
        };
        let label = format!("Reorder ({})", layer.name);
        if !insert_layer_into_tree(&mut self.layers, new_parent, adjusted_index, layer) {
            self.layers = before_layers;
            return false;
        }
        if let Some(pid) = new_parent
            && let Some(parent_layer) = self.layer_mut(pid)
            && let Some(group) = parent_layer.as_group_mut()
        {
            group.expanded = true;
        }

        self.commit_tree_change(label, before_layers, before_active, before_target, true);
        true
    }

    pub fn set_layer_blend_mode(&mut self, id: LayerId, mode: BlendMode) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let already_same =
            layer.blend_mode == mode && layer.as_group().is_none_or(|g| !g.pass_through);
        if already_same {
            return false;
        }

        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();

        if let Some(l) = self.layer_mut(id) {
            l.blend_mode = mode;
            if let Some(g) = l.as_group_mut() {
                g.pass_through = false;
            }
        }

        self.commit_tree_change(
            format!("Blend Mode: {} ({name})", mode.display_name()),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    pub fn set_group_pass_through(&mut self, id: LayerId, pass_through: bool) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let Some(group) = layer.as_group() else {
            return false;
        };
        if group.pass_through == pass_through {
            return false;
        }

        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();

        if let Some(l) = self.layer_mut(id)
            && let Some(g) = l.as_group_mut()
        {
            g.pass_through = pass_through;
        }

        self.commit_tree_change(
            format!("Blend Mode: Pass Through ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Commits an opacity change from `before_opacity` to `after_opacity` as one history step.
    pub fn set_layer_opacity_commit(
        &mut self,
        id: LayerId,
        before_opacity: f32,
        after_opacity: f32,
    ) -> bool {
        let after_clamped = after_opacity.clamp(0.0, 1.0);
        let before_clamped = before_opacity.clamp(0.0, 1.0);
        if (after_clamped - before_clamped).abs() <= 1e-4 {
            return false;
        }
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let name = layer.name.clone();

        let mut before_layers = self.layers.clone();
        if let Some(bl) = find_layer_in_slice_mut(&mut before_layers, id) {
            bl.opacity = before_clamped;
        }
        if let Some(al) = self.layer_mut(id) {
            al.opacity = after_clamped;
        }
        self.commit_tree_change(
            format!("Opacity ({name})"),
            before_layers,
            self.active_layer_id,
            self.paint_target,
            true,
        );
        true
    }

    /// Commits a Fill Opacity change from `before_fill` to `after_fill` as one history step.
    pub fn set_layer_fill_opacity_commit(
        &mut self,
        id: LayerId,
        before_fill: f32,
        after_fill: f32,
    ) -> bool {
        let after_clamped = after_fill.clamp(0.0, 1.0);
        let before_clamped = before_fill.clamp(0.0, 1.0);
        if (after_clamped - before_clamped).abs() <= 1e-4 {
            return false;
        }
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let name = layer.name.clone();

        let mut before_layers = self.layers.clone();
        if let Some(bl) = find_layer_in_slice_mut(&mut before_layers, id) {
            bl.fill_opacity = before_clamped;
        }
        if let Some(al) = self.layer_mut(id) {
            al.fill_opacity = after_clamped;
        }
        self.commit_tree_change(
            format!("Fill Opacity ({name})"),
            before_layers,
            self.active_layer_id,
            self.paint_target,
            true,
        );
        true
    }

    /// Toggles `Alt+Click` mask-only solo preview for layer `id`.
    pub fn toggle_solo_mask(&mut self, id: LayerId) -> bool {
        if self.solo_mask_layer == Some(id) {
            self.solo_mask_layer = None;
            self.dirty.mark_full();
            return true;
        }
        if self.layer(id).is_some_and(|l| l.mask.is_some()) {
            self.solo_mask_layer = Some(id);
            self.dirty.mark_full();
            return true;
        }
        false
    }

    /// Toggles clipping mask (`Ctrl+Alt+G`) on layer `id`.
    pub fn toggle_clipping_mask(&mut self, id: LayerId) -> bool {
        let Some((parent_id, idx)) = self.find_parent_and_index(id) else {
            return false;
        };
        // Only meaningful if there is a layer below `id` in its sibling list, or releasing an existing clip.
        let currently_clipped = self.layer(id).is_some_and(|l| l.clipping_mask);
        if !currently_clipped && idx == 0 {
            return false;
        }
        let _ = parent_id;
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let Some(l) = self.layer_mut(id) else {
            return false;
        };
        l.clipping_mask = !l.clipping_mask;
        let label = if l.clipping_mask {
            format!("Create Clipping Mask ({})", l.name)
        } else {
            format!("Release Clipping Mask ({})", l.name)
        };
        self.commit_tree_change(label, before_layers, before_active, before_target, true);
        true
    }

    /// Commits layer blending options and non-destructive styles in one undoable step.
    pub fn set_layer_style_and_blending(
        &mut self,
        id: LayerId,
        styles: crate::styles::LayerStyles,
        blend_mode: BlendMode,
        opacity: f32,
        fill_opacity: f32,
    ) -> bool {
        let opacity = opacity.clamp(0.0, 1.0);
        let fill_opacity = fill_opacity.clamp(0.0, 1.0);
        let Some(cur) = self.layer(id) else {
            return false;
        };
        if cur.styles == styles
            && cur.blend_mode == blend_mode
            && (cur.opacity - opacity).abs() <= 1e-4
            && (cur.fill_opacity - fill_opacity).abs() <= 1e-4
        {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = cur.name.clone();
        if let Some(l) = self.layer_mut(id) {
            l.styles = styles;
            l.blend_mode = blend_mode;
            l.opacity = opacity;
            l.fill_opacity = fill_opacity;
        }
        self.commit_tree_change(
            format!("Blending Options ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Commits non-destructive `LayerStyles` (Blending Options) on layer `id`.
    pub fn set_layer_styles(&mut self, id: LayerId, styles: crate::styles::LayerStyles) -> bool {
        let Some(cur) = self.layer(id) else {
            return false;
        };
        if cur.styles == styles {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = cur.name.clone();
        if let Some(l) = self.layer_mut(id) {
            l.styles = styles;
        }
        self.commit_tree_change(
            format!("Layer Styles ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Merges layer `id` down into the sibling immediately below it (`Ctrl+E`).
    pub fn merge_down(&mut self, id: LayerId) -> bool {
        let Some((parent_id, idx)) = self.find_parent_and_index(id) else {
            return false;
        };
        if idx == 0 {
            return false;
        }
        let siblings = match parent_id {
            None => &self.layers,
            Some(pid) => match self.layer(pid).and_then(Layer::as_group) {
                Some(g) => &g.children,
                None => return false,
            },
        };
        if idx >= siblings.len() {
            return false;
        }
        let lower_layer = siblings[idx - 1].clone();
        let upper_layer = siblings[idx].clone();
        let lower_id = lower_layer.id;

        // Render `[lower_layer, upper_layer]` in isolation across `doc.width x doc.height`.
        let mut temp_doc = Self::new_blank("MergeTemp", self.width, self.height, None);
        temp_doc.linear_blending = self.linear_blending;
        let mut l0 = lower_layer;
        l0.visible = true;
        let mut l1 = upper_layer;
        l1.clipping_mask = false;
        l1.visible = true;
        temp_doc.layers = vec![l0, l1];
        let merged_rgba = temp_doc.export_flattened_rgba8();

        let mut merged_tiles = crate::tile::TileGrid::new();
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                let i = (y as usize * self.width as usize + x as usize) * 4;
                let a = merged_rgba[i + 3];
                if a > 0 {
                    merged_tiles.set_pixel(
                        x,
                        y,
                        ColorRgba8::from_rgba(
                            merged_rgba[i],
                            merged_rgba[i + 1],
                            merged_rgba[i + 2],
                            a,
                        ),
                    );
                }
            }
        }

        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        remove_layer_from_tree(&mut self.layers, id);
        if let Some(target) = self.layer_mut(lower_id) {
            target.blend_mode = BlendMode::Normal;
            target.opacity = 1.0;
            target.fill_opacity = 1.0;
            target.mask = None;
            target.styles = crate::styles::LayerStyles::default();
            target.kind = LayerKind::Raster(crate::layer::RasterLayer {
                tiles: merged_tiles,
                offset_x: 0,
                offset_y: 0,
            });
        }
        self.active_layer_id = lower_id;
        self.paint_target = PaintTarget::LayerContent;
        self.commit_tree_change(
            "Merge Down",
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Flattens all visible layers into one visible raster layer.
    pub fn merge_visible(&mut self) -> bool {
        let flat_rgba = self.export_flattened_rgba8();
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let mut merged_tiles = crate::tile::TileGrid::new();
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                let i = (y as usize * self.width as usize + x as usize) * 4;
                let a = flat_rgba[i + 3];
                if a > 0 {
                    merged_tiles.set_pixel(
                        x,
                        y,
                        ColorRgba8::from_rgba(flat_rgba[i], flat_rgba[i + 1], flat_rgba[i + 2], a),
                    );
                }
            }
        }

        let new_id = self.alloc_layer_id();
        let mut merged = Layer::new_raster(new_id, "Merged");
        if let Some(r) = merged.as_raster_mut() {
            r.tiles = merged_tiles;
        }
        self.layers.retain(|l| !l.visible);
        self.layers.push(merged);
        self.active_layer_id = new_id;
        self.paint_target = PaintTarget::LayerContent;
        self.commit_tree_change(
            "Merge Visible",
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// `Ctrl+Alt+Shift+E`: Flattens visible layers into a new top-level raster layer while keeping all existing layers intact.
    pub fn stamp_visible(&mut self) -> LayerId {
        let flat_rgba = self.export_flattened_rgba8();
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let mut stamped_tiles = crate::tile::TileGrid::new();
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                let i = (y as usize * self.width as usize + x as usize) * 4;
                let a = flat_rgba[i + 3];
                if a > 0 {
                    stamped_tiles.set_pixel(
                        x,
                        y,
                        ColorRgba8::from_rgba(flat_rgba[i], flat_rgba[i + 1], flat_rgba[i + 2], a),
                    );
                }
            }
        }

        let new_id = self.alloc_layer_id();
        let mut stamped = Layer::new_raster(new_id, "Stamped Visible");
        if let Some(r) = stamped.as_raster_mut() {
            r.tiles = stamped_tiles;
        }
        self.layers.push(stamped);
        self.active_layer_id = new_id;
        self.paint_target = PaintTarget::LayerContent;
        if !self.timeline.frames.is_empty() {
            self.sync_active_frame_visibility();
        }
        self.commit_tree_change(
            "Stamp Visible",
            before_layers,
            before_active,
            before_target,
            true,
        );
        new_id
    }

    /// Flattens all visible layers onto opaque `matte` into a single `Background` layer.
    pub fn flatten_image(&mut self, matte: ColorRgba8) {
        let flat_rgba = self.export_flattened_rgba8();
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let mut bg_tiles = crate::tile::TileGrid::new();
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                let i = (y as usize * self.width as usize + x as usize) * 4;
                let a = flat_rgba[i + 3] as f32 / 255.0;
                let inv = 1.0 - a;
                let r = (flat_rgba[i] as f32 * a + matte.r as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let g = (flat_rgba[i + 1] as f32 * a + matte.g as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let b = (flat_rgba[i + 2] as f32 * a + matte.b as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                bg_tiles.set_pixel(x, y, ColorRgba8::from_rgba(r, g, b, 255));
            }
        }

        let new_id = self.alloc_layer_id();
        let mut bg = Layer::new_raster(new_id, "Background");
        if let Some(r) = bg.as_raster_mut() {
            r.tiles = bg_tiles;
        }
        self.layers = vec![bg];
        self.active_layer_id = new_id;
        self.paint_target = PaintTarget::LayerContent;
        if !self.timeline.frames.is_empty() {
            self.sync_active_frame_visibility();
        }
        self.commit_tree_change(
            "Flatten Image",
            before_layers,
            before_active,
            before_target,
            true,
        );
    }

    /// Crops canvas tightly around all non-transparent pixels (`alpha > 0`).
    pub fn trim_transparent(&mut self) -> bool {
        let flat = self.export_flattened_rgba8();
        let w = self.width as i32;
        let h = self.height as i32;
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, -1i32, -1i32);

        for y in 0..h {
            let row_off = (y as usize) * (self.width as usize);
            for x in 0..w {
                if flat[(row_off + x as usize) * 4 + 3] > 0 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }

        if max_x < min_x || max_y < min_y {
            return false;
        }
        let rect = PixelRect::new(
            min_x,
            min_y,
            (max_x - min_x + 1) as u32,
            (max_y - min_y + 1) as u32,
        );
        if rect.x == 0 && rect.y == 0 && rect.w == self.width && rect.h == self.height {
            return false;
        }
        self.crop_document(rect, true)
    }

    /// `Ctrl+Shift+L`: Per-channel 0.1%..99.9% histogram stretch on the active raster layer.
    pub fn auto_tone(&mut self) -> bool {
        self.auto_tone_or_contrast_impl(true)
    }

    /// `Ctrl+Alt+Shift+L`: Luminance-preserving 0.1%..99.9% contrast stretch on the active raster layer.
    pub fn auto_contrast(&mut self) -> bool {
        self.auto_tone_or_contrast_impl(false)
    }

    fn auto_tone_or_contrast_impl(&mut self, per_channel: bool) -> bool {
        let layer_id = self.active_layer_id;
        let (base_tiles, offset_x, offset_y) =
            match self.layer(layer_id).and_then(|l| l.as_raster()) {
                Some(r) => (r.tiles.clone(), r.offset_x, r.offset_y),
                None => return false,
            };
        let doc_bounds = PixelRect::new(0, 0, self.width, self.height);
        let region = if self.selection.is_empty() {
            doc_bounds
        } else {
            self.selection.bounds().intersect(doc_bounds)
        };
        if region.is_empty() {
            return false;
        }

        let has_sel = !self.selection.is_empty();
        let mut hist_r = [0u32; 256];
        let mut hist_g = [0u32; 256];
        let mut hist_b = [0u32; 256];
        let mut hist_l = [0u32; 256];
        let mut total = 0u32;

        for dy in region.y..region.bottom() {
            for dx in region.x..region.right() {
                if has_sel && self.selection.sample(dx, dy) == 0 {
                    continue;
                }
                let px = base_tiles.get_pixel(dx - offset_x, dy - offset_y);
                if px.a == 0 {
                    continue;
                }
                hist_r[px.r as usize] += 1;
                hist_g[px.g as usize] += 1;
                hist_b[px.b as usize] += 1;
                let lum = ((0.299 * px.r as f32 + 0.587 * px.g as f32 + 0.114 * px.b as f32)
                    .round()
                    .clamp(0.0, 255.0)) as usize;
                hist_l[lum] += 1;
                total += 1;
            }
        }
        if total == 0 {
            return false;
        }

        let (r_lo, r_hi, g_lo, g_hi, b_lo, b_hi) = if per_channel {
            let (r0, r1) = percentile_bounds(&hist_r, total);
            let (g0, g1) = percentile_bounds(&hist_g, total);
            let (b0, b1) = percentile_bounds(&hist_b, total);
            (r0, r1, g0, g1, b0, b1)
        } else {
            let (l0, l1) = percentile_bounds(&hist_l, total);
            (l0, l1, l0, l1, l0, l1)
        };

        let mut out_tiles = base_tiles.clone();
        let mut before_map = std::collections::HashMap::new();
        let layer_rect =
            PixelRect::new(region.x - offset_x, region.y - offset_y, region.w, region.h);

        for coord in layer_rect.covered_tiles() {
            before_map.insert(coord, base_tiles.get_tile(coord).cloned());
            let overlap = layer_rect.intersect(coord.pixel_rect());
            let (ox, oy) = coord.pixel_origin();
            let tile_mut = out_tiles.get_tile_mut(coord);

            for ly in overlap.y..overlap.bottom() {
                let doc_y = ly + offset_y;
                let ty = (ly - oy) as u32;
                for lx in overlap.x..overlap.right() {
                    let doc_x = lx + offset_x;
                    let tx = (lx - ox) as u32;
                    let sel_a = if has_sel {
                        self.selection.sample(doc_x, doc_y) as f32 / 255.0
                    } else {
                        1.0
                    };
                    if sel_a <= 0.0 {
                        continue;
                    }
                    let p = base_tiles.get_pixel(lx, ly);
                    if p.a == 0 {
                        continue;
                    }
                    let nr = stretch_u8(p.r, r_lo, r_hi);
                    let ng = stretch_u8(p.g, g_lo, g_hi);
                    let nb = stretch_u8(p.b, b_lo, b_hi);
                    let final_px = ColorRgba8::from_rgba(
                        lerp_u8(p.r, nr, sel_a),
                        lerp_u8(p.g, ng, sel_a),
                        lerp_u8(p.b, nb, sel_a),
                        p.a,
                    );
                    tile_mut.set_pixel(tx, ty, final_px);
                }
            }
            out_tiles.prune_empty_tile(coord);
        }

        let mut after_map = std::collections::HashMap::new();
        for coord in before_map.keys().copied() {
            after_map.insert(coord, out_tiles.get_tile(coord).cloned());
        }

        if let Some(layer) = self.layer_mut(layer_id)
            && let Some(r) = layer.as_raster_mut()
        {
            r.tiles = out_tiles;
        }
        self.dirty.mark_rect(region);
        self.history.push(HistoryEntry {
            label: if per_channel {
                "Auto Tone".to_string()
            } else {
                "Auto Contrast".to_string()
            },
            action: HistoryAction::TileEdit(LayerTileDiff {
                layer_id,
                before: before_map,
                after: after_map,
            }),
            dirty_rect: region,
        });
        true
    }

    // -------------------------------------------------------------------------
    // Frame Animation Timeline
    // -------------------------------------------------------------------------

    pub fn collect_visible_layer_ids(&self) -> Vec<LayerId> {
        let mut ids = Vec::new();
        collect_visible_recursive(&self.layers, &mut ids);
        ids
    }

    pub fn ensure_timeline_initialized(&mut self) {
        if self.timeline.frames.is_empty() {
            let visible = self.collect_visible_layer_ids();
            let id = self.timeline.alloc_id();
            self.timeline
                .frames
                .push(AnimationFrame::new(id, 100, visible));
            self.timeline.active_frame = 0;
        }
    }

    pub fn select_animation_frame(&mut self, index: usize) -> bool {
        if index >= self.timeline.frames.len() {
            return false;
        }
        self.timeline.active_frame = index;
        let visible = self.timeline.frames[index].visible_layers.clone();
        apply_visible_ids_recursive(&mut self.layers, &visible);
        self.dirty.mark_full();
        true
    }

    pub fn sync_active_frame_visibility(&mut self) {
        if let Some(idx) = (self.timeline.active_frame < self.timeline.frames.len())
            .then_some(self.timeline.active_frame)
        {
            self.timeline.frames[idx].visible_layers = self.collect_visible_layer_ids();
        }
    }

    pub fn add_animation_frame(&mut self, delay_ms: u32) -> usize {
        self.ensure_timeline_initialized();
        let insert_at = (self.timeline.active_frame + 1).min(self.timeline.frames.len());
        let visible = self.collect_visible_layer_ids();
        let id = self.timeline.alloc_id();
        self.timeline
            .frames
            .insert(insert_at, AnimationFrame::new(id, delay_ms, visible));
        self.select_animation_frame(insert_at);
        insert_at
    }

    pub fn delete_animation_frame(&mut self, index: usize) -> bool {
        if index >= self.timeline.frames.len() {
            return false;
        }
        self.timeline.frames.remove(index);
        if self.timeline.frames.is_empty() {
            self.timeline.active_frame = 0;
        } else {
            let next = index.min(self.timeline.frames.len() - 1);
            self.select_animation_frame(next);
        }
        true
    }

    pub fn move_animation_frame(&mut self, from: usize, to: usize) -> bool {
        let len = self.timeline.frames.len();
        if from >= len || to >= len || from == to {
            return false;
        }
        let frame = self.timeline.frames.remove(from);
        self.timeline.frames.insert(to, frame);
        self.select_animation_frame(to);
        true
    }

    pub fn reverse_animation_frames(&mut self) {
        if self.timeline.frames.len() <= 1 {
            return;
        }
        self.timeline.frames.reverse();
        let idx = self
            .timeline
            .active_frame
            .min(self.timeline.frames.len() - 1);
        self.select_animation_frame(idx);
    }

    pub fn make_frames_from_layers(&mut self, delay_ms: u32) {
        let mut new_frames = Vec::new();
        for layer in &self.layers {
            let mut vis = vec![layer.id];
            if let LayerKind::Group(g) = &layer.kind {
                collect_all_layer_ids(&g.children, &mut vis);
            }
            let id = self.timeline.alloc_id();
            new_frames.push(AnimationFrame::new(id, delay_ms, vis));
        }
        if new_frames.is_empty() {
            let id = self.timeline.alloc_id();
            new_frames.push(AnimationFrame::new(id, delay_ms, Vec::new()));
        }
        self.timeline.frames = new_frames;
        self.select_animation_frame(0);
    }

    /// Exports all animation frames as flattened RGBA8 buffers with frame durations in milliseconds.
    pub fn export_animation_frames_rgba8(&self) -> Vec<(Vec<u8>, u32)> {
        if self.timeline.frames.is_empty() {
            return vec![(self.export_flattened_rgba8(), 100)];
        }
        let mut probe = self.clone();
        let mut out = Vec::with_capacity(self.timeline.frames.len());
        for i in 0..probe.timeline.frames.len() {
            let delay = probe.timeline.frames[i].delay_ms;
            probe.select_animation_frame(i);
            out.push((probe.export_flattened_rgba8(), delay));
        }
        out
    }

    /// Renders a thumbnail for timeline frame `frame_idx`.
    pub fn render_frame_thumbnail_rgba8(
        &self,
        frame_idx: usize,
        max_dim: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if frame_idx >= self.timeline.frames.len() {
            return None;
        }
        let mut probe = self.clone();
        probe.select_animation_frame(frame_idx);
        Some(probe.render_composite_thumbnail_rgba8(max_dim, max_dim))
    }

    /// Creates a multi-frame document from decoded animation frames `(rgba8, delay_ms)`.
    pub fn from_animation_frames(
        name: impl Into<String>,
        width: u32,
        height: u32,
        frames: Vec<(Vec<u8>, u32)>,
        loop_mode: AnimationLoop,
    ) -> Result<Self, String> {
        if frames.is_empty() {
            return Err("animation has no frames".to_string());
        }
        if frames.len() == 1 {
            return Self::from_rgba_image(name, width, height, &frames[0].0);
        }
        let mut doc = Self::new_blank(name, width, height, None);
        doc.layers.clear();
        doc.next_layer_id = 1;
        doc.timeline.loop_mode = loop_mode;

        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| "image dimensions overflow".to_string())?;

        for (idx, (rgba, delay_ms)) in frames.into_iter().enumerate() {
            if rgba.len() != expected {
                return Err(format!("frame {idx} buffer length mismatch"));
            }
            let lid = doc.alloc_layer_id();
            let mut layer = Layer::new_raster(lid, format!("Frame {}", idx + 1));
            layer.visible = idx == 0;
            if let Some(raster) = layer.as_raster_mut() {
                for y in 0..height as i32 {
                    let row_off = y as usize * width as usize * 4;
                    for x in 0..width as i32 {
                        let px = &rgba[row_off + x as usize * 4..row_off + x as usize * 4 + 4];
                        if px[3] > 0 {
                            raster.tiles.set_pixel(
                                x,
                                y,
                                ColorRgba8::from_rgba(px[0], px[1], px[2], px[3]),
                            );
                        }
                    }
                }
            }
            doc.layers.push(layer);
            let fid = doc.timeline.alloc_id();
            doc.timeline
                .frames
                .push(AnimationFrame::new(fid, delay_ms, vec![lid]));
        }

        doc.active_layer_id = doc.layers[0].id;
        doc.select_animation_frame(0);
        Ok(doc)
    }

    /// `Ctrl+J`: Duplicates active layer if no selection, or copies selected pixels to a new layer.
    pub fn layer_via_copy(&mut self) -> Option<LayerId> {
        if self.selection.is_empty() {
            return self.duplicate_layer(self.active_layer_id);
        }
        self.layer_via_selection_impl(false)
    }

    /// `Ctrl+Shift+J`: Copies selected pixels to a new layer and clears them from the active raster layer.
    pub fn layer_via_cut(&mut self) -> Option<LayerId> {
        if self.selection.is_empty() {
            return None;
        }
        self.layer_via_selection_impl(true)
    }

    fn layer_via_selection_impl(&mut self, cut_source: bool) -> Option<LayerId> {
        let src_id = self.active_layer_id;
        let (parent_id, idx) = self.find_parent_and_index(src_id)?;
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let w = self.width;
        let h = self.height;
        let mut copy_tiles = crate::tile::TileGrid::new();
        {
            let layer = self.layer(src_id)?;
            let (ox, oy, grid) = match &layer.kind {
                LayerKind::Raster(r) => (r.offset_x, r.offset_y, &r.tiles),
                LayerKind::Vector(v) => (0, 0, &v.cached_tiles),
                LayerKind::Text(t) => (0, 0, &t.cached_tiles),
                LayerKind::SmartObject(s) => (0, 0, &s.cached_tiles),
                LayerKind::Group(_) | LayerKind::Adjustment(_) | LayerKind::Filter(_) => {
                    return None;
                }
            };
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let sa = self.selection.sample(x, y);
                    if sa == 0 {
                        continue;
                    }
                    let px = grid.get_pixel(x - ox, y - oy);
                    if px.a == 0 {
                        continue;
                    }
                    let na = ((px.a as u16 * sa as u16 + 127) / 255) as u8;
                    if na > 0 {
                        copy_tiles.set_pixel(x, y, ColorRgba8::from_rgba(px.r, px.g, px.b, na));
                    }
                }
            }
        }

        if cut_source
            && let Some(r) =
                find_layer_in_slice_mut(&mut self.layers, src_id).and_then(Layer::as_raster_mut)
        {
            let ox = r.offset_x;
            let oy = r.offset_y;
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let sa = self.selection.sample(x, y);
                    if sa == 0 {
                        continue;
                    }
                    let px = r.tiles.get_pixel(x - ox, y - oy);
                    if px.a == 0 {
                        continue;
                    }
                    let rem = ((px.a as u16 * (255 - sa) as u16 + 127) / 255) as u8;
                    let nc = if rem == 0 {
                        ColorRgba8::TRANSPARENT
                    } else {
                        ColorRgba8::from_rgba(px.r, px.g, px.b, rem)
                    };
                    r.tiles.set_pixel(x - ox, y - oy, nc);
                }
            }
        }

        let new_id = self.alloc_layer_id();
        let src_name = self
            .layer(src_id)
            .map_or_else(|| "Layer".to_string(), |l| l.name.clone());
        let mut new_layer = Layer::new_raster(new_id, format!("{src_name} Copy"));
        if let Some(r) = new_layer.as_raster_mut() {
            r.tiles = copy_tiles;
        }
        insert_layer_into_tree(&mut self.layers, parent_id, idx + 1, new_layer);
        self.active_layer_id = new_id;
        self.paint_target = PaintTarget::LayerContent;
        self.commit_tree_change(
            if cut_source {
                "Layer Via Cut"
            } else {
                "Layer Via Copy"
            },
            before_layers,
            before_active,
            before_target,
            true,
        );
        Some(new_id)
    }

    /// Captures the active layer's selected pixels (or its visible content when there is no
    /// selection) into an in-process clipboard. The payload keeps its document-space origin so
    /// Pasting into the same document lands exactly where it was copied from.
    pub fn copy_selection_to_clipboard(&self) -> Option<ImageClipboard> {
        let layer = self.layer(self.active_layer_id)?;
        let (offset_x, offset_y, tiles) = match &layer.kind {
            LayerKind::Raster(r) => (r.offset_x, r.offset_y, &r.tiles),
            LayerKind::Vector(v) => (0, 0, &v.cached_tiles),
            LayerKind::Text(t) => (0, 0, &t.cached_tiles),
            LayerKind::SmartObject(s) => (0, 0, &s.cached_tiles),
            LayerKind::Group(_) | LayerKind::Adjustment(_) | LayerKind::Filter(_) => {
                return None;
            }
        };

        let doc_bounds = PixelRect::new(0, 0, self.width, self.height);
        let bounds = if self.selection.is_empty() {
            layer_content_bounds(layer, self.width, self.height)
        } else {
            self.selection.bounds()
        }
        .intersect(doc_bounds);
        if bounds.is_empty() {
            return None;
        }

        let mut rgba = vec![0_u8; bounds.w as usize * bounds.h as usize * 4];
        for y in bounds.y..bounds.bottom() {
            for x in bounds.x..bounds.right() {
                let px = tiles.get_pixel(x - offset_x, y - offset_y);
                if px.a == 0 {
                    continue;
                }
                let selection_alpha = if self.selection.is_empty() {
                    255
                } else {
                    self.selection.sample(x, y)
                };
                let alpha = ((px.a as u16 * selection_alpha as u16 + 127) / 255) as u8;
                if alpha == 0 {
                    continue;
                }
                let i = ((y - bounds.y) as usize * bounds.w as usize + (x - bounds.x) as usize) * 4;
                rgba[i] = px.r;
                rgba[i + 1] = px.g;
                rgba[i + 2] = px.b;
                rgba[i + 3] = alpha;
            }
        }

        ImageClipboard::new(
            layer.name.clone(),
            bounds.x,
            bounds.y,
            bounds.w,
            bounds.h,
            rgba,
        )
        .map(|payload| payload.with_source_document(self.width, self.height))
    }

    /// Copies the selected pixels and clears them from the active raster layer in one undoable
    /// Cut. Cutting without a selection would mean removing the layer, which is intentionally
    /// left to Delete / Layer > Delete.
    pub fn cut_selection_to_clipboard(&mut self) -> Option<ImageClipboard> {
        if self.selection.is_empty() || self.active_layer().is_none_or(|layer| !layer.is_raster()) {
            return None;
        }
        let cut_background = self.is_background_locked(self.active_layer_id);
        let payload = self.copy_selection_to_clipboard()?;
        if cut_background {
            // A cut on the locked Background fills with the background color rather than
            // rejecting the command or punching transparent pixels into it.
            let background = self.background;
            self.fill_selection(background, 1.0)
                .is_ok()
                .then_some(payload)
        } else {
            self.delete_selected_pixels().then_some(payload)
        }
    }

    /// Pastes clipboard pixels as a new raster layer. `Into` and `Outside` add a layer mask built
    /// from the current selection, matching Paste Into and Paste Outside behavior.
    pub fn paste_clipboard(
        &mut self,
        payload: &ImageClipboard,
        mode: PasteMode,
    ) -> Option<LayerId> {
        if payload.width == 0 || payload.height == 0 {
            return None;
        }
        if mode != PasteMode::Normal && self.selection.is_empty() {
            return None;
        }

        let doc_bounds = PixelRect::new(0, 0, self.width, self.height);
        let same_source = payload.source_width == 0
            || (payload.source_width == self.width && payload.source_height == self.height);
        let origin_x = if same_source {
            payload.origin_x
        } else {
            (self.width as i32 - payload.width as i32) / 2
        };
        let origin_y = if same_source {
            payload.origin_y
        } else {
            (self.height as i32 - payload.height as i32) / 2
        };
        let mut tiles = TileGrid::new();
        let mut mask = (mode != PasteMode::Normal).then(|| MaskTileGrid::new(0));
        for y in 0..payload.height {
            for x in 0..payload.width {
                let doc_x = origin_x + x as i32;
                let doc_y = origin_y + y as i32;
                if doc_x < doc_bounds.x
                    || doc_y < doc_bounds.y
                    || doc_x >= doc_bounds.right()
                    || doc_y >= doc_bounds.bottom()
                {
                    continue;
                }
                let [r, g, b, alpha] = payload.pixel(x, y);
                let selection_alpha = if mode == PasteMode::Normal {
                    255
                } else {
                    self.selection.sample(doc_x, doc_y)
                };
                if alpha > 0 {
                    tiles.set_pixel(x as i32, y as i32, ColorRgba8::from_rgba(r, g, b, alpha));
                }
                if let Some(mask) = &mut mask {
                    let value = if mode == PasteMode::Into {
                        selection_alpha
                    } else {
                        255 - selection_alpha
                    };
                    mask.set_pixel(doc_x, doc_y, value);
                }
            }
        }

        let id = self.alloc_layer_id();
        let mut layer = Layer::new_raster(id, "Pasted Layer");
        if let Some(raster) = layer.as_raster_mut() {
            raster.tiles = tiles;
            raster.offset_x = origin_x;
            raster.offset_y = origin_y;
        }
        layer.mask = mask;
        let label = match mode {
            PasteMode::Normal => "Paste",
            PasteMode::Into => "Paste Into",
            PasteMode::Outside => "Paste Outside",
        };
        Some(self.insert_layer_near_active(layer, label.to_string(), true))
    }

    /// Fills the active selection, or the whole canvas when nothing is selected.
    pub fn fill_selection(
        &mut self,
        color: ColorRgba8,
        opacity: f32,
    ) -> Result<FillOutcome, FillRefusal> {
        self.fill_region(None, color, opacity, "Fill")
    }

    /// Fills a dragged box — the fill tool's rectangle mode.
    ///
    /// `rect` is in document pixels and is clamped to the canvas, so a box drawn
    /// past the edge fills the part that is on the sheet. An active selection
    /// still masks it. The whole box lands as a single undo step; a box that
    /// changes no pixel reports [`FillOutcome::Unchanged`] and adds no step.
    pub fn fill_rect(
        &mut self,
        rect: PixelRect,
        color: ColorRgba8,
        opacity: f32,
    ) -> Result<FillOutcome, FillRefusal> {
        if rect.w == 0 || rect.h == 0 {
            return Err(FillRefusal::EmptyDrag);
        }
        self.fill_region(Some(rect), color, opacity, "Fill Box")
    }

    /// Shared body of the fill commands: blends `color` into the active raster
    /// layer over `rect` (whole canvas when `None`), masked by the selection.
    fn fill_region(
        &mut self,
        rect: Option<PixelRect>,
        color: ColorRgba8,
        opacity: f32,
        label: &str,
    ) -> Result<FillOutcome, FillRefusal> {
        if let Some(refusal) = self.fill_refusal(FillTarget::Rect(rect), opacity) {
            return Err(refusal);
        }
        let id = self.active_layer_id;
        let has_sel = !self.selection.is_empty();
        let linear = self.linear_blending;
        let op = opacity.clamp(0.0, 1.0);
        let area = self.clamped_fill_rect(rect);
        let (x0, y0) = (area.x, area.y);
        let (x1, y1) = (area.x + area.w as i32, area.y + area.h as i32);

        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let src_f = color.to_f32();
        let Some(r) = find_layer_in_slice_mut(&mut self.layers, id).and_then(Layer::as_raster_mut)
        else {
            return Err(FillRefusal::NoRasterLayer);
        };
        let ox = r.offset_x;
        let oy = r.offset_y;

        let mut changed = false;
        for y in y0..y1 {
            for x in x0..x1 {
                let sel_f = if has_sel {
                    self.selection.sample(x, y) as f32 / 255.0
                } else {
                    1.0
                };
                if sel_f <= 0.0 {
                    continue;
                }
                let mut s = src_f;
                s.a *= sel_f * op;
                let dst = r.tiles.get_pixel(x - ox, y - oy);
                let out =
                    crate::blend::blend_pixel_at(dst.to_f32(), s, BlendMode::Normal, linear, x, y)
                        .to_rgba8();
                if out != dst {
                    r.tiles.set_pixel(x - ox, y - oy, out);
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(FillOutcome::Unchanged);
        }
        self.commit_tree_change(label, before_layers, before_active, before_target, true);
        Ok(FillOutcome::Painted)
    }

    /// Why a fill over `target` at `opacity` would paint nothing.
    ///
    /// The fill commands ask this before touching tiles, so a refusal comes back
    /// as a [`FillRefusal`] instead of a fill that silently paints nothing.
    pub(crate) fn fill_refusal(&self, target: FillTarget, opacity: f32) -> Option<FillRefusal> {
        if self
            .layer(self.active_layer_id)
            .and_then(Layer::as_raster)
            .is_none()
        {
            return Some(FillRefusal::NoRasterLayer);
        }
        if opacity.clamp(0.0, 1.0) <= 0.0 {
            return Some(FillRefusal::ZeroOpacity);
        }
        let has_sel = !self.selection.is_empty();
        match target {
            FillTarget::Rect(rect) => {
                let area = self.clamped_fill_rect(rect);
                if area.is_empty() {
                    return Some(FillRefusal::OffSheet);
                }
                if has_sel && self.selection.bounds().intersect(area).is_empty() {
                    return Some(FillRefusal::OutsideSelection);
                }
            }
            FillTarget::Seed((x, y)) => {
                if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
                    return Some(FillRefusal::OffSheet);
                }
                if has_sel && self.selection.sample(x, y) == 0 {
                    return Some(FillRefusal::OutsideSelection);
                }
            }
        }
        None
    }

    /// `rect` — the whole sheet when `None` — clipped to the sheet.
    fn clamped_fill_rect(&self, rect: Option<PixelRect>) -> PixelRect {
        let Some(rect) = rect else {
            return PixelRect::new(0, 0, self.width, self.height);
        };
        let x0 = rect.x.max(0);
        let y0 = rect.y.max(0);
        let x1 = (rect.x + rect.w as i32).min(self.width as i32).max(x0);
        let y1 = (rect.y + rect.h as i32).min(self.height as i32).max(y0);
        PixelRect::new(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32)
    }

    /// Strokes along the active selection border (or document boundary) with `color`, `width` px, and `opacity`.
    pub fn stroke_selection(&mut self, color: ColorRgba8, width: u32, opacity: f32) -> bool {
        let id = self.active_layer_id;
        let w = self.width;
        let h = self.height;
        if self.layer(id).and_then(Layer::as_raster).is_none() || width == 0 {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let op = opacity.clamp(0.0, 1.0);
        let linear = self.linear_blending;

        let mut seeds: Vec<(i32, i32)> = Vec::new();
        if self.selection.is_empty() {
            for x in 0..w as i32 {
                seeds.push((x, 0));
                seeds.push((x, h as i32 - 1));
            }
            for y in 0..h as i32 {
                seeds.push((0, y));
                seeds.push((w as i32 - 1, y));
            }
        } else {
            for &(p0, p1) in self.selection.contour_runs() {
                let steps = ((p1[0] - p0[0]).abs().max((p1[1] - p0[1]).abs())).max(1);
                for s in 0..=steps {
                    let t = s as f32 / steps as f32;
                    let x = (p0[0] as f32 + (p1[0] - p0[0]) as f32 * t).round() as i32;
                    let y = (p0[1] as f32 + (p1[1] - p0[1]) as f32 * t).round() as i32;
                    seeds.push((x, y));
                }
            }
        }

        let rad = ((width as f32) * 0.5).max(0.5);
        let ri = rad.ceil() as i32;
        let r2 = rad * rad;
        let mut stamp_set = std::collections::HashSet::new();
        for (sx, sy) in seeds {
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    if (dx * dx + dy * dy) as f32 <= r2 {
                        let px = sx + dx;
                        let py = sy + dy;
                        if px >= 0 && py >= 0 && px < w as i32 && py < h as i32 {
                            stamp_set.insert((px, py));
                        }
                    }
                }
            }
        }

        let src_f = color.to_f32();
        let Some(r) = self.layer_mut(id).and_then(Layer::as_raster_mut) else {
            return false;
        };
        let ox = r.offset_x;
        let oy = r.offset_y;
        for (px, py) in stamp_set {
            let mut s = src_f;
            s.a *= op;
            let dst = r.tiles.get_pixel(px - ox, py - oy).to_f32();
            let out = crate::blend::blend_pixel_at(dst, s, BlendMode::Normal, linear, px, py);
            r.tiles.set_pixel(px - ox, py - oy, out.to_rgba8());
        }

        self.commit_tree_change("Stroke", before_layers, before_active, before_target, true);
        true
    }

    pub fn toggle_layer_visible(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();
        let next_vis = !layer.visible;

        if let Some(l) = self.layer_mut(id) {
            l.visible = next_vis;
        }
        let label = if next_vis {
            format!("Show Layer ({name})")
        } else {
            format!("Hide Layer ({name})")
        };
        self.commit_tree_change(label, before_layers, before_active, before_target, true);
        true
    }

    pub fn toggle_layer_lock_alpha(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if layer.is_group() {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();
        let next_lock = !layer.lock_alpha;

        if let Some(l) = self.layer_mut(id) {
            l.lock_alpha = next_lock;
        }
        self.commit_tree_change(
            format!("Lock Alpha ({name})"),
            before_layers,
            before_active,
            before_target,
            false,
        );
        true
    }

    pub fn rename_layer(&mut self, id: LayerId, new_name: String) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if layer.name == trimmed {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        if let Some(l) = self.layer_mut(id) {
            l.name = trimmed.to_string();
        }
        self.commit_tree_change(
            format!("Rename Layer ({trimmed})"),
            before_layers,
            before_active,
            before_target,
            false,
        );
        true
    }

    /// Adds a reveal-all (`255`) or hide-all (`0`) mask to `id` if it has none.
    pub fn add_layer_mask(&mut self, id: LayerId, reveal_all: bool) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if layer.mask.is_some() {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();

        if let Some(l) = self.layer_mut(id) {
            l.mask = Some(MaskTileGrid::new(if reveal_all { 255 } else { 0 }));
            l.mask_enabled = true;
        }
        self.active_layer_id = id;
        self.paint_target = PaintTarget::LayerMask;
        let label = if reveal_all {
            format!("Add Reveal Mask ({name})")
        } else {
            format!("Add Hide Mask ({name})")
        };
        self.commit_tree_change(
            label,
            before_layers,
            before_active,
            before_target,
            !reveal_all,
        );
        true
    }

    pub fn invert_layer_mask(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if layer.mask.is_none() {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();

        if let Some(l) = self.layer_mut(id)
            && let Some(mask) = l.mask.as_mut()
        {
            mask.invert();
        }
        self.commit_tree_change(
            format!("Invert Mask ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    pub fn toggle_layer_mask_enabled(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if layer.mask.is_none() {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();
        let next = !layer.mask_enabled;

        if let Some(l) = self.layer_mut(id) {
            l.mask_enabled = next;
        }
        self.commit_tree_change(
            if next {
                format!("Enable Mask ({name})")
            } else {
                format!("Disable Mask ({name})")
            },
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    pub fn delete_layer_mask(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if layer.mask.is_none() {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let name = layer.name.clone();

        if let Some(l) = self.layer_mut(id) {
            l.mask = None;
            l.mask_enabled = true;
        }
        if self.active_layer_id == id {
            self.paint_target = PaintTarget::LayerContent;
        }
        self.commit_tree_change(
            format!("Delete Mask ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    pub fn swap_fg_bg(&mut self) {
        std::mem::swap(&mut self.foreground, &mut self.background);
    }

    pub fn reset_fg_bg(&mut self) {
        self.foreground = ColorRgba8::BLACK;
        self.background = ColorRgba8::WHITE;
    }

    pub fn add_guide(&mut self, axis: GuideAxis, position: f32) -> u64 {
        let id = self.next_guide_id;
        self.next_guide_id += 1;
        self.guides.push(Guide { id, axis, position });
        id
    }

    pub fn move_guide(&mut self, id: u64, position: f32) {
        if let Some(g) = self.guides.iter_mut().find(|g| g.id == id) {
            g.position = position;
        }
    }

    pub fn remove_guide(&mut self, id: u64) {
        self.guides.retain(|g| g.id != id);
    }

    pub fn clear_guides(&mut self) {
        self.guides.clear();
    }

    fn commit_selection_change(&mut self, label: impl Into<String>, before: SelectionMask) {
        let after = self.selection.clone();
        self.history.push(HistoryEntry {
            label: label.into(),
            action: HistoryAction::SelectionChange { before, after },
            dirty_rect: PixelRect::EMPTY,
        });
    }

    pub fn select_all(&mut self) {
        let before = self.selection.clone();
        self.selection.select_all(self.width, self.height);
        self.commit_selection_change("Select All", before);
    }

    pub fn deselect(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let before = self.selection.clone();
        self.selection.clear();
        self.commit_selection_change("Deselect", before);
        true
    }

    /// Nudges the selection border without moving layer pixels.
    pub fn nudge_selection(&mut self, dx: i32, dy: i32) -> bool {
        if self.selection.is_empty() || (dx == 0 && dy == 0) {
            return false;
        }
        let before = self.selection.clone();
        if !self.selection.translate(dx, dy, self.width, self.height) {
            return false;
        }
        self.commit_selection_change("Nudge Selection", before);
        true
    }

    pub fn invert_selection(&mut self) {
        let before = self.selection.clone();
        self.selection.invert(self.width, self.height);
        self.commit_selection_change("Invert Selection", before);
    }

    pub fn apply_marquee(&mut self, mode: MarqueeMode, rect: PixelRect, op: SelectionOp) {
        let before = self.selection.clone();
        self.selection
            .apply_marquee(mode, rect, op, self.width, self.height);
        self.commit_selection_change("Marquee Selection", before);
    }

    pub fn apply_lasso_polygon(&mut self, points: &[(f32, f32)], op: SelectionOp) {
        if points.len() < 3 {
            return;
        }
        let before = self.selection.clone();
        self.selection
            .apply_polygon(points, op, self.width, self.height);
        self.commit_selection_change("Lasso Selection", before);
    }

    pub fn apply_magic_wand(
        &mut self,
        start_x: i32,
        start_y: i32,
        tolerance: u8,
        contiguous: bool,
        op: SelectionOp,
    ) {
        let before = self.selection.clone();
        let flat = self.export_flattened_rgba8();
        self.selection.apply_magic_wand_rgba(
            &flat,
            self.width,
            self.height,
            start_x,
            start_y,
            tolerance,
            contiguous,
            op,
        );
        self.commit_selection_change("Magic Wand", before);
    }

    pub fn feather_selection(&mut self, radius: f32) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let before = self.selection.clone();
        self.selection.feather(radius, self.width, self.height);
        self.commit_selection_change(format!("Feather ({radius:.1} px)"), before);
        true
    }

    pub fn expand_contract_selection(&mut self, delta: i32) -> bool {
        if self.selection.is_empty() || delta == 0 {
            return false;
        }
        let before = self.selection.clone();
        self.selection
            .expand_contract(delta, self.width, self.height);
        let label = if delta > 0 {
            format!("Expand Selection (+{delta} px)")
        } else {
            format!("Contract Selection ({delta} px)")
        };
        self.commit_selection_change(label, before);
        true
    }

    /// Clears pixels inside the active selection on the active raster layer.
    pub fn delete_selected_pixels(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let doc_bounds = PixelRect::new(0, 0, self.width, self.height);
        let sel_bounds = self.selection.bounds().intersect(doc_bounds);
        if sel_bounds.is_empty() {
            return false;
        }
        let layer_id = self.active_layer_id;
        let sel_clone = self.selection.clone();
        let Some(layer) = self.layer_mut(layer_id) else {
            return false;
        };
        if layer.lock_alpha {
            return false;
        }
        let Some(raster) = layer.as_raster_mut() else {
            return false;
        };
        let offset_x = raster.offset_x;
        let offset_y = raster.offset_y;
        let layer_rect = PixelRect::new(
            sel_bounds.x - offset_x,
            sel_bounds.y - offset_y,
            sel_bounds.w,
            sel_bounds.h,
        );

        let mut before = std::collections::HashMap::new();
        for coord in layer_rect.covered_tiles() {
            let Some(existing) = raster.tiles.get_tile(coord).cloned() else {
                continue;
            };
            before.insert(coord, Some(existing));
            let overlap = layer_rect.intersect(coord.pixel_rect());
            let (lox, loy) = coord.pixel_origin();
            let tile_mut = raster.tiles.get_tile_mut(coord);
            for ly in overlap.y..overlap.bottom() {
                let doc_y = ly + offset_y;
                let ty = (ly - loy) as u32;
                for lx in overlap.x..overlap.right() {
                    let doc_x = lx + offset_x;
                    let sel_a = sel_clone.sample(doc_x, doc_y);
                    if sel_a == 0 {
                        continue;
                    }
                    let tx = (lx - lox) as u32;
                    let mut px = tile_mut.get_pixel(tx, ty);
                    if px.a == 0 {
                        continue;
                    }
                    let keep = 1.0 - (sel_a as f32 / 255.0);
                    px.a = (px.a as f32 * keep).round().clamp(0.0, 255.0) as u8;
                    tile_mut.set_pixel(tx, ty, px);
                }
            }
        }

        if before.is_empty() {
            return false;
        }

        let mut after = std::collections::HashMap::with_capacity(before.len());
        for &coord in before.keys() {
            raster.tiles.prune_empty_tile(coord);
            after.insert(coord, raster.tiles.get_tile(coord).cloned());
        }

        self.dirty.mark_rect(sel_bounds);
        self.history.push(HistoryEntry {
            label: "Delete Selection".to_string(),
            action: HistoryAction::TileEdit(LayerTileDiff {
                layer_id,
                before,
                after,
            }),
            dirty_rect: sel_bounds,
        });
        true
    }

    /// Fills the active mask with `color`'s luminance, inside the selection when one exists.
    /// This is the mask counterpart of [`Self::fill_selection`], refusals included.
    pub fn fill_selected_mask(
        &mut self,
        color: ColorRgba8,
        opacity: f32,
    ) -> Result<FillOutcome, FillRefusal> {
        self.fill_mask_selection(color, opacity, "Fill Mask Selection")
    }

    /// Delete on a targeted layer mask: fills the selected mask area with the luminance of
    /// the document background color. A mask has no transparency, so this is the mask equivalent
    /// of clearing a normal layer's pixels.
    pub fn delete_selected_mask_pixels(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let color = self.background;
        matches!(
            self.fill_mask_selection(color, 1.0, "Delete Mask Selection"),
            Ok(FillOutcome::Painted)
        )
    }

    fn fill_mask_selection(
        &mut self,
        color: ColorRgba8,
        opacity: f32,
        label: &str,
    ) -> Result<FillOutcome, FillRefusal> {
        let doc_bounds = PixelRect::new(0, 0, self.width, self.height);
        let has_selection = !self.selection.is_empty();
        let sel_bounds = if has_selection {
            self.selection.bounds().intersect(doc_bounds)
        } else {
            doc_bounds
        };
        if sel_bounds.is_empty() {
            return Err(FillRefusal::OffSheet);
        }
        let layer_id = self.active_layer_id;
        let sel_clone = self.selection.clone();
        let color_f = color.to_f32();
        let fill = ((0.299 * color_f.r + 0.587 * color_f.g + 0.114 * color_f.b).clamp(0.0, 1.0)
            * 255.0)
            .round() as u8;
        if opacity <= 0.0 {
            return Err(FillRefusal::ZeroOpacity);
        }
        let op = opacity.clamp(0.0, 1.0) * (color.a as f32 / 255.0);
        let Some(layer) = self.layer_mut(layer_id) else {
            return Err(FillRefusal::NoRasterLayer);
        };
        let Some(mask) = layer.mask.as_mut() else {
            return Err(FillRefusal::NoMask);
        };
        if op <= 0.0 {
            // A fully transparent colour paints nothing; that is not a refusal.
            return Ok(FillOutcome::Unchanged);
        }

        let mut before = HashMap::new();
        let mut changed = false;
        for coord in sel_bounds.covered_tiles() {
            before.insert(coord, mask.get_tile(coord).cloned());
            let overlap = sel_bounds.intersect(coord.pixel_rect());
            for y in overlap.y..overlap.bottom() {
                for x in overlap.x..overlap.right() {
                    let sel_a = if has_selection {
                        sel_clone.sample(x, y)
                    } else {
                        255
                    };
                    if sel_a == 0 {
                        continue;
                    }
                    let old = mask.sample(x, y);
                    let t = sel_a as f32 / 255.0 * op;
                    let new = (old as f32 + (fill as f32 - old as f32) * t)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    if new != old {
                        mask.set_pixel(x, y, new);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return Ok(FillOutcome::Unchanged);
        }

        let mut after = HashMap::with_capacity(before.len());
        for &coord in before.keys() {
            mask.prune_default_tile(coord);
            after.insert(coord, mask.get_tile(coord).cloned());
        }
        self.dirty.mark_rect(sel_bounds);
        self.history.push(HistoryEntry {
            label: label.to_string(),
            action: HistoryAction::MaskEdit(LayerMaskDiff {
                layer_id,
                before,
                after,
            }),
            dirty_rect: sel_bounds,
        });
        Ok(FillOutcome::Painted)
    }

    /// Crops the document to `rect`, optionally deleting pixels outside the crop box.
    pub fn crop_document(&mut self, rect: PixelRect, delete_cropped_pixels: bool) -> bool {
        if rect.w == 0 || rect.h == 0 {
            return false;
        }
        let before_width = self.width;
        let before_height = self.height;
        let before_layers = self.layers.clone();
        let before_selection = self.selection.clone();

        self.width = rect.w.max(1);
        self.height = rect.h.max(1);
        self.selection.clear();

        for l in &mut self.layers {
            crop_layer_recursive(l, rect, delete_cropped_pixels, self.width, self.height);
        }
        for g in &mut self.guides {
            match g.axis {
                GuideAxis::Horizontal => g.position -= rect.y as f32,
                GuideAxis::Vertical => g.position -= rect.x as f32,
            }
        }

        self.dirty.mark_full();
        self.history.push(HistoryEntry {
            label: format!("Crop ({}x{})", self.width, self.height),
            action: HistoryAction::DocumentResize {
                before_width,
                before_height,
                before_layers,
                before_selection,
                after_width: self.width,
                after_height: self.height,
                after_layers: self.layers.clone(),
                after_selection: self.selection.clone(),
            },
            dirty_rect: PixelRect::EMPTY,
        });
        true
    }

    /// Crops the document after straightening the image by `angle_degrees` around the crop
    /// center. Positive angles rotate the image clockwise. Unlike a crop-box-only preview, the
    /// layer pixels themselves are inverse-sampled into the extracted rectangle.
    pub fn crop_document_rotated(
        &mut self,
        rect: PixelRect,
        angle_degrees: f32,
        delete_cropped_pixels: bool,
    ) -> bool {
        if rect.w == 0 || rect.h == 0 {
            return false;
        }
        let angle_rad = angle_degrees.to_radians();
        if !angle_rad.is_finite() || angle_rad.abs() < 1e-6 {
            return self.crop_document(rect, delete_cropped_pixels);
        }

        let before_width = self.width;
        let before_height = self.height;
        let before_layers = self.layers.clone();
        let before_selection = self.selection.clone();
        let old_width = self.width;
        let old_height = self.height;

        self.width = rect.w.max(1);
        self.height = rect.h.max(1);
        self.selection.clear();

        for l in &mut self.layers {
            crop_layer_recursive_rotated(
                l,
                rect,
                angle_rad,
                delete_cropped_pixels,
                self.width,
                self.height,
                old_width,
                old_height,
            );
        }
        for g in &mut self.guides {
            match g.axis {
                GuideAxis::Horizontal => g.position -= rect.y as f32,
                GuideAxis::Vertical => g.position -= rect.x as f32,
            }
        }

        self.dirty.mark_full();
        self.history.push(HistoryEntry {
            label: format!(
                "Straighten Crop ({}x{}, {:.1}\u{00b0})",
                self.width,
                self.height,
                angle_degrees.rem_euclid(360.0)
            ),
            action: HistoryAction::DocumentResize {
                before_width,
                before_height,
                before_layers,
                before_selection,
                after_width: self.width,
                after_height: self.height,
                after_layers: self.layers.clone(),
                after_selection: self.selection.clone(),
            },
            dirty_rect: PixelRect::EMPTY,
        });
        true
    }

    /// Resizes the entire document and resamples all raster/vector/text layers.
    pub fn resize_image(&mut self, new_w: u32, new_h: u32, filter: ResampleFilter) -> bool {
        let nw = new_w.clamp(1, 16384);
        let nh = new_h.clamp(1, 16384);
        if nw == self.width && nh == self.height {
            return false;
        }
        let before_width = self.width;
        let before_height = self.height;
        let before_layers = self.layers.clone();
        let before_selection = self.selection.clone();

        let sx = nw as f32 / before_width as f32;
        let sy = nh as f32 / before_height as f32;

        for l in &mut self.layers {
            resize_layer_recursive(l, before_width, before_height, nw, nh, sx, sy, filter);
        }
        for g in &mut self.guides {
            match g.axis {
                GuideAxis::Horizontal => g.position *= sy,
                GuideAxis::Vertical => g.position *= sx,
            }
        }
        self.width = nw;
        self.height = nh;
        self.selection.clear();
        self.dirty.mark_full();

        self.history.push(HistoryEntry {
            label: format!("Image Size ({nw}x{nh})"),
            action: HistoryAction::DocumentResize {
                before_width,
                before_height,
                before_layers,
                before_selection,
                after_width: self.width,
                after_height: self.height,
                after_layers: self.layers.clone(),
                after_selection: self.selection.clone(),
            },
            dirty_rect: PixelRect::EMPTY,
        });
        true
    }

    /// Changes canvas dimensions around `anchor` without scaling layer pixels.
    pub fn resize_canvas(&mut self, new_w: u32, new_h: u32, anchor: Anchor9) -> bool {
        let nw = new_w.clamp(1, 16384);
        let nh = new_h.clamp(1, 16384);
        if nw == self.width && nh == self.height {
            return false;
        }
        let before_width = self.width;
        let before_height = self.height;
        let before_layers = self.layers.clone();
        let before_selection = self.selection.clone();

        let (dx, dy) = anchor.offset_for(before_width, before_height, nw, nh);
        self.width = nw;
        self.height = nh;
        self.selection.clear();
        for l in &mut self.layers {
            translate_layer_tree(l, dx, dy, nw, nh);
        }
        for g in &mut self.guides {
            match g.axis {
                GuideAxis::Horizontal => g.position += dy as f32,
                GuideAxis::Vertical => g.position += dx as f32,
            }
        }
        self.dirty.mark_full();

        self.history.push(HistoryEntry {
            label: format!("Canvas Size ({nw}x{nh})"),
            action: HistoryAction::DocumentResize {
                before_width,
                before_height,
                before_layers,
                before_selection,
                after_width: self.width,
                after_height: self.height,
                after_layers: self.layers.clone(),
                after_selection: self.selection.clone(),
            },
            dirty_rect: PixelRect::EMPTY,
        });
        true
    }

    /// Rotates the whole canvas in 90° increments (positive = clockwise).
    pub fn rotate_canvas(&mut self, quarter_turns: i32) -> bool {
        match quarter_turns.rem_euclid(4) {
            0 => false,
            1 => self.transform_canvas(CanvasTransform::Rotate90CW),
            2 => self.transform_canvas(CanvasTransform::Rotate180),
            _ => self.transform_canvas(CanvasTransform::Rotate90CCW),
        }
    }

    /// Mirrors the whole canvas horizontally or vertically.
    pub fn flip_canvas(&mut self, horizontal: bool) -> bool {
        self.transform_canvas(if horizontal {
            CanvasTransform::FlipHorizontal
        } else {
            CanvasTransform::FlipVertical
        })
    }

    fn transform_canvas(&mut self, t: CanvasTransform) -> bool {
        let old_w = self.width;
        let old_h = self.height;
        if old_w == 0 || old_h == 0 {
            return false;
        }
        let (new_w, new_h) = if t.swaps_axes() {
            (old_h, old_w)
        } else {
            (old_w, old_h)
        };
        let before_width = self.width;
        let before_height = self.height;
        let before_layers = self.layers.clone();
        let before_selection = self.selection.clone();

        for l in &mut self.layers {
            transform_layer_tree_canvas(l, old_w, old_h, new_w, new_h, t);
        }

        // Guides are lines, so map two points and derive the new orientation.
        let mut guides = self.guides.clone();
        for g in &mut guides {
            let (ax, ay, bx, by) = match g.axis {
                GuideAxis::Horizontal => {
                    let y = g.position.round() as i32;
                    (0, y, 1, y)
                }
                GuideAxis::Vertical => {
                    let x = g.position.round() as i32;
                    (x, 0, x, 1)
                }
            };
            let (nax, nay) = t.map_pixel(old_w, old_h, ax, ay);
            let (nbx, nby) = t.map_pixel(old_w, old_h, bx, by);
            if nay == nby {
                g.axis = GuideAxis::Horizontal;
                g.position = nay as f32;
            } else {
                g.axis = GuideAxis::Vertical;
                g.position = nax.min(nbx) as f32;
            }
        }
        self.guides = guides;

        self.selection.remap(old_w, old_h, new_w, new_h, |x, y| {
            t.map_pixel(old_w, old_h, x, y)
        });
        self.width = new_w;
        self.height = new_h;
        self.dirty.mark_full();
        self.history.push(HistoryEntry {
            label: t.label().to_string(),
            action: HistoryAction::DocumentResize {
                before_width,
                before_height,
                before_layers,
                before_selection,
                after_width: self.width,
                after_height: self.height,
                after_layers: self.layers.clone(),
                after_selection: self.selection.clone(),
            },
            dirty_rect: PixelRect::new(0, 0, new_w, new_h),
        });
        true
    }

    /// Wraps the active layer in a new folder group (Layer > Group Layers, Ctrl+G).
    pub fn group_active_layer(&mut self, name: impl Into<String>) -> Option<LayerId> {
        let id = self.active_layer_id;
        self.group_layers(&[id], name)
    }

    /// Wraps `ids` (bottom-to-top stacking order) inside a new folder group.
    pub fn group_layers(&mut self, ids: &[LayerId], name: impl Into<String>) -> Option<LayerId> {
        let first = *ids.first()?;
        if ids.iter().any(|id| self.layer(*id).is_none()) {
            return None;
        }
        let (parent_id, idx) = self.find_parent_and_index(first)?;
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let group_id = self.alloc_layer_id();
        let mut group = Layer::new_group(group_id, name);
        for &id in ids {
            if let Some(layer) = remove_layer_from_tree(&mut self.layers, id)
                && let Some(g) = group.as_group_mut()
            {
                g.expanded = true;
                g.children.push(layer);
            }
        }
        let insert_at = match parent_id {
            Some(p) => self
                .layer(p)
                .and_then(Layer::as_group)
                .map_or(0, |g| idx.min(g.children.len())),
            None => idx.min(self.layers.len()),
        };
        insert_layer_into_tree(&mut self.layers, parent_id, insert_at, group);
        self.active_layer_id = group_id;
        self.paint_target = PaintTarget::LayerContent;
        self.commit_tree_change(
            "Group Layers",
            before_layers,
            before_active,
            before_target,
            true,
        );
        Some(group_id)
    }

    /// Dissolves a folder group, promoting its children into its parent (Ctrl+Shift+G).
    pub fn ungroup_layer(&mut self, id: LayerId) -> bool {
        let Some((parent_id, idx)) = self.find_parent_and_index(id) else {
            return false;
        };
        let Some(children) = self
            .layer(id)
            .and_then(Layer::as_group)
            .map(|g| g.children.clone())
        else {
            return false;
        };
        if children.is_empty() {
            return self.delete_layer(id);
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        remove_layer_from_tree(&mut self.layers, id);
        for (i, child) in children.iter().enumerate() {
            insert_layer_into_tree(&mut self.layers, parent_id, idx + i, child.clone());
        }
        self.active_layer_id = children.last().map_or(id, |c| c.id);
        self.paint_target = PaintTarget::LayerContent;
        self.commit_tree_change(
            "Ungroup Layers",
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Moves a layer to the top of its parent (Layer > Arrange > Bring to Front).
    pub fn bring_layer_to_front(&mut self, id: LayerId) -> bool {
        self.reorder_layer(id, true)
    }

    /// Moves a layer to the bottom of its parent (Layer > Arrange > Send to Back).
    pub fn send_layer_to_back(&mut self, id: LayerId) -> bool {
        self.reorder_layer(id, false)
    }

    fn reorder_layer(&mut self, id: LayerId, to_front: bool) -> bool {
        let Some((parent_id, idx)) = self.find_parent_and_index(id) else {
            return false;
        };
        let len = match parent_id {
            Some(p) => self
                .layer(p)
                .and_then(Layer::as_group)
                .map_or(0, |g| g.children.len()),
            None => self.layers.len(),
        };
        if len <= 1 {
            return false;
        }
        let target = if to_front { len - 1 } else { 0 };
        if idx == target {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let Some(layer) = remove_layer_from_tree(&mut self.layers, id) else {
            return false;
        };
        insert_layer_into_tree(&mut self.layers, parent_id, target, layer);
        self.active_layer_id = id;
        self.commit_tree_change(
            if to_front {
                "Bring to Front"
            } else {
                "Send to Back"
            },
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Replaces the selection with a `width`-pixel band along its border (Select > Modify > Border).
    pub fn border_selection(&mut self, width: u32) -> bool {
        if self.selection.is_empty() || width == 0 {
            return false;
        }
        let before = self.selection.clone();
        self.selection.border(width, self.width, self.height);
        self.commit_selection_change("Border Selection", before);
        true
    }

    /// Softens selection edges with an averaging window (Select > Modify > Smooth).
    pub fn smooth_selection(&mut self, radius: u32) -> bool {
        if self.selection.is_empty() || radius == 0 {
            return false;
        }
        let before = self.selection.clone();
        self.selection.smooth(radius, self.width, self.height);
        self.commit_selection_change("Smooth Selection", before);
        true
    }

    /// Moves, scales and rotates the selection around its bounding-box centre.
    pub fn transform_selection(
        &mut self,
        offset_x: f32,
        offset_y: f32,
        scale_x: f32,
        scale_y: f32,
        angle_deg: f32,
    ) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let before = self.selection.clone();
        if !self.selection.transform_affine(
            offset_x,
            offset_y,
            scale_x,
            scale_y,
            angle_deg,
            self.width,
            self.height,
        ) {
            return false;
        }
        self.commit_selection_change("Transform Selection", before);
        true
    }

    /// Selects pixels close to `target` across the flattened document (Select > Color Range).
    pub fn color_range_selection(
        &mut self,
        target: ColorRgba8,
        tolerance: u8,
        contiguous: bool,
        op: SelectionOp,
    ) -> bool {
        let flat = self.export_flattened_rgba8();
        let before = self.selection.clone();
        self.selection.apply_color_range_rgba(
            &flat,
            self.width,
            self.height,
            target,
            tolerance,
            contiguous,
            op,
        );
        self.commit_selection_change("Color Range", before);
        true
    }

    /// Combines edge shift, smoothing, feathering and edge contrast in one refinement step.
    pub fn refine_selection(
        &mut self,
        smooth: u32,
        feather: f32,
        contrast: f32,
        shift: i32,
    ) -> bool {
        if self.selection.is_empty()
            || (smooth == 0 && feather <= 0.05 && contrast.abs() < 1e-3 && shift == 0)
        {
            return false;
        }
        let before = self.selection.clone();
        self.selection
            .refine(smooth, feather, contrast, shift, self.width, self.height);
        self.commit_selection_change("Refine Selection", before);
        true
    }

    /// Stores the current selection under `name` (Select > Save Selection).
    pub fn save_selection(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || self.selection.is_empty() {
            return false;
        }
        let saved = SavedSelection {
            name: name.to_string(),
            selection: self.selection.clone(),
        };
        if let Some(existing) = self.saved_selections.iter_mut().find(|s| s.name == name) {
            *existing = saved;
        } else {
            self.saved_selections.push(saved);
        }
        true
    }

    /// Restores a saved selection as one undoable replacement of the current
    /// selection. A saved selection that misses this sheet restores as nothing.
    pub fn load_selection(&mut self, name: &str) -> bool {
        let Some(saved) = self
            .saved_selections
            .iter()
            .find(|s| s.name == name)
            .cloned()
        else {
            return false;
        };
        let before = self.selection.clone();
        let mut selection = saved.selection;
        // A selection saved on a larger canvas may not reach this one at all;
        // keeping it would leave every masked command working on nothing.
        let sheet = PixelRect::new(0, 0, self.width, self.height);
        if selection.bounds().intersect(sheet).is_empty() {
            selection.clear();
        }
        self.selection = selection;
        self.selection.bump_revision();
        // Loading nothing over nothing leaves nothing to undo.
        if !before.is_empty() || !self.selection.is_empty() {
            self.commit_selection_change("Load Selection", before);
        }
        true
    }

    /// Removes a named saved selection. This does not change the active selection.
    pub fn delete_saved_selection(&mut self, name: &str) -> bool {
        let before = self.saved_selections.len();
        self.saved_selections.retain(|s| s.name != name);
        self.saved_selections.len() != before
    }

    /// Returns the next unused `Alpha N` channel name.
    pub fn next_alpha_name(&self) -> String {
        for n in 1.. {
            let candidate = format!("Alpha {n}");
            if !self.saved_selections.iter().any(|s| s.name == candidate) {
                return candidate;
            }
        }
        unreachable!()
    }

    /// Saves the active selection as an alpha channel. `name` may be empty, in which case an
    /// unused `Alpha N` name is generated. Returns the channel name on success.
    pub fn save_selection_channel(&mut self, name: &str) -> Option<String> {
        if self.selection.is_empty() {
            return None;
        }
        let name = if name.trim().is_empty() {
            self.next_alpha_name()
        } else {
            name.trim().to_string()
        };
        self.save_selection(&name).then_some(name)
    }

    /// Duplicates an alpha channel into a uniquely named copy.
    pub fn duplicate_saved_selection(&mut self, name: &str) -> Option<String> {
        let source = self
            .saved_selections
            .iter()
            .find(|s| s.name == name)?
            .clone();
        let base = format!("{} copy", source.name);
        let name = Self::unique_name(&base, self.saved_selections.iter().map(|s| s.name.as_str()));
        self.saved_selections.push(SavedSelection {
            name: name.clone(),
            selection: source.selection,
        });
        Some(name)
    }

    fn unique_name<'a>(base: &str, used: impl Iterator<Item = &'a str>) -> String {
        let used: Vec<&str> = used.collect();
        if !used.contains(&base) {
            return base.to_string();
        }
        for n in 1.. {
            let candidate = format!("{base} {n}");
            if !used.contains(&candidate.as_str()) {
                return candidate;
            }
        }
        unreachable!()
    }

    /// Enters or leaves Quick Mask editing. Selection data is the authoritative mask, so entering
    /// and leaving never changes the current selection.
    pub fn set_quick_mask_active(&mut self, active: bool) {
        if self.quick_mask_active != active {
            self.quick_mask_active = active;
            self.dirty.mark_full();
        }
    }

    pub fn toggle_quick_mask(&mut self) -> bool {
        self.set_quick_mask_active(!self.quick_mask_active);
        self.quick_mask_active
    }

    /// Grows the active selection into neighbouring pixels whose color is within `tolerance`
    /// of the selection's average color (Select > Grow).
    pub fn grow_selection(&mut self, tolerance: u8) -> bool {
        self.expand_selection_by_color(tolerance, true)
    }

    /// Extends the selection to every similar-colored pixel in the document (Select > Similar).
    pub fn similar_selection(&mut self, tolerance: u8) -> bool {
        self.expand_selection_by_color(tolerance, false)
    }

    fn expand_selection_by_color(&mut self, tolerance: u8, adjacent_only: bool) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let doc_bounds = PixelRect::new(0, 0, self.width, self.height);
        let sel_bounds = self.selection.bounds().intersect(doc_bounds);
        if sel_bounds.is_empty() {
            return false;
        }

        let bytes = composite_doc_rect(self, sel_bounds);
        if bytes.is_empty() || sel_bounds.w == 0 {
            return false;
        }
        let (mut sr, mut sg, mut sb, mut n) = (0_u64, 0_u64, 0_u64, 0_u64);
        for (i, px) in bytes.as_chunks::<4>().0.iter().enumerate() {
            let x = sel_bounds.x + (i as i32 % sel_bounds.w as i32);
            let y = sel_bounds.y + (i as i32 / sel_bounds.w as i32);
            if self.selection.sample(x, y) > 0 && px[3] > 0 {
                sr += px[0] as u64;
                sg += px[1] as u64;
                sb += px[2] as u64;
                n += 1;
            }
        }
        if n == 0 {
            return false;
        }
        let avg = [(sr / n) as i32, (sg / n) as i32, (sb / n) as i32];
        let tol = tolerance.max(1) as i32;

        let scan = if adjacent_only {
            self.selection.bounds().expand(2).intersect(doc_bounds)
        } else {
            doc_bounds
        };
        let scan_bytes = composite_doc_rect(self, scan);
        if scan_bytes.is_empty() || scan.w == 0 {
            return false;
        }

        let mut pts = Vec::new();
        for (i, px) in scan_bytes.as_chunks::<4>().0.iter().enumerate() {
            let x = scan.x + (i as i32 % scan.w as i32);
            let y = scan.y + (i as i32 / scan.w as i32);
            if px[3] == 0 || self.selection.sample(x, y) > 0 {
                continue;
            }
            let d = (px[0] as i32 - avg[0])
                .abs()
                .max((px[1] as i32 - avg[1]).abs())
                .max((px[2] as i32 - avg[2]).abs());
            if d <= tol {
                pts.push((x, y, 255_u8));
            }
        }
        if pts.is_empty() {
            return false;
        }

        let before = self.selection.clone();
        self.selection.add_points(&pts, self.width, self.height);
        self.commit_selection_change(
            if adjacent_only {
                "Grow Selection"
            } else {
                "Similar"
            },
            before,
        );
        true
    }

    /// Commits a Move Tool translation of `id` from `before_layers` as one undo step.
    pub fn commit_layer_move(&mut self, id: LayerId, before_layers: Vec<Layer>) {
        let name = self
            .layer(id)
            .map_or_else(|| "Layer".to_string(), |l| l.name.clone());
        self.commit_tree_change(
            format!("Move ({name})"),
            before_layers,
            self.active_layer_id,
            self.paint_target,
            true,
        );
    }

    /// Moves a layer by whole document pixels for Move-tool arrow-key nudging.
    pub fn nudge_layer(&mut self, id: LayerId, dx: i32, dy: i32) -> bool {
        if dx == 0 && dy == 0 {
            return false;
        }
        let Some(layer) = self.layer(id) else {
            return false;
        };
        if matches!(&layer.kind, LayerKind::Adjustment(_) | LayerKind::Filter(_)) {
            return false;
        }
        let before_layers = self.layers.clone();
        let w = self.width;
        let h = self.height;
        let Some(layer) = self.layer_mut(id) else {
            return false;
        };
        translate_layer_tree(layer, dx, dy, w, h);
        self.commit_layer_move(id, before_layers);
        true
    }

    /// Deletes every selected layer that may be deleted, as one undo step.
    pub fn delete_selected_layers(&mut self) -> usize {
        let selected = self.selected_layer_ids();
        if selected.is_empty() {
            return 0;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let mut removed = 0usize;
        for id in selected {
            if self.is_background_locked(id) {
                continue;
            }
            if self.find_parent_and_index(id).is_none() {
                continue;
            }
            if remove_layer_from_tree(&mut self.layers, id).is_some() {
                removed += 1;
            }
        }
        if removed == 0 {
            return 0;
        }
        if self.layers.is_empty() {
            self.layers = before_layers;
            self.active_layer_id = before_active;
            self.paint_target = before_target;
            return 0;
        }
        if self.layer(self.active_layer_id).is_none() {
            self.active_layer_id = self.layers.last().map_or(before_active, |layer| layer.id);
            self.paint_target = PaintTarget::LayerContent;
        }
        self.selected_layer_ids = vec![self.active_layer_id];
        self.commit_tree_change(
            if removed == 1 {
                "Delete Layer".to_string()
            } else {
                format!("Delete {removed} Layers")
            },
            before_layers,
            before_active,
            before_target,
            true,
        );
        removed
    }

    /// Duplicates every selected layer (or group) as one undo step.
    pub fn duplicate_selected_layers(&mut self) -> usize {
        let selected = self.selected_layer_ids();
        if selected.is_empty() {
            return 0;
        }
        if selected.len() == 1 {
            return usize::from(self.duplicate_layer(selected[0]).is_some());
        }
        // A selected group already carries its selected children; copying both would double them.
        let top_level: Vec<LayerId> = selected
            .iter()
            .copied()
            .filter(|id| {
                !selected
                    .iter()
                    .any(|other| *other != *id && self.is_descendant(*other, *id))
            })
            .collect();
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;

        let mut copies = Vec::new();
        for id in top_level {
            let Some((parent_id, index)) = self.find_parent_and_index(id) else {
                continue;
            };
            let Some(original) = self.layer(id).cloned() else {
                continue;
            };
            let mut next_id = self.next_layer_id;
            let mut copy = original.clone_with_fresh_ids(&mut next_id);
            self.next_layer_id = next_id;
            copy.name = format!("{} copy", original.name);
            let new_id = copy.id;
            if insert_layer_into_tree(&mut self.layers, parent_id, index + 1, copy) {
                copies.push(new_id);
            }
        }
        if copies.is_empty() {
            self.layers = before_layers;
            return 0;
        }
        let count = copies.len();
        self.active_layer_id = copies.last().copied().unwrap_or(before_active);
        self.paint_target = PaintTarget::LayerContent;
        self.selected_layer_ids = copies;
        self.commit_tree_change(
            format!("Duplicate {count} Layers"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        count
    }

    /// Shows all selected layers when any are hidden, otherwise hides them all.
    pub fn toggle_selected_layers_visible(&mut self) -> bool {
        let selected = self.selected_layer_ids();
        if selected.is_empty() {
            return false;
        }
        let show = !selected
            .iter()
            .all(|id| self.layer(*id).is_some_and(|layer| layer.visible));
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        for id in &selected {
            if let Some(layer) = self.layer_mut(*id) {
                layer.visible = show;
            }
        }
        self.commit_tree_change(
            if show {
                "Show Layers".to_string()
            } else {
                "Hide Layers".to_string()
            },
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Locks every selected non-group layer when any is unlocked, otherwise unlocks them.
    pub fn toggle_selected_layers_lock_alpha(&mut self) -> bool {
        let selected = self.selected_layer_ids();
        let movable: Vec<LayerId> = selected
            .into_iter()
            .filter(|id| self.layer(*id).is_some_and(|layer| !layer.is_group()))
            .collect();
        if movable.is_empty() {
            return false;
        }
        let lock = !movable
            .iter()
            .all(|id| self.layer(*id).is_some_and(|layer| layer.lock_alpha));
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        for id in &movable {
            if let Some(layer) = self.layer_mut(*id) {
                layer.lock_alpha = lock;
            }
        }
        self.commit_tree_change(
            if lock {
                "Lock Alpha Layers".to_string()
            } else {
                "Unlock Alpha Layers".to_string()
            },
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Nudges every selected movable layer by the same offset as one undo step.
    pub fn nudge_selected_layers(&mut self, dx: i32, dy: i32) -> bool {
        if dx == 0 && dy == 0 {
            return false;
        }
        let selected = self.top_level_selected_layer_ids();
        if selected.len() <= 1 {
            return selected
                .first()
                .is_some_and(|id| self.nudge_layer(*id, dx, dy));
        }
        let movable: Vec<LayerId> = selected
            .into_iter()
            .filter(|id| {
                self.layer(*id).is_some_and(|layer| {
                    !matches!(&layer.kind, LayerKind::Adjustment(_) | LayerKind::Filter(_))
                })
            })
            .collect();
        if movable.is_empty() {
            return false;
        }
        let before_layers = self.layers.clone();
        let w = self.width;
        let h = self.height;
        for id in &movable {
            if let Some(layer) = self.layer_mut(*id) {
                translate_layer_tree(layer, dx, dy, w, h);
            }
        }
        let name = self
            .layer(self.active_layer_id)
            .map_or_else(|| "Layers".to_string(), |layer| layer.name.clone());
        self.commit_tree_change(
            format!("Move ({name})"),
            before_layers,
            self.active_layer_id,
            self.paint_target,
            true,
        );
        true
    }

    /// Aligns selected layers by their content bounds. Returns false with fewer than two.
    pub fn align_selected_layers(&mut self, align: LayerAlign) -> bool {
        let selected = self.top_level_selected_layer_ids();
        let mut bounds = Vec::new();
        for id in &selected {
            if let Some(rect) = self.selection_content_bounds(*id) {
                bounds.push((*id, rect));
            }
        }
        if bounds.len() < 2 {
            return false;
        }
        let union = bounds
            .iter()
            .fold(bounds[0].1, |acc, (_, rect)| acc.union(*rect));
        let before_layers = self.layers.clone();
        let w = self.width;
        let h = self.height;
        let mut moved = false;
        for (id, rect) in bounds {
            let dx = match align {
                LayerAlign::Left => union.x as i64 - rect.x as i64,
                LayerAlign::CenterHorizontal => {
                    (union.x + union.w as i32 / 2) as i64 - (rect.x + rect.w as i32 / 2) as i64
                }
                LayerAlign::Right => {
                    (union.x + union.w as i32) as i64 - (rect.x + rect.w as i32) as i64
                }
                _ => 0,
            };
            let dy = match align {
                LayerAlign::Top => union.y as i64 - rect.y as i64,
                LayerAlign::MiddleVertical => {
                    (union.y + union.h as i32 / 2) as i64 - (rect.y + rect.h as i32 / 2) as i64
                }
                LayerAlign::Bottom => {
                    (union.y + union.h as i32) as i64 - (rect.y + rect.h as i32) as i64
                }
                _ => 0,
            };
            if (dx != 0 || dy != 0)
                && let Some(layer) = self.layer_mut(id)
            {
                translate_layer_tree(layer, dx as i32, dy as i32, w, h);
                moved = true;
            }
        }
        if moved {
            self.commit_tree_change(
                "Align Layers",
                before_layers,
                self.active_layer_id,
                self.paint_target,
                true,
            );
        }
        moved
    }

    /// Spaces selected layers evenly between the first and last by center position.
    pub fn distribute_selected_layers(&mut self, axis: LayerDistribute) -> bool {
        let selected = self.top_level_selected_layer_ids();
        let mut bounds = Vec::new();
        for id in &selected {
            if let Some(rect) = self.selection_content_bounds(*id) {
                bounds.push((*id, rect));
            }
        }
        if bounds.len() < 3 {
            return false;
        }
        let center = |rect: &PixelRect| -> f64 {
            match axis {
                LayerDistribute::Horizontal => rect.x as f64 + rect.w as f64 / 2.0,
                LayerDistribute::Vertical => rect.y as f64 + rect.h as f64 / 2.0,
            }
        };
        bounds.sort_by(|a, b| center(&a.1).total_cmp(&center(&b.1)));
        let first = center(&bounds[0].1);
        let last = center(&bounds[bounds.len() - 1].1);
        let step = (last - first) / (bounds.len() - 1) as f64;
        let before_layers = self.layers.clone();
        let w = self.width;
        let h = self.height;
        let mut moved = false;
        for (index, (id, rect)) in bounds.iter().enumerate().skip(1).take(bounds.len() - 2) {
            let target = first + step * index as f64;
            let delta = target - center(rect);
            let (dx, dy) = match axis {
                LayerDistribute::Horizontal => (delta.round() as i32, 0),
                LayerDistribute::Vertical => (0, delta.round() as i32),
            };
            if (dx != 0 || dy != 0)
                && let Some(layer) = self.layer_mut(*id)
            {
                translate_layer_tree(layer, dx, dy, w, h);
                moved = true;
            }
        }
        if moved {
            self.commit_tree_change(
                "Distribute Layers",
                before_layers,
                self.active_layer_id,
                self.paint_target,
                true,
            );
        }
        moved
    }

    /// Content bounds used by align/distribute, with group bounds covering their children.
    fn selection_content_bounds(&self, id: LayerId) -> Option<PixelRect> {
        let layer = self.layer(id)?;
        match &layer.kind {
            LayerKind::Adjustment(_) | LayerKind::Filter(_) => None,
            LayerKind::Group(group) => {
                let mut union: Option<PixelRect> = None;
                for child in &group.children {
                    if let Some(rect) = self.selection_content_bounds(child.id) {
                        union = Some(union.map_or(rect, |acc| acc.union(rect)));
                    }
                }
                union
            }
            _ => Some(self.layer_bounds(id)),
        }
    }

    /// Moves all selected sibling layers with a dragged row, preserving their order.
    /// Falls back to a single-layer move when the selection spans parents or enters a group.
    pub fn move_selected_layers(
        &mut self,
        drag_id: LayerId,
        new_parent: Option<LayerId>,
        new_index: usize,
    ) -> bool {
        let selected = self.selected_layer_ids();
        let Some((drag_parent, _)) = self.find_parent_and_index(drag_id) else {
            return false;
        };
        if selected.len() <= 1 || new_parent != drag_parent {
            return self.move_layer_to(drag_id, new_parent, new_index);
        }
        let mut siblings: Vec<(usize, LayerId)> = selected
            .iter()
            .copied()
            .filter(|id| {
                !selected
                    .iter()
                    .any(|other| *other != *id && self.is_descendant(*other, *id))
            })
            .filter_map(|id| {
                self.find_parent_and_index(id)
                    .filter(|(parent, _)| *parent == drag_parent)
                    .map(|(_, index)| (index, id))
            })
            .collect();
        if siblings.len() <= 1 {
            return self.move_layer_to(drag_id, new_parent, new_index);
        }
        siblings.sort_by_key(|(index, _)| *index);
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let adjusted = new_index.saturating_sub(
            siblings
                .iter()
                .filter(|(index, _)| *index < new_index)
                .count(),
        );
        let mut removed = Vec::new();
        for (_, id) in &siblings {
            if let Some(layer) = remove_layer_from_tree(&mut self.layers, *id) {
                removed.push(layer);
            }
        }
        for (offset, layer) in removed.into_iter().enumerate() {
            insert_layer_into_tree(&mut self.layers, new_parent, adjusted + offset, layer);
        }
        self.commit_tree_change(
            "Move Layers",
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Returns content bounds of layer `id` in document space (used for Free Transform).
    pub fn layer_bounds(&self, id: LayerId) -> PixelRect {
        self.layer(id)
            .map_or(PixelRect::new(0, 0, self.width, self.height), |l| {
                layer_content_bounds(l, self.width, self.height)
            })
    }

    /// Applies a 4-corner Free Transform (scale, rotate, skew, perspective) to `id`.
    pub fn apply_free_transform(
        &mut self,
        id: LayerId,
        src_bounds: PixelRect,
        dst_quad: FreeTransformQuad,
        filter: ResampleFilter,
    ) -> bool {
        if src_bounds.is_empty() || self.layer(id).is_none() {
            return false;
        }
        let before_layers = self.layers.clone();
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        let w = self.width;
        let h = self.height;

        let Some(layer) = self.layer_mut(id) else {
            return false;
        };
        let name = layer.name.clone();
        if !transform_layer_in_place(layer, src_bounds, dst_quad, filter, w, h) {
            return false;
        }

        self.commit_tree_change(
            format!("Free Transform ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Live preview of a Free Transform: rebuilds the layer from `base` and re-applies the box,
    /// so the pixels follow the box while it is dragged. Pixels change, history does not.
    pub fn preview_free_transform(
        &mut self,
        id: LayerId,
        base: &Layer,
        src_bounds: PixelRect,
        dst_quad: FreeTransformQuad,
        filter: ResampleFilter,
    ) -> bool {
        if src_bounds.is_empty() || self.layer(id).is_none() {
            return false;
        }
        let w = self.width;
        let h = self.height;
        let before = self.layer_bounds(id);
        let ok = {
            let Some(layer) = self.layer_mut(id) else {
                return false;
            };
            *layer = base.clone();
            quad_is_rect(dst_quad, src_bounds)
                || transform_layer_in_place(layer, src_bounds, dst_quad, filter, w, h)
        };
        // Repaint just the ground the layer covered and now covers: a drag frame must not redo
        // the whole canvas.
        let after = self.layer_bounds(id);
        let doc_rect = PixelRect::new(0, 0, w, h);
        self.dirty
            .mark_rect(before.union(after).intersect(doc_rect));
        ok
    }

    /// Records a previewed transform as a single history step, with `base` as the "before" state.
    pub fn commit_previewed_transform(&mut self, id: LayerId, base: Layer) -> bool {
        let Some(name) = self.layer(id).map(|l| l.name.clone()) else {
            return false;
        };
        let mut before_layers = self.layers.clone();
        replace_layer_in_slice(&mut before_layers, id, base);
        let before_active = self.active_layer_id;
        let before_target = self.paint_target;
        self.commit_tree_change(
            format!("Free Transform ({name})"),
            before_layers,
            before_active,
            before_target,
            true,
        );
        true
    }

    /// Puts `layer` back where it was, dropping a previewed transform without a history step.
    pub fn restore_layer(&mut self, id: LayerId, layer: Layer) {
        if let Some(slot) = self.layer_mut(id) {
            *slot = layer;
            self.dirty.mark_full();
        }
    }

    /// Flips layer `id` horizontally or vertically around its content center.
    pub fn flip_layer(&mut self, id: LayerId, horizontal: bool) -> bool {
        let bounds = self.layer_bounds(id);
        let mut quad = FreeTransformQuad::from_rect(bounds);
        if horizontal {
            quad.flip_horizontal();
        } else {
            quad.flip_vertical();
        }
        self.apply_free_transform(id, bounds, quad, ResampleFilter::Nearest)
    }

    /// Samples the composited canvas color centered at `(x, y)` averaged over `(2*radius + 1)^2`.
    pub fn sample_composite_color(&self, x: i32, y: i32, radius: i32) -> Option<ColorRgba8> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let rad = radius.clamp(0, 8);
        let side = (rad * 2 + 1) as u32;
        let rect = PixelRect::new(x - rad, y - rad, side, side);
        let bytes = composite_doc_rect(self, rect);
        if bytes.is_empty() {
            return None;
        }
        let count = (bytes.len() / 4) as u32;
        let (mut sr, mut sg, mut sb, mut sa) = (0_u32, 0_u32, 0_u32, 0_u32);
        for px in bytes.as_chunks::<4>().0 {
            sr += px[0] as u32;
            sg += px[1] as u32;
            sb += px[2] as u32;
            sa += px[3] as u32;
        }
        Some(ColorRgba8::from_rgba(
            (sr / count) as u8,
            (sg / count) as u8,
            (sb / count) as u8,
            (sa / count) as u8,
        ))
    }

    /// Total number of allocated 256x256 raster & mask tiles across the layer tree.
    pub fn total_allocated_tiles(&self) -> usize {
        self.layers.iter().map(Layer::allocated_tile_count).sum()
    }

    /// Undoes one history step, returning `true` if a step was undone.
    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.history.step_undo().cloned() else {
            return false;
        };
        self.apply_action(&entry.action, false);
        if !entry.dirty_rect.is_empty() {
            self.dirty.mark_rect(entry.dirty_rect);
        }
        true
    }

    /// Redoes one history step, returning `true` if a step was redone.
    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.history.step_redo().cloned() else {
            return false;
        };
        self.apply_action(&entry.action, true);
        if !entry.dirty_rect.is_empty() {
            self.dirty.mark_rect(entry.dirty_rect);
        }
        true
    }

    /// Jumps directly to history state `target_index` (`0` = initial state).
    pub fn jump_to_history(&mut self, target_index: usize) {
        let clamped = target_index.min(self.history.entries().len());
        while self.history.current_index() > clamped {
            if !self.undo() {
                break;
            }
        }
        while self.history.current_index() < clamped {
            if !self.redo() {
                break;
            }
        }
    }

    fn apply_action(&mut self, action: &HistoryAction, forward: bool) {
        match action {
            HistoryAction::TileEdit(diff) => self.apply_tile_diff(diff, forward),
            HistoryAction::MaskEdit(diff) => self.apply_mask_diff(diff, forward),
            HistoryAction::TreeSnapshot {
                before_layers,
                before_active,
                before_target,
                after_layers,
                after_active,
                after_target,
            } => {
                if forward {
                    self.layers = after_layers.clone();
                    self.active_layer_id = *after_active;
                    self.paint_target = *after_target;
                } else {
                    self.layers = before_layers.clone();
                    self.active_layer_id = *before_active;
                    self.paint_target = *before_target;
                }
            }
            HistoryAction::SelectionChange { before, after } => {
                self.selection = if forward {
                    after.clone()
                } else {
                    before.clone()
                };
                self.selection.bump_revision();
            }
            HistoryAction::DocumentResize {
                before_width,
                before_height,
                before_layers,
                before_selection,
                after_width,
                after_height,
                after_layers,
                after_selection,
            } => {
                if forward {
                    self.width = *after_width;
                    self.height = *after_height;
                    self.layers = after_layers.clone();
                    self.selection = after_selection.clone();
                    self.selection.bump_revision();
                } else {
                    self.width = *before_width;
                    self.height = *before_height;
                    self.layers = before_layers.clone();
                    self.selection = before_selection.clone();
                    self.selection.bump_revision();
                }
                self.dirty.mark_full();
            }
        }
    }

    fn apply_tile_diff(&mut self, diff: &LayerTileDiff, forward: bool) {
        let Some(layer) = self.layer_mut(diff.layer_id) else {
            return;
        };
        let Some(raster) = layer.as_raster_mut() else {
            return;
        };
        let map = if forward { &diff.after } else { &diff.before };
        for (&coord, tile_opt) in map {
            raster.tiles.set_tile(coord, tile_opt.clone());
        }
    }

    fn apply_mask_diff(&mut self, diff: &LayerMaskDiff, forward: bool) {
        let Some(layer) = self.layer_mut(diff.layer_id) else {
            return;
        };
        let Some(mask) = layer.mask.as_mut() else {
            return;
        };
        let map = if forward { &diff.after } else { &diff.before };
        for (&coord, tile_opt) in map {
            mask.set_tile(coord, tile_opt.clone());
        }
    }

    /// Tile grid dimensions covering this document (`(cols, rows)`).
    pub fn tile_grid_size(&self) -> (u32, u32) {
        (
            self.width.div_ceil(TILE_SIZE),
            self.height.div_ceil(TILE_SIZE),
        )
    }
}

/// Applies a transform box to one layer. Returns `false` for layers a transform cannot touch.
fn transform_layer_in_place(
    layer: &mut Layer,
    src_bounds: PixelRect,
    dst_quad: FreeTransformQuad,
    filter: ResampleFilter,
    w: u32,
    h: u32,
) -> bool {
    match &mut layer.kind {
        LayerKind::Raster(r) => {
            *r = transform_raster_layer(r, src_bounds, dst_quad, filter);
        }
        LayerKind::Vector(v) => {
            let c0 = FreeTransformQuad::from_rect(src_bounds).center();
            let c1 = dst_quad.center();
            let sx =
                ((dst_quad.corners[1][0] - dst_quad.corners[0][0]) / src_bounds.w as f32).max(0.05);
            let sy =
                ((dst_quad.corners[3][1] - dst_quad.corners[0][1]) / src_bounds.h as f32).max(0.05);
            v.transform.sx *= sx;
            v.transform.sy *= sy;
            v.transform.tx += c1[0] - c0[0] * sx;
            v.transform.ty += c1[1] - c0[1] * sy;
            v.rasterize(w, h);
        }
        LayerKind::Text(t) => {
            // Map the type box onto the quad: translation from the top-left corner, scale
            // from the edge vectors, so dragging a handle grows the type instead of only
            // sliding it around.
            let s_w = src_bounds.w.max(1) as f32;
            let s_h = src_bounds.h.max(1) as f32;
            let sx = ((dst_quad.corners[1][0] - dst_quad.corners[0][0]) / s_w).clamp(0.05, 20.0);
            let sy = ((dst_quad.corners[3][1] - dst_quad.corners[0][1]) / s_h).clamp(0.05, 20.0);
            let dx = (t.pos[0] - src_bounds.x as f32) * sx;
            let dy = (t.pos[1] - src_bounds.y as f32) * sy;
            t.pos[0] = dst_quad.corners[0][0] + dx;
            t.pos[1] = dst_quad.corners[0][1] + dy;
            if (sx - 1.0).abs() > 1e-3 || (sy - 1.0).abs() > 1e-3 {
                t.font_size = (t.font_size * sy).clamp(4.0, 512.0);
                if let Some(bw) = t.box_width.as_mut() {
                    *bw = (*bw * sx).max(8.0);
                }
                if let Some(bh) = t.box_height.as_mut() {
                    *bh = (*bh * sy).max(8.0);
                }
            }
            t.rasterize(w, h);
        }
        LayerKind::SmartObject(s) => {
            if !transform_smart_object(s, src_bounds, dst_quad) {
                return false;
            }
        }
        LayerKind::Group(_) | LayerKind::Adjustment(_) | LayerKind::Filter(_) => return false,
    }
    true
}

/// True when `quad` still sits exactly on `rect`, i.e. the transform is the identity.
fn quad_is_rect(quad: FreeTransformQuad, rect: PixelRect) -> bool {
    quad.corners
        .iter()
        .zip(FreeTransformQuad::from_rect(rect).corners.iter())
        .all(|(a, b)| (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5)
}

/// Swaps `replacement` in for layer `id`, wherever it sits in the layer tree.
fn replace_layer_in_slice(layers: &mut [Layer], id: LayerId, replacement: Layer) {
    let mut pending = Some(replacement);
    replace_layer_in_slice_inner(layers, id, &mut pending);
}

fn replace_layer_in_slice_inner(layers: &mut [Layer], id: LayerId, pending: &mut Option<Layer>) {
    for layer in layers.iter_mut() {
        if layer.id == id {
            if let Some(replacement) = pending.take() {
                *layer = replacement;
            }
            return;
        }
        if let LayerKind::Group(group) = &mut layer.kind {
            replace_layer_in_slice_inner(&mut group.children, id, pending);
        }
    }
}

fn find_layer_in_slice(layers: &[Layer], id: LayerId) -> Option<&Layer> {
    for l in layers {
        if l.id == id {
            return Some(l);
        }
        if let LayerKind::Group(g) = &l.kind
            && let Some(found) = find_layer_in_slice(&g.children, id)
        {
            return Some(found);
        }
    }
    None
}

fn find_layer_in_slice_mut(layers: &mut [Layer], id: LayerId) -> Option<&mut Layer> {
    for l in layers {
        if l.id == id {
            return Some(l);
        }
        if let LayerKind::Group(g) = &mut l.kind
            && let Some(found) = find_layer_in_slice_mut(&mut g.children, id)
        {
            return Some(found);
        }
    }
    None
}

fn find_parent_and_index_in(
    layers: &[Layer],
    parent_id: Option<LayerId>,
    target_id: LayerId,
) -> Option<(Option<LayerId>, usize)> {
    for (idx, l) in layers.iter().enumerate() {
        if l.id == target_id {
            return Some((parent_id, idx));
        }
        if let LayerKind::Group(g) = &l.kind
            && let Some(found) = find_parent_and_index_in(&g.children, Some(l.id), target_id)
        {
            return Some(found);
        }
    }
    None
}

fn remove_layer_from_tree(layers: &mut Vec<Layer>, id: LayerId) -> Option<Layer> {
    if let Some(pos) = layers.iter().position(|l| l.id == id) {
        return Some(layers.remove(pos));
    }
    for l in layers.iter_mut() {
        if let LayerKind::Group(g) = &mut l.kind
            && let Some(removed) = remove_layer_from_tree(&mut g.children, id)
        {
            return Some(removed);
        }
    }
    None
}

fn insert_layer_into_tree(
    layers: &mut Vec<Layer>,
    parent_id: Option<LayerId>,
    index: usize,
    layer: Layer,
) -> bool {
    let Some(pid) = parent_id else {
        let clamped = index.min(layers.len());
        layers.insert(clamped, layer);
        return true;
    };
    if let Some(parent) = find_layer_in_slice_mut(layers, pid)
        && let Some(group) = parent.as_group_mut()
    {
        let clamped = index.min(group.children.len());
        group.children.insert(clamped, layer);
        return true;
    }
    false
}

/// Opens a standard raster or animated image (PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO) into a `CanvasDoc`.
///
/// EXIF orientation reported by the format decoder is applied before the document is built.
/// A PNG ICC profile that this build can transform is converted into the editor's sRGB working
/// space and is not retained, because the converted tiles no longer use that profile's encoding.
pub fn load_image_file(path: &Path) -> Result<CanvasDoc, String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .to_string();
    let bytes = std::fs::read(path).map_err(|e| format!("failed to read image: {e}"))?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    let is_gif = ext == "gif" || bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let is_webp =
        ext == "webp" || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP");

    if is_gif {
        let (w, h, frames) = crate::io::animation_io::decode_gif_frames(&bytes)?;
        return CanvasDoc::from_animation_frames(name, w, h, frames, AnimationLoop::Forever);
    }
    if is_webp {
        let (w, h, frames) = crate::io::animation_io::decode_webp_frames(&bytes)?;
        return CanvasDoc::from_animation_frames(name, w, h, frames, AnimationLoop::Forever);
    }

    let reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| format!("failed to open image: {e}"))?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("failed to open image: {e}"))?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img =
        DynamicImage::from_decoder(decoder).map_err(|e| format!("failed to open image: {e}"))?;
    img.apply_orientation(orientation);
    let mut rgba = img.to_rgba8();

    let mut retained_profile = None;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && let Some(raw) = crate::icc::png_icc_profile(&bytes)
        && let Ok(profile) = IccProfile::from_bytes(&raw)
    {
        if profile.can_transform_rgb() {
            for pixel in rgba.pixels_mut() {
                let converted = profile.to_srgb8(ColorRgba8::from_array(pixel.0));
                pixel.0 = converted.to_array();
            }
        } else {
            // Keep a profile this build cannot apply so PSD/RPSD round-trips still carry it.
            retained_profile = Some(profile);
        }
    }

    let (w, h) = rgba.dimensions();
    let mut doc = CanvasDoc::from_rgba_image(name, w, h, rgba.as_raw())?;
    if let Some(profile) = retained_profile {
        doc.set_icc_profile(Some(profile));
    }
    Ok(doc)
}

/// Exports a flattened PNG image of `doc` to `path`.
pub fn save_png_file(doc: &CanvasDoc, path: &Path) -> Result<(), String> {
    let pixels = doc.export_flattened_rgba8();
    let bytes = encode_png_rgba8(doc.width, doc.height, &pixels)?;
    let bytes = match doc.icc_profile() {
        Some(profile) => crate::icc::attach_png_icc(&bytes, profile)
            .map_err(|e| format!("PNG ICC embed failed: {e}"))?,
        None => bytes,
    };
    write_file_atomic(path, &bytes).map_err(|e| format!("failed to save PNG: {e}"))
}

/// Encodes tightly packed RGBA8 pixels as PNG, used to publish the internal image clipboard to the
/// desktop clipboard without adding a platform clipboard dependency.
pub fn encode_png_rgba8(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let img = RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| "failed to build RGBA image buffer".to_string())?;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(out.into_inner())
}

/// Decodes in-memory encoded image bytes (such as an embedded PNG icon) into `(width, height, rgba8)`.
pub fn decode_image_bytes_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let img =
        image::load_from_memory(bytes).map_err(|e| format!("failed to decode image bytes: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok((w, h, rgba.into_raw()))
}

/// Imports an `.svg` file into `doc` as a scalable non-destructive `VectorLayer`.
pub fn import_svg_layer_from_file(doc: &mut CanvasDoc, path: &Path) -> Result<LayerId, String> {
    let raw_svg =
        std::fs::read_to_string(path).map_err(|e| format!("failed to read SVG file: {e}"))?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("SVG Layer")
        .to_string();
    let (vec_layer, _) =
        VectorLayer::from_svg_str(raw_svg, Affine2D::IDENTITY, doc.width, doc.height)?;
    Ok(doc.add_vector_layer(name, vec_layer.content, vec_layer.transform))
}

/// Straight source-over of two straight-alpha pixels (`src` above `dst`).
fn over_pixel(src: ColorRgba8, dst: ColorRgba8) -> ColorRgba8 {
    let sa = src.a as f32 / 255.0;
    let da = dst.a as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        return ColorRgba8::from_rgba(0, 0, 0, 0);
    }
    let mix = |s: u8, d: u8| -> u8 {
        ((s as f32 * sa + d as f32 * da * (1.0 - sa)) / out_a)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    ColorRgba8::from_rgba(
        mix(src.r, dst.r),
        mix(src.g, dst.g),
        mix(src.b, dst.b),
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// Places an image file into `doc` as a new raster layer, centred on the canvas and scaled
/// down (never up) to fit, matching how the editor treats a file dropped on a document.
/// Layers of the source are flattened with plain source-over; per-layer opacity and blend
/// modes are not carried over, since image files arrive as a single opaque layer.
pub fn place_image_layer_from_file(doc: &mut CanvasDoc, path: &Path) -> Result<LayerId, String> {
    let mut src = load_image_file(path)?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Placed Image")
        .to_string();

    let fit = (doc.width as f32 / src.width as f32)
        .min(doc.height as f32 / src.height as f32)
        .min(1.0);
    if fit < 1.0 {
        let w = ((src.width as f32 * fit).round() as u32).max(1);
        let h = ((src.height as f32 * fit).round() as u32).max(1);
        src.resize_image(w, h, ResampleFilter::Bicubic);
    }

    let (sw, sh) = (src.width, src.height);
    let clear = ColorRgba8::from_rgba(0, 0, 0, 0);
    let mut flat = vec![clear; sw as usize * sh as usize];
    for layer in &src.layers {
        if !layer.visible {
            continue;
        }
        let Some(raster) = layer.as_raster() else {
            continue;
        };
        for y in 0..sh as i32 {
            for x in 0..sw as i32 {
                let c = raster.tiles.get_pixel(x, y);
                if c.a != 0 {
                    let idx = y as usize * sw as usize + x as usize;
                    flat[idx] = over_pixel(c, flat[idx]);
                }
            }
        }
    }

    let id = doc.alloc_layer_id();
    let mut placed = Layer::new_raster(id, name.clone());
    if let Some(raster) = placed.as_raster_mut() {
        let ox = (doc.width as i32 - sw as i32) / 2;
        let oy = (doc.height as i32 - sh as i32) / 2;
        for y in 0..sh as i32 {
            for x in 0..sw as i32 {
                let c = flat[y as usize * sw as usize + x as usize];
                if c.a != 0 {
                    raster.tiles.set_pixel(ox + x, oy + y, c);
                }
            }
        }
    }

    let label = format!("Place Image ({name})");
    doc.insert_layer_near_active(placed, label, true);
    Ok(id)
}

/// Opens an `.svg` file directly as a new `CanvasDoc` sized to its intrinsic viewBox.
pub fn open_svg_file(path: &Path) -> Result<CanvasDoc, String> {
    let raw_svg =
        std::fs::read_to_string(path).map_err(|e| format!("failed to read SVG file: {e}"))?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled.svg")
        .to_string();
    let (vec_layer, intrinsic) = VectorLayer::from_svg_str(raw_svg, Affine2D::IDENTITY, 1, 1)?;
    let w = (intrinsic[0].ceil() as u32).clamp(1, 16384);
    let h = (intrinsic[1].ceil() as u32).clamp(1, 16384);
    let mut doc = CanvasDoc::new_blank(name, w, h, None);
    let first_id = doc.active_layer_id;
    let id = doc.add_vector_layer("SVG Artwork", vec_layer.content, Affine2D::IDENTITY);
    doc.delete_layer(first_id);
    doc.select_layer(id, PaintTarget::LayerContent);
    doc.history = HistoryStack::default();
    doc.dirty.mark_full();
    Ok(doc)
}

fn collect_svg_elements(layers: &[Layer], out: &mut String) {
    for l in layers {
        if !l.visible {
            continue;
        }
        match &l.kind {
            LayerKind::Vector(v) => {
                out.push_str("  ");
                out.push_str(&v.to_svg_element());
                out.push('\n');
            }
            LayerKind::Text(t) => {
                out.push_str("  ");
                out.push_str(&t.to_svg_element());
                out.push('\n');
            }
            LayerKind::Group(g) => {
                collect_svg_elements(&g.children, out);
            }
            LayerKind::Raster(_)
            | LayerKind::Adjustment(_)
            | LayerKind::Filter(_)
            | LayerKind::SmartObject(_) => {}
        }
    }
}

/// Exports visible Vector and Text layers in `doc` to a clean standalone SVG document.
pub fn export_document_svg(doc: &CanvasDoc) -> String {
    let mut body = String::new();
    collect_svg_elements(&doc.layers, &mut body);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n{body}</svg>\n",
        doc.width, doc.height, doc.width, doc.height
    )
}

/// Writes `export_document_svg(doc)` to `path`.
pub fn save_svg_file(doc: &CanvasDoc, path: &Path) -> Result<(), String> {
    let svg = export_document_svg(doc);
    write_file_atomic(path, svg.as_bytes()).map_err(|e| format!("failed to write SVG: {e}"))
}

/// Extracts a layer's visible pixels and their document-space bounds for Smart Object sources.
fn layer_pixel_source(layer: &Layer) -> Option<(RasterLayer, PixelRect)> {
    match &layer.kind {
        LayerKind::Raster(r) => Some((r.clone(), raster_non_empty_bounds(r)?)),
        LayerKind::Vector(v) => Some((
            RasterLayer {
                tiles: v.cached_tiles.clone(),
                offset_x: 0,
                offset_y: 0,
            },
            tiles_non_empty_bounds(&v.cached_tiles)?,
        )),
        LayerKind::Text(t) => Some((
            RasterLayer {
                tiles: t.cached_tiles.clone(),
                offset_x: 0,
                offset_y: 0,
            },
            tiles_non_empty_bounds(&t.cached_tiles)?,
        )),
        LayerKind::SmartObject(s) => Some((
            RasterLayer {
                tiles: s.cached_tiles.clone(),
                offset_x: 0,
                offset_y: 0,
            },
            tiles_non_empty_bounds(&s.cached_tiles)?,
        )),
        LayerKind::Group(_) | LayerKind::Adjustment(_) | LayerKind::Filter(_) => None,
    }
}

fn crop_layer_recursive(
    layer: &mut Layer,
    rect: PixelRect,
    delete_cropped_pixels: bool,
    new_w: u32,
    new_h: u32,
) {
    if delete_cropped_pixels && let Some(mask) = layer.mask.as_mut() {
        let mut next_mask = MaskTileGrid::new(mask.default_value);
        for y in 0..rect.h {
            for x in 0..rect.w {
                let val = mask.sample(rect.x + x as i32, rect.y + y as i32);
                if val != next_mask.default_value {
                    next_mask.set_pixel(x as i32, y as i32, val);
                }
            }
        }
        *mask = next_mask;
    }

    match &mut layer.kind {
        LayerKind::Raster(r) => {
            crop_raster_layer(r, rect, delete_cropped_pixels);
        }
        LayerKind::Vector(v) => {
            v.transform.tx -= rect.x as f32;
            v.transform.ty -= rect.y as f32;
            v.rasterize(new_w, new_h);
        }
        LayerKind::Text(t) => {
            t.pos[0] -= rect.x as f32;
            t.pos[1] -= rect.y as f32;
            t.rasterize(new_w, new_h);
        }
        LayerKind::SmartObject(s) => {
            for c in &mut s.quad.corners {
                c[0] -= rect.x as f32;
                c[1] -= rect.y as f32;
            }
            s.rerender();
        }
        LayerKind::Group(g) => {
            for child in &mut g.children {
                crop_layer_recursive(child, rect, delete_cropped_pixels, new_w, new_h);
            }
        }
        // Effect layers have no pixels to crop; their mask was remapped above.
        LayerKind::Adjustment(_) | LayerKind::Filter(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn crop_layer_recursive_rotated(
    layer: &mut Layer,
    rect: PixelRect,
    angle_rad: f32,
    delete_cropped_pixels: bool,
    new_w: u32,
    new_h: u32,
    old_w: u32,
    old_h: u32,
) {
    if let Some(mask) = layer.mask.as_mut() {
        *mask = crop_rotated_mask(mask, rect, angle_rad, delete_cropped_pixels);
    }

    let (sin, cos) = angle_rad.sin_cos();
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;

    match &mut layer.kind {
        LayerKind::Raster(r) => {
            crop_rotated_raster_layer(r, rect, angle_rad, delete_cropped_pixels, old_w, old_h);
        }
        LayerKind::Vector(v) => {
            v.transform = rotate_affine_for_crop(v.transform, sin, cos, cx, cy, rect);
            v.rasterize(new_w, new_h);
        }
        LayerKind::Text(t) => {
            // Text rotation is around its own box center: rotate that center around the crop
            // center, then add the straighten angle to the text's own rotation.
            let (tcx, tcy) = t.centre();
            let dx = tcx - cx;
            let dy = tcy - cy;
            let new_cx = cx + dx * cos - dy * sin - rect.x as f32;
            let new_cy = cy + dx * sin + dy * cos - rect.y as f32;
            let [_, _, w, h] = t.bounds;
            t.bounds = [new_cx - w * 0.5, new_cy - h * 0.5, w, h];
            t.pos = [t.bounds[0], t.bounds[1]];
            t.rotation += angle_rad;
            t.rasterize(new_w, new_h);
        }
        LayerKind::SmartObject(s) => {
            for c in &mut s.quad.corners {
                let dx = c[0] - cx;
                let dy = c[1] - cy;
                c[0] = cx + dx * cos - dy * sin - rect.x as f32;
                c[1] = cy + dx * sin + dy * cos - rect.y as f32;
            }
            s.rerender();
        }
        LayerKind::Group(g) => {
            for child in &mut g.children {
                crop_layer_recursive_rotated(
                    child,
                    rect,
                    angle_rad,
                    delete_cropped_pixels,
                    new_w,
                    new_h,
                    old_w,
                    old_h,
                );
            }
        }
        // Effect layers have no pixels to crop; their mask was remapped above.
        LayerKind::Adjustment(_) | LayerKind::Filter(_) => {}
    }
}

fn crop_rotated_mask(
    mask: &MaskTileGrid,
    rect: PixelRect,
    angle_rad: f32,
    delete_cropped_pixels: bool,
) -> MaskTileGrid {
    let default = if delete_cropped_pixels {
        0
    } else {
        mask.default_value
    };
    let mut out = MaskTileGrid::new(default);
    let (sin, cos) = angle_rad.sin_cos();
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    for y in 0..rect.h as i32 {
        let dy = y as f32 + 0.5 - rect.h as f32 * 0.5;
        for x in 0..rect.w as i32 {
            let dx = x as f32 + 0.5 - rect.w as f32 * 0.5;
            let sx = cx + dx * cos + dy * sin;
            let sy = cy - dx * sin + dy * cos;
            let val = mask.sample(sx.floor() as i32, sy.floor() as i32);
            if val != default {
                out.set_pixel(x, y, val);
            }
        }
    }
    out
}

fn rotate_affine_for_crop(
    transform: Affine2D,
    sin: f32,
    cos: f32,
    cx: f32,
    cy: f32,
    rect: PixelRect,
) -> Affine2D {
    // R(angle) * transform, then translate so the crop origin becomes (0, 0).
    let r_tx = cx - (cos * cx - sin * cy) - rect.x as f32;
    let r_ty = cy - (sin * cx + cos * cy) - rect.y as f32;
    Affine2D {
        sx: cos * transform.sx - sin * transform.ky,
        ky: sin * transform.sx + cos * transform.ky,
        kx: cos * transform.kx - sin * transform.sy,
        sy: sin * transform.kx + cos * transform.sy,
        tx: cos * transform.tx - sin * transform.ty + r_tx,
        ty: sin * transform.tx + cos * transform.ty + r_ty,
    }
}

#[allow(clippy::too_many_arguments)]
fn resize_layer_recursive(
    layer: &mut Layer,
    old_w: u32,
    old_h: u32,
    new_w: u32,
    new_h: u32,
    sx: f32,
    sy: f32,
    filter: ResampleFilter,
) {
    if let Some(mask) = layer.mask.as_mut() {
        *mask = resize_mask_grid(mask, old_w, old_h, new_w, new_h, filter);
    }

    match &mut layer.kind {
        LayerKind::Raster(r) => {
            r.tiles = resize_tile_grid_rgba(
                &r.tiles, r.offset_x, r.offset_y, old_w, old_h, new_w, new_h, filter,
            );
            r.offset_x = 0;
            r.offset_y = 0;
        }
        LayerKind::Vector(v) => {
            v.transform.sx *= sx;
            v.transform.sy *= sy;
            v.transform.tx *= sx;
            v.transform.ty *= sy;
            v.rasterize(new_w, new_h);
        }
        LayerKind::Text(t) => {
            t.pos[0] *= sx;
            t.pos[1] *= sy;
            t.font_size *= sy.min(sx);
            t.rasterize(new_w, new_h);
        }
        LayerKind::SmartObject(s) => {
            for c in &mut s.quad.corners {
                c[0] *= sx;
                c[1] *= sy;
            }
            s.rerender();
        }
        LayerKind::Group(g) => {
            for child in &mut g.children {
                resize_layer_recursive(child, old_w, old_h, new_w, new_h, sx, sy, filter);
            }
        }
        // Effect layers carry no geometry of their own: they re-evaluate against whatever is
        // below them after the resize.
        LayerKind::Adjustment(_) | LayerKind::Filter(_) => {}
    }
}

fn thumb_dims(doc_w: u32, doc_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let dw = doc_w.max(1) as f32;
    let dh = doc_h.max(1) as f32;
    let scale = (max_w.max(1) as f32 / dw).min(max_h.max(1) as f32 / dh);
    (
        (dw * scale).round().clamp(1.0, max_w.max(1) as f32) as u32,
        (dh * scale).round().clamp(1.0, max_h.max(1) as f32) as u32,
    )
}

fn sample_single_layer_f32(
    layer: &Layer,
    doc_x: i32,
    doc_y: i32,
    linear_blending: bool,
) -> crate::color::ColorF32 {
    let (lx, ly, mut c) = match &layer.kind {
        LayerKind::Raster(r) => {
            let lx = doc_x - r.offset_x;
            let ly = doc_y - r.offset_y;
            (lx, ly, r.tiles.get_pixel(lx, ly).to_f32())
        }
        LayerKind::Vector(v) => (
            doc_x,
            doc_y,
            v.cached_tiles.get_pixel(doc_x, doc_y).to_f32(),
        ),
        LayerKind::Text(t) => (
            doc_x,
            doc_y,
            t.cached_tiles.get_pixel(doc_x, doc_y).to_f32(),
        ),
        LayerKind::SmartObject(s) => (
            doc_x,
            doc_y,
            s.cached_tiles.get_pixel(doc_x, doc_y).to_f32(),
        ),
        LayerKind::Group(g) => (
            doc_x,
            doc_y,
            composite_layer_list_point(&g.children, doc_x, doc_y, linear_blending),
        ),
        LayerKind::Adjustment(_) | LayerKind::Filter(_) => {
            (doc_x, doc_y, crate::color::ColorF32::TRANSPARENT)
        }
    };
    if c.a <= 0.0 {
        return crate::color::ColorF32::TRANSPARENT;
    }
    if layer.mask_enabled
        && let Some(m) = layer.mask.as_ref()
    {
        c.a *= m.sample(lx, ly) as f32 / 255.0;
    }
    c
}

fn composite_layer_list_point(
    layers: &[Layer],
    doc_x: i32,
    doc_y: i32,
    linear_blending: bool,
) -> crate::color::ColorF32 {
    let mut out = crate::color::ColorF32::TRANSPARENT;
    for layer in layers {
        if !layer.visible || layer.opacity <= 0.0 {
            continue;
        }
        // Adjustment layers transform the accumulated backdrop. Spatial filter layers need a
        // neighbourhood, so the Navigator's point sampler skips them; the canvas compositor and
        // every flattened export evaluate them correctly.
        if let LayerKind::Adjustment(op) = &layer.kind {
            if out.a <= 0.0 {
                continue;
            }
            let mask = if layer.mask_enabled {
                layer
                    .mask
                    .as_ref()
                    .map_or(1.0, |m| m.sample(doc_x, doc_y) as f32 / 255.0)
            } else {
                1.0
            };
            let lut = op.curve_lut();
            let mut c = crate::adjustments::apply_adjustment_pixel(out, op, lut.as_ref());
            c.a = out.a * layer.opacity * mask;
            out = crate::blend::blend_pixel_at(
                out,
                c,
                layer.blend_mode,
                linear_blending,
                doc_x,
                doc_y,
            );
            continue;
        }
        if matches!(layer.kind, LayerKind::Filter(_)) {
            continue;
        }
        let mut c = sample_single_layer_f32(layer, doc_x, doc_y, linear_blending);
        c.a *= layer.opacity * layer.fill_opacity;
        if c.a > 0.0 {
            out = crate::blend::blend_pixel_at(
                out,
                c,
                layer.blend_mode,
                linear_blending,
                doc_x,
                doc_y,
            );
        }
    }
    out
}

fn collect_visible_recursive(layers: &[Layer], out: &mut Vec<LayerId>) {
    for l in layers {
        if l.visible {
            out.push(l.id);
        }
        if let LayerKind::Group(g) = &l.kind {
            collect_visible_recursive(&g.children, out);
        }
    }
}

fn collect_all_layer_ids(layers: &[Layer], out: &mut Vec<LayerId>) {
    for l in layers {
        out.push(l.id);
        if let LayerKind::Group(g) = &l.kind {
            collect_all_layer_ids(&g.children, out);
        }
    }
}

fn apply_visible_ids_recursive(layers: &mut [Layer], visible: &[LayerId]) {
    for l in layers {
        l.visible = visible.contains(&l.id);
        if let LayerKind::Group(g) = &mut l.kind {
            apply_visible_ids_recursive(&mut g.children, visible);
        }
    }
}

fn percentile_bounds(hist: &[u32; 256], total: u32) -> (u8, u8) {
    let lo_cut = total / 1000;
    let hi_cut = total.saturating_sub(lo_cut);
    let mut acc = 0u32;
    let mut lo = 0u8;
    let mut hi = 255u8;
    let mut found_lo = false;
    for (i, &c) in hist.iter().enumerate() {
        acc += c;
        if !found_lo && acc > lo_cut {
            lo = i as u8;
            found_lo = true;
        }
        if acc >= hi_cut {
            hi = i as u8;
            break;
        }
    }
    if hi <= lo { (0, 255) } else { (lo, hi) }
}

#[inline]
fn stretch_u8(val: u8, lo: u8, hi: u8) -> u8 {
    if hi <= lo {
        return val;
    }
    let t = (val.saturating_sub(lo) as f32) / ((hi - lo) as f32);
    (t.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// Rewrites one layer through a canvas orientation change.
fn transform_layer_tree_canvas(
    layer: &mut Layer,
    old_w: u32,
    old_h: u32,
    new_w: u32,
    new_h: u32,
    t: CanvasTransform,
) {
    if let Some(mask) = layer.mask.as_ref() {
        layer.mask = Some(remap_mask_canvas(mask, old_w, old_h, new_w, new_h, t));
    }
    match &mut layer.kind {
        LayerKind::Raster(raster) => {
            let ox = raster.offset_x;
            let oy = raster.offset_y;
            raster.tiles =
                remap_raster_canvas(&raster.tiles, ox, oy, old_w, old_h, new_w, new_h, t);
            raster.offset_x = 0;
            raster.offset_y = 0;
        }
        LayerKind::Vector(v) => {
            v.transform = compose_affine(t.affine(old_w, old_h), v.transform);
            v.rasterize(new_w, new_h);
        }
        LayerKind::Text(txt) => {
            txt.cached_tiles =
                remap_raster_canvas(&txt.cached_tiles, 0, 0, old_w, old_h, new_w, new_h, t);
            let (nx, ny) = t.map_pixel(
                old_w,
                old_h,
                txt.pos[0].round() as i32,
                txt.pos[1].round() as i32,
            );
            txt.pos = [nx as f32, ny as f32];
        }
        LayerKind::SmartObject(s) => {
            let tf = t.affine(old_w, old_h);
            for c in &mut s.quad.corners {
                *c = tf.transform_point(*c);
            }
            s.rerender();
        }
        LayerKind::Group(g) => {
            for child in &mut g.children {
                transform_layer_tree_canvas(child, old_w, old_h, new_w, new_h, t);
            }
        }
        LayerKind::Adjustment(_) | LayerKind::Filter(_) => {}
    }
}

// Source, offsets, both canvas sizes and the transform are all distinct inputs; bundling them
// into a struct would only rename the same eight values.
#[allow(clippy::too_many_arguments)]
fn remap_raster_canvas(
    src: &TileGrid,
    ox: i32,
    oy: i32,
    old_w: u32,
    old_h: u32,
    new_w: u32,
    new_h: u32,
    t: CanvasTransform,
) -> TileGrid {
    let mut out = TileGrid::new();
    // Walk allocated tiles only: one lookup per 256x256 block instead of per pixel.
    let local = PixelRect::new(-ox, -oy, old_w, old_h);
    for coord in local.covered_tiles() {
        let Some(tile) = src.get_tile(coord) else {
            continue;
        };
        let (tx0, ty0) = coord.pixel_origin();
        let overlap = local.intersect(coord.pixel_rect());
        for ly in overlap.y..overlap.bottom() {
            for lx in overlap.x..overlap.right() {
                let px = tile.get_pixel((lx - tx0) as u32, (ly - ty0) as u32);
                if px.a == 0 {
                    continue;
                }
                let (nx, ny) = t.map_pixel(old_w, old_h, lx + ox, ly + oy);
                if nx >= 0 && ny >= 0 && nx < new_w as i32 && ny < new_h as i32 {
                    out.set_pixel(nx, ny, px);
                }
            }
        }
    }
    out
}

fn remap_mask_canvas(
    src: &MaskTileGrid,
    old_w: u32,
    old_h: u32,
    new_w: u32,
    new_h: u32,
    t: CanvasTransform,
) -> MaskTileGrid {
    let mut out = MaskTileGrid::new(src.default_value);
    for y in 0..old_h as i32 {
        for x in 0..old_w as i32 {
            let v = src.sample(x, y);
            if v == src.default_value {
                continue;
            }
            let (nx, ny) = t.map_pixel(old_w, old_h, x, y);
            if nx >= 0 && ny >= 0 && nx < new_w as i32 && ny < new_h as i32 {
                out.set_pixel(nx, ny, v);
            }
        }
    }
    out
}

fn compose_affine(outer: Affine2D, inner: Affine2D) -> Affine2D {
    Affine2D {
        sx: outer.sx * inner.sx + outer.kx * inner.ky,
        ky: outer.ky * inner.sx + outer.sy * inner.ky,
        kx: outer.sx * inner.kx + outer.kx * inner.sy,
        sy: outer.ky * inner.kx + outer.sy * inner.sy,
        tx: outer.sx * inner.tx + outer.kx * inner.ty + outer.tx,
        ty: outer.ky * inner.tx + outer.sy * inner.ty + outer.ty,
    }
}

/// The area a fill covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FillTarget {
    /// A rectangle in document pixels; `None` means the whole sheet.
    Rect(Option<PixelRect>),
    /// A paint-bucket or smart-fill seed in document pixels.
    Seed((i32, i32)),
}

/// Why a fill would leave the layer untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRefusal {
    /// The active layer holds no pixels: a vector or adjustment layer, a group,
    /// or no layer at all.
    NoRasterLayer,
    /// The opacity is zero, so nothing would be blended.
    ZeroOpacity,
    /// The area falls entirely off the sheet.
    OffSheet,
    /// The area falls entirely outside the active selection.
    OutsideSelection,
    /// The smart fill's seed sits on an outline, which it cannot spread from.
    OnOutline,
    /// The area is larger than a smart fill will scan.
    TooLarge,
    /// The drag has no length, so a gradient has no direction.
    EmptyDrag,
    /// The seed is transparent on a layer that locks alpha, so nothing can be
    /// written there.
    LockedAlpha,
    /// The target is a layer mask but the layer has no mask to fill.
    NoMask,
}

/// What a fill command did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillOutcome {
    /// At least one pixel changed.
    Painted,
    /// The fill ran over its area, but every pixel already held the colour it
    /// would have received, so nothing changed and no undo step was pushed.
    Unchanged,
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::tools::{BrushSettings, StrokeMode, StrokeSession};

    #[test]
    fn history_undo_redo_and_cow_untouched_tiles() {
        let mut doc = CanvasDoc::new_blank("Test", 600, 300, Some(ColorRgba8::WHITE));
        let layer_id = doc.active_layer_id;

        let untouched_before = doc
            .layer(layer_id)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_tile(TileCoord::new(2, 0))
            .unwrap()
            .clone();

        let mut s1 = StrokeSession::begin(
            &mut doc,
            (40.0, 40.0),
            StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
            BrushSettings {
                diameter: 20.0,
                hardness: 1.0,
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        s1.continue_to(&mut doc, (60.0, 40.0));
        s1.finish(&mut doc);

        let s2 = StrokeSession::begin(
            &mut doc,
            (100.0, 100.0),
            StrokeMode::Brush(ColorRgba8::from_rgba(0, 0, 255, 255)),
            BrushSettings {
                diameter: 20.0,
                hardness: 1.0,
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        s2.finish(&mut doc);

        assert_eq!(doc.history.entries().len(), 2);
        assert_eq!(doc.history.current_index(), 2);

        let untouched_after_strokes = doc
            .layer(layer_id)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_tile(TileCoord::new(2, 0))
            .unwrap();
        assert!(Arc::ptr_eq(&untouched_before, untouched_after_strokes));

        assert!(doc.undo());
        assert!(doc.undo());
        assert!(!doc.undo());
        assert_eq!(
            doc.layer(layer_id)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(40, 40),
            ColorRgba8::WHITE
        );

        assert!(doc.redo());
        assert_eq!(
            doc.layer(layer_id)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(40, 40),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
        assert_eq!(
            doc.layer(layer_id)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(100, 100),
            ColorRgba8::WHITE
        );

        let s3 = StrokeSession::begin(
            &mut doc,
            (150.0, 150.0),
            StrokeMode::Brush(ColorRgba8::from_rgba(0, 255, 0, 255)),
            BrushSettings {
                diameter: 10.0,
                hardness: 1.0,
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        s3.finish(&mut doc);
        assert_eq!(doc.history.entries().len(), 2);
        assert!(!doc.history.can_redo());

        doc.jump_to_history(0);
        assert_eq!(doc.history.current_index(), 0);
        assert_eq!(
            doc.layer(layer_id)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(40, 40),
            ColorRgba8::WHITE
        );
        doc.jump_to_history(2);
        assert_eq!(doc.history.current_index(), 2);
        assert_eq!(
            doc.layer(layer_id)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(150, 150),
            ColorRgba8::from_rgba(0, 255, 0, 255)
        );
    }

    #[test]
    fn twelve_sequential_edits_undo_and_redo_in_order() {
        let mut doc = CanvasDoc::new_blank("Deep History", 400, 300, Some(ColorRgba8::WHITE));
        let layer_id = doc.active_layer_id;

        for i in 0..12u8 {
            let x = 10.0 + (i % 6) as f32 * 40.0;
            let y = 20.0 + (i / 6) as f32 * 60.0;
            let stroke = StrokeSession::begin(
                &mut doc,
                (x, y),
                StrokeMode::Brush(ColorRgba8::from_rgba(10 * i + 5, 30, 200, 255)),
                BrushSettings {
                    diameter: 8.0,
                    hardness: 1.0,
                    opacity: 1.0,
                    flow: 1.0,
                    spacing: 0.25,
                    ..BrushSettings::DEFAULT_INIT
                },
            )
            .unwrap();
            stroke.finish(&mut doc);
        }

        assert_eq!(doc.history.entries().len(), 12);
        assert_eq!(doc.history.current_index(), 12);

        for _ in 0..12 {
            assert!(doc.undo(), "every recorded edit must undo");
        }
        assert!(!doc.undo());
        assert_eq!(doc.history.current_index(), 0);
        for i in 0..12u8 {
            let x = (10 + (i % 6) * 40) as i32;
            let y = (20 + (i / 6) * 60) as i32;
            assert_eq!(
                doc.layer(layer_id)
                    .unwrap()
                    .as_raster()
                    .unwrap()
                    .tiles
                    .get_pixel(x, y),
                ColorRgba8::WHITE,
                "dab {i} must be gone after undoing all edits"
            );
        }

        for _ in 0..12 {
            assert!(doc.redo(), "every undone edit must redo");
        }
        assert!(!doc.redo());
        assert_eq!(doc.history.current_index(), 12);
        assert_eq!(
            doc.layer(layer_id)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(210, 80),
            ColorRgba8::from_rgba(115, 30, 200, 255)
        );
    }

    #[test]
    fn group_reorder_cycle_rejection_and_cow_duplicate() {
        let mut doc = CanvasDoc::new_blank("Tree", 128, 128, Some(ColorRgba8::WHITE));
        let bg_id = doc.active_layer_id;
        let group_id = doc.add_group_layer("Folder");
        let child_id = doc.add_raster_layer("Child");

        // Adding a raster layer while group is active places it inside the group.
        assert_eq!(
            doc.find_parent_and_index(child_id),
            Some((Some(group_id), 0))
        );
        assert!(doc.is_descendant(group_id, child_id));

        // Moving a group into itself or its child must be rejected.
        assert!(!doc.move_layer_to(group_id, Some(group_id), 0));
        assert!(!doc.move_layer_to(group_id, Some(child_id), 0));

        // Paint a pixel on child, duplicate it, and verify CoW Arc sharing.
        doc.select_layer(child_id, PaintTarget::LayerContent);
        doc.layer_mut(child_id)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .set_pixel(5, 5, ColorRgba8::from_rgba(12, 34, 56, 255));
        let dup_id = doc.duplicate_layer(child_id).unwrap();

        let orig_arc = doc
            .layer(child_id)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_tile(TileCoord::new(0, 0))
            .unwrap()
            .clone();
        let dup_arc = doc
            .layer(dup_id)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_tile(TileCoord::new(0, 0))
            .unwrap()
            .clone();
        assert!(Arc::ptr_eq(&orig_arc, &dup_arc));

        // Reorder root layers: move group below Background.
        assert!(doc.move_layer_down(group_id));
        assert_eq!(doc.layers[0].id, group_id);
        assert_eq!(doc.layers[1].id, bg_id);

        // Undo reorder restores Background at index 0.
        assert!(doc.undo());
        assert_eq!(doc.layers[0].id, bg_id);
        assert_eq!(doc.layers[1].id, group_id);
    }

    #[test]
    fn mask_delete_fills_with_background_luma_and_undoes() {
        let mut doc = CanvasDoc::new_blank("MaskDelete", 32, 32, Some(ColorRgba8::WHITE));
        let top = doc.add_raster_layer("Top");
        assert!(doc.add_layer_mask(top, true));
        doc.background = ColorRgba8::BLACK;
        doc.select_all();

        assert_eq!(
            doc.layer(top)
                .and_then(|l| l.mask.as_ref())
                .map(|m| m.sample(5, 5)),
            Some(255)
        );
        assert!(doc.delete_selected_mask_pixels());
        assert_eq!(
            doc.layer(top)
                .and_then(|l| l.mask.as_ref())
                .map(|m| m.sample(5, 5)),
            Some(0)
        );
        assert!(doc.undo());
        assert_eq!(
            doc.layer(top)
                .and_then(|l| l.mask.as_ref())
                .map(|m| m.sample(5, 5)),
            Some(255)
        );

        assert!(doc.deselect());
        assert_eq!(
            doc.fill_selected_mask(ColorRgba8::BLACK, 1.0),
            Ok(FillOutcome::Painted)
        );
        assert_eq!(
            doc.layer(top)
                .and_then(|l| l.mask.as_ref())
                .map(|m| m.sample(5, 5)),
            Some(0)
        );
        assert!(doc.undo());
        assert_eq!(
            doc.layer(top)
                .and_then(|l| l.mask.as_ref())
                .map(|m| m.sample(5, 5)),
            Some(255)
        );
    }

    #[test]
    fn background_detection_and_layer_nudge_undo() {
        let mut doc = CanvasDoc::new_blank("Background", 16, 16, Some(ColorRgba8::WHITE));
        let background = doc.layers[0].id;
        assert!(doc.is_background_layer(background));
        assert!(doc.is_background_locked(background));
        assert!(doc.set_background_locked(false));
        assert!(!doc.is_background_locked(background));
        assert!(
            doc.is_background_layer(background),
            "unlocking keeps the Background identity"
        );
        assert!(!doc.set_background_locked(false));
        assert!(doc.set_background_locked(true));
        assert!(doc.is_background_locked(background));

        let top = doc.add_raster_layer("Top");
        assert!(!doc.is_background_layer(top));
        assert!(doc.nudge_layer(top, 3, -2));
        let raster = doc.layer(top).and_then(|l| l.as_raster()).unwrap();
        assert_eq!((raster.offset_x, raster.offset_y), (3, -2));
        assert!(doc.undo());
        let raster = doc.layer(top).and_then(|l| l.as_raster()).unwrap();
        assert_eq!((raster.offset_x, raster.offset_y), (0, 0));

        doc.layers[0].name = "Bottom".to_string();
        assert!(!doc.is_background_layer(background));
        assert!(!doc.is_background_locked(background));
        assert!(!doc.set_background_locked(false));
    }

    #[test]
    fn mask_translates_with_layer_nudge_and_undoes() {
        let mut doc = CanvasDoc::new_blank("MaskMove", 32, 32, Some(ColorRgba8::WHITE));
        let top = doc.add_raster_layer("Top");
        assert!(doc.add_layer_mask(top, true));
        if let Some(mask) = doc.layer_mut(top).and_then(|layer| layer.mask.as_mut()) {
            for y in 8..12 {
                for x in 8..12 {
                    mask.set_pixel(x, y, 0);
                }
            }
        }

        assert!(doc.nudge_layer(top, 3, 2));
        let raster = doc.layer(top).and_then(|layer| layer.as_raster()).unwrap();
        assert_eq!((raster.offset_x, raster.offset_y), (3, 2));
        let mask = doc
            .layer(top)
            .and_then(|layer| layer.mask.as_ref())
            .unwrap();
        assert_eq!(mask.sample(8, 8), 255, "the old mask hole moved away");
        assert_eq!(mask.sample(11, 10), 0, "the mask hole follows the pixels");

        assert!(doc.undo());
        let raster = doc.layer(top).and_then(|layer| layer.as_raster()).unwrap();
        assert_eq!((raster.offset_x, raster.offset_y), (0, 0));
        let mask = doc
            .layer(top)
            .and_then(|layer| layer.mask.as_ref())
            .unwrap();
        assert_eq!(mask.sample(8, 8), 0);
        assert_eq!(mask.sample(12, 10), 255);
    }

    #[test]
    fn clipboard_cut_paste_into_outside_and_undo() {
        let mut doc = CanvasDoc::new_blank("Clipboard", 16, 16, None);
        let top = doc.add_raster_layer("Top");
        if let Some(raster) = doc.layer_mut(top).and_then(|layer| layer.as_raster_mut()) {
            for y in 2..6 {
                for x in 2..6 {
                    raster
                        .tiles
                        .set_pixel(x, y, ColorRgba8::from_rgba(255, 0, 0, 255));
                }
            }
        }
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(2, 2, 4, 4),
            SelectionOp::Replace,
        );

        let payload = doc.copy_selection_to_clipboard().unwrap();
        assert_eq!((payload.origin_x, payload.origin_y), (2, 2));
        assert_eq!((payload.width, payload.height), (4, 4));
        assert_eq!(payload.pixel(0, 0), [255, 0, 0, 255]);

        let pasted = doc.paste_clipboard(&payload, PasteMode::Normal).unwrap();
        let raster = doc
            .layer(pasted)
            .and_then(|layer| layer.as_raster())
            .unwrap();
        assert_eq!((raster.offset_x, raster.offset_y), (2, 2));
        assert_eq!(
            raster.tiles.get_pixel(0, 0),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
        assert!(doc.undo(), "paste is one undo step");

        let cut = doc.cut_selection_to_clipboard().unwrap();
        assert_eq!(cut.pixel(0, 0), [255, 0, 0, 255]);
        let source = doc.layer(top).and_then(|layer| layer.as_raster()).unwrap();
        assert_eq!(source.tiles.get_pixel(2, 2).a, 0);
        assert!(doc.undo(), "cut restores the source pixels");

        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(3, 3, 2, 2),
            SelectionOp::Replace,
        );
        let into = doc.paste_clipboard(&payload, PasteMode::Into).unwrap();
        let into_layer = doc.layer(into).unwrap();
        assert_eq!(into_layer.mask.as_ref().unwrap().sample(2, 2), 0);
        assert_eq!(into_layer.mask.as_ref().unwrap().sample(3, 3), 255);
        assert!(doc.undo());

        let outside = doc.paste_clipboard(&payload, PasteMode::Outside).unwrap();
        let outside_layer = doc.layer(outside).unwrap();
        assert_eq!(outside_layer.mask.as_ref().unwrap().sample(2, 2), 255);
        assert_eq!(outside_layer.mask.as_ref().unwrap().sample(3, 3), 0);
        assert!(doc.undo());
    }

    #[test]
    fn clipboard_paste_into_another_document_centers_the_selection() {
        use crate::tile::PixelRect;

        let mut source = CanvasDoc::new_blank("Source", 20, 20, None);
        let lid = source.add_raster_layer("Red");
        source
            .layer_mut(lid)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(2, 2, 4, 4),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );
        source.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(2, 2, 4, 4),
            SelectionOp::Replace,
        );
        let payload = source.copy_selection_to_clipboard().unwrap();

        let mut target = CanvasDoc::new_blank("Target", 10, 10, None);
        let pasted = target.paste_clipboard(&payload, PasteMode::Normal).unwrap();
        let raster = target.layer(pasted).unwrap().as_raster().unwrap();
        assert_eq!((raster.offset_x, raster.offset_y), (3, 3));
        assert_eq!(
            raster.tiles.get_pixel(0, 0),
            ColorRgba8::from_rgba(255, 0, 0, 255),
            "cross-document paste is centered, not anchored to the source origin"
        );
    }

    #[test]
    fn cutting_from_the_locked_background_fills_with_the_background_color() {
        use crate::tile::PixelRect;

        let mut doc = CanvasDoc::new_blank("CutBackground", 10, 10, Some(ColorRgba8::WHITE));
        let lid = doc.active_layer_id;
        if let Some(raster) = doc.layer_mut(lid).and_then(|layer| layer.as_raster_mut()) {
            raster.tiles.fill_rect(
                PixelRect::new(2, 2, 4, 4),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );
        }
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(2, 2, 4, 4),
            SelectionOp::Replace,
        );

        let payload = doc.cut_selection_to_clipboard().unwrap();
        assert_eq!(payload.pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!(
            doc.layer(lid)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(2, 2),
            ColorRgba8::WHITE
        );
        assert!(doc.undo());
        assert_eq!(
            doc.layer(lid)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(2, 2),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
    }

    #[test]
    fn transform_selection_moves_scales_and_undoes() {
        let mut doc = CanvasDoc::new_blank("TransformSelection", 32, 32, None);
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(8, 8, 8, 8),
            SelectionOp::Replace,
        );
        assert_eq!(doc.selection.bounds(), PixelRect::new(8, 8, 8, 8));

        assert!(doc.transform_selection(2.0, 0.0, 1.0, 1.0, 0.0));
        assert_eq!(doc.selection.bounds(), PixelRect::new(10, 8, 8, 8));
        assert_eq!(doc.selection.sample(10, 8), 255);
        assert_eq!(doc.selection.sample(8, 8), 0);
        assert!(doc.undo());
        assert_eq!(doc.selection.bounds(), PixelRect::new(8, 8, 8, 8));

        assert!(doc.transform_selection(0.0, 0.0, 0.5, 0.5, 0.0));
        assert_eq!(doc.selection.bounds(), PixelRect::new(10, 10, 4, 4));
    }

    #[test]
    fn color_range_selects_matching_pixels_and_undoes() {
        let mut doc = CanvasDoc::new_blank("ColorRange", 16, 16, None);
        let top = doc.add_raster_layer("Red");
        if let Some(raster) = doc.layer_mut(top).and_then(|layer| layer.as_raster_mut()) {
            for y in 2..6 {
                for x in 2..6 {
                    raster
                        .tiles
                        .set_pixel(x, y, ColorRgba8::from_rgba(255, 0, 0, 255));
                }
            }
            raster
                .tiles
                .set_pixel(10, 10, ColorRgba8::from_rgba(0, 0, 255, 255));
        }

        assert!(doc.color_range_selection(
            ColorRgba8::from_rgba(255, 0, 0, 255),
            8,
            false,
            SelectionOp::Replace,
        ));
        assert_eq!(doc.selection.bounds(), PixelRect::new(2, 2, 4, 4));
        assert_eq!(doc.selection.sample(2, 2), 255);
        assert_eq!(doc.selection.sample(10, 10), 0);
        assert!(doc.undo());
        assert!(doc.selection.is_empty());
    }

    #[test]
    fn refine_edge_changes_alpha_and_undoes() {
        let mut doc = CanvasDoc::new_blank("RefineEdge", 32, 32, None);
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(8, 8, 4, 4),
            SelectionOp::Replace,
        );
        assert!(doc.refine_selection(1, 1.5, 0.5, 1));
        let bounds = doc.selection.bounds();
        assert!(
            bounds.w >= 6 && bounds.h >= 6,
            "shift edge grows the bounds"
        );
        let mut softened = false;
        for y in bounds.y..bounds.bottom() {
            for x in bounds.x..bounds.right() {
                let v = doc.selection.sample(x, y);
                if v > 0 && v < 255 {
                    softened = true;
                }
            }
        }
        assert!(softened, "feathering leaves partial alpha at the edge");
        assert!(doc.undo());
        assert_eq!(doc.selection.bounds(), PixelRect::new(8, 8, 4, 4));
        assert_eq!(doc.selection.sample(8, 8), 255);
        assert_eq!(doc.selection.sample(7, 8), 0);
    }

    #[test]
    fn save_and_load_selection_round_trips_with_undo() {
        let mut doc = CanvasDoc::new_blank("SavedSelection", 32, 32, None);
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(4, 5, 6, 7),
            SelectionOp::Replace,
        );
        assert!(doc.save_selection("Alpha 1"));
        assert_eq!(doc.saved_selections.len(), 1);
        let saved_bounds = doc.selection.bounds();

        assert!(doc.deselect());
        assert!(!doc.save_selection("Empty"));
        assert!(doc.load_selection("Alpha 1"));
        assert_eq!(doc.selection.bounds(), saved_bounds);
        assert!(doc.undo(), "loading is undoable");
        assert!(doc.selection.is_empty());

        assert!(doc.delete_saved_selection("Alpha 1"));
        assert!(doc.saved_selections.is_empty());
        assert!(!doc.load_selection("Alpha 1"));
    }

    #[test]
    fn nudge_selection_moves_border_and_undoes() {
        let mut doc = CanvasDoc::new_blank("SelectionNudge", 64, 64, Some(ColorRgba8::WHITE));
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(10, 10, 20, 20),
            SelectionOp::Replace,
        );
        assert!(doc.nudge_selection(5, -3));
        assert_eq!(doc.selection.bounds(), PixelRect::new(15, 7, 20, 20));
        assert_eq!(doc.selection.sample(16, 8), 255);
        assert_eq!(doc.selection.sample(11, 25), 0);
        assert_eq!(doc.selection.sample(34, 26), 255);
        assert!(doc.undo());
        assert_eq!(doc.selection.bounds(), PixelRect::new(10, 10, 20, 20));
        assert_eq!(doc.selection.sample(11, 25), 255);

        assert!(doc.nudge_selection(-100, 0));
        assert!(doc.selection.is_empty());
        assert!(!doc.nudge_selection(1, 0));
    }

    #[test]
    fn nudge_select_all_clips_at_document_edges() {
        let mut doc = CanvasDoc::new_blank("SelectAllNudge", 64, 64, Some(ColorRgba8::WHITE));
        doc.select_all();
        assert!(doc.nudge_selection(1, 2));
        assert_eq!(doc.selection.bounds(), PixelRect::new(1, 2, 63, 62));
        assert_eq!(doc.selection.sample(0, 0), 0);
        assert_eq!(doc.selection.sample(1, 2), 255);
        assert_eq!(doc.selection.sample(63, 63), 255);
        assert_eq!(doc.selection.contour_runs().len(), 4);

        assert!(doc.nudge_selection(1, 0));
        assert_eq!(doc.selection.bounds(), PixelRect::new(2, 2, 62, 62));
        assert_eq!(doc.selection.sample(1, 2), 0);
        assert!(doc.undo());
        assert!(doc.undo());
        assert_eq!(doc.selection.bounds(), PixelRect::new(0, 0, 64, 64));
    }

    #[test]
    fn layer_mask_lifecycle_paint_invert_and_undo() {
        let mut doc = CanvasDoc::new_blank("MaskOps", 64, 64, Some(ColorRgba8::WHITE));
        let top = doc.add_raster_layer("Red");
        doc.layer_mut(top)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 64, 64),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );

        assert!(doc.add_layer_mask(top, true));
        assert_eq!(doc.paint_target, PaintTarget::LayerMask);

        // Paint black (0) on mask at (20, 20) -> hides Red, revealing White background.
        let s = StrokeSession::begin(
            &mut doc,
            (20.5, 20.5),
            StrokeMode::MaskBrush(0),
            BrushSettings {
                diameter: 10.0,
                hardness: 1.0,
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        s.finish(&mut doc);

        let flat1 = doc.export_flattened_rgba8();
        let i20 = (20 * 64 + 20) * 4;
        let i5 = (5 * 64 + 5) * 4;
        assert_eq!(&flat1[i20..i20 + 4], &[255, 255, 255, 255]);
        assert_eq!(&flat1[i5..i5 + 4], &[255, 0, 0, 255]);

        // Invert mask -> (20, 20) becomes Red, (5, 5) becomes White.
        assert!(doc.invert_layer_mask(top));
        let flat2 = doc.export_flattened_rgba8();
        assert_eq!(&flat2[i20..i20 + 4], &[255, 0, 0, 255]);
        assert_eq!(&flat2[i5..i5 + 4], &[255, 255, 255, 255]);

        // Undo invert + undo mask stroke -> both pixels back to Red.
        assert!(doc.undo());
        assert!(doc.undo());
        let flat3 = doc.export_flattened_rgba8();
        assert_eq!(&flat3[i20..i20 + 4], &[255, 0, 0, 255]);
        assert_eq!(&flat3[i5..i5 + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn vector_text_rasterize_and_svg_export_roundtrip() {
        use crate::vector::{VectorFill, VectorPath};

        let mut doc = CanvasDoc::new_blank("VecText", 128, 128, Some(ColorRgba8::WHITE));
        let vid = doc.add_vector_layer(
            "Box",
            VectorContent::Path {
                path: VectorPath::rectangle(16.0, 16.0, 40.0, 40.0, 4.0),
                fill: VectorFill::Solid(ColorRgba8::from_rgba(0, 120, 255, 255)),
                stroke: None,
            },
            Affine2D::IDENTITY,
        );
        let tid = doc.add_text_layer(
            "Title",
            TextLayer::new("Hi", [20.0, 70.0], ColorRgba8::BLACK, 128, 128),
        );

        let exported = export_document_svg(&doc);
        assert!(exported.contains("<path"));
        assert!(exported.contains("<text"));
        // Verify usvg parses ImageBear's exported SVG cleanly.
        let parsed = VectorLayer::from_svg_str(exported, Affine2D::IDENTITY, 128, 128);
        assert!(parsed.is_ok());

        // Rasterize Vector layer -> becomes Raster, and Undo restores Vector!
        assert!(doc.rasterize_layer(vid));
        assert!(doc.layer(vid).unwrap().as_raster().is_some());
        assert!(doc.undo());
        assert!(doc.layer(vid).unwrap().is_vector());

        // Stroke vector layer with brush
        assert!(doc.stroke_vector_layer_with_brush(vid, BrushSettings::default()));
        assert!(doc.layers.len() >= 4);

        // Rasterize Text layer
        assert!(doc.rasterize_layer(tid));
        assert!(doc.layer(tid).unwrap().as_raster().is_some());
    }

    #[test]
    fn crop_image_size_canvas_size_and_free_transform_undo() {
        use crate::tile::PixelRect;
        use crate::transform::{Anchor9, FreeTransformQuad, ResampleFilter};

        let mut doc = CanvasDoc::new_blank("Phase5", 100, 80, Some(ColorRgba8::WHITE));
        let lid = doc.add_raster_layer("Box");
        if let Some(raster) = doc.layer_mut(lid).and_then(|l| l.as_raster_mut()) {
            for y in 10..30 {
                for x in 20..40 {
                    raster
                        .tiles
                        .set_pixel(x, y, ColorRgba8::from_rgba(200, 40, 20, 255));
                }
            }
        }

        // Crop to region containing the red box -> origin shifts and canvas shrinks.
        assert!(doc.crop_document(PixelRect::new(10, 5, 60, 50), true));
        assert_eq!((doc.width, doc.height), (60, 50));
        let shifted = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(15, 10);
        assert_eq!(shifted, ColorRgba8::from_rgba(200, 40, 20, 255));

        assert!(doc.undo());
        assert_eq!((doc.width, doc.height), (100, 80));

        // Image Size 2x bicubic
        assert!(doc.resize_image(200, 160, ResampleFilter::Bicubic));
        assert_eq!((doc.width, doc.height), (200, 160));
        assert!(doc.undo());
        assert_eq!((doc.width, doc.height), (100, 80));

        // Canvas Size top-left anchor
        assert!(doc.resize_canvas(140, 120, Anchor9::TopLeft));
        assert_eq!((doc.width, doc.height), (140, 120));
        assert!(doc.undo());
        assert_eq!((doc.width, doc.height), (100, 80));

        // Free Transform translate via 4-corner quad + undo
        let bounds = doc.layer_bounds(lid);
        assert!(bounds.w >= 20 && bounds.h >= 20);
        let mut quad = FreeTransformQuad::from_rect(bounds);
        quad.translate(10.0, 10.0);
        assert!(doc.apply_free_transform(lid, bounds, quad, ResampleFilter::Nearest));
        let moved_px = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(45, 35);
        assert_eq!(moved_px, ColorRgba8::from_rgba(200, 40, 20, 255));
        assert!(doc.undo());
        let orig_px = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(45, 35);
        assert_ne!(orig_px.a, 255);
    }

    #[test]
    fn straighten_crop_rotates_extraction_and_undo_restores_source() {
        use crate::tile::PixelRect;

        let mut doc = CanvasDoc::new_blank("Straighten", 100, 100, None);
        let lid = doc.add_raster_layer("Horizon");
        if let Some(raster) = doc.layer_mut(lid).and_then(|l| l.as_raster_mut()) {
            raster.tiles.fill_rect(
                PixelRect::new(20, 40, 20, 20),
                ColorRgba8::from_rgba(200, 40, 20, 255),
            );
        }

        // The source box is left of the crop center. A +90 degree straighten moves it to the
        // top of the extracted 60x60 image; it must not remain in its original left position.
        assert!(doc.crop_document_rotated(PixelRect::new(20, 20, 60, 60), 90.0, true));
        assert_eq!((doc.width, doc.height), (60, 60));
        assert!(
            doc.history
                .entries()
                .last()
                .unwrap()
                .label
                .starts_with("Straighten Crop")
        );
        let flat = doc.export_flattened_rgba8();
        let pixel = |x: usize, y: usize| {
            let i = (y * doc.width as usize + x) * 4;
            [flat[i], flat[i + 1], flat[i + 2], flat[i + 3]]
        };
        assert_eq!(pixel(30, 10), [200, 40, 20, 255]);
        assert_eq!(pixel(10, 10)[3], 0);

        assert!(doc.undo());
        assert_eq!((doc.width, doc.height), (100, 100));
        let restored = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(30, 50);
        assert_eq!(restored, ColorRgba8::from_rgba(200, 40, 20, 255));
    }

    #[test]
    fn smart_object_keeps_source_across_repeated_transforms_and_replace_contents() {
        use crate::tile::PixelRect;
        use crate::transform::{FreeTransformQuad, ResampleFilter};

        let mut doc = CanvasDoc::new_blank("Smart", 64, 64, None);
        let blue = doc.add_raster_layer("Blue");
        doc.layer_mut(blue)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 16, 16),
                ColorRgba8::from_rgba(0, 0, 255, 255),
            );
        let red = doc.add_raster_layer("Red");
        doc.layer_mut(red)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(10, 10, 20, 20),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );

        assert!(doc.convert_to_smart_object(red));
        assert!(doc.layer(red).unwrap().is_smart_object());
        let source_tile = doc
            .layer(red)
            .unwrap()
            .as_smart_object()
            .unwrap()
            .source
            .tiles
            .get_tile(TileCoord::new(0, 0))
            .unwrap()
            .clone();
        let source_bounds = doc
            .layer(red)
            .unwrap()
            .as_smart_object()
            .unwrap()
            .source_bounds;

        // Shrink, then return to the original box. Each edit re-renders the original source, so
        // the final pixels are the original sharp pixels, not a twice-resampled copy.
        let first_bounds = doc.layer_bounds(red);
        let mut half = FreeTransformQuad::from_rect(first_bounds);
        half.corners[1][0] -= 10.0;
        half.corners[2][0] -= 10.0;
        half.corners[2][1] -= 10.0;
        half.corners[3][1] -= 10.0;
        assert!(doc.apply_free_transform(red, first_bounds, half, ResampleFilter::Bicubic));
        let half_bounds = doc.layer_bounds(red);
        let restored = FreeTransformQuad::from_rect(PixelRect::new(10, 10, 20, 20));
        assert!(doc.apply_free_transform(red, half_bounds, restored, ResampleFilter::Bicubic));

        let smart = doc.layer(red).unwrap().as_smart_object().unwrap();
        assert_eq!(smart.source_bounds, source_bounds);
        assert!(Arc::ptr_eq(
            smart.source.tiles.get_tile(TileCoord::new(0, 0)).unwrap(),
            &source_tile
        ));
        assert_eq!(
            smart.cached_tiles.get_pixel(20, 20),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
        assert_eq!(
            smart.cached_tiles.get_pixel(55, 55),
            ColorRgba8::TRANSPARENT
        );

        // Replace Contents with the layer below, fitted to the current transform.
        let steps = doc.history.entries().len();
        assert!(doc.replace_smart_object_from_layer_below(red));
        assert_eq!(doc.history.entries().len(), steps + 1);
        let smart = doc.layer(red).unwrap().as_smart_object().unwrap();
        assert_eq!(
            smart.cached_tiles.get_pixel(15, 15),
            ColorRgba8::from_rgba(0, 0, 255, 255)
        );
        assert_eq!(
            smart.cached_tiles.get_pixel(30, 30),
            ColorRgba8::TRANSPARENT
        );

        // A mask on a smart object hides its rendered pixels like any other layer.
        assert!(doc.add_layer_mask(red, false));
        let flat = doc.export_flattened_rgba8();
        assert_eq!(
            &flat[(25 * 64 + 25) * 4..(25 * 64 + 25) * 4 + 4],
            &[0, 0, 0, 0]
        );
        assert!(doc.undo());

        // Rasterizing uses the live rendering, so the picture does not change at conversion.
        let before = doc.export_flattened_rgba8();
        assert!(doc.rasterize_layer(red));
        assert!(doc.layer(red).unwrap().as_raster().is_some());
        assert_eq!(doc.export_flattened_rgba8(), before);
    }

    #[test]
    fn layer_styles_clipping_mask_fill_opacity_merge_and_selection_ops() {
        use crate::selection::{MarqueeMode, SelectionOp};
        use crate::styles::{DropShadowStyle, LayerStyles, StrokeStyle};

        let mut doc = CanvasDoc::new_blank("Styles", 64, 64, Some(ColorRgba8::WHITE));
        let base_id = doc.add_raster_layer("Base");
        doc.layer_mut(base_id)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(20, 20, 20, 20),
                ColorRgba8::from_rgba(0, 0, 255, 255),
            );

        // Clipped layer filled across entire canvas -> should only paint inside Base [20..40, 20..40]
        let clip_id = doc.add_raster_layer("Clipped");
        doc.layer_mut(clip_id)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 64, 64),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );
        assert!(doc.toggle_clipping_mask(clip_id));

        // Apply Drop Shadow + Outside Stroke to Base
        let styles = LayerStyles {
            drop_shadow: DropShadowStyle {
                enabled: true,
                distance: 4.0,
                size: 2.0,
                angle_deg: 135.0,
                ..DropShadowStyle::default()
            },
            stroke: StrokeStyle {
                enabled: true,
                size: 2.0,
                color: [0, 255, 0, 255],
                ..StrokeStyle::default()
            },
            ..LayerStyles::default()
        };
        assert!(doc.set_layer_styles(base_id, styles));

        let flat = doc.export_flattened_rgba8();
        let px_inside = &flat[(30 * 64 + 30) * 4..(30 * 64 + 30) * 4 + 4];
        let px_outside = &flat[(5 * 64 + 5) * 4..(5 * 64 + 5) * 4 + 4];
        let px_stroke = &flat[(19 * 64 + 30) * 4..(19 * 64 + 30) * 4 + 4];
        assert_eq!(px_inside, &[255, 0, 0, 255]); // clipped red over base
        assert_eq!(px_outside, &[255, 255, 255, 255]); // clipped out outside base
        assert_eq!(px_stroke, &[0, 255, 0, 255]); // outer green stroke visible around base

        // Fill Opacity = 0 keeps Stroke while making body transparent -> base reveals white behind it
        doc.set_layer_fill_opacity_commit(base_id, 1.0, 0.0);
        doc.toggle_clipping_mask(clip_id);
        doc.layer_mut(clip_id).unwrap().visible = false;
        let flat_fill0 = doc.export_flattened_rgba8();
        let px_mid_fill0 = &flat_fill0[(30 * 64 + 30) * 4..(30 * 64 + 30) * 4 + 4];
        let px_stroke_fill0 = &flat_fill0[(19 * 64 + 30) * 4..(19 * 64 + 30) * 4 + 4];
        assert_eq!(px_mid_fill0, &[255, 255, 255, 255]);
        assert_eq!(px_stroke_fill0, &[0, 255, 0, 255]);

        // Layer Via Copy & Cut + Fill Selection + Merge Down
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(0, 0, 10, 10),
            SelectionOp::Replace,
        );
        let fill_layer = doc.add_raster_layer("FillSrc");
        assert!(
            doc.fill_selection(ColorRgba8::from_rgba(10, 20, 30, 255), 1.0)
                .is_ok()
        );
        assert!(doc.layer_via_cut().is_some());
        assert_eq!(
            doc.layer(fill_layer)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(5, 5)
                .a,
            0
        );
        assert!(doc.merge_down(doc.active_layer_id));
    }

    #[test]
    fn layer_style_and_blending_commit_as_one_undo_step() {
        use crate::styles::{DropShadowStyle, LayerStyles};

        let mut doc = CanvasDoc::new_blank("Blending", 32, 32, Some(ColorRgba8::WHITE));
        let id = doc.add_raster_layer("Subject");
        let before = doc.layer(id).unwrap().clone();
        let styles = LayerStyles {
            drop_shadow: DropShadowStyle {
                enabled: true,
                ..DropShadowStyle::default()
            },
            ..LayerStyles::default()
        };
        let history_len = doc.history.entries().len();

        assert!(doc.set_layer_style_and_blending(id, styles, BlendMode::Multiply, 0.42, 0.25));
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.styles, styles);
        assert_eq!(layer.blend_mode, BlendMode::Multiply);
        assert!((layer.opacity - 0.42).abs() < 1e-4);
        assert!((layer.fill_opacity - 0.25).abs() < 1e-4);
        assert_eq!(doc.history.entries().len(), history_len + 1);

        assert!(doc.undo());
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.styles, before.styles);
        assert_eq!(layer.blend_mode, before.blend_mode);
        assert!((layer.opacity - before.opacity).abs() < 1e-4);
        assert!((layer.fill_opacity - before.fill_opacity).abs() < 1e-4);
    }

    #[test]
    fn layer_and_composite_thumbnails_reflect_painted_pixels() {
        let mut doc = CanvasDoc::new_blank("Thumb", 120, 80, Some(ColorRgba8::WHITE));
        let top = doc.add_raster_layer("Top");
        doc.layer_mut(top)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 120, 80),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );

        let (tw, th, lbytes) = doc.render_layer_thumbnail_rgba8(top, 36, 26);
        assert_eq!((tw, th), (36, 24));
        assert_eq!(lbytes.len(), tw as usize * th as usize * 4);
        assert_eq!(&lbytes[0..4], &[255, 0, 0, 255]);

        let (cw, ch, cbytes) = doc.render_composite_thumbnail_rgba8(180, 120);
        assert_eq!((cw, ch), (180, 120));
        assert_eq!(&cbytes[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn timeline_make_frames_from_layers_and_rpsd_roundtrip() {
        let mut doc =
            CanvasDoc::new_blank("Anim", 16, 16, Some(ColorRgba8::from_rgba(255, 0, 0, 255)));
        let l2 = doc.add_raster_layer("Frame2");
        doc.layer_mut(l2)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 16, 16),
                ColorRgba8::from_rgba(0, 255, 0, 255),
            );

        doc.make_frames_from_layers(150);
        assert_eq!(doc.timeline.frame_count(), 2);
        let frames = doc.export_animation_frames_rgba8();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].1, 150);
        assert_eq!(&frames[0].0[0..4], &[255, 0, 0, 255]);
        assert_eq!(&frames[1].0[0..4], &[0, 255, 0, 255]);

        let bytes = crate::io::write_rpsd_bytes(&doc).unwrap();
        let loaded = crate::io::read_rpsd_bytes(&bytes).unwrap();
        assert_eq!(loaded.timeline.frame_count(), 2);
        assert_eq!(loaded.timeline.frames[0].delay_ms, 150);
    }

    #[test]
    fn ps6_ops_stamp_visible_flatten_trim_and_auto_tone() {
        let mut doc = CanvasDoc::new_blank("Ops", 20, 20, None);
        let lid = doc.active_layer_id;
        doc.layer_mut(lid)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(4, 4, 8, 8),
                ColorRgba8::from_rgba(60, 120, 200, 255),
            );

        let stamped = doc.stamp_visible();
        assert_eq!(doc.layers.len(), 2);
        assert_eq!(doc.active_layer_id, stamped);
        assert!(doc.undo());
        assert_eq!(doc.layers.len(), 1);

        assert!(doc.trim_transparent());
        assert_eq!((doc.width, doc.height), (8, 8));
        assert!(doc.undo());
        assert_eq!((doc.width, doc.height), (20, 20));

        // Add another layer and test Flatten Image over black
        doc.add_raster_layer("EmptyTop");
        doc.flatten_image(ColorRgba8::BLACK);
        assert_eq!(doc.layers.len(), 1);
        let corner = doc.export_flattened_rgba8();
        assert_eq!(&corner[0..4], &[0, 0, 0, 255]);
        assert!(doc.undo());
        assert_eq!(doc.layers.len(), 2);

        // Auto Tone stretches narrow range [40..200] across [0..255]
        doc.layer_mut(lid)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(0, 0, 10, 20),
                ColorRgba8::from_rgba(40, 60, 80, 255),
            );
        doc.layer_mut(lid)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(10, 0, 10, 20),
                ColorRgba8::from_rgba(200, 180, 160, 255),
            );
        doc.active_layer_id = lid;
        assert!(doc.auto_tone());
        let p_dark = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(2, 2);
        let p_bright = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(15, 2);
        assert!(p_dark.r < 10 && p_bright.r > 245);
    }

    #[test]
    fn quick_mask_brush_edits_selection_and_undoes() {
        let mut doc = CanvasDoc::new_blank("QuickMask", 64, 64, None);
        assert!(!doc.quick_mask_active);
        doc.toggle_quick_mask();
        assert!(doc.quick_mask_active);
        assert_eq!(doc.selection.sample(32, 32), 0);

        let stroke = StrokeSession::begin(
            &mut doc,
            (32.0, 32.0),
            StrokeMode::QuickMask { erase: false },
            BrushSettings {
                diameter: 18.0,
                hardness: 1.0,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .expect("quick mask stroke starts without a raster layer target");
        stroke.finish(&mut doc);

        assert!(doc.selection.sample(32, 32) > 0);
        assert!(doc.history.can_undo());
        assert!(doc.undo());
        assert_eq!(doc.selection.sample(32, 32), 0);
    }

    #[test]
    fn alpha_channels_can_be_saved_duplicated_loaded_and_deleted() {
        let mut doc = CanvasDoc::new_blank("Alpha", 32, 32, None);
        doc.select_all();
        let name = doc.save_selection_channel("").expect("alpha channel");
        assert_eq!(name, "Alpha 1");
        assert!(doc.deselect());
        assert!(doc.selection.is_empty());

        assert!(doc.load_selection(&name));
        assert!(doc.selection.sample(5, 5) > 0);
        let copy = doc.duplicate_saved_selection(&name).expect("duplicate");
        assert_eq!(doc.saved_selections.len(), 2);
        assert!(copy.starts_with("Alpha 1 copy"));
        assert!(doc.delete_saved_selection(&name));
        assert_eq!(doc.saved_selections.len(), 1);
    }

    #[test]
    fn work_path_saves_duplicates_loads_selection_and_deletes() {
        use crate::vector::VectorPath;

        let mut doc = CanvasDoc::new_blank("Paths", 64, 64, None);
        doc.set_work_path(
            VectorPath::rectangle(8.0, 8.0, 24.0, 24.0, 0.0),
            Affine2D::IDENTITY,
        );
        assert!(doc.work_path.is_some());
        let name = doc.save_work_path_as("Box").expect("saved path");
        assert_eq!(name, "Box");
        assert_eq!(doc.saved_paths.len(), 1);

        assert!(doc.work_path_to_selection());
        assert!(doc.selection.sample(16, 16) > 0);
        assert_eq!(doc.selection.sample(2, 2), 0);

        let copy = doc.duplicate_saved_path(&name).expect("duplicate path");
        assert_eq!(doc.saved_paths.len(), 2);
        assert!(copy.starts_with("Box copy"));
        assert!(doc.delete_saved_path(&name));
        assert_eq!(doc.saved_paths.len(), 1);
    }

    fn paint_rect(doc: &mut CanvasDoc, id: LayerId, rect: PixelRect) {
        let layer = doc.layer_mut(id).expect("layer");
        let raster = layer.as_raster_mut().expect("raster");
        raster
            .tiles
            .fill_rect(rect, ColorRgba8::from_rgba(255, 0, 0, 255));
    }

    #[test]
    fn selection_modes_keep_the_active_layer_selected() {
        let mut doc = CanvasDoc::new_blank("Select", 128, 128, None);
        let first = doc.active_layer_id;
        let second = doc.add_raster_layer("Second");
        let third = doc.add_raster_layer("Third");

        doc.select_layer(first, PaintTarget::LayerContent);
        assert_eq!(doc.selected_layer_ids(), vec![first]);

        doc.select_layer_with(
            third,
            PaintTarget::LayerContent,
            LayerSelectionMode::Toggle,
            third,
        );
        assert_eq!(doc.selected_layer_ids(), vec![first, third]);
        assert_eq!(doc.active_layer_id, third);

        doc.select_layer_with(
            third,
            PaintTarget::LayerContent,
            LayerSelectionMode::Extend,
            first,
        );
        let mut expected: Vec<u64> = vec![first.0, second.0, third.0];
        expected.sort_unstable();
        let mut actual: Vec<u64> = doc.selected_layer_ids().iter().map(|id| id.0).collect();
        actual.sort_unstable();
        assert_eq!(actual, expected);
        assert_eq!(doc.active_layer_id, third);

        doc.select_layer_with(
            second,
            PaintTarget::LayerContent,
            LayerSelectionMode::Toggle,
            second,
        );
        assert!(!doc.selected_layer_ids().contains(&second));
        assert!(doc.selected_layer_ids().contains(&doc.active_layer_id));
    }

    #[test]
    fn batch_duplicate_and_delete_are_single_history_steps() {
        let mut doc = CanvasDoc::new_blank("Batch", 64, 64, None);
        let first = doc.active_layer_id;
        let second = doc.add_raster_layer("Second");
        let before = doc.layers.len();
        let history_before = doc.history.entries().len();
        doc.selected_layer_ids = vec![first, second];
        doc.active_layer_id = second;

        assert_eq!(doc.duplicate_selected_layers(), 2);
        assert_eq!(doc.layers.len(), before + 2);
        assert_eq!(doc.selected_layer_ids().len(), 2);
        assert_eq!(doc.history.entries().len(), history_before + 1);

        assert_eq!(doc.delete_selected_layers(), 2);
        assert_eq!(doc.layers.len(), before);
        assert_eq!(doc.selected_layer_ids(), vec![doc.active_layer_id]);
        assert_eq!(doc.history.entries().len(), history_before + 2);
    }

    #[test]
    fn align_and_distribute_use_content_bounds() {
        let mut doc = CanvasDoc::new_blank("Align", 256, 256, None);
        let a = doc.active_layer_id;
        paint_rect(&mut doc, a, PixelRect::new(10, 20, 20, 20));
        let b = doc.add_raster_layer("B");
        paint_rect(&mut doc, b, PixelRect::new(80, 60, 30, 10));
        let c = doc.add_raster_layer("C");
        paint_rect(&mut doc, c, PixelRect::new(180, 100, 10, 40));
        doc.selected_layer_ids = vec![a, b, c];
        doc.active_layer_id = c;

        assert!(doc.align_selected_layers(LayerAlign::Left));
        assert_eq!(doc.layer_bounds(a).x, 10);
        assert_eq!(doc.layer_bounds(b).x, 10);
        assert_eq!(doc.layer_bounds(c).x, 10);

        assert!(doc.align_selected_layers(LayerAlign::Top));
        assert_eq!(doc.layer_bounds(a).y, 20);
        assert_eq!(doc.layer_bounds(b).y, 20);
        assert_eq!(doc.layer_bounds(c).y, 20);

        // Spread them out again, then distribute their centers evenly.
        assert!(doc.nudge_layer(b, 100, 0));
        assert!(doc.nudge_layer(c, 200, 0));
        doc.selected_layer_ids = vec![a, b, c];
        doc.active_layer_id = c;
        assert!(doc.distribute_selected_layers(LayerDistribute::Horizontal));
        let mut centers: Vec<f64> = [a, b, c]
            .iter()
            .map(|id| {
                let r = doc.layer_bounds(*id);
                r.x as f64 + r.w as f64 / 2.0
            })
            .collect();
        centers.sort_by(f64::total_cmp);
        let gap_a = centers[1] - centers[0];
        let gap_b = centers[2] - centers[1];
        assert!((gap_a - gap_b).abs() <= 1.0, "{centers:?}");
    }

    #[test]
    fn moving_selected_siblings_preserves_their_order() {
        let mut doc = CanvasDoc::new_blank("Move", 32, 32, None);
        let background = doc.active_layer_id;
        let a = doc.add_raster_layer("A");
        let b = doc.add_raster_layer("B");
        assert_eq!(
            doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(),
            vec![background, a, b]
        );
        doc.selected_layer_ids = vec![a, b];
        doc.active_layer_id = b;

        assert!(doc.move_selected_layers(b, None, 0));
        assert_eq!(
            doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(),
            vec![a, b, background]
        );
    }

    #[test]
    fn nudge_moves_every_selected_layer_as_one_step() {
        let mut doc = CanvasDoc::new_blank("Nudge", 128, 128, None);
        let a = doc.active_layer_id;
        paint_rect(&mut doc, a, PixelRect::new(10, 10, 10, 10));
        let b = doc.add_raster_layer("B");
        paint_rect(&mut doc, b, PixelRect::new(40, 40, 10, 10));
        doc.selected_layer_ids = vec![a, b];
        doc.active_layer_id = b;
        let history_before = doc.history.entries().len();

        assert!(doc.nudge_selected_layers(5, -3));
        assert_eq!(doc.layer_bounds(a).x, 15);
        assert_eq!(doc.layer_bounds(a).y, 7);
        assert_eq!(doc.layer_bounds(b).x, 45);
        assert_eq!(doc.layer_bounds(b).y, 37);
        assert_eq!(doc.history.entries().len(), history_before + 1);
    }

    #[test]
    fn jpeg_exif_orientation_is_applied_on_load() {
        use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
        use std::fs;
        use std::io::Cursor;

        fn exif_tiff(orientation: u16) -> Vec<u8> {
            let mut tiff = b"II".to_vec();
            tiff.extend_from_slice(&42_u16.to_le_bytes());
            tiff.extend_from_slice(&8_u32.to_le_bytes());
            tiff.extend_from_slice(&1_u16.to_le_bytes());
            tiff.extend_from_slice(&0x0112_u16.to_le_bytes());
            tiff.extend_from_slice(&3_u16.to_le_bytes());
            tiff.extend_from_slice(&1_u32.to_le_bytes());
            tiff.extend_from_slice(&orientation.to_le_bytes());
            tiff.extend_from_slice(&[0, 0]);
            tiff.extend_from_slice(&0_u32.to_le_bytes());
            tiff
        }

        let (w, h) = (32_u32, 16_u32);
        let mut image = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let color = if x < w / 2 {
                    Rgba([240, 16, 16, 255])
                } else {
                    Rgba([16, 240, 16, 255])
                };
                image.put_pixel(x, y, color);
            }
        }
        let mut jpeg = Vec::new();
        DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
            .unwrap();

        let mut payload = b"Exif\0\0".to_vec();
        payload.extend(exif_tiff(6));
        let mut with_exif = Vec::with_capacity(jpeg.len() + payload.len() + 8);
        with_exif.extend_from_slice(&jpeg[..2]);
        with_exif.extend_from_slice(&[0xFF, 0xE1]);
        with_exif.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        with_exif.extend_from_slice(&payload);
        with_exif.extend_from_slice(&jpeg[2..]);

        let path = std::env::temp_dir().join(format!(
            "imagebear-exif-orientation-{}.jpg",
            std::process::id()
        ));
        fs::write(&path, &with_exif).unwrap();
        let doc = load_image_file(&path).unwrap();
        assert_eq!((doc.width, doc.height), (16, 32));
        let flat = doc.export_flattened_rgba8();
        let pixel = |x: u32, y: u32| {
            let i = (y * doc.width + x) as usize * 4;
            [flat[i], flat[i + 1], flat[i + 2], flat[i + 3]]
        };
        let top = pixel(8, 4);
        let bottom = pixel(8, 28);
        assert!(top[0] > top[1].saturating_add(40), "top pixel: {top:?}");
        assert!(
            bottom[1] > bottom[0].saturating_add(40),
            "bottom pixel: {bottom:?}"
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn png_icc_profile_is_applied_to_imported_pixels() {
        use std::fs;

        let raw = crate::icc::tests::synthetic_profile_with_gamma("Linear import", 1.0);
        let profile = IccProfile::from_bytes(&raw).unwrap();
        let base = encode_png_rgba8(1, 1, &[128, 128, 128, 255]).unwrap();
        let png = crate::icc::attach_png_icc(&base, &profile).unwrap();
        let path =
            std::env::temp_dir().join(format!("imagebear-icc-import-{}.png", std::process::id()));
        fs::write(&path, &png).unwrap();

        let doc = load_image_file(&path).unwrap();
        assert!(doc.icc_profile().is_none());
        let flat = doc.export_flattened_rgba8();
        assert!(
            flat[0] >= 170,
            "linear 128 should become brighter sRGB, got {}",
            flat[0]
        );
        assert_eq!(flat[3], 255);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn fill_refusal_names_the_rule_that_stops_a_fill() {
        let mut doc = CanvasDoc::new_blank("Fill", 32, 32, Some(ColorRgba8::WHITE));
        let box_rect = PixelRect::new(4, 4, 8, 8);

        assert_eq!(
            doc.fill_refusal(FillTarget::Rect(Some(box_rect)), 1.0),
            None
        );
        assert_eq!(doc.fill_refusal(FillTarget::Seed((6, 6)), 1.0), None);
        assert_eq!(
            doc.fill_refusal(FillTarget::Rect(Some(box_rect)), 0.0),
            Some(FillRefusal::ZeroOpacity)
        );
        assert_eq!(
            doc.fill_refusal(FillTarget::Rect(Some(PixelRect::new(40, 40, 4, 4))), 1.0),
            Some(FillRefusal::OffSheet)
        );
        assert_eq!(
            doc.fill_refusal(FillTarget::Seed((40, 40)), 1.0),
            Some(FillRefusal::OffSheet)
        );

        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(20, 20, 4, 4),
            SelectionOp::Replace,
        );
        assert_eq!(
            doc.fill_refusal(FillTarget::Seed((6, 6)), 1.0),
            Some(FillRefusal::OutsideSelection)
        );
        assert_eq!(
            doc.fill_refusal(FillTarget::Rect(Some(box_rect)), 1.0),
            Some(FillRefusal::OutsideSelection)
        );

        doc.add_vector_layer(
            "Shape",
            crate::vector::VectorContent::Path {
                path: crate::vector::VectorPath::rectangle(2.0, 2.0, 8.0, 8.0, 0.0),
                fill: crate::vector::VectorFill::Solid(ColorRgba8::WHITE),
                stroke: None,
            },
            crate::vector::Affine2D::IDENTITY,
        );
        assert_eq!(
            doc.fill_refusal(FillTarget::Seed((22, 22)), 1.0),
            Some(FillRefusal::NoRasterLayer)
        );
    }

    #[test]
    fn a_mask_fill_that_changes_nothing_pushes_no_undo_step() {
        let mut doc = CanvasDoc::new_blank("MaskNoop", 16, 16, Some(ColorRgba8::WHITE));
        let top = doc.add_raster_layer("Top");
        assert!(doc.add_layer_mask(top, true));
        let steps = doc.history.entries().len();

        assert_eq!(
            doc.fill_selected_mask(ColorRgba8::WHITE, 1.0),
            Ok(FillOutcome::Unchanged),
            "the mask is already white, so filling it white changes nothing"
        );
        assert_eq!(
            doc.fill_selected_mask(ColorRgba8::TRANSPARENT, 1.0),
            Ok(FillOutcome::Unchanged),
            "a transparent colour paints nothing, as on a layer"
        );
        assert_eq!(
            doc.fill_selected_mask(ColorRgba8::WHITE, 0.0),
            Err(FillRefusal::ZeroOpacity),
            "the slider at zero is still a refusal"
        );
        assert_eq!(
            doc.history.entries().len(),
            steps,
            "neither empty mask fill may push an undo step"
        );
    }

    #[test]
    fn a_mask_fill_names_its_own_refusals() {
        let mut doc = CanvasDoc::new_blank("NoMask", 16, 16, Some(ColorRgba8::WHITE));
        assert_eq!(
            doc.fill_selected_mask(ColorRgba8::BLACK, 1.0),
            Err(FillRefusal::NoMask),
            "a layer without a mask has nothing to fill"
        );

        let top = doc.add_raster_layer("Top");
        assert!(doc.add_layer_mask(top, true));
        assert_eq!(
            doc.fill_selected_mask(ColorRgba8::BLACK, 0.0),
            Err(FillRefusal::ZeroOpacity),
            "a mask fill answers zero opacity like every other fill"
        );
        assert_eq!(
            doc.fill_selected_mask(ColorRgba8::BLACK, 1.0),
            Ok(FillOutcome::Painted)
        );
    }

    #[test]
    fn a_box_outside_the_selection_is_refused_without_an_undo_step() {
        let mut doc = CanvasDoc::new_blank("Box", 32, 32, Some(ColorRgba8::WHITE));
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(4, 4, 4, 4),
            SelectionOp::Replace,
        );
        let steps = doc.history.entries().len();
        assert_eq!(
            doc.fill_rect(PixelRect::new(20, 20, 4, 4), ColorRgba8::BLACK, 1.0),
            Err(FillRefusal::OutsideSelection)
        );
        assert_eq!(
            doc.history.entries().len(),
            steps,
            "a box the selection excludes must not push an undo step"
        );
    }

    #[test]
    fn loading_a_selection_from_a_larger_canvas_does_not_keep_an_off_sheet_one() {
        let mut doc = CanvasDoc::new_blank("Saved", 64, 64, Some(ColorRgba8::WHITE));
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(40, 40, 16, 16),
            SelectionOp::Replace,
        );
        assert!(doc.save_selection("corner"));
        assert!(doc.resize_canvas(32, 32, Anchor9::TopLeft));
        assert!(
            doc.selection.is_empty(),
            "resizing clears the live selection"
        );

        assert!(doc.load_selection("corner"));
        assert!(
            doc.selection.is_empty(),
            "a saved selection that misses the sheet selects nothing"
        );
    }

    #[test]
    fn a_fill_that_changes_nothing_reports_it_and_leaves_no_undo_step() {
        let mut doc = CanvasDoc::new_blank("Same", 16, 16, Some(ColorRgba8::WHITE));
        assert_eq!(
            doc.fill_selection(ColorRgba8::WHITE, 1.0),
            Ok(FillOutcome::Unchanged),
            "filling white over white changes no pixel"
        );
        assert!(!doc.undo(), "an empty fill must not push history");

        assert_eq!(
            doc.fill_rect(PixelRect::new(2, 2, 4, 4), ColorRgba8::WHITE, 1.0),
            Ok(FillOutcome::Unchanged)
        );
        assert!(!doc.undo(), "an empty box must not push history");
    }

    #[test]
    fn fill_rect_fills_only_inside_the_box_and_clamps_to_the_canvas() {
        let mut doc = CanvasDoc::new_blank("Box", 32, 32, Some(ColorRgba8::TRANSPARENT));
        let layer_id = doc.active_layer_id;
        let red = ColorRgba8::from_rgba(255, 0, 0, 255);
        let pixel = |doc: &CanvasDoc, x: i32, y: i32| {
            doc.layer(layer_id)
                .expect("layer")
                .as_raster()
                .expect("raster")
                .tiles
                .get_pixel(x, y)
        };

        // Straddles the bottom-left corner: the on-sheet part still fills.
        assert_eq!(
            doc.fill_rect(PixelRect::new(-4, 28, 12, 12), red, 1.0),
            Ok(FillOutcome::Painted)
        );
        assert_eq!(pixel(&doc, 0, 31), red, "inside the clamped box");
        assert_eq!(pixel(&doc, 7, 29), red, "inside the clamped box");
        assert_eq!(
            pixel(&doc, 8, 29),
            ColorRgba8::TRANSPARENT,
            "right of the box"
        );
        assert_eq!(pixel(&doc, 3, 27), ColorRgba8::TRANSPARENT, "above the box");

        assert_eq!(
            doc.fill_rect(PixelRect::new(40, 40, 4, 4), red, 1.0),
            Err(FillRefusal::OffSheet),
            "a box entirely off the sheet fills nothing"
        );
        assert_eq!(
            doc.fill_rect(PixelRect::new(2, 2, 0, 5), red, 1.0),
            Err(FillRefusal::EmptyDrag),
            "an empty box fills nothing"
        );
    }

    #[test]
    fn fill_rect_respects_the_selection_and_undoes_as_one_step() {
        let mut doc = CanvasDoc::new_blank("Box", 16, 16, Some(ColorRgba8::TRANSPARENT));
        let layer_id = doc.active_layer_id;
        let blue = ColorRgba8::from_rgba(0, 0, 255, 255);
        let pixel = |doc: &CanvasDoc, x: i32, y: i32| {
            doc.layer(layer_id)
                .expect("layer")
                .as_raster()
                .expect("raster")
                .tiles
                .get_pixel(x, y)
        };

        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(4, 4, 4, 4),
            SelectionOp::Replace,
        );
        assert_eq!(
            doc.fill_rect(PixelRect::new(0, 0, 16, 16), blue, 1.0),
            Ok(FillOutcome::Painted)
        );
        assert_eq!(pixel(&doc, 5, 5), blue, "inside the selection");
        assert_eq!(
            pixel(&doc, 1, 1),
            ColorRgba8::TRANSPARENT,
            "the box stops at the selection"
        );

        assert!(doc.undo());
        assert_eq!(
            pixel(&doc, 5, 5),
            ColorRgba8::TRANSPARENT,
            "one undo removes the whole box"
        );
    }
}
