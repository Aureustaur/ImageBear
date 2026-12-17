//! Context-sensitive top Tool Options Bar.

use std::sync::OnceLock;

use editor_core::{
    BUILTIN_BRUSH_PRESETS, BackgroundEraserLimits, BackgroundEraserSampling,
    BackgroundEraserSettings, BlendMode, BrushSettings, BrushTipShape, CanvasDoc,
    CloneStampSettings, CropAspect, CropSettings, DodgeBurnSettings, EraserMode, EraserSettings,
    ExposureMode, EyedropperSampleSize, EyedropperSettings, FillToolMode, FilterBrushMode,
    FilterBrushSettings, GradientSettings, GradientType, HealingMode, HealingSettings, LassoMode,
    LassoSettings, MagicWandSettings, MarqueeMode, MarqueeSettings, PaintTarget, PathSelectMode,
    PathSelectSettings, PenSettings, PencilSettings, PressureSettings, ResampleFilter, SelectionOp,
    TextAlign, TextWarp, ToneRange, ToolId, TypeToolSettings, VectorShapeKind, VectorShapeSettings,
    list_system_font_families,
};
use egui::{Color32, CornerRadius, Stroke, vec2};

use crate::icons::{UiIcon, draw_brush_preview, draw_tool_icon, icon_button};
use crate::theme::current_palette;
use crate::viewport::{RulerUnit, TransformSubMode, ViewportState};

static FONT_LIST: OnceLock<Vec<String>> = OnceLock::new();

fn cached_fonts() -> &'static [String] {
    FONT_LIST.get_or_init(list_system_font_families)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionsBarAction {
    None,
    StartFreeTransform,
    CommitTransform,
    CancelTransform,
    FlipActiveH,
    FlipActiveV,
    RotateActive90CW,
    RotateActive90CCW,
    CommitCrop,
    CancelCrop,
    OpenBlendingOptions,
}

/// A user-saved brush preset stored alongside the other creative defaults.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedBrush {
    pub name: String,
    pub settings: BrushSettings,
}

/// Combined settings for all interactive tools.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolOptions {
    pub brush: BrushSettings,
    pub brush_preset_name: String,
    /// Brushes saved from the options bar, kept with the workspace creative defaults.
    #[serde(default)]
    pub custom_brushes: Vec<SavedBrush>,
    pub eraser: EraserSettings,
    pub pencil: PencilSettings,
    pub background_eraser: BackgroundEraserSettings,
    pub pressure: PressureSettings,
    pub crop: CropSettings,
    pub transform_filter: ResampleFilter,
    pub marquee: MarqueeSettings,
    pub lasso: LassoSettings,
    pub magic_wand: MagicWandSettings,
    pub selection_op: SelectionOp,
    pub eyedropper: EyedropperSettings,
    pub clone_stamp: CloneStampSettings,
    pub healing: HealingSettings,
    pub filter_brush: FilterBrushSettings,
    pub dodge_burn: DodgeBurnSettings,
    pub fill: GradientSettings,
    pub vector_shape: VectorShapeSettings,
    pub pen: PenSettings,
    pub path_select: PathSelectSettings,
    pub type_tool: TypeToolSettings,
}

impl Default for ToolOptions {
    fn default() -> Self {
        Self {
            brush: BUILTIN_BRUSH_PRESETS[0].settings,
            brush_preset_name: BUILTIN_BRUSH_PRESETS[0].name.to_string(),
            custom_brushes: Vec::new(),
            eraser: EraserSettings::default(),
            pencil: PencilSettings::default(),
            background_eraser: BackgroundEraserSettings::default(),
            pressure: PressureSettings::default(),
            crop: CropSettings::default(),
            transform_filter: ResampleFilter::Lanczos3,
            marquee: MarqueeSettings::default(),
            lasso: LassoSettings::default(),
            magic_wand: MagicWandSettings::default(),
            selection_op: SelectionOp::Replace,
            eyedropper: EyedropperSettings::default(),
            clone_stamp: CloneStampSettings::default(),
            healing: HealingSettings::default(),
            filter_brush: FilterBrushSettings::default(),
            dodge_burn: DodgeBurnSettings::default(),
            fill: GradientSettings::default(),
            vector_shape: VectorShapeSettings::default(),
            pen: PenSettings::default(),
            path_select: PathSelectSettings::default(),
            type_tool: TypeToolSettings::default(),
        }
    }
}

fn show_selection_op_buttons(ui: &mut egui::Ui, op: &mut SelectionOp) {
    ui.label("Op:");
    ui.selectable_value(op, SelectionOp::Replace, "New");
    ui.selectable_value(op, SelectionOp::Add, "Add (+)");
    ui.selectable_value(op, SelectionOp::Subtract, "Sub (-)");
    ui.selectable_value(op, SelectionOp::Intersect, "Int (∩)");
}

/// Room a slider's value box needs: the widest value it can show plus the
/// drag-value padding, rounded up so a theme tweak cannot make it overflow.
fn value_box_width(ui: &egui::Ui) -> f32 {
    let text = ui
        .painter()
        .layout_no_wrap(
            "1000 %".to_owned(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x;
    text + 2.0 * ui.spacing().button_padding.x + 16.0
}

/// Adds a slider that always stays inside the options row.
///
/// egui reserves only `spacing.slider_width` for an [`egui::Slider`] and then
/// paints the value box (`DragValue`) beside the rail. The wrapping options row
/// therefore measured the rail alone, set the slider down where only the rail
/// fitted, and let the value text ("100 %") run past the right edge. Sizing the
/// rail to the space actually left, and giving the rest to the value box, keeps
/// every slider inside the row at any width, while a roomy row still gets the
/// full default rail.
fn value_slider(ui: &mut egui::Ui, slider: egui::Slider<'_>) -> egui::Response {
    const MIN_RAIL: f32 = 36.0;
    let value = value_box_width(ui);
    let mut available = ui.available_rect_before_wrap().width();
    if available < value + MIN_RAIL && available < ui.max_rect().width() - 0.5 {
        // Too little left for even a short rail: start the next row so the slider
        // gets a full rail instead of being squeezed past the right edge with an
        // unusable handle.
        ui.end_row();
        available = ui.available_rect_before_wrap().width();
    }
    let rail = (available - value).clamp(MIN_RAIL, ui.spacing().slider_width);
    let mut response = None;
    ui.scope(|ui| {
        ui.spacing_mut().slider_width = rail;
        response = Some(ui.add(slider));
    });
    response.expect("the slider is always added")
}

pub(crate) fn show_size_hardness(
    ui: &mut egui::Ui,
    diameter: &mut f32,
    hardness: &mut f32,
) -> bool {
    let mut changed = false;
    ui.label("Size:");
    changed |= ui
        .add(
            egui::DragValue::new(diameter)
                .range(1.0..=500.0)
                .speed(0.5)
                .suffix(" px"),
        )
        .changed();
    ui.label("Hardness:");
    let mut hard_pct = *hardness * 100.0;
    if value_slider(
        ui,
        egui::Slider::new(&mut hard_pct, 0.0..=100.0)
            .fixed_decimals(0)
            .suffix("%"),
    )
    .changed()
    {
        *hardness = hard_pct / 100.0;
        changed = true;
    }
    changed
}

pub(crate) fn show_filter_brush_modes(ui: &mut egui::Ui, mode: &mut FilterBrushMode) {
    ui.label("Mode:");
    ui.selectable_value(mode, FilterBrushMode::Blur, "Blur");
    ui.selectable_value(mode, FilterBrushMode::Sharpen, "Sharpen");
    ui.selectable_value(mode, FilterBrushMode::Smudge, "Smudge");
}

pub(crate) fn show_exposure_modes(ui: &mut egui::Ui, mode: &mut ExposureMode) {
    ui.label("Mode:");
    ui.selectable_value(mode, ExposureMode::Dodge, "Dodge");
    ui.selectable_value(mode, ExposureMode::Burn, "Burn");
    ui.selectable_value(mode, ExposureMode::SpongeSaturate, "Sponge+");
    ui.selectable_value(mode, ExposureMode::SpongeDesaturate, "Sponge-");
}

fn show_pressure_controls(ui: &mut egui::Ui, pressure: &mut PressureSettings) {
    ui.separator();
    ui.label("Pen Pressure:");
    ui.checkbox(&mut pressure.size, "Size");
    ui.checkbox(&mut pressure.opacity, "Opacity");
}

fn show_brush_preset_picker(ui: &mut egui::Ui, opts: &mut ToolOptions, color: Color32) {
    let pal = current_palette(ui.ctx());
    let label = format!(
        "{} ({:.0}px) ▾",
        opts.brush_preset_name, opts.brush.diameter
    );
    let (prev_r, _) = ui.allocate_exact_size(vec2(26.0, 24.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(prev_r, CornerRadius::same(2), pal.well_bg);
    ui.painter().rect_stroke(
        prev_r,
        CornerRadius::same(2),
        Stroke::new(1.0, pal.border),
        egui::StrokeKind::Inside,
    );
    draw_brush_preview(ui.painter(), prev_r.shrink(2.0), opts.brush, color);

    ui.menu_button(label, |ui| {
        ui.set_min_width(250.0);
        ui.strong("Brush Presets");
        ui.separator();
        egui::ScrollArea::vertical()
            .max_height(280.0)
            .show(ui, |ui| {
                for preset in BUILTIN_BRUSH_PRESETS {
                    let is_cur = opts.brush_preset_name == preset.name;
                    let clicked = ui
                        .horizontal(|ui| {
                            let (pr, _) =
                                ui.allocate_exact_size(vec2(30.0, 26.0), egui::Sense::hover());
                            ui.painter()
                                .rect_filled(pr, CornerRadius::same(2), pal.well_bg);
                            draw_brush_preview(
                                ui.painter(),
                                pr.shrink(2.0),
                                preset.settings,
                                pal.text,
                            );
                            let resp = ui.selectable_label(is_cur, preset.name);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} • {:.0}px",
                                            preset.category, preset.settings.diameter
                                        ))
                                        .small()
                                        .color(pal.text_muted),
                                    );
                                },
                            );
                            resp.clicked()
                        })
                        .inner;
                    if clicked {
                        opts.brush = preset.settings;
                        opts.brush_preset_name = preset.name.to_string();
                        ui.close();
                    }
                }
                if !opts.custom_brushes.is_empty() {
                    ui.separator();
                    ui.strong("My Brushes");
                    let mut remove = None;
                    for (index, preset) in opts.custom_brushes.iter().enumerate() {
                        let is_current = opts.brush_preset_name == preset.name;
                        let clicked = ui
                            .horizontal(|ui| {
                                let (pr, _) =
                                    ui.allocate_exact_size(vec2(30.0, 26.0), egui::Sense::hover());
                                ui.painter()
                                    .rect_filled(pr, CornerRadius::same(2), pal.well_bg);
                                draw_brush_preview(
                                    ui.painter(),
                                    pr.shrink(2.0),
                                    preset.settings,
                                    pal.text,
                                );
                                let resp = ui.selectable_label(is_current, &preset.name);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button("✕")
                                            .on_hover_text("Delete this brush preset")
                                            .clicked()
                                        {
                                            remove = Some(index);
                                        }
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{:.0}px",
                                                preset.settings.diameter
                                            ))
                                            .small()
                                            .color(pal.text_muted),
                                        );
                                    },
                                );
                                resp.clicked()
                            })
                            .inner;
                        if clicked {
                            opts.brush = preset.settings;
                            opts.brush_preset_name = preset.name.clone();
                            ui.close();
                        }
                    }
                    if let Some(index) = remove {
                        let removed = opts.custom_brushes.remove(index);
                        if opts.brush_preset_name == removed.name {
                            opts.brush_preset_name = "Custom".to_string();
                        }
                    }
                }
                ui.separator();
                let name_id = ui.scope_id().with("imagebear_brush_preset_name");
                let mut draft = ui
                    .memory(|memory| memory.data.get_temp::<String>(name_id))
                    .unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft)
                            .hint_text("My brush")
                            .desired_width(120.0),
                    );
                    if ui.button("Save current brush").clicked() {
                        let name = if draft.trim().is_empty() {
                            format!("Custom {}", opts.custom_brushes.len() + 1)
                        } else {
                            draft.trim().to_string()
                        };
                        opts.custom_brushes.retain(|brush| brush.name != name);
                        opts.custom_brushes.insert(
                            0,
                            SavedBrush {
                                name: name.clone(),
                                settings: opts.brush,
                            },
                        );
                        opts.custom_brushes.truncate(64);
                        opts.brush_preset_name = name.clone();
                        draft.clear();
                    }
                });
                ui.memory_mut(|memory| {
                    if draft.is_empty() {
                        memory.data.remove::<String>(name_id);
                    } else {
                        memory.data.insert_temp(name_id, draft.clone());
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let mut d = opts.brush.diameter;
                    if value_slider(
                        ui,
                        egui::Slider::new(&mut d, 1.0..=500.0)
                            .text("Size")
                            .suffix(" px"),
                    )
                    .changed()
                    {
                        opts.brush.diameter = d;
                        opts.brush_preset_name = "Custom".to_string();
                    }
                });
                ui.horizontal(|ui| {
                    let mut hp = opts.brush.hardness * 100.0;
                    if value_slider(
                        ui,
                        egui::Slider::new(&mut hp, 0.0..=100.0)
                            .text("Hardness")
                            .fixed_decimals(0)
                            .suffix("%"),
                    )
                    .changed()
                    {
                        opts.brush.hardness = hp / 100.0;
                        opts.brush_preset_name = "Custom".to_string();
                    }
                });
            });
    });
}

pub fn show_options_bar(
    ui: &mut egui::Ui,
    active_tool: ToolId,
    opts: &mut ToolOptions,
    doc: &mut CanvasDoc,
    viewport: &mut ViewportState,
) -> OptionsBarAction {
    show_options_bar_with_tail(ui, active_tool, opts, doc, viewport, |_| {})
}

pub fn show_options_bar_with_tail(
    ui: &mut egui::Ui,
    active_tool: ToolId,
    opts: &mut ToolOptions,
    doc: &mut CanvasDoc,
    viewport: &mut ViewportState,
    tail_ui: impl FnOnce(&mut egui::Ui),
) -> OptionsBarAction {
    let pal = current_palette(ui.ctx());
    let mut action = OptionsBarAction::None;
    let mut tail_slot = Some(tail_ui);

    ui.horizontal_wrapped(|ui| {
        if let Some(ft) = &mut viewport.free_transform {
            ui.strong("Free Transform (Ctrl+T)");
            ui.separator();
            egui::ComboBox::from_id_salt("ft_mode_combo")
                .selected_text(ft.mode.label())
                .show_ui(ui, |ui| {
                    for m in TransformSubMode::ALL {
                        ui.selectable_value(&mut ft.mode, m, m.label());
                    }
                });
            ui.label("Resample:");
            egui::ComboBox::from_id_salt("ft_resample_combo")
                .selected_text(opts.transform_filter.label())
                .show_ui(ui, |ui| {
                    for f in [
                        ResampleFilter::Lanczos3,
                        ResampleFilter::Bicubic,
                        ResampleFilter::Nearest,
                    ] {
                        ui.selectable_value(&mut opts.transform_filter, f, f.label());
                    }
                });
            ui.separator();
            if icon_button(ui, UiIcon::FlipH, vec2(26.0, 24.0), false, "Flip Horizontal").clicked() {
                action = OptionsBarAction::FlipActiveH;
            }
            if icon_button(ui, UiIcon::FlipV, vec2(26.0, 24.0), false, "Flip Vertical").clicked() {
                action = OptionsBarAction::FlipActiveV;
            }
            if icon_button(ui, UiIcon::RotateCW, vec2(26.0, 24.0), false, "Rotate 90° CW").clicked() {
                action = OptionsBarAction::RotateActive90CW;
            }
            if icon_button(ui, UiIcon::RotateCCW, vec2(26.0, 24.0), false, "Rotate 90° CCW").clicked() {
                action = OptionsBarAction::RotateActive90CCW;
            }
            ui.separator();
            if icon_button(ui, UiIcon::Check, vec2(28.0, 24.0), false, "Commit Transform (Enter)").clicked() {
                action = OptionsBarAction::CommitTransform;
            }
            if icon_button(ui, UiIcon::Cancel, vec2(28.0, 24.0), false, "Cancel Transform (Esc)").clicked() {
                action = OptionsBarAction::CancelTransform;
            }
            if let Some(tail) = tail_slot.take() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), tail);
            }
            return;
        }

        let (t_r, t_resp) = ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::hover());
        draw_tool_icon(
            ui.painter(),
            t_r.shrink(1.0),
            active_tool,
            pal.text,
            opts.fill.mode,
        );
        t_resp.on_hover_text(active_tool.label());
        if matches!(
            active_tool,
            ToolId::Brush | ToolId::Pencil | ToolId::Eraser | ToolId::BackgroundEraser
        ) {
            let target = if doc.quick_mask_active {
                Some("[Quick Mask]")
            } else if doc.paint_target == PaintTarget::LayerMask
                && doc.active_layer().is_some_and(|l| l.mask.is_some())
            {
                Some("[Mask]")
            } else {
                None
            };
            if let Some(label) = target {
                ui.label(
                    egui::RichText::new(label)
                        .small()
                        .color(pal.guide_cyan),
                );
            }
        }
        ui.separator();

        match active_tool {
            ToolId::Move => {
                if ui.button("Free Transform (Ctrl+T)").clicked() {
                    action = OptionsBarAction::StartFreeTransform;
                }
                ui.separator();
                if icon_button(ui, UiIcon::FlipH, vec2(26.0, 24.0), false, "Flip Horizontal").clicked() {
                    action = OptionsBarAction::FlipActiveH;
                }
                if icon_button(ui, UiIcon::FlipV, vec2(26.0, 24.0), false, "Flip Vertical").clicked() {
                    action = OptionsBarAction::FlipActiveV;
                }
                if icon_button(ui, UiIcon::RotateCW, vec2(26.0, 24.0), false, "Rotate 90° CW").clicked() {
                    action = OptionsBarAction::RotateActive90CW;
                }
                if icon_button(ui, UiIcon::RotateCCW, vec2(26.0, 24.0), false, "Rotate 90° CCW").clicked() {
                    action = OptionsBarAction::RotateActive90CCW;
                }
                ui.separator();
                ui.weak("Drag active layer on canvas • Ctrl+T for handles & right-click transform modes");
            }
            ToolId::Crop => {
                ui.label("Aspect:");
                let mut aspect = opts.crop.aspect;
                egui::ComboBox::from_id_salt("crop_aspect_combo")
                    .selected_text(aspect.label())
                    .show_ui(ui, |ui| {
                        for asp in CropAspect::ALL {
                            ui.selectable_value(&mut aspect, asp, asp.label());
                        }
                    });
                if aspect != opts.crop.aspect {
                    opts.crop.aspect = aspect;
                    opts.crop.target_size = None;
                    viewport.fit_crop_rect_to_aspect(doc.width, doc.height, aspect.ratio());
                }

                // Straighten: rotate the image around the crop center before extracting.
                ui.separator();
                ui.label("Straighten:");
                ui.add(
                    egui::DragValue::new(&mut opts.crop.angle)
                        .range(-45.0..=45.0)
                        .speed(0.1)
                        .suffix("\u{00b0}"),
                )
                .on_hover_text("Rotate the image around the crop center (positive = clockwise)");

                // Exact pixel size, like the crop W/H fields. 0 means "free".
                ui.separator();
                let mut size_w = opts.crop.target_size.map_or(0, |(w, _)| w);
                let mut size_h = opts.crop.target_size.map_or(0, |(_, h)| h);
                let ratio = opts
                    .crop
                    .target_size
                    .filter(|(w, h)| *w > 0 && *h > 0)
                    .map(|(w, h)| w as f32 / h as f32)
                    .or_else(|| opts.crop.aspect.ratio())
                    .or_else(|| {
                        viewport
                            .crop_rect
                            .map(|rect| rect.w.max(1) as f32 / rect.h.max(1) as f32)
                    })
                    .unwrap_or_else(|| doc.width.max(1) as f32 / doc.height.max(1) as f32);
                let width_response = ui
                    .add(
                        egui::DragValue::new(&mut size_w)
                            .range(0..=100_000)
                            .speed(1.0)
                            .update_while_editing(false)
                            .prefix("W ")
                            .suffix(" px"),
                    )
                    .on_hover_text(
                        "Crop width in pixels (0 = free). For a fixed shape such as 1:1, use Aspect above.",
                    );
                ui.label("\u{00d7}");
                let height_response = ui
                    .add(
                        egui::DragValue::new(&mut size_h)
                            .range(0..=100_000)
                            .speed(1.0)
                            .update_while_editing(false)
                            .prefix("H ")
                            .suffix(" px"),
                    )
                    .on_hover_text(
                        "Crop height in pixels (0 = free). For a fixed shape such as 1:1, use Aspect above.",
                    );
                let sized = width_response.changed() || height_response.changed();
                if opts.crop.lock_ratio {
                    let (locked_w, locked_h) = locked_crop_size(
                        size_w,
                        size_h,
                        width_response.changed(),
                        height_response.changed(),
                        opts.crop.lock_ratio,
                        ratio,
                    );
                    size_w = locked_w;
                    size_h = locked_h;
                }
                ui.checkbox(&mut opts.crop.lock_ratio, "Lock ratio").on_hover_text(
                    "Keep the pixel width and height proportional when either one changes; use Aspect for a fixed shape such as 1:1",
                );
                if sized {
                    let next = if size_w > 0 && size_h > 0 {
                        Some((size_w, size_h))
                    } else {
                        None
                    };
                    if next.is_none() && opts.crop.target_size.is_some() {
                        viewport.reset_crop_rect_for_aspect(
                            doc.width,
                            doc.height,
                            opts.crop.aspect.ratio(),
                        );
                    }
                    opts.crop.target_size = next;
                }
                if opts.crop.target_size.is_some()
                    && ui
                        .small_button("Clear")
                        .on_hover_text("Remove the pixel size limit and reset the crop box")
                        .clicked()
                {
                    opts.crop.target_size = None;
                    viewport.reset_crop_rect_for_aspect(
                        doc.width,
                        doc.height,
                        opts.crop.aspect.ratio(),
                    );
                }
                ui.checkbox(&mut opts.crop.delete_cropped_pixels, "Delete Cropped Pixels");
                ui.separator();
                if viewport.crop_rect.is_some() {
                    if ui.button("Crop / Apply (Enter)").clicked() {
                        action = OptionsBarAction::CommitCrop;
                    }
                    if ui.button("Cancel (Esc)").clicked() {
                        action = OptionsBarAction::CancelCrop;
                    }
                } else {
                    ui.weak("Drag crop box on canvas, then press Enter to commit");
                }
            }
            ToolId::Brush => {
                show_brush_preset_picker(ui, opts, pal.text);
                ui.separator();
                ui.label("Mode:");
                egui::ComboBox::from_id_salt("brush_blend_mode_opt")
                    .width(90.0)
                    .selected_text(opts.brush.blend_mode.display_name())
                    .show_ui(ui, |ui| {
                        for &m in &BlendMode::ALL {
                            ui.selectable_value(&mut opts.brush.blend_mode, m, m.display_name());
                        }
                    });
                ui.separator();
                let mut tweaked =
                    show_size_hardness(ui, &mut opts.brush.diameter, &mut opts.brush.hardness);
                ui.separator();
                ui.label("Opacity:");
                let mut op_pct = opts.brush.opacity * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut op_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.brush.opacity = op_pct / 100.0;
                    tweaked = true;
                }
                ui.label("Flow:");
                let mut flow_pct = opts.brush.flow * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut flow_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.brush.flow = flow_pct / 100.0;
                    tweaked = true;
                }
                ui.label("Spacing:");
                let mut sp_pct = opts.brush.spacing * 100.0;
                if ui
                    .add(
                        egui::DragValue::new(&mut sp_pct)
                            .range(1.0..=200.0)
                            .speed(1.0)
                            .suffix("%"),
                    )
                    .changed()
                {
                    opts.brush.spacing = sp_pct / 100.0;
                    tweaked = true;
                }

                show_pressure_controls(ui, &mut opts.pressure);

                ui.menu_button("Brush Options ▾", |ui| {
                    ui.set_min_width(230.0);
                    ui.strong("Tip Shape & Dynamics");
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Tip:");
                        egui::ComboBox::from_id_salt("brush_tip_shape")
                            .selected_text(opts.brush.tip_shape.label())
                            .show_ui(ui, |ui| {
                                for shape in BrushTipShape::ALL {
                                    if ui
                                        .selectable_value(&mut opts.brush.tip_shape, shape, shape.label())
                                        .changed()
                                    {
                                        tweaked = true;
                                    }
                                }
                            });
                    });
                    let mut round_pct = opts.brush.roundness * 100.0;
                    if value_slider(ui,
                            egui::Slider::new(&mut round_pct, 5.0..=100.0)
                                .text("Roundness")
                                .fixed_decimals(0)
                                .suffix("%"),

            )
                        .changed()
                    {
                        opts.brush.roundness = round_pct / 100.0;
                        tweaked = true;
                    }
                    if value_slider(ui,
                            egui::Slider::new(&mut opts.brush.angle_deg, -180.0..=180.0)
                                .text("Angle")
                                .fixed_decimals(0)
                                .suffix("°"),

            )
                        .changed()
                    {
                        tweaked = true;
                    }
                    let mut scat_pct = opts.brush.scatter * 100.0;
                    if value_slider(ui,
                            egui::Slider::new(&mut scat_pct, 0.0..=100.0)
                                .text("Scatter")
                                .fixed_decimals(0)
                                .suffix("%"),

            )
                        .changed()
                    {
                        opts.brush.scatter = scat_pct / 100.0;
                        tweaked = true;
                    }
                    let mut tex_pct = opts.brush.texture_strength * 100.0;
                    if value_slider(ui,
                            egui::Slider::new(&mut tex_pct, 0.0..=100.0)
                                .text("Texture")
                                .fixed_decimals(0)
                                .suffix("%"),

            )
                        .changed()
                    {
                        opts.brush.texture_strength = tex_pct / 100.0;
                        tweaked = true;
                    }
                    let mut sm_pct = opts.brush.smoothing * 100.0;
                    if value_slider(ui,
                            egui::Slider::new(&mut sm_pct, 0.0..=92.0)
                                .text("Smoothing")
                                .fixed_decimals(0)
                                .suffix("%"),

            )
                        .changed()
                    {
                        opts.brush.smoothing = sm_pct / 100.0;
                        tweaked = true;
                    }
                });

                if tweaked
                    && !BUILTIN_BRUSH_PRESETS
                        .iter()
                        .any(|p| p.name == opts.brush_preset_name && p.settings == opts.brush)
                {
                    opts.brush_preset_name = "Custom".to_string();
                }
            }
            ToolId::Eraser => {
                ui.label("Mode:");
                ui.selectable_value(&mut opts.eraser.mode, EraserMode::Brush, "Brush");
                ui.selectable_value(&mut opts.eraser.mode, EraserMode::Block, "Block");
                ui.menu_button("Presets ▾", |ui| {
                    if ui.button("Soft Eraser (40px)").clicked() {
                        opts.eraser.mode = EraserMode::Brush;
                        opts.eraser.diameter = 40.0;
                        opts.eraser.hardness = 0.0;
                        opts.eraser.opacity = 1.0;
                        ui.close();
                    }
                    if ui.button("Hard Eraser (24px)").clicked() {
                        opts.eraser.mode = EraserMode::Brush;
                        opts.eraser.diameter = 24.0;
                        opts.eraser.hardness = 1.0;
                        opts.eraser.opacity = 1.0;
                        ui.close();
                    }
                    if ui.button("Block Eraser (16px)").clicked() {
                        opts.eraser.mode = EraserMode::Block;
                        opts.eraser.diameter = 16.0;
                        ui.close();
                    }
                });
                ui.separator();
                if opts.eraser.mode == EraserMode::Brush {
                    show_size_hardness(ui, &mut opts.eraser.diameter, &mut opts.eraser.hardness);
                } else {
                    ui.label("Size:");
                    ui.add(
                        egui::DragValue::new(&mut opts.eraser.diameter)
                            .range(1.0..=500.0)
                            .speed(0.5)
                            .suffix(" px"),
                    );
                }
                ui.separator();
                ui.label("Opacity:");
                let mut op_pct = opts.eraser.opacity * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut op_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.eraser.opacity = op_pct / 100.0;
                }
                ui.label("Flow:");
                let mut flow_pct = opts.eraser.flow * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut flow_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.eraser.flow = flow_pct / 100.0;
                }
                show_pressure_controls(ui, &mut opts.pressure);
            }
            ToolId::Pencil => {
                ui.label("Pencil (hard, aliased pixels)");
                ui.separator();
                ui.label("Size:");
                ui.add(
                    egui::DragValue::new(&mut opts.pencil.diameter)
                        .range(1.0..=500.0)
                        .speed(0.5)
                        .suffix(" px"),
                );
                ui.label("Opacity:");
                let mut op_pct = opts.pencil.opacity * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut op_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.pencil.opacity = op_pct / 100.0;
                }
                ui.label("Flow:");
                let mut flow_pct = opts.pencil.flow * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut flow_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.pencil.flow = flow_pct / 100.0;
                }
                ui.label("Spacing:");
                let mut sp_pct = opts.pencil.spacing * 100.0;
                if ui
                    .add(
                        egui::DragValue::new(&mut sp_pct)
                            .range(1.0..=200.0)
                            .speed(1.0)
                            .suffix("%"),
                    )
                    .changed()
                {
                    opts.pencil.spacing = sp_pct / 100.0;
                }
                show_pressure_controls(ui, &mut opts.pressure);
            }
            ToolId::BackgroundEraser => {
                ui.label("Sampling:");
                egui::ComboBox::from_id_salt("background_eraser_sampling")
                    .selected_text(opts.background_eraser.sampling.label())
                    .show_ui(ui, |ui| {
                        for sampling in BackgroundEraserSampling::ALL {
                            ui.selectable_value(
                                &mut opts.background_eraser.sampling,
                                sampling,
                                sampling.label(),
                            );
                        }
                    });
                ui.label("Limits:");
                egui::ComboBox::from_id_salt("background_eraser_limits")
                    .selected_text(opts.background_eraser.limits.label())
                    .show_ui(ui, |ui| {
                        for limits in BackgroundEraserLimits::ALL {
                            ui.selectable_value(
                                &mut opts.background_eraser.limits,
                                limits,
                                limits.label(),
                            );
                        }
                    });
                ui.separator();
                show_size_hardness(
                    ui,
                    &mut opts.background_eraser.diameter,
                    &mut opts.background_eraser.hardness,
                );
                ui.label("Tolerance:");
                let mut tol = opts.background_eraser.tolerance as i32;
                if ui.add(egui::DragValue::new(&mut tol).range(0..=255)).changed() {
                    opts.background_eraser.tolerance = tol as u8;
                }
                ui.label("Spacing:");
                let mut sp_pct = opts.background_eraser.spacing * 100.0;
                if ui
                    .add(
                        egui::DragValue::new(&mut sp_pct)
                            .range(1.0..=200.0)
                            .speed(1.0)
                            .suffix("%"),
                    )
                    .changed()
                {
                    opts.background_eraser.spacing = sp_pct / 100.0;
                }
                ui.label("Opacity:");
                let mut op_pct = opts.background_eraser.opacity * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut op_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.background_eraser.opacity = op_pct / 100.0;
                }
                ui.label("Flow:");
                let mut flow_pct = opts.background_eraser.flow * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut flow_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.background_eraser.flow = flow_pct / 100.0;
                }
                show_pressure_controls(ui, &mut opts.pressure);
                ui.weak("Samples the color under the brush; Shift+E cycles erasers");
            }
            ToolId::Marquee => {
                ui.label("Shape:");
                ui.selectable_value(&mut opts.marquee.mode, MarqueeMode::Rectangular, "Rect");
                ui.selectable_value(&mut opts.marquee.mode, MarqueeMode::Elliptical, "Ellipse");
                ui.selectable_value(&mut opts.marquee.mode, MarqueeMode::SingleRow, "Row");
                ui.selectable_value(&mut opts.marquee.mode, MarqueeMode::SingleColumn, "Col");
                ui.separator();
                show_selection_op_buttons(ui, &mut opts.selection_op);
                if !doc.selection.is_empty() && ui.button("Deselect").clicked() {
                    doc.deselect();
                }
            }
            ToolId::Lasso => {
                ui.label("Mode:");
                ui.selectable_value(&mut opts.lasso.mode, LassoMode::Freehand, "Freehand");
                ui.selectable_value(&mut opts.lasso.mode, LassoMode::Polygonal, "Polygonal");
                ui.selectable_value(&mut opts.lasso.mode, LassoMode::Magnetic, "Magnetic");
                if opts.lasso.mode == LassoMode::Magnetic {
                    ui.label("Snap Radius:");
                    ui.add(
                        egui::DragValue::new(&mut opts.lasso.magnetic_radius)
                            .range(2..=32)
                            .suffix(" px"),
                    );
                }
                ui.separator();
                show_selection_op_buttons(ui, &mut opts.selection_op);
                if matches!(opts.lasso.mode, LassoMode::Polygonal | LassoMode::Magnetic) {
                    ui.weak("Double-click or Enter to close");
                }
            }
            ToolId::MagicWand => {
                ui.label("Tolerance:");
                let mut tol = opts.magic_wand.tolerance as i32;
                if ui.add(egui::DragValue::new(&mut tol).range(0..=255)).changed() {
                    opts.magic_wand.tolerance = tol as u8;
                }
                ui.checkbox(&mut opts.magic_wand.contiguous, "Contiguous");
                ui.separator();
                show_selection_op_buttons(ui, &mut opts.selection_op);
            }
            ToolId::Eyedropper => {
                ui.label("Sample Size:");
                egui::ComboBox::from_id_salt("eyedropper_size")
                    .selected_text(opts.eyedropper.sample_size.label())
                    .show_ui(ui, |ui| {
                        for sz in [
                            EyedropperSampleSize::Point1x1,
                            EyedropperSampleSize::Avg3x3,
                            EyedropperSampleSize::Avg5x5,
                        ] {
                            ui.selectable_value(&mut opts.eyedropper.sample_size, sz, sz.label());
                        }
                    });
                ui.weak("Click sets FG, Alt+Click sets BG");
            }
            ToolId::CloneStamp => {
                show_size_hardness(
                    ui,
                    &mut opts.clone_stamp.diameter,
                    &mut opts.clone_stamp.hardness,
                );
                ui.separator();
                ui.label("Opacity:");
                let mut op_pct = opts.clone_stamp.opacity * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut op_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.clone_stamp.opacity = op_pct / 100.0;
                }
                ui.checkbox(&mut opts.clone_stamp.aligned, "Aligned");
                ui.weak("Alt+Click sets source");
            }
            ToolId::SpotHealing => {
                ui.label("Mode:");
                ui.selectable_value(&mut opts.healing.mode, HealingMode::SpotHealing, "Spot");
                ui.selectable_value(&mut opts.healing.mode, HealingMode::HealingBrush, "Heal Brush");
                ui.selectable_value(&mut opts.healing.mode, HealingMode::Patch, "Patch");
                ui.separator();
                if opts.healing.mode != HealingMode::Patch {
                    show_size_hardness(ui, &mut opts.healing.diameter, &mut opts.healing.hardness);
                    ui.label("Opacity:");
                    let mut op_pct = opts.healing.opacity * 100.0;
                    if value_slider(ui,
                            egui::Slider::new(&mut op_pct, 1.0..=100.0)
                                .fixed_decimals(0)
                                .suffix("%"),

            )
                        .changed()
                    {
                        opts.healing.opacity = op_pct / 100.0;
                    }
                    if opts.healing.mode == HealingMode::HealingBrush {
                        ui.weak("Alt+Click sets source");
                    }
                } else {
                    ui.weak("Select area first, then drag selection to clean source");
                }
            }
            ToolId::Gradient => {
                ui.label("Tool:");
                ui.selectable_value(&mut opts.fill.mode, FillToolMode::PaintBucket, "Paint Bucket");
                ui.selectable_value(&mut opts.fill.mode, FillToolMode::SmartFill, "Smart Fill");
                ui.selectable_value(&mut opts.fill.mode, FillToolMode::Gradient, "Gradient");
                ui.selectable_value(&mut opts.fill.mode, FillToolMode::Rect, "Box");
                ui.separator();
                if opts.fill.mode == FillToolMode::Gradient {
                    for gt in [
                        GradientType::Linear,
                        GradientType::Radial,
                        GradientType::Angle,
                        GradientType::Reflected,
                        GradientType::Diamond,
                    ] {
                        ui.selectable_value(&mut opts.fill.gradient_type, gt, gt.label());
                    }
                    ui.checkbox(&mut opts.fill.reverse, "Reverse");
                    ui.checkbox(&mut opts.fill.fg_to_transparent, "FG→Trans");
                } else if opts.fill.mode != FillToolMode::Rect {
                    // The box fills solid, so it has no tolerance to tune.
                    ui.label("Tolerance:");
                    let mut tol = opts.fill.bucket_tolerance as i32;
                    if ui.add(egui::DragValue::new(&mut tol).range(0..=255)).changed() {
                        opts.fill.bucket_tolerance = tol as u8;
                    }
                    if opts.fill.mode == FillToolMode::SmartFill {
                        ui.label("Close gap:");
                        ui.add(
                            egui::DragValue::new(&mut opts.fill.smart_gap)
                                .range(0..=16)
                                .suffix(" px"),
                        )
                        .on_hover_text("Closes hairline breaks in visible outlines before filling");
                    } else {
                        ui.checkbox(&mut opts.fill.bucket_contiguous, "Contiguous");
                    }
                }
                ui.label("Opacity:");
                let mut op_pct = opts.fill.opacity * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut op_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.fill.opacity = op_pct / 100.0;
                }
            }
            ToolId::BlurSharpen => {
                show_filter_brush_modes(ui, &mut opts.filter_brush.mode);
                ui.separator();
                show_size_hardness(
                    ui,
                    &mut opts.filter_brush.diameter,
                    &mut opts.filter_brush.hardness,
                );
                ui.label("Strength:");
                let mut str_pct = opts.filter_brush.strength * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut str_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.filter_brush.strength = str_pct / 100.0;
                }
            }
            ToolId::DodgeBurn => {
                show_exposure_modes(ui, &mut opts.dodge_burn.mode);
                ui.separator();
                if matches!(opts.dodge_burn.mode, ExposureMode::Dodge | ExposureMode::Burn) {
                    ui.label("Range:");
                    ui.selectable_value(&mut opts.dodge_burn.range, ToneRange::Shadows, "Shadows");
                    ui.selectable_value(&mut opts.dodge_burn.range, ToneRange::Midtones, "Midtones");
                    ui.selectable_value(&mut opts.dodge_burn.range, ToneRange::Highlights, "Highlights");
                    ui.separator();
                }
                show_size_hardness(
                    ui,
                    &mut opts.dodge_burn.diameter,
                    &mut opts.dodge_burn.hardness,
                );
                ui.label("Exposure:");
                let mut exp_pct = opts.dodge_burn.exposure * 100.0;
                if value_slider(ui,
                        egui::Slider::new(&mut exp_pct, 1.0..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),

            )
                    .changed()
                {
                    opts.dodge_burn.exposure = exp_pct / 100.0;
                }
            }
            ToolId::VectorShape => {
                ui.label("Shape:");
                ui.selectable_value(&mut opts.vector_shape.kind, VectorShapeKind::Rectangle, "Rect");
                ui.selectable_value(&mut opts.vector_shape.kind, VectorShapeKind::RoundedRect, "Round");
                ui.selectable_value(&mut opts.vector_shape.kind, VectorShapeKind::Ellipse, "Ellipse");
                ui.selectable_value(&mut opts.vector_shape.kind, VectorShapeKind::Polygon, "Poly");
                ui.selectable_value(&mut opts.vector_shape.kind, VectorShapeKind::Line, "Line");
                if opts.vector_shape.kind == VectorShapeKind::RoundedRect {
                    ui.label("Radius:");
                    ui.add(
                        egui::DragValue::new(&mut opts.vector_shape.corner_radius)
                            .range(0.0..=200.0)
                            .suffix(" px"),
                    );
                } else if opts.vector_shape.kind == VectorShapeKind::Polygon {
                    ui.label("Sides:");
                    ui.add(egui::DragValue::new(&mut opts.vector_shape.polygon_sides).range(3..=24));
                }
                ui.separator();
                if opts.vector_shape.kind != VectorShapeKind::Line {
                    ui.checkbox(&mut opts.vector_shape.has_fill, "Fill (FG)");
                }
                ui.checkbox(&mut opts.vector_shape.has_stroke, "Stroke (BG)");
                if opts.vector_shape.has_stroke {
                    ui.add(
                        egui::DragValue::new(&mut opts.vector_shape.stroke_width)
                            .range(0.5..=64.0)
                            .suffix(" px"),
                    );
                }
            }
            ToolId::Pen => {
                ui.checkbox(&mut opts.pen.has_fill, "Fill (FG)");
                ui.checkbox(&mut opts.pen.has_stroke, "Stroke (BG)");
                if opts.pen.has_stroke {
                    ui.add(
                        egui::DragValue::new(&mut opts.pen.stroke_width)
                            .range(0.5..=64.0)
                            .suffix(" px"),
                    );
                }
                ui.separator();
                if viewport.has_pen_points() {
                    if ui.button("Commit Open").clicked() {
                        viewport.commit_pen_path(doc, &opts.pen, false);
                    }
                    if ui.button("Close & Commit").clicked() {
                        viewport.commit_pen_path(doc, &opts.pen, true);
                    }
                    if ui.button("Cancel").clicked() {
                        viewport.cancel_pen_path();
                    }
                } else {
                    ui.weak("Click=corner, Drag=curve handles, Enter=commit");
                }
                if doc.active_layer().is_some_and(|l| l.is_vector()) {
                    ui.separator();
                    if ui.button("Path → Selection").clicked() {
                        doc.vector_layer_to_selection(doc.active_layer_id);
                    }
                    if ui.button("Stroke w/ Brush").clicked() {
                        doc.stroke_vector_layer_with_brush(doc.active_layer_id, opts.brush);
                    }
                }
            }
            ToolId::PathSelection => {
                ui.label("Mode:");
                ui.selectable_value(&mut opts.path_select.mode, PathSelectMode::Direct, "Direct (Anchors)");
                ui.selectable_value(&mut opts.path_select.mode, PathSelectMode::Path, "Path (Move)");
                if doc.active_layer().is_some_and(|l| l.is_vector()) {
                    ui.separator();
                    if ui.button("Path → Selection").clicked() {
                        doc.vector_layer_to_selection(doc.active_layer_id);
                    }
                    if ui.button("Stroke w/ Brush").clicked() {
                        doc.stroke_vector_layer_with_brush(doc.active_layer_id, opts.brush);
                    }
                    if ui.button("Rasterize").clicked() {
                        doc.rasterize_layer(doc.active_layer_id);
                    }
                } else {
                    ui.weak("Select a Vector layer to edit anchors & Bezier handles");
                }
            }
            ToolId::Type => {
                let active_id = doc.active_layer_id;
                if let Some(tl) = doc.active_layer().and_then(|l| l.as_text()).cloned() {
                    let mut text = tl.text.clone();
                    let mut font_family = tl.font_family.clone();
                    let mut font_size = tl.font_size;
                    let mut bold = tl.bold;
                    let mut italic = tl.italic;
                    let mut align = tl.align;
                    let mut line_height = tl.line_height;
                    let mut tracking = tl.tracking;
                    let mut arc_bend = match tl.warp {
                        TextWarp::None => 0.0,
                        TextWarp::Arc { bend } => bend,
                    };

                    let mut changed = false;
                    ui.label("Text:");
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut text).desired_width(120.0))
                        .changed();

                    egui::ComboBox::from_id_salt("type_font_family")
                        .width(115.0)
                        .selected_text(&font_family)
                        .show_ui(ui, |ui| {
                            for fam in cached_fonts() {
                                if ui.selectable_value(&mut font_family, fam.clone(), fam).changed()
                                {
                                    changed = true;
                                }
                            }
                        });

                    changed |= show_type_size_field(
                        ui,
                        &mut font_size,
                        doc.dpi,
                        viewport.ruler_unit,
                    );
                    changed |= ui.toggle_value(&mut bold, "B").changed();
                    changed |= ui.toggle_value(&mut italic, "I").changed();
                    changed |= ui.selectable_value(&mut align, TextAlign::Left, "L").changed();
                    changed |= ui.selectable_value(&mut align, TextAlign::Center, "C").changed();
                    changed |= ui.selectable_value(&mut align, TextAlign::Right, "R").changed();
                    ui.label("Lead:");
                    changed |= ui
                        .add(egui::DragValue::new(&mut line_height).range(0.6..=3.0).speed(0.05))
                        .changed();
                    ui.label("Track:");
                    changed |= ui
                        .add(egui::DragValue::new(&mut tracking).range(-50.0..=200.0).speed(0.5))
                        .changed();
                    ui.label("Arc:");
                    changed |= ui
                        .add(egui::DragValue::new(&mut arc_bend).range(-1.0..=1.0).speed(0.05))
                        .changed();

                    if changed {
                        let warp = if arc_bend.abs() <= 0.01 {
                            TextWarp::None
                        } else {
                            TextWarp::Arc { bend: arc_bend }
                        };
                        doc.update_text_layer(active_id, "Edit Type", |t| {
                            t.text = text;
                            t.font_family = font_family;
                            t.font_size = font_size;
                            t.bold = bold;
                            t.italic = italic;
                            t.align = align;
                            t.line_height = line_height;
                            t.tracking = tracking;
                            t.warp = warp;
                        });
                    }
                    if ui.button("Apply FG Color").clicked() {
                        let fg = doc.foreground;
                        doc.update_text_layer(active_id, "Type Color", |t| {
                            t.color = fg;
                        });
                    }
                    if ui.button("fx Styles").clicked() {
                        action = OptionsBarAction::OpenBlendingOptions;
                    }
                    if ui.button("Rasterize").clicked() {
                        doc.rasterize_layer(active_id);
                    }
                } else {
                    // No text layer yet: these set the font/size of the next one.
                    let current_family = opts.type_tool.font_family.clone();
                    egui::ComboBox::from_id_salt("type_font_family_default")
                        .width(150.0)
                        .selected_text(current_family)
                        .show_ui(ui, |ui| {
                            for fam in cached_fonts() {
                                ui.selectable_value(
                                    &mut opts.type_tool.font_family,
                                    fam.clone(),
                                    fam,
                                );
                            }
                        });
                    ui.label("Size:");
                    show_type_size_field(
                        ui,
                        &mut opts.type_tool.font_size,
                        doc.dpi,
                        viewport.ruler_unit,
                    );
                    ui.toggle_value(&mut opts.type_tool.bold, "B");
                    ui.toggle_value(&mut opts.type_tool.italic, "I");
                    ui.weak("Click the canvas and type");
                }
            }
            ToolId::Hand | ToolId::Zoom => {
                if ui.button("100% Pixels").clicked() {
                    viewport.set_zoom_100(doc);
                }
                if ui.button("Fit Screen").clicked() {
                    viewport.fit_to_last_rect(doc);
                }
                ui.separator();
                ui.label(format!("Zoom: {:.0}%", viewport.zoom * 100.0));
                if active_tool == ToolId::Zoom {
                    ui.weak("Click to Zoom In, Alt+Click to Zoom Out");
                } else {
                    ui.weak("Drag canvas to pan (or hold Space with any tool)");
                }
            }
        }
        if let Some(tail) = tail_slot.take() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), tail);
        }
    });

    action
}

/// Applies the crop ratio lock to a W/H edit. Returns the possibly updated width and height.
fn locked_crop_size(
    size_w: u32,
    size_h: u32,
    width_changed: bool,
    height_changed: bool,
    lock_ratio: bool,
    ratio: f32,
) -> (u32, u32) {
    if !lock_ratio || !ratio.is_finite() || ratio <= 0.0 {
        return (size_w, size_h);
    }
    if width_changed && !height_changed && size_w > 0 {
        let h = ((size_w as f32 / ratio).round() as u32).clamp(1, 100_000);
        return (size_w, h);
    }
    if height_changed && !width_changed && size_h > 0 {
        let w = ((size_h as f32 * ratio).round() as u32).clamp(1, 100_000);
        return (w, size_h);
    }
    (size_w, size_h)
}

fn show_type_size_field(
    ui: &mut egui::Ui,
    font_size_px: &mut f32,
    dpi: f32,
    unit: RulerUnit,
) -> bool {
    let dpi = dpi.max(1.0);
    match unit {
        RulerUnit::Millimeters => {
            let mut mm = *font_size_px * 25.4 / dpi;
            let resp = ui
                .add(
                    egui::DragValue::new(&mut mm)
                        .range(0.5..=2000.0)
                        .speed(0.25)
                        .max_decimals(1)
                        .suffix(" mm"),
                )
                .on_hover_text(format!(
                    "Type size in millimetres ({font_size_px:.0} px at {dpi:.0} DPI)"
                ));
            if resp.changed() {
                *font_size_px = (mm * dpi / 25.4).clamp(4.0, 4096.0);
                true
            } else {
                false
            }
        }
        RulerUnit::Inches => {
            let mut inches = *font_size_px / dpi;
            let resp = ui
                .add(
                    egui::DragValue::new(&mut inches)
                        .range(0.02..=80.0)
                        .speed(0.02)
                        .max_decimals(2)
                        .suffix(" in"),
                )
                .on_hover_text(format!(
                    "Type size in inches ({font_size_px:.0} px at {dpi:.0} DPI)"
                ));
            if resp.changed() {
                *font_size_px = (inches * dpi).clamp(4.0, 4096.0);
                true
            } else {
                false
            }
        }
        _ => ui
            .add(
                egui::DragValue::new(font_size_px)
                    .range(4.0..=512.0)
                    .speed(1.0)
                    .suffix(" px"),
            )
            .on_hover_text("Type size in pixels")
            .changed(),
    }
}

#[cfg(test)]
mod crop_option_tests {
    use super::locked_crop_size;

    #[test]
    fn ratio_lock_updates_the_other_dimension() {
        assert_eq!(
            locked_crop_size(100, 0, true, false, true, 4.0 / 3.0),
            (100, 75)
        );
        assert_eq!(
            locked_crop_size(0, 90, false, true, true, 16.0 / 9.0),
            (160, 90)
        );
        assert_eq!(locked_crop_size(1, 0, true, false, true, 1.0), (1, 1));
        assert_eq!(locked_crop_size(100, 0, true, false, false, 1.0), (100, 0));
        assert_eq!(locked_crop_size(0, 0, true, false, true, 1.0), (0, 0));
    }
}
