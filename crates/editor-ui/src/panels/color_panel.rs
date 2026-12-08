//! Always-visible Color & Swatches panel with live RGB/HSB gradient sliders and Rainbow bar.

use editor_core::{CanvasDoc, ColorRgba8};
use egui::{Color32, CornerRadius, Rect, Sense, Shape, Stroke, pos2, vec2};

use crate::theme::current_palette;

/// Number of recently picked colors kept in the Swatches panel.
pub const MAX_RECENT_COLORS: usize = 12;

pub fn remember_recent_color(list: &mut Vec<ColorRgba8>, color: ColorRgba8) -> bool {
    if list.first() == Some(&color) {
        return false;
    }
    list.retain(|existing| existing != &color);
    list.insert(0, color);
    list.truncate(MAX_RECENT_COLORS);
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorTarget {
    Foreground,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSliderMode {
    Rgb,
    Hsb,
}

pub struct ColorPanelState {
    pub target: ColorTarget,
    pub mode: ColorSliderMode,
    pub hex_buf: String,
    last_synced: [u8; 3],
    pending_recent: Option<ColorRgba8>,
}

impl Default for ColorPanelState {
    fn default() -> Self {
        Self {
            target: ColorTarget::Foreground,
            mode: ColorSliderMode::Rgb,
            hex_buf: "000000".to_string(),
            last_synced: [0, 0, 0],
            pending_recent: None,
        }
    }
}

/// Curated 84-color swatches palette (12 columns × 7 rows).
const DEFAULT_SWATCHES: &[[u8; 3]; 84] = &[
    // Row 0: primaries & grayscale
    [255, 0, 0],
    [255, 255, 0],
    [0, 255, 0],
    [0, 255, 255],
    [0, 0, 255],
    [255, 0, 255],
    [255, 255, 255],
    [224, 224, 224],
    [192, 192, 192],
    [128, 128, 128],
    [64, 64, 64],
    [0, 0, 0],
    // Row 1: vivid spectrum
    [237, 28, 36],
    [242, 101, 34],
    [247, 148, 29],
    [255, 242, 0],
    [141, 198, 63],
    [57, 181, 74],
    [0, 166, 81],
    [0, 169, 157],
    [0, 174, 239],
    [0, 114, 188],
    [0, 84, 166],
    [46, 49, 146],
    // Row 2: pastels
    [245, 152, 157],
    [249, 173, 129],
    [253, 198, 137],
    [255, 247, 153],
    [196, 223, 155],
    [163, 211, 156],
    [130, 202, 156],
    [122, 204, 200],
    [109, 207, 246],
    [125, 167, 217],
    [131, 147, 202],
    [135, 129, 189],
    // Row 3: muted medium
    [240, 110, 170],
    [244, 154, 193],
    [161, 134, 190],
    [102, 45, 145],
    [146, 39, 143],
    [236, 0, 140],
    [158, 11, 15],
    [160, 65, 13],
    [163, 98, 9],
    [171, 160, 0],
    [89, 133, 39],
    [25, 123, 48],
    // Row 4: deep / dark
    [121, 0, 0],
    [123, 46, 0],
    [125, 73, 0],
    [130, 123, 0],
    [64, 102, 24],
    [0, 94, 32],
    [0, 88, 38],
    [0, 89, 82],
    [0, 91, 127],
    [0, 52, 113],
    [0, 33, 87],
    [27, 20, 100],
    // Row 5: dark purples / earth
    [68, 14, 98],
    [99, 4, 96],
    [123, 0, 70],
    [199, 178, 153],
    [153, 134, 117],
    [115, 99, 87],
    [83, 71, 65],
    [54, 47, 45],
    [198, 156, 109],
    [166, 124, 82],
    [140, 98, 57],
    [117, 76, 36],
    // Row 6: warm skin & neutral earth
    [96, 57, 19],
    [255, 223, 196],
    [240, 200, 160],
    [220, 165, 120],
    [190, 130, 85],
    [150, 95, 60],
    [110, 65, 40],
    [75, 42, 26],
    [225, 232, 240],
    [165, 185, 205],
    [95, 120, 145],
    [42, 54, 68],
];

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let h = if delta <= 1e-5 {
        0.0
    } else if (max - rf).abs() < 1e-5 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-5 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let s = if max <= 1e-5 { 0.0 } else { delta / max };
    (h.clamp(0.0, 360.0), s, max)
}

fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> [u8; 3] {
    let h = h_deg.rem_euclid(360.0);
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [
        ((r + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b + m).clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn draw_gradient_bar(
    ui: &mut egui::Ui,
    label: &str,
    val: f32,
    max_val: f32,
    stops: impl Fn(f32) -> Color32,
) -> Option<f32> {
    let pal = current_palette(ui.ctx());
    let mut new_val = None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).small().color(pal.text_muted));
        // Reserve the number field's real width up front instead of guessing a constant: a
        // three-digit value used to make the row wider than the dock, and because the dock is
        // sized from its content it grew every frame and crawled across the screen.
        let num_w = 46.0;
        let avail = (ui.available_width() - num_w - ui.spacing().item_spacing.x).max(56.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(avail, 12.0), Sense::click_and_drag());
        if ui.is_rect_visible(rect) {
            let steps = 20_usize;
            for i in 0..steps {
                let t0 = i as f32 / steps as f32;
                let t1 = (i + 1) as f32 / steps as f32;
                let col = stops((t0 + t1) * 0.5);
                let seg = Rect::from_min_max(
                    pos2(rect.min.x + t0 * rect.width(), rect.min.y),
                    pos2(rect.min.x + t1 * rect.width(), rect.max.y),
                );
                ui.painter().rect_filled(seg, 0.0, col);
            }
            ui.painter().rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, pal.border),
                egui::StrokeKind::Inside,
            );

            let tx = rect.min.x + (val / max_val.max(1e-4)).clamp(0.0, 1.0) * rect.width();
            let tri = vec![
                pos2(tx, rect.max.y - 3.0),
                pos2(tx - 4.0, rect.max.y + 3.0),
                pos2(tx + 4.0, rect.max.y + 3.0),
            ];
            ui.painter().add(Shape::convex_polygon(
                tri,
                Color32::WHITE,
                Stroke::new(1.0, Color32::BLACK),
            ));
        }
        if (resp.dragged() || resp.clicked())
            && let Some(p) = resp.interact_pointer_pos()
        {
            let t = ((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
            new_val = Some(t * max_val);
        }

        let mut num = val.round() as i32;
        let max_i = max_val.round() as i32;
        let num_h = ui.spacing().interact_size.y.max(12.0);
        if ui
            .add_sized(
                [num_w, num_h],
                egui::DragValue::new(&mut num).range(0..=max_i).speed(1.0),
            )
            .changed()
        {
            new_val = Some(num.clamp(0, max_i) as f32);
        }
    });
    new_val
}

pub fn show_color_tab(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    state: &mut ColorPanelState,
    recent_colors: &mut Vec<ColorRgba8>,
) {
    let pal = current_palette(ui.ctx());
    let cur = match state.target {
        ColorTarget::Foreground => doc.foreground,
        ColorTarget::Background => doc.background,
    };
    let mut rgb = [cur.r, cur.g, cur.b];
    if state.last_synced != rgb {
        state.last_synced = rgb;
        state.hex_buf = format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
    }

    ui.horizontal_top(|ui| {
        // Overlapping clickable FG / BG squares
        let (sw_rect, sw_resp) = ui.allocate_exact_size(vec2(32.0, 34.0), Sense::click());
        let bg_r = Rect::from_min_size(
            pos2(sw_rect.min.x + 11.0, sw_rect.min.y + 12.0),
            vec2(18.0, 18.0),
        );
        let fg_r = Rect::from_min_size(
            pos2(sw_rect.min.x + 2.0, sw_rect.min.y + 3.0),
            vec2(18.0, 18.0),
        );

        let bg_col = Color32::from_rgb(doc.background.r, doc.background.g, doc.background.b);
        let fg_col = Color32::from_rgb(doc.foreground.r, doc.foreground.g, doc.foreground.b);
        ui.painter().rect_filled(bg_r, 0.0, bg_col);
        ui.painter().rect_stroke(
            bg_r,
            0.0,
            Stroke::new(
                1.5,
                if state.target == ColorTarget::Background {
                    Color32::WHITE
                } else {
                    Color32::BLACK
                },
            ),
            egui::StrokeKind::Outside,
        );
        ui.painter().rect_filled(fg_r, 0.0, fg_col);
        ui.painter().rect_stroke(
            fg_r,
            0.0,
            Stroke::new(
                1.5,
                if state.target == ColorTarget::Foreground {
                    Color32::WHITE
                } else {
                    Color32::BLACK
                },
            ),
            egui::StrokeKind::Outside,
        );
        if sw_resp.clicked()
            && let Some(p) = sw_resp.interact_pointer_pos()
        {
            if fg_r.contains(p) {
                state.target = ColorTarget::Foreground;
            } else if bg_r.contains(p) {
                state.target = ColorTarget::Background;
            }
        }
        sw_resp.on_hover_text("Click FG or BG box to target color sliders");

        ui.vertical(|ui| match state.mode {
            ColorSliderMode::Rgb => {
                if let Some(v) = draw_gradient_bar(ui, "R", rgb[0] as f32, 255.0, |t| {
                    Color32::from_rgb((t * 255.0) as u8, rgb[1], rgb[2])
                }) {
                    rgb[0] = v.round() as u8;
                }
                if let Some(v) = draw_gradient_bar(ui, "G", rgb[1] as f32, 255.0, |t| {
                    Color32::from_rgb(rgb[0], (t * 255.0) as u8, rgb[2])
                }) {
                    rgb[1] = v.round() as u8;
                }
                if let Some(v) = draw_gradient_bar(ui, "B", rgb[2] as f32, 255.0, |t| {
                    Color32::from_rgb(rgb[0], rgb[1], (t * 255.0) as u8)
                }) {
                    rgb[2] = v.round() as u8;
                }
            }
            ColorSliderMode::Hsb => {
                let (mut h, mut s, mut b) = rgb_to_hsv(rgb[0], rgb[1], rgb[2]);
                let mut hsb_changed = false;
                if let Some(v) = draw_gradient_bar(ui, "H", h, 360.0, |t| {
                    let c = hsv_to_rgb(t * 360.0, 1.0, 1.0);
                    Color32::from_rgb(c[0], c[1], c[2])
                }) {
                    h = v;
                    hsb_changed = true;
                }
                if let Some(v) = draw_gradient_bar(ui, "S", s * 100.0, 100.0, |t| {
                    let c = hsv_to_rgb(h, t, b);
                    Color32::from_rgb(c[0], c[1], c[2])
                }) {
                    s = v / 100.0;
                    hsb_changed = true;
                }
                if let Some(v) = draw_gradient_bar(ui, "B", b * 100.0, 100.0, |t| {
                    let c = hsv_to_rgb(h, s, t);
                    Color32::from_rgb(c[0], c[1], c[2])
                }) {
                    b = v / 100.0;
                    hsb_changed = true;
                }
                if hsb_changed {
                    rgb = hsv_to_rgb(h, s, b);
                }
            }
        });
    });

    ui.horizontal(|ui| {
        ui.selectable_value(&mut state.mode, ColorSliderMode::Rgb, "RGB");
        ui.selectable_value(&mut state.mode, ColorSliderMode::Hsb, "HSB");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let te = ui.add(egui::TextEdit::singleline(&mut state.hex_buf).desired_width(78.0));
            ui.label(egui::RichText::new("#").small().color(pal.text_muted));
            if te.changed() {
                let clean: String = state
                    .hex_buf
                    .chars()
                    .filter(|c| c.is_ascii_hexdigit())
                    .take(6)
                    .collect();
                if clean.len() == 6
                    && let (Ok(r), Ok(g), Ok(b)) = (
                        u8::from_str_radix(&clean[0..2], 16),
                        u8::from_str_radix(&clean[2..4], 16),
                        u8::from_str_radix(&clean[4..6], 16),
                    )
                {
                    rgb = [r, g, b];
                }
            }
        });
    });

    // Full-width rainbow spectrum bar (left 90% = hue x shade, right 10% = pure White / Black)
    let avail_w = ui.available_width().max(80.0);
    let (spec_r, spec_resp) = ui.allocate_exact_size(vec2(avail_w, 20.0), Sense::click_and_drag());
    if ui.is_rect_visible(spec_r) {
        let hue_w = spec_r.width() * 0.90;
        let cols = 36_usize;
        let rows = 3_usize;
        for row in 0..rows {
            let y0 = spec_r.min.y + (row as f32 / rows as f32) * spec_r.height();
            let y1 = spec_r.min.y + ((row + 1) as f32 / rows as f32) * spec_r.height();
            let (s, v) = match row {
                0 => (0.55, 1.0),
                1 => (1.0, 1.0),
                _ => (1.0, 0.55),
            };
            for col in 0..cols {
                let x0 = spec_r.min.x + (col as f32 / cols as f32) * hue_w;
                let x1 = spec_r.min.x + ((col + 1) as f32 / cols as f32) * hue_w;
                let h = ((col as f32 + 0.5) / cols as f32) * 360.0;
                let c = hsv_to_rgb(h, s, v);
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)),
                    0.0,
                    Color32::from_rgb(c[0], c[1], c[2]),
                );
            }
        }
        let bw_x0 = spec_r.min.x + hue_w;
        let mid_y = spec_r.center().y;
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(bw_x0, spec_r.min.y), pos2(spec_r.max.x, mid_y)),
            0.0,
            Color32::WHITE,
        );
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(bw_x0, mid_y), spec_r.max),
            0.0,
            Color32::BLACK,
        );
        ui.painter().rect_stroke(
            spec_r,
            0.0,
            Stroke::new(1.0, pal.border),
            egui::StrokeKind::Inside,
        );
    }

    if (spec_resp.clicked() || spec_resp.dragged())
        && let Some(p) = spec_resp.interact_pointer_pos()
    {
        let u = ((p.x - spec_r.min.x) / spec_r.width()).clamp(0.0, 1.0);
        let v_frac = ((p.y - spec_r.min.y) / spec_r.height()).clamp(0.0, 1.0);
        rgb = if u >= 0.90 {
            if v_frac < 0.5 {
                [255, 255, 255]
            } else {
                [0, 0, 0]
            }
        } else {
            let hue = (u / 0.90) * 360.0;
            if v_frac < 0.5 {
                let s = (0.35 + v_frac * 1.3).clamp(0.0, 1.0);
                hsv_to_rgb(hue, s, 1.0)
            } else {
                let val = (1.0 - (v_frac - 0.5) * 1.3).clamp(0.15, 1.0);
                hsv_to_rgb(hue, 1.0, val)
            }
        };
    }

    let final_col = ColorRgba8::from_rgba(rgb[0], rgb[1], rgb[2], 255);
    // Keep the last color the picker moved to; the release frame already matches `cur`, so the
    // pending value is what gets recorded when the pointer comes up.
    if final_col != cur {
        state.pending_recent = Some(final_col);
    }
    match state.target {
        ColorTarget::Foreground => doc.foreground = final_col,
        ColorTarget::Background => doc.background = final_col,
    }
    if ui.input(|i| i.pointer.any_released())
        && let Some(color) = state.pending_recent.take()
    {
        remember_recent_color(recent_colors, color);
    }
}

pub fn show_swatches_tab(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    state: &mut ColorPanelState,
    recent_colors: &mut Vec<ColorRgba8>,
) {
    let pal = current_palette(ui.ctx());
    let cols = 12_usize;
    let swatch_sz = vec2(15.0, 14.0);
    let alt = ui.input(|i| i.modifiers.alt);
    let active_rgb = match state.target {
        ColorTarget::Foreground => [doc.foreground.r, doc.foreground.g, doc.foreground.b],
        ColorTarget::Background => [doc.background.r, doc.background.g, doc.background.b],
    };

    if !recent_colors.is_empty() {
        ui.label(egui::RichText::new("Recent").small().color(pal.text_muted));
        let mut picked_recent = None;
        egui::Grid::new("recent_swatch_grid")
            .spacing([2.0, 2.0])
            .min_col_width(swatch_sz.x)
            .show(ui, |ui| {
                for (index, c) in recent_colors.iter().enumerate() {
                    let c = *c;
                    let (r, resp) = ui.allocate_exact_size(swatch_sz, Sense::click());
                    ui.painter().rect_filled(
                        r,
                        CornerRadius::ZERO,
                        Color32::from_rgb(c.r, c.g, c.b),
                    );
                    ui.painter().rect_stroke(
                        r,
                        0.0,
                        Stroke::new(1.0, Color32::from_rgb(35, 35, 35)),
                        egui::StrokeKind::Inside,
                    );
                    let hovered = resp.on_hover_text(format!(
                        "#{:02X}{:02X}{:02X} (Click: FG, Right-Click: BG)",
                        c.r, c.g, c.b
                    ));
                    if hovered.secondary_clicked() || (alt && hovered.clicked()) {
                        picked_recent = Some((c, true));
                    } else if hovered.clicked() {
                        picked_recent = Some((c, false));
                    }
                    if (index + 1) % cols == 0 {
                        ui.end_row();
                    }
                }
            });
        if let Some((picked, to_background)) = picked_recent {
            if to_background {
                doc.background = picked;
            } else {
                match state.target {
                    ColorTarget::Foreground => doc.foreground = picked,
                    ColorTarget::Background => doc.background = picked,
                }
            }
            remember_recent_color(recent_colors, picked);
        }
        ui.add_space(2.0);
    }

    egui::Frame::NONE
        .fill(pal.well_bg)
        .stroke(Stroke::new(1.0, pal.border))
        .inner_margin(4.0)
        .show(ui, |ui| {
            egui::Grid::new("swatch_grid")
                .spacing([2.0, 2.0])
                .min_col_width(swatch_sz.x)
                .show(ui, |ui| {
                    for (idx, &c) in DEFAULT_SWATCHES.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(swatch_sz, Sense::click());
                        let col = Color32::from_rgb(c[0], c[1], c[2]);
                        ui.painter().rect_filled(r, CornerRadius::ZERO, col);
                        let is_cur = active_rgb == c;
                        ui.painter().rect_stroke(
                            r,
                            0.0,
                            Stroke::new(
                                1.0,
                                if is_cur {
                                    Color32::WHITE
                                } else {
                                    Color32::from_rgb(35, 35, 35)
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        let hovered = resp.on_hover_text(format!(
                            "#{:02X}{:02X}{:02X} (Click: Active, Right-Click: BG)",
                            c[0], c[1], c[2]
                        ));
                        let picked = ColorRgba8::from_rgba(c[0], c[1], c[2], 255);
                        if hovered.secondary_clicked() || (alt && hovered.clicked()) {
                            doc.background = picked;
                            remember_recent_color(recent_colors, picked);
                        } else if hovered.clicked() {
                            match state.target {
                                ColorTarget::Foreground => doc.foreground = picked,
                                ColorTarget::Background => doc.background = picked,
                            }
                            remember_recent_color(recent_colors, picked);
                        }
                        if (idx + 1) % cols == 0 {
                            ui.end_row();
                        }
                    }
                });
        });
    ui.add_space(2.0);
    ui.label(
        egui::RichText::new(format!(
            "FG #{:02X}{:02X}{:02X} • BG #{:02X}{:02X}{:02X}",
            doc.foreground.r,
            doc.foreground.g,
            doc.foreground.b,
            doc.background.r,
            doc.background.g,
            doc.background.b
        ))
        .small()
        .color(pal.text),
    );
}
