//! Sleek left tool strip with 1-col / 2-col collapse toggle, sub-tool flyout triangles, and FG/BG swatches.

use editor_core::{
    CanvasDoc, EraserMode, ExposureMode, FillToolMode, FilterBrushMode, HealingMode, LassoMode,
    MarqueeMode, ToolId, VectorShapeKind,
};
use egui::{Color32, CornerRadius, Rect, Sense, Shape, Stroke, pos2, vec2};

use crate::icons::{UiIcon, draw_tool_icon, icon_button};
use crate::panels::options_bar::ToolOptions;
use crate::theme::current_palette;

fn has_subtools(tool: ToolId) -> bool {
    matches!(
        tool,
        ToolId::Marquee
            | ToolId::Lasso
            | ToolId::SpotHealing
            | ToolId::Brush
            | ToolId::Eraser
            | ToolId::Gradient
            | ToolId::BlurSharpen
            | ToolId::DodgeBurn
            | ToolId::VectorShape
    )
}

fn is_group_end(tool: ToolId) -> bool {
    matches!(
        tool,
        ToolId::MagicWand | ToolId::Eyedropper | ToolId::DodgeBurn | ToolId::VectorShape
    )
}

pub fn show_tool_strip(
    ui: &mut egui::Ui,
    active_tool: &mut ToolId,
    opts: &mut ToolOptions,
    doc: &mut CanvasDoc,
    double_column: &mut bool,
) {
    let pal = current_palette(ui.ctx());
    ui.vertical_centered(|ui| {
        // Double-chevron width toggle (« / »)
        ui.horizontal(|ui| {
            let chev = if *double_column { "«" } else { "»" };
            let btn = egui::Button::new(egui::RichText::new(chev).small().color(pal.text_muted))
                .frame(false)
                .min_size(vec2(20.0, 16.0));
            if ui
                .add(btn)
                .on_hover_text(if *double_column {
                    "Switch to Single-Column Tool Bar"
                } else {
                    "Switch to Double-Column Tool Bar"
                })
                .clicked()
            {
                *double_column = !*double_column;
            }
        });

        let cols = if *double_column { 2 } else { 1 };
        let btn_size = if *double_column {
            vec2(29.0, 27.0)
        } else {
            vec2(31.0, 27.0)
        };

        let mut col_idx = 0_usize;
        let mut draw_row_start = true;
        let mut idx = 0_usize;
        while idx < ToolId::ALL.len() {
            let row_count = if cols == 1 {
                1
            } else {
                2.min(ToolId::ALL.len() - idx)
            };
            let mut sep_after_row = false;

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for off in 0..row_count {
                    let tool = ToolId::ALL[idx + off];
                    if is_group_end(tool) {
                        sep_after_row = true;
                    }
                    let grouped = matches!(
                        (tool, *active_tool),
                        (ToolId::Brush, ToolId::Pencil)
                            | (ToolId::Eraser, ToolId::BackgroundEraser)
                    );
                    let selected = *active_tool == tool || grouped;
                    let enabled = tool.is_implemented();
                    let (rect, resp) = ui.allocate_exact_size(
                        btn_size,
                        if enabled {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    );
                    if ui.is_rect_visible(rect) {
                        if selected {
                            // Recessed dark active bevel
                            ui.painter()
                                .rect_filled(rect, CornerRadius::same(2), pal.well_bg);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(2),
                                Stroke::new(1.0, pal.divider),
                                egui::StrokeKind::Inside,
                            );
                        } else if resp.hovered() && enabled {
                            ui.painter()
                                .rect_filled(rect, CornerRadius::same(2), pal.widget_hover);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(2),
                                Stroke::new(1.0, pal.border),
                                egui::StrokeKind::Inside,
                            );
                        } else {
                            let _ = pal.panel_bg;
                        }
                        let icon_col = if selected {
                            if pal.dark_mode {
                                Color32::WHITE
                            } else {
                                pal.text
                            }
                        } else if enabled {
                            pal.text
                        } else {
                            pal.text_muted
                        };
                        let icon_tool = if grouped { *active_tool } else { tool };
                        draw_tool_icon(
                            ui.painter(),
                            rect.shrink(2.5),
                            icon_tool,
                            icon_col,
                            opts.fill.mode,
                        );

                        if has_subtools(tool) {
                            let br = pos2(rect.max.x - 2.0, rect.max.y - 2.0);
                            let tri = vec![br, pos2(br.x - 3.5, br.y), pos2(br.x, br.y - 3.5)];
                            ui.painter().add(Shape::convex_polygon(
                                tri,
                                pal.text_muted,
                                Stroke::NONE,
                            ));
                        }
                    }

                    let tip = if has_subtools(tool) {
                        format!("{} • Right-click for sub-tools", tool.label())
                    } else {
                        tool.label().to_string()
                    };
                    let resp = resp.on_hover_text(tip);
                    if resp.clicked() && enabled {
                        *active_tool = tool;
                    }

                    if has_subtools(tool) {
                        resp.context_menu(|ui| match tool {
                            ToolId::Marquee => {
                                for (m, lbl) in [
                                    (MarqueeMode::Rectangular, "Rectangular Marquee"),
                                    (MarqueeMode::Elliptical, "Elliptical Marquee"),
                                    (MarqueeMode::SingleRow, "Single Row Marquee"),
                                    (MarqueeMode::SingleColumn, "Single Column Marquee"),
                                ] {
                                    if ui.selectable_label(opts.marquee.mode == m, lbl).clicked() {
                                        opts.marquee.mode = m;
                                        *active_tool = ToolId::Marquee;
                                        ui.close();
                                    }
                                }
                            }
                            ToolId::Lasso => {
                                for (m, lbl) in [
                                    (LassoMode::Freehand, "Lasso Tool"),
                                    (LassoMode::Polygonal, "Polygonal Lasso"),
                                    (LassoMode::Magnetic, "Magnetic Lasso"),
                                ] {
                                    if ui.selectable_label(opts.lasso.mode == m, lbl).clicked() {
                                        opts.lasso.mode = m;
                                        *active_tool = ToolId::Lasso;
                                        ui.close();
                                    }
                                }
                            }
                            ToolId::SpotHealing => {
                                for (m, lbl) in [
                                    (HealingMode::SpotHealing, "Spot Healing Brush"),
                                    (HealingMode::HealingBrush, "Healing Brush"),
                                    (HealingMode::Patch, "Patch Tool"),
                                ] {
                                    if ui.selectable_label(opts.healing.mode == m, lbl).clicked() {
                                        opts.healing.mode = m;
                                        *active_tool = ToolId::SpotHealing;
                                        ui.close();
                                    }
                                }
                            }
                            ToolId::Eraser => {
                                for (m, lbl) in [
                                    (EraserMode::Brush, "Brush Eraser"),
                                    (EraserMode::Block, "Block Eraser"),
                                ] {
                                    if ui
                                        .selectable_label(
                                            *active_tool == ToolId::Eraser && opts.eraser.mode == m,
                                            lbl,
                                        )
                                        .clicked()
                                    {
                                        opts.eraser.mode = m;
                                        *active_tool = ToolId::Eraser;
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                if ui
                                    .selectable_label(
                                        *active_tool == ToolId::BackgroundEraser,
                                        "Background Eraser Tool",
                                    )
                                    .clicked()
                                {
                                    *active_tool = ToolId::BackgroundEraser;
                                    ui.close();
                                }
                            }
                            ToolId::Brush => {
                                for (tool, lbl) in [
                                    (ToolId::Brush, "Brush Tool"),
                                    (ToolId::Pencil, "Pencil Tool"),
                                ] {
                                    if ui.selectable_label(*active_tool == tool, lbl).clicked() {
                                        *active_tool = tool;
                                        ui.close();
                                    }
                                }
                            }
                            ToolId::Gradient => {
                                for (m, lbl) in [
                                    (FillToolMode::PaintBucket, "Paint Bucket Tool"),
                                    (FillToolMode::SmartFill, "Smart Fill Tool"),
                                    (FillToolMode::Gradient, "Gradient Tool"),
                                    (FillToolMode::Rect, "Box Fill Tool"),
                                ] {
                                    if ui.selectable_label(opts.fill.mode == m, lbl).clicked() {
                                        opts.fill.mode = m;
                                        *active_tool = ToolId::Gradient;
                                        ui.close();
                                    }
                                }
                            }
                            ToolId::BlurSharpen => {
                                for (m, lbl) in [
                                    (FilterBrushMode::Blur, "Blur Tool"),
                                    (FilterBrushMode::Sharpen, "Sharpen Tool"),
                                    (FilterBrushMode::Smudge, "Smudge Tool"),
                                ] {
                                    if ui
                                        .selectable_label(opts.filter_brush.mode == m, lbl)
                                        .clicked()
                                    {
                                        opts.filter_brush.mode = m;
                                        *active_tool = ToolId::BlurSharpen;
                                        ui.close();
                                    }
                                }
                            }
                            ToolId::DodgeBurn => {
                                for (m, lbl) in [
                                    (ExposureMode::Dodge, "Dodge Tool"),
                                    (ExposureMode::Burn, "Burn Tool"),
                                    (ExposureMode::SpongeSaturate, "Sponge (Saturate)"),
                                    (ExposureMode::SpongeDesaturate, "Sponge (Desaturate)"),
                                ] {
                                    if ui
                                        .selectable_label(opts.dodge_burn.mode == m, lbl)
                                        .clicked()
                                    {
                                        opts.dodge_burn.mode = m;
                                        *active_tool = ToolId::DodgeBurn;
                                        ui.close();
                                    }
                                }
                            }
                            ToolId::VectorShape => {
                                for (k, lbl) in [
                                    (VectorShapeKind::Rectangle, "Rectangle Tool"),
                                    (VectorShapeKind::RoundedRect, "Rounded Rectangle Tool"),
                                    (VectorShapeKind::Ellipse, "Ellipse Tool"),
                                    (VectorShapeKind::Polygon, "Polygon Tool"),
                                    (VectorShapeKind::Line, "Line Tool"),
                                ] {
                                    if ui
                                        .selectable_label(opts.vector_shape.kind == k, lbl)
                                        .clicked()
                                    {
                                        opts.vector_shape.kind = k;
                                        *active_tool = ToolId::VectorShape;
                                        ui.close();
                                    }
                                }
                            }
                            _ => {}
                        });
                    }
                    let _ = (col_idx, draw_row_start);
                    col_idx += 1;
                }
            });

            if sep_after_row {
                let (sep_r, _) =
                    ui.allocate_exact_size(vec2(btn_size.x * cols as f32, 4.0), Sense::hover());
                let y = sep_r.center().y;
                ui.painter().line_segment(
                    [pos2(sep_r.min.x + 2.0, y), pos2(sep_r.max.x - 2.0, y)],
                    Stroke::new(1.0, pal.divider),
                );
                col_idx = 0;
                draw_row_start = true;
            }
            idx += row_count;
        }

        ui.add_space(6.0);

        // Overlapping foreground / background swatches adapted to 1-col or 2-col width.
        let sw_total = if *double_column {
            vec2(54.0, 48.0)
        } else {
            vec2(36.0, 36.0)
        };
        let (swatch_rect, swatch_resp) = ui.allocate_exact_size(sw_total, Sense::click());
        let (fg_rect, bg_rect) = if *double_column {
            (
                Rect::from_min_size(
                    pos2(swatch_rect.min.x + 4.0, swatch_rect.min.y + 3.0),
                    vec2(28.0, 28.0),
                ),
                Rect::from_min_size(
                    pos2(swatch_rect.min.x + 20.0, swatch_rect.min.y + 17.0),
                    vec2(28.0, 28.0),
                ),
            )
        } else {
            (
                Rect::from_min_size(
                    pos2(swatch_rect.min.x + 2.0, swatch_rect.min.y + 2.0),
                    vec2(20.0, 20.0),
                ),
                Rect::from_min_size(
                    pos2(swatch_rect.min.x + 14.0, swatch_rect.min.y + 14.0),
                    vec2(20.0, 20.0),
                ),
            )
        };

        let fg = Color32::from_rgba_unmultiplied(
            doc.foreground.r,
            doc.foreground.g,
            doc.foreground.b,
            255,
        );
        let bg = Color32::from_rgba_unmultiplied(
            doc.background.r,
            doc.background.g,
            doc.background.b,
            255,
        );

        let painter = ui.painter();
        painter.rect_filled(bg_rect, CornerRadius::ZERO, bg);
        painter.rect_stroke(
            bg_rect,
            0.0,
            Stroke::new(1.0, Color32::BLACK),
            egui::StrokeKind::Outside,
        );
        painter.rect_filled(fg_rect, CornerRadius::ZERO, fg);
        painter.rect_stroke(
            fg_rect,
            0.0,
            Stroke::new(1.0, Color32::WHITE),
            egui::StrokeKind::Outside,
        );

        if swatch_resp.clicked() {
            doc.swap_fg_bg();
        }
        swatch_resp.on_hover_text("Click to swap Foreground / Background (X)");

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let small_btn = if *double_column {
                vec2(24.0, 22.0)
            } else {
                vec2(18.0, 18.0)
            };
            if icon_button(ui, UiIcon::SwapColors, small_btn, false, "Swap FG / BG (X)").clicked() {
                doc.swap_fg_bg();
            }
            if icon_button(
                ui,
                UiIcon::ResetColors,
                small_btn,
                false,
                "Reset Default Colors (D)",
            )
            .clicked()
            {
                doc.reset_fg_bg();
            }
        });
    });
}
