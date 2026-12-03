//! Move, Crop, Image/Canvas resizing (`fast_image_resize`), and Free Transform
//! perspective homography (`nalgebra`).

use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use nalgebra::{Matrix3, SMatrix, SVector};

use crate::color::{ColorF32, ColorRgba8};
use crate::layer::{Layer, LayerKind, RasterLayer, SmartObjectLayer};
use crate::text::TextLayer;
use crate::tile::{MaskTileGrid, PixelRect, TILE_SIZE, TileCoord, TileGrid};

/// Resampling algorithm used by Image Size and Free Transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ResampleFilter {
    Lanczos3,
    Bicubic,
    Bilinear,
    Nearest,
}

impl ResampleFilter {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lanczos3 => "Lanczos3 (Best)",
            Self::Bicubic => "Bicubic (Catmull-Rom)",
            Self::Bilinear => "Bilinear",
            Self::Nearest => "Nearest Neighbor",
        }
    }
}

/// 3x3 anchor grid for Canvas Size expansion / cropping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor9 {
    TopLeft,
    TopCenter,
    TopRight,
    MidLeft,
    Center,
    MidRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Anchor9 {
    pub const ALL_ROWS: [[Self; 3]; 3] = [
        [Self::TopLeft, Self::TopCenter, Self::TopRight],
        [Self::MidLeft, Self::Center, Self::MidRight],
        [Self::BottomLeft, Self::BottomCenter, Self::BottomRight],
    ];

    pub fn offset_for(self, old_w: u32, old_h: u32, new_w: u32, new_h: u32) -> (i32, i32) {
        let dw = new_w as i32 - old_w as i32;
        let dh = new_h as i32 - old_h as i32;
        let dx = match self {
            Self::TopLeft | Self::MidLeft | Self::BottomLeft => 0,
            Self::TopCenter | Self::Center | Self::BottomCenter => dw / 2,
            Self::TopRight | Self::MidRight | Self::BottomRight => dw,
        };
        let dy = match self {
            Self::TopLeft | Self::TopCenter | Self::TopRight => 0,
            Self::MidLeft | Self::Center | Self::MidRight => dh / 2,
            Self::BottomLeft | Self::BottomCenter | Self::BottomRight => dh,
        };
        (dx, dy)
    }
}

/// Resizes an RGBA8 pixel buffer using `fast_image_resize`.
pub fn resize_rgba8(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    filter: ResampleFilter,
) -> Result<Vec<u8>, String> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Err("image dimensions must be >= 1".to_string());
    }
    if src_w == dst_w && src_h == dst_h {
        return Ok(src.to_vec());
    }
    let expected = src_w as usize * src_h as usize * 4;
    if src.len() != expected {
        return Err(format!("expected {expected} RGBA bytes, got {}", src.len()));
    }

    let src_img = Image::from_vec_u8(src_w, src_h, src.to_vec(), PixelType::U8x4)
        .map_err(|e| format!("fast_image_resize src error: {e}"))?;
    let mut dst_img = Image::new(dst_w, dst_h, PixelType::U8x4);

    let alg = match filter {
        ResampleFilter::Lanczos3 => ResizeAlg::Convolution(FilterType::Lanczos3),
        ResampleFilter::Bicubic => ResizeAlg::Convolution(FilterType::CatmullRom),
        ResampleFilter::Bilinear => ResizeAlg::Convolution(FilterType::Bilinear),
        ResampleFilter::Nearest => ResizeAlg::Nearest,
    };
    let opts = ResizeOptions::new().resize_alg(alg).use_alpha(true);

    let mut resizer = Resizer::new();
    resizer
        .resize(&src_img, &mut dst_img, Some(&opts))
        .map_err(|e| format!("resize failed: {e}"))?;
    Ok(dst_img.into_vec())
}

/// 4-corner quad `[TopLeft, TopRight, BottomRight, BottomLeft]` for Free Transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeTransformQuad {
    pub corners: [[f32; 2]; 4],
}

impl FreeTransformQuad {
    pub fn from_rect(rect: PixelRect) -> Self {
        let x0 = rect.x as f32;
        let y0 = rect.y as f32;
        let x1 = rect.right() as f32;
        let y1 = rect.bottom() as f32;
        Self {
            corners: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
        }
    }

    pub fn center(&self) -> [f32; 2] {
        let mut sx = 0.0;
        let mut sy = 0.0;
        for c in &self.corners {
            sx += c[0];
            sy += c[1];
        }
        [sx * 0.25, sy * 0.25]
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        for c in &mut self.corners {
            c[0] += dx;
            c[1] += dy;
        }
    }

    pub fn flip_horizontal(&mut self) {
        let cx = self.center()[0];
        for c in &mut self.corners {
            c[0] = 2.0 * cx - c[0];
        }
    }

    pub fn flip_vertical(&mut self) {
        let cy = self.center()[1];
        for c in &mut self.corners {
            c[1] = 2.0 * cy - c[1];
        }
    }

    pub fn rotate(&mut self, radians: f32) {
        let [cx, cy] = self.center();
        let (sin_a, cos_a) = radians.sin_cos();
        for c in &mut self.corners {
            let rx = c[0] - cx;
            let ry = c[1] - cy;
            c[0] = cx + rx * cos_a - ry * sin_a;
            c[1] = cy + rx * sin_a + ry * cos_a;
        }
    }

    /// Returns `Some((x, y, w, h))` if this quad is an unrotated, unflipped axis-aligned rectangle.
    pub fn as_axis_aligned_rect(&self) -> Option<(i32, i32, u32, u32)> {
        let [tl, tr, br, bl] = self.corners;
        let eps = 1e-3;
        if (tl[1] - tr[1]).abs() < eps
            && (bl[1] - br[1]).abs() < eps
            && (tl[0] - bl[0]).abs() < eps
            && (tr[0] - br[0]).abs() < eps
            && tr[0] > tl[0] + 0.5
            && bl[1] > tl[1] + 0.5
        {
            let x = tl[0].round() as i32;
            let y = tl[1].round() as i32;
            let w = (tr[0] - tl[0]).round().max(1.0) as u32;
            let h = (bl[1] - tl[1]).round().max(1.0) as u32;
            Some((x, y, w, h))
        } else {
            None
        }
    }
}

/// Solves the 3x3 projective homography `H` mapping `src[i]` -> `dst[i]` (`i = 0..4`).
pub fn solve_homography(src: [[f32; 2]; 4], dst: [[f32; 2]; 4]) -> Option<Matrix3<f32>> {
    let mut a = SMatrix::<f32, 8, 8>::zeros();
    let mut b = SVector::<f32, 8>::zeros();

    for i in 0..4 {
        let [x, y] = src[i];
        let [u, v] = dst[i];
        let r0 = i * 2;
        let r1 = r0 + 1;

        a[(r0, 0)] = x;
        a[(r0, 1)] = y;
        a[(r0, 2)] = 1.0;
        a[(r0, 6)] = -u * x;
        a[(r0, 7)] = -u * y;
        b[r0] = u;

        a[(r1, 3)] = x;
        a[(r1, 4)] = y;
        a[(r1, 5)] = 1.0;
        a[(r1, 6)] = -v * x;
        a[(r1, 7)] = -v * y;
        b[r1] = v;
    }

    let sol = a.lu().solve(&b)?;
    Some(Matrix3::new(
        sol[0], sol[1], sol[2], sol[3], sol[4], sol[5], sol[6], sol[7], 1.0,
    ))
}

#[inline]
fn sample_bilinear(raster: &RasterLayer, x: f32, y: f32) -> ColorRgba8 {
    let px = x - 0.5;
    let py = y - 0.5;
    let x0 = px.floor() as i32;
    let y0 = py.floor() as i32;
    let fx = px - x0 as f32;
    let fy = py - y0 as f32;

    let c00 = raster
        .tiles
        .get_pixel(x0 - raster.offset_x, y0 - raster.offset_y)
        .to_f32();
    let c10 = raster
        .tiles
        .get_pixel(x0 + 1 - raster.offset_x, y0 - raster.offset_y)
        .to_f32();
    let c01 = raster
        .tiles
        .get_pixel(x0 - raster.offset_x, y0 + 1 - raster.offset_y)
        .to_f32();
    let c11 = raster
        .tiles
        .get_pixel(x0 + 1 - raster.offset_x, y0 + 1 - raster.offset_y)
        .to_f32();

    let w00 = (1.0 - fx) * (1.0 - fy) * c00.a;
    let w10 = fx * (1.0 - fy) * c10.a;
    let w01 = (1.0 - fx) * fy * c01.a;
    let w11 = fx * fy * c11.a;
    let out_a = w00 + w10 + w01 + w11;
    if out_a <= 1e-6 {
        return ColorRgba8::TRANSPARENT;
    }

    ColorF32::new(
        (c00.r * w00 + c10.r * w10 + c01.r * w01 + c11.r * w11) / out_a,
        (c00.g * w00 + c10.g * w10 + c01.g * w01 + c11.g * w11) / out_a,
        (c00.b * w00 + c10.b * w10 + c01.b * w01 + c11.b * w11) / out_a,
        out_a,
    )
    .to_rgba8()
}

/// Applies a projective / affine Free Transform to `raster` from `src_bounds` to `dst_quad`.
pub fn transform_raster_layer(
    raster: &RasterLayer,
    src_bounds: PixelRect,
    dst_quad: FreeTransformQuad,
    filter: ResampleFilter,
) -> RasterLayer {
    if src_bounds.is_empty() {
        return raster.clone();
    }

    // Fast path via `fast_image_resize` for pure axis-aligned scaling / translation.
    if let Some((dx, dy, dw, dh)) = dst_quad.as_axis_aligned_rect()
        && dw <= 16384
        && dh <= 16384
    {
        let mut src_rgba = vec![0_u8; src_bounds.w as usize * src_bounds.h as usize * 4];
        for row in 0..src_bounds.h as usize {
            let sy = src_bounds.y + row as i32;
            for col in 0..src_bounds.w as usize {
                let sx = src_bounds.x + col as i32;
                let px = raster
                    .tiles
                    .get_pixel(sx - raster.offset_x, sy - raster.offset_y);
                let i = (row * src_bounds.w as usize + col) * 4;
                src_rgba[i..i + 4].copy_from_slice(&px.to_array());
            }
        }
        if let Ok(resized) = resize_rgba8(&src_rgba, src_bounds.w, src_bounds.h, dw, dh, filter) {
            let mut out_tiles = TileGrid::new();
            for row in 0..dh as i32 {
                for col in 0..dw as i32 {
                    let i = (row as usize * dw as usize + col as usize) * 4;
                    let c = ColorRgba8::from_rgba(
                        resized[i],
                        resized[i + 1],
                        resized[i + 2],
                        resized[i + 3],
                    );
                    if c.a > 0 {
                        out_tiles.set_pixel(dx + col, dy + row, c);
                    }
                }
            }
            return RasterLayer {
                tiles: out_tiles,
                offset_x: 0,
                offset_y: 0,
            };
        }
    }

    let src_quad = FreeTransformQuad::from_rect(src_bounds);
    let Some(h_inv) = solve_homography(dst_quad.corners, src_quad.corners) else {
        return raster.clone();
    };

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for c in &dst_quad.corners {
        min_x = min_x.min(c[0]);
        min_y = min_y.min(c[1]);
        max_x = max_x.max(c[0]);
        max_y = max_y.max(c[1]);
    }
    let x0 = min_x.floor() as i32;
    let y0 = min_y.floor() as i32;
    let x1 = max_x.ceil() as i32;
    let y1 = max_y.ceil() as i32;

    let mut out_tiles = TileGrid::new();
    let sx0 = src_bounds.x as f32;
    let sy0 = src_bounds.y as f32;
    let sx1 = src_bounds.right() as f32;
    let sy1 = src_bounds.bottom() as f32;

    for y in y0..y1 {
        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let p = h_inv * nalgebra::Vector3::new(px, py, 1.0);
            if p.z.abs() <= 1e-6 {
                continue;
            }
            let sx = p.x / p.z;
            let sy = p.y / p.z;
            if sx < sx0 || sy < sy0 || sx >= sx1 || sy >= sy1 {
                continue;
            }
            let col = match filter {
                ResampleFilter::Nearest => raster.tiles.get_pixel(
                    sx.floor() as i32 - raster.offset_x,
                    sy.floor() as i32 - raster.offset_y,
                ),
                ResampleFilter::Lanczos3 | ResampleFilter::Bicubic | ResampleFilter::Bilinear => {
                    sample_bilinear(raster, sx, sy)
                }
            };
            if col.a > 0 {
                out_tiles.set_pixel(x, y, col);
            }
        }
    }

    RasterLayer {
        tiles: out_tiles,
        offset_x: 0,
        offset_y: 0,
    }
}

/// Computes tight non-transparent pixel bounds of a `RasterLayer` in document coordinates.
/// Tight bounds of every non-transparent pixel in a tile grid, ignoring layer offsets.
pub fn tiles_non_empty_bounds(tiles: &TileGrid) -> Option<PixelRect> {
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for (&coord, tile) in &tiles.tiles {
        let (ox, oy) = coord.pixel_origin();
        for ly in 0..TILE_SIZE {
            for lx in 0..TILE_SIZE {
                if tile.get_pixel(lx, ly).a > 0 {
                    let dx = ox + lx as i32;
                    let dy = oy + ly as i32;
                    min_x = min_x.min(dx);
                    min_y = min_y.min(dy);
                    max_x = max_x.max(dx);
                    max_y = max_y.max(dy);
                }
            }
        }
    }

    if max_x < min_x || max_y < min_y {
        None
    } else {
        Some(PixelRect::new(
            min_x,
            min_y,
            (max_x - min_x + 1) as u32,
            (max_y - min_y + 1) as u32,
        ))
    }
}

pub fn raster_non_empty_bounds(raster: &RasterLayer) -> Option<PixelRect> {
    let b = tiles_non_empty_bounds(&raster.tiles)?;
    Some(PixelRect::new(
        b.x + raster.offset_x,
        b.y + raster.offset_y,
        b.w,
        b.h,
    ))
}

/// The box a text layer occupies: its dragged area box, or the shaped extent of point text.
fn text_layer_box(t: &TextLayer) -> Option<PixelRect> {
    let [x, y, w, h] = t.bounds;
    if !(w > 0.5 && h > 0.5) || !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some(PixelRect::new(
        x.floor() as i32,
        y.floor() as i32,
        w.ceil() as u32,
        h.ceil() as u32,
    ))
}

pub fn layer_content_bounds(layer: &Layer, doc_w: u32, doc_h: u32) -> PixelRect {
    let fallback = PixelRect::new(0, 0, doc_w, doc_h);
    match &layer.kind {
        LayerKind::Raster(r) => raster_non_empty_bounds(r).unwrap_or(fallback),
        // A text layer reports the glyphs it actually shows: the cached tiles are what the
        // canvas draws, so a transform box built from them can never drift off the artwork the
        // way a separately tracked type box can. Empty text falls back to its own box.
        LayerKind::Text(t) => tiles_non_empty_bounds(&t.cached_tiles)
            .or_else(|| text_layer_box(t))
            .unwrap_or(fallback),
        LayerKind::Vector(v) => tiles_non_empty_bounds(&v.cached_tiles).unwrap_or(fallback),
        LayerKind::SmartObject(s) => tiles_non_empty_bounds(&s.cached_tiles).unwrap_or(fallback),
        _ => fallback,
    }
}

/// Maps a smart object's base quad through an edit transform and re-renders from its source.
/// Returns `false` for a degenerate homography instead of writing a broken quad.
pub(crate) fn transform_smart_object(
    smart: &mut SmartObjectLayer,
    src_bounds: PixelRect,
    dst_quad: FreeTransformQuad,
) -> bool {
    let src_quad = FreeTransformQuad::from_rect(src_bounds);
    let Some(h) = solve_homography(src_quad.corners, dst_quad.corners) else {
        return false;
    };
    let mut corners = smart.quad.corners;
    for c in &mut corners {
        let p = h * nalgebra::Vector3::new(c[0], c[1], 1.0);
        if p.z.abs() <= 1e-6 || !p.x.is_finite() || !p.y.is_finite() {
            return false;
        }
        let x = p.x / p.z;
        let y = p.y / p.z;
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        c[0] = x;
        c[1] = y;
    }
    smart.quad = FreeTransformQuad { corners };
    smart.rerender();
    true
}

/// Translates a layer (and any children/masks) by `(dx, dy)` in document coordinates.
pub fn translate_layer_tree(layer: &mut Layer, dx: i32, dy: i32, doc_w: u32, doc_h: u32) {
    if dx == 0 && dy == 0 {
        return;
    }
    // Layer masks share the layer's document-space geometry. Effect layers own no geometry, so
    // their masks stay put; every pixel-bearing layer and group carries its mask along.
    if !matches!(&layer.kind, LayerKind::Adjustment(_) | LayerKind::Filter(_))
        && let Some(mask) = &mut layer.mask
    {
        mask.translate(dx, dy, doc_w, doc_h);
    }
    match &mut layer.kind {
        LayerKind::Raster(r) => {
            r.offset_x += dx;
            r.offset_y += dy;
        }
        LayerKind::Vector(v) => {
            v.transform.tx += dx as f32;
            v.transform.ty += dy as f32;
            v.rasterize(doc_w, doc_h);
        }
        LayerKind::SmartObject(s) => {
            for c in &mut s.quad.corners {
                c[0] += dx as f32;
                c[1] += dy as f32;
            }
            s.rerender();
        }
        LayerKind::Text(t) => {
            t.pos[0] += dx as f32;
            t.pos[1] += dy as f32;
            t.rasterize(doc_w, doc_h);
        }
        LayerKind::Group(g) => {
            for child in &mut g.children {
                translate_layer_tree(child, dx, dy, doc_w, doc_h);
            }
        }
        // Effect layers have no geometry; they follow the stack they sit on.
        LayerKind::Adjustment(_) | LayerKind::Filter(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resize_tile_grid_rgba(
    tiles: &TileGrid,
    offset_x: i32,
    offset_y: i32,
    old_w: u32,
    old_h: u32,
    new_w: u32,
    new_h: u32,
    filter: ResampleFilter,
) -> TileGrid {
    let mut src_rgba = vec![0_u8; old_w as usize * old_h as usize * 4];
    for y in 0..old_h as i32 {
        for x in 0..old_w as i32 {
            let px = tiles.get_pixel(x - offset_x, y - offset_y);
            let i = (y as usize * old_w as usize + x as usize) * 4;
            src_rgba[i..i + 4].copy_from_slice(&px.to_array());
        }
    }
    let Ok(dst_rgba) = resize_rgba8(&src_rgba, old_w, old_h, new_w, new_h, filter) else {
        return tiles.clone();
    };
    let mut out = TileGrid::new();
    for y in 0..new_h as i32 {
        for x in 0..new_w as i32 {
            let i = (y as usize * new_w as usize + x as usize) * 4;
            let c = ColorRgba8::from_rgba(
                dst_rgba[i],
                dst_rgba[i + 1],
                dst_rgba[i + 2],
                dst_rgba[i + 3],
            );
            if c.a > 0 {
                out.set_pixel(x, y, c);
            }
        }
    }
    out
}

pub(crate) fn resize_mask_grid(
    mask: &MaskTileGrid,
    old_w: u32,
    old_h: u32,
    new_w: u32,
    new_h: u32,
    filter: ResampleFilter,
) -> MaskTileGrid {
    if mask.tiles.is_empty() {
        return MaskTileGrid::new(mask.default_value);
    }
    let mut src_rgba = vec![0_u8; old_w as usize * old_h as usize * 4];
    for y in 0..old_h as i32 {
        for x in 0..old_w as i32 {
            let v = mask.sample(x, y);
            let i = (y as usize * old_w as usize + x as usize) * 4;
            src_rgba[i] = v;
            src_rgba[i + 1] = v;
            src_rgba[i + 2] = v;
            src_rgba[i + 3] = 255;
        }
    }
    let Ok(dst_rgba) = resize_rgba8(&src_rgba, old_w, old_h, new_w, new_h, filter) else {
        return mask.clone();
    };
    let mut out = MaskTileGrid::new(mask.default_value);
    for y in 0..new_h as i32 {
        for x in 0..new_w as i32 {
            let i = (y as usize * new_w as usize + x as usize) * 4;
            out.set_pixel(x, y, dst_rgba[i]);
        }
    }
    out
}

pub(crate) fn crop_raster_layer(
    raster: &mut RasterLayer,
    crop_rect: PixelRect,
    delete_cropped_pixels: bool,
) {
    if !delete_cropped_pixels {
        raster.offset_x -= crop_rect.x;
        raster.offset_y -= crop_rect.y;
        return;
    }
    let mut out = TileGrid::new();
    for y in 0..crop_rect.h as i32 {
        for x in 0..crop_rect.w as i32 {
            let c = raster.tiles.get_pixel(
                crop_rect.x + x - raster.offset_x,
                crop_rect.y + y - raster.offset_y,
            );
            if c.a > 0 {
                out.set_pixel(x, y, c);
            }
        }
    }
    raster.tiles = out;
    raster.offset_x = 0;
    raster.offset_y = 0;
}

/// Extracts a crop rectangle after rotating the layer clockwise by `angle_rad` around the crop
/// center. Sampling is inverse-mapped from destination pixels so the extracted raster contains
/// the rotated source pixels, not just a rotated crop overlay.
///
/// With `delete_cropped_pixels == false` the output grid is expanded to the rotated source-document
/// bounds and offset relative to the crop origin, preserving pixels that fall outside the new
/// canvas. With `true` the output is exactly the crop rectangle.
pub(crate) fn crop_rotated_raster_layer(
    raster: &mut RasterLayer,
    crop_rect: PixelRect,
    angle_rad: f32,
    delete_cropped_pixels: bool,
    doc_w: u32,
    doc_h: u32,
) {
    if angle_rad.abs() < 1e-6 {
        crop_raster_layer(raster, crop_rect, delete_cropped_pixels);
        return;
    }

    let (sin, cos) = angle_rad.sin_cos();
    let cx = crop_rect.x as f32 + crop_rect.w as f32 * 0.5;
    let cy = crop_rect.y as f32 + crop_rect.h as f32 * 0.5;

    let (out_x, out_y, out_w, out_h) = if delete_cropped_pixels {
        (0, 0, crop_rect.w as i32, crop_rect.h as i32)
    } else {
        // Rotated source-document corners in crop-local coordinates, so overflow pixels survive.
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for [x, y] in [
            [0.0, 0.0],
            [doc_w as f32, 0.0],
            [doc_w as f32, doc_h as f32],
            [0.0, doc_h as f32],
        ] {
            let dx = x - cx;
            let dy = y - cy;
            let rx = cx + dx * cos - dy * sin - crop_rect.x as f32;
            let ry = cy + dx * sin + dy * cos - crop_rect.y as f32;
            min_x = min_x.min(rx);
            min_y = min_y.min(ry);
            max_x = max_x.max(rx);
            max_y = max_y.max(ry);
        }
        let x0 = min_x.floor() as i32;
        let y0 = min_y.floor() as i32;
        (
            x0,
            y0,
            (max_x.ceil() as i32 - x0).max(1),
            (max_y.ceil() as i32 - y0).max(1),
        )
    };

    let mut out = TileGrid::new();
    for y in 0..out_h {
        let py = crop_rect.y as f32 + (out_y + y) as f32 + 0.5;
        for x in 0..out_w {
            let px = crop_rect.x as f32 + (out_x + x) as f32 + 0.5;
            let rx = px - cx;
            let ry = py - cy;
            let sx = cx + rx * cos + ry * sin;
            let sy = cy - rx * sin + ry * cos;
            let c = sample_bilinear(raster, sx, sy);
            if c.a > 0 {
                out.set_pixel(x, y, c);
            }
        }
    }

    raster.tiles = out;
    raster.offset_x = if delete_cropped_pixels { 0 } else { out_x };
    raster.offset_y = if delete_cropped_pixels { 0 } else { out_y };
}

/// Ensures `TileCoord` import remains used cleanly.
const _: TileCoord = TileCoord::new(0, 0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_image_resize_and_homography_corner_mapping() {
        let src = vec![255_u8; 20 * 10 * 4];
        let scaled = resize_rgba8(&src, 20, 10, 40, 20, ResampleFilter::Lanczos3).unwrap();
        assert_eq!(scaled.len(), 40 * 20 * 4);
        assert_eq!(&scaled[0..4], &[255, 255, 255, 255]);

        let s = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let d = [[5.0, 2.0], [25.0, 4.0], [22.0, 18.0], [3.0, 16.0]];
        let h = solve_homography(s, d).unwrap();
        for i in 0..4 {
            let p = h * nalgebra::Vector3::new(s[i][0], s[i][1], 1.0);
            assert!((p.x / p.z - d[i][0]).abs() < 1e-3);
            assert!((p.y / p.z - d[i][1]).abs() < 1e-3);
        }
    }

    #[test]
    fn free_transform_perspective_warp_and_flip() {
        let mut raster = RasterLayer::new();
        raster.tiles.fill_rect(
            PixelRect::new(10, 10, 20, 20),
            ColorRgba8::from_rgba(255, 0, 0, 255),
        );
        let bounds = PixelRect::new(10, 10, 20, 20);
        let mut quad = FreeTransformQuad::from_rect(bounds);
        // Scale 2x via fast path
        quad.corners[1][0] += 20.0;
        quad.corners[2][0] += 20.0;
        quad.corners[2][1] += 20.0;
        quad.corners[3][1] += 20.0;

        let out = transform_raster_layer(&raster, bounds, quad, ResampleFilter::Nearest);
        assert_eq!(
            out.tiles.get_pixel(30, 30),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
        assert_eq!(out.tiles.get_pixel(55, 55), ColorRgba8::TRANSPARENT);

        // Perspective trapezoid warp
        let mut persp = FreeTransformQuad::from_rect(bounds);
        persp.corners[0][0] += 4.0;
        persp.corners[1][0] -= 4.0;
        let out_p = transform_raster_layer(&raster, bounds, persp, ResampleFilter::Bicubic);
        assert_eq!(
            out_p.tiles.get_pixel(20, 20),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
    }
}
