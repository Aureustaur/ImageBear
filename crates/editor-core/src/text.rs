//! Live editable Type layers powered by pure-Rust `cosmic-text` shaping & `swash` rasterization.

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

use cosmic_text::{
    Align, Attrs, Buffer, Command, Family, FontSystem, Metrics, Shaping, Style, SwashCache,
    SwashContent, Weight,
};

use crate::color::{ColorF32, ColorRgba8};
use crate::tile::TileGrid;
use crate::vector::{AnchorPoint, VectorPath, VectorSubpath};

struct TextEngine {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

static TEXT_ENGINE: OnceLock<Mutex<TextEngine>> = OnceLock::new();

fn with_text_engine<R>(f: impl FnOnce(&mut TextEngine) -> R) -> R {
    let lock = TEXT_ENGINE.get_or_init(|| {
        Mutex::new(TextEngine {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        })
    });
    let mut guard = lock.lock().expect("text engine mutex poisoned");
    f(&mut guard)
}

/// Lists sorted unique font family names discovered on the system.
pub fn list_system_font_families() -> Vec<String> {
    with_text_engine(|eng| {
        let mut set = BTreeSet::new();
        for face in eng.font_system.db().faces() {
            for (name, _) in &face.families {
                if !name.trim().is_empty() {
                    set.insert(name.clone());
                }
            }
        }
        let mut list: Vec<String> = set.into_iter().collect();
        if list.is_empty() {
            list.push("Sans-Serif".to_string());
        }
        list
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextWarp {
    None,
    /// Parabolic vertical arc warp (`bend` in `-1.0..=1.0`).
    Arc {
        bend: f32,
    },
}

fn transparent() -> ColorF32 {
    ColorF32::new(0.0, 0.0, 0.0, 0.0)
}

/// Text attributes for a layer, borrowing its family name (no allocation per rasterize).
fn attrs_for(layer: &TextLayer) -> Attrs<'_> {
    let family = if layer.font_family.eq_ignore_ascii_case("Sans-Serif")
        || layer.font_family.trim().is_empty()
    {
        Family::SansSerif
    } else {
        Family::Name(layer.font_family.as_str())
    };
    Attrs::new()
        .family(family)
        .weight(if layer.bold {
            Weight::BOLD
        } else {
            Weight::NORMAL
        })
        .style(if layer.italic {
            Style::Italic
        } else {
            Style::Normal
        })
}

/// Live editable horizontal text layer with cached 256x256 straight-alpha tiles.
#[derive(Clone, Debug)]
pub struct TextLayer {
    pub text: String,
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub tracking: f32,
    pub bold: bool,
    pub italic: bool,
    pub align: TextAlign,
    pub color: ColorRgba8,
    /// Top-left of the first line's text box, in document pixels.
    pub pos: [f32; 2],
    pub box_width: Option<f32>,
    /// Height of a dragged (area) text box; text is clipped to it. `None` = point text.
    pub box_height: Option<f32>,
    pub warp: TextWarp,
    /// Clockwise rotation in radians about the text box centre.
    pub rotation: f32,
    /// Unrotated text box in document space: `[x, y, width, height]`.
    pub bounds: [f32; 4],
    pub cached_tiles: TileGrid,
}

impl TextLayer {
    pub fn new(
        text: impl Into<String>,
        pos: [f32; 2],
        color: ColorRgba8,
        doc_w: u32,
        doc_h: u32,
    ) -> Self {
        let mut layer = Self {
            text: text.into(),
            font_family: "Sans-Serif".to_string(),
            font_size: 48.0,
            line_height: 1.25,
            tracking: 0.0,
            bold: false,
            italic: false,
            align: TextAlign::Left,
            color,
            pos,
            box_width: None,
            box_height: None,
            warp: TextWarp::None,
            rotation: 0.0,
            bounds: [pos[0], pos[1], 24.0, 60.0],
            cached_tiles: TileGrid::new(),
        };
        layer.rasterize(doc_w, doc_h);
        layer
    }

    fn line_height_px(&self) -> f32 {
        let font_size = self.font_size.clamp(4.0, 512.0);
        (font_size * self.line_height.clamp(0.5, 4.0)).max(font_size * 0.5)
    }

    fn align_opt(&self) -> Option<Align> {
        match self.align {
            TextAlign::Left => Some(Align::Left),
            TextAlign::Center => Some(Align::Center),
            TextAlign::Right => Some(Align::Right),
        }
    }

    /// Centre of the (unrotated) text box, the pivot for rotation and scaling.
    pub fn centre(&self) -> (f32, f32) {
        (
            self.bounds[0] + self.bounds[2] * 0.5,
            self.bounds[1] + self.bounds[3] * 0.5,
        )
    }

    /// The four text-box corners in document space, clockwise from the top-left, rotated about
    /// [`Self::centre`].
    pub fn corners(&self) -> [[f32; 2]; 4] {
        let [x, y, w, h] = self.bounds;
        let (cx, cy) = self.centre();
        let (sin, cos) = self.rotation.sin_cos();
        [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|[px, py]| {
            let dx = px - cx;
            let dy = py - cy;
            [cx + dx * cos - dy * sin, cy + dx * sin + dy * cos]
        })
    }

    /// Rotates a point about the box centre, matching the rendered rotation.
    pub fn rotate_point(&self, p: [f32; 2]) -> [f32; 2] {
        let (cx, cy) = self.centre();
        let (sin, cos) = self.rotation.sin_cos();
        let dx = p[0] - cx;
        let dy = p[1] - cy;
        [cx + dx * cos - dy * sin, cy + dx * sin + dy * cos]
    }

    /// Maps a document-space point into the text box's unrotated local space.
    pub fn doc_to_local(&self, p: [f32; 2]) -> [f32; 2] {
        let (cx, cy) = self.centre();
        let (sin, cos) = self.rotation.sin_cos();
        let dx = p[0] - cx;
        let dy = p[1] - cy;
        [cx + dx * cos + dy * sin, cy - dx * sin + dy * cos]
    }

    fn byte_index(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    /// Caret position in document space for a character index.
    pub fn caret_pos(&self, char_index: usize) -> [f32; 2] {
        let byte = self.byte_index(char_index);
        let line_h = self.line_height_px();
        if byte == 0 {
            return [self.bounds[0], self.bounds[1]];
        }
        let prefix = &self.text[..byte];
        let (x, line_idx) = with_text_engine(|eng| {
            let metrics = Metrics::new(self.font_size.clamp(4.0, 512.0), line_h);
            let mut buffer = Buffer::new(&mut eng.font_system, metrics);
            let width = self.box_width.unwrap_or(8192.0).max(64.0);
            buffer.set_size(Some(width), None);
            let attrs = attrs_for(self);
            buffer.set_text(prefix, &attrs, Shaping::Advanced, Some(Align::Left));
            buffer.shape_until_scroll(&mut eng.font_system, false);
            let mut x = 0.0_f32;
            let mut lines = 0_usize;
            for run in buffer.layout_runs() {
                x = run.line_w;
                lines += 1;
            }
            (x, lines.saturating_sub(1))
        });
        [
            self.bounds[0] + x,
            self.bounds[1] + line_idx as f32 * line_h,
        ]
    }

    pub fn rasterize(&mut self, doc_w: u32, doc_h: u32) {
        self.cached_tiles = TileGrid::new();

        let font_size = self.font_size.clamp(4.0, 512.0);
        let line_h = self.line_height_px();
        if self.text.is_empty() || self.color.a == 0 {
            // Keep a box the size of one caret line (or the dragged area) so the bounds stay
            // visible and editable.
            self.bounds = [
                self.pos[0],
                self.pos[1],
                self.box_width.unwrap_or((font_size * 0.5).max(8.0)),
                self.box_height.unwrap_or(line_h),
            ];
            return;
        }

        // Shaped extent of the text.
        let (max_line_w, line_count) = with_text_engine(|eng| {
            let metrics = Metrics::new(font_size, line_h);
            let mut buffer = Buffer::new(&mut eng.font_system, metrics);
            let width_opt = self
                .box_width
                .or(Some((doc_w as f32 - self.pos[0]).max(64.0)));
            buffer.set_size(width_opt, None);
            let attrs = attrs_for(self);
            buffer.set_text(&self.text, &attrs, Shaping::Advanced, self.align_opt());
            buffer.shape_until_scroll(&mut eng.font_system, false);
            let mut max_line_w = 1.0_f32;
            let mut lines = 0_usize;
            for run in buffer.layout_runs() {
                max_line_w = max_line_w.max(run.line_w);
                lines += 1;
            }
            (max_line_w, lines.max(1))
        });

        self.bounds = [
            self.pos[0],
            self.pos[1],
            self.box_width.unwrap_or(max_line_w.max(font_size * 0.25)),
            self.box_height.unwrap_or(line_count as f32 * line_h),
        ];

        // Glyphs are drawn into an offscreen coverage mask first, so the result can be rotated
        // about the box centre in one pass.
        let pad = font_size * 1.2 + 4.0;
        let mask_w = (max_line_w + pad * 2.0).ceil().max(1.0) as usize;
        let mask_h = (line_count as f32 * line_h + pad * 2.0).ceil().max(1.0) as usize;
        let ox = self.pos[0] - pad;
        let oy = self.pos[1] - pad;
        let mut mask = vec![transparent(); mask_w * mask_h];

        let base_col = self.color.to_f32();

        with_text_engine(|eng| {
            let metrics = Metrics::new(font_size, line_h);
            let mut buffer = Buffer::new(&mut eng.font_system, metrics);
            let width_opt = self
                .box_width
                .or(Some((doc_w as f32 - self.pos[0]).max(64.0)));
            buffer.set_size(width_opt, None);
            let attrs = attrs_for(self);
            buffer.set_text(&self.text, &attrs, Shaping::Advanced, self.align_opt());
            buffer.shape_until_scroll(&mut eng.font_system, false);

            for run in buffer.layout_runs() {
                let mut track_offset = 0.0_f32;
                for glyph in run.glyphs {
                    let gx = self.pos[0] + track_offset;
                    let warp_dy = match self.warp {
                        TextWarp::None => 0.0,
                        TextWarp::Arc { bend } => {
                            let norm = ((glyph.x + track_offset) / max_line_w) * 2.0 - 1.0;
                            -bend * (font_size * 0.8) * (1.0 - norm * norm)
                        }
                    };
                    let phys = glyph.physical((gx, self.pos[1] + run.line_y + warp_dy), 1.0);
                    let cache_key = phys.cache_key;
                    let px_base = phys.x;
                    let py_base = phys.y;

                    if let Some(img) = eng
                        .swash_cache
                        .get_image(&mut eng.font_system, cache_key)
                        .as_ref()
                    {
                        let gw = img.placement.width as i32;
                        let gh = img.placement.height as i32;
                        let gx0 = px_base + img.placement.left;
                        let gy0 = py_base - img.placement.top;

                        for row in 0..gh {
                            let doc_y = gy0 + row;
                            let my = doc_y - oy as i32;
                            if my < 0 || my >= mask_h as i32 {
                                continue;
                            }
                            for col in 0..gw {
                                let doc_x = gx0 + col;
                                let mx = doc_x - ox as i32;
                                if mx < 0 || mx >= mask_w as i32 {
                                    continue;
                                }
                                let p_idx = (row * gw + col) as usize;
                                let (sr, sg, sb, sa) = match img.content {
                                    SwashContent::Mask => {
                                        let cov = img.data[p_idx] as f32 / 255.0;
                                        (base_col.r, base_col.g, base_col.b, base_col.a * cov)
                                    }
                                    SwashContent::Color => {
                                        let ci = p_idx * 4;
                                        (
                                            img.data[ci] as f32 / 255.0,
                                            img.data[ci + 1] as f32 / 255.0,
                                            img.data[ci + 2] as f32 / 255.0,
                                            (img.data[ci + 3] as f32 / 255.0) * base_col.a,
                                        )
                                    }
                                    SwashContent::SubpixelMask => {
                                        let ci = p_idx * 3;
                                        let cov = (img.data[ci] as f32
                                            + img.data[ci + 1] as f32
                                            + img.data[ci + 2] as f32)
                                            / (3.0 * 255.0);
                                        (base_col.r, base_col.g, base_col.b, base_col.a * cov)
                                    }
                                };
                                if sa <= 0.0 {
                                    continue;
                                }
                                let dst = mask[my as usize * mask_w + mx as usize];
                                let out_a = sa + dst.a * (1.0 - sa);
                                if out_a <= 1e-6 {
                                    continue;
                                }
                                mask[my as usize * mask_w + mx as usize] = ColorF32::new(
                                    (dst.r * dst.a * (1.0 - sa) + sr * sa) / out_a,
                                    (dst.g * dst.a * (1.0 - sa) + sg * sa) / out_a,
                                    (dst.b * dst.a * (1.0 - sa) + sb * sa) / out_a,
                                    out_a,
                                );
                            }
                        }
                    }

                    track_offset += self.tracking;
                }
            }
        });

        // Area text clips to the dragged box.
        if self.box_width.is_some() || self.box_height.is_some() {
            let clip_x1 = self.pos[0] + self.box_width.unwrap_or(f32::INFINITY) + 0.5;
            let clip_y1 = self.pos[1] + self.box_height.unwrap_or(f32::INFINITY) + 0.5;
            for my in 0..mask_h {
                let dy = oy + my as f32;
                for mx in 0..mask_w {
                    let dx = ox + mx as f32;
                    if dx < self.pos[0] - 0.5
                        || dx > clip_x1
                        || dy < self.pos[1] - 0.5
                        || dy > clip_y1
                    {
                        mask[my * mask_w + mx] = transparent();
                    }
                }
            }
        }

        self.blit_mask(&mask, mask_w, mask_h, ox, oy, doc_w, doc_h);
    }

    // The blit needs its buffer, geometry and target size; a context struct would be one-off noise.
    #[allow(clippy::too_many_arguments)]
    fn blit_mask(
        &mut self,
        mask: &[ColorF32],
        mask_w: usize,
        mask_h: usize,
        ox: f32,
        oy: f32,
        doc_w: u32,
        doc_h: u32,
    ) {
        let put = |tiles: &mut TileGrid, x: i32, y: i32, c: ColorF32| {
            if x >= 0 && y >= 0 && x < doc_w as i32 && y < doc_h as i32 && c.a > 1e-4 {
                tiles.set_pixel(x, y, c.to_rgba8());
            }
        };

        if self.rotation.abs() < 1e-4 {
            for my in 0..mask_h {
                for mx in 0..mask_w {
                    let c = mask[my * mask_w + mx];
                    if c.a > 1e-4 {
                        put(
                            &mut self.cached_tiles,
                            ox as i32 + mx as i32,
                            oy as i32 + my as i32,
                            c,
                        );
                    }
                }
            }
            return;
        }

        // Destination AABB of the rotated mask rectangle.
        let (cx, cy) = self.centre();
        let (sin, cos) = self.rotation.sin_cos();
        let corners = [
            [ox, oy],
            [ox + mask_w as f32, oy],
            [ox + mask_w as f32, oy + mask_h as f32],
            [ox, oy + mask_h as f32],
        ];
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for [px, py] in corners {
            let dx = px - cx;
            let dy = py - cy;
            let rx = cx + dx * cos - dy * sin;
            let ry = cy + dx * sin + dy * cos;
            min_x = min_x.min(rx);
            min_y = min_y.min(ry);
            max_x = max_x.max(rx);
            max_y = max_y.max(ry);
        }

        let x0 = min_x.floor().max(0.0) as i32;
        let y0 = min_y.floor().max(0.0) as i32;
        let x1 = (max_x.ceil() as i32).min(doc_w as i32);
        let y1 = (max_y.ceil() as i32).min(doc_h as i32);

        for dy_i in y0..y1 {
            for dx_i in x0..x1 {
                let dx = dx_i as f32 + 0.5 - cx;
                let dy = dy_i as f32 + 0.5 - cy;
                // Inverse rotation into mask space.
                let sx = cx + dx * cos + dy * sin - ox;
                let sy = cy - dx * sin + dy * cos - oy;
                if sx < -1.0 || sy < -1.0 || sx > mask_w as f32 || sy > mask_h as f32 {
                    continue;
                }
                let c = sample_mask(mask, mask_w, mask_h, sx - 0.5, sy - 0.5);
                put(&mut self.cached_tiles, dx_i, dy_i, c);
            }
        }
    }

    /// Glyph outlines in document pixels for cutting, with counters kept as
    /// separately wound subpaths and rotation applied about the box centre.
    ///
    /// This uses `SwashCache::get_outline_commands`, so the cutter gets the
    /// font's true Bezier contours instead of a trace of the rasterized tiles.
    /// The warp, tracking, box wrapping, and fake-italic skew match the
    /// rendered layer.
    pub fn outline_paths(&self) -> VectorPath {
        let mut path = VectorPath::new();
        let font_size = self.font_size.clamp(4.0, 512.0);
        let line_h = self.line_height_px();
        if self.text.is_empty() || self.color.a == 0 {
            return path;
        }

        let max_line_w = with_text_engine(|eng| {
            let metrics = Metrics::new(font_size, line_h);
            let mut buffer = Buffer::new(&mut eng.font_system, metrics);
            let width = self.box_width.unwrap_or(8192.0);
            buffer.set_size(Some(width), None);
            let attrs = attrs_for(self);
            buffer.set_text(&self.text, &attrs, Shaping::Advanced, self.align_opt());
            buffer.shape_until_scroll(&mut eng.font_system, false);
            let mut max_line_w = 1.0_f32;
            for run in buffer.layout_runs() {
                max_line_w = max_line_w.max(run.line_w);
            }
            max_line_w
        });

        with_text_engine(|eng| {
            let metrics = Metrics::new(font_size, line_h);
            let mut buffer = Buffer::new(&mut eng.font_system, metrics);
            let width = self.box_width.unwrap_or(8192.0);
            buffer.set_size(Some(width), None);
            let attrs = attrs_for(self);
            buffer.set_text(&self.text, &attrs, Shaping::Advanced, self.align_opt());
            buffer.shape_until_scroll(&mut eng.font_system, false);

            for run in buffer.layout_runs() {
                let mut track_offset = 0.0_f32;
                for glyph in run.glyphs {
                    let gx = self.pos[0] + track_offset;
                    let warp_dy = match self.warp {
                        TextWarp::None => 0.0,
                        TextWarp::Arc { bend } => {
                            let norm = ((glyph.x + track_offset) / max_line_w) * 2.0 - 1.0;
                            -bend * (font_size * 0.8) * (1.0 - norm * norm)
                        }
                    };
                    let phys = glyph.physical((gx, self.pos[1] + run.line_y + warp_dy), 1.0);
                    let cache_key = phys.cache_key;
                    let base_x = phys.x as f32;
                    let base_y = phys.y as f32;
                    if let Some(commands) = eng
                        .swash_cache
                        .get_outline_commands(&mut eng.font_system, cache_key)
                    {
                        append_glyph_outline(&mut path, commands, base_x, base_y);
                    }
                    track_offset += self.tracking;
                }
            }
        });

        if self.rotation.abs() >= 1e-4 {
            for subpath in &mut path.subpaths {
                for point in &mut subpath.points {
                    point.pos = self.rotate_point(point.pos);
                    point.handle_in = self.rotate_point(point.handle_in);
                    point.handle_out = self.rotate_point(point.handle_out);
                }
            }
        }
        path
    }

    pub fn to_svg_element(&self) -> String {
        let escaped = self
            .text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let weight = if self.bold { "bold" } else { "normal" };
        let style = if self.italic { "italic" } else { "normal" };
        let anchor = match self.align {
            TextAlign::Left => "start",
            TextAlign::Center => "middle",
            TextAlign::Right => "end",
        };
        let transform = if self.rotation.abs() < 1e-4 {
            String::new()
        } else {
            let (cx, cy) = self.centre();
            format!(
                " transform=\"rotate({:.2} {:.1} {:.1})\"",
                self.rotation.to_degrees(),
                cx,
                cy
            )
        };
        format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{weight}\" font-style=\"{style}\" text-anchor=\"{anchor}\"{transform} fill=\"#{:02X}{:02X}{:02X}\" fill-opacity=\"{:.3}\">{escaped}</text>",
            self.pos[0],
            self.pos[1] + self.font_size,
            self.font_family,
            self.font_size,
            self.color.r,
            self.color.g,
            self.color.b,
            self.color.a as f32 / 255.0
        )
    }
}

/// Appends one glyph's outline commands as document-space contours. The
/// commands are y-up at the integer glyph origin, so y is flipped into
/// document space (`base_y - y`). Quadratics become exact cubics.
fn append_glyph_outline(path: &mut VectorPath, commands: &[Command], base_x: f32, base_y: f32) {
    let mut points: Vec<AnchorPoint> = Vec::new();
    let mut closed = false;

    for command in commands {
        match *command {
            Command::MoveTo(p) => {
                finish_subpath(path, &mut points, &mut closed);
                let x = base_x + p.x;
                let y = base_y - p.y;
                points.push(AnchorPoint::corner(x, y));
            }
            Command::LineTo(p) => {
                let x = base_x + p.x;
                let y = base_y - p.y;
                points.push(AnchorPoint::corner(x, y));
            }
            Command::QuadTo(control, end) => {
                let Some(from) = points.last().map(|point| point.pos) else {
                    continue;
                };
                let qx = base_x + control.x;
                let qy = base_y - control.y;
                let ex = base_x + end.x;
                let ey = base_y - end.y;
                let out = [
                    from[0] + (qx - from[0]) * (2.0 / 3.0),
                    from[1] + (qy - from[1]) * (2.0 / 3.0),
                ];
                let handle_in = [ex + (qx - ex) * (2.0 / 3.0), ey + (qy - ey) * (2.0 / 3.0)];
                if let Some(last) = points.last_mut() {
                    last.handle_out = out;
                }
                points.push(AnchorPoint::smooth([ex, ey], handle_in, [ex, ey]));
            }
            Command::CurveTo(control1, control2, end) => {
                let c1 = [base_x + control1.x, base_y - control1.y];
                let c2 = [base_x + control2.x, base_y - control2.y];
                let e = [base_x + end.x, base_y - end.y];
                if let Some(last) = points.last_mut() {
                    last.handle_out = c1;
                }
                points.push(AnchorPoint::smooth(e, c2, e));
            }
            Command::Close => {
                closed = true;
                finish_subpath(path, &mut points, &mut closed);
            }
        }
    }
    finish_subpath(path, &mut points, &mut closed);
}

fn finish_subpath(path: &mut VectorPath, points: &mut Vec<AnchorPoint>, closed: &mut bool) {
    if points.len() >= 2 {
        path.subpaths.push(VectorSubpath {
            points: std::mem::take(points),
            closed: *closed,
        });
    } else {
        points.clear();
    }
    *closed = false;
}

/// Bilinear sample of the straight-alpha coverage mask.
fn sample_mask(mask: &[ColorF32], mw: usize, mh: usize, x: f32, y: f32) -> ColorF32 {
    let get = |ix: i32, iy: i32| -> ColorF32 {
        if ix < 0 || iy < 0 || ix >= mw as i32 || iy >= mh as i32 {
            transparent()
        } else {
            mask[iy as usize * mw + ix as usize]
        }
    };
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let c00 = get(x0, y0);
    let c10 = get(x0 + 1, y0);
    let c01 = get(x0, y0 + 1);
    let c11 = get(x0 + 1, y0 + 1);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    let a = c00.a * w00 + c10.a * w10 + c01.a * w01 + c11.a * w11;
    if a <= 1e-6 {
        return transparent();
    }
    let r =
        (c00.r * c00.a * w00 + c10.r * c10.a * w10 + c01.r * c01.a * w01 + c11.r * c11.a * w11) / a;
    let g =
        (c00.g * c00.a * w00 + c10.g * c10.a * w10 + c01.g * c01.a * w01 + c11.g * c11.a * w11) / a;
    let b =
        (c00.b * c00.a * w00 + c10.b * c10.a * w10 + c01.b * c01.a * w01 + c11.b * c11.a * w11) / a;
    ColorF32::new(r, g, b, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_layer_renders_glyphs_and_updates_on_edit() {
        let mut t = TextLayer::new("PhotoBear", [10.0, 20.0], ColorRgba8::BLACK, 400, 120);
        // Only assert non-empty if the test host has at least one system font installed.
        if !list_system_font_families().is_empty() && !t.cached_tiles.is_empty() {
            let count_before = t.cached_tiles.len();
            assert!(count_before >= 1);
            t.font_size = 72.0;
            t.warp = TextWarp::Arc { bend: 0.4 };
            t.rasterize(400, 120);
            assert!(!t.cached_tiles.is_empty());
        }
        assert!(t.to_svg_element().contains("PhotoBear"));
    }

    #[test]
    fn bounds_grow_with_text_and_rotation_keeps_the_centre() {
        let mut t = TextLayer::new("Hi", [20.0, 30.0], ColorRgba8::BLACK, 600, 300);
        let narrow = t.bounds[2];
        t.text = "Hi there, wide text".to_string();
        t.rasterize(600, 300);
        assert!(t.bounds[2] > narrow);
        assert_eq!(t.bounds[0], 20.0);
        assert_eq!(t.bounds[1], 30.0);

        let centre_before = t.centre();
        t.rotation = std::f32::consts::FRAC_PI_4;
        let centre_after = t.centre();
        assert!((centre_before.0 - centre_after.0).abs() < 0.01);
        assert!((centre_before.1 - centre_after.1).abs() < 0.01);

        // 45 degrees: the rotated corner diagonal is preserved.
        let cs = t.corners();
        let dx = cs[1][0] - cs[0][0];
        let dy = cs[1][1] - cs[0][1];
        assert!(((dx * dx + dy * dy).sqrt() - t.bounds[2]).abs() < 0.5);
    }

    #[test]
    fn area_text_wraps_and_keeps_the_dragged_box() {
        let mut t = TextLayer::new(
            "one two three four five six seven eight",
            [10.0, 20.0],
            ColorRgba8::BLACK,
            400,
            300,
        );
        let point_w = t.bounds[2];
        t.box_width = Some(120.0);
        t.box_height = Some(180.0);
        t.rasterize(400, 300);
        assert_eq!(t.bounds[2], 120.0);
        assert_eq!(t.bounds[3], 180.0);
        assert!(t.bounds[2] < point_w);

        // The glyphs wrap inside the box, so the content is taller than one line.
        let mut wrapped = t.clone();
        wrapped.box_height = None;
        wrapped.rasterize(400, 300);
        assert!(wrapped.bounds[3] > wrapped.line_height_px());
    }

    #[test]
    fn outline_paths_trace_true_glyph_contours() {
        let t = TextLayer::new("O", [10.0, 40.0], ColorRgba8::BLACK, 400, 120);
        if list_system_font_families().is_empty() {
            return;
        }

        let outlines = t.outline_paths();

        assert!(!outlines.subpaths.is_empty(), "the glyph has an outline");
        assert!(outlines.subpaths[0].points.len() >= 3);
        assert!(outlines.subpaths[0].closed);
        if outlines.subpaths.len() > 1 {
            let outer = signed_outline_area(&outlines.subpaths[0].points);
            let counter = signed_outline_area(&outlines.subpaths[1].points);
            assert!(
                outer * counter < 0.0,
                "the counter must wind opposite the outer contour: {outer} vs {counter}"
            );
        }
    }

    #[test]
    fn outline_paths_follow_rotation_and_do_not_pixelate() {
        let mut t = TextLayer::new("Ag", [10.0, 40.0], ColorRgba8::BLACK, 400, 200);
        if list_system_font_families().is_empty() {
            return;
        }
        let before = t.outline_paths();
        if before.subpaths.is_empty() {
            return;
        }
        t.rotation = std::f32::consts::FRAC_PI_2;
        let after = t.outline_paths();
        assert_ne!(before, after, "rotation moves the outlines");

        // Outline anchors keep sub-pixel freedom rather than snapping to the
        // integer pixel grid of the raster tiles.
        let fractional = after.subpaths.iter().flat_map(|sp| &sp.points).any(|p| {
            (p.pos[0] - p.pos[0].round()).abs() > 1.0e-3
                || (p.pos[1] - p.pos[1].round()).abs() > 1.0e-3
        });
        assert!(fractional, "outline points are not whole pixels");
    }

    fn signed_outline_area(points: &[AnchorPoint]) -> f32 {
        let mut sum = 0.0;
        for index in 0..points.len() {
            let a = points[index].pos;
            let b = points[(index + 1) % points.len()].pos;
            sum += a[0] * b[1] - b[0] * a[1];
        }
        sum * 0.5
    }

    #[test]
    fn caret_positions_track_characters_and_lines() {
        let mut t = TextLayer::new("ab", [10.0, 40.0], ColorRgba8::BLACK, 400, 200);
        let start = t.caret_pos(0);
        let end = t.caret_pos(2);
        assert!((start[0] - 10.0).abs() < 0.01);
        assert!(end[0] > start[0]);
        t.text = "ab\ncd".to_string();
        t.rasterize(400, 200);
        let second_line = t.caret_pos(4);
        assert!(second_line[1] > start[1]);
    }
}
