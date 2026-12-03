//! 256x256 sparse Copy-on-Write tile storage, rectangles, and dirty-region tracking.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::color::{ColorRgba8, ColorRgba16};

/// Side length in pixels of a square canvas tile.
pub const TILE_SIZE: u32 = 256;

/// Number of pixels in a single 256x256 tile.
pub const TILE_PIXELS: usize = (TILE_SIZE * TILE_SIZE) as usize;

/// Integer tile coordinate in document or layer tile space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileCoord {
    pub tx: i32,
    pub ty: i32,
}

impl TileCoord {
    #[inline]
    pub const fn new(tx: i32, ty: i32) -> Self {
        Self { tx, ty }
    }

    /// Maps a pixel coordinate (including negative coordinates) to its containing tile.
    #[inline]
    pub const fn from_pixel(x: i32, y: i32) -> Self {
        Self {
            tx: x.div_euclid(TILE_SIZE as i32),
            ty: y.div_euclid(TILE_SIZE as i32),
        }
    }

    /// Top-left pixel coordinate of this tile.
    #[inline]
    pub const fn pixel_origin(self) -> (i32, i32) {
        (self.tx * TILE_SIZE as i32, self.ty * TILE_SIZE as i32)
    }

    /// Returns the document-space bounding box of this tile.
    #[inline]
    pub const fn pixel_rect(self) -> PixelRect {
        let (x, y) = self.pixel_origin();
        PixelRect::new(x, y, TILE_SIZE, TILE_SIZE)
    }
}

/// Axis-aligned integer pixel rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl PixelRect {
    pub const EMPTY: Self = Self {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    };

    #[inline]
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    #[inline]
    pub const fn right(self) -> i32 {
        self.x + self.w as i32
    }

    #[inline]
    pub const fn bottom(self) -> i32 {
        self.y + self.h as i32
    }

    /// Returns the smallest rectangle enclosing both `self` and `other`.
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self.right().max(other.right());
        let y1 = self.bottom().max(other.bottom());
        Self::new(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32)
    }

    /// Returns the overlapping region of `self` and `other`, or `PixelRect::EMPTY`.
    pub fn intersect(self, other: Self) -> Self {
        if self.is_empty() || other.is_empty() {
            return Self::EMPTY;
        }
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 <= x0 || y1 <= y0 {
            Self::EMPTY
        } else {
            Self::new(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32)
        }
    }

    /// Expands the rectangle outward on all sides by `pad` pixels.
    pub fn expand(self, pad: i32) -> Self {
        if self.is_empty() {
            return Self::EMPTY;
        }
        let w = (self.w as i64 + 2 * pad as i64).max(0) as u32;
        let h = (self.h as i64 + 2 * pad as i64).max(0) as u32;
        Self::new(self.x - pad, self.y - pad, w, h)
    }

    /// Iterates over all `TileCoord`s overlapped by this rectangle.
    pub fn covered_tiles(self) -> impl Iterator<Item = TileCoord> {
        let (tx0, ty0, tx1, ty1) = if self.is_empty() {
            (0, 0, -1, -1)
        } else {
            let min = TileCoord::from_pixel(self.x, self.y);
            let max = TileCoord::from_pixel(self.right() - 1, self.bottom() - 1);
            (min.tx, min.ty, max.tx, max.ty)
        };
        (ty0..=ty1).flat_map(move |ty| (tx0..=tx1).map(move |tx| TileCoord::new(tx, ty)))
    }
}

/// Tracks per-tile dirty sub-rectangles in tile-local coordinates (`0..256`).
///
/// Unconsumed off-screen tiles remain marked dirty until they scroll into view.
#[derive(Clone, Debug, Default)]
pub struct DirtyRegion {
    full_document: bool,
    resolved_after_full: HashSet<TileCoord>,
    per_tile: HashMap<TileCoord, PixelRect>,
}

impl DirtyRegion {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mark_full(&mut self) {
        self.full_document = true;
        self.resolved_after_full.clear();
        self.per_tile.clear();
    }

    pub fn mark_rect(&mut self, doc_rect: PixelRect) {
        if doc_rect.is_empty() {
            return;
        }
        for coord in doc_rect.covered_tiles() {
            if self.full_document && !self.resolved_after_full.contains(&coord) {
                continue;
            }
            let (ox, oy) = coord.pixel_origin();
            let overlap = doc_rect.intersect(coord.pixel_rect());
            if overlap.is_empty() {
                continue;
            }
            let local = PixelRect::new(overlap.x - ox, overlap.y - oy, overlap.w, overlap.h);
            self.per_tile
                .entry(coord)
                .and_modify(|existing| *existing = existing.union(local))
                .or_insert(local);
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.full_document && self.per_tile.is_empty()
    }

    pub fn clear(&mut self) {
        self.full_document = false;
        self.resolved_after_full.clear();
        self.per_tile.clear();
    }

    /// Consumes and returns local dirty rectangles for the requested document tiles,
    /// clamping each local rect to the document bounds.
    pub fn take_for_tiles(
        &mut self,
        coords: &[TileCoord],
        doc_w: u32,
        doc_h: u32,
    ) -> Vec<(TileCoord, PixelRect)> {
        let doc_rect = PixelRect::new(0, 0, doc_w, doc_h);
        let mut out = Vec::new();
        for &coord in coords {
            let tile_doc = coord.pixel_rect().intersect(doc_rect);
            if tile_doc.is_empty() {
                continue;
            }
            let (ox, oy) = coord.pixel_origin();
            let clamped_local =
                PixelRect::new(tile_doc.x - ox, tile_doc.y - oy, tile_doc.w, tile_doc.h);

            if self.full_document && self.resolved_after_full.insert(coord) {
                self.per_tile.remove(&coord);
                out.push((coord, clamped_local));
            } else if let Some(local) = self.per_tile.remove(&coord) {
                let clipped = local.intersect(clamped_local);
                if !clipped.is_empty() {
                    out.push((coord, clipped));
                }
            }
        }
        out
    }

    /// Returns the tile-local dirty rectangle pending for `coord`, if any, without consuming it.
    pub fn peek_tile(&self, coord: TileCoord, doc_w: u32, doc_h: u32) -> Option<PixelRect> {
        let doc_rect = PixelRect::new(0, 0, doc_w, doc_h);
        let tile_doc = coord.pixel_rect().intersect(doc_rect);
        if tile_doc.is_empty() {
            return None;
        }
        let (ox, oy) = coord.pixel_origin();
        let clamped_local =
            PixelRect::new(tile_doc.x - ox, tile_doc.y - oy, tile_doc.w, tile_doc.h);
        if self.full_document && !self.resolved_after_full.contains(&coord) {
            Some(clamped_local)
        } else {
            self.per_tile
                .get(&coord)
                .map(|r| r.intersect(clamped_local))
                .filter(|r| !r.is_empty())
        }
    }
}

/// Tile samples, either the compact legacy 8-bit form or full 16-bit RGBA.
/// Keeping 8-bit tiles in their own allocation avoids doubling memory for ordinary documents.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TileData {
    Rgba8(Box<[u8; TILE_PIXELS * 4]>),
    Rgba16(Box<[u16; TILE_PIXELS * 4]>),
}

/// Fixed 256x256 straight-alpha RGBA tile buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    data: TileData,
}

impl Tile {
    pub fn new_transparent() -> Self {
        Self {
            data: TileData::Rgba8(
                vec![0_u8; TILE_PIXELS * 4]
                    .into_boxed_slice()
                    .try_into()
                    .expect("exact tile byte length"),
            ),
        }
    }

    pub fn new_transparent_16() -> Self {
        Self {
            data: TileData::Rgba16(
                vec![0_u16; TILE_PIXELS * 4]
                    .into_boxed_slice()
                    .try_into()
                    .expect("exact tile sample length"),
            ),
        }
    }

    pub fn new_filled(color: ColorRgba8) -> Self {
        let mut tile = Self::new_transparent();
        tile.fill_color8(color);
        tile
    }

    pub fn new_filled16(color: ColorRgba16) -> Self {
        let mut tile = Self::new_transparent_16();
        tile.fill_color16(color);
        tile
    }

    pub fn from_rgba8_bytes(data: Box<[u8; TILE_PIXELS * 4]>) -> Self {
        Self {
            data: TileData::Rgba8(data),
        }
    }

    pub fn from_rgba16(data: Box<[u16; TILE_PIXELS * 4]>) -> Self {
        Self {
            data: TileData::Rgba16(data),
        }
    }

    #[inline]
    pub fn is_16bit(&self) -> bool {
        matches!(self.data, TileData::Rgba16(_))
    }

    #[inline]
    pub fn memory_bytes(&self) -> usize {
        match self.data {
            TileData::Rgba8(_) => TILE_PIXELS * 4,
            TileData::Rgba16(_) => TILE_PIXELS * 8,
        }
    }

    /// Converts an 8-bit tile to 16-bit storage, expanding each sample to `v * 257`.
    pub fn upgrade_to_16(&mut self) {
        if let TileData::Rgba8(old) = &self.data {
            let wide: Vec<u16> = old.iter().map(|&v| v as u16 * 257).collect();
            self.data = TileData::Rgba16(
                wide.into_boxed_slice()
                    .try_into()
                    .expect("exact tile sample length"),
            );
        }
    }

    fn fill_color8(&mut self, color: ColorRgba8) {
        match &mut self.data {
            TileData::Rgba8(data) => {
                let bytes = color.to_array();
                for chunk in data.as_chunks_mut::<4>().0 {
                    *chunk = bytes;
                }
            }
            TileData::Rgba16(data) => {
                let wide = ColorRgba16::from_rgba8(color).to_array();
                for chunk in data.as_chunks_mut::<4>().0 {
                    *chunk = wide;
                }
            }
        }
    }

    fn fill_color16(&mut self, color: ColorRgba16) {
        self.upgrade_to_16();
        if let TileData::Rgba16(data) = &mut self.data {
            let wide = color.to_array();
            for chunk in data.as_chunks_mut::<4>().0 {
                *chunk = wide;
            }
        }
    }

    pub fn is_fully_transparent(&self) -> bool {
        match &self.data {
            TileData::Rgba8(data) => data.as_chunks::<4>().0.iter().all(|px| px[3] == 0),
            TileData::Rgba16(data) => data.as_chunks::<4>().0.iter().all(|px| px[3] == 0),
        }
    }

    /// Returns the tile as 8-bit RGBA bytes, narrowing 16-bit samples for legacy codecs.
    pub fn to_rgba8_bytes(&self) -> Vec<u8> {
        match &self.data {
            TileData::Rgba8(data) => data.to_vec(),
            TileData::Rgba16(data) => data
                .iter()
                .map(|&v| ((v as u32 * 255 + 32767) / 65535) as u8)
                .collect(),
        }
    }

    /// Returns the tile as 16-bit RGBA samples, expanding 8-bit tiles exactly.
    pub fn to_rgba16_vec(&self) -> Vec<u16> {
        match &self.data {
            TileData::Rgba8(data) => data.iter().map(|&v| v as u16 * 257).collect(),
            TileData::Rgba16(data) => data.to_vec(),
        }
    }

    #[inline]
    pub fn get_pixel(&self, lx: u32, ly: u32) -> ColorRgba8 {
        debug_assert!(lx < TILE_SIZE && ly < TILE_SIZE);
        let idx = ((ly * TILE_SIZE + lx) as usize) * 4;
        match &self.data {
            TileData::Rgba8(data) => {
                ColorRgba8::from_rgba(data[idx], data[idx + 1], data[idx + 2], data[idx + 3])
            }
            TileData::Rgba16(data) => {
                ColorRgba16::from_rgba(data[idx], data[idx + 1], data[idx + 2], data[idx + 3])
                    .to_rgba8()
            }
        }
    }

    #[inline]
    pub fn get_pixel16(&self, lx: u32, ly: u32) -> ColorRgba16 {
        debug_assert!(lx < TILE_SIZE && ly < TILE_SIZE);
        let idx = ((ly * TILE_SIZE + lx) as usize) * 4;
        match &self.data {
            TileData::Rgba8(data) => ColorRgba16::from_rgba8(ColorRgba8::from_rgba(
                data[idx],
                data[idx + 1],
                data[idx + 2],
                data[idx + 3],
            )),
            TileData::Rgba16(data) => {
                ColorRgba16::from_rgba(data[idx], data[idx + 1], data[idx + 2], data[idx + 3])
            }
        }
    }

    #[inline]
    pub fn set_pixel(&mut self, lx: u32, ly: u32, color: ColorRgba8) {
        debug_assert!(lx < TILE_SIZE && ly < TILE_SIZE);
        let idx = ((ly * TILE_SIZE + lx) as usize) * 4;
        match &mut self.data {
            TileData::Rgba8(data) => {
                data[idx] = color.r;
                data[idx + 1] = color.g;
                data[idx + 2] = color.b;
                data[idx + 3] = color.a;
            }
            TileData::Rgba16(data) => {
                let wide = ColorRgba16::from_rgba8(color).to_array();
                data[idx..idx + 4].copy_from_slice(&wide);
            }
        }
    }

    #[inline]
    pub fn set_pixel16(&mut self, lx: u32, ly: u32, color: ColorRgba16) {
        debug_assert!(lx < TILE_SIZE && ly < TILE_SIZE);
        if !self.is_16bit() {
            self.upgrade_to_16();
        }
        let idx = ((ly * TILE_SIZE + lx) as usize) * 4;
        if let TileData::Rgba16(data) = &mut self.data {
            data[idx..idx + 4].copy_from_slice(&color.to_array());
        }
    }
}

/// Fixed 256x256 single-channel mask tile buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaskTile {
    pub data: Box<[u8; TILE_PIXELS]>,
}

impl MaskTile {
    pub fn new_filled(val: u8) -> Self {
        Self {
            data: vec![val; TILE_PIXELS]
                .into_boxed_slice()
                .try_into()
                .expect("exact mask tile byte length"),
        }
    }

    #[inline]
    pub fn get(&self, lx: u32, ly: u32) -> u8 {
        debug_assert!(lx < TILE_SIZE && ly < TILE_SIZE);
        self.data[(ly * TILE_SIZE + lx) as usize]
    }

    #[inline]
    pub fn set(&mut self, lx: u32, ly: u32, val: u8) {
        debug_assert!(lx < TILE_SIZE && ly < TILE_SIZE);
        self.data[(ly * TILE_SIZE + lx) as usize] = val;
    }

    pub fn is_uniform(&self, val: u8) -> bool {
        self.data.iter().all(|&b| b == val)
    }

    pub fn invert(&mut self) {
        for b in self.data.iter_mut() {
            *b = 255 - *b;
        }
    }
}

/// Sparse 256x256 Copy-on-Write tile grid for raster layers.
#[derive(Clone, Debug, Default)]
pub struct TileGrid {
    pub tiles: HashMap<TileCoord, Arc<Tile>>,
    /// Preferred precision for tiles created by this grid.
    depth: crate::color::BitDepth,
}

impl TileGrid {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn new_with_depth(depth: crate::color::BitDepth) -> Self {
        Self {
            tiles: HashMap::new(),
            depth,
        }
    }

    /// Converts every existing tile to 16-bit storage.
    pub fn upgrade_to_16(&mut self) {
        for tile in self.tiles.values_mut() {
            Arc::make_mut(tile).upgrade_to_16();
        }
        self.depth = crate::color::BitDepth::Sixteen;
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    #[inline]
    pub fn get_tile(&self, coord: TileCoord) -> Option<&Arc<Tile>> {
        self.tiles.get(&coord)
    }

    /// Returns a mutable reference to the tile at `coord`, cloning via `Arc::make_mut`
    /// if shared (Copy-on-Write) or inserting a new transparent tile if absent.
    pub fn get_tile_mut(&mut self, coord: TileCoord) -> &mut Tile {
        let wide = self.depth == crate::color::BitDepth::Sixteen;
        let arc = self.tiles.entry(coord).or_insert_with(|| {
            Arc::new(if wide {
                Tile::new_transparent_16()
            } else {
                Tile::new_transparent()
            })
        });
        Arc::make_mut(arc)
    }

    pub fn set_tile(&mut self, coord: TileCoord, tile: Option<Arc<Tile>>) {
        match tile {
            Some(t) => {
                self.tiles.insert(coord, t);
            }
            None => {
                self.tiles.remove(&coord);
            }
        }
    }

    /// Drops the tile at `coord` if it exists and is completely transparent.
    pub fn prune_empty_tile(&mut self, coord: TileCoord) -> bool {
        if let Some(tile) = self.tiles.get(&coord)
            && tile.is_fully_transparent()
        {
            self.tiles.remove(&coord);
            return true;
        }
        false
    }

    #[inline]
    pub fn get_pixel(&self, x: i32, y: i32) -> ColorRgba8 {
        let coord = TileCoord::from_pixel(x, y);
        match self.tiles.get(&coord) {
            Some(tile) => {
                let lx = x.rem_euclid(TILE_SIZE as i32) as u32;
                let ly = y.rem_euclid(TILE_SIZE as i32) as u32;
                tile.get_pixel(lx, ly)
            }
            None => ColorRgba8::TRANSPARENT,
        }
    }

    pub fn set_pixel(&mut self, x: i32, y: i32, color: ColorRgba8) {
        let coord = TileCoord::from_pixel(x, y);
        if color.a == 0 && !self.tiles.contains_key(&coord) {
            return;
        }
        let lx = x.rem_euclid(TILE_SIZE as i32) as u32;
        let ly = y.rem_euclid(TILE_SIZE as i32) as u32;
        self.get_tile_mut(coord).set_pixel(lx, ly, color);
    }

    #[inline]
    pub fn get_pixel16(&self, x: i32, y: i32) -> ColorRgba16 {
        let coord = TileCoord::from_pixel(x, y);
        match self.tiles.get(&coord) {
            Some(tile) => {
                let lx = x.rem_euclid(TILE_SIZE as i32) as u32;
                let ly = y.rem_euclid(TILE_SIZE as i32) as u32;
                tile.get_pixel16(lx, ly)
            }
            None => ColorRgba16::TRANSPARENT,
        }
    }

    /// Writes a 16-bit sample, upgrading the destination tile when it is still 8-bit.
    pub fn set_pixel16(&mut self, x: i32, y: i32, color: ColorRgba16) {
        let coord = TileCoord::from_pixel(x, y);
        if color.a == 0 && !self.tiles.contains_key(&coord) {
            return;
        }
        let lx = x.rem_euclid(TILE_SIZE as i32) as u32;
        let ly = y.rem_euclid(TILE_SIZE as i32) as u32;
        let tile = self.get_tile_mut(coord);
        tile.set_pixel16(lx, ly, color);
    }

    pub fn fill_rect(&mut self, rect: PixelRect, color: ColorRgba8) {
        if rect.is_empty() {
            return;
        }
        if color.a == 0 {
            for coord in rect.covered_tiles() {
                if !self.tiles.contains_key(&coord) {
                    continue;
                }
                let overlap = rect.intersect(coord.pixel_rect());
                let (ox, oy) = coord.pixel_origin();
                let tile = self.get_tile_mut(coord);
                for y in overlap.y..overlap.bottom() {
                    for x in overlap.x..overlap.right() {
                        tile.set_pixel((x - ox) as u32, (y - oy) as u32, ColorRgba8::TRANSPARENT);
                    }
                }
                self.prune_empty_tile(coord);
            }
            return;
        }

        let wide = self.depth == crate::color::BitDepth::Sixteen;
        let solid16 = ColorRgba16::from_rgba8(color);
        for coord in rect.covered_tiles() {
            let tile_rect = coord.pixel_rect();
            let overlap = rect.intersect(tile_rect);
            if overlap == tile_rect {
                let filled = if wide || self.tiles.get(&coord).is_some_and(|t| t.is_16bit()) {
                    Tile::new_filled16(solid16)
                } else {
                    Tile::new_filled(color)
                };
                self.tiles.insert(coord, Arc::new(filled));
                continue;
            }
            let (ox, oy) = coord.pixel_origin();
            let tile = self.get_tile_mut(coord);
            let tile_wide = wide || tile.is_16bit();
            for y in overlap.y..overlap.bottom() {
                for x in overlap.x..overlap.right() {
                    if tile_wide {
                        tile.set_pixel16((x - ox) as u32, (y - oy) as u32, solid16);
                    } else {
                        tile.set_pixel((x - ox) as u32, (y - oy) as u32, color);
                    }
                }
            }
        }
    }
}

/// Sparse 256x256 single-channel tile grid for layer masks.
#[derive(Clone, Debug)]
pub struct MaskTileGrid {
    pub default_value: u8,
    pub tiles: HashMap<TileCoord, Arc<MaskTile>>,
}

impl MaskTileGrid {
    pub fn new(default_value: u8) -> Self {
        Self {
            default_value,
            tiles: HashMap::new(),
        }
    }

    #[inline]
    pub fn sample(&self, x: i32, y: i32) -> u8 {
        let coord = TileCoord::from_pixel(x, y);
        match self.tiles.get(&coord) {
            Some(tile) => {
                let lx = x.rem_euclid(TILE_SIZE as i32) as u32;
                let ly = y.rem_euclid(TILE_SIZE as i32) as u32;
                tile.get(lx, ly)
            }
            None => self.default_value,
        }
    }

    #[inline]
    pub fn get_tile(&self, coord: TileCoord) -> Option<&Arc<MaskTile>> {
        self.tiles.get(&coord)
    }

    pub fn set_tile(&mut self, coord: TileCoord, tile: Option<Arc<MaskTile>>) {
        match tile {
            Some(t) => {
                self.tiles.insert(coord, t);
            }
            None => {
                self.tiles.remove(&coord);
            }
        }
    }

    pub fn prune_default_tile(&mut self, coord: TileCoord) -> bool {
        if let Some(tile) = self.tiles.get(&coord)
            && tile.is_uniform(self.default_value)
        {
            self.tiles.remove(&coord);
            return true;
        }
        false
    }

    pub fn invert(&mut self) {
        self.default_value = 255 - self.default_value;
        for arc in self.tiles.values_mut() {
            Arc::make_mut(arc).invert();
        }
    }

    pub fn get_tile_mut(&mut self, coord: TileCoord) -> &mut MaskTile {
        let default = self.default_value;
        let arc = self
            .tiles
            .entry(coord)
            .or_insert_with(|| Arc::new(MaskTile::new_filled(default)));
        Arc::make_mut(arc)
    }

    pub fn set_pixel(&mut self, x: i32, y: i32, val: u8) {
        let coord = TileCoord::from_pixel(x, y);
        if val == self.default_value && !self.tiles.contains_key(&coord) {
            return;
        }
        let lx = x.rem_euclid(TILE_SIZE as i32) as u32;
        let ly = y.rem_euclid(TILE_SIZE as i32) as u32;
        self.get_tile_mut(coord).set(lx, ly, val);
    }

    /// Fills a rectangle with one mask value, using whole tiles where possible.
    pub(crate) fn fill_rect(&mut self, rect: PixelRect, val: u8) {
        if rect.is_empty() {
            return;
        }
        for coord in rect.covered_tiles() {
            let tile_rect = coord.pixel_rect();
            let overlap = rect.intersect(tile_rect);
            if overlap.is_empty() {
                continue;
            }
            if overlap == tile_rect {
                self.tiles
                    .insert(coord, Arc::new(MaskTile::new_filled(val)));
                continue;
            }
            let (ox, oy) = coord.pixel_origin();
            let tile = self.get_tile_mut(coord);
            for y in overlap.y..overlap.bottom() {
                let ly = (y - oy) as u32;
                for x in overlap.x..overlap.right() {
                    tile.set((x - ox) as u32, ly, val);
                }
            }
        }
    }

    /// Copies the mask through a `(dx, dy)` translation into `dest`.
    ///
    /// Rows are copied in runs bounded by source tiles, avoiding a hash lookup per pixel while a
    /// selection is being nudged with the arrow keys.
    pub(crate) fn translated(&self, dx: i32, dy: i32, dest: PixelRect) -> Self {
        let mut out = Self::new(0);
        if dest.is_empty() {
            return out;
        }
        let tile_size = TILE_SIZE as i32;
        for coord in dest.covered_tiles() {
            let (ox, oy) = coord.pixel_origin();
            let x_start = (dest.x.max(ox) - ox) as usize;
            let x_end = (dest.right().min(ox + tile_size) - ox) as usize;
            let y_start = (dest.y.max(oy) - oy) as usize;
            let y_end = (dest.bottom().min(oy + tile_size) - oy) as usize;
            if x_start >= x_end || y_start >= y_end {
                continue;
            }

            let mut tile = MaskTile::new_filled(0);
            for ly in y_start..y_end {
                let src_y = oy + ly as i32 - dy;
                let mut lx = x_start;
                while lx < x_end {
                    let src_x = ox + lx as i32 - dx;
                    let src_coord = TileCoord::from_pixel(src_x, src_y);
                    let (sx, sy) = src_coord.pixel_origin();
                    let slx = (src_x - sx) as usize;
                    let sly = (src_y - sy) as usize;
                    let run = (x_end - lx).min(TILE_SIZE as usize - slx);
                    let dst_i = ly * TILE_SIZE as usize + lx;
                    match self.tiles.get(&src_coord) {
                        Some(src_tile) => {
                            let src_i = sly * TILE_SIZE as usize + slx;
                            tile.data[dst_i..dst_i + run]
                                .copy_from_slice(&src_tile.data[src_i..src_i + run]);
                        }
                        None if self.default_value != 0 => {
                            tile.data[dst_i..dst_i + run].fill(self.default_value);
                        }
                        None => {}
                    }
                    lx += run;
                }
            }
            out.tiles.insert(coord, Arc::new(tile));
        }
        out
    }

    /// Shifts an existing mask in place, preserving its default value and clipping to the document.
    pub(crate) fn translate(&mut self, dx: i32, dy: i32, doc_w: u32, doc_h: u32) {
        if (dx == 0 && dy == 0) || self.tiles.is_empty() {
            return;
        }
        let doc_bounds = PixelRect::new(0, 0, doc_w, doc_h);
        let old_tiles = std::mem::take(&mut self.tiles);
        for (coord, tile) in old_tiles {
            if tile.is_uniform(self.default_value) {
                continue;
            }
            let (ox, oy) = coord.pixel_origin();
            let dest = PixelRect::new(
                ox.saturating_add(dx),
                oy.saturating_add(dy),
                TILE_SIZE,
                TILE_SIZE,
            )
            .intersect(doc_bounds);
            if dest.is_empty() {
                continue;
            }
            for dest_coord in dest.covered_tiles() {
                let (dox, doy) = dest_coord.pixel_origin();
                let overlap = dest.intersect(dest_coord.pixel_rect());
                if overlap.is_empty() {
                    continue;
                }
                let dest_tile = self.get_tile_mut(dest_coord);
                for y in overlap.y..overlap.bottom() {
                    let sy = (y - dy - oy) as u32;
                    let ty = (y - doy) as u32;
                    for x in overlap.x..overlap.right() {
                        let sx = (x - dx - ox) as u32;
                        dest_tile.set((x - dox) as u32, ty, tile.get(sx, sy));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_coord_positive_and_negative() {
        assert_eq!(TileCoord::from_pixel(0, 0), TileCoord::new(0, 0));
        assert_eq!(TileCoord::from_pixel(255, 255), TileCoord::new(0, 0));
        assert_eq!(TileCoord::from_pixel(256, 0), TileCoord::new(1, 0));
        assert_eq!(TileCoord::from_pixel(-1, -1), TileCoord::new(-1, -1));
        assert_eq!(TileCoord::from_pixel(-256, -257), TileCoord::new(-1, -2));
    }

    #[test]
    fn pixel_rect_ops_and_covered_tiles() {
        let a = PixelRect::new(250, 250, 20, 20);
        let b = PixelRect::new(260, 260, 20, 20);
        assert_eq!(a.intersect(b), PixelRect::new(260, 260, 10, 10));
        assert_eq!(a.union(b), PixelRect::new(250, 250, 30, 30));

        let tiles: Vec<_> = a.covered_tiles().collect();
        assert_eq!(
            tiles,
            vec![
                TileCoord::new(0, 0),
                TileCoord::new(1, 0),
                TileCoord::new(0, 1),
                TileCoord::new(1, 1),
            ]
        );
    }

    #[test]
    fn cow_tile_sharing_and_pruning() {
        let mut grid = TileGrid::new();
        let red = ColorRgba8::from_rgba(255, 0, 0, 255);
        grid.set_pixel(10, 10, red);
        assert_eq!(grid.len(), 1);

        let snap = Arc::clone(grid.get_tile(TileCoord::new(0, 0)).unwrap());
        let cloned_grid = grid.clone();
        assert!(Arc::ptr_eq(
            cloned_grid.get_tile(TileCoord::new(0, 0)).unwrap(),
            &snap
        ));

        // Mutating grid detaches via Arc::make_mut without mutating snap.
        grid.set_pixel(10, 10, ColorRgba8::TRANSPARENT);
        assert!(!Arc::ptr_eq(
            grid.get_tile(TileCoord::new(0, 0)).unwrap(),
            &snap
        ));
        assert_eq!(snap.get_pixel(10, 10), red);

        assert!(grid.prune_empty_tile(TileCoord::new(0, 0)));
        assert!(grid.is_empty());
    }

    #[test]
    fn sixteen_bit_tile_roundtrips_samples_above_eight_bit_range() {
        let color = ColorRgba16::from_rgba(30000, 12345, 65535, 40000);
        let mut tile = Tile::new_transparent_16();
        tile.set_pixel16(3, 7, color);
        assert_eq!(tile.get_pixel16(3, 7), color);
        assert!(tile.is_16bit());
        assert_eq!(tile.memory_bytes(), TILE_PIXELS * 8);
        assert_eq!(tile.get_pixel16(0, 0), ColorRgba16::TRANSPARENT);
    }

    #[test]
    fn upgrading_eight_bit_tile_is_sample_exact() {
        let color = ColorRgba8::from_rgba(12, 200, 77, 255);
        let mut tile = Tile::new_filled(color);
        tile.upgrade_to_16();
        assert_eq!(tile.get_pixel(0, 0), color);
        assert_eq!(
            tile.get_pixel16(0, 0),
            ColorRgba16::from_rgba(12 * 257, 200 * 257, 77 * 257, 65535)
        );
    }

    #[test]
    fn sixteen_bit_grid_keeps_precision_and_roundtrips_to_eight_bit() {
        let mut grid = TileGrid::new_with_depth(crate::color::BitDepth::Sixteen);
        let color = ColorRgba16::from_rgba(1024, 32768, 60000, 65535);
        grid.set_pixel16(260, 2, color);
        assert_eq!(grid.get_pixel16(260, 2), color);
        assert!(grid.get_tile(TileCoord::new(1, 0)).unwrap().is_16bit());
        assert_eq!(grid.get_pixel(260, 2), color.to_rgba8());
    }

    #[test]
    fn dirty_region_retains_unconsumed_tiles() {
        let mut dirty = DirtyRegion::new();
        dirty.mark_rect(PixelRect::new(250, 10, 20, 20));
        let taken = dirty.take_for_tiles(&[TileCoord::new(0, 0)], 512, 512);
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, TileCoord::new(0, 0));
        assert_eq!(taken[0].1, PixelRect::new(250, 10, 6, 20));

        // Tile (1, 0) was not requested yet, so it stays dirty.
        assert!(!dirty.is_empty());
        let rest = dirty.take_for_tiles(&[TileCoord::new(1, 0)], 512, 512);
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].1, PixelRect::new(0, 10, 14, 20));
        assert!(dirty.is_empty());
    }

    #[test]
    fn dirty_region_mark_rect_after_mark_full_and_consume() {
        let mut dirty = DirtyRegion::new();
        dirty.mark_full();

        let tiles = [TileCoord::new(0, 0)];
        let initial = dirty.take_for_tiles(&tiles, 512, 512);
        assert_eq!(
            initial,
            vec![(TileCoord::new(0, 0), PixelRect::new(0, 0, 256, 256))]
        );

        let sub = PixelRect::new(20, 30, 15, 25);
        dirty.mark_rect(sub);
        let after_stroke = dirty.take_for_tiles(&tiles, 512, 512);
        assert_eq!(after_stroke, vec![(TileCoord::new(0, 0), sub)]);

        let second_take = dirty.take_for_tiles(&tiles, 512, 512);
        assert!(second_take.is_empty());
    }
}
