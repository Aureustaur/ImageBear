//! Layer definitions: Raster, Vector/SVG, Text, Group folder, Adjustment, and Filter variants.

use crate::adjustments::AdjustmentOp;
use crate::blend::BlendMode;
use crate::filters::FilterOp;
use crate::styles::LayerStyles;
use crate::text::TextLayer;
use crate::tile::{MaskTileGrid, PixelRect, TileGrid};
use crate::transform::{FreeTransformQuad, ResampleFilter, transform_raster_layer};
use crate::vector::VectorLayer;

/// Stable unique identifier for a layer within a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct LayerId(pub u64);

/// Whether brush/eraser strokes modify the active layer's pixels or its mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaintTarget {
    LayerContent,
    LayerMask,
}

/// Pixel-backed layer with sparse 256x256 tiles.
#[derive(Clone, Debug)]
pub struct RasterLayer {
    pub tiles: TileGrid,
    pub offset_x: i32,
    pub offset_y: i32,
}

impl RasterLayer {
    pub fn new() -> Self {
        Self {
            tiles: TileGrid::new(),
            offset_x: 0,
            offset_y: 0,
        }
    }
}

impl Default for RasterLayer {
    fn default() -> Self {
        Self::new()
    }
}

/// Hierarchical folder layer containing ordered child layers (bottom-to-top).
#[derive(Clone, Debug)]
pub struct GroupLayer {
    pub children: Vec<Layer>,
    pub expanded: bool,
    /// When `true` (default CS6 behavior), child blend modes interact with layers below the group.
    pub pass_through: bool,
}

impl GroupLayer {
    pub fn new() -> Self {
        Self {
            children: Vec::new(),
            expanded: true,
            pass_through: true,
        }
    }
}

impl Default for GroupLayer {
    fn default() -> Self {
        Self::new()
    }
}

/// Immutable source pixels plus a document-space transform.
///
/// Every transform re-renders the original source instead of resampling the previous result,
/// so repeated scaling/rotation does not accumulate degradation. `Replace Contents` swaps the
/// source and keeps the current transform.
#[derive(Clone, Debug)]
pub struct SmartObjectLayer {
    pub source: RasterLayer,
    /// Bounds of `source` in the same document-space coordinate system as `quad`.
    pub source_bounds: PixelRect,
    /// Where `source_bounds` currently lands in the document.
    pub quad: FreeTransformQuad,
    /// Document-space rendering of `source` through `quad`, rebuilt on every change.
    pub cached_tiles: TileGrid,
}

impl SmartObjectLayer {
    pub fn new(source: RasterLayer, source_bounds: PixelRect) -> Self {
        let mut smart = Self {
            source,
            source_bounds,
            quad: FreeTransformQuad::from_rect(source_bounds),
            cached_tiles: TileGrid::new(),
        };
        smart.rerender();
        smart
    }

    /// Rebuilds the displayed pixels from the original source through the current quad.
    pub fn rerender(&mut self) {
        self.cached_tiles = transform_raster_layer(
            &self.source,
            self.source_bounds,
            self.quad,
            ResampleFilter::Bicubic,
        )
        .tiles;
    }
}

/// Layer variant: Raster, Vector/SVG, Text, Group folder, Smart Object, or a non-destructive
/// effect.
///
/// `Adjustment` and `Filter` layers own no pixels: the compositor evaluates them against the
/// composite below at composite time, so their parameters stay editable and masks/blend modes
/// keep working without writing into the backdrop.
#[derive(Clone, Debug)]
pub enum LayerKind {
    Raster(RasterLayer),
    Vector(VectorLayer),
    Text(TextLayer),
    Group(GroupLayer),
    Adjustment(AdjustmentOp),
    Filter(FilterOp),
    SmartObject(SmartObjectLayer),
}

/// A single layer or folder group in a `CanvasDoc`.
#[derive(Clone, Debug)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    pub fill_opacity: f32,
    pub blend_mode: BlendMode,
    pub lock_alpha: bool,
    pub clipping_mask: bool,
    pub mask: Option<MaskTileGrid>,
    pub mask_enabled: bool,
    pub styles: LayerStyles,
    pub kind: LayerKind,
}

impl Layer {
    pub fn new_raster(id: LayerId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            lock_alpha: false,
            clipping_mask: false,
            mask: None,
            mask_enabled: true,
            styles: LayerStyles::default(),
            kind: LayerKind::Raster(RasterLayer::new()),
        }
    }

    pub fn new_vector(id: LayerId, name: impl Into<String>, vector: VectorLayer) -> Self {
        Self {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            lock_alpha: false,
            clipping_mask: false,
            mask: None,
            mask_enabled: true,
            styles: LayerStyles::default(),
            kind: LayerKind::Vector(vector),
        }
    }

    pub fn new_text(id: LayerId, name: impl Into<String>, text: TextLayer) -> Self {
        Self {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            lock_alpha: false,
            clipping_mask: false,
            mask: None,
            mask_enabled: true,
            styles: LayerStyles::default(),
            kind: LayerKind::Text(text),
        }
    }

    pub fn new_group(id: LayerId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            lock_alpha: false,
            clipping_mask: false,
            mask: None,
            mask_enabled: true,
            styles: LayerStyles::default(),
            kind: LayerKind::Group(GroupLayer::new()),
        }
    }

    pub fn new_adjustment(id: LayerId, name: impl Into<String>, op: AdjustmentOp) -> Self {
        Self {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            lock_alpha: false,
            clipping_mask: false,
            mask: None,
            mask_enabled: true,
            styles: LayerStyles::default(),
            kind: LayerKind::Adjustment(op),
        }
    }

    pub fn new_filter(id: LayerId, name: impl Into<String>, op: FilterOp) -> Self {
        Self {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            lock_alpha: false,
            clipping_mask: false,
            mask: None,
            mask_enabled: true,
            styles: LayerStyles::default(),
            kind: LayerKind::Filter(op),
        }
    }

    pub fn new_smart_object(id: LayerId, name: impl Into<String>, smart: SmartObjectLayer) -> Self {
        Self {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            blend_mode: BlendMode::Normal,
            lock_alpha: false,
            clipping_mask: false,
            mask: None,
            mask_enabled: true,
            styles: LayerStyles::default(),
            kind: LayerKind::SmartObject(smart),
        }
    }

    pub fn is_group(&self) -> bool {
        matches!(self.kind, LayerKind::Group(_))
    }

    pub fn is_raster(&self) -> bool {
        matches!(self.kind, LayerKind::Raster(_))
    }

    pub fn is_vector(&self) -> bool {
        matches!(self.kind, LayerKind::Vector(_))
    }

    pub fn is_text(&self) -> bool {
        matches!(self.kind, LayerKind::Text(_))
    }

    pub fn is_adjustment(&self) -> bool {
        matches!(self.kind, LayerKind::Adjustment(_))
    }

    pub fn is_filter(&self) -> bool {
        matches!(self.kind, LayerKind::Filter(_))
    }

    pub fn is_smart_object(&self) -> bool {
        matches!(self.kind, LayerKind::SmartObject(_))
    }

    /// True for layer kinds whose geometry Free Transform can change.
    pub fn is_transformable(&self) -> bool {
        matches!(
            self.kind,
            LayerKind::Raster(_)
                | LayerKind::Vector(_)
                | LayerKind::Text(_)
                | LayerKind::SmartObject(_)
        )
    }

    /// True for layer kinds that own pixels a brush can edit directly.
    pub fn is_pixel_layer(&self) -> bool {
        matches!(
            self.kind,
            LayerKind::Raster(_) | LayerKind::Vector(_) | LayerKind::Text(_)
        )
    }

    pub fn as_raster(&self) -> Option<&RasterLayer> {
        match &self.kind {
            LayerKind::Raster(r) => Some(r),
            _ => None,
        }
    }

    pub fn as_raster_mut(&mut self) -> Option<&mut RasterLayer> {
        match &mut self.kind {
            LayerKind::Raster(r) => Some(r),
            _ => None,
        }
    }

    pub fn as_vector(&self) -> Option<&VectorLayer> {
        match &self.kind {
            LayerKind::Vector(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_vector_mut(&mut self) -> Option<&mut VectorLayer> {
        match &mut self.kind {
            LayerKind::Vector(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&TextLayer> {
        match &self.kind {
            LayerKind::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_text_mut(&mut self) -> Option<&mut TextLayer> {
        match &mut self.kind {
            LayerKind::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_group(&self) -> Option<&GroupLayer> {
        match &self.kind {
            LayerKind::Group(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_group_mut(&mut self) -> Option<&mut GroupLayer> {
        match &mut self.kind {
            LayerKind::Group(g) => Some(g),
            _ => None,
        }
    }

    pub fn as_adjustment(&self) -> Option<&AdjustmentOp> {
        match &self.kind {
            LayerKind::Adjustment(op) => Some(op),
            _ => None,
        }
    }

    pub fn as_filter(&self) -> Option<&FilterOp> {
        match &self.kind {
            LayerKind::Filter(op) => Some(op),
            _ => None,
        }
    }

    pub fn as_smart_object(&self) -> Option<&SmartObjectLayer> {
        match &self.kind {
            LayerKind::SmartObject(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_smart_object_mut(&mut self) -> Option<&mut SmartObjectLayer> {
        match &mut self.kind {
            LayerKind::SmartObject(s) => Some(s),
            _ => None,
        }
    }

    /// Counts allocated 256x256 raster, vector/text/smart cache, and mask tiles recursively.
    pub fn allocated_tile_count(&self) -> usize {
        let mask_count = self.mask.as_ref().map_or(0, |m| m.tiles.len());
        match &self.kind {
            LayerKind::Raster(r) => r.tiles.len() + mask_count,
            LayerKind::Vector(v) => v.cached_tiles.len() + mask_count,
            LayerKind::Text(t) => t.cached_tiles.len() + mask_count,
            LayerKind::Group(g) => {
                mask_count
                    + g.children
                        .iter()
                        .map(Self::allocated_tile_count)
                        .sum::<usize>()
            }
            LayerKind::Adjustment(_) | LayerKind::Filter(_) => mask_count,
            LayerKind::SmartObject(s) => s.source.tiles.len() + s.cached_tiles.len() + mask_count,
        }
    }

    /// Creates a CoW duplicate (`Arc` tiles shared) with fresh `LayerId`s.
    pub fn clone_with_fresh_ids(&self, next_id: &mut u64) -> Self {
        let id = LayerId(*next_id);
        *next_id += 1;
        let kind = match &self.kind {
            LayerKind::Raster(r) => LayerKind::Raster(r.clone()),
            LayerKind::Vector(v) => LayerKind::Vector(v.clone()),
            LayerKind::Text(t) => LayerKind::Text(t.clone()),
            LayerKind::Group(g) => LayerKind::Group(GroupLayer {
                children: g
                    .children
                    .iter()
                    .map(|c| c.clone_with_fresh_ids(next_id))
                    .collect(),
                expanded: g.expanded,
                pass_through: g.pass_through,
            }),
            LayerKind::Adjustment(op) => LayerKind::Adjustment(op.clone()),
            LayerKind::Filter(op) => LayerKind::Filter(*op),
            LayerKind::SmartObject(s) => LayerKind::SmartObject(s.clone()),
        };
        Self {
            id,
            name: self.name.clone(),
            visible: self.visible,
            opacity: self.opacity,
            fill_opacity: self.fill_opacity,
            blend_mode: self.blend_mode,
            lock_alpha: self.lock_alpha,
            clipping_mask: self.clipping_mask,
            mask: self.mask.clone(),
            mask_enabled: self.mask_enabled,
            styles: self.styles,
            kind,
        }
    }
}
