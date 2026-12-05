//! Modal dialogs for Blending Options (Layer Styles), 12 Adjustments, 8 Filters,
//! Image Size, Canvas Size, Selection Fill/Stroke, and 10-format Export.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use editor_core::{
    AdjustmentOp, Anchor9, BevelDirection, BlendMode, CanvasDoc, ColorRgba8, ExportFormat,
    ExportOptions, FilterOp, LayerId, LayerStyles, PaintTarget, RecipeStep, ResampleFilter,
    StrokePosition, TileGrid, apply_adjustment_commit, apply_adjustment_preview,
    apply_filter_commit, apply_filter_preview, build_curve_lut, compute_layer_histogram,
    encode_export_bytes, export_document_to_file,
};
use egui::{Color32, Pos2, Sense, Stroke, pos2, vec2};

use crate::preferences::{ExportRecipe, Preferences};
use crate::theme::{THEME_BORDER, THEME_GUIDE_CYAN, THEME_TEXT, THEME_TEXT_MUTED};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleTab {
    BlendIf,
    BevelEmboss,
    Stroke,
    InnerShadow,
    InnerGlow,
    ColorOverlay,
    GradientOverlay,
    OuterGlow,
    DropShadow,
}

impl StyleTab {
    const ALL: [Self; 9] = [
        Self::BlendIf,
        Self::BevelEmboss,
        Self::Stroke,
        Self::InnerShadow,
        Self::InnerGlow,
        Self::ColorOverlay,
        Self::GradientOverlay,
        Self::OuterGlow,
        Self::DropShadow,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::BlendIf => "Blending Options",
            Self::BevelEmboss => "Bevel & Emboss",
            Self::Stroke => "Stroke",
            Self::InnerShadow => "Inner Shadow",
            Self::InnerGlow => "Inner Glow",
            Self::ColorOverlay => "Color Overlay",
            Self::GradientOverlay => "Gradient Overlay",
            Self::OuterGlow => "Outer Glow",
            Self::DropShadow => "Drop Shadow",
        }
    }
}

pub struct BlendingOptionsDialog {
    pub layer_id: LayerId,
    pub original_styles: LayerStyles,
    pub working_styles: LayerStyles,
    pub original_blend_mode: BlendMode,
    pub working_blend_mode: BlendMode,
    pub original_opacity: f32,
    pub working_opacity: f32,
    pub original_fill_opacity: f32,
    pub working_fill_opacity: f32,
    pub selected_tab: StyleTab,
}

impl BlendingOptionsDialog {
    pub fn open(doc: &CanvasDoc, layer_id: LayerId) -> Option<Self> {
        Self::open_at(doc, layer_id, StyleTab::BlendIf)
    }

    pub fn open_at(doc: &CanvasDoc, layer_id: LayerId, selected_tab: StyleTab) -> Option<Self> {
        let layer = doc.layer(layer_id)?;
        if layer.is_group() {
            return None;
        }
        Some(Self {
            layer_id,
            original_styles: layer.styles,
            working_styles: layer.styles,
            original_blend_mode: layer.blend_mode,
            working_blend_mode: layer.blend_mode,
            original_opacity: layer.opacity,
            working_opacity: layer.opacity,
            original_fill_opacity: layer.fill_opacity,
            working_fill_opacity: layer.fill_opacity,
            selected_tab,
        })
    }
}

fn blend_combo(ui: &mut egui::Ui, id: &str, mode: &mut BlendMode) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(mode.display_name())
        .show_ui(ui, |ui| {
            for &m in &BlendMode::ALL {
                if ui.selectable_value(mode, m, m.display_name()).changed() {
                    changed = true;
                }
            }
        });
    changed
}

pub fn show_blending_options_modal(
    ctx: &egui::Context,
    doc: &mut CanvasDoc,
    dlg_slot: &mut Option<BlendingOptionsDialog>,
) {
    let Some(mut dlg) = dlg_slot.take() else {
        return;
    };
    let mut open = true;
    let mut ok_clicked = false;
    let mut cancel_clicked = false;
    let mut modified = false;

    let screen = ctx.content_rect();
    egui::Window::new("Layer Style — Blending Options")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .movable(true)
        .default_width(540.0)
        .default_pos(screen.center() - vec2(270.0, 220.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                modified |= ui
                    .checkbox(&mut dlg.working_styles.enabled, "Enable Layer Effects")
                    .changed();
                if ui.button("Reset All Styles").clicked() {
                    dlg.working_styles = LayerStyles::default();
                    modified = true;
                }
            });
            ui.separator();

            ui.columns(2, |cols| {
                cols[0].strong("Styles");
                cols[0].add_space(4.0);
                for tab in StyleTab::ALL {
                    let row_selected = dlg.selected_tab == tab;
                    cols[0].horizontal(|ui| {
                        match tab {
                            StyleTab::BlendIf => {
                                ui.add_space(22.0);
                            }
                            StyleTab::BevelEmboss => {
                                modified |= ui
                                    .checkbox(&mut dlg.working_styles.bevel_emboss.enabled, "")
                                    .changed();
                            }
                            StyleTab::Stroke => {
                                modified |= ui
                                    .checkbox(&mut dlg.working_styles.stroke.enabled, "")
                                    .changed();
                            }
                            StyleTab::InnerShadow => {
                                modified |= ui
                                    .checkbox(&mut dlg.working_styles.inner_shadow.enabled, "")
                                    .changed();
                            }
                            StyleTab::InnerGlow => {
                                modified |= ui
                                    .checkbox(&mut dlg.working_styles.inner_glow.enabled, "")
                                    .changed();
                            }
                            StyleTab::ColorOverlay => {
                                modified |= ui
                                    .checkbox(&mut dlg.working_styles.color_overlay.enabled, "")
                                    .changed();
                            }
                            StyleTab::GradientOverlay => {
                                modified |= ui
                                    .checkbox(&mut dlg.working_styles.gradient_overlay.enabled, "")
                                    .changed();
                            }
                            StyleTab::OuterGlow => {
                                modified |= ui
                                    .checkbox(&mut dlg.working_styles.outer_glow.enabled, "")
                                    .changed();
                            }
                            StyleTab::DropShadow => {
                                modified |= ui
                                    .checkbox(&mut dlg.working_styles.drop_shadow.enabled, "")
                                    .changed();
                            }
                        }
                        if ui.selectable_label(row_selected, tab.label()).clicked() {
                            dlg.selected_tab = tab;
                        }
                    });
                }

                let rui = &mut cols[1];
                rui.strong(dlg.selected_tab.label());
                rui.separator();

                match dlg.selected_tab {
                    StyleTab::BlendIf => {
                        rui.horizontal(|ui| {
                            ui.label("Blend Mode:");
                            modified |=
                                blend_combo(ui, "layer_blend_mode", &mut dlg.working_blend_mode);
                        });
                        modified |= pct_slider(rui, "Opacity", &mut dlg.working_opacity);
                        modified |= pct_slider(rui, "Fill Opacity", &mut dlg.working_fill_opacity);
                        rui.separator();
                        rui.strong("Blend If");
                        rui.weak("Knock out pixels by brightness; split Lo/Hi ranges for soft feathering:");
                        rui.add_space(4.0);
                        let bif = &mut dlg.working_styles.blend_if;
                        rui.strong("This Layer");
                        modified |= u8_slider(rui, "Black Cut", &mut bif.this_black_lo);
                        modified |= u8_slider(rui, "Black Feather", &mut bif.this_black_hi);
                        if bif.this_black_hi < bif.this_black_lo {
                            bif.this_black_hi = bif.this_black_lo;
                        }
                        modified |= u8_slider(rui, "White Feather", &mut bif.this_white_lo);
                        modified |= u8_slider(rui, "White Cut", &mut bif.this_white_hi);
                        if bif.this_white_lo > bif.this_white_hi {
                            bif.this_white_lo = bif.this_white_hi;
                        }
                        rui.separator();
                        rui.strong("Underlying Layer");
                        modified |= u8_slider(rui, "Under Black Cut", &mut bif.under_black_lo);
                        modified |= u8_slider(rui, "Under Black Feather", &mut bif.under_black_hi);
                        if bif.under_black_hi < bif.under_black_lo {
                            bif.under_black_hi = bif.under_black_lo;
                        }
                        modified |= u8_slider(rui, "Under White Feather", &mut bif.under_white_lo);
                        modified |= u8_slider(rui, "Under White Cut", &mut bif.under_white_hi);
                        if bif.under_white_lo > bif.under_white_hi {
                            bif.under_white_lo = bif.under_white_hi;
                        }
                    }
                    StyleTab::DropShadow => {
                        let s = &mut dlg.working_styles.drop_shadow;
                        modified |= rui.checkbox(&mut s.enabled, "Enabled").changed();
                        modified |= blend_combo(rui, "ds_bm", &mut s.blend_mode);
                        modified |= rui.color_edit_button_srgba_unmultiplied(&mut s.color).changed();
                        modified |= pct_slider(rui, "Opacity", &mut s.opacity);
                        modified |= rui
                            .add(egui::Slider::new(&mut s.angle_deg, -180.0..=180.0).text("Angle").suffix("°"))
                            .changed();
                        modified |= rui
                            .add(egui::Slider::new(&mut s.distance, 0.0..=40.0).text("Distance").suffix(" px"))
                            .changed();
                        modified |= pct_slider(rui, "Spread", &mut s.spread);
                        modified |= rui
                            .add(egui::Slider::new(&mut s.size, 0.0..=40.0).text("Size").suffix(" px"))
                            .changed();
                    }
                    StyleTab::InnerShadow => {
                        let s = &mut dlg.working_styles.inner_shadow;
                        modified |= rui.checkbox(&mut s.enabled, "Enabled").changed();
                        modified |= blend_combo(rui, "is_bm", &mut s.blend_mode);
                        modified |= rui.color_edit_button_srgba_unmultiplied(&mut s.color).changed();
                        modified |= pct_slider(rui, "Opacity", &mut s.opacity);
                        modified |= rui
                            .add(egui::Slider::new(&mut s.angle_deg, -180.0..=180.0).text("Angle").suffix("°"))
                            .changed();
                        modified |= rui
                            .add(egui::Slider::new(&mut s.distance, 0.0..=40.0).text("Distance").suffix(" px"))
                            .changed();
                        modified |= pct_slider(rui, "Choke", &mut s.choke);
                        modified |= rui
                            .add(egui::Slider::new(&mut s.size, 0.0..=40.0).text("Size").suffix(" px"))
                            .changed();
                    }
                    StyleTab::OuterGlow => {
                        let s = &mut dlg.working_styles.outer_glow;
                        modified |= rui.checkbox(&mut s.enabled, "Enabled").changed();
                        modified |= blend_combo(rui, "og_bm", &mut s.blend_mode);
                        modified |= rui.color_edit_button_srgba_unmultiplied(&mut s.color).changed();
                        modified |= pct_slider(rui, "Opacity", &mut s.opacity);
                        modified |= pct_slider(rui, "Spread", &mut s.spread);
                        modified |= rui
                            .add(egui::Slider::new(&mut s.size, 0.0..=40.0).text("Size").suffix(" px"))
                            .changed();
                        modified |= pct_slider(rui, "Noise", &mut s.noise);
                    }
                    StyleTab::InnerGlow => {
                        let s = &mut dlg.working_styles.inner_glow;
                        modified |= rui.checkbox(&mut s.enabled, "Enabled").changed();
                        modified |= blend_combo(rui, "ig_bm", &mut s.blend_mode);
                        modified |= rui.color_edit_button_srgba_unmultiplied(&mut s.color).changed();
                        modified |= pct_slider(rui, "Opacity", &mut s.opacity);
                        modified |= pct_slider(rui, "Choke", &mut s.choke);
                        modified |= rui
                            .add(egui::Slider::new(&mut s.size, 0.0..=40.0).text("Size").suffix(" px"))
                            .changed();
                        modified |= pct_slider(rui, "Noise", &mut s.noise);
                    }
                    StyleTab::Stroke => {
                        let s = &mut dlg.working_styles.stroke;
                        modified |= rui.checkbox(&mut s.enabled, "Enabled").changed();
                        modified |= rui
                            .add(egui::Slider::new(&mut s.size, 1.0..=32.0).text("Size").suffix(" px"))
                            .changed();
                        rui.horizontal(|ui| {
                            ui.label("Position:");
                            for p in StrokePosition::ALL {
                                modified |= ui.selectable_value(&mut s.position, p, p.label()).changed();
                            }
                        });
                        modified |= blend_combo(rui, "st_bm", &mut s.blend_mode);
                        modified |= pct_slider(rui, "Opacity", &mut s.opacity);
                        modified |= rui.color_edit_button_srgba_unmultiplied(&mut s.color).changed();
                    }
                    StyleTab::ColorOverlay => {
                        let s = &mut dlg.working_styles.color_overlay;
                        modified |= rui.checkbox(&mut s.enabled, "Enabled").changed();
                        modified |= blend_combo(rui, "co_bm", &mut s.blend_mode);
                        modified |= rui.color_edit_button_srgba_unmultiplied(&mut s.color).changed();
                        modified |= pct_slider(rui, "Opacity", &mut s.opacity);
                    }
                    StyleTab::GradientOverlay => {
                        let s = &mut dlg.working_styles.gradient_overlay;
                        modified |= rui.checkbox(&mut s.enabled, "Enabled").changed();
                        modified |= blend_combo(rui, "go_bm", &mut s.blend_mode);
                        modified |= pct_slider(rui, "Opacity", &mut s.opacity);
                        rui.horizontal(|ui| {
                            ui.label("Start:");
                            modified |= ui.color_edit_button_srgba_unmultiplied(&mut s.start_color).changed();
                            ui.label("End:");
                            modified |= ui.color_edit_button_srgba_unmultiplied(&mut s.end_color).changed();
                        });
                        modified |= rui
                            .add(egui::Slider::new(&mut s.angle_deg, -180.0..=180.0).text("Angle").suffix("°"))
                            .changed();
                    }
                    StyleTab::BevelEmboss => {
                        let s = &mut dlg.working_styles.bevel_emboss;
                        modified |= rui.checkbox(&mut s.enabled, "Enabled").changed();
                        modified |= rui
                            .add(egui::Slider::new(&mut s.depth, 0.1..=4.0).text("Depth"))
                            .changed();
                        rui.horizontal(|ui| {
                            ui.label("Dir:");
                            modified |= ui
                                .selectable_value(&mut s.direction, BevelDirection::Up, "Up")
                                .changed();
                            modified |= ui
                                .selectable_value(&mut s.direction, BevelDirection::Down, "Down")
                                .changed();
                        });
                        modified |= rui
                            .add(egui::Slider::new(&mut s.size, 1.0..=24.0).text("Size").suffix(" px"))
                            .changed();
                        modified |= rui
                            .add(egui::Slider::new(&mut s.soften, 0.0..=16.0).text("Soften").suffix(" px"))
                            .changed();
                        modified |= rui
                            .add(egui::Slider::new(&mut s.angle_deg, -180.0..=180.0).text("Angle").suffix("°"))
                            .changed();
                        modified |= rui.color_edit_button_srgba_unmultiplied(&mut s.highlight_color).changed();
                        modified |= pct_slider(rui, "Highlight Opacity", &mut s.highlight_opacity);
                        modified |= rui.color_edit_button_srgba_unmultiplied(&mut s.shadow_color).changed();
                        modified |= pct_slider(rui, "Shadow Opacity", &mut s.shadow_opacity);
                    }
                }
            });

            if modified && let Some(layer) = doc.layer_mut(dlg.layer_id) {
                layer.styles = dlg.working_styles;
                layer.blend_mode = dlg.working_blend_mode;
                layer.opacity = dlg.working_opacity;
                layer.fill_opacity = dlg.working_fill_opacity;
                doc.dirty.mark_full();
            }

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    ok_clicked = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel_clicked = true;
                }
            });
        });

    if ok_clicked {
        if let Some(l) = doc.layer_mut(dlg.layer_id) {
            l.styles = dlg.original_styles;
            l.blend_mode = dlg.original_blend_mode;
            l.opacity = dlg.original_opacity;
            l.fill_opacity = dlg.original_fill_opacity;
        }
        doc.set_layer_style_and_blending(
            dlg.layer_id,
            dlg.working_styles,
            dlg.working_blend_mode,
            dlg.working_opacity,
            dlg.working_fill_opacity,
        );
    } else if cancel_clicked || !open {
        if let Some(l) = doc.layer_mut(dlg.layer_id) {
            l.styles = dlg.original_styles;
            l.blend_mode = dlg.original_blend_mode;
            l.opacity = dlg.original_opacity;
            l.fill_opacity = dlg.original_fill_opacity;
            doc.dirty.mark_full();
        }
    } else {
        *dlg_slot = Some(dlg);
    }
}

/// Where an adjustment dialog writes: the active raster layer, a brand-new live layer, or an
/// existing adjustment layer being edited.
pub enum AdjustmentDialogMode {
    Destructive {
        layer_id: LayerId,
        base_tiles: TileGrid,
    },
    NewLayer,
    ExistingLayer {
        layer_id: LayerId,
        original: AdjustmentOp,
    },
}

pub struct AdjustmentDialog {
    pub mode: AdjustmentDialogMode,
    pub histogram: [u32; 256],
    pub op: AdjustmentOp,
    active_curve_pt: Option<usize>,
}

impl AdjustmentDialog {
    /// Opens on the active layer: destructive preview when it is a raster layer, otherwise a
    /// dialog whose "Layer" button creates a non-destructive adjustment layer.
    pub fn open(doc: &mut CanvasDoc, op: AdjustmentOp) -> Option<Self> {
        let layer_id = doc.active_layer_id;
        if let Some(base_tiles) = doc
            .layer(layer_id)
            .and_then(|l| l.as_raster())
            .map(|r| r.tiles.clone())
        {
            let histogram = compute_layer_histogram(doc, layer_id);
            apply_adjustment_preview(doc, layer_id, &base_tiles, &op);
            Some(Self {
                mode: AdjustmentDialogMode::Destructive {
                    layer_id,
                    base_tiles,
                },
                histogram,
                op,
                active_curve_pt: None,
            })
        } else {
            Some(Self {
                mode: AdjustmentDialogMode::NewLayer,
                histogram: [0; 256],
                op,
                active_curve_pt: None,
            })
        }
    }

    /// Opens the parameter editor for an existing adjustment layer.
    pub fn open_existing(doc: &CanvasDoc, layer_id: LayerId) -> Option<Self> {
        let op = doc.layer(layer_id)?.as_adjustment()?.clone();
        Some(Self {
            mode: AdjustmentDialogMode::ExistingLayer {
                layer_id,
                original: op.clone(),
            },
            histogram: [0; 256],
            op,
            active_curve_pt: None,
        })
    }
}

/// Shows the adjustment dialog and returns the step to record for an Actions recipe.
///
/// Only a destructive OK is recorded. Creating or editing a non-destructive adjustment
/// layer is not, because a batch document has no matching layer ids to replay against.
pub fn show_adjustment_modal(
    ctx: &egui::Context,
    doc: &mut CanvasDoc,
    dlg_slot: &mut Option<AdjustmentDialog>,
) -> Option<RecipeStep> {
    let mut dlg = dlg_slot.take()?;
    let mut recorded = None;
    let mut open = true;
    let mut ok_clicked = false;
    let mut new_layer_clicked = false;
    let mut cancel_clicked = false;
    let mut changed = false;
    let destructive = matches!(dlg.mode, AdjustmentDialogMode::Destructive { .. });
    let existing = matches!(dlg.mode, AdjustmentDialogMode::ExistingLayer { .. });

    egui::Window::new(dlg.op.label())
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            match &mut dlg.op {
                AdjustmentOp::BrightnessContrast {
                    brightness,
                    contrast,
                } => {
                    changed |= ui
                        .add(egui::Slider::new(brightness, -1.0..=1.0).text("Brightness"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(contrast, -1.0..=1.0).text("Contrast"))
                        .changed();
                }
                AdjustmentOp::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                } => {
                    draw_histogram(ui, &dlg.histogram);
                    changed |= ui
                        .add(egui::Slider::new(in_black, 0.0..=0.98).text("In Black"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(gamma, 0.1..=5.0).text("Gamma"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(in_white, 0.02..=1.0).text("In White"))
                        .changed();
                    if *in_white <= *in_black + 0.01 {
                        *in_white = (*in_black + 0.01).min(1.0);
                    }
                    changed |= ui
                        .add(egui::Slider::new(out_black, 0.0..=1.0).text("Out Black"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(out_white, 0.0..=1.0).text("Out White"))
                        .changed();
                }
                AdjustmentOp::Curves { points } => {
                    draw_histogram(ui, &dlg.histogram);
                    let size = vec2(200.0, 200.0);
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                    let p = ui.painter_at(rect);
                    p.rect_filled(rect, 2.0, Color32::from_rgb(32, 32, 32));
                    p.rect_stroke(
                        rect,
                        2.0,
                        Stroke::new(1.0, THEME_BORDER),
                        egui::StrokeKind::Inside,
                    );
                    for g in 1..4 {
                        let t = g as f32 * 0.25;
                        let gx = rect.min.x + rect.width() * t;
                        let gy = rect.min.y + rect.height() * t;
                        let gs = Stroke::new(1.0, Color32::from_rgb(56, 56, 56));
                        p.line_segment([pos2(gx, rect.min.y), pos2(gx, rect.max.y)], gs);
                        p.line_segment([pos2(rect.min.x, gy), pos2(rect.max.x, gy)], gs);
                    }
                    p.line_segment(
                        [pos2(rect.min.x, rect.max.y), pos2(rect.max.x, rect.min.y)],
                        Stroke::new(1.0, THEME_TEXT_MUTED),
                    );

                    let lut = build_curve_lut(points);
                    let mut curve_pts = Vec::with_capacity(65);
                    for i in (0..=255).step_by(4) {
                        let tx = i as f32 / 255.0;
                        let ty = lut[i];
                        curve_pts.push(pos2(
                            rect.min.x + tx * rect.width(),
                            rect.max.y - ty * rect.height(),
                        ));
                    }
                    for w in curve_pts.windows(2) {
                        p.line_segment([w[0], w[1]], Stroke::new(1.8, THEME_GUIDE_CYAN));
                    }

                    if let Some(pos) = resp.interact_pointer_pos() {
                        let nx = ((pos.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
                        let ny = ((rect.max.y - pos.y) / rect.height()).clamp(0.0, 1.0);
                        if resp.drag_started() || resp.clicked() {
                            let hit = points.iter().enumerate().find(|(_, pt)| {
                                let sx = rect.min.x + pt[0] * rect.width();
                                let sy = rect.max.y - pt[1] * rect.height();
                                Pos2::new(sx, sy).distance(pos) <= 10.0
                            });
                            if let Some((idx, _)) = hit {
                                dlg.active_curve_pt = Some(idx);
                            } else if points.len() < 12 {
                                points.push([nx, ny]);
                                points.sort_by(|a, b| a[0].total_cmp(&b[0]));
                                dlg.active_curve_pt =
                                    points.iter().position(|pt| (pt[0] - nx).abs() < 1e-4);
                                changed = true;
                            }
                        } else if resp.dragged()
                            && let Some(idx) = dlg.active_curve_pt
                            && let Some(pt) = points.get_mut(idx)
                        {
                            pt[0] = nx;
                            pt[1] = ny;
                            changed = true;
                        }
                    }
                    if resp.drag_stopped() {
                        dlg.active_curve_pt = None;
                    }
                    if resp.secondary_clicked() && points.len() > 2 {
                        points.pop();
                        changed = true;
                    }

                    for pt in points.iter() {
                        let s = pos2(
                            rect.min.x + pt[0] * rect.width(),
                            rect.max.y - pt[1] * rect.height(),
                        );
                        p.circle_filled(s, 4.0, Color32::WHITE);
                        p.circle_stroke(s, 4.0, Stroke::new(1.0, Color32::BLACK));
                    }

                    ui.horizontal(|ui| {
                        ui.weak("Click/Drag points • Right-click removes last");
                        if ui.small_button("Reset").clicked() {
                            *points = vec![[0.0, 0.0], [1.0, 1.0]];
                            changed = true;
                        }
                    });
                }
                AdjustmentOp::Exposure {
                    exposure,
                    offset,
                    gamma,
                } => {
                    changed |= ui
                        .add(egui::Slider::new(exposure, -4.0..=4.0).text("Exposure EV"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(offset, -0.5..=0.5).text("Offset"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(gamma, 0.1..=5.0).text("Gamma"))
                        .changed();
                }
                AdjustmentOp::HueSaturation {
                    hue_deg,
                    saturation,
                    lightness,
                } => {
                    changed |= ui
                        .add(
                            egui::Slider::new(hue_deg, -180.0..=180.0)
                                .text("Hue")
                                .suffix("°"),
                        )
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(saturation, -1.0..=1.0).text("Saturation"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(lightness, -1.0..=1.0).text("Lightness"))
                        .changed();
                }
                AdjustmentOp::ColorBalance {
                    cyan_red,
                    magenta_green,
                    yellow_blue,
                } => {
                    changed |= ui
                        .add(egui::Slider::new(cyan_red, -1.0..=1.0).text("Cyan / Red"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(magenta_green, -1.0..=1.0).text("Magenta / Green"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(yellow_blue, -1.0..=1.0).text("Yellow / Blue"))
                        .changed();
                }
                AdjustmentOp::Vibrance {
                    vibrance,
                    saturation,
                } => {
                    changed |= ui
                        .add(egui::Slider::new(vibrance, -1.0..=1.0).text("Vibrance"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(saturation, -1.0..=1.0).text("Saturation"))
                        .changed();
                }
                AdjustmentOp::BlackAndWhite { r, g, b } => {
                    changed |= ui
                        .add(egui::Slider::new(r, 0.0..=2.0).text("Red Weight"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(g, 0.0..=2.0).text("Green Weight"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(b, 0.0..=2.0).text("Blue Weight"))
                        .changed();
                }
                AdjustmentOp::Threshold { level } => {
                    let mut v = *level as i32;
                    if ui
                        .add(egui::Slider::new(&mut v, 0..=255).text("Threshold"))
                        .changed()
                    {
                        *level = v as u8;
                        changed = true;
                    }
                }
                AdjustmentOp::Posterize { levels } => {
                    let mut v = *levels as i32;
                    if ui
                        .add(egui::Slider::new(&mut v, 2..=32).text("Levels"))
                        .changed()
                    {
                        *levels = v as u8;
                        changed = true;
                    }
                }
                AdjustmentOp::PhotoFilter {
                    color,
                    density,
                    preserve_luminosity,
                } => {
                    ui.horizontal(|ui| {
                        ui.label("Filter Color:");
                        changed |= ui.color_edit_button_srgb(color).changed();
                    });
                    changed |= ui
                        .add(egui::Slider::new(density, 0.0..=1.0).text("Density"))
                        .changed();
                    changed |= ui
                        .checkbox(preserve_luminosity, "Preserve Luminosity")
                        .changed();
                }
                AdjustmentOp::ChannelMixer {
                    rr,
                    rg,
                    rb,
                    gr,
                    gg,
                    gb,
                    br,
                    bg,
                    bb,
                    monochrome,
                } => {
                    ui.spacing_mut().slider_width = 64.0;
                    egui::Grid::new("channel_mixer_grid")
                        .num_columns(4)
                        .spacing([6.0, 4.0])
                        .show(ui, |ui| {
                            ui.weak("Output");
                            ui.weak("Red");
                            ui.weak("Green");
                            ui.weak("Blue");
                            ui.end_row();
                            ui.label("Red");
                            changed |= ui.add(egui::Slider::new(rr, -2.0..=2.0)).changed();
                            changed |= ui.add(egui::Slider::new(rg, -2.0..=2.0)).changed();
                            changed |= ui.add(egui::Slider::new(rb, -2.0..=2.0)).changed();
                            ui.end_row();
                            ui.label("Green");
                            changed |= ui.add(egui::Slider::new(gr, -2.0..=2.0)).changed();
                            changed |= ui.add(egui::Slider::new(gg, -2.0..=2.0)).changed();
                            changed |= ui.add(egui::Slider::new(gb, -2.0..=2.0)).changed();
                            ui.end_row();
                            ui.label("Blue");
                            changed |= ui.add(egui::Slider::new(br, -2.0..=2.0)).changed();
                            changed |= ui.add(egui::Slider::new(bg, -2.0..=2.0)).changed();
                            changed |= ui.add(egui::Slider::new(bb, -2.0..=2.0)).changed();
                            ui.end_row();
                        });
                    changed |= ui.checkbox(monochrome, "Monochrome").changed();
                    if ui.small_button("Reset to RGB").clicked() {
                        *rr = 1.0;
                        *rg = 0.0;
                        *rb = 0.0;
                        *gr = 0.0;
                        *gg = 1.0;
                        *gb = 0.0;
                        *br = 0.0;
                        *bg = 0.0;
                        *bb = 1.0;
                        *monochrome = false;
                        changed = true;
                    }
                }
                AdjustmentOp::GradientMap {
                    shadow,
                    mid,
                    highlight,
                    mid_pos,
                } => {
                    ui.horizontal(|ui| {
                        ui.label("Shadow:");
                        changed |= ui.color_edit_button_srgb(shadow).changed();
                        ui.label("Mid:");
                        changed |= ui.color_edit_button_srgb(mid).changed();
                        ui.label("Highlight:");
                        changed |= ui.color_edit_button_srgb(highlight).changed();
                    });
                    changed |= ui
                        .add(egui::Slider::new(mid_pos, 0.05..=0.95).text("Midpoint"))
                        .changed();
                }
                AdjustmentOp::ShadowsHighlights {
                    shadows,
                    highlights,
                    tonal_width,
                } => {
                    changed |= ui
                        .add(egui::Slider::new(shadows, -1.0..=1.0).text("Shadows"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(highlights, -1.0..=1.0).text("Highlights"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(tonal_width, 0.1..=1.0).text("Tonal Width"))
                        .changed();
                }
                AdjustmentOp::Invert | AdjustmentOp::Desaturate => {
                    ui.label("Instant preview active.");
                }
            }

            if changed {
                match &dlg.mode {
                    AdjustmentDialogMode::Destructive {
                        layer_id,
                        base_tiles,
                    } => apply_adjustment_preview(doc, *layer_id, base_tiles, &dlg.op),
                    AdjustmentDialogMode::ExistingLayer { layer_id, .. } => {
                        doc.set_adjustment_op_live(*layer_id, dlg.op.clone());
                    }
                    AdjustmentDialogMode::NewLayer => {}
                }
            }

            ui.separator();
            ui.horizontal(|ui| {
                if (destructive || existing) && ui.button("OK").clicked() {
                    ok_clicked = true;
                }
                if !existing
                    && ui
                        .button("Layer")
                        .on_hover_text("Create a non-destructive adjustment layer")
                        .clicked()
                {
                    new_layer_clicked = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel_clicked = true;
                }
            });
        });

    if new_layer_clicked {
        if let AdjustmentDialogMode::Destructive {
            layer_id,
            base_tiles,
        } = &dlg.mode
        {
            restore_base_tiles(doc, *layer_id, base_tiles.clone());
        }
        doc.add_adjustment_layer(dlg.op);
    } else if ok_clicked {
        match &dlg.mode {
            AdjustmentDialogMode::Destructive {
                layer_id,
                base_tiles,
            } => {
                restore_base_tiles(doc, *layer_id, base_tiles.clone());
                if apply_adjustment_commit(doc, *layer_id, &dlg.op) {
                    recorded = Some(RecipeStep::adjustment(dlg.op.clone()));
                }
            }
            AdjustmentDialogMode::ExistingLayer { layer_id, original } => {
                doc.commit_adjustment_op(*layer_id, original);
            }
            AdjustmentDialogMode::NewLayer => {}
        }
    } else if cancel_clicked || !open {
        match &dlg.mode {
            AdjustmentDialogMode::Destructive {
                layer_id,
                base_tiles,
            } => restore_base_tiles(doc, *layer_id, base_tiles.clone()),
            AdjustmentDialogMode::ExistingLayer { layer_id, original } => {
                doc.set_adjustment_op_live(*layer_id, original.clone());
            }
            AdjustmentDialogMode::NewLayer => {}
        }
    } else {
        *dlg_slot = Some(dlg);
    }
    recorded
}

pub enum FilterDialogMode {
    Destructive {
        layer_id: LayerId,
        base_tiles: TileGrid,
    },
    NewLayer,
    ExistingLayer {
        layer_id: LayerId,
        original: FilterOp,
    },
}

pub struct FilterDialog {
    pub mode: FilterDialogMode,
    pub op: FilterOp,
}

impl FilterDialog {
    /// Opens on the active layer: destructive preview when it is a raster layer, otherwise a
    /// dialog whose "Layer" button creates a non-destructive filter layer.
    pub fn open(doc: &mut CanvasDoc, op: FilterOp) -> Option<Self> {
        let layer_id = doc.active_layer_id;
        if let Some(base_tiles) = doc
            .layer(layer_id)
            .and_then(|l| l.as_raster())
            .map(|r| r.tiles.clone())
        {
            apply_filter_preview(doc, layer_id, &base_tiles, op);
            Some(Self {
                mode: FilterDialogMode::Destructive {
                    layer_id,
                    base_tiles,
                },
                op,
            })
        } else {
            Some(Self {
                mode: FilterDialogMode::NewLayer,
                op,
            })
        }
    }

    /// Opens the parameter editor for an existing filter layer.
    ///
    /// Global-geometry filters read the whole frame, so previewing their sliders at proxy
    /// resolution keeps large documents interactive; the dialog renders full resolution again
    /// when it closes, and that is the only result that is ever committed.
    pub fn open_existing(doc: &mut CanvasDoc, layer_id: LayerId) -> Option<Self> {
        let op = *doc.layer(layer_id)?.as_filter()?;
        if op.needs_full_frame() {
            doc.begin_filter_preview();
        }
        Some(Self {
            mode: FilterDialogMode::ExistingLayer {
                layer_id,
                original: op,
            },
            op,
        })
    }
}

/// Shows the filter dialog and returns the step to record for an Actions recipe.
///
/// Only a destructive OK is recorded. Creating or editing a non-destructive filter layer is
/// not, because a batch document has no matching layer ids to replay against.
pub fn show_filter_modal(
    ctx: &egui::Context,
    doc: &mut CanvasDoc,
    dlg_slot: &mut Option<FilterDialog>,
) -> Option<RecipeStep> {
    let mut dlg = dlg_slot.take()?;
    let mut recorded = None;
    let mut open = true;
    let mut ok_clicked = false;
    let mut new_layer_clicked = false;
    let mut cancel_clicked = false;
    let mut changed = false;
    let destructive = matches!(dlg.mode, FilterDialogMode::Destructive { .. });
    let existing = matches!(dlg.mode, FilterDialogMode::ExistingLayer { .. });

    egui::Window::new(dlg.op.label())
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            match &mut dlg.op {
                FilterOp::GaussianBlur { radius } => {
                    changed |= ui
                        .add(
                            egui::Slider::new(radius, 0.5..=25.0)
                                .text("Radius")
                                .suffix(" px"),
                        )
                        .changed();
                }
                FilterOp::BoxBlur { radius } => {
                    let mut r = *radius as i32;
                    if ui
                        .add(
                            egui::Slider::new(&mut r, 1..=25)
                                .text("Radius")
                                .suffix(" px"),
                        )
                        .changed()
                    {
                        *radius = r as u32;
                        changed = true;
                    }
                }
                FilterOp::MotionBlur {
                    angle_deg,
                    distance,
                } => {
                    changed |= ui
                        .add(
                            egui::Slider::new(angle_deg, -180.0..=180.0)
                                .text("Angle")
                                .suffix("°"),
                        )
                        .changed();
                    changed |= ui
                        .add(
                            egui::Slider::new(distance, 1.0..=60.0)
                                .text("Distance")
                                .suffix(" px"),
                        )
                        .changed();
                }
                FilterOp::RadialBlur { amount, spin } => {
                    changed |= ui
                        .add(egui::Slider::new(amount, 0.0..=1.0).text("Amount"))
                        .changed();
                    changed |= ui.checkbox(spin, "Spin (Unchecked = Zoom)").changed();
                }
                FilterOp::UnsharpMask {
                    amount,
                    radius,
                    threshold,
                } => {
                    changed |= ui
                        .add(egui::Slider::new(amount, 0.1..=4.0).text("Amount"))
                        .changed();
                    changed |= ui
                        .add(
                            egui::Slider::new(radius, 0.5..=15.0)
                                .text("Radius")
                                .suffix(" px"),
                        )
                        .changed();
                    let mut th = *threshold as i32;
                    if ui
                        .add(egui::Slider::new(&mut th, 0..=128).text("Threshold"))
                        .changed()
                    {
                        *threshold = th as u8;
                        changed = true;
                    }
                }
                FilterOp::HighPass { radius } => {
                    changed |= ui
                        .add(
                            egui::Slider::new(radius, 0.5..=30.0)
                                .text("Radius")
                                .suffix(" px"),
                        )
                        .changed();
                }
                FilterOp::AddNoise {
                    amount, monochrome, ..
                } => {
                    changed |= ui
                        .add(egui::Slider::new(amount, 0.0..=1.0).text("Amount"))
                        .changed();
                    changed |= ui.checkbox(monochrome, "Monochrome").changed();
                }
                FilterOp::Median { radius } => {
                    let mut r = *radius as i32;
                    if ui
                        .add(
                            egui::Slider::new(&mut r, 1..=6)
                                .text("Radius")
                                .suffix(" px"),
                        )
                        .changed()
                    {
                        *radius = r as u32;
                        changed = true;
                    }
                }
                FilterOp::PixelateMosaic { cell_size } => {
                    let mut c = *cell_size as i32;
                    if ui
                        .add(
                            egui::Slider::new(&mut c, 2..=64)
                                .text("Cell Size")
                                .suffix(" px"),
                        )
                        .changed()
                    {
                        *cell_size = c as u32;
                        changed = true;
                    }
                }
                FilterOp::Emboss {
                    angle_deg,
                    height,
                    amount,
                } => {
                    changed |= ui
                        .add(
                            egui::Slider::new(angle_deg, -180.0..=180.0)
                                .text("Angle")
                                .suffix("°"),
                        )
                        .changed();
                    let mut h = *height as i32;
                    if ui
                        .add(
                            egui::Slider::new(&mut h, 1..=10)
                                .text("Height")
                                .suffix(" px"),
                        )
                        .changed()
                    {
                        *height = h as u32;
                        changed = true;
                    }
                    changed |= ui
                        .add(egui::Slider::new(amount, 0.2..=4.0).text("Amount"))
                        .changed();
                }
                FilterOp::Vignette { amount, midpoint } => {
                    changed |= ui
                        .add(egui::Slider::new(amount, -1.0..=1.0).text("Amount"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(midpoint, 0.1..=0.95).text("Midpoint"))
                        .changed();
                }
                FilterOp::Sharpen { amount } => {
                    changed |= ui
                        .add(egui::Slider::new(amount, 0.0..=5.0).text("Amount"))
                        .changed();
                }
                FilterOp::SharpenEdges => {
                    ui.label("Focuses sharpening on detected edges.");
                }
                FilterOp::FindEdges => {
                    ui.label("Traces luminance edges as dark lines on white.");
                }
                FilterOp::ReduceNoise { strength } => {
                    changed |= ui
                        .add(egui::Slider::new(strength, 0.0..=1.0).text("Strength"))
                        .changed();
                }
                FilterOp::Solarize { threshold } => {
                    let mut v = *threshold as i32;
                    if ui
                        .add(egui::Slider::new(&mut v, 0..=255).text("Threshold"))
                        .changed()
                    {
                        *threshold = v as u8;
                        changed = true;
                    }
                }
                FilterOp::Pinch { amount } => {
                    changed |= ui
                        .add(egui::Slider::new(amount, -1.0..=1.0).text("Amount"))
                        .changed();
                }
                FilterOp::Twirl { angle_deg } => {
                    changed |= ui
                        .add(
                            egui::Slider::new(angle_deg, -720.0..=720.0)
                                .text("Angle")
                                .suffix("°"),
                        )
                        .changed();
                }
                FilterOp::Spherize { amount } => {
                    changed |= ui
                        .add(egui::Slider::new(amount, -1.0..=1.0).text("Amount"))
                        .changed();
                }
                FilterOp::Clouds { seed } | FilterOp::DifferenceClouds { seed } => {
                    let mut s = *seed as i32;
                    if ui
                        .add(egui::Slider::new(&mut s, 0..=9999).text("Seed"))
                        .changed()
                    {
                        *seed = s as u32;
                        changed = true;
                    }
                    if ui.small_button("Reroll Seed").clicked() {
                        *seed = seed.wrapping_add(1);
                        changed = true;
                    }
                }
            }

            if changed {
                match &dlg.mode {
                    FilterDialogMode::Destructive {
                        layer_id,
                        base_tiles,
                    } => apply_filter_preview(doc, *layer_id, base_tiles, dlg.op),
                    FilterDialogMode::ExistingLayer { layer_id, .. } => {
                        doc.set_filter_op_live(*layer_id, dlg.op);
                    }
                    FilterDialogMode::NewLayer => {}
                }
            }

            ui.separator();
            ui.horizontal(|ui| {
                if (destructive || existing) && ui.button("OK").clicked() {
                    ok_clicked = true;
                }
                if !existing
                    && ui
                        .button("Layer")
                        .on_hover_text("Create a non-destructive filter layer")
                        .clicked()
                {
                    new_layer_clicked = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel_clicked = true;
                }
            });
        });

    if new_layer_clicked {
        if let FilterDialogMode::Destructive {
            layer_id,
            base_tiles,
        } = &dlg.mode
        {
            restore_base_tiles(doc, *layer_id, base_tiles.clone());
        }
        doc.add_filter_layer(dlg.op);
        doc.end_filter_preview();
    } else if ok_clicked {
        match &dlg.mode {
            FilterDialogMode::Destructive {
                layer_id,
                base_tiles,
            } => {
                restore_base_tiles(doc, *layer_id, base_tiles.clone());
                if apply_filter_commit(doc, *layer_id, dlg.op) {
                    recorded = Some(RecipeStep::filter(dlg.op));
                }
            }
            FilterDialogMode::ExistingLayer { layer_id, original } => {
                doc.commit_filter_op(*layer_id, original);
            }
            FilterDialogMode::NewLayer => {}
        }
        doc.end_filter_preview();
    } else if cancel_clicked || !open {
        match &dlg.mode {
            FilterDialogMode::Destructive {
                layer_id,
                base_tiles,
            } => restore_base_tiles(doc, *layer_id, base_tiles.clone()),
            FilterDialogMode::ExistingLayer { layer_id, original } => {
                doc.set_filter_op_live(*layer_id, *original);
            }
            FilterDialogMode::NewLayer => {}
        }
        doc.end_filter_preview();
    } else {
        *dlg_slot = Some(dlg);
    }
    recorded
}

pub struct ImageSizeDialog {
    pub width: u32,
    pub height: u32,
    pub aspect: f32,
    pub lock_aspect: bool,
    pub filter: ResampleFilter,
}

impl ImageSizeDialog {
    pub fn open(doc: &CanvasDoc) -> Self {
        Self {
            width: doc.width,
            height: doc.height,
            aspect: (doc.width as f32 / doc.height.max(1) as f32).max(0.01),
            lock_aspect: true,
            filter: ResampleFilter::Lanczos3,
        }
    }
}

/// Shows the Image Size dialog and returns the resize step to record for an Actions recipe.
pub fn show_image_size_modal(
    ctx: &egui::Context,
    doc: &mut CanvasDoc,
    dlg_slot: &mut Option<ImageSizeDialog>,
) -> Option<RecipeStep> {
    let mut dlg = dlg_slot.take()?;
    let mut open = true;
    let mut ok = false;
    let mut cancel = false;

    egui::Window::new("Image Size")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Width:");
                if ui
                    .add(
                        egui::DragValue::new(&mut dlg.width)
                            .range(1..=16384)
                            .suffix(" px"),
                    )
                    .changed()
                    && dlg.lock_aspect
                {
                    dlg.height = ((dlg.width as f32 / dlg.aspect).round() as u32).clamp(1, 16384);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Height:");
                if ui
                    .add(
                        egui::DragValue::new(&mut dlg.height)
                            .range(1..=16384)
                            .suffix(" px"),
                    )
                    .changed()
                    && dlg.lock_aspect
                {
                    dlg.width = ((dlg.height as f32 * dlg.aspect).round() as u32).clamp(1, 16384);
                }
            });
            ui.checkbox(&mut dlg.lock_aspect, "Constrain Proportions");
            ui.horizontal(|ui| {
                ui.label("Resample:");
                egui::ComboBox::from_id_salt("img_size_filter")
                    .selected_text(dlg.filter.label())
                    .show_ui(ui, |ui| {
                        for f in [
                            ResampleFilter::Lanczos3,
                            ResampleFilter::Bicubic,
                            ResampleFilter::Nearest,
                        ] {
                            ui.selectable_value(&mut dlg.filter, f, f.label());
                        }
                    });
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

    if ok {
        if doc.resize_image(dlg.width, dlg.height, dlg.filter) {
            return Some(RecipeStep::resize_image(dlg.width, dlg.height, dlg.filter));
        }
    } else if !cancel && open {
        *dlg_slot = Some(dlg);
    }
    None
}

pub struct CanvasSizeDialog {
    pub width: u32,
    pub height: u32,
    pub anchor: Anchor9,
}

impl CanvasSizeDialog {
    pub fn open(doc: &CanvasDoc) -> Self {
        Self {
            width: doc.width,
            height: doc.height,
            anchor: Anchor9::Center,
        }
    }
}

pub fn show_canvas_size_modal(
    ctx: &egui::Context,
    doc: &mut CanvasDoc,
    dlg_slot: &mut Option<CanvasSizeDialog>,
) {
    let Some(mut dlg) = dlg_slot.take() else {
        return;
    };
    let mut open = true;
    let mut ok = false;
    let mut cancel = false;

    egui::Window::new("Canvas Size")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Width:");
                ui.add(
                    egui::DragValue::new(&mut dlg.width)
                        .range(1..=16384)
                        .suffix(" px"),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Height:");
                ui.add(
                    egui::DragValue::new(&mut dlg.height)
                        .range(1..=16384)
                        .suffix(" px"),
                );
            });
            ui.add_space(4.0);
            ui.label("Anchor:");
            egui::Grid::new("canvas_anchor_grid")
                .spacing([4.0, 4.0])
                .show(ui, |ui| {
                    for row in Anchor9::ALL_ROWS {
                        for anc in row {
                            let lbl = if dlg.anchor == anc { "●" } else { "□" };
                            if ui.selectable_label(dlg.anchor == anc, lbl).clicked() {
                                dlg.anchor = anc;
                            }
                        }
                        ui.end_row();
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

    if ok {
        doc.resize_canvas(dlg.width, dlg.height, dlg.anchor);
    } else if !cancel && open {
        *dlg_slot = Some(dlg);
    }
}

pub struct SelectionFillDialog {
    pub color: [u8; 4],
    pub opacity: f32,
}

impl SelectionFillDialog {
    pub fn open(doc: &CanvasDoc) -> Self {
        Self {
            color: doc.foreground.to_array(),
            opacity: 1.0,
        }
    }
}

pub fn show_fill_modal(
    ctx: &egui::Context,
    doc: &mut CanvasDoc,
    dlg_slot: &mut Option<SelectionFillDialog>,
) {
    let Some(mut dlg) = dlg_slot.take() else {
        return;
    };
    let mut open = true;
    let mut ok = false;
    let mut cancel = false;

    egui::Window::new("Fill Selection")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("FG").clicked() {
                    dlg.color = doc.foreground.to_array();
                }
                if ui.button("BG").clicked() {
                    dlg.color = doc.background.to_array();
                }
                ui.color_edit_button_srgba_unmultiplied(&mut dlg.color);
            });
            pct_slider(ui, "Opacity", &mut dlg.opacity);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

    if ok {
        let color = ColorRgba8::from_array(dlg.color);
        if doc.paint_target == PaintTarget::LayerMask {
            doc.fill_selected_mask(color, dlg.opacity);
        } else {
            doc.fill_selection(color, dlg.opacity);
        }
    } else if !cancel && open {
        *dlg_slot = Some(dlg);
    }
}

pub struct SelectionStrokeDialog {
    pub color: [u8; 4],
    pub width: u32,
    pub opacity: f32,
}

impl SelectionStrokeDialog {
    pub fn open(doc: &CanvasDoc) -> Self {
        Self {
            color: doc.foreground.to_array(),
            width: 3,
            opacity: 1.0,
        }
    }
}

pub fn show_stroke_modal(
    ctx: &egui::Context,
    doc: &mut CanvasDoc,
    dlg_slot: &mut Option<SelectionStrokeDialog>,
) {
    let Some(mut dlg) = dlg_slot.take() else {
        return;
    };
    let mut open = true;
    let mut ok = false;
    let mut cancel = false;

    egui::Window::new("Stroke Selection")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Width:");
                ui.add(
                    egui::DragValue::new(&mut dlg.width)
                        .range(1..=100)
                        .suffix(" px"),
                );
                ui.color_edit_button_srgba_unmultiplied(&mut dlg.color);
            });
            pct_slider(ui, "Opacity", &mut dlg.opacity);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

    if ok {
        doc.stroke_selection(ColorRgba8::from_array(dlg.color), dlg.width, dlg.opacity);
    } else if !cancel && open {
        *dlg_slot = Some(dlg);
    }
}

/// Identifies the exact options a size estimate belongs to, so a stale worker result is ignored.
type PreviewKey = (ExportOptions, u32, u64);

struct PreviewJob {
    key: PreviewKey,
    rx: Receiver<Result<usize, String>>,
}

struct ExportJob {
    path: PathBuf,
    /// `(result, output width, output height)` from the worker.
    rx: Receiver<(Result<(), String>, u32, u32)>,
}

pub struct ExportDialog {
    pub opts: ExportOptions,
    cached_size_bytes: usize,
    recipe_name: String,
    max_long_edge: u32,
    preview_key: PreviewKey,
    preview_dirty: bool,
    preview_job: Option<PreviewJob>,
    export_job: Option<ExportJob>,
}

impl ExportDialog {
    pub fn open(doc: &CanvasDoc, opts: ExportOptions) -> Self {
        Self {
            opts,
            cached_size_bytes: 0,
            recipe_name: String::new(),
            max_long_edge: 0,
            preview_key: (opts, 0, doc.history.revision()),
            preview_dirty: true,
            preview_job: None,
            export_job: None,
        }
    }
}

fn spawn_preview_job(
    doc: &CanvasDoc,
    opts: ExportOptions,
    edge: u32,
    key: PreviewKey,
) -> PreviewJob {
    let (tx, rx) = mpsc::channel();
    let doc = doc.clone();
    thread::Builder::new()
        .name("imagebear-export-preview".to_string())
        .spawn(move || {
            let export_doc = sized_export_doc(&doc, opts.format, edge);
            let result = encode_export_bytes(&export_doc, opts).map(|bytes| bytes.len());
            let _ = tx.send(result);
        })
        .expect("spawn export preview worker");
    PreviewJob { key, rx }
}

fn spawn_export_job(doc: &CanvasDoc, path: PathBuf, opts: ExportOptions, edge: u32) -> ExportJob {
    let (tx, rx) = mpsc::channel();
    let doc = doc.clone();
    let worker_path = path.clone();
    thread::Builder::new()
        .name("imagebear-export".to_string())
        .spawn(move || {
            let export_doc = sized_export_doc(&doc, opts.format, edge);
            let result = export_document_to_file(&export_doc, &worker_path, opts);
            let _ = tx.send((result, export_doc.width, export_doc.height));
        })
        .expect("spawn export worker");
    ExportJob { path, rx }
}

/// Output dimensions after fitting the longest edge, preserving aspect ratio.
fn scaled_export_size(doc: &CanvasDoc, max_long_edge: u32) -> (u32, u32) {
    let longest = doc.width.max(doc.height);
    if max_long_edge == 0 || max_long_edge >= longest {
        return (doc.width, doc.height);
    }
    let scale = max_long_edge as f32 / longest as f32;
    (
        ((doc.width as f32 * scale).round() as u32).max(1),
        ((doc.height as f32 * scale).round() as u32).max(1),
    )
}

/// A resized copy for raster export; layered/vector formats keep their native size.
fn sized_export_doc(doc: &CanvasDoc, format: ExportFormat, max_long_edge: u32) -> CanvasDoc {
    let (width, height) = scaled_export_size(doc, max_long_edge);
    let mut copy = doc.clone();
    if (width, height) != (doc.width, doc.height)
        && !matches!(
            format,
            ExportFormat::Psd | ExportFormat::Rpsd | ExportFormat::Svg
        )
    {
        copy.resize_image(width, height, ResampleFilter::Lanczos3);
    }
    copy
}

pub fn show_export_modal(
    ctx: &egui::Context,
    doc: &CanvasDoc,
    dlg_slot: &mut Option<ExportDialog>,
    status_message: &mut Option<String>,
    preferences: &mut Preferences,
) {
    let Some(mut dlg) = dlg_slot.take() else {
        return;
    };
    let mut open = true;
    let mut cancel = false;
    let mut save_done = false;

    // Finish a background estimate, then start the newest one if the options changed.
    let mut finished_preview = None;
    if let Some(job) = &dlg.preview_job {
        match job.rx.try_recv() {
            Ok(result) => finished_preview = Some((job.key, result)),
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            Err(TryRecvError::Disconnected) => {
                finished_preview = Some((job.key, Err("preview worker stopped".to_string())))
            }
        }
    }
    if let Some((key, result)) = finished_preview {
        dlg.preview_job = None;
        if key == dlg.preview_key {
            match result {
                Ok(bytes) => dlg.cached_size_bytes = bytes,
                Err(err) => *status_message = Some(format!("Export preview failed: {err}")),
            }
            dlg.preview_dirty = false;
        } else {
            dlg.preview_dirty = true;
        }
    }
    let key = (dlg.opts, dlg.max_long_edge, doc.history.revision());
    if key != dlg.preview_key {
        dlg.preview_key = key;
        dlg.preview_dirty = true;
    }
    if dlg.preview_dirty && dlg.preview_job.is_none() {
        dlg.preview_job = Some(spawn_preview_job(doc, dlg.opts, dlg.max_long_edge, key));
        dlg.preview_dirty = false;
    }

    // Finish a background export; the modal stays open until the file is actually written.
    if let Some(job) = &dlg.export_job {
        match job.rx.try_recv() {
            Ok((result, width, height)) => {
                let path = job.path.clone();
                dlg.export_job = None;
                match result {
                    Ok(()) => {
                        if preferences.set_export_options(dlg.opts) {
                            preferences.save();
                        }
                        let bytes = std::fs::metadata(&path)
                            .map(|meta| meta.len())
                            .unwrap_or(dlg.cached_size_bytes as u64);
                        *status_message = Some(format!(
                            "Exported {} ({} × {}, {:.1} KB)",
                            path.display(),
                            width,
                            height,
                            bytes as f32 / 1024.0
                        ));
                        save_done = true;
                    }
                    Err(err) => *status_message = Some(format!("Export failed: {err}")),
                }
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            Err(TryRecvError::Disconnected) => {
                dlg.export_job = None;
                *status_message = Some("Export failed: worker stopped unexpectedly".to_string());
            }
        }
    }
    if save_done {
        return;
    }

    egui::Window::new("Export As")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Format:");
                egui::ComboBox::from_id_salt("export_format_combo")
                    .width(210.0)
                    .selected_text(dlg.opts.format.label())
                    .show_ui(ui, |ui| {
                        for fmt in ExportFormat::ALL {
                            ui.selectable_value(&mut dlg.opts.format, fmt, fmt.label());
                        }
                    });
            });

            if dlg.opts.format == ExportFormat::Jpeg {
                let mut q = dlg.opts.jpeg_quality as i32;
                if ui
                    .add(egui::Slider::new(&mut q, 1..=100).text("JPEG Quality"))
                    .changed()
                {
                    dlg.opts.jpeg_quality = q as u8;
                }
                let mut matte = dlg.opts.jpeg_matte.to_array();
                ui.horizontal(|ui| {
                    ui.label("Matte Background:");
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut matte)
                        .changed()
                    {
                        dlg.opts.jpeg_matte = ColorRgba8::from_array(matte);
                    }
                });
            }

            ui.horizontal(|ui| {
                ui.label("Recipe:");
                let selected = if dlg.recipe_name.is_empty() {
                    "Custom".to_string()
                } else {
                    dlg.recipe_name.clone()
                };
                egui::ComboBox::from_id_salt("export_recipe_combo")
                    .width(150.0)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for recipe in preferences.export_recipes() {
                            if ui
                                .selectable_label(dlg.recipe_name == recipe.name, &recipe.name)
                                .clicked()
                            {
                                dlg.opts = recipe.options;
                                dlg.max_long_edge = recipe.max_long_edge;
                                dlg.recipe_name = recipe.name.clone();
                            }
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Resize long edge:");
                let mut edge = dlg.max_long_edge;
                if ui
                    .add(
                        egui::DragValue::new(&mut edge)
                            .range(0..=16_384)
                            .speed(4.0)
                            .suffix(" px"),
                    )
                    .changed()
                {
                    dlg.max_long_edge = edge;
                }
                let (width, height) = scaled_export_size(doc, dlg.max_long_edge);
                ui.label(
                    egui::RichText::new(format!("{width} × {height} px"))
                        .small()
                        .color(THEME_TEXT_MUTED),
                );
            });
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut dlg.recipe_name)
                        .hint_text("Recipe name")
                        .desired_width(140.0),
                );
                if ui.button("Save recipe").clicked() {
                    let name = if dlg.recipe_name.trim().is_empty() {
                        "My Export".to_string()
                    } else {
                        dlg.recipe_name.trim().to_string()
                    };
                    dlg.recipe_name = name.clone();
                    preferences.save_export_recipe(ExportRecipe {
                        name,
                        options: dlg.opts,
                        max_long_edge: dlg.max_long_edge,
                    });
                    preferences.save();
                }
                let exists = !dlg.recipe_name.is_empty()
                    && preferences
                        .export_recipes()
                        .iter()
                        .any(|recipe| recipe.name == dlg.recipe_name);
                if exists && ui.button("Delete recipe").clicked() {
                    preferences.remove_export_recipe(&dlg.recipe_name);
                    preferences.save();
                    dlg.recipe_name.clear();
                }
            });

            ui.label(
                egui::RichText::new(
                    "XMP, EXIF, and IPTC metadata are not copied. ICC profiles are preserved where supported.",
                )
                .small()
                .color(THEME_TEXT_MUTED),
            );

            let previewing = dlg.preview_job.is_some() || dlg.preview_dirty;
            if dlg.cached_size_bytes == 0 && previewing {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Estimating file size…").color(THEME_TEXT_MUTED));
                });
            } else {
                let kb = dlg.cached_size_bytes as f32 / 1024.0;
                let suffix = if previewing { " (updating…)" } else { "" };
                ui.label(
                    egui::RichText::new(format!("Estimated file size: {:.1} KB{suffix}", kb))
                        .color(THEME_TEXT_MUTED),
                );
            }
            if dlg.export_job.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        egui::RichText::new("Exporting in the background…").color(THEME_TEXT_MUTED),
                    );
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                let exporting = dlg.export_job.is_some();
                if ui
                    .add_enabled(!exporting, egui::Button::new("Export..."))
                    .clicked()
                {
                    let ext = dlg.opts.format.extension();
                    let base = doc
                        .name
                        .rsplit_once('.')
                        .map_or(doc.name.as_str(), |(stem, _)| stem);
                    let mut dialog = rfd::FileDialog::new()
                        .set_file_name(format!("{base}.{ext}"))
                        .add_filter(dlg.opts.format.label(), &[ext]);
                    if let Some(folder) = preferences.last_folder() {
                        dialog = dialog.set_directory(folder);
                    }
                    if let Some(path) = dialog.save_file() {
                        if preferences.remember_file_path(&path) {
                            preferences.save();
                        }
                        dlg.export_job = Some(spawn_export_job(
                            doc,
                            path.clone(),
                            dlg.opts,
                            dlg.max_long_edge,
                        ));
                        *status_message = Some(format!("Exporting {}…", path.display()));
                    }
                }
                if ui
                    .add_enabled(!exporting, egui::Button::new("Cancel"))
                    .clicked()
                {
                    cancel = true;
                }
            });
        });

    // A running write owns the dialog until it finishes, even if the title-bar X was clicked.
    if dlg.export_job.is_some() {
        open = true;
        cancel = false;
    }
    if !save_done && !cancel && open {
        *dlg_slot = Some(dlg);
    }
}

fn restore_base_tiles(doc: &mut CanvasDoc, layer_id: LayerId, base: TileGrid) {
    if let Some(layer) = doc.layer_mut(layer_id)
        && let Some(r) = layer.as_raster_mut()
    {
        r.tiles = base;
        doc.dirty.mark_full();
    }
}

fn pct_slider(ui: &mut egui::Ui, label: &str, val: &mut f32) -> bool {
    let mut pct = *val * 100.0;
    if ui
        .add(
            egui::Slider::new(&mut pct, 0.0..=100.0)
                .text(label)
                .fixed_decimals(0)
                .suffix("%"),
        )
        .changed()
    {
        *val = (pct / 100.0).clamp(0.0, 1.0);
        true
    } else {
        false
    }
}

fn u8_slider(ui: &mut egui::Ui, label: &str, val: &mut u8) -> bool {
    let mut v = *val as i32;
    if ui
        .add(egui::Slider::new(&mut v, 0..=255).text(label))
        .changed()
    {
        *val = v.clamp(0, 255) as u8;
        true
    } else {
        false
    }
}

fn draw_histogram(ui: &mut egui::Ui, bins: &[u32; 256]) {
    let (rect, _) = ui.allocate_exact_size(vec2(256.0, 56.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 2.0, Color32::from_rgb(30, 30, 30));
    let peak = bins.iter().copied().max().unwrap_or(1).max(1) as f32;
    for (i, &cnt) in bins.iter().enumerate() {
        if cnt == 0 {
            continue;
        }
        let x = rect.min.x + i as f32;
        let bh = (cnt as f32 / peak) * (rect.height() - 4.0);
        p.line_segment(
            [pos2(x, rect.max.y - 1.0), pos2(x, rect.max.y - 1.0 - bh)],
            Stroke::new(1.0, THEME_TEXT),
        );
    }
}

#[cfg(test)]
mod export_dialog_tests {
    use super::*;

    #[test]
    fn scaled_export_size_fits_the_long_edge_and_keeps_aspect() {
        let doc = CanvasDoc::new_blank("test", 400, 200, None);
        assert_eq!(scaled_export_size(&doc, 0), (400, 200));
        assert_eq!(scaled_export_size(&doc, 10_000), (400, 200));
        assert_eq!(scaled_export_size(&doc, 100), (100, 50));
        assert_eq!(scaled_export_size(&doc, 1), (1, 1));
    }

    #[test]
    fn resized_copy_is_only_made_for_raster_formats() {
        let doc = CanvasDoc::new_blank("test", 400, 200, None);
        let png = sized_export_doc(&doc, ExportFormat::Png, 100);
        assert_eq!((png.width, png.height), (100, 50));
        let psd = sized_export_doc(&doc, ExportFormat::Psd, 100);
        assert_eq!((psd.width, psd.height), (400, 200));
    }

    #[test]
    fn opening_the_dialog_defers_encoding() {
        let doc = CanvasDoc::new_blank("test", 32, 32, None);
        let dlg = ExportDialog::open(&doc, ExportOptions::default());
        assert_eq!(dlg.cached_size_bytes, 0);
        assert!(dlg.preview_dirty);
        assert!(dlg.preview_job.is_none());
        assert!(dlg.export_job.is_none());
    }

    #[test]
    fn background_export_finishes_and_writes_the_file() {
        let doc = CanvasDoc::new_blank("test", 8, 8, Some(ColorRgba8::WHITE));
        let path = std::env::temp_dir().join(format!(
            "imagebear-export-test-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let job = spawn_export_job(&doc, path.clone(), ExportOptions::default(), 0);
        let mut finished = None;
        for _ in 0..200 {
            match job.rx.try_recv() {
                Ok(result) => {
                    finished = Some(result);
                    break;
                }
                Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(10)),
                Err(TryRecvError::Disconnected) => break,
            }
        }
        let (result, width, height) = finished.expect("background export finished");
        assert!(result.is_ok(), "{result:?}");
        assert_eq!((width, height), (8, 8));
        assert!(path.is_file());
        let _ = std::fs::remove_file(path);
    }
}
