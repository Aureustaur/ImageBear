//! Crisp vector icons for all 19 tools, UI toolbar glyphs, and live brush previews.

use editor_core::{BrushSettings, BrushTipShape, FillToolMode, ToolId};
use egui::{
    Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, Vec2, pos2, vec2,
};

use crate::theme::current_palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiIcon {
    EyeOpen,
    EyeClosed,
    LockAlpha,
    Folder,
    FolderOpen,
    LayerRaster,
    LayerVector,
    LayerText,
    LayerAdjustment,
    LayerFilter,
    LayerSmartObject,
    AddLayer,
    AddGroup,
    AddMask,
    Duplicate,
    Trash,
    ArrowUp,
    ArrowDown,
    Fx,
    ClippingMask,
    SwapColors,
    ResetColors,
    FlipH,
    FlipV,
    RotateCW,
    RotateCCW,
    Check,
    Cancel,
    AdjBrightness,
    AdjLevels,
    AdjCurves,
    AdjExposure,
    AdjVibrance,
    AdjHueSat,
    AdjColorBal,
    AdjBlackWhite,
    AdjInvert,
    AdjPosterize,
    AdjThreshold,
    HistoryIcon,
    NavigatorIcon,
    ChannelsIcon,
    PathsIcon,
    ColorIcon,
    StylesIcon,
}

#[inline]
fn pt(rect: Rect, u: f32, v: f32) -> Pos2 {
    pos2(
        rect.min.x + rect.width() * u,
        rect.min.y + rect.height() * v,
    )
}

/// Renders a crisp miniature live brush dab preview inside `rect`.
pub fn draw_brush_preview(
    painter: &egui::Painter,
    rect: Rect,
    settings: BrushSettings,
    color: Color32,
) {
    let r_box = rect.width().min(rect.height()) * 0.38;
    let center = rect.center();
    let rad = r_box.clamp(2.0, rect.width().min(rect.height()) * 0.42);
    let roundness = settings.roundness.clamp(0.15, 1.0);
    let angle = settings.angle_deg.to_radians();
    let (sa, ca) = angle.sin_cos();

    let soft = 1.0 - settings.hardness.clamp(0.0, 1.0);
    let rings = if soft > 0.15 && settings.tip_shape == BrushTipShape::Round {
        3
    } else {
        1
    };

    match settings.tip_shape {
        BrushTipShape::Square => {
            let hw = rad * 0.85;
            let hh = hw * roundness;
            let corners = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
            let poly: Vec<Pos2> = corners
                .into_iter()
                .map(|(x, y)| pos2(center.x + x * ca - y * sa, center.y + x * sa + y * ca))
                .collect();
            painter.add(Shape::convex_polygon(poly, color, Stroke::NONE));
        }
        BrushTipShape::Spatter => {
            let offsets = [
                (-0.45, -0.25, 0.28),
                (0.30, -0.45, 0.24),
                (0.05, 0.05, 0.34),
                (-0.30, 0.45, 0.22),
                (0.50, 0.32, 0.26),
            ];
            for (ox, oy, sr) in offsets {
                painter.circle_filled(
                    pos2(center.x + ox * rad, center.y + oy * rad),
                    (rad * sr).max(1.2),
                    color,
                );
            }
        }
        BrushTipShape::Chalk | BrushTipShape::Charcoal => {
            let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 190);
            painter.circle_filled(center, rad * 0.82, fill);
            let specks = [(-0.4, -0.3), (0.35, -0.2), (-0.15, 0.4), (0.4, 0.35)];
            for (sx, sy) in specks {
                painter.circle_filled(
                    pos2(center.x + sx * rad, center.y + sy * rad),
                    (rad * 0.2).max(1.0),
                    Color32::from_rgba_unmultiplied(20, 20, 20, 140),
                );
            }
        }
        BrushTipShape::WetEdge => {
            let inner = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 110);
            painter.circle_filled(center, rad, inner);
            painter.circle_stroke(center, rad * 0.88, Stroke::new(1.5, color));
        }
        BrushTipShape::Bristle => {
            let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 200);
            for strand in 0..5 {
                let offset = (strand as f32 - 2.0) / 2.6;
                let y = center.y + offset * rad;
                painter.line_segment(
                    [
                        pos2(center.x - rad * 0.86, y - rad * 0.14),
                        pos2(center.x + rad * 0.86, y + rad * 0.14),
                    ],
                    Stroke::new((rad * 0.14).max(1.0), fill),
                );
            }
        }
        BrushTipShape::Halftone => {
            for row in 0..3 {
                for col in 0..3 {
                    let x = center.x + (col as f32 - 1.0) * rad * 0.55;
                    let y = center.y + (row as f32 - 1.0) * rad * 0.55;
                    if (pos2(x, y) - center).length() <= rad {
                        painter.circle_filled(pos2(x, y), (rad * 0.18).max(1.0), color);
                    }
                }
            }
        }
        BrushTipShape::Round => {
            for ring in (0..rings).rev() {
                let frac = (ring + 1) as f32 / rings as f32;
                let rr = rad * (1.0 - (rings - 1 - ring) as f32 * 0.22);
                let alpha = if rings == 1 {
                    245
                } else {
                    (230.0 * (1.0 - frac * 0.55 * soft)) as u8
                };
                let c = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha);
                if (roundness - 1.0).abs() < 0.05 {
                    painter.circle_filled(center, rr, c);
                } else {
                    let steps = 16;
                    let pts: Vec<Pos2> = (0..steps)
                        .map(|i| {
                            let th = (i as f32 / steps as f32) * std::f32::consts::TAU;
                            let lx = th.cos() * rr;
                            let ly = th.sin() * rr * roundness;
                            pos2(center.x + lx * ca - ly * sa, center.y + lx * sa + ly * ca)
                        })
                        .collect();
                    painter.add(Shape::convex_polygon(pts, c, Stroke::NONE));
                }
            }
        }
    }
}

/// Draws a crisp vector icon for any tool, including the Pencil and Background Eraser sub-tools.
pub fn draw_tool_icon(
    painter: &egui::Painter,
    rect: Rect,
    tool: ToolId,
    color: Color32,
    fill_mode: FillToolMode,
) {
    let r = rect.shrink(rect.width().min(rect.height()) * 0.16);
    let s = Stroke::new(1.35, color);
    let thin = Stroke::new(1.0, color);

    match tool {
        ToolId::Move => {
            // Arrow pointer + 4-way small cross
            let arrow = vec![
                pt(r, 0.20, 0.10),
                pt(r, 0.20, 0.78),
                pt(r, 0.38, 0.62),
                pt(r, 0.66, 0.54),
            ];
            painter.add(Shape::convex_polygon(arrow, color, Stroke::NONE));
            let c = pt(r, 0.72, 0.72);
            let arm = r.width() * 0.20;
            painter.line_segment([pos2(c.x - arm, c.y), pos2(c.x + arm, c.y)], s);
            painter.line_segment([pos2(c.x, c.y - arm), pos2(c.x, c.y + arm)], s);
        }
        ToolId::Marquee => {
            let x0 = r.min.x + r.width() * 0.12;
            let y0 = r.min.y + r.height() * 0.18;
            let x1 = r.max.x - r.width() * 0.12;
            let y1 = r.max.y - r.height() * 0.18;
            for i in 0..3 {
                let f0 = i as f32 / 3.0;
                let f1 = f0 + 0.18;
                painter.line_segment(
                    [pos2(x0 + (x1 - x0) * f0, y0), pos2(x0 + (x1 - x0) * f1, y0)],
                    s,
                );
                painter.line_segment(
                    [pos2(x0 + (x1 - x0) * f0, y1), pos2(x0 + (x1 - x0) * f1, y1)],
                    s,
                );
                painter.line_segment(
                    [pos2(x0, y0 + (y1 - y0) * f0), pos2(x0, y0 + (y1 - y0) * f1)],
                    s,
                );
                painter.line_segment(
                    [pos2(x1, y0 + (y1 - y0) * f0), pos2(x1, y0 + (y1 - y0) * f1)],
                    s,
                );
            }
        }
        ToolId::Lasso => {
            let pts = [
                pt(r, 0.35, 0.68),
                pt(r, 0.16, 0.48),
                pt(r, 0.26, 0.22),
                pt(r, 0.62, 0.16),
                pt(r, 0.86, 0.36),
                pt(r, 0.74, 0.64),
                pt(r, 0.35, 0.68),
            ];
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], s);
            }
            painter.line_segment([pt(r, 0.35, 0.68), pt(r, 0.20, 0.90)], s);
        }
        ToolId::MagicWand => {
            painter.line_segment(
                [pt(r, 0.20, 0.82), pt(r, 0.68, 0.34)],
                Stroke::new(2.0, color),
            );
            let sp = pt(r, 0.70, 0.28);
            let d = r.width() * 0.20;
            painter.line_segment([pos2(sp.x - d, sp.y), pos2(sp.x + d, sp.y)], thin);
            painter.line_segment([pos2(sp.x, sp.y - d), pos2(sp.x, sp.y + d)], thin);
            painter.circle_filled(sp, 1.8, color);
        }
        ToolId::Crop => {
            painter.line_segment([pt(r, 0.25, 0.10), pt(r, 0.25, 0.75)], s);
            painter.line_segment([pt(r, 0.25, 0.75), pt(r, 0.90, 0.75)], s);
            painter.line_segment([pt(r, 0.10, 0.28), pt(r, 0.72, 0.28)], s);
            painter.line_segment([pt(r, 0.72, 0.28), pt(r, 0.72, 0.90)], s);
        }
        ToolId::Eyedropper => {
            painter.line_segment(
                [pt(r, 0.18, 0.82), pt(r, 0.62, 0.38)],
                Stroke::new(2.0, color),
            );
            painter.line_segment([pt(r, 0.50, 0.26), pt(r, 0.74, 0.50)], s);
            painter.circle_filled(pt(r, 0.75, 0.25), r.width() * 0.16, color);
        }
        ToolId::SpotHealing => {
            let p = vec![
                pt(r, 0.15, 0.65),
                pt(r, 0.65, 0.15),
                pt(r, 0.85, 0.35),
                pt(r, 0.35, 0.85),
            ];
            painter.add(Shape::convex_polygon(p, Color32::TRANSPARENT, s));
            painter.circle_filled(pt(r, 0.50, 0.50), 1.6, color);
        }
        ToolId::Brush => {
            painter.line_segment(
                [pt(r, 0.44, 0.56), pt(r, 0.84, 0.16)],
                Stroke::new(2.4, color),
            );
            let tip = vec![
                pt(r, 0.44, 0.56),
                pt(r, 0.22, 0.66),
                pt(r, 0.14, 0.86),
                pt(r, 0.34, 0.78),
            ];
            painter.add(Shape::convex_polygon(tip, color, Stroke::NONE));
        }
        ToolId::CloneStamp => {
            painter.line_segment(
                [pt(r, 0.20, 0.80), pt(r, 0.80, 0.80)],
                Stroke::new(2.0, color),
            );
            painter.line_segment([pt(r, 0.28, 0.66), pt(r, 0.72, 0.66)], s);
            painter.line_segment(
                [pt(r, 0.50, 0.66), pt(r, 0.50, 0.34)],
                Stroke::new(2.0, color),
            );
            painter.circle_filled(pt(r, 0.50, 0.24), r.width() * 0.17, color);
        }
        ToolId::Eraser => {
            let top = vec![
                pt(r, 0.44, 0.22),
                pt(r, 0.84, 0.22),
                pt(r, 0.56, 0.66),
                pt(r, 0.16, 0.66),
            ];
            painter.add(Shape::convex_polygon(top, color, Stroke::NONE));
            let bot = vec![
                pt(r, 0.16, 0.66),
                pt(r, 0.56, 0.66),
                pt(r, 0.46, 0.82),
                pt(r, 0.14, 0.82),
            ];
            painter.add(Shape::convex_polygon(bot, Color32::TRANSPARENT, s));
        }
        ToolId::Pencil => {
            painter.line_segment(
                [pt(r, 0.30, 0.70), pt(r, 0.78, 0.22)],
                Stroke::new(3.0, color),
            );
            let tip = vec![pt(r, 0.30, 0.70), pt(r, 0.16, 0.84), pt(r, 0.38, 0.82)];
            painter.add(Shape::convex_polygon(tip, color, Stroke::NONE));
            painter.line_segment([pt(r, 0.64, 0.36), pt(r, 0.76, 0.48)], thin);
        }
        ToolId::BackgroundEraser => {
            let top = vec![
                pt(r, 0.44, 0.22),
                pt(r, 0.84, 0.22),
                pt(r, 0.56, 0.66),
                pt(r, 0.16, 0.66),
            ];
            painter.add(Shape::convex_polygon(top, color, Stroke::NONE));
            let bot = vec![
                pt(r, 0.16, 0.66),
                pt(r, 0.56, 0.66),
                pt(r, 0.46, 0.82),
                pt(r, 0.14, 0.82),
            ];
            painter.add(Shape::convex_polygon(bot, Color32::TRANSPARENT, s));
            for (x, y) in [(0.62, 0.62), (0.74, 0.62), (0.68, 0.74)] {
                painter.rect_filled(
                    Rect::from_min_size(pt(r, x, y), vec2(r.width() * 0.10, r.width() * 0.10)),
                    0.0,
                    color,
                );
            }
        }
        ToolId::Gradient => match fill_mode {
            FillToolMode::Gradient => {
                let box_r = Rect::from_min_max(pt(r, 0.14, 0.20), pt(r, 0.86, 0.80));
                let left_r = Rect::from_min_max(box_r.min, pos2(box_r.center().x, box_r.max.y));
                painter.rect_filled(left_r, 0.0, color);
                let mid_r = Rect::from_min_max(
                    pos2(box_r.center().x, box_r.min.y),
                    pos2(box_r.center().x + box_r.width() * 0.22, box_r.max.y),
                );
                painter.rect_filled(
                    mid_r,
                    0.0,
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120),
                );
                painter.rect_stroke(box_r, 0.0, s, egui::StrokeKind::Inside);
            }
            FillToolMode::PaintBucket => {
                let body = vec![
                    pt(r, 0.22, 0.42),
                    pt(r, 0.74, 0.42),
                    pt(r, 0.67, 0.86),
                    pt(r, 0.31, 0.86),
                ];
                painter.add(Shape::convex_polygon(
                    body,
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 60),
                    s,
                ));
                painter.line_segment([pt(r, 0.17, 0.42), pt(r, 0.79, 0.42)], s);
                let handle: Vec<Pos2> = (0..=8)
                    .map(|i| {
                        let t = i as f32 / 8.0;
                        pt(
                            r,
                            0.28 + 0.40 * t,
                            0.42 - (std::f32::consts::PI * t).sin() * 0.20,
                        )
                    })
                    .collect();
                painter.add(Shape::line(handle, thin));
                let drip = vec![pt(r, 0.83, 0.54), pt(r, 0.91, 0.72), pt(r, 0.75, 0.72)];
                painter.add(Shape::convex_polygon(drip, color, Stroke::NONE));
            }
            FillToolMode::SmartFill => {
                // Enclosed boundary box with filled interior + smart spark.
                let frame = Rect::from_min_max(pt(r, 0.18, 0.22), pt(r, 0.82, 0.82));
                painter.rect_filled(
                    frame.shrink(2.5),
                    1.0,
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 90),
                );
                painter.rect_stroke(frame, 1.5, s, egui::StrokeKind::Inside);
                painter.line_segment([pt(r, 0.76, 0.14), pt(r, 0.76, 0.34)], thin);
                painter.line_segment([pt(r, 0.66, 0.24), pt(r, 0.86, 0.24)], thin);
            }
            FillToolMode::Rect => {
                // A dragged box that comes out solid: corners in, colour inside.
                let box_r = Rect::from_min_max(pt(r, 0.20, 0.28), pt(r, 0.80, 0.72));
                painter.rect_filled(box_r, 1.0, color);
                painter.rect_stroke(box_r, 1.0, thin, egui::StrokeKind::Outside);
            }
        },
        ToolId::BlurSharpen => {
            let drop = vec![
                pt(r, 0.50, 0.14),
                pt(r, 0.78, 0.60),
                pt(r, 0.66, 0.84),
                pt(r, 0.34, 0.84),
                pt(r, 0.22, 0.60),
            ];
            painter.add(Shape::convex_polygon(drop, color, Stroke::NONE));
        }
        ToolId::DodgeBurn => {
            painter.circle_filled(pt(r, 0.64, 0.36), r.width() * 0.22, color);
            painter.line_segment(
                [pt(r, 0.48, 0.52), pt(r, 0.18, 0.82)],
                Stroke::new(2.0, color),
            );
        }
        ToolId::Pen => {
            let nib = vec![
                pt(r, 0.50, 0.12),
                pt(r, 0.76, 0.58),
                pt(r, 0.62, 0.84),
                pt(r, 0.38, 0.84),
                pt(r, 0.24, 0.58),
            ];
            painter.add(Shape::convex_polygon(nib, Color32::TRANSPARENT, s));
            painter.line_segment([pt(r, 0.50, 0.14), pt(r, 0.50, 0.52)], thin);
            painter.circle_filled(pt(r, 0.50, 0.54), 1.8, color);
        }
        ToolId::Type => {
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "T",
                FontId::proportional((r.height() * 0.92).max(11.0)),
                color,
            );
        }
        ToolId::PathSelection => {
            let arrow = vec![
                pt(r, 0.28, 0.14),
                pt(r, 0.74, 0.54),
                pt(r, 0.50, 0.58),
                pt(r, 0.28, 0.82),
            ];
            painter.add(Shape::convex_polygon(arrow, Color32::TRANSPARENT, s));
        }
        ToolId::VectorShape => {
            let sq = Rect::from_min_max(pt(r, 0.14, 0.18), pt(r, 0.64, 0.68));
            painter.rect_filled(sq, 1.0, color);
            painter.circle_stroke(pt(r, 0.64, 0.66), r.width() * 0.22, s);
        }
        ToolId::Hand => {
            let palm = Rect::from_min_max(pt(r, 0.26, 0.44), pt(r, 0.74, 0.82));
            painter.rect_filled(palm, CornerRadius::same(2), color);
            for fx in [0.30, 0.43, 0.56, 0.69] {
                painter.line_segment([pt(r, fx, 0.16), pt(r, fx, 0.46)], Stroke::new(1.5, color));
            }
            painter.line_segment(
                [pt(r, 0.14, 0.52), pt(r, 0.28, 0.66)],
                Stroke::new(1.5, color),
            );
        }
        ToolId::Zoom => {
            painter.circle_stroke(pt(r, 0.42, 0.42), r.width() * 0.26, s);
            painter.line_segment(
                [pt(r, 0.60, 0.60), pt(r, 0.86, 0.86)],
                Stroke::new(2.2, color),
            );
        }
    }
}

/// Draws a crisp vector UI icon inside `rect`.
pub fn draw_ui_icon(painter: &egui::Painter, rect: Rect, icon: UiIcon, color: Color32) {
    let r = rect.shrink(rect.width().min(rect.height()) * 0.14);
    let s = Stroke::new(1.3, color);
    match icon {
        UiIcon::EyeOpen => {
            painter.circle_stroke(r.center(), r.height() * 0.34, s);
            painter.circle_filled(r.center(), r.height() * 0.16, color);
            painter.line_segment(
                [pt(r, 0.08, 0.50), pt(r, 0.92, 0.50)],
                Stroke::new(0.8, color),
            );
        }
        UiIcon::EyeClosed => {
            painter.line_segment([pt(r, 0.14, 0.56), pt(r, 0.86, 0.56)], s);
        }
        UiIcon::LockAlpha => {
            let body = Rect::from_min_max(pt(r, 0.22, 0.45), pt(r, 0.78, 0.88));
            painter.rect_filled(body, 1.0, color);
            painter.circle_stroke(pt(r, 0.50, 0.36), r.width() * 0.18, s);
        }
        UiIcon::Folder => {
            let body = Rect::from_min_max(pt(r, 0.12, 0.30), pt(r, 0.88, 0.82));
            let tab = Rect::from_min_max(pt(r, 0.12, 0.20), pt(r, 0.46, 0.34));
            painter.rect_filled(tab, 1.0, color);
            painter.rect_stroke(body, 1.0, s, egui::StrokeKind::Inside);
        }
        UiIcon::FolderOpen => {
            let body = Rect::from_min_max(pt(r, 0.12, 0.34), pt(r, 0.88, 0.82));
            let tab = Rect::from_min_max(pt(r, 0.12, 0.20), pt(r, 0.46, 0.34));
            painter.rect_filled(tab, 1.0, color);
            painter.rect_filled(body, 1.0, color);
        }
        UiIcon::LayerRaster => {
            let box_r = Rect::from_min_max(pt(r, 0.14, 0.18), pt(r, 0.86, 0.82));
            painter.rect_stroke(box_r, 1.0, s, egui::StrokeKind::Inside);
            painter.line_segment([pt(r, 0.20, 0.74), pt(r, 0.44, 0.44)], s);
            painter.line_segment([pt(r, 0.44, 0.44), pt(r, 0.62, 0.64)], s);
            painter.line_segment([pt(r, 0.62, 0.64), pt(r, 0.80, 0.48)], s);
        }
        UiIcon::LayerVector => {
            let sq = Rect::from_min_max(pt(r, 0.18, 0.20), pt(r, 0.82, 0.80));
            painter.rect_stroke(sq, 1.0, s, egui::StrokeKind::Inside);
            for p in [
                sq.min,
                pos2(sq.max.x, sq.min.y),
                sq.max,
                pos2(sq.min.x, sq.max.y),
            ] {
                painter.rect_filled(Rect::from_center_size(p, vec2(3.0, 3.0)), 0.0, color);
            }
        }
        UiIcon::LayerText => {
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "T",
                FontId::proportional((r.height() * 0.92).max(10.0)),
                color,
            );
        }
        UiIcon::LayerAdjustment => {
            // Half-filled circle: the conventional adjustment-layer badge.
            let center = r.center();
            let rad = r.width().min(r.height()) * 0.33;
            let mut half = vec![center];
            for i in 0..=12 {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 12.0;
                half.push(center + vec2(rad * a.cos(), rad * a.sin()));
            }
            painter.add(Shape::convex_polygon(half, color, Stroke::NONE));
            painter.circle_stroke(center, rad, s);
        }
        UiIcon::LayerFilter => {
            for (u, knob) in [(0.26, 0.34), (0.50, 0.66), (0.74, 0.44)] {
                painter.line_segment([pt(r, 0.16, u), pt(r, 0.84, u)], Stroke::new(1.2, color));
                painter.circle_filled(pt(r, knob, u), 2.0, color);
            }
        }
        UiIcon::LayerSmartObject => {
            // Page with a folded corner plus a link badge: a container whose contents stay live.
            let page = Rect::from_min_max(pt(r, 0.18, 0.14), pt(r, 0.82, 0.86));
            painter.rect_stroke(page, 1.0, s, egui::StrokeKind::Inside);
            painter.line_segment([pt(r, 0.58, 0.14), pt(r, 0.82, 0.38)], s);
            painter.line_segment([pt(r, 0.58, 0.14), pt(r, 0.58, 0.38)], s);
            painter.line_segment([pt(r, 0.58, 0.38), pt(r, 0.82, 0.38)], s);
            let link = Rect::from_min_max(pt(r, 0.48, 0.52), pt(r, 0.86, 0.84));
            painter.rect_stroke(link, 3.0, Stroke::new(1.4, color), egui::StrokeKind::Inside);
        }
        UiIcon::AddLayer => {
            let page = Rect::from_min_max(pt(r, 0.20, 0.16), pt(r, 0.80, 0.84));
            painter.rect_stroke(page, 1.0, s, egui::StrokeKind::Inside);
            let c = page.center();
            painter.line_segment([pos2(c.x - 3.5, c.y), pos2(c.x + 3.5, c.y)], s);
            painter.line_segment([pos2(c.x, c.y - 3.5), pos2(c.x, c.y + 3.5)], s);
        }
        UiIcon::AddGroup => {
            let body = Rect::from_min_max(pt(r, 0.12, 0.30), pt(r, 0.88, 0.82));
            let tab = Rect::from_min_max(pt(r, 0.12, 0.20), pt(r, 0.46, 0.34));
            painter.rect_filled(tab, 1.0, color);
            painter.rect_stroke(body, 1.0, s, egui::StrokeKind::Inside);
            let c = body.center();
            painter.line_segment([pos2(c.x - 3.0, c.y), pos2(c.x + 3.0, c.y)], s);
            painter.line_segment([pos2(c.x, c.y - 3.0), pos2(c.x, c.y + 3.0)], s);
        }
        UiIcon::AddMask => {
            let outer = Rect::from_min_max(pt(r, 0.14, 0.20), pt(r, 0.86, 0.80));
            painter.rect_filled(outer, 1.0, color);
            painter.circle_filled(
                outer.center(),
                outer.height() * 0.28,
                Color32::from_rgb(40, 40, 40),
            );
        }
        UiIcon::Duplicate => {
            let back = Rect::from_min_max(pt(r, 0.14, 0.14), pt(r, 0.66, 0.66));
            let front = Rect::from_min_max(pt(r, 0.34, 0.34), pt(r, 0.86, 0.86));
            painter.rect_stroke(back, 1.0, s, egui::StrokeKind::Inside);
            painter.rect_filled(front, 1.0, color);
        }
        UiIcon::Trash => {
            painter.line_segment([pt(r, 0.18, 0.26), pt(r, 0.82, 0.26)], s);
            painter.line_segment([pt(r, 0.38, 0.16), pt(r, 0.62, 0.16)], s);
            let bin = Rect::from_min_max(pt(r, 0.26, 0.32), pt(r, 0.74, 0.86));
            painter.rect_stroke(bin, 1.0, s, egui::StrokeKind::Inside);
            painter.line_segment([pt(r, 0.42, 0.44), pt(r, 0.42, 0.74)], s);
            painter.line_segment([pt(r, 0.58, 0.44), pt(r, 0.58, 0.74)], s);
        }
        UiIcon::ArrowUp => {
            painter.line_segment([pt(r, 0.50, 0.84), pt(r, 0.50, 0.20)], s);
            painter.line_segment([pt(r, 0.24, 0.46), pt(r, 0.50, 0.20)], s);
            painter.line_segment([pt(r, 0.76, 0.46), pt(r, 0.50, 0.20)], s);
        }
        UiIcon::ArrowDown => {
            painter.line_segment([pt(r, 0.50, 0.16), pt(r, 0.50, 0.80)], s);
            painter.line_segment([pt(r, 0.24, 0.54), pt(r, 0.50, 0.80)], s);
            painter.line_segment([pt(r, 0.76, 0.54), pt(r, 0.50, 0.80)], s);
        }
        UiIcon::Fx => {
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "fx",
                FontId::proportional((r.height() * 0.82).max(10.0)),
                color,
            );
        }
        UiIcon::ClippingMask => {
            painter.line_segment([pt(r, 0.22, 0.18), pt(r, 0.22, 0.64)], s);
            painter.line_segment([pt(r, 0.22, 0.64), pt(r, 0.80, 0.64)], s);
            painter.line_segment([pt(r, 0.58, 0.46), pt(r, 0.80, 0.64)], s);
            painter.line_segment([pt(r, 0.58, 0.82), pt(r, 0.80, 0.64)], s);
        }
        UiIcon::SwapColors => {
            painter.line_segment([pt(r, 0.20, 0.30), pt(r, 0.76, 0.30)], s);
            painter.line_segment([pt(r, 0.58, 0.14), pt(r, 0.76, 0.30)], s);
            painter.line_segment([pt(r, 0.24, 0.70), pt(r, 0.80, 0.70)], s);
            painter.line_segment([pt(r, 0.42, 0.86), pt(r, 0.24, 0.70)], s);
        }
        UiIcon::ResetColors => {
            let b = Rect::from_min_max(pt(r, 0.38, 0.38), pt(r, 0.86, 0.86));
            let f = Rect::from_min_max(pt(r, 0.14, 0.14), pt(r, 0.62, 0.62));
            painter.rect_filled(b, 0.0, Color32::WHITE);
            painter.rect_stroke(
                b,
                0.0,
                Stroke::new(1.0, Color32::BLACK),
                egui::StrokeKind::Inside,
            );
            painter.rect_filled(f, 0.0, Color32::BLACK);
            painter.rect_stroke(
                f,
                0.0,
                Stroke::new(1.0, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }
        UiIcon::FlipH => {
            painter.line_segment(
                [pt(r, 0.50, 0.14), pt(r, 0.50, 0.86)],
                Stroke::new(1.0, color),
            );
            let l = vec![pt(r, 0.14, 0.50), pt(r, 0.40, 0.24), pt(r, 0.40, 0.76)];
            let rr = vec![pt(r, 0.86, 0.50), pt(r, 0.60, 0.24), pt(r, 0.60, 0.76)];
            painter.add(Shape::convex_polygon(l, color, Stroke::NONE));
            painter.add(Shape::convex_polygon(rr, Color32::TRANSPARENT, s));
        }
        UiIcon::FlipV => {
            painter.line_segment(
                [pt(r, 0.14, 0.50), pt(r, 0.86, 0.50)],
                Stroke::new(1.0, color),
            );
            let t = vec![pt(r, 0.50, 0.14), pt(r, 0.24, 0.40), pt(r, 0.76, 0.40)];
            let b = vec![pt(r, 0.50, 0.86), pt(r, 0.24, 0.60), pt(r, 0.76, 0.60)];
            painter.add(Shape::convex_polygon(t, color, Stroke::NONE));
            painter.add(Shape::convex_polygon(b, Color32::TRANSPARENT, s));
        }
        UiIcon::RotateCW => {
            painter.circle_stroke(r.center(), r.width() * 0.28, s);
            painter.line_segment([pt(r, 0.70, 0.22), pt(r, 0.86, 0.42)], s);
            painter.line_segment([pt(r, 0.58, 0.42), pt(r, 0.86, 0.42)], s);
        }
        UiIcon::RotateCCW => {
            painter.circle_stroke(r.center(), r.width() * 0.28, s);
            painter.line_segment([pt(r, 0.30, 0.22), pt(r, 0.14, 0.42)], s);
            painter.line_segment([pt(r, 0.42, 0.42), pt(r, 0.14, 0.42)], s);
        }
        UiIcon::Check => {
            painter.line_segment(
                [pt(r, 0.18, 0.54), pt(r, 0.42, 0.78)],
                Stroke::new(1.6, color),
            );
            painter.line_segment(
                [pt(r, 0.42, 0.78), pt(r, 0.84, 0.24)],
                Stroke::new(1.6, color),
            );
        }
        UiIcon::Cancel => {
            painter.line_segment(
                [pt(r, 0.22, 0.22), pt(r, 0.78, 0.78)],
                Stroke::new(1.6, color),
            );
            painter.line_segment(
                [pt(r, 0.78, 0.22), pt(r, 0.22, 0.78)],
                Stroke::new(1.6, color),
            );
        }
        UiIcon::AdjBrightness => {
            painter.circle_stroke(r.center(), r.width() * 0.22, s);
            for k in 0..8 {
                let a = (k as f32 / 8.0) * std::f32::consts::TAU;
                let (sa, ca) = a.sin_cos();
                let r0 = r.width() * 0.30;
                let r1 = r.width() * 0.44;
                let c = r.center();
                painter.line_segment(
                    [
                        pos2(c.x + ca * r0, c.y + sa * r0),
                        pos2(c.x + ca * r1, c.y + sa * r1),
                    ],
                    Stroke::new(1.1, color),
                );
            }
        }
        UiIcon::AdjLevels => {
            for (u, h_frac) in [(0.22, 0.35), (0.40, 0.75), (0.58, 0.55), (0.76, 0.85)] {
                painter.line_segment(
                    [pt(r, u, 0.82), pt(r, u, 0.82 - h_frac * 0.65)],
                    Stroke::new(2.0, color),
                );
            }
            painter.line_segment([pt(r, 0.14, 0.84), pt(r, 0.86, 0.84)], s);
        }
        UiIcon::AdjCurves => {
            let box_r = Rect::from_min_max(pt(r, 0.14, 0.14), pt(r, 0.86, 0.86));
            painter.rect_stroke(
                box_r,
                0.0,
                Stroke::new(0.9, color),
                egui::StrokeKind::Inside,
            );
            painter.line_segment([pt(r, 0.18, 0.82), pt(r, 0.46, 0.48)], s);
            painter.line_segment([pt(r, 0.46, 0.48), pt(r, 0.82, 0.18)], s);
        }
        UiIcon::AdjExposure => {
            let box_r = Rect::from_min_max(pt(r, 0.14, 0.14), pt(r, 0.86, 0.86));
            painter.rect_stroke(box_r, 1.0, s, egui::StrokeKind::Inside);
            painter.line_segment(
                [pt(r, 0.24, 0.76), pt(r, 0.76, 0.24)],
                Stroke::new(1.0, color),
            );
            painter.line_segment([pt(r, 0.28, 0.34), pt(r, 0.44, 0.34)], s);
            painter.line_segment([pt(r, 0.36, 0.26), pt(r, 0.36, 0.42)], s);
            painter.line_segment([pt(r, 0.56, 0.68), pt(r, 0.72, 0.68)], s);
        }
        UiIcon::AdjVibrance => {
            let tri = vec![pt(r, 0.50, 0.16), pt(r, 0.84, 0.80), pt(r, 0.16, 0.80)];
            painter.add(Shape::convex_polygon(tri, Color32::TRANSPARENT, s));
        }
        UiIcon::AdjHueSat => {
            painter.rect_filled(
                Rect::from_min_max(pt(r, 0.12, 0.28), pt(r, 0.38, 0.72)),
                0.0,
                Color32::from_rgb(220, 90, 90),
            );
            painter.rect_filled(
                Rect::from_min_max(pt(r, 0.38, 0.28), pt(r, 0.64, 0.72)),
                0.0,
                Color32::from_rgb(90, 200, 110),
            );
            painter.rect_filled(
                Rect::from_min_max(pt(r, 0.64, 0.28), pt(r, 0.88, 0.72)),
                0.0,
                Color32::from_rgb(90, 140, 230),
            );
            painter.rect_stroke(
                Rect::from_min_max(pt(r, 0.12, 0.28), pt(r, 0.88, 0.72)),
                0.0,
                s,
                egui::StrokeKind::Inside,
            );
        }
        UiIcon::AdjColorBal => {
            painter.line_segment([pt(r, 0.14, 0.35), pt(r, 0.86, 0.35)], s);
            painter.line_segment([pt(r, 0.50, 0.35), pt(r, 0.50, 0.82)], s);
            painter.circle_filled(pt(r, 0.24, 0.60), 2.5, color);
            painter.circle_stroke(pt(r, 0.76, 0.60), 2.5, s);
        }
        UiIcon::AdjBlackWhite => {
            let box_r = Rect::from_min_max(pt(r, 0.14, 0.18), pt(r, 0.86, 0.82));
            painter.rect_filled(
                Rect::from_min_max(box_r.min, pos2(box_r.center().x, box_r.max.y)),
                0.0,
                color,
            );
            painter.rect_stroke(box_r, 0.0, s, egui::StrokeKind::Inside);
        }
        UiIcon::AdjInvert => {
            painter.circle_stroke(r.center(), r.width() * 0.34, s);
            painter.circle_filled(pt(r, 0.42, 0.50), r.width() * 0.14, color);
        }
        UiIcon::AdjPosterize => {
            painter.rect_filled(
                Rect::from_min_max(pt(r, 0.14, 0.62), pt(r, 0.86, 0.84)),
                0.0,
                color,
            );
            painter.rect_stroke(
                Rect::from_min_max(pt(r, 0.26, 0.38), pt(r, 0.86, 0.60)),
                0.0,
                s,
                egui::StrokeKind::Inside,
            );
            painter.rect_stroke(
                Rect::from_min_max(pt(r, 0.44, 0.16), pt(r, 0.86, 0.36)),
                0.0,
                s,
                egui::StrokeKind::Inside,
            );
        }
        UiIcon::AdjThreshold => {
            let b = Rect::from_min_max(pt(r, 0.14, 0.20), pt(r, 0.86, 0.80));
            painter.rect_filled(Rect::from_min_max(pt(r, 0.44, 0.20), b.max), 0.0, color);
            painter.rect_stroke(b, 0.0, s, egui::StrokeKind::Inside);
        }
        UiIcon::HistoryIcon => {
            painter.circle_stroke(r.center(), r.width() * 0.34, s);
            painter.line_segment([r.center(), pt(r, 0.50, 0.28)], s);
            painter.line_segment([r.center(), pt(r, 0.72, 0.50)], s);
        }
        UiIcon::NavigatorIcon => {
            let b = Rect::from_min_max(pt(r, 0.16, 0.18), pt(r, 0.84, 0.82));
            painter.rect_stroke(b, 0.0, s, egui::StrokeKind::Inside);
            painter.circle_stroke(r.center(), r.width() * 0.18, s);
        }
        UiIcon::ChannelsIcon => {
            for v in [0.22, 0.50, 0.78] {
                painter.rect_stroke(
                    Rect::from_min_max(pt(r, 0.16, v - 0.10), pt(r, 0.84, v + 0.10)),
                    0.0,
                    Stroke::new(1.0, color),
                    egui::StrokeKind::Inside,
                );
            }
            painter.rect_filled(
                Rect::from_min_max(pt(r, 0.30, 0.66), pt(r, 0.70, 0.86)),
                0.0,
                color,
            );
        }
        UiIcon::PathsIcon => {
            let pts = [
                pt(r, 0.14, 0.78),
                pt(r, 0.38, 0.24),
                pt(r, 0.66, 0.70),
                pt(r, 0.86, 0.22),
            ];
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], s);
            }
            for p in pts {
                painter.rect_filled(Rect::from_center_size(p, vec2(3.0, 3.0)), 0.0, color);
            }
        }
        UiIcon::ColorIcon => {
            painter.circle_filled(
                pt(r, 0.38, 0.42),
                r.width() * 0.22,
                Color32::from_rgb(225, 100, 100),
            );
            painter.circle_filled(
                pt(r, 0.62, 0.42),
                r.width() * 0.22,
                Color32::from_rgb(100, 200, 120),
            );
            painter.circle_filled(
                pt(r, 0.50, 0.64),
                r.width() * 0.22,
                Color32::from_rgb(100, 150, 230),
            );
        }
        UiIcon::StylesIcon => {
            painter.circle_filled(
                r.center(),
                r.width() * 0.32,
                Color32::from_rgb(120, 150, 195),
            );
            painter.circle_stroke(r.center(), r.width() * 0.32, s);
        }
    }
}

/// Interactive square icon button with editor hover/selected styling and tooltip.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: UiIcon,
    size: Vec2,
    selected: bool,
    tooltip: &str,
) -> Response {
    let pal = current_palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            pal.accent
        } else if resp.hovered() {
            pal.widget_hover
        } else {
            pal.widget_idle
        };
        let stroke_col = if selected {
            Color32::from_rgb(155, 195, 240)
        } else {
            pal.border
        };
        ui.painter().rect_filled(rect, CornerRadius::same(2), fill);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(2),
            Stroke::new(1.0, stroke_col),
            egui::StrokeKind::Inside,
        );
        draw_ui_icon(ui.painter(), rect.shrink(2.0), icon, pal.text);
    }
    resp.on_hover_text(tooltip)
}

/// Paints the ImageBear paw mark. The 256px raster icon turns to mush at menu-bar size,
/// so chrome uses this vector version instead.
pub fn draw_paw_logo(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let at = |u: f32, v: f32| pos2(c.x + (u - 0.5) * s, c.y + (v - 0.5) * s);
    painter.circle_filled(at(0.50, 0.68), s * 0.27, color);
    for (u, v, r) in [
        (0.17, 0.41, 0.105),
        (0.39, 0.25, 0.115),
        (0.61, 0.25, 0.115),
        (0.83, 0.41, 0.105),
    ] {
        painter.circle_filled(at(u, v), s * r, color);
    }
}
