//! Pure-Rust vector shapes, cubic Bezier paths, SVG import/export (`resvg`/`usvg`/`tiny-skia`),
//! and path-to-selection / brush-stroke conversions.

use resvg::{tiny_skia, usvg};

use crate::color::ColorRgba8;
use crate::selection::SelectionMask;
use crate::tile::TileGrid;

/// A single Bezier anchor point with absolute incoming/outgoing control handles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchorPoint {
    pub pos: [f32; 2],
    pub handle_in: [f32; 2],
    pub handle_out: [f32; 2],
}

impl AnchorPoint {
    pub const fn corner(x: f32, y: f32) -> Self {
        Self {
            pos: [x, y],
            handle_in: [x, y],
            handle_out: [x, y],
        }
    }

    pub const fn smooth(pos: [f32; 2], handle_in: [f32; 2], handle_out: [f32; 2]) -> Self {
        Self {
            pos,
            handle_in,
            handle_out,
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.pos[0] += dx;
        self.pos[1] += dy;
        self.handle_in[0] += dx;
        self.handle_in[1] += dy;
        self.handle_out[0] += dx;
        self.handle_out[1] += dy;
    }
}

/// A single open or closed cubic Bezier subpath.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorSubpath {
    pub points: Vec<AnchorPoint>,
    pub closed: bool,
}

/// Resolution-independent vector path composed of one or more subpaths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VectorPath {
    pub subpaths: Vec<VectorSubpath>,
}

impl VectorPath {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a rectangle (or rounded rectangle when `corner_radius > 0.0`).
    pub fn rectangle(x: f32, y: f32, w: f32, h: f32, corner_radius: f32) -> Self {
        let w = w.abs().max(1.0);
        let h = h.abs().max(1.0);
        let r = corner_radius.clamp(0.0, w.min(h) * 0.5);
        if r <= 0.5 {
            return Self {
                subpaths: vec![VectorSubpath {
                    points: vec![
                        AnchorPoint::corner(x, y),
                        AnchorPoint::corner(x + w, y),
                        AnchorPoint::corner(x + w, y + h),
                        AnchorPoint::corner(x, y + h),
                    ],
                    closed: true,
                }],
            };
        }

        const K: f32 = 0.552_284_8;
        let kr = r * K;
        let pts = vec![
            AnchorPoint::smooth([x + r, y], [x + r - kr, y], [x + r, y]),
            AnchorPoint::smooth([x + w - r, y], [x + w - r, y], [x + w - r + kr, y]),
            AnchorPoint::smooth([x + w, y + r], [x + w, y + r - kr], [x + w, y + r]),
            AnchorPoint::smooth(
                [x + w, y + h - r],
                [x + w, y + h - r],
                [x + w, y + h - r + kr],
            ),
            AnchorPoint::smooth(
                [x + w - r, y + h],
                [x + w - r + kr, y + h],
                [x + w - r, y + h],
            ),
            AnchorPoint::smooth([x + r, y + h], [x + r, y + h], [x + r - kr, y + h]),
            AnchorPoint::smooth([x, y + h - r], [x, y + h - r + kr], [x, y + h - r]),
            AnchorPoint::smooth([x, y + r], [x, y + r], [x, y + r - kr]),
        ];
        Self {
            subpaths: vec![VectorSubpath {
                points: pts,
                closed: true,
            }],
        }
    }

    /// Creates a 4-anchor cubic Bezier ellipse centered at `(cx, cy)`.
    pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Self {
        const K: f32 = 0.552_284_8;
        let rx = rx.abs().max(0.5);
        let ry = ry.abs().max(0.5);
        let kx = rx * K;
        let ky = ry * K;
        Self {
            subpaths: vec![VectorSubpath {
                points: vec![
                    AnchorPoint::smooth([cx, cy - ry], [cx - kx, cy - ry], [cx + kx, cy - ry]),
                    AnchorPoint::smooth([cx + rx, cy], [cx + rx, cy - ky], [cx + rx, cy + ky]),
                    AnchorPoint::smooth([cx, cy + ry], [cx + kx, cy + ry], [cx - kx, cy + ry]),
                    AnchorPoint::smooth([cx - rx, cy], [cx - rx, cy + ky], [cx - rx, cy - ky]),
                ],
                closed: true,
            }],
        }
    }

    /// Creates a regular polygon with `sides >= 3`.
    pub fn polygon(cx: f32, cy: f32, radius: f32, sides: u32) -> Self {
        let sides = sides.max(3);
        let r = radius.abs().max(1.0);
        let mut points = Vec::with_capacity(sides as usize);
        for i in 0..sides {
            let angle =
                -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::TAU / sides as f32);
            points.push(AnchorPoint::corner(
                cx + r * angle.cos(),
                cy + r * angle.sin(),
            ));
        }
        Self {
            subpaths: vec![VectorSubpath {
                points,
                closed: true,
            }],
        }
    }

    /// Creates an open two-point line segment.
    pub fn line(p0: [f32; 2], p1: [f32; 2]) -> Self {
        Self {
            subpaths: vec![VectorSubpath {
                points: vec![
                    AnchorPoint::corner(p0[0], p0[1]),
                    AnchorPoint::corner(p1[0], p1[1]),
                ],
                closed: false,
            }],
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        for sp in &mut self.subpaths {
            for pt in &mut sp.points {
                pt.translate(dx, dy);
            }
        }
    }

    pub fn to_tiny_skia_path(&self) -> Option<tiny_skia::Path> {
        let mut pb = tiny_skia::PathBuilder::new();
        let mut any = false;
        for sp in &self.subpaths {
            if sp.points.is_empty() {
                continue;
            }
            any = true;
            pb.move_to(sp.points[0].pos[0], sp.points[0].pos[1]);
            for i in 1..sp.points.len() {
                push_segment(&mut pb, sp.points[i - 1], sp.points[i]);
            }
            if sp.closed && sp.points.len() >= 2 {
                push_segment(&mut pb, *sp.points.last().unwrap(), sp.points[0]);
                pb.close();
            }
        }
        if any { pb.finish() } else { None }
    }

    pub fn to_svg_d(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        for sp in &self.subpaths {
            if sp.points.is_empty() {
                continue;
            }
            let p0 = sp.points[0].pos;
            let _ = write!(out, "M {:.2} {:.2} ", p0[0], p0[1]);
            for i in 1..sp.points.len() {
                write_svg_seg(&mut out, sp.points[i - 1], sp.points[i]);
            }
            if sp.closed && sp.points.len() >= 2 {
                write_svg_seg(&mut out, *sp.points.last().unwrap(), sp.points[0]);
                out.push_str("Z ");
            }
        }
        out.trim().to_string()
    }
}

fn push_segment(pb: &mut tiny_skia::PathBuilder, a: AnchorPoint, b: AnchorPoint) {
    let straight_a =
        (a.handle_out[0] - a.pos[0]).abs() < 1e-3 && (a.handle_out[1] - a.pos[1]).abs() < 1e-3;
    let straight_b =
        (b.handle_in[0] - b.pos[0]).abs() < 1e-3 && (b.handle_in[1] - b.pos[1]).abs() < 1e-3;
    if straight_a && straight_b {
        pb.line_to(b.pos[0], b.pos[1]);
    } else {
        pb.cubic_to(
            a.handle_out[0],
            a.handle_out[1],
            b.handle_in[0],
            b.handle_in[1],
            b.pos[0],
            b.pos[1],
        );
    }
}

fn write_svg_seg(out: &mut String, a: AnchorPoint, b: AnchorPoint) {
    use std::fmt::Write;
    let straight_a =
        (a.handle_out[0] - a.pos[0]).abs() < 1e-3 && (a.handle_out[1] - a.pos[1]).abs() < 1e-3;
    let straight_b =
        (b.handle_in[0] - b.pos[0]).abs() < 1e-3 && (b.handle_in[1] - b.pos[1]).abs() < 1e-3;
    if straight_a && straight_b {
        let _ = write!(out, "L {:.2} {:.2} ", b.pos[0], b.pos[1]);
    } else {
        let _ = write!(
            out,
            "C {:.2} {:.2}, {:.2} {:.2}, {:.2} {:.2} ",
            a.handle_out[0], a.handle_out[1], b.handle_in[0], b.handle_in[1], b.pos[0], b.pos[1]
        );
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VectorFill {
    None,
    Solid(ColorRgba8),
    LinearGradient {
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<(f32, ColorRgba8)>,
    },
    RadialGradient {
        center: [f32; 2],
        radius: f32,
        stops: Vec<(f32, ColorRgba8)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeCap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VectorStroke {
    pub color: ColorRgba8,
    pub width: f32,
    pub cap: StrokeCap,
    pub join: StrokeJoin,
    pub dash: Vec<f32>,
}

/// 2D affine transformation `[sx kx tx; ky sy ty; 0 0 1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2D {
    pub sx: f32,
    pub ky: f32,
    pub kx: f32,
    pub sy: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Affine2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2D {
    pub const IDENTITY: Self = Self {
        sx: 1.0,
        ky: 0.0,
        kx: 0.0,
        sy: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub const fn translate(tx: f32, ty: f32) -> Self {
        Self {
            sx: 1.0,
            ky: 0.0,
            kx: 0.0,
            sy: 1.0,
            tx,
            ty,
        }
    }

    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            sx,
            ky: 0.0,
            kx: 0.0,
            sy,
            tx: 0.0,
            ty: 0.0,
        }
    }

    pub fn to_tiny_skia(self) -> tiny_skia::Transform {
        tiny_skia::Transform::from_row(self.sx, self.ky, self.kx, self.sy, self.tx, self.ty)
    }

    #[inline]
    pub fn transform_point(self, p: [f32; 2]) -> [f32; 2] {
        [
            self.sx * p[0] + self.kx * p[1] + self.tx,
            self.ky * p[0] + self.sy * p[1] + self.ty,
        ]
    }
}

/// Vector layer source geometry (either editable Bezier path/shape or imported SVG tree).
#[derive(Clone, Debug, PartialEq)]
pub enum VectorContent {
    Path {
        path: VectorPath,
        fill: VectorFill,
        stroke: Option<VectorStroke>,
    },
    Svg {
        raw_svg: String,
        intrinsic_size: [f32; 2],
    },
}

/// Resolution-independent vector / SVG layer with cached 256x256 straight-alpha tiles.
#[derive(Clone, Debug)]
pub struct VectorLayer {
    pub content: VectorContent,
    pub transform: Affine2D,
    pub cached_tiles: TileGrid,
}

impl VectorLayer {
    pub fn new(content: VectorContent, transform: Affine2D, doc_w: u32, doc_h: u32) -> Self {
        let mut layer = Self {
            content,
            transform,
            cached_tiles: TileGrid::new(),
        };
        layer.rasterize(doc_w, doc_h);
        layer
    }

    /// Parses and rasterizes an SVG XML string into a `VectorLayer`.
    pub fn from_svg_str(
        raw_svg: String,
        transform: Affine2D,
        doc_w: u32,
        doc_h: u32,
    ) -> Result<(Self, [f32; 2]), String> {
        let opts = usvg::Options::default();
        let tree =
            usvg::Tree::from_str(&raw_svg, &opts).map_err(|e| format!("SVG parse error: {e}"))?;
        let sz = tree.size();
        let intrinsic = [sz.width(), sz.height()];
        let mut layer = Self {
            content: VectorContent::Svg {
                raw_svg,
                intrinsic_size: intrinsic,
            },
            transform,
            cached_tiles: TileGrid::new(),
        };
        layer.rasterize_svg_tree(&tree, doc_w, doc_h);
        Ok((layer, intrinsic))
    }

    /// Re-rasterizes vector content at document resolution into `cached_tiles`.
    pub fn rasterize(&mut self, doc_w: u32, doc_h: u32) {
        self.cached_tiles = TileGrid::new();
        let w = doc_w.max(1);
        let h = doc_h.max(1);

        match &self.content {
            VectorContent::Path { path, fill, stroke } => {
                let Some(skia_path) = path.to_tiny_skia_path() else {
                    return;
                };
                let Some(mut pixmap) = tiny_skia::Pixmap::new(w, h) else {
                    return;
                };
                let ts = self.transform.to_tiny_skia();

                if let Some(paint) = build_fill_paint(fill) {
                    pixmap.fill_path(&skia_path, &paint, tiny_skia::FillRule::Winding, ts, None);
                }

                if let Some(st) = stroke
                    && st.width > 0.0
                {
                    let mut paint = tiny_skia::Paint::default();
                    paint.set_color_rgba8(st.color.r, st.color.g, st.color.b, st.color.a);
                    paint.anti_alias = true;

                    let mut skia_stroke = tiny_skia::Stroke {
                        width: st.width,
                        line_cap: match st.cap {
                            StrokeCap::Butt => tiny_skia::LineCap::Butt,
                            StrokeCap::Round => tiny_skia::LineCap::Round,
                            StrokeCap::Square => tiny_skia::LineCap::Square,
                        },
                        line_join: match st.join {
                            StrokeJoin::Miter => tiny_skia::LineJoin::Miter,
                            StrokeJoin::Round => tiny_skia::LineJoin::Round,
                            StrokeJoin::Bevel => tiny_skia::LineJoin::Bevel,
                        },
                        ..Default::default()
                    };
                    if !st.dash.is_empty() {
                        skia_stroke.dash = tiny_skia::StrokeDash::new(st.dash.clone(), 0.0);
                    }
                    pixmap.stroke_path(&skia_path, &paint, &skia_stroke, ts, None);
                }

                write_pixmap_into_tile_grid(&pixmap, &mut self.cached_tiles);
            }
            VectorContent::Svg { raw_svg, .. } => {
                let opts = usvg::Options::default();
                if let Ok(tree) = usvg::Tree::from_str(raw_svg, &opts) {
                    self.rasterize_svg_tree(&tree, w, h);
                }
            }
        }
    }

    fn rasterize_svg_tree(&mut self, tree: &usvg::Tree, doc_w: u32, doc_h: u32) {
        self.cached_tiles = TileGrid::new();
        let Some(mut pixmap) = tiny_skia::Pixmap::new(doc_w.max(1), doc_h.max(1)) else {
            return;
        };
        resvg::render(tree, self.transform.to_tiny_skia(), &mut pixmap.as_mut());
        write_pixmap_into_tile_grid(&pixmap, &mut self.cached_tiles);
    }

    /// Serializes this vector layer as an SVG `<path>` or `<g>` element.
    pub fn to_svg_element(&self) -> String {
        use std::fmt::Write;
        let tf = format!(
            "matrix({:.4} {:.4} {:.4} {:.4} {:.2} {:.2})",
            self.transform.sx,
            self.transform.ky,
            self.transform.kx,
            self.transform.sy,
            self.transform.tx,
            self.transform.ty
        );
        match &self.content {
            VectorContent::Path { path, fill, stroke } => {
                let d = path.to_svg_d();
                let (fill_attr, fill_op) = match fill {
                    VectorFill::None => ("none".to_string(), 1.0),
                    VectorFill::Solid(c) => (
                        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b),
                        c.a as f32 / 255.0,
                    ),
                    VectorFill::LinearGradient { stops, .. }
                    | VectorFill::RadialGradient { stops, .. } => {
                        let c = stops.first().map_or(ColorRgba8::BLACK, |s| s.1);
                        (
                            format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b),
                            c.a as f32 / 255.0,
                        )
                    }
                };
                let mut stroke_attrs = String::from("stroke=\"none\"");
                if let Some(st) = stroke
                    && st.width > 0.0
                {
                    stroke_attrs.clear();
                    let _ = write!(
                        stroke_attrs,
                        "stroke=\"#{:02X}{:02X}{:02X}\" stroke-width=\"{:.2}\" stroke-opacity=\"{:.3}\"",
                        st.color.r,
                        st.color.g,
                        st.color.b,
                        st.width,
                        st.color.a as f32 / 255.0
                    );
                }
                format!(
                    "<path d=\"{d}\" fill=\"{fill_attr}\" fill-opacity=\"{fill_op:.3}\" {stroke_attrs} transform=\"{tf}\"/>"
                )
            }
            VectorContent::Svg { raw_svg, .. } => {
                let inner = strip_outer_svg_tag(raw_svg);
                format!("<g transform=\"{tf}\">{inner}</g>")
            }
        }
    }
}

fn strip_outer_svg_tag(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(start_tag_end) = trimmed
        .find("<svg")
        .and_then(|s| trimmed[s..].find('>').map(|e| s + e + 1))
        && let Some(end_tag) = trimmed.rfind("</svg>")
        && start_tag_end <= end_tag
    {
        return trimmed[start_tag_end..end_tag].trim();
    }
    trimmed
}

fn build_fill_paint(fill: &VectorFill) -> Option<tiny_skia::Paint<'static>> {
    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..Default::default()
    };
    match fill {
        VectorFill::None => return None,
        VectorFill::Solid(c) => {
            if c.a == 0 {
                return None;
            }
            paint.set_color_rgba8(c.r, c.g, c.b, c.a);
        }
        VectorFill::LinearGradient { start, end, stops } => {
            if stops.len() < 2 {
                let c = stops.first().map_or(ColorRgba8::BLACK, |s| s.1);
                paint.set_color_rgba8(c.r, c.g, c.b, c.a);
            } else {
                let skia_stops: Vec<_> = stops
                    .iter()
                    .map(|&(pos, c)| {
                        tiny_skia::GradientStop::new(
                            pos,
                            tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a),
                        )
                    })
                    .collect();
                paint.shader = tiny_skia::LinearGradient::new(
                    tiny_skia::Point::from_xy(start[0], start[1]),
                    tiny_skia::Point::from_xy(end[0], end[1]),
                    skia_stops,
                    tiny_skia::SpreadMode::Pad,
                    tiny_skia::Transform::identity(),
                )?;
            }
        }
        VectorFill::RadialGradient {
            center,
            radius,
            stops,
        } => {
            if stops.len() < 2 {
                let c = stops.first().map_or(ColorRgba8::BLACK, |s| s.1);
                paint.set_color_rgba8(c.r, c.g, c.b, c.a);
            } else {
                let skia_stops: Vec<_> = stops
                    .iter()
                    .map(|&(pos, c)| {
                        tiny_skia::GradientStop::new(
                            pos,
                            tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a),
                        )
                    })
                    .collect();
                let c_pt = tiny_skia::Point::from_xy(center[0], center[1]);
                paint.shader = tiny_skia::RadialGradient::new(
                    c_pt,
                    0.0,
                    c_pt,
                    radius.max(1.0),
                    skia_stops,
                    tiny_skia::SpreadMode::Pad,
                    tiny_skia::Transform::identity(),
                )?;
            }
        }
    }
    Some(paint)
}

/// Converts `tiny_skia` premultiplied RGBA8 pixmap into straight-alpha 256x256 sparse `TileGrid`.
pub(crate) fn write_pixmap_into_tile_grid(pixmap: &tiny_skia::Pixmap, grid: &mut TileGrid) {
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let data = pixmap.data();
    for y in 0..h {
        let row_start = (y as usize * w as usize) * 4;
        for x in 0..w {
            let i = row_start + x as usize * 4;
            let a = data[i + 3];
            if a == 0 {
                continue;
            }
            let (r, g, b) = if a == 255 {
                (data[i], data[i + 1], data[i + 2])
            } else {
                let af = a as u16;
                (
                    ((data[i] as u16 * 255 + af / 2) / af).min(255) as u8,
                    ((data[i + 1] as u16 * 255 + af / 2) / af).min(255) as u8,
                    ((data[i + 2] as u16 * 255 + af / 2) / af).min(255) as u8,
                )
            };
            grid.set_pixel(x, y, ColorRgba8::from_rgba(r, g, b, a));
        }
    }
}

/// Rasterizes `path` into a `SelectionMask` of dimensions `doc_w x doc_h`.
pub fn path_to_selection_mask(
    path: &VectorPath,
    transform: Affine2D,
    doc_w: u32,
    doc_h: u32,
) -> SelectionMask {
    let mut sel = SelectionMask::empty();
    let Some(skia_path) = path.to_tiny_skia_path() else {
        return sel;
    };
    let Some(mut pixmap) = tiny_skia::Pixmap::new(doc_w.max(1), doc_h.max(1)) else {
        return sel;
    };
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    pixmap.fill_path(
        &skia_path,
        &paint,
        tiny_skia::FillRule::Winding,
        transform.to_tiny_skia(),
        None,
    );

    let data = pixmap.data();
    let w = doc_w as usize;
    let h = doc_h as usize;
    let mut alpha_pts = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let a = data[(y * w + x) * 4 + 3];
            if a > 0 {
                alpha_pts.push((x as i32, y as i32, a));
            }
        }
    }
    if alpha_pts.is_empty() {
        return sel;
    }

    // Build polygon/mask via direct SelectionMask evaluation.
    sel.apply_alpha_points(&alpha_pts, doc_w, doc_h);
    sel
}

/// Flattens each subpath in `path` into evenly spaced `(x, y)` points for brush stroking.
pub fn sample_vector_path_points(
    path: &VectorPath,
    transform: Affine2D,
    step_px: f32,
) -> Vec<Vec<(f32, f32)>> {
    let step = step_px.max(1.0);
    let mut out = Vec::new();
    for sp in &path.subpaths {
        if sp.points.len() < 2 {
            continue;
        }
        let mut poly = Vec::new();
        let seg_count = if sp.closed {
            sp.points.len()
        } else {
            sp.points.len() - 1
        };
        for i in 0..seg_count {
            let a = sp.points[i];
            let b = sp.points[(i + 1) % sp.points.len()];
            let p0 = transform.transform_point(a.pos);
            let p1 = transform.transform_point(a.handle_out);
            let p2 = transform.transform_point(b.handle_in);
            let p3 = transform.transform_point(b.pos);

            let chord = ((p3[0] - p0[0]).powi(2) + (p3[1] - p0[1]).powi(2)).sqrt();
            let ctrl = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt()
                + ((p2[0] - p1[0]).powi(2) + (p2[1] - p1[1]).powi(2)).sqrt()
                + ((p3[0] - p2[0]).powi(2) + (p3[1] - p2[1]).powi(2)).sqrt();
            let approx_len = (chord + ctrl).max(1.0);
            let samples = (approx_len / step).ceil().max(1.0) as usize;
            let start_s = if i == 0 { 0 } else { 1 };
            for s in start_s..=samples {
                let t = s as f32 / samples as f32;
                let u = 1.0 - t;
                let x = u * u * u * p0[0]
                    + 3.0 * u * u * t * p1[0]
                    + 3.0 * u * t * t * p2[0]
                    + t * t * t * p3[0];
                let y = u * u * u * p0[1]
                    + 3.0 * u * u * t * p1[1]
                    + 3.0 * u * t * t * p2[1]
                    + t * t * t * p3[1];
                poly.push((x, y));
            }
        }
        if poly.len() >= 2 {
            out.push(poly);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_shapes_rasterize_cleanly_and_export_svg() {
        let path = VectorPath::rectangle(10.0, 10.0, 40.0, 30.0, 6.0);
        assert!(!path.to_svg_d().is_empty());

        let layer = VectorLayer::new(
            VectorContent::Path {
                path: VectorPath::ellipse(32.0, 32.0, 20.0, 20.0),
                fill: VectorFill::Solid(ColorRgba8::from_rgba(20, 140, 240, 255)),
                stroke: Some(VectorStroke {
                    color: ColorRgba8::BLACK,
                    width: 2.0,
                    cap: StrokeCap::Round,
                    join: StrokeJoin::Round,
                    dash: Vec::new(),
                }),
            },
            Affine2D::IDENTITY,
            64,
            64,
        );

        assert_eq!(
            layer.cached_tiles.get_pixel(32, 32),
            ColorRgba8::from_rgba(20, 140, 240, 255)
        );
        assert_eq!(layer.cached_tiles.get_pixel(2, 2), ColorRgba8::TRANSPARENT);
        assert!(layer.to_svg_element().contains("<path"));
    }

    #[test]
    fn svg_import_and_scale_without_pixelation() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50" viewBox="0 0 50 50">
            <circle cx="25" cy="25" r="20" fill="#FF3300"/>
        </svg>"##;

        let (mut layer, intrinsic) =
            VectorLayer::from_svg_str(svg.to_string(), Affine2D::IDENTITY, 100, 100).unwrap();
        assert_eq!(intrinsic, [50.0, 50.0]);
        assert_eq!(
            layer.cached_tiles.get_pixel(25, 25),
            ColorRgba8::from_rgba(255, 51, 0, 255)
        );

        // Scale 2x -> circle center moves to (50, 50) crisply at full resolution!
        layer.transform = Affine2D::scale(2.0, 2.0);
        layer.rasterize(100, 100);
        assert_eq!(
            layer.cached_tiles.get_pixel(50, 50),
            ColorRgba8::from_rgba(255, 51, 0, 255)
        );
    }

    #[test]
    fn path_to_selection_and_stroke_points() {
        let rect = VectorPath::rectangle(10.0, 10.0, 20.0, 20.0, 0.0);
        let sel = path_to_selection_mask(&rect, Affine2D::IDENTITY, 64, 64);
        assert_eq!(sel.sample(20, 20), 255);
        assert_eq!(sel.sample(5, 5), 0);

        let polys = sample_vector_path_points(&rect, Affine2D::IDENTITY, 4.0);
        assert_eq!(polys.len(), 1);
        assert!(polys[0].len() >= 20);
    }
}
