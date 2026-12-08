//! Pan/zoom canvas viewport, rulers, snap guides, marching ants, and Phase 1–3 tool dispatch.

use std::time::Duration;

use editor_core::{
    Affine2D, AnchorPoint, BUILTIN_BRUSH_PRESETS, BrushSettings, BrushTipShape, CanvasDoc,
    CloneSession, ColorRgba8, DodgeBurnSession, EraserMode, ExposureMode, FillToolMode,
    FilterBrushMode, FilterBrushSession, FreeTransformQuad, GuideAxis, HealingMode, HealingSession,
    LassoMode, Layer, LayerId, MarqueeMode, PaintTarget, PathSelectMode, PenSettings, PixelRect,
    ResampleFilter, SelectionOp, StrokeCap, StrokeJoin, StrokeMode, StrokeSession, TextLayer,
    TileCoord, ToolId, VectorContent, VectorFill, VectorPath, VectorShapeKind, VectorStroke,
    VectorSubpath, apply_gradient, apply_paint_bucket, apply_patch_tool, apply_smart_fill,
    magnetic_snap_point, translate_layer_tree,
};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::canvas_cache::{CanvasTextureCache, clamped_tile_doc_rect};
use crate::icons::draw_brush_preview;
use crate::panels::options_bar::{ToolOptions, show_exposure_modes, show_filter_brush_modes};
use crate::theme::current_palette;

const RULER_THICKNESS: f32 = 20.0;
const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RulerUnit {
    Pixels,
    Millimeters,
    Inches,
    Centimeters,
}

impl RulerUnit {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pixels => "Pixels",
            Self::Millimeters => "Millimeters",
            Self::Inches => "Inches",
            Self::Centimeters => "Centimeters",
        }
    }

    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Pixels => "px",
            Self::Millimeters => "mm",
            Self::Inches => "in",
            Self::Centimeters => "cm",
        }
    }

    pub fn pixels_per_unit(self, dpi: f32) -> f32 {
        let dpi = dpi.max(1.0);
        match self {
            Self::Pixels => 1.0,
            Self::Millimeters => dpi / 25.4,
            Self::Inches => dpi,
            Self::Centimeters => dpi / 2.54,
        }
    }
}

/// Screen-space mapping passed to host canvas overlays drawn inside `ViewportState::show_with_overlay`.
#[derive(Clone, Copy, Debug)]
pub struct CanvasScreenTransform {
    pub doc_rect: Rect,
    pub canvas_rect: Rect,
    pub center_doc: Vec2,
    pub zoom: f32,
}

impl CanvasScreenTransform {
    pub fn doc_to_screen(&self, p: [f32; 2]) -> Pos2 {
        let c = self.canvas_rect.center();
        pos2(
            c.x + (p[0] - self.center_doc.x) * self.zoom,
            c.y + (p[1] - self.center_doc.y) * self.zoom,
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct ActiveGuideDrag {
    id: u64,
    axis: GuideAxis,
}

enum ActiveToolSession {
    Stroke(Box<StrokeSession>),
    Clone(CloneSession),
    Healing(HealingSession),
    Filter(FilterBrushSession),
    DodgeBurn(DodgeBurnSession),
}

impl ActiveToolSession {
    fn set_pressure(&mut self, pressure: f32) {
        if let Self::Stroke(session) = self {
            session.set_pressure(pressure);
        }
    }

    fn continue_to(&mut self, doc: &mut CanvasDoc, pos: (f32, f32)) {
        match self {
            Self::Stroke(s) => s.continue_to(doc, pos),
            Self::Clone(s) => s.continue_to(doc, pos),
            Self::Healing(s) => s.continue_to(doc, pos),
            Self::Filter(s) => s.continue_to(doc, pos),
            Self::DodgeBurn(s) => s.continue_to(doc, pos),
        }
    }

    fn finish(self, doc: &mut CanvasDoc) {
        match self {
            Self::Stroke(s) => s.finish(doc),
            Self::Clone(s) => s.finish(doc),
            Self::Healing(s) => s.finish(doc),
            Self::Filter(s) => s.finish(doc),
            Self::DodgeBurn(s) => s.finish(doc),
        }
    }
}

#[derive(Clone, Copy)]
enum PathDragKind {
    Anchor { sp_idx: usize, pt_idx: usize },
    HandleIn { sp_idx: usize, pt_idx: usize },
    HandleOut { sp_idx: usize, pt_idx: usize },
    WholePath { last_doc: Pos2 },
}

#[derive(Clone)]
struct PathDragState {
    layer_id: LayerId,
    orig_path: VectorPath,
    kind: PathDragKind,
}

/// One in-canvas Type session: which layer, where the caret is, and the pre-edit snapshot
/// so committing records exactly one undo step.
#[derive(Clone, Debug)]
struct TextEditState {
    layer_id: LayerId,
    caret: usize,
    before: TextLayer,
    created: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextHandle {
    Body,
    Rotate,
    Corner(usize),
}

struct TextHandleDrag {
    layer_id: LayerId,
    handle: TextHandle,
    start_doc: Pos2,
    start: TextLayer,
    moved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformSubMode {
    FreeTransform,
    Scale,
    Rotate,
    Skew,
    Distort,
    Perspective,
}

impl TransformSubMode {
    pub const ALL: [Self; 6] = [
        Self::FreeTransform,
        Self::Scale,
        Self::Rotate,
        Self::Skew,
        Self::Distort,
        Self::Perspective,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::FreeTransform => "Free Transform",
            Self::Scale => "Scale",
            Self::Rotate => "Rotate",
            Self::Skew => "Skew",
            Self::Distort => "Distort",
            Self::Perspective => "Perspective",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformQuickOp {
    FlipH,
    FlipV,
    Rotate180,
    Rotate90CW,
    Rotate90CCW,
}

/// The last layer transform that can be replayed by Edit > Transform > Again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransformRecipe {
    FlipH,
    FlipV,
    Free {
        src_bounds: PixelRect,
        quad: FreeTransformQuad,
        filter: ResampleFilter,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransformHandle {
    Corner(usize),
    Edge(usize),
    Rotate,
    Move,
}

#[derive(Clone)]
pub struct FreeTransformState {
    pub layer_id: LayerId,
    pub src_bounds: PixelRect,
    pub quad: FreeTransformQuad,
    pub mode: TransformSubMode,
    active_handle: Option<TransformHandle>,
    drag_start_doc: Pos2,
    drag_start_quad: FreeTransformQuad,
    /// The layer as it was when the transform started; every preview is rebuilt from it.
    base: Option<Layer>,
    /// Box currently baked into the document, so a preview only recomputes when it moves.
    previewed: Option<FreeTransformQuad>,
}

#[derive(Clone, Copy)]
enum CropDragMode {
    Creating(Pos2),
    Moving {
        start_dp: Pos2,
        start_rect: PixelRect,
    },
    Corner {
        corner_idx: usize,
        start_rect: PixelRect,
    },
}

struct MoveDragState {
    layer_id: LayerId,
    start_doc: Pos2,
    before_layers: Vec<Layer>,
    last_dx: i32,
    last_dy: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportAction {
    None,
    StartFreeTransform,
    ShowFeatherDialog,
    ShowFillDialog,
    ShowStrokeDialog,
}

fn brush_hud_available(tool: ToolId, opts: &ToolOptions) -> bool {
    matches!(
        tool,
        ToolId::Brush
            | ToolId::Pencil
            | ToolId::Eraser
            | ToolId::BackgroundEraser
            | ToolId::CloneStamp
            | ToolId::BlurSharpen
            | ToolId::DodgeBurn
    ) || (tool == ToolId::SpotHealing && opts.healing.mode != HealingMode::Patch)
}

fn brush_hud_title(tool: ToolId, opts: &ToolOptions) -> &'static str {
    match tool {
        ToolId::Brush => "Brush",
        ToolId::Pencil => "Pencil",
        ToolId::Eraser => "Eraser",
        ToolId::BackgroundEraser => "Background Eraser",
        ToolId::CloneStamp => "Clone Stamp",
        ToolId::SpotHealing if opts.healing.mode == HealingMode::SpotHealing => "Spot Healing",
        ToolId::SpotHealing => "Healing Brush",
        ToolId::BlurSharpen => match opts.filter_brush.mode {
            FilterBrushMode::Blur => "Blur",
            FilterBrushMode::Sharpen => "Sharpen",
            FilterBrushMode::Smudge => "Smudge",
        },
        ToolId::DodgeBurn => match opts.dodge_burn.mode {
            ExposureMode::Dodge => "Dodge",
            ExposureMode::Burn => "Burn",
            ExposureMode::SpongeSaturate => "Sponge+",
            ExposureMode::SpongeDesaturate => "Sponge-",
        },
        _ => "Brush",
    }
}

fn show_percent_slider(ui: &mut egui::Ui, label: &str, value: &mut f32, min: f32) -> bool {
    show_percent_slider_range(ui, label, value, min, 100.0)
}

fn show_percent_slider_range(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    min: f32,
    max: f32,
) -> bool {
    let mut percent = *value * 100.0;
    if ui
        .add(
            egui::Slider::new(&mut percent, min..=max)
                .text(label)
                .fixed_decimals(0)
                .suffix("%"),
        )
        .changed()
    {
        *value = percent / 100.0;
        true
    } else {
        false
    }
}

/// Compact size row: an editable value aligned right, with the slider directly below it.
fn show_brush_hud_size(ui: &mut egui::Ui, diameter: &mut f32) -> bool {
    ui.horizontal(|ui| {
        ui.label("Size:");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_sized(
                vec2(72.0, 20.0),
                egui::DragValue::new(diameter)
                    .range(1.0..=500.0)
                    .speed(0.5)
                    .fixed_decimals(0)
                    .suffix(" px"),
            );
        });
    });
    ui.spacing_mut().slider_width = ui.available_width().clamp(160.0, 260.0);
    ui.add(
        egui::Slider::new(diameter, 1.0..=500.0)
            .logarithmic(true)
            .show_value(false),
    )
    .changed()
}

/// Compact hardness row with the same value-plus-slider pairing as size.
fn show_brush_hud_hardness(ui: &mut egui::Ui, hardness: &mut f32) -> bool {
    let mut percent = *hardness * 100.0;
    ui.horizontal(|ui| {
        ui.label("Hardness:");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_sized(
                vec2(72.0, 20.0),
                egui::DragValue::new(&mut percent)
                    .range(0.0..=100.0)
                    .speed(0.5)
                    .fixed_decimals(0)
                    .suffix("%"),
            );
        });
    });
    ui.spacing_mut().slider_width = ui.available_width().clamp(160.0, 260.0);
    let changed = ui
        .add(egui::Slider::new(&mut percent, 0.0..=100.0).show_value(false))
        .changed();
    if changed {
        *hardness = percent / 100.0;
    }
    changed
}

fn show_brush_hud_size_hardness(ui: &mut egui::Ui, diameter: &mut f32, hardness: &mut f32) -> bool {
    let mut changed = show_brush_hud_size(ui, diameter);
    ui.add_space(4.0);
    changed |= show_brush_hud_hardness(ui, hardness);
    changed
}

fn show_brush_hud_preset_cell(
    ui: &mut egui::Ui,
    name: &str,
    settings: BrushSettings,
    selected: bool,
) -> bool {
    let pal = current_palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(40.0, 36.0), Sense::click());
    let fill = if selected {
        pal.surface_alt
    } else {
        pal.well_bg
    };
    ui.painter().rect_filled(rect, 2.0, fill);
    ui.painter().rect_stroke(
        rect,
        2.0,
        Stroke::new(1.0, if selected { pal.guide_cyan } else { pal.border }),
        egui::StrokeKind::Inside,
    );
    draw_brush_preview(ui.painter(), rect.shrink(4.0), settings, pal.text);
    response
        .on_hover_text(format!("{name} - {:.0}px", settings.diameter))
        .clicked()
}

fn show_brush_hud_presets(ui: &mut egui::Ui, opts: &mut ToolOptions) -> bool {
    let current = opts.brush_preset_name.clone();
    let custom = opts.custom_brushes.clone();
    let mut chosen: Option<(String, BrushSettings)> = None;

    egui::ScrollArea::vertical()
        .id_salt("brush_hud_presets_scroll")
        .max_height(118.0)
        .show(ui, |ui| {
            egui::Grid::new("brush_hud_builtin_presets")
                .spacing([4.0, 4.0])
                .show(ui, |ui| {
                    for (index, preset) in BUILTIN_BRUSH_PRESETS.iter().enumerate() {
                        if show_brush_hud_preset_cell(
                            ui,
                            preset.name,
                            preset.settings,
                            current == preset.name,
                        ) {
                            chosen = Some((preset.name.to_string(), preset.settings));
                        }
                        if (index + 1) % 6 == 0 {
                            ui.end_row();
                        }
                    }
                });

            if !custom.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("My Brushes")
                        .small()
                        .color(current_palette(ui.ctx()).text_muted),
                );
                egui::Grid::new("brush_hud_custom_presets")
                    .spacing([4.0, 4.0])
                    .show(ui, |ui| {
                        for (index, preset) in custom.iter().enumerate() {
                            if show_brush_hud_preset_cell(
                                ui,
                                &preset.name,
                                preset.settings,
                                current == preset.name,
                            ) {
                                chosen = Some((preset.name.clone(), preset.settings));
                            }
                            if (index + 1) % 6 == 0 {
                                ui.end_row();
                            }
                        }
                    });
            }
        });

    if let Some((name, settings)) = chosen {
        opts.brush = settings;
        opts.brush_preset_name = name;
        true
    } else {
        false
    }
}

/// Brush-model view of the active tool for the header preview. The tip renderer only reads shape,
/// hardness, and strength, so no other fields need mapping here.
fn brush_hud_preview_settings(tool: ToolId, opts: &ToolOptions) -> BrushSettings {
    let tip = |hardness: f32, strength: f32| BrushSettings {
        hardness,
        opacity: 1.0,
        flow: strength,
        ..BrushSettings::DEFAULT_INIT
    };
    match tool {
        ToolId::Brush => opts.brush,
        ToolId::Pencil => opts.pencil.as_brush(),
        ToolId::Eraser => {
            let strength = opts.eraser.flow * opts.eraser.opacity;
            match opts.eraser.mode {
                // The stroke engine paints block dabs as hard squares, not softened rounds.
                EraserMode::Block => BrushSettings {
                    tip_shape: BrushTipShape::Square,
                    ..tip(1.0, strength)
                },
                EraserMode::Brush => tip(opts.eraser.hardness, strength),
            }
        }
        ToolId::BackgroundEraser => opts.background_eraser.as_brush(),
        ToolId::CloneStamp => tip(
            opts.clone_stamp.hardness,
            opts.clone_stamp.flow * opts.clone_stamp.opacity,
        ),
        ToolId::SpotHealing => tip(opts.healing.hardness, opts.healing.opacity),
        ToolId::BlurSharpen => tip(opts.filter_brush.hardness, opts.filter_brush.strength),
        ToolId::DodgeBurn => tip(opts.dodge_burn.hardness, opts.dodge_burn.exposure),
        _ => BrushSettings::DEFAULT_INIT,
    }
}

/// Live tip preview using the same renderer as the preset cells. Dabs repeat at the spacing
/// interval, so shape, hardness, spacing, and strength all move with their controls.
fn show_brush_hud_live_preview(ui: &mut egui::Ui, settings: BrushSettings) {
    let pal = current_palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(84.0, 26.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, pal.well_bg);
    painter.rect_stroke(
        rect,
        2.0,
        Stroke::new(1.0, pal.border),
        egui::StrokeKind::Inside,
    );

    let inner = rect.shrink2(vec2(4.0, 4.0));
    let tip_side = inner.height();
    let step = (settings.spacing.clamp(0.01, 4.0) * tip_side).max(1.0);
    let strength = (settings.opacity * settings.flow).clamp(0.2, 1.0);
    let color = Color32::from_rgba_unmultiplied(
        pal.text.r(),
        pal.text.g(),
        pal.text.b(),
        (strength * 255.0) as u8,
    );

    let mut center_x = inner.left() + tip_side * 0.5;
    while center_x <= inner.right() - tip_side * 0.5 + 0.5 {
        draw_brush_preview(
            &painter,
            Rect::from_center_size(pos2(center_x, inner.center().y), Vec2::splat(tip_side)),
            settings,
            color,
        );
        center_x += step;
    }
}

fn show_brush_hud(ui: &mut egui::Ui, tool: ToolId, opts: &mut ToolOptions) {
    ui.set_min_width(300.0);

    ui.horizontal(|ui| {
        ui.strong(brush_hud_title(tool, opts));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            show_brush_hud_live_preview(ui, brush_hud_preview_settings(tool, opts));
        });
    });
    ui.separator();

    if tool == ToolId::Brush {
        let mut changed =
            show_brush_hud_size_hardness(ui, &mut opts.brush.diameter, &mut opts.brush.hardness);
        ui.separator();
        if show_brush_hud_presets(ui, opts) {
            ui.close();
            return;
        }
        ui.separator();
        changed |= show_percent_slider(ui, "Opacity", &mut opts.brush.opacity, 1.0);
        changed |= show_percent_slider(ui, "Flow", &mut opts.brush.flow, 1.0);
        changed |= show_percent_slider_range(ui, "Spacing", &mut opts.brush.spacing, 1.0, 200.0);
        if changed {
            opts.brush_preset_name = "Custom".to_string();
        }
        return;
    }

    match tool {
        ToolId::Pencil => {
            show_brush_hud_size(ui, &mut opts.pencil.diameter);
            ui.separator();
            show_percent_slider(ui, "Opacity", &mut opts.pencil.opacity, 1.0);
        }
        ToolId::Eraser => {
            ui.horizontal(|ui| {
                ui.label("Mode:");
                ui.selectable_value(&mut opts.eraser.mode, EraserMode::Brush, "Brush");
                ui.selectable_value(&mut opts.eraser.mode, EraserMode::Block, "Block");
            });
            if opts.eraser.mode == EraserMode::Brush {
                show_brush_hud_size_hardness(
                    ui,
                    &mut opts.eraser.diameter,
                    &mut opts.eraser.hardness,
                );
            } else {
                show_brush_hud_size(ui, &mut opts.eraser.diameter);
            }
            ui.separator();
            show_percent_slider(ui, "Opacity", &mut opts.eraser.opacity, 1.0);
        }
        ToolId::BackgroundEraser => {
            show_brush_hud_size_hardness(
                ui,
                &mut opts.background_eraser.diameter,
                &mut opts.background_eraser.hardness,
            );
            ui.separator();
            show_percent_slider(ui, "Opacity", &mut opts.background_eraser.opacity, 1.0);
        }
        ToolId::CloneStamp => {
            show_brush_hud_size_hardness(
                ui,
                &mut opts.clone_stamp.diameter,
                &mut opts.clone_stamp.hardness,
            );
            ui.separator();
            show_percent_slider(ui, "Opacity", &mut opts.clone_stamp.opacity, 1.0);
        }
        ToolId::SpotHealing => {
            show_brush_hud_size_hardness(
                ui,
                &mut opts.healing.diameter,
                &mut opts.healing.hardness,
            );
            ui.separator();
            show_percent_slider(ui, "Opacity", &mut opts.healing.opacity, 1.0);
        }
        ToolId::BlurSharpen => {
            ui.horizontal(|ui| {
                show_filter_brush_modes(ui, &mut opts.filter_brush.mode);
            });
            show_brush_hud_size_hardness(
                ui,
                &mut opts.filter_brush.diameter,
                &mut opts.filter_brush.hardness,
            );
            ui.separator();
            show_percent_slider(ui, "Strength", &mut opts.filter_brush.strength, 1.0);
        }
        ToolId::DodgeBurn => {
            ui.horizontal(|ui| {
                show_exposure_modes(ui, &mut opts.dodge_burn.mode);
            });
            show_brush_hud_size_hardness(
                ui,
                &mut opts.dodge_burn.diameter,
                &mut opts.dodge_burn.hardness,
            );
            ui.separator();
            show_percent_slider(ui, "Exposure", &mut opts.dodge_burn.exposure, 1.0);
        }
        _ => {}
    }
}

/// The interactive edit that currently owns the document. Undo, tool changes, layer selection and
/// closing a tab consult this before acting, so nothing can move underneath a live session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditSession {
    Transform,
    Crop,
    Paint,
}

/// Interactive camera, rulers, guides, selection gestures, Free Transform, Crop, and active retouching state.
pub struct ViewportState {
    pub center_doc: Vec2,
    pub zoom: f32,
    pub show_rulers: bool,
    pub ruler_unit: RulerUnit,
    pub show_guides: bool,
    pub show_grid: bool,
    pub grid_size: f32,
    pub snap_to_grid: bool,
    /// When true, draw solid white paper behind the document instead of the transparency checkerboard.
    pub white_paper: bool,
    pub last_cursor_doc: Option<Pos2>,
    pub free_transform: Option<FreeTransformState>,
    pub last_transform: Option<TransformRecipe>,
    pub crop_rect: Option<PixelRect>,
    crop_drag: Option<CropDragMode>,
    /// Last crop `target_size` that was applied to the box, so typing W/H resizes once instead of
    /// fighting a cancelled crop every frame.
    crop_target_applied: Option<(u32, u32)>,
    move_drag: Option<MoveDragState>,
    last_canvas_rect: Rect,
    pan_last_screen: Option<Pos2>,
    /// True from a press that began on the canvas until it is released. Raw pointer flags are
    /// global, so this keeps a popup press from sampling, panning, or painting behind it.
    canvas_press_active: bool,
    last_stroke_doc: Option<Pos2>,
    dragging_guide: Option<ActiveGuideDrag>,
    active_session: Option<ActiveToolSession>,
    marquee_drag: Option<(Pos2, Pos2)>,
    lasso_points: Vec<(f32, f32)>,
    lasso_dragging: bool,
    patch_drag: Option<(Pos2, Pos2)>,
    gradient_drag: Option<(Pos2, Pos2)>,
    box_drag: Option<(Pos2, Pos2)>,
    shape_drag: Option<(Pos2, Pos2)>,
    pen_points: Vec<AnchorPoint>,
    pen_dragging_handle: bool,
    path_drag: Option<PathDragState>,
    text_edit: Option<TextEditState>,
    text_handle_drag: Option<TextHandleDrag>,
    /// Press and current point while dragging out a new text box.
    text_pending: Option<(Pos2, Pos2)>,
    pub clone_source_anchor: Option<Pos2>,
    clone_aligned_offset: Option<Vec2>,
    pub heal_source_anchor: Option<Pos2>,
    /// Latest stylus force reported by the platform; `1.0` for mice and unsupported tablets.
    tablet_pressure: f32,
    needs_initial_fit: bool,
    pending_fit_rect: Option<Rect>,
    onion_skin_cache: Option<(usize, usize, egui::TextureHandle)>,
}

impl Default for ViewportState {
    fn default() -> Self {
        Self::new()
    }
}

/// Keeps a primary press owned by the canvas for its whole lifetime. Raw egui button state is
/// global, and an ultra-fast click can report press and release in the same frame: the press
/// wins that frame so the click is still delivered, then the latch clears once no button is down.
fn latch_canvas_press(active: bool, pressed: bool, down: bool, pointer_on_canvas: bool) -> bool {
    if pressed {
        pointer_on_canvas
    } else if down {
        active
    } else {
        false
    }
}

impl ViewportState {
    pub fn new() -> Self {
        Self {
            center_doc: vec2(400.0, 300.0),
            zoom: 1.0,
            show_rulers: true,
            ruler_unit: RulerUnit::Pixels,
            show_guides: true,
            show_grid: false,
            grid_size: 50.0,
            snap_to_grid: false,
            white_paper: false,
            last_cursor_doc: None,
            free_transform: None,
            last_transform: None,
            crop_rect: None,
            crop_drag: None,
            crop_target_applied: None,
            move_drag: None,
            last_canvas_rect: Rect::NOTHING,
            pan_last_screen: None,
            canvas_press_active: false,
            last_stroke_doc: None,
            dragging_guide: None,
            active_session: None,
            marquee_drag: None,
            lasso_points: Vec::new(),
            lasso_dragging: false,
            patch_drag: None,
            gradient_drag: None,
            box_drag: None,
            shape_drag: None,
            pen_points: Vec::new(),
            pen_dragging_handle: false,
            path_drag: None,
            text_edit: None,
            text_handle_drag: None,
            text_pending: None,
            clone_source_anchor: None,
            clone_aligned_offset: None,
            heal_source_anchor: None,
            tablet_pressure: 1.0,
            needs_initial_fit: true,
            pending_fit_rect: None,
            onion_skin_cache: None,
        }
    }

    pub fn request_fit(&mut self) {
        self.needs_initial_fit = true;
        self.pending_fit_rect = None;
    }

    pub fn active_edit_session(&self) -> Option<EditSession> {
        if self.free_transform.is_some() {
            Some(EditSession::Transform)
        } else if self.crop_rect.is_some() {
            Some(EditSession::Crop)
        } else if self.active_session.is_some() {
            Some(EditSession::Paint)
        } else {
            None
        }
    }

    /// Ends the open session the way the editor does when another tool takes over: a transform or
    /// crop commits, a stroke finishes. Returns whether a session was open.
    pub fn commit_edit_session(
        &mut self,
        doc: &mut CanvasDoc,
        filter: ResampleFilter,
        delete_cropped: bool,
        crop_angle: f32,
    ) -> bool {
        let was_open = self.active_edit_session().is_some();
        if self.free_transform.is_some() {
            self.commit_free_transform(doc, filter);
        }
        if self.crop_rect.is_some() {
            self.commit_crop(doc, delete_cropped, crop_angle);
        }
        if let Some(session) = self.active_session.take() {
            session.finish(doc);
        }
        was_open
    }

    /// Throws the session away without keeping its result; used when the document goes away.
    pub fn discard_edit_session(&mut self, doc: &mut CanvasDoc) {
        self.cancel_free_transform(doc);
        self.cancel_crop();
        if let Some(session) = self.active_session.take() {
            session.finish(doc);
        }
    }

    pub fn begin_free_transform(&mut self, doc: &CanvasDoc) {
        let layer_id = doc.active_layer_id;
        // Groups have no transform of their own, and live adjustment/filter layers own no pixels;
        // opening a box that cannot move anything is worse than not opening one.
        if doc.layer(layer_id).is_some_and(|l| !l.is_transformable()) {
            return;
        }
        let bounds = doc.layer_bounds(layer_id);
        if bounds.is_empty() {
            return;
        }
        let quad = FreeTransformQuad::from_rect(bounds);
        self.free_transform = Some(FreeTransformState {
            layer_id,
            src_bounds: bounds,
            quad,
            mode: TransformSubMode::FreeTransform,
            active_handle: None,
            drag_start_doc: Pos2::ZERO,
            drag_start_quad: quad,
            base: doc.layer(layer_id).cloned(),
            previewed: None,
        });
    }

    pub fn commit_free_transform(&mut self, doc: &mut CanvasDoc, filter: ResampleFilter) -> bool {
        let Some(ft) = self.free_transform.take() else {
            return false;
        };
        let recipe = TransformRecipe::Free {
            src_bounds: ft.src_bounds,
            quad: ft.quad,
            filter,
        };
        let Some(base) = ft.base else {
            let applied = doc.apply_free_transform(ft.layer_id, ft.src_bounds, ft.quad, filter);
            if applied {
                self.last_transform = Some(recipe);
            }
            return applied;
        };
        if quads_close(&ft.quad, &FreeTransformQuad::from_rect(ft.src_bounds)) {
            // The box never moved, so put the pristine layer back without a history step.
            doc.restore_layer(ft.layer_id, base);
            return false;
        }
        // Bake the final result with the chosen resample filter, then record one history step.
        if !doc.preview_free_transform(ft.layer_id, &base, ft.src_bounds, ft.quad, filter) {
            doc.restore_layer(ft.layer_id, base);
            return false;
        }
        let committed = doc.commit_previewed_transform(ft.layer_id, base);
        if committed {
            self.last_transform = Some(recipe);
        }
        committed
    }

    pub fn cancel_free_transform(&mut self, doc: &mut CanvasDoc) {
        if let Some(ft) = self.free_transform.take()
            && let Some(base) = ft.base
        {
            doc.restore_layer(ft.layer_id, base);
        }
    }

    /// Rebuilds the transformed layer from the box, so the canvas follows the box live instead of
    /// only changing when the transform is committed.
    fn refresh_free_transform_preview(&mut self, doc: &mut CanvasDoc) {
        let Some(ft) = self.free_transform.as_mut() else {
            return;
        };
        if ft
            .previewed
            .is_some_and(|prev| quads_close(&prev, &ft.quad))
        {
            return;
        }
        let (id, src_bounds, quad) = (ft.layer_id, ft.src_bounds, ft.quad);
        let base = ft.base.take();
        if let Some(base) = &base {
            // Nearest keeps a drag responsive; the chosen filter is applied when committed.
            doc.preview_free_transform(id, base, src_bounds, quad, ResampleFilter::Nearest);
        }
        ft.base = base;
        ft.previewed = Some(quad);
    }

    pub fn apply_transform_quick_op(&mut self, op: TransformQuickOp) {
        let Some(ft) = self.free_transform.as_mut() else {
            return;
        };
        let c = &mut ft.quad.corners;
        match op {
            TransformQuickOp::FlipH => {
                c.swap(0, 1);
                c.swap(3, 2);
            }
            TransformQuickOp::FlipV => {
                c.swap(0, 3);
                c.swap(1, 2);
            }
            TransformQuickOp::Rotate180 => {
                c.swap(0, 2);
                c.swap(1, 3);
            }
            TransformQuickOp::Rotate90CW => {
                ft.quad.rotate(std::f32::consts::FRAC_PI_2);
            }
            TransformQuickOp::Rotate90CCW => {
                ft.quad.rotate(-std::f32::consts::FRAC_PI_2);
            }
        }
    }

    /// Replays the last layer transform on the active layer.
    pub fn repeat_last_transform(&mut self, doc: &mut CanvasDoc) -> bool {
        let Some(recipe) = self.last_transform else {
            return false;
        };
        match recipe {
            TransformRecipe::FlipH => doc.flip_layer(doc.active_layer_id, true),
            TransformRecipe::FlipV => doc.flip_layer(doc.active_layer_id, false),
            TransformRecipe::Free {
                src_bounds,
                quad,
                filter,
            } => {
                let id = doc.active_layer_id;
                if doc.layer(id).is_some_and(|layer| !layer.is_transformable()) {
                    return false;
                }
                let target = doc.layer_bounds(id);
                if target.is_empty() || src_bounds.is_empty() {
                    return false;
                }
                let dst = remap_transform_quad(quad, src_bounds, target);
                doc.apply_free_transform(id, target, dst, filter)
            }
        }
    }

    pub fn commit_crop(
        &mut self,
        doc: &mut CanvasDoc,
        delete_cropped: bool,
        crop_angle: f32,
    ) -> bool {
        self.crop_target_applied = None;
        let Some(rect) = self.crop_rect.take() else {
            return false;
        };
        self.crop_drag = None;
        doc.crop_document_rotated(rect, crop_angle, delete_cropped)
    }

    pub fn cancel_crop(&mut self) {
        self.crop_rect = None;
        self.crop_drag = None;
        self.crop_target_applied = None;
    }

    pub fn has_pen_points(&self) -> bool {
        !self.pen_points.is_empty()
    }

    pub fn commit_pen_path(&mut self, doc: &mut CanvasDoc, pen: &PenSettings, closed: bool) {
        if self.pen_points.len() >= 2 {
            let path = VectorPath {
                subpaths: vec![VectorSubpath {
                    points: self.pen_points.clone(),
                    closed,
                }],
            };
            let fill = if pen.has_fill && closed {
                VectorFill::Solid(doc.foreground)
            } else {
                VectorFill::None
            };
            let stroke = if pen.has_stroke {
                Some(VectorStroke {
                    color: doc.background,
                    width: pen.stroke_width.max(0.5),
                    cap: StrokeCap::Round,
                    join: StrokeJoin::Round,
                    dash: Vec::new(),
                })
            } else {
                None
            };
            let n = doc.layers.len() + 1;
            doc.add_vector_layer(
                format!("Path {n}"),
                VectorContent::Path { path, fill, stroke },
                Affine2D::IDENTITY,
            );
        }
        self.pen_points.clear();
        self.pen_dragging_handle = false;
    }

    pub fn cancel_pen_path(&mut self) {
        self.pen_points.clear();
        self.pen_dragging_handle = false;
    }

    pub fn commit_active_lasso(&mut self, doc: &mut CanvasDoc, op: SelectionOp) {
        if self.lasso_points.len() >= 3 {
            doc.apply_lasso_polygon(&self.lasso_points, op);
        }
        self.lasso_points.clear();
        self.lasso_dragging = false;
    }

    pub fn cancel_active_lasso(&mut self) {
        self.lasso_points.clear();
        self.lasso_dragging = false;
        self.marquee_drag = None;
        self.patch_drag = None;
    }

    /// Screen-space rect of the canvas area laid out on the previous frame.
    pub fn canvas_rect(&self) -> Rect {
        self.last_canvas_rect
    }

    pub fn fit_to_last_rect(&mut self, doc: &CanvasDoc) {
        if self.last_canvas_rect.width() > 20.0 && self.last_canvas_rect.height() > 20.0 {
            self.fit_to_rect(doc, self.last_canvas_rect);
        } else {
            self.needs_initial_fit = true;
        }
    }

    pub fn fit_to_rect(&mut self, doc: &CanvasDoc, canvas_rect: Rect) {
        let pad = 36.0;
        let avail_w = (canvas_rect.width() - pad).max(32.0);
        let avail_h = (canvas_rect.height() - pad).max(32.0);
        let zx = avail_w / doc.width as f32;
        let zy = avail_h / doc.height as f32;
        self.zoom = zx.min(zy).clamp(MIN_ZOOM, MAX_ZOOM);
        self.center_doc = vec2(doc.width as f32 * 0.5, doc.height as f32 * 0.5);
        self.needs_initial_fit = false;
        self.pending_fit_rect = None;
    }

    pub fn set_zoom_100(&mut self, doc: &CanvasDoc) {
        self.zoom = 1.0;
        self.center_doc = vec2(doc.width as f32 * 0.5, doc.height as f32 * 0.5);
        self.needs_initial_fit = false;
    }

    pub fn step_zoom(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    }

    #[inline]
    pub fn doc_to_screen(&self, canvas_rect: Rect, doc_pos: Pos2) -> Pos2 {
        let center_screen = canvas_rect.center();
        pos2(
            center_screen.x + (doc_pos.x - self.center_doc.x) * self.zoom,
            center_screen.y + (doc_pos.y - self.center_doc.y) * self.zoom,
        )
    }

    #[inline]
    pub fn screen_to_doc(&self, canvas_rect: Rect, screen_pos: Pos2) -> Pos2 {
        let center_screen = canvas_rect.center();
        pos2(
            self.center_doc.x + (screen_pos.x - center_screen.x) / self.zoom,
            self.center_doc.y + (screen_pos.y - center_screen.y) / self.zoom,
        )
    }

    /// Snaps a document-space point to the visible grid, when grid snapping is enabled.
    #[inline]
    pub fn snap_doc_point(&self, p: Pos2) -> Pos2 {
        if !self.snap_to_grid || self.grid_size <= 0.0 {
            return p;
        }
        pos2(self.snap_doc_value(p.x), self.snap_doc_value(p.y))
    }

    #[inline]
    pub fn snap_doc_value(&self, value: f32) -> f32 {
        if !self.snap_to_grid || self.grid_size <= 0.0 {
            value
        } else {
            (value / self.grid_size).round() * self.grid_size
        }
    }

    #[inline]
    pub fn doc_view_rect(&self) -> Rect {
        if self.last_canvas_rect == Rect::NOTHING || self.last_canvas_rect.width() <= 1.0 {
            return Rect::NOTHING;
        }
        let min = self.screen_to_doc(self.last_canvas_rect, self.last_canvas_rect.min);
        let max = self.screen_to_doc(self.last_canvas_rect, self.last_canvas_rect.max);
        Rect::from_min_max(min, max)
    }

    pub fn zoom_at_screen_pos(&mut self, canvas_rect: Rect, screen_pos: Pos2, factor: f32) {
        let before = self.screen_to_doc(canvas_rect, screen_pos);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let center_screen = canvas_rect.center();
        self.center_doc = vec2(
            before.x - (screen_pos.x - center_screen.x) / self.zoom,
            before.y - (screen_pos.y - center_screen.y) / self.zoom,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        doc: &mut CanvasDoc,
        tex_cache: &mut CanvasTextureCache,
        active_tool: ToolId,
        opts: &mut ToolOptions,
        space_held: bool,
        status_message: &mut Option<String>,
    ) -> ViewportAction {
        self.show_with_overlay(
            ui,
            doc,
            tex_cache,
            active_tool,
            opts,
            space_held,
            status_message,
            |_, _| {},
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_with_overlay(
        &mut self,
        ui: &mut egui::Ui,
        doc: &mut CanvasDoc,
        tex_cache: &mut CanvasTextureCache,
        active_tool: ToolId,
        opts: &mut ToolOptions,
        space_held: bool,
        status_message: &mut Option<String>,
        mut overlay: impl FnMut(&egui::Painter, &CanvasScreenTransform),
    ) -> ViewportAction {
        let pal = current_palette(ui.ctx());
        let full_rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full_rect, 0.0, pal.canvas_bg);

        let ruler_offset = if self.show_rulers {
            RULER_THICKNESS
        } else {
            0.0
        };
        let canvas_rect = Rect::from_min_max(
            pos2(
                full_rect.min.x + ruler_offset,
                full_rect.min.y + ruler_offset,
            ),
            full_rect.max,
        );
        self.last_canvas_rect = canvas_rect;

        // Until the window's real geometry arrives egui reports a placeholder 10000x10000
        // viewport, and fitting to that locks in a nonsense zoom. Wait until the measured
        // canvas rect has held steady for a frame before doing the initial fit.
        let rect_is_steady = self.pending_fit_rect.is_some_and(|prev: Rect| {
            (prev.width() - canvas_rect.width()).abs() < 1.0
                && (prev.height() - canvas_rect.height()).abs() < 1.0
        });
        if self.needs_initial_fit && canvas_rect.width() > 20.0 && canvas_rect.height() > 20.0 {
            if rect_is_steady {
                self.fit_to_rect(doc, canvas_rect);
            } else {
                self.pending_fit_rect = Some(canvas_rect);
            }
        }

        let response = ui.allocate_rect(full_rect, Sense::click_and_drag());
        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        // Raw pointer flags are global, so a press that belongs to the brush HUD or another popup
        // above the canvas must not also reach the canvas.
        let pointer_on_canvas = response.contains_pointer() && !ui.ctx().any_popup_open();
        let raw_primary_pressed = ui.input(|i| i.pointer.primary_pressed());
        let raw_primary_down = ui.input(|i| i.pointer.primary_down());
        // Latch the press for its whole life: a drag that began on the canvas keeps working
        // when it crosses a popup, while a press that began in a popup never reaches the image.
        self.canvas_press_active = latch_canvas_press(
            self.canvas_press_active,
            raw_primary_pressed,
            raw_primary_down,
            pointer_on_canvas,
        );
        let primary_pressed = raw_primary_pressed && self.canvas_press_active;
        let primary_down = raw_primary_down && self.canvas_press_active;
        let primary_released = ui.input(|i| i.pointer.primary_released());
        let double_clicked = response.double_clicked();
        // A middle-button pan is gated the same way, but continues once it has started so the
        // pointer can pass over a popup mid-drag.
        let middle_down = ui.input(|i| i.pointer.middle_down())
            && (pointer_on_canvas || self.pan_last_screen.is_some());
        let alt_held = ui.input(|i| i.modifiers.alt);
        let shift_held = ui.input(|i| i.modifiers.shift);
        let cmd_held = ui.input(|i| i.modifiers.command);
        // An ultra-fast click reports its press and release in one frame, with `primary_down`
        // already false. Every gesture below is an if/else chain that would otherwise drop the
        // release, so the release is replayed on its own after each press phase. A release that
        // ends an older click while a new press is still held stays a normal press frame.
        let same_frame_click = primary_pressed && primary_released && !raw_primary_down;

        // A canvas click must release focus left behind by a dialog/text field; otherwise
        // `text_edit_focused` can keep global shortcuts such as Ctrl+C/X/V disabled.
        if (primary_pressed || double_clicked)
            && self.text_edit.is_none()
            && let Some(id) = ui.ctx().memory(|memory| memory.focused())
        {
            ui.ctx().memory_mut(|memory| memory.surrender_focus(id));
        }

        // egui exposes stylus force on touch events; mice and unsupported backends report none.
        let mut touch_force = None;
        let mut touch_ended = false;
        ui.input(|i| {
            for event in &i.events {
                if let egui::Event::Touch { force, phase, .. } = event {
                    match phase {
                        egui::TouchPhase::Start | egui::TouchPhase::Move => {
                            if let Some(force) = force {
                                touch_force = Some(*force);
                            }
                        }
                        egui::TouchPhase::End | egui::TouchPhase::Cancel => touch_ended = true,
                    }
                }
            }
        });
        if touch_ended || primary_released {
            self.tablet_pressure = 1.0;
        } else if let Some(force) = touch_force {
            self.tablet_pressure = if force.is_finite() {
                force.clamp(0.0, 1.0)
            } else {
                1.0
            };
        }
        let stroke_pressure = self.tablet_pressure;

        if let Some(pos) = pointer_pos {
            if canvas_rect.contains(pos) {
                self.last_cursor_doc = Some(self.screen_to_doc(canvas_rect, pos));
            } else {
                self.last_cursor_doc = None;
            }
        }

        // Scroll-wheel / Alt+Scroll zoom toward cursor.
        let scroll_delta = ui.input(|i| i.smooth_scroll_delta);
        if scroll_delta.y.abs() > 0.1
            && let Some(pos) = pointer_pos
            && canvas_rect.contains(pos)
            && pointer_on_canvas
        {
            let factor = (1.0 + scroll_delta.y * 0.002).clamp(0.5, 2.0);
            self.zoom_at_screen_pos(canvas_rect, pos, factor);
        }

        self.handle_guide_interaction(
            ui,
            doc,
            full_rect,
            canvas_rect,
            pointer_pos,
            primary_pressed,
            primary_down,
            primary_released && !same_frame_click,
        );
        if same_frame_click {
            self.handle_guide_interaction(
                ui,
                doc,
                full_rect,
                canvas_rect,
                pointer_pos,
                false,
                false,
                true,
            );
        }

        // Space is a character while typing into a text box, so it must not grab the hand.
        let is_panning_mode =
            (space_held && self.text_edit.is_none()) || active_tool == ToolId::Hand || middle_down;
        if self.dragging_guide.is_none() {
            if is_panning_mode {
                if let Some(pos) = pointer_pos {
                    if (primary_down || middle_down) && full_rect.contains(pos) {
                        if let Some(prev) = self.pan_last_screen {
                            let delta = pos - prev;
                            self.center_doc -= delta / self.zoom;
                        }
                        self.pan_last_screen = Some(pos);
                    } else {
                        self.pan_last_screen = None;
                    }
                } else {
                    self.pan_last_screen = None;
                }
            } else {
                self.pan_last_screen = None;
            }

            if !is_panning_mode {
                if self.free_transform.is_some() {
                    if self.text_edit.is_some() {
                        self.commit_text_edit(doc);
                    }
                    self.handle_free_transform_input(
                        canvas_rect,
                        pointer_pos,
                        primary_pressed,
                        primary_down,
                        primary_released && !same_frame_click,
                        shift_held,
                        alt_held,
                        cmd_held,
                    );
                    if same_frame_click {
                        self.handle_free_transform_input(
                            canvas_rect,
                            pointer_pos,
                            false,
                            false,
                            true,
                            shift_held,
                            alt_held,
                            cmd_held,
                        );
                    }
                    self.refresh_free_transform_preview(doc);
                } else {
                    let mod_sel_op = selection_op_for_modifiers(
                        shift_held,
                        alt_held,
                        cmd_held,
                        opts.selection_op,
                    );
                    self.update_text_editing(ui, doc, active_tool);
                    self.handle_tool_frame(
                        doc,
                        canvas_rect,
                        active_tool,
                        opts,
                        mod_sel_op,
                        pointer_pos,
                        primary_pressed,
                        primary_down,
                        primary_released,
                        double_clicked,
                        alt_held,
                        shift_held,
                        response.clicked(),
                        stroke_pressure,
                        status_message,
                    );
                }
            } else if !primary_down && let Some(session) = self.active_session.take() {
                session.finish(doc);
            }
        }

        // Compute visible document tiles and sync GPU texture cache.
        let top_left_doc = self.screen_to_doc(canvas_rect, canvas_rect.min);
        let bot_right_doc = self.screen_to_doc(canvas_rect, canvas_rect.max);
        let vx0 = (top_left_doc.x.floor() as i32).max(0);
        let vy0 = (top_left_doc.y.floor() as i32).max(0);
        let vx1 = (bot_right_doc.x.ceil() as i32).min(doc.width as i32);
        let vy1 = (bot_right_doc.y.ceil() as i32).min(doc.height as i32);

        let visible_rect = if vx1 > vx0 && vy1 > vy0 {
            PixelRect::new(vx0, vy0, (vx1 - vx0) as u32, (vy1 - vy0) as u32)
        } else {
            PixelRect::EMPTY
        };
        let visible_tiles: Vec<TileCoord> = visible_rect.covered_tiles().collect();
        let use_nearest = self.zoom >= 4.0;
        let on_screen_long =
            doc.width.max(doc.height) as f32 * self.zoom * ui.ctx().pixels_per_point();
        tex_cache.sync_visible_tiles(ui.ctx(), doc, &visible_tiles, use_nearest, on_screen_long);

        // Paint clipped canvas contents.
        let canvas_painter = ui.painter_at(canvas_rect);
        let doc_min_screen = self.doc_to_screen(canvas_rect, pos2(0.0, 0.0));
        let doc_max_screen =
            self.doc_to_screen(canvas_rect, pos2(doc.width as f32, doc.height as f32));
        let doc_screen_rect = Rect::from_min_max(doc_min_screen, doc_max_screen);

        canvas_painter.rect_filled(
            doc_screen_rect.translate(vec2(3.0, 3.0)),
            0.0,
            Color32::from_rgba_unmultiplied(0, 0, 0, 90),
        );

        if self.white_paper {
            canvas_painter.rect_filled(doc_screen_rect, 0.0, Color32::WHITE);
        } else {
            let checker_id = tex_cache.checkerboard_texture(ui.ctx()).id();
            let checker_uv = Rect::from_min_max(
                pos2(0.0, 0.0),
                pos2(
                    (doc_screen_rect.width() / 16.0).max(0.1),
                    (doc_screen_rect.height() / 16.0).max(0.1),
                ),
            );
            canvas_painter.image(checker_id, doc_screen_rect, checker_uv, Color32::WHITE);
        }

        let full_uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        for coord in visible_tiles {
            if let Some(handle) = tex_cache.get_texture(coord) {
                let tile_doc = clamped_tile_doc_rect(coord, doc.width, doc.height);
                let smin =
                    self.doc_to_screen(canvas_rect, pos2(tile_doc.x as f32, tile_doc.y as f32));
                let smax = self.doc_to_screen(
                    canvas_rect,
                    pos2(tile_doc.right() as f32, tile_doc.bottom() as f32),
                );
                canvas_painter.image(
                    handle.id(),
                    Rect::from_min_max(smin, smax),
                    full_uv,
                    Color32::WHITE,
                );
            }
        }

        // Onion Skin previous-frame overlay for Frame Animation.
        if doc.timeline.onion_skin && doc.timeline.active_frame > 0 {
            let prev_idx = doc.timeline.active_frame - 1;
            let h_rev = doc.history.current_index();
            let needs_refresh = self
                .onion_skin_cache
                .as_ref()
                .is_none_or(|(idx, rev, _)| *idx != prev_idx || *rev != h_rev);
            if needs_refresh
                && let Some((ow, oh, rgba)) =
                    doc.render_frame_thumbnail_rgba8(prev_idx, doc.width.max(doc.height).min(512))
            {
                let img =
                    egui::ColorImage::from_rgba_unmultiplied([ow as usize, oh as usize], &rgba);
                let opts = egui::TextureOptions::LINEAR;
                let tex = ui.ctx().load_texture("imagebear_onion_skin", img, opts);
                self.onion_skin_cache = Some((prev_idx, h_rev, tex));
            }
            if let Some((cached_idx, _, tex)) = &self.onion_skin_cache
                && *cached_idx == prev_idx
            {
                canvas_painter.image(
                    tex.id(),
                    doc_screen_rect,
                    full_uv,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 76),
                );
            }
        }

        // Quick Mask overlay: red marks pixels outside the current selection.
        let quick_mask_id = if doc.quick_mask_active {
            tex_cache
                .quick_mask_texture(ui.ctx(), doc)
                .map(|tex| tex.id())
        } else {
            None
        };
        if let Some(id) = quick_mask_id {
            canvas_painter.image(id, doc_screen_rect, full_uv, Color32::WHITE);
        }

        let screen_transform = CanvasScreenTransform {
            doc_rect: doc_screen_rect,
            canvas_rect,
            center_doc: self.center_doc,
            zoom: self.zoom,
        };
        overlay(&canvas_painter, &screen_transform);

        // Pixel grid at >= 400% zoom.
        if self.zoom >= 4.0 && !visible_rect.is_empty() {
            let grid_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(128, 128, 128, 55));
            for px in visible_rect.x..=visible_rect.right() {
                let sx = self.doc_to_screen(canvas_rect, pos2(px as f32, 0.0)).x;
                canvas_painter.line_segment(
                    [
                        pos2(sx, doc_screen_rect.min.y.max(canvas_rect.min.y)),
                        pos2(sx, doc_screen_rect.max.y.min(canvas_rect.max.y)),
                    ],
                    grid_stroke,
                );
            }
            for py in visible_rect.y..=visible_rect.bottom() {
                let sy = self.doc_to_screen(canvas_rect, pos2(0.0, py as f32)).y;
                canvas_painter.line_segment(
                    [
                        pos2(doc_screen_rect.min.x.max(canvas_rect.min.x), sy),
                        pos2(doc_screen_rect.max.x.min(canvas_rect.max.x), sy),
                    ],
                    grid_stroke,
                );
            }
        }

        if self.show_grid && !visible_rect.is_empty() && self.grid_size > 0.0 {
            let screen_step = self.grid_size * self.zoom;
            if screen_step >= 4.0 {
                let grid_stroke =
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(180, 180, 180, 70));
                let line_top = doc_screen_rect.min.y.max(canvas_rect.min.y);
                let line_bottom = doc_screen_rect.max.y.min(canvas_rect.max.y);
                let line_left = doc_screen_rect.min.x.max(canvas_rect.min.x);
                let line_right = doc_screen_rect.max.x.min(canvas_rect.max.x);
                let mut gx = (visible_rect.x as f32 / self.grid_size).ceil() * self.grid_size;
                while gx <= visible_rect.right() as f32 {
                    let sx = self.doc_to_screen(canvas_rect, pos2(gx, 0.0)).x;
                    canvas_painter
                        .line_segment([pos2(sx, line_top), pos2(sx, line_bottom)], grid_stroke);
                    gx += self.grid_size;
                }
                let mut gy = (visible_rect.y as f32 / self.grid_size).ceil() * self.grid_size;
                while gy <= visible_rect.bottom() as f32 {
                    let sy = self.doc_to_screen(canvas_rect, pos2(0.0, gy)).y;
                    canvas_painter
                        .line_segment([pos2(line_left, sy), pos2(line_right, sy)], grid_stroke);
                    gy += self.grid_size;
                }
            }
        }

        canvas_painter.rect_stroke(
            doc_screen_rect,
            0.0,
            Stroke::new(1.0, Color32::from_rgb(24, 24, 24)),
            egui::StrokeKind::Outside,
        );

        // Cyan guides overlay.
        if self.show_guides {
            let guide_stroke = Stroke::new(1.0, pal.guide_cyan);
            for guide in &doc.guides {
                match guide.axis {
                    GuideAxis::Horizontal => {
                        let sy = self.doc_to_screen(canvas_rect, pos2(0.0, guide.position)).y;
                        if sy >= canvas_rect.min.y && sy <= canvas_rect.max.y {
                            canvas_painter.line_segment(
                                [pos2(canvas_rect.min.x, sy), pos2(canvas_rect.max.x, sy)],
                                guide_stroke,
                            );
                        }
                    }
                    GuideAxis::Vertical => {
                        let sx = self.doc_to_screen(canvas_rect, pos2(guide.position, 0.0)).x;
                        if sx >= canvas_rect.min.x && sx <= canvas_rect.max.x {
                            canvas_painter.line_segment(
                                [pos2(sx, canvas_rect.min.y), pos2(sx, canvas_rect.max.y)],
                                guide_stroke,
                            );
                        }
                    }
                }
            }
        }

        // Animated Marching Ants overlay for active selection.
        if !doc.selection.is_empty() && !doc.quick_mask_active {
            let time = ui.ctx().input(|i| i.time);
            let phase = ((time * 24.0) % 10.0) as f32;
            draw_marching_ants(&canvas_painter, self, canvas_rect, doc, phase);
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }

        // Live selection / patch drag previews.
        self.draw_tool_previews(
            &canvas_painter,
            canvas_rect,
            doc,
            active_tool,
            opts,
            pointer_pos,
            is_panning_mode,
        );

        // Rulers overlay on top & left.
        if self.show_rulers {
            self.draw_rulers(ui, doc, full_rect, canvas_rect, pointer_pos);
        }

        // Context-sensitive right-click canvas menu.
        let mut vp_action = ViewportAction::None;
        let has_transform = self.free_transform.is_some();
        let has_pen = !self.pen_points.is_empty();
        let active_is_vector = doc.active_layer().is_some_and(|l| l.is_vector());
        let transform_filter = opts.transform_filter;

        response.context_menu(|ui| {
            if has_transform {
                ui.strong("Free Transform Mode");
                ui.separator();
                if let Some(ft) = &mut self.free_transform {
                    for mode in TransformSubMode::ALL {
                        if ui.selectable_label(ft.mode == mode, mode.label()).clicked() {
                            ft.mode = mode;
                            ui.close();
                        }
                    }
                }
                ui.separator();
                if ui.button("Rotate 180°").clicked() {
                    self.apply_transform_quick_op(TransformQuickOp::Rotate180);
                    ui.close();
                }
                if ui.button("Rotate 90° CW").clicked() {
                    self.apply_transform_quick_op(TransformQuickOp::Rotate90CW);
                    ui.close();
                }
                if ui.button("Rotate 90° CCW").clicked() {
                    self.apply_transform_quick_op(TransformQuickOp::Rotate90CCW);
                    ui.close();
                }
                ui.separator();
                if ui.button("Flip Horizontal").clicked() {
                    self.apply_transform_quick_op(TransformQuickOp::FlipH);
                    ui.close();
                }
                if ui.button("Flip Vertical").clicked() {
                    self.apply_transform_quick_op(TransformQuickOp::FlipV);
                    ui.close();
                }
                ui.separator();
                if ui.button("Apply Transform (Enter)").clicked() {
                    self.commit_free_transform(doc, transform_filter);
                    ui.close();
                }
                if ui.button("Cancel Transform (Esc)").clicked() {
                    self.cancel_free_transform(doc);
                    ui.close();
                }
            } else if matches!(
                active_tool,
                ToolId::Marquee | ToolId::Lasso | ToolId::MagicWand
            ) {
                ui.strong("Selection");
                ui.separator();
                if ui.button("Deselect (Ctrl+D)").clicked() {
                    doc.deselect();
                    ui.close();
                }
                if ui.button("Select Inverse (Ctrl+Shift+I)").clicked() {
                    doc.invert_selection();
                    ui.close();
                }
                if ui.button("Feather...").clicked() {
                    vp_action = ViewportAction::ShowFeatherDialog;
                    ui.close();
                }
                ui.separator();
                if ui.button("Layer Via Copy (Ctrl+J)").clicked() {
                    doc.layer_via_copy();
                    ui.close();
                }
                if ui
                    .add_enabled(
                        !doc.selection.is_empty(),
                        egui::Button::new("Layer Via Cut (Ctrl+Shift+J)"),
                    )
                    .clicked()
                {
                    doc.layer_via_cut();
                    ui.close();
                }
                if ui.button("Fill...").clicked() {
                    vp_action = ViewportAction::ShowFillDialog;
                    ui.close();
                }
                if ui.button("Stroke...").clicked() {
                    vp_action = ViewportAction::ShowStrokeDialog;
                    ui.close();
                }
                ui.separator();
                if ui.button("Free Transform (Ctrl+T)").clicked() {
                    vp_action = ViewportAction::StartFreeTransform;
                    ui.close();
                }
            } else if brush_hud_available(active_tool, opts) {
                show_brush_hud(ui, active_tool, opts);
            } else if matches!(active_tool, ToolId::Pen | ToolId::PathSelection) {
                ui.strong("Path Actions");
                ui.separator();
                if has_pen {
                    if ui.button("Close & Commit Path").clicked() {
                        self.commit_pen_path(doc, &opts.pen, true);
                        ui.close();
                    }
                    if ui.button("Cancel Path").clicked() {
                        self.cancel_pen_path();
                        ui.close();
                    }
                } else if active_is_vector {
                    if ui.button("Make Selection").clicked() {
                        doc.vector_layer_to_selection(doc.active_layer_id);
                        ui.close();
                    }
                    if ui.button("Fill Path").clicked() {
                        doc.rasterize_layer(doc.active_layer_id);
                        ui.close();
                    }
                    if ui.button("Stroke Path w/ Brush").clicked() {
                        doc.stroke_vector_layer_with_brush(doc.active_layer_id, opts.brush);
                        ui.close();
                    }
                } else {
                    ui.weak("Draw or select a vector path");
                }
            } else if ui.button("Free Transform (Ctrl+T)").clicked() {
                vp_action = ViewportAction::StartFreeTransform;
                ui.close();
            }
        });

        vp_action
    }

    /// Runs one frame of canvas tool input, splitting a same-frame press and release into a
    /// press phase followed by a release-only phase so the gesture finalizes immediately.
    #[allow(clippy::too_many_arguments)]
    fn handle_tool_frame(
        &mut self,
        doc: &mut CanvasDoc,
        canvas_rect: Rect,
        active_tool: ToolId,
        opts: &ToolOptions,
        sel_op: SelectionOp,
        pointer_pos: Option<Pos2>,
        primary_pressed: bool,
        primary_down: bool,
        primary_released: bool,
        double_clicked: bool,
        alt_held: bool,
        shift_held: bool,
        clicked: bool,
        stroke_pressure: f32,
        status_message: &mut Option<String>,
    ) {
        let same_frame_click = primary_pressed && primary_released && !primary_down;
        self.handle_active_tool_input(
            doc,
            canvas_rect,
            active_tool,
            opts,
            sel_op,
            pointer_pos,
            primary_pressed,
            primary_down,
            primary_released && !same_frame_click,
            double_clicked,
            alt_held,
            shift_held,
            clicked,
            stroke_pressure,
            status_message,
        );
        if same_frame_click {
            self.handle_active_tool_input(
                doc,
                canvas_rect,
                active_tool,
                opts,
                sel_op,
                pointer_pos,
                false,
                false,
                true,
                false,
                alt_held,
                shift_held,
                false,
                stroke_pressure,
                status_message,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_active_tool_input(
        &mut self,
        doc: &mut CanvasDoc,
        canvas_rect: Rect,
        active_tool: ToolId,
        opts: &ToolOptions,
        sel_op: SelectionOp,
        pointer_pos: Option<Pos2>,
        primary_pressed: bool,
        primary_down: bool,
        primary_released: bool,
        double_clicked: bool,
        alt_held: bool,
        shift_held: bool,
        clicked: bool,
        stroke_pressure: f32,
        status_message: &mut Option<String>,
    ) {
        match active_tool {
            ToolId::Move => {
                if primary_pressed
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    self.move_drag = Some(MoveDragState {
                        layer_id: doc.active_layer_id,
                        start_doc: dp,
                        before_layers: doc.layers.clone(),
                        last_dx: 0,
                        last_dy: 0,
                    });
                } else if primary_down
                    && self.move_drag.is_some()
                    && let Some(pos) = pointer_pos
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    let drag = self.move_drag.as_mut().unwrap();
                    let dx = (dp.x - drag.start_doc.x).round() as i32;
                    let dy = (dp.y - drag.start_doc.y).round() as i32;
                    if (dx, dy) != (drag.last_dx, drag.last_dy) {
                        drag.last_dx = dx;
                        drag.last_dy = dy;
                        doc.layers = drag.before_layers.clone();
                        let w = doc.width;
                        let h = doc.height;
                        if let Some(layer) = doc.layer_mut(drag.layer_id) {
                            translate_layer_tree(layer, dx, dy, w, h);
                        }
                        doc.dirty.mark_full();
                    }
                } else if primary_released
                    && let Some(drag) = self.move_drag.take()
                    && (drag.last_dx != 0 || drag.last_dy != 0)
                {
                    doc.commit_layer_move(drag.layer_id, drag.before_layers);
                }
            }
            ToolId::Crop => {
                // Exact pixel size (crop W/H fields) wins over any aspect ratio.
                let target = opts
                    .crop
                    .target_size
                    .map(|(w, h)| (w.clamp(1, doc.width.max(1)), h.clamp(1, doc.height.max(1))));
                // Apply a freshly typed size once: resize the box, or centre a new one.
                if self.crop_drag.is_none() && self.crop_target_applied != target {
                    if let Some((tw, th)) = target {
                        self.crop_rect = Some(match self.crop_rect {
                            Some(rect) => {
                                let x = rect.x.clamp(0, (doc.width - tw) as i32);
                                let y = rect.y.clamp(0, (doc.height - th) as i32);
                                PixelRect::new(x, y, tw, th)
                            }
                            None => PixelRect::new(
                                ((doc.width - tw) / 2) as i32,
                                ((doc.height - th) / 2) as i32,
                                tw,
                                th,
                            ),
                        });
                    }
                    self.crop_target_applied = target;
                }
                let ratio = if target.is_some() {
                    None
                } else {
                    opts.crop.aspect.ratio()
                };
                if primary_pressed
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    if let Some(rect) = self.crop_rect {
                        let corners = crop_corners_screen(self, canvas_rect, rect);
                        if let Some(ci) = corners.iter().position(|c| c.distance(pos) <= 9.0) {
                            self.crop_drag = Some(CropDragMode::Corner {
                                corner_idx: ci,
                                start_rect: rect,
                            });
                            return;
                        }
                        let s0 =
                            self.doc_to_screen(canvas_rect, pos2(rect.x as f32, rect.y as f32));
                        let s1 = self.doc_to_screen(
                            canvas_rect,
                            pos2(rect.right() as f32, rect.bottom() as f32),
                        );
                        if Rect::from_min_max(s0, s1).contains(pos) {
                            self.crop_drag = Some(CropDragMode::Moving {
                                start_dp: dp,
                                start_rect: rect,
                            });
                            return;
                        }
                    }
                    self.crop_drag = Some(CropDragMode::Creating(dp));
                    let snapped = self.snap_doc_point(dp);
                    self.crop_rect = Some(PixelRect::new(
                        snapped.x.floor() as i32,
                        snapped.y.floor() as i32,
                        1,
                        1,
                    ));
                } else if primary_down
                    && let Some(mode) = self.crop_drag
                    && let Some(pos) = pointer_pos
                {
                    let dp = self.snap_doc_point(self.screen_to_doc(canvas_rect, pos));
                    match mode {
                        CropDragMode::Creating(start) => {
                            let start = self.snap_doc_point(start);
                            if let Some((tw, th)) = target {
                                self.crop_rect =
                                    Some(sized_crop_rect(start, dp, tw, th, doc.width, doc.height));
                            } else {
                                let mut end = dp;
                                if let Some(r) = ratio {
                                    end = constrain_point_aspect(start, end, r);
                                } else if shift_held {
                                    end = constrain_point_aspect(start, end, 1.0);
                                }
                                let pr = points_to_pixel_rect(start, end);
                                if pr.w >= 2 && pr.h >= 2 {
                                    self.crop_rect = Some(pr);
                                }
                            }
                        }
                        CropDragMode::Moving {
                            start_dp,
                            start_rect,
                        } => {
                            let dx = (dp.x - start_dp.x).round() as i32;
                            let dy = (dp.y - start_dp.y).round() as i32;
                            let x = self.snap_doc_value((start_rect.x + dx) as f32) as i32;
                            let y = self.snap_doc_value((start_rect.y + dy) as f32) as i32;
                            self.crop_rect = Some(PixelRect::new(x, y, start_rect.w, start_rect.h));
                        }
                        CropDragMode::Corner {
                            corner_idx,
                            start_rect,
                        } => {
                            let anchor = match corner_idx {
                                0 => pos2(start_rect.right() as f32, start_rect.bottom() as f32),
                                1 => pos2(start_rect.x as f32, start_rect.bottom() as f32),
                                2 => pos2(start_rect.x as f32, start_rect.y as f32),
                                _ => pos2(start_rect.right() as f32, start_rect.y as f32),
                            };
                            if let Some((tw, th)) = target {
                                self.crop_rect = Some(sized_crop_rect(
                                    anchor, dp, tw, th, doc.width, doc.height,
                                ));
                            } else {
                                let mut moved = dp;
                                if let Some(r) = ratio {
                                    moved = constrain_point_aspect(anchor, moved, r);
                                } else if shift_held {
                                    moved = constrain_point_aspect(anchor, moved, 1.0);
                                }
                                let pr = points_to_pixel_rect(anchor, moved);
                                if pr.w >= 4 && pr.h >= 4 {
                                    self.crop_rect = Some(pr);
                                }
                            }
                        }
                    }
                } else if primary_released {
                    self.crop_drag = None;
                }
            }
            ToolId::Zoom => {
                if clicked
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let factor = if alt_held { 0.7 } else { 1.4 };
                    self.zoom_at_screen_pos(canvas_rect, pos, factor);
                }
            }
            ToolId::Marquee => {
                if primary_pressed
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.snap_doc_point(self.screen_to_doc(canvas_rect, pos));
                    if matches!(
                        opts.marquee.mode,
                        MarqueeMode::SingleRow | MarqueeMode::SingleColumn
                    ) {
                        doc.apply_marquee(
                            opts.marquee.mode,
                            PixelRect::new(dp.x.floor() as i32, dp.y.floor() as i32, 1, 1),
                            sel_op,
                        );
                    } else {
                        self.marquee_drag = Some((dp, dp));
                    }
                } else if primary_down
                    && self.marquee_drag.is_some()
                    && let Some(pos) = pointer_pos
                {
                    let dp = self.snap_doc_point(self.screen_to_doc(canvas_rect, pos));
                    if let Some((_, end)) = self.marquee_drag.as_mut() {
                        *end = dp;
                    }
                } else if primary_released && let Some((a, b)) = self.marquee_drag.take() {
                    let rect = points_to_pixel_rect(a, b);
                    if rect.w >= 1 && rect.h >= 1 {
                        doc.apply_marquee(opts.marquee.mode, rect, sel_op);
                    }
                }
            }
            ToolId::Lasso => match opts.lasso.mode {
                LassoMode::Freehand => {
                    if primary_pressed
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        self.lasso_points.clear();
                        self.lasso_points.push((dp.x, dp.y));
                        self.lasso_dragging = true;
                    } else if primary_down
                        && self.lasso_dragging
                        && let Some(pos) = pointer_pos
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        if let Some(&last) = self.lasso_points.last() {
                            let d2 = (dp.x - last.0).powi(2) + (dp.y - last.1).powi(2);
                            if d2 >= 4.0 {
                                self.lasso_points.push((dp.x, dp.y));
                            }
                        }
                    } else if primary_released && self.lasso_dragging {
                        self.commit_active_lasso(doc, sel_op);
                    }
                }
                LassoMode::Polygonal | LassoMode::Magnetic => {
                    if double_clicked {
                        self.commit_active_lasso(doc, sel_op);
                        return;
                    }
                    if primary_pressed
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let raw_dp = self.screen_to_doc(canvas_rect, pos);
                        let pt = if opts.lasso.mode == LassoMode::Magnetic {
                            magnetic_snap_point(
                                doc,
                                (raw_dp.x, raw_dp.y),
                                opts.lasso.magnetic_radius,
                            )
                        } else {
                            (raw_dp.x, raw_dp.y)
                        };
                        if self.lasso_points.len() >= 3 {
                            let first = self.lasso_points[0];
                            let s_first = self.doc_to_screen(canvas_rect, pos2(first.0, first.1));
                            if s_first.distance(pos) <= 8.0 {
                                self.commit_active_lasso(doc, sel_op);
                                return;
                            }
                        }
                        self.lasso_points.push(pt);
                        if opts.lasso.mode == LassoMode::Magnetic {
                            self.lasso_dragging = true;
                        }
                    } else if primary_down
                        && self.lasso_dragging
                        && opts.lasso.mode == LassoMode::Magnetic
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let raw_dp = self.screen_to_doc(canvas_rect, pos);
                        if let Some(&last) = self.lasso_points.last() {
                            let d2 = (raw_dp.x - last.0).powi(2) + (raw_dp.y - last.1).powi(2);
                            if d2 >= 64.0 {
                                let snapped = magnetic_snap_point(
                                    doc,
                                    (raw_dp.x, raw_dp.y),
                                    opts.lasso.magnetic_radius,
                                );
                                self.lasso_points.push(snapped);
                            }
                        }
                    } else if primary_released {
                        self.lasso_dragging = false;
                    }
                }
            },
            ToolId::MagicWand => {
                if clicked
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    doc.apply_magic_wand(
                        dp.x.floor() as i32,
                        dp.y.floor() as i32,
                        opts.magic_wand.tolerance,
                        opts.magic_wand.contiguous,
                        sel_op,
                    );
                }
            }
            ToolId::Eyedropper => {
                if (primary_pressed || primary_down)
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    if let Some(sampled) = doc.sample_composite_color(
                        dp.x.floor() as i32,
                        dp.y.floor() as i32,
                        opts.eyedropper.sample_size.radius(),
                    ) {
                        if alt_held {
                            doc.background = sampled;
                        } else {
                            doc.foreground = sampled;
                        }
                    }
                }
            }
            ToolId::Brush | ToolId::Pencil | ToolId::Eraser | ToolId::BackgroundEraser => {
                if matches!(active_tool, ToolId::Brush | ToolId::Pencil) && alt_held {
                    if (primary_pressed || primary_down)
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        if let Some(sampled) = doc.sample_composite_color(
                            dp.x.floor() as i32,
                            dp.y.floor() as i32,
                            opts.eyedropper.sample_size.radius(),
                        ) {
                            doc.foreground = sampled;
                        }
                    }
                    return;
                }
                let shift_start = if shift_held && primary_pressed {
                    self.last_stroke_doc
                } else {
                    None
                };
                if (primary_pressed || primary_down)
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    self.last_stroke_doc = Some(self.screen_to_doc(canvas_rect, pos));
                }

                self.handle_stroke_session(
                    doc,
                    canvas_rect,
                    pointer_pos,
                    primary_pressed,
                    primary_down,
                    primary_released,
                    stroke_pressure,
                    |doc, dp| {
                        let eraser_settings = BrushSettings {
                            diameter: opts.eraser.diameter,
                            hardness: opts.eraser.hardness,
                            opacity: opts.eraser.opacity,
                            flow: opts.eraser.flow,
                            spacing: opts.eraser.spacing,
                            ..BrushSettings::DEFAULT_INIT
                        };
                        let (mode, settings) = if doc.quick_mask_active {
                            let settings = match active_tool {
                                ToolId::Brush => opts.brush,
                                ToolId::Pencil => opts.pencil.as_brush(),
                                ToolId::Eraser => eraser_settings,
                                ToolId::BackgroundEraser => opts.background_eraser.as_brush(),
                                _ => unreachable!(),
                            };
                            (
                                StrokeMode::QuickMask {
                                    erase: matches!(
                                        active_tool,
                                        ToolId::Eraser | ToolId::BackgroundEraser
                                    ),
                                },
                                settings,
                            )
                        } else {
                            let painting_mask = doc.paint_target == PaintTarget::LayerMask
                                && doc.active_layer().is_some_and(|l| l.mask.is_some());
                            match active_tool {
                                ToolId::Brush => {
                                    let m = if painting_mask {
                                        StrokeMode::MaskBrush(rgba_luma(doc.foreground))
                                    } else {
                                        StrokeMode::Brush(doc.foreground)
                                    };
                                    (m, opts.brush)
                                }
                                ToolId::Pencil => {
                                    let m = if painting_mask {
                                        StrokeMode::MaskPencil(rgba_luma(doc.foreground))
                                    } else {
                                        StrokeMode::Pencil(doc.foreground)
                                    };
                                    (m, opts.pencil.as_brush())
                                }
                                ToolId::Eraser => {
                                    let m = if painting_mask {
                                        StrokeMode::MaskEraser {
                                            mode: opts.eraser.mode,
                                            target_val: rgba_luma(doc.background),
                                        }
                                    } else {
                                        StrokeMode::Eraser(opts.eraser.mode)
                                    };
                                    (m, eraser_settings)
                                }
                                ToolId::BackgroundEraser => {
                                    if painting_mask {
                                        (
                                            StrokeMode::MaskEraser {
                                                mode: EraserMode::Brush,
                                                target_val: rgba_luma(doc.background),
                                            },
                                            opts.background_eraser.as_brush(),
                                        )
                                    } else {
                                        (
                                            StrokeMode::BackgroundEraser(opts.background_eraser),
                                            opts.background_eraser.as_brush(),
                                        )
                                    }
                                }
                                _ => unreachable!(),
                            }
                        };
                        if let Some(prev) = shift_start {
                            let mut s = StrokeSession::begin_with_pressure(
                                doc,
                                (prev.x, prev.y),
                                mode,
                                settings,
                                stroke_pressure,
                                opts.pressure,
                            )?;
                            s.continue_to(doc, (dp.x, dp.y));
                            Some(ActiveToolSession::Stroke(Box::new(s)))
                        } else {
                            StrokeSession::begin_with_pressure(
                                doc,
                                (dp.x, dp.y),
                                mode,
                                settings,
                                stroke_pressure,
                                opts.pressure,
                            )
                            .map(|s| ActiveToolSession::Stroke(Box::new(s)))
                        }
                    },
                );
            }
            ToolId::CloneStamp => {
                if primary_pressed
                    && alt_held
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    self.clone_source_anchor = Some(dp);
                    self.clone_aligned_offset = None;
                    *status_message =
                        Some(format!("Clone source set at ({:.0}, {:.0})", dp.x, dp.y));
                    return;
                }
                if primary_pressed
                    && self.clone_source_anchor.is_none()
                    && pointer_pos.is_some_and(|p| canvas_rect.contains(p))
                {
                    *status_message =
                        Some("Clone Stamp: Alt+Click canvas first to set source point".to_string());
                    return;
                }
                let anchor = self.clone_source_anchor;
                let aligned = opts.clone_stamp.aligned;
                let clone_settings = opts.clone_stamp;

                if primary_pressed
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                    && let Some(anc) = anchor
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    let offset = if aligned {
                        *self.clone_aligned_offset.get_or_insert_with(|| anc - dp)
                    } else {
                        anc - dp
                    };
                    self.active_session = CloneSession::begin(
                        doc,
                        (dp.x, dp.y),
                        (offset.x, offset.y),
                        clone_settings,
                    )
                    .map(ActiveToolSession::Clone);
                } else {
                    self.continue_or_finish_session(
                        doc,
                        canvas_rect,
                        pointer_pos,
                        primary_down,
                        primary_released,
                        stroke_pressure,
                    );
                }
            }
            ToolId::SpotHealing => match opts.healing.mode {
                HealingMode::Patch => {
                    if primary_pressed
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        if doc.selection.is_empty() {
                            *status_message = Some(
                                "Patch Tool: create a selection first, then drag it to a clean source area".to_string(),
                            );
                        } else {
                            let dp = self.screen_to_doc(canvas_rect, pos);
                            self.patch_drag = Some((dp, dp));
                        }
                    } else if primary_down
                        && self.patch_drag.is_some()
                        && let Some(pos) = pointer_pos
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        if let Some((_, cur)) = self.patch_drag.as_mut() {
                            *cur = dp;
                        }
                    } else if primary_released && let Some((a, b)) = self.patch_drag.take() {
                        let dx = (b.x - a.x).round() as i32;
                        let dy = (b.y - a.y).round() as i32;
                        apply_patch_tool(doc, (dx, dy));
                    }
                }
                HealingMode::SpotHealing | HealingMode::HealingBrush => {
                    if opts.healing.mode == HealingMode::HealingBrush
                        && primary_pressed
                        && alt_held
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        self.heal_source_anchor = Some(dp);
                        *status_message =
                            Some(format!("Healing source set at ({:.0}, {:.0})", dp.x, dp.y));
                        return;
                    }
                    if opts.healing.mode == HealingMode::HealingBrush
                        && primary_pressed
                        && self.heal_source_anchor.is_none()
                        && pointer_pos.is_some_and(|p| canvas_rect.contains(p))
                    {
                        *status_message =
                            Some("Healing Brush: Alt+Click canvas first to set source".to_string());
                        return;
                    }
                    let heal_anchor = self.heal_source_anchor;
                    let heal_settings = opts.healing;
                    self.handle_stroke_session(
                        doc,
                        canvas_rect,
                        pointer_pos,
                        primary_pressed,
                        primary_down,
                        primary_released,
                        stroke_pressure,
                        |doc, dp| {
                            let offset = match heal_settings.mode {
                                HealingMode::HealingBrush => {
                                    heal_anchor.map(|a| (a.x - dp.x, a.y - dp.y))
                                }
                                _ => None,
                            };
                            HealingSession::begin(doc, (dp.x, dp.y), offset, heal_settings)
                                .map(ActiveToolSession::Healing)
                        },
                    );
                }
            },
            ToolId::BlurSharpen => {
                let settings = opts.filter_brush;
                self.handle_stroke_session(
                    doc,
                    canvas_rect,
                    pointer_pos,
                    primary_pressed,
                    primary_down,
                    primary_released,
                    stroke_pressure,
                    |doc, dp| {
                        FilterBrushSession::begin(doc, (dp.x, dp.y), settings)
                            .map(ActiveToolSession::Filter)
                    },
                );
            }
            ToolId::DodgeBurn => {
                let settings = opts.dodge_burn;
                self.handle_stroke_session(
                    doc,
                    canvas_rect,
                    pointer_pos,
                    primary_pressed,
                    primary_down,
                    primary_released,
                    stroke_pressure,
                    |doc, dp| {
                        DodgeBurnSession::begin(doc, (dp.x, dp.y), settings)
                            .map(ActiveToolSession::DodgeBurn)
                    },
                );
            }
            ToolId::Gradient => match opts.fill.mode {
                FillToolMode::Gradient => {
                    if primary_pressed
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        self.gradient_drag = Some((dp, dp));
                    } else if primary_down
                        && self.gradient_drag.is_some()
                        && let Some(pos) = pointer_pos
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        if let Some((_, end)) = self.gradient_drag.as_mut() {
                            *end = dp;
                        }
                    } else if primary_released && let Some((a, b)) = self.gradient_drag.take() {
                        match fill_refusal(
                            doc,
                            opts.fill.mode,
                            FillArea::Anywhere,
                            opts.fill.opacity,
                        ) {
                            Some(why) => *status_message = Some(why),
                            None => {
                                apply_gradient(doc, (a.x, a.y), (b.x, b.y), opts.fill);
                            }
                        }
                    }
                }
                FillToolMode::PaintBucket => {
                    if clicked
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        match fill_refusal(
                            doc,
                            opts.fill.mode,
                            FillArea::Point(dp),
                            opts.fill.opacity,
                        ) {
                            Some(why) => *status_message = Some(why),
                            None => {
                                let filled = apply_paint_bucket(
                                    doc,
                                    dp.x.floor() as i32,
                                    dp.y.floor() as i32,
                                    opts.fill,
                                );
                                if !filled {
                                    *status_message =
                                        Some("Paint bucket found nothing to fill".to_string());
                                }
                            }
                        }
                    }
                }
                FillToolMode::SmartFill => {
                    if clicked
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        match fill_refusal(
                            doc,
                            opts.fill.mode,
                            FillArea::Point(dp),
                            opts.fill.opacity,
                        ) {
                            Some(why) => *status_message = Some(why),
                            None => match apply_smart_fill(doc, (dp.x, dp.y), opts.fill) {
                                Ok(0) => {
                                    *status_message =
                                        Some("Smart fill found nothing to fill".to_string());
                                }
                                Ok(_) => {}
                                Err(err) => *status_message = Some(err),
                            },
                        }
                    }
                }
                FillToolMode::Rect => {
                    if primary_pressed
                        && let Some(pos) = pointer_pos
                        && canvas_rect.contains(pos)
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        self.box_drag = Some((dp, dp));
                    } else if primary_down
                        && self.box_drag.is_some()
                        && let Some(pos) = pointer_pos
                    {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        if let Some((_, end)) = self.box_drag.as_mut() {
                            *end = dp;
                        }
                    } else if primary_released && let Some((a, b)) = self.box_drag.take() {
                        let rect = points_to_pixel_rect(a, b);
                        if rect.w >= 1 && rect.h >= 1 {
                            // A fill that quietly paints nothing leaves the user guessing
                            // (most often a vector or adjustment layer is active), so say
                            // why instead of dropping the released box on the floor.
                            match fill_refusal(
                                doc,
                                opts.fill.mode,
                                FillArea::Box(rect),
                                opts.fill.opacity,
                            ) {
                                Some(why) => *status_message = Some(why),
                                None => {
                                    let color = doc.foreground;
                                    doc.fill_rect(rect, color, opts.fill.opacity);
                                }
                            }
                        }
                    }
                }
            },
            ToolId::VectorShape => {
                if primary_pressed
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    self.shape_drag = Some((dp, dp));
                } else if primary_down
                    && self.shape_drag.is_some()
                    && let Some(pos) = pointer_pos
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    if let Some((_, end)) = self.shape_drag.as_mut() {
                        *end = dp;
                    }
                } else if primary_released
                    && let Some((a, b)) = self.shape_drag.take()
                    && a.distance(b) >= 2.0
                {
                    let min_x = a.x.min(b.x);
                    let min_y = a.y.min(b.y);
                    let w = (a.x - b.x).abs().max(1.0);
                    let h = (a.y - b.y).abs().max(1.0);
                    let path = match opts.vector_shape.kind {
                        VectorShapeKind::Rectangle => {
                            VectorPath::rectangle(min_x, min_y, w, h, 0.0)
                        }
                        VectorShapeKind::RoundedRect => VectorPath::rectangle(
                            min_x,
                            min_y,
                            w,
                            h,
                            opts.vector_shape.corner_radius,
                        ),
                        VectorShapeKind::Ellipse => {
                            VectorPath::ellipse(min_x + w * 0.5, min_y + h * 0.5, w * 0.5, h * 0.5)
                        }
                        VectorShapeKind::Polygon => VectorPath::polygon(
                            (a.x + b.x) * 0.5,
                            (a.y + b.y) * 0.5,
                            a.distance(b) * 0.5,
                            opts.vector_shape.polygon_sides,
                        ),
                        VectorShapeKind::Line => VectorPath::line([a.x, a.y], [b.x, b.y]),
                    };
                    let fill = if opts.vector_shape.has_fill
                        && opts.vector_shape.kind != VectorShapeKind::Line
                    {
                        VectorFill::Solid(doc.foreground)
                    } else {
                        VectorFill::None
                    };
                    let stroke = if opts.vector_shape.has_stroke {
                        Some(VectorStroke {
                            color: doc.background,
                            width: opts.vector_shape.stroke_width.max(0.5),
                            cap: StrokeCap::Round,
                            join: StrokeJoin::Round,
                            dash: Vec::new(),
                        })
                    } else {
                        None
                    };
                    let n = doc.layers.len() + 1;
                    doc.add_vector_layer(
                        format!("Shape {n}"),
                        VectorContent::Path { path, fill, stroke },
                        Affine2D::IDENTITY,
                    );
                }
            }
            ToolId::Pen => {
                if double_clicked {
                    self.commit_pen_path(doc, &opts.pen, true);
                    return;
                }
                if primary_pressed
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    if self.pen_points.len() >= 2 {
                        let first = self.pen_points[0].pos;
                        let s_first = self.doc_to_screen(canvas_rect, pos2(first[0], first[1]));
                        if s_first.distance(pos) <= 8.0 {
                            self.commit_pen_path(doc, &opts.pen, true);
                            return;
                        }
                    }
                    self.pen_points.push(AnchorPoint::corner(dp.x, dp.y));
                    self.pen_dragging_handle = true;
                } else if primary_down
                    && self.pen_dragging_handle
                    && let Some(pos) = pointer_pos
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    if let Some(last) = self.pen_points.last_mut() {
                        let dx = dp.x - last.pos[0];
                        let dy = dp.y - last.pos[1];
                        if dx * dx + dy * dy >= 4.0 {
                            last.handle_out = [last.pos[0] + dx, last.pos[1] + dy];
                            last.handle_in = [last.pos[0] - dx, last.pos[1] - dy];
                        }
                    }
                } else if primary_released {
                    self.pen_dragging_handle = false;
                }
            }
            ToolId::PathSelection => {
                self.handle_path_selection(
                    doc,
                    canvas_rect,
                    opts.path_select.mode,
                    pointer_pos,
                    primary_pressed,
                    primary_down,
                    primary_released,
                );
            }
            ToolId::Type => {
                let active_id = doc.active_layer_id;
                if primary_pressed
                    && let Some(pos) = pointer_pos
                    && canvas_rect.contains(pos)
                {
                    let dp = self.screen_to_doc(canvas_rect, pos);
                    if let Some(tl) = doc.active_layer().and_then(|l| l.as_text()).cloned() {
                        if let Some(handle) = self.text_handle_at(canvas_rect, &tl, pos) {
                            self.text_handle_drag = Some(TextHandleDrag {
                                layer_id: active_id,
                                handle,
                                start_doc: dp,
                                start: tl,
                                moved: false,
                            });
                            return;
                        }
                        if text_box_hit(&tl, dp) {
                            let already = self
                                .text_edit
                                .as_ref()
                                .is_some_and(|e| e.layer_id == active_id);
                            if already {
                                // Keep the caret; dragging moves the layer.
                                self.text_handle_drag = Some(TextHandleDrag {
                                    layer_id: active_id,
                                    handle: TextHandle::Body,
                                    start_doc: dp,
                                    start: tl,
                                    moved: false,
                                });
                            } else {
                                let caret = tl.char_count();
                                self.begin_text_edit(doc, active_id, caret, false);
                            }
                            return;
                        }
                    }
                    // Clicking onto another text layer edits it instead of stacking a new one.
                    let hit_layer = doc
                        .layers
                        .iter()
                        .rev()
                        .find(|l| l.as_text().is_some_and(|t| text_box_hit(t, dp)))
                        .map(|l| (l.id, l.as_text().map(|t| t.char_count()).unwrap_or(0)));
                    if let Some((id, caret)) = hit_layer {
                        doc.select_layer(id, PaintTarget::LayerContent);
                        self.begin_text_edit(doc, id, caret, false);
                        return;
                    }
                    // Clicking away finishes the edit; the drag distance picks point vs area text.
                    self.commit_text_edit(doc);
                    self.text_pending = Some((dp, dp));
                } else if primary_down
                    && let Some((start, _)) = self.text_pending
                    && let Some(pos) = pointer_pos
                {
                    self.text_pending = Some((start, self.screen_to_doc(canvas_rect, pos)));
                } else if primary_released && let Some((start, end)) = self.text_pending.take() {
                    self.create_text_layer(doc, opts, start, end);
                } else if primary_down && let Some(mut drag) = self.text_handle_drag.take() {
                    if let Some(pos) = pointer_pos {
                        let dp = self.screen_to_doc(canvas_rect, pos);
                        if (dp - drag.start_doc).length() > 2.0 {
                            drag.moved = true;
                        }
                        apply_text_handle_drag(doc, &drag, dp, shift_held);
                    }
                    self.text_handle_drag = Some(drag);
                } else if primary_released && let Some(drag) = self.text_handle_drag.take() {
                    let w = doc.width;
                    let h = doc.height;
                    if drag.moved {
                        let after = doc.layer(drag.layer_id).and_then(|l| l.as_text()).cloned();
                        if let Some(after) = after {
                            if let Some(t) =
                                doc.layer_mut(drag.layer_id).and_then(|l| l.as_text_mut())
                            {
                                *t = drag.start.clone();
                                t.rasterize(w, h);
                            }
                            doc.dirty.mark_full();
                            doc.update_text_layer(drag.layer_id, "Transform Type", |t| *t = after);
                        }
                    } else if drag.handle == TextHandle::Body
                        && self
                            .text_edit
                            .as_ref()
                            .is_none_or(|e| e.layer_id != drag.layer_id)
                    {
                        let caret = doc
                            .layer(drag.layer_id)
                            .and_then(|l| l.as_text())
                            .map(|t| t.char_count())
                            .unwrap_or(0);
                        self.begin_text_edit(doc, drag.layer_id, caret, false);
                    }
                }
            }
            _ => {}
        }
    }

    /// True while text is being typed into the canvas (used to gag tool shortcuts).
    pub fn text_edit_active(&self) -> bool {
        self.text_edit.is_some()
    }

    fn begin_text_edit(
        &mut self,
        doc: &mut CanvasDoc,
        layer_id: LayerId,
        caret: usize,
        created: bool,
    ) {
        self.commit_text_edit(doc);
        let Some(before) = doc.layer(layer_id).and_then(|l| l.as_text()).cloned() else {
            return;
        };
        self.text_edit = Some(TextEditState {
            layer_id,
            caret,
            before,
            created,
        });
    }

    /// Ends any in-canvas Type session and records a single undo step for what was typed.
    pub fn commit_text_edit(&mut self, doc: &mut CanvasDoc) {
        let Some(edit) = self.text_edit.take() else {
            return;
        };
        let Some(after) = doc.layer(edit.layer_id).and_then(|l| l.as_text()).cloned() else {
            return;
        };
        if after.text.is_empty() && edit.created {
            // An empty text layer is dropped instead of being left behind.
            doc.delete_layer(edit.layer_id);
            return;
        }
        let unchanged = after.text == edit.before.text
            && after.pos == edit.before.pos
            && (after.font_size - edit.before.font_size).abs() < 0.01
            && (after.rotation - edit.before.rotation).abs() < 1e-4;
        if unchanged {
            return;
        }
        let w = doc.width;
        let h = doc.height;
        // Rewind first, so update_text_layer records exactly one "Edit Type" step.
        if let Some(t) = doc.layer_mut(edit.layer_id).and_then(|l| l.as_text_mut()) {
            *t = edit.before;
            t.rasterize(w, h);
        }
        doc.dirty.mark_full();
        doc.update_text_layer(edit.layer_id, "Edit Type", |t| *t = after);
    }

    /// Feeds keystrokes into the active Type session.
    fn update_text_editing(&mut self, ui: &egui::Ui, doc: &mut CanvasDoc, active_tool: ToolId) {
        if active_tool != ToolId::Type {
            self.commit_text_edit(doc);
            self.text_pending = None;
            return;
        }
        let Some(edit) = self.text_edit.as_ref().cloned() else {
            return;
        };
        if !doc.layer(edit.layer_id).is_some_and(|l| l.is_text()) {
            self.text_edit = None;
            return;
        }
        // If a widget owns typing (e.g. the options-bar text field), leave the keys to it.
        if ui.ctx().memory(|m| m.focused()).is_some() {
            return;
        }
        ui.ctx().request_repaint();

        let mut caret = edit.caret;
        let mut text = doc
            .layer(edit.layer_id)
            .and_then(|l| l.as_text())
            .map(|t| t.text.clone())
            .unwrap_or_default();
        let mut changed = false;
        let mut finish = false;

        let events = ui.input(|i| i.events.clone());
        // Space is the one key egui-winit does not turn into a text character when nothing has
        // text focus, so insert it from the key event unless the frame already carried it.
        let text_has_space = events
            .iter()
            .any(|e| matches!(e, egui::Event::Text(t) if t.contains(' ')));

        for ev in events {
            match ev {
                egui::Event::Text(inserted) => {
                    if !inserted.is_empty() {
                        insert_at_char(&mut text, caret, &inserted);
                        caret += inserted.chars().count();
                        changed = true;
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => match key {
                    egui::Key::Enter => {
                        insert_at_char(&mut text, caret, "\n");
                        caret += 1;
                        changed = true;
                    }
                    egui::Key::Backspace => {
                        if caret > 0 {
                            remove_char_before(&mut text, caret);
                            caret -= 1;
                            changed = true;
                        }
                    }
                    egui::Key::Delete => {
                        changed |= remove_char_at(&mut text, caret);
                    }
                    egui::Key::Space
                        if !text_has_space && !modifiers.command && !modifiers.ctrl =>
                    {
                        insert_at_char(&mut text, caret, " ");
                        caret += 1;
                        changed = true;
                    }
                    egui::Key::ArrowLeft if !modifiers.command => {
                        caret = caret.saturating_sub(1);
                    }
                    egui::Key::ArrowRight if !modifiers.command => {
                        caret = (caret + 1).min(text.chars().count());
                    }
                    egui::Key::Escape | egui::Key::Tab => finish = true,
                    _ => {}
                },
                _ => {}
            }
        }

        if changed {
            let w = doc.width;
            let h = doc.height;
            if let Some(t) = doc.layer_mut(edit.layer_id).and_then(|l| l.as_text_mut()) {
                t.text = text;
                t.rasterize(w, h);
            }
            doc.dirty.mark_full();
        }
        let char_count = doc
            .layer(edit.layer_id)
            .and_then(|l| l.as_text())
            .map(|t| t.char_count())
            .unwrap_or(0);
        if let Some(state) = self.text_edit.as_mut() {
            state.caret = caret.min(char_count);
        }
        if finish {
            self.commit_text_edit(doc);
        }
    }

    /// Creates the new text layer a press/drag asked for: a quick click makes point text,
    /// dragging defines an area box (width/height) that the text wraps and clips to.
    fn create_text_layer(
        &mut self,
        doc: &mut CanvasDoc,
        opts: &ToolOptions,
        start: Pos2,
        end: Pos2,
    ) {
        let w = (end.x - start.x).abs();
        let h = (end.y - start.y).abs();
        let pos = [start.x.min(end.x), start.y.min(end.y)];
        let mut text = TextLayer::new("", pos, doc.foreground, doc.width, doc.height);
        text.font_family = opts.type_tool.font_family.clone();
        text.font_size = opts.type_tool.font_size.max(4.0);
        text.bold = opts.type_tool.bold;
        text.italic = opts.type_tool.italic;
        if w >= 8.0 && h >= 8.0 {
            text.box_width = Some(w);
            text.box_height = Some(h);
        }
        text.rasterize(doc.width, doc.height);
        let n = doc.layers.len() + 1;
        let id = doc.add_text_layer(format!("Type {n}"), text);
        self.begin_text_edit(doc, id, 0, true);
    }

    fn text_rotate_handle(&self, canvas_rect: Rect, tl: &TextLayer) -> Pos2 {
        let cs = tl
            .corners()
            .map(|[x, y]| self.doc_to_screen(canvas_rect, pos2(x, y)));
        let top_mid = Pos2::new((cs[0].x + cs[1].x) * 0.5, (cs[0].y + cs[1].y) * 0.5);
        let centre = Pos2::new((cs[0].x + cs[2].x) * 0.5, (cs[0].y + cs[2].y) * 0.5);
        let edge = cs[1] - cs[0];
        let mut normal = vec2(-edge.y, edge.x);
        if normal.length() < 1e-3 {
            normal = vec2(0.0, -1.0);
        }
        normal = normal.normalized();
        if (top_mid + normal).distance(centre) < top_mid.distance(centre) {
            normal = -normal;
        }
        top_mid + normal * 24.0
    }

    fn text_handle_at(&self, canvas_rect: Rect, tl: &TextLayer, pos: Pos2) -> Option<TextHandle> {
        let cs = tl
            .corners()
            .map(|[x, y]| self.doc_to_screen(canvas_rect, pos2(x, y)));
        for (i, c) in cs.iter().enumerate() {
            if c.distance(pos) <= 9.0 {
                return Some(TextHandle::Corner(i));
            }
        }
        if self.text_rotate_handle(canvas_rect, tl).distance(pos) <= 11.0 {
            return Some(TextHandle::Rotate);
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_path_selection(
        &mut self,
        doc: &mut CanvasDoc,
        canvas_rect: Rect,
        mode: PathSelectMode,
        pointer_pos: Option<Pos2>,
        primary_pressed: bool,
        primary_down: bool,
        primary_released: bool,
    ) {
        if primary_pressed
            && let Some(pos) = pointer_pos
            && canvas_rect.contains(pos)
        {
            let dp = self.screen_to_doc(canvas_rect, pos);
            let layer_id = doc.active_layer_id;
            let Some(vec_layer) = doc.layer(layer_id).and_then(|l| l.as_vector()) else {
                return;
            };
            let VectorContent::Path { path, .. } = &vec_layer.content else {
                return;
            };
            let orig_path = path.clone();

            let hit_kind = if mode == PathSelectMode::Direct {
                let mut found = None;
                for (si, sp) in path.subpaths.iter().enumerate() {
                    for (pi, pt) in sp.points.iter().enumerate() {
                        let sa = self.doc_to_screen(canvas_rect, pos2(pt.pos[0], pt.pos[1]));
                        if sa.distance(pos) <= 8.0 {
                            found = Some(PathDragKind::Anchor {
                                sp_idx: si,
                                pt_idx: pi,
                            });
                            break;
                        }
                        let sh_in =
                            self.doc_to_screen(canvas_rect, pos2(pt.handle_in[0], pt.handle_in[1]));
                        if sh_in.distance(pos) <= 7.0 {
                            found = Some(PathDragKind::HandleIn {
                                sp_idx: si,
                                pt_idx: pi,
                            });
                            break;
                        }
                        let sh_out = self
                            .doc_to_screen(canvas_rect, pos2(pt.handle_out[0], pt.handle_out[1]));
                        if sh_out.distance(pos) <= 7.0 {
                            found = Some(PathDragKind::HandleOut {
                                sp_idx: si,
                                pt_idx: pi,
                            });
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                }
                found
            } else {
                Some(PathDragKind::WholePath { last_doc: dp })
            };

            if let Some(kind) = hit_kind {
                self.path_drag = Some(PathDragState {
                    layer_id,
                    orig_path,
                    kind,
                });
            }
        } else if primary_down
            && self.path_drag.is_some()
            && let Some(pos) = pointer_pos
        {
            let dp = self.screen_to_doc(canvas_rect, pos);
            let w = doc.width;
            let h = doc.height;
            let drag = self.path_drag.as_mut().unwrap();
            if let Some(l) = doc.layer_mut(drag.layer_id)
                && let Some(v) = l.as_vector_mut()
                && let VectorContent::Path { path, .. } = &mut v.content
            {
                match &mut drag.kind {
                    PathDragKind::Anchor { sp_idx, pt_idx } => {
                        if let Some(pt) = path
                            .subpaths
                            .get_mut(*sp_idx)
                            .and_then(|s| s.points.get_mut(*pt_idx))
                        {
                            let dx = dp.x - pt.pos[0];
                            let dy = dp.y - pt.pos[1];
                            pt.translate(dx, dy);
                        }
                    }
                    PathDragKind::HandleIn { sp_idx, pt_idx } => {
                        if let Some(pt) = path
                            .subpaths
                            .get_mut(*sp_idx)
                            .and_then(|s| s.points.get_mut(*pt_idx))
                        {
                            pt.handle_in = [dp.x, dp.y];
                        }
                    }
                    PathDragKind::HandleOut { sp_idx, pt_idx } => {
                        if let Some(pt) = path
                            .subpaths
                            .get_mut(*sp_idx)
                            .and_then(|s| s.points.get_mut(*pt_idx))
                        {
                            pt.handle_out = [dp.x, dp.y];
                        }
                    }
                    PathDragKind::WholePath { last_doc } => {
                        let dx = dp.x - last_doc.x;
                        let dy = dp.y - last_doc.y;
                        path.translate(dx, dy);
                        *last_doc = dp;
                    }
                }
                v.rasterize(w, h);
                doc.dirty.mark_full();
            }
        } else if primary_released && let Some(drag) = self.path_drag.take() {
            let final_path = doc
                .layer(drag.layer_id)
                .and_then(|l| l.as_vector())
                .and_then(|v| match &v.content {
                    VectorContent::Path { path, .. } => Some(path.clone()),
                    VectorContent::Svg { .. } => None,
                });
            if let Some(fp) = final_path
                && fp != drag.orig_path
            {
                if let Some(l) = doc.layer_mut(drag.layer_id)
                    && let Some(v) = l.as_vector_mut()
                    && let VectorContent::Path { path, .. } = &mut v.content
                {
                    *path = drag.orig_path;
                }
                doc.update_vector_layer(drag.layer_id, "Edit Vector Path", |v| {
                    if let VectorContent::Path { path, .. } = &mut v.content {
                        *path = fp;
                    }
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_stroke_session<F>(
        &mut self,
        doc: &mut CanvasDoc,
        canvas_rect: Rect,
        pointer_pos: Option<Pos2>,
        primary_pressed: bool,
        primary_down: bool,
        primary_released: bool,
        pressure: f32,
        begin_fn: F,
    ) where
        F: FnOnce(&mut CanvasDoc, Pos2) -> Option<ActiveToolSession>,
    {
        if primary_pressed
            && let Some(pos) = pointer_pos
            && canvas_rect.contains(pos)
        {
            let dp = self.screen_to_doc(canvas_rect, pos);
            self.active_session = begin_fn(doc, dp);
        } else {
            self.continue_or_finish_session(
                doc,
                canvas_rect,
                pointer_pos,
                primary_down,
                primary_released,
                pressure,
            );
        }
    }

    fn continue_or_finish_session(
        &mut self,
        doc: &mut CanvasDoc,
        canvas_rect: Rect,
        pointer_pos: Option<Pos2>,
        primary_down: bool,
        primary_released: bool,
        pressure: f32,
    ) {
        if primary_down
            && let Some(pos) = pointer_pos
            && self.active_session.is_some()
        {
            let dp = self.screen_to_doc(canvas_rect, pos);
            if let Some(session) = self.active_session.as_mut() {
                session.set_pressure(pressure);
                session.continue_to(doc, (dp.x, dp.y));
            }
        }
        if (primary_released || !primary_down)
            && let Some(session) = self.active_session.take()
        {
            session.finish(doc);
        }
    }

    #[allow(clippy::too_many_arguments)]
    /// Keep the transform box on the artwork: if the layer's pixels changed underneath an
    /// untouched box (rasterize, undo, a text commit), re-fit it to the live content.
    fn handle_free_transform_input(
        &mut self,
        canvas_rect: Rect,
        pointer_pos: Option<Pos2>,
        primary_pressed: bool,
        primary_down: bool,
        primary_released: bool,
        shift_held: bool,
        alt_held: bool,
        cmd_held: bool,
    ) {
        let Some(ft_ro) = self.free_transform.as_ref() else {
            return;
        };
        let corners_s = [
            self.doc_to_screen(
                canvas_rect,
                pos2(ft_ro.quad.corners[0][0], ft_ro.quad.corners[0][1]),
            ),
            self.doc_to_screen(
                canvas_rect,
                pos2(ft_ro.quad.corners[1][0], ft_ro.quad.corners[1][1]),
            ),
            self.doc_to_screen(
                canvas_rect,
                pos2(ft_ro.quad.corners[2][0], ft_ro.quad.corners[2][1]),
            ),
            self.doc_to_screen(
                canvas_rect,
                pos2(ft_ro.quad.corners[3][0], ft_ro.quad.corners[3][1]),
            ),
        ];
        let dp_opt = pointer_pos.map(|p| self.screen_to_doc(canvas_rect, p));

        let Some(ft) = &mut self.free_transform else {
            return;
        };
        if primary_pressed
            && let Some(pos) = pointer_pos
            && let Some(dp) = dp_opt
            && canvas_rect.contains(pos)
        {
            ft.drag_start_doc = dp;
            ft.drag_start_quad = ft.quad;

            let edges_s = [
                corners_s[0].lerp(corners_s[1], 0.5),
                corners_s[1].lerp(corners_s[2], 0.5),
                corners_s[2].lerp(corners_s[3], 0.5),
                corners_s[3].lerp(corners_s[0], 0.5),
            ];

            let mut chosen = None;
            for (ci, cs) in corners_s.iter().enumerate() {
                if cs.distance(pos) <= 9.0 {
                    chosen = Some(TransformHandle::Corner(ci));
                    break;
                }
            }
            if chosen.is_none() {
                for (ei, es) in edges_s.iter().enumerate() {
                    if es.distance(pos) <= 9.0 {
                        chosen = Some(TransformHandle::Edge(ei));
                        break;
                    }
                }
            }
            if chosen.is_none() {
                if point_in_quad_screen(pos, &corners_s) {
                    chosen = Some(if ft.mode == TransformSubMode::Rotate {
                        TransformHandle::Rotate
                    } else {
                        TransformHandle::Move
                    });
                } else {
                    chosen = Some(TransformHandle::Rotate);
                }
            }
            ft.active_handle = chosen;
        } else if primary_down
            && let Some(handle) = ft.active_handle
            && let Some(dp) = dp_opt
        {
            let start_q = ft.drag_start_quad;
            let start_dp = ft.drag_start_doc;
            let delta = dp - start_dp;

            match handle {
                TransformHandle::Move => {
                    let mut next = start_q;
                    next.translate(delta.x, delta.y);
                    ft.quad = next;
                }
                TransformHandle::Rotate => {
                    let ctr = start_q.center();
                    let a0 = (start_dp.y - ctr[1]).atan2(start_dp.x - ctr[0]);
                    let a1 = (dp.y - ctr[1]).atan2(dp.x - ctr[0]);
                    let mut d_ang = a1 - a0;
                    if shift_held {
                        let snap = std::f32::consts::PI / 12.0; // 15 deg
                        d_ang = (d_ang / snap).round() * snap;
                    }
                    let mut next = start_q;
                    next.rotate(d_ang);
                    ft.quad = next;
                }
                TransformHandle::Corner(ci) => {
                    let mode = if cmd_held {
                        TransformSubMode::Distort
                    } else {
                        ft.mode
                    };
                    let mut next = start_q;
                    match mode {
                        TransformSubMode::Distort => {
                            next.corners[ci] = [dp.x, dp.y];
                        }
                        TransformSubMode::Perspective => {
                            next.corners[ci][0] += delta.x;
                            next.corners[ci][1] += delta.y;
                            let partner = match ci {
                                0 => 1,
                                1 => 0,
                                2 => 3,
                                _ => 2,
                            };
                            next.corners[partner][0] -= delta.x;
                            next.corners[partner][1] += delta.y;
                        }
                        TransformSubMode::Rotate => {
                            let ctr = start_q.center();
                            let a0 = (start_dp.y - ctr[1]).atan2(start_dp.x - ctr[0]);
                            let a1 = (dp.y - ctr[1]).atan2(dp.x - ctr[0]);
                            let mut d_ang = a1 - a0;
                            if shift_held {
                                let snap = std::f32::consts::PI / 12.0;
                                d_ang = (d_ang / snap).round() * snap;
                            }
                            next.rotate(d_ang);
                        }
                        TransformSubMode::Skew => {
                            next.corners[ci][0] += delta.x;
                            next.corners[ci][1] += delta.y;
                        }
                        TransformSubMode::FreeTransform | TransformSubMode::Scale => {
                            let opp = (ci + 2) % 4;
                            let anchor = if alt_held {
                                start_q.center()
                            } else {
                                start_q.corners[opp]
                            };
                            let ox = start_q.corners[ci][0] - anchor[0];
                            let oy = start_q.corners[ci][1] - anchor[1];
                            let nx = dp.x - anchor[0];
                            let ny = dp.y - anchor[1];
                            let mut sx = if ox.abs() > 1e-3 { nx / ox } else { 1.0 };
                            let mut sy = if oy.abs() > 1e-3 { ny / oy } else { 1.0 };
                            if shift_held {
                                let u = if sx.abs() > sy.abs() { sx } else { sy };
                                sx = u;
                                sy = u;
                            }
                            for k in 0..4 {
                                next.corners[k] = [
                                    anchor[0] + (start_q.corners[k][0] - anchor[0]) * sx,
                                    anchor[1] + (start_q.corners[k][1] - anchor[1]) * sy,
                                ];
                            }
                        }
                    }
                    ft.quad = next;
                }
                TransformHandle::Edge(ei) => {
                    let mode = ft.mode;
                    let mut next = start_q;
                    let (a, b) = match ei {
                        0 => (0, 1),
                        1 => (1, 2),
                        2 => (2, 3),
                        _ => (3, 0),
                    };
                    if mode == TransformSubMode::Skew || cmd_held {
                        if ei == 0 || ei == 2 {
                            next.corners[a][0] += delta.x;
                            next.corners[b][0] += delta.x;
                        } else {
                            next.corners[a][1] += delta.y;
                            next.corners[b][1] += delta.y;
                        }
                    } else {
                        let (opp_a, opp_b) = ((a + 2) % 4, (b + 2) % 4);
                        if alt_held {
                            if ei == 0 || ei == 2 {
                                next.corners[a][1] += delta.y;
                                next.corners[b][1] += delta.y;
                                next.corners[opp_a][1] -= delta.y;
                                next.corners[opp_b][1] -= delta.y;
                            } else {
                                next.corners[a][0] += delta.x;
                                next.corners[b][0] += delta.x;
                                next.corners[opp_a][0] -= delta.x;
                                next.corners[opp_b][0] -= delta.x;
                            }
                        } else if ei == 0 || ei == 2 {
                            next.corners[a][1] += delta.y;
                            next.corners[b][1] += delta.y;
                        } else {
                            next.corners[a][0] += delta.x;
                            next.corners[b][0] += delta.x;
                        }
                    }
                    ft.quad = next;
                }
            }
        } else if primary_released {
            ft.active_handle = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_tool_previews(
        &self,
        painter: &egui::Painter,
        canvas_rect: Rect,
        doc: &CanvasDoc,
        active_tool: ToolId,
        opts: &ToolOptions,
        pointer_pos: Option<Pos2>,
        is_panning_mode: bool,
    ) {
        // Box being dragged out before the text layer exists.
        if active_tool == ToolId::Type
            && let Some((start, end)) = self.text_pending
            && (end - start).length() > 2.0
        {
            let a = self.doc_to_screen(canvas_rect, start);
            let b = self.doc_to_screen(canvas_rect, end);
            let r = Rect::from_two_pos(a, b);
            painter.rect_stroke(
                r,
                egui::CornerRadius::same(1),
                Stroke::new(1.0, Color32::from_rgb(120, 190, 255)),
                egui::StrokeKind::Inside,
            );
        }

        // Active Type box: outline, corner grab points, rotate handle, and the caret.
        if active_tool == ToolId::Type
            && let Some(tl) = doc.active_layer().and_then(|l| l.as_text())
        {
            let cs = tl
                .corners()
                .map(|[x, y]| self.doc_to_screen(canvas_rect, pos2(x, y)));
            let outline = Color32::from_rgb(120, 190, 255);
            for i in 0..4 {
                painter.line_segment([cs[i], cs[(i + 1) % 4]], Stroke::new(1.0, outline));
            }
            let top_mid = Pos2::new((cs[0].x + cs[1].x) * 0.5, (cs[0].y + cs[1].y) * 0.5);
            let rot_handle = self.text_rotate_handle(canvas_rect, tl);
            painter.line_segment([top_mid, rot_handle], Stroke::new(1.0, outline));
            painter.circle_filled(rot_handle, 4.5, Color32::WHITE);
            painter.circle_stroke(
                rot_handle,
                4.5,
                Stroke::new(1.0, Color32::from_black_alpha(200)),
            );
            for c in cs {
                let r = Rect::from_center_size(c, vec2(7.0, 7.0));
                painter.rect_filled(r, egui::CornerRadius::same(2), Color32::WHITE);
                painter.rect_stroke(
                    r,
                    egui::CornerRadius::same(2),
                    Stroke::new(1.0, Color32::from_black_alpha(210)),
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(edit) = self.text_edit.as_ref()
                && edit.layer_id == doc.active_layer_id
            {
                let caret = tl.caret_pos(edit.caret);
                let line_h = (tl.font_size * tl.line_height).max(tl.font_size * 0.5);
                let p0 = tl.rotate_point(caret);
                let p1 = tl.rotate_point([caret[0], caret[1] + line_h]);
                painter.line_segment(
                    [
                        self.doc_to_screen(canvas_rect, pos2(p0[0], p0[1])),
                        self.doc_to_screen(canvas_rect, pos2(p1[0], p1[1])),
                    ],
                    Stroke::new(1.5, Color32::from_rgb(255, 210, 120)),
                );
            }
        }

        // Active Crop Box + dimmed surround + rule of thirds
        if active_tool == ToolId::Crop
            && let Some(rect) = self.crop_rect
        {
            let s0 = self.doc_to_screen(canvas_rect, pos2(rect.x as f32, rect.y as f32));
            let s1 =
                self.doc_to_screen(canvas_rect, pos2(rect.right() as f32, rect.bottom() as f32));
            let cr = Rect::from_min_max(s0, s1).intersect(canvas_rect);
            let dim = Color32::from_black_alpha(150);
            if cr.min.y > canvas_rect.min.y {
                painter.rect_filled(
                    Rect::from_min_max(canvas_rect.min, pos2(canvas_rect.max.x, cr.min.y)),
                    0.0,
                    dim,
                );
            }
            if cr.max.y < canvas_rect.max.y {
                painter.rect_filled(
                    Rect::from_min_max(pos2(canvas_rect.min.x, cr.max.y), canvas_rect.max),
                    0.0,
                    dim,
                );
            }
            if cr.min.x > canvas_rect.min.x {
                painter.rect_filled(
                    Rect::from_min_max(pos2(canvas_rect.min.x, cr.min.y), pos2(cr.min.x, cr.max.y)),
                    0.0,
                    dim,
                );
            }
            if cr.max.x < canvas_rect.max.x {
                painter.rect_filled(
                    Rect::from_min_max(pos2(cr.max.x, cr.min.y), pos2(canvas_rect.max.x, cr.max.y)),
                    0.0,
                    dim,
                );
            }

            let box_r = Rect::from_min_max(s0, s1);
            let third = Stroke::new(1.0, Color32::from_white_alpha(110));
            for k in [1.0 / 3.0, 2.0 / 3.0] {
                let x = box_r.min.x + box_r.width() * k;
                let y = box_r.min.y + box_r.height() * k;
                painter.line_segment([pos2(x, box_r.min.y), pos2(x, box_r.max.y)], third);
                painter.line_segment([pos2(box_r.min.x, y), pos2(box_r.max.x, y)], third);
            }
            painter.rect_stroke(
                box_r,
                0.0,
                Stroke::new(1.5, Color32::WHITE),
                egui::StrokeKind::Outside,
            );
            for cs in crop_corners_screen(self, canvas_rect, rect) {
                let hr = Rect::from_center_size(cs, vec2(8.0, 8.0));
                painter.rect_filled(hr, 0.0, Color32::WHITE);
                painter.rect_stroke(
                    hr,
                    0.0,
                    Stroke::new(1.0, Color32::BLACK),
                    egui::StrokeKind::Outside,
                );
            }
        }

        // Active Free Transform 4-corner quad overlay
        if let Some(ft) = &self.free_transform {
            let cs = [
                self.doc_to_screen(
                    canvas_rect,
                    pos2(ft.quad.corners[0][0], ft.quad.corners[0][1]),
                ),
                self.doc_to_screen(
                    canvas_rect,
                    pos2(ft.quad.corners[1][0], ft.quad.corners[1][1]),
                ),
                self.doc_to_screen(
                    canvas_rect,
                    pos2(ft.quad.corners[2][0], ft.quad.corners[2][1]),
                ),
                self.doc_to_screen(
                    canvas_rect,
                    pos2(ft.quad.corners[3][0], ft.quad.corners[3][1]),
                ),
            ];
            let guide_cyan = current_palette(painter.ctx()).guide_cyan;
            let wire = Stroke::new(1.5, guide_cyan);
            let diag = Stroke::new(1.0, guide_cyan.gamma_multiply(0.45));
            for k in 0..4 {
                painter.line_segment([cs[k], cs[(k + 1) % 4]], wire);
            }
            painter.line_segment([cs[0], cs[2]], diag);
            painter.line_segment([cs[1], cs[3]], diag);
            let ctr =
                self.doc_to_screen(canvas_rect, pos2(ft.quad.center()[0], ft.quad.center()[1]));
            draw_crosshair(painter, ctr, guide_cyan);

            for p in cs.iter().copied().chain([
                cs[0].lerp(cs[1], 0.5),
                cs[1].lerp(cs[2], 0.5),
                cs[2].lerp(cs[3], 0.5),
                cs[3].lerp(cs[0], 0.5),
            ]) {
                let hr = Rect::from_center_size(p, vec2(7.0, 7.0));
                painter.rect_filled(hr, 0.0, Color32::WHITE);
                painter.rect_stroke(
                    hr,
                    0.0,
                    Stroke::new(1.0, Color32::BLACK),
                    egui::StrokeKind::Outside,
                );
            }
        }

        // Marquee drag box / ellipse preview
        if let Some((a, b)) = self.marquee_drag {
            let sa = self.doc_to_screen(canvas_rect, a);
            let sb = self.doc_to_screen(canvas_rect, b);
            let rect = Rect::from_two_pos(sa, sb);
            painter.rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, Color32::WHITE),
                egui::StrokeKind::Outside,
            );
        }

        let guide_cyan = current_palette(painter.ctx()).guide_cyan;
        // Lasso polyline preview
        if !self.lasso_points.is_empty() {
            let mut screen_pts: Vec<Pos2> = self
                .lasso_points
                .iter()
                .map(|&(x, y)| self.doc_to_screen(canvas_rect, pos2(x, y)))
                .collect();
            if matches!(opts.lasso.mode, LassoMode::Polygonal | LassoMode::Magnetic)
                && let Some(p) = pointer_pos
                && canvas_rect.contains(p)
            {
                screen_pts.push(p);
            }
            for w in screen_pts.windows(2) {
                painter.line_segment([w[0], w[1]], Stroke::new(1.5, guide_cyan));
            }
            if let Some(&first) = screen_pts.first() {
                painter.circle_stroke(first, 4.0, Stroke::new(1.0, Color32::WHITE));
            }
        }

        // Patch tool shifted selection preview
        if let Some((a, b)) = self.patch_drag
            && !doc.selection.is_empty()
        {
            let shift = b - a;
            let sb = doc.selection.bounds();
            let smin = self.doc_to_screen(
                canvas_rect,
                pos2(sb.x as f32 + shift.x, sb.y as f32 + shift.y),
            );
            let smax = self.doc_to_screen(
                canvas_rect,
                pos2(sb.right() as f32 + shift.x, sb.bottom() as f32 + shift.y),
            );
            painter.rect_stroke(
                Rect::from_min_max(smin, smax),
                0.0,
                Stroke::new(1.5, guide_cyan),
                egui::StrokeKind::Outside,
            );
        }

        // Fill box drag preview
        if let Some((a, b)) = self.box_drag {
            let sa = self.doc_to_screen(canvas_rect, a);
            let sb = self.doc_to_screen(canvas_rect, b);
            painter.rect_stroke(
                Rect::from_two_pos(sa, sb),
                0.0,
                Stroke::new(1.5, guide_cyan),
                egui::StrokeKind::Outside,
            );
        }

        // Gradient tool drag vector preview
        if let Some((a, b)) = self.gradient_drag {
            let sa = self.doc_to_screen(canvas_rect, a);
            let sb = self.doc_to_screen(canvas_rect, b);
            painter.line_segment([sa, sb], Stroke::new(1.5, Color32::WHITE));
            painter.circle_filled(sa, 4.0, Color32::WHITE);
            painter.circle_stroke(sb, 4.0, Stroke::new(1.5, guide_cyan));
        }

        // Vector Shape drag preview
        if let Some((a, b)) = self.shape_drag {
            let sa = self.doc_to_screen(canvas_rect, a);
            let sb = self.doc_to_screen(canvas_rect, b);
            let rect = Rect::from_two_pos(sa, sb);
            match opts.vector_shape.kind {
                VectorShapeKind::Line => {
                    painter.line_segment([sa, sb], Stroke::new(1.5, guide_cyan));
                }
                VectorShapeKind::Ellipse => {
                    painter.circle_stroke(
                        rect.center(),
                        rect.width().min(rect.height()) * 0.5,
                        Stroke::new(1.5, guide_cyan),
                    );
                }
                _ => {
                    painter.rect_stroke(
                        rect,
                        0.0,
                        Stroke::new(1.5, guide_cyan),
                        egui::StrokeKind::Outside,
                    );
                }
            }
        }

        // In-progress Pen path preview
        if !self.pen_points.is_empty() {
            for w in self.pen_points.windows(2) {
                let a = self.doc_to_screen(canvas_rect, pos2(w[0].pos[0], w[0].pos[1]));
                let b = self.doc_to_screen(canvas_rect, pos2(w[1].pos[0], w[1].pos[1]));
                painter.line_segment([a, b], Stroke::new(1.5, guide_cyan));
            }
            if let Some(last) = self.pen_points.last() {
                let s_last = self.doc_to_screen(canvas_rect, pos2(last.pos[0], last.pos[1]));
                if !self.pen_dragging_handle
                    && let Some(p) = pointer_pos
                    && canvas_rect.contains(p)
                {
                    painter.line_segment(
                        [s_last, p],
                        Stroke::new(1.0, guide_cyan.gamma_multiply(0.65)),
                    );
                }
            }
            for (idx, pt) in self.pen_points.iter().enumerate() {
                draw_anchor_and_handles(painter, self, canvas_rect, *pt, idx == 0);
            }
        }

        // Path Selection wireframe + anchor/handle overlay for active Vector layer
        if active_tool == ToolId::PathSelection
            && let Some(vec_layer) = doc.active_layer().and_then(|l| l.as_vector())
            && let VectorContent::Path { path, .. } = &vec_layer.content
        {
            for sp in &path.subpaths {
                for i in 0..sp.points.len().saturating_sub(1) {
                    let a = self
                        .doc_to_screen(canvas_rect, pos2(sp.points[i].pos[0], sp.points[i].pos[1]));
                    let b = self.doc_to_screen(
                        canvas_rect,
                        pos2(sp.points[i + 1].pos[0], sp.points[i + 1].pos[1]),
                    );
                    painter.line_segment([a, b], Stroke::new(1.0, guide_cyan));
                }
                if sp.closed && sp.points.len() >= 2 {
                    let a = self.doc_to_screen(
                        canvas_rect,
                        pos2(
                            sp.points.last().unwrap().pos[0],
                            sp.points.last().unwrap().pos[1],
                        ),
                    );
                    let b = self
                        .doc_to_screen(canvas_rect, pos2(sp.points[0].pos[0], sp.points[0].pos[1]));
                    painter.line_segment([a, b], Stroke::new(1.0, guide_cyan));
                }
                for pt in &sp.points {
                    draw_anchor_and_handles(painter, self, canvas_rect, *pt, false);
                }
            }
        }

        // Active Type layer anchor marker
        if active_tool == ToolId::Type
            && let Some(tl) = doc.active_layer().and_then(|l| l.as_text())
        {
            let s = self.doc_to_screen(canvas_rect, pos2(tl.pos[0], tl.pos[1]));
            draw_crosshair(painter, s, guide_cyan);
        }

        // Clone / Healing source anchor crosshair + active sample ghost
        if active_tool == ToolId::CloneStamp
            && let Some(anc) = self.clone_source_anchor
        {
            let s = self.doc_to_screen(canvas_rect, anc);
            draw_crosshair(painter, s, guide_cyan);
            if let Some(ActiveToolSession::Clone(cs)) = &self.active_session
                && let Some(p) = pointer_pos
            {
                let dp = self.screen_to_doc(canvas_rect, p);
                let off = cs.source_offset();
                let src_s = self.doc_to_screen(canvas_rect, pos2(dp.x + off.0, dp.y + off.1));
                draw_crosshair(painter, src_s, Color32::WHITE);
            }
        }
        if active_tool == ToolId::SpotHealing
            && opts.healing.mode == HealingMode::HealingBrush
            && let Some(anc) = self.heal_source_anchor
        {
            let s = self.doc_to_screen(canvas_rect, anc);
            draw_crosshair(painter, s, guide_cyan);
        }

        // Live circular / square brush cursor ring
        if !is_panning_mode
            && let Some(pos) = pointer_pos
            && canvas_rect.contains(pos)
        {
            let brush_diam = match active_tool {
                ToolId::Brush => Some(opts.brush.diameter),
                ToolId::Pencil => Some(opts.pencil.diameter),
                ToolId::Eraser => Some(opts.eraser.diameter),
                ToolId::BackgroundEraser => Some(opts.background_eraser.diameter),
                ToolId::CloneStamp => Some(opts.clone_stamp.diameter),
                ToolId::SpotHealing if opts.healing.mode != HealingMode::Patch => {
                    Some(opts.healing.diameter)
                }
                ToolId::BlurSharpen => Some(opts.filter_brush.diameter),
                ToolId::DodgeBurn => Some(opts.dodge_burn.diameter),
                _ => None,
            };

            if let Some(diam) = brush_diam {
                let screen_r = (diam * 0.5 * self.zoom).max(2.0);
                let outer = Stroke::new(1.0, Color32::BLACK);
                let inner = Stroke::new(1.0, Color32::WHITE);
                if active_tool == ToolId::Eraser && opts.eraser.mode == EraserMode::Block {
                    let rect = Rect::from_center_size(pos, vec2(screen_r * 2.0, screen_r * 2.0));
                    painter.rect_stroke(rect, 0.0, outer, egui::StrokeKind::Outside);
                    painter.rect_stroke(rect, 0.0, inner, egui::StrokeKind::Inside);
                } else {
                    painter.circle_stroke(pos, screen_r + 0.5, outer);
                    painter.circle_stroke(pos, screen_r - 0.5, inner);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_guide_interaction(
        &mut self,
        ui: &egui::Ui,
        doc: &mut CanvasDoc,
        full_rect: Rect,
        canvas_rect: Rect,
        pointer_pos: Option<Pos2>,
        primary_pressed: bool,
        primary_down: bool,
        primary_released: bool,
    ) {
        if primary_pressed && let Some(pos) = pointer_pos {
            if self.show_rulers {
                let top_ruler = Rect::from_min_max(
                    pos2(canvas_rect.min.x, full_rect.min.y),
                    pos2(full_rect.max.x, canvas_rect.min.y),
                );
                let left_ruler = Rect::from_min_max(
                    pos2(full_rect.min.x, canvas_rect.min.y),
                    pos2(canvas_rect.min.x, full_rect.max.y),
                );
                if top_ruler.contains(pos) {
                    let doc_y = self.snap_doc_value(self.screen_to_doc(canvas_rect, pos).y);
                    let id = doc.add_guide(GuideAxis::Horizontal, doc_y);
                    self.show_guides = true;
                    self.dragging_guide = Some(ActiveGuideDrag {
                        id,
                        axis: GuideAxis::Horizontal,
                    });
                    return;
                }
                if left_ruler.contains(pos) {
                    let doc_x = self.snap_doc_value(self.screen_to_doc(canvas_rect, pos).x);
                    let id = doc.add_guide(GuideAxis::Vertical, doc_x);
                    self.show_guides = true;
                    self.dragging_guide = Some(ActiveGuideDrag {
                        id,
                        axis: GuideAxis::Vertical,
                    });
                    return;
                }
            }

            if self.show_guides && ui.input(|i| i.modifiers.alt) && canvas_rect.contains(pos) {
                for g in &doc.guides {
                    let dist = match g.axis {
                        GuideAxis::Horizontal => {
                            (self.doc_to_screen(canvas_rect, pos2(0.0, g.position)).y - pos.y).abs()
                        }
                        GuideAxis::Vertical => {
                            (self.doc_to_screen(canvas_rect, pos2(g.position, 0.0)).x - pos.x).abs()
                        }
                    };
                    if dist <= 5.0 {
                        self.dragging_guide = Some(ActiveGuideDrag {
                            id: g.id,
                            axis: g.axis,
                        });
                        break;
                    }
                }
            }
        }

        if primary_down
            && let Some(drag) = self.dragging_guide
            && let Some(pos) = pointer_pos
        {
            let doc_pos = self.screen_to_doc(canvas_rect, pos);
            let new_val = self.snap_doc_value(match drag.axis {
                GuideAxis::Horizontal => doc_pos.y,
                GuideAxis::Vertical => doc_pos.x,
            });
            doc.move_guide(drag.id, new_val);
        }

        if primary_released
            && let Some(drag) = self.dragging_guide.take()
            && let Some(pos) = pointer_pos
        {
            let delete = match drag.axis {
                GuideAxis::Horizontal => pos.y < canvas_rect.min.y,
                GuideAxis::Vertical => pos.x < canvas_rect.min.x,
            };
            if delete {
                doc.remove_guide(drag.id);
            }
        }
    }

    fn draw_rulers(
        &self,
        ui: &egui::Ui,
        doc: &CanvasDoc,
        full_rect: Rect,
        canvas_rect: Rect,
        pointer_pos: Option<Pos2>,
    ) {
        let pal = current_palette(ui.ctx());
        let p = ui.painter_at(full_rect);
        let corner = Rect::from_min_max(full_rect.min, canvas_rect.min);
        let top_ruler = Rect::from_min_max(
            pos2(canvas_rect.min.x, full_rect.min.y),
            pos2(full_rect.max.x, canvas_rect.min.y),
        );
        let left_ruler = Rect::from_min_max(
            pos2(full_rect.min.x, canvas_rect.min.y),
            pos2(canvas_rect.min.x, full_rect.max.y),
        );

        p.rect_filled(corner, 0.0, pal.panel_bg);
        p.rect_filled(top_ruler, 0.0, pal.panel_bg);
        p.rect_filled(left_ruler, 0.0, pal.panel_bg);

        let ppu = self.ruler_unit.pixels_per_unit(doc.dpi);
        let step_units = choose_ruler_step(self.zoom * ppu);
        let font = FontId::proportional(9.5);
        let tick_stroke = Stroke::new(1.0, pal.text_muted);

        let doc_x0 = self.screen_to_doc(canvas_rect, canvas_rect.min).x / ppu;
        let doc_x1 = self.screen_to_doc(canvas_rect, canvas_rect.max).x / ppu;
        let first_ux = (doc_x0 / step_units).floor() as i64;
        let last_ux = (doc_x1 / step_units).ceil() as i64;
        for i in first_ux..=last_ux {
            let u = i as f32 * step_units;
            let sx = self.doc_to_screen(canvas_rect, pos2(u * ppu, 0.0)).x;
            if sx >= top_ruler.min.x && sx <= top_ruler.max.x {
                p.line_segment(
                    [pos2(sx, top_ruler.max.y - 6.0), pos2(sx, top_ruler.max.y)],
                    tick_stroke,
                );
                p.text(
                    pos2(sx + 2.0, top_ruler.min.y + 1.0),
                    Align2::LEFT_TOP,
                    format_unit_val(u),
                    font.clone(),
                    pal.text_muted,
                );
            }
            let mid_sx = self
                .doc_to_screen(canvas_rect, pos2((u + step_units * 0.5) * ppu, 0.0))
                .x;
            if mid_sx >= top_ruler.min.x && mid_sx <= top_ruler.max.x {
                p.line_segment(
                    [
                        pos2(mid_sx, top_ruler.max.y - 3.5),
                        pos2(mid_sx, top_ruler.max.y),
                    ],
                    tick_stroke,
                );
            }
        }

        let doc_y0 = self.screen_to_doc(canvas_rect, canvas_rect.min).y / ppu;
        let doc_y1 = self.screen_to_doc(canvas_rect, canvas_rect.max).y / ppu;
        let first_uy = (doc_y0 / step_units).floor() as i64;
        let last_uy = (doc_y1 / step_units).ceil() as i64;
        for i in first_uy..=last_uy {
            let u = i as f32 * step_units;
            let sy = self.doc_to_screen(canvas_rect, pos2(0.0, u * ppu)).y;
            if sy >= left_ruler.min.y && sy <= left_ruler.max.y {
                p.line_segment(
                    [pos2(left_ruler.max.x - 6.0, sy), pos2(left_ruler.max.x, sy)],
                    tick_stroke,
                );
                p.text(
                    pos2(left_ruler.min.x + 2.0, sy + 1.0),
                    Align2::LEFT_TOP,
                    format_unit_val(u),
                    font.clone(),
                    pal.text_muted,
                );
            }
            let mid_sy = self
                .doc_to_screen(canvas_rect, pos2(0.0, (u + step_units * 0.5) * ppu))
                .y;
            if mid_sy >= left_ruler.min.y && mid_sy <= left_ruler.max.y {
                p.line_segment(
                    [
                        pos2(left_ruler.max.x - 3.5, mid_sy),
                        pos2(left_ruler.max.x, mid_sy),
                    ],
                    tick_stroke,
                );
            }
        }

        if let Some(pos) = pointer_pos
            && canvas_rect.contains(pos)
        {
            let marker = Stroke::new(1.0, pal.guide_cyan);
            p.line_segment(
                [pos2(pos.x, top_ruler.min.y), pos2(pos.x, top_ruler.max.y)],
                marker,
            );
            p.line_segment(
                [pos2(left_ruler.min.x, pos.y), pos2(left_ruler.max.x, pos.y)],
                marker,
            );
        }

        let border = Stroke::new(1.0, pal.border);
        p.line_segment(
            [
                pos2(full_rect.min.x, canvas_rect.min.y),
                pos2(full_rect.max.x, canvas_rect.min.y),
            ],
            border,
        );
        p.line_segment(
            [
                pos2(canvas_rect.min.x, full_rect.min.y),
                pos2(canvas_rect.min.x, full_rect.max.y),
            ],
            border,
        );
    }
}

fn draw_marching_ants(
    painter: &egui::Painter,
    viewport: &ViewportState,
    canvas_rect: Rect,
    doc: &CanvasDoc,
    phase: f32,
) {
    let black_stroke = Stroke::new(1.0, Color32::BLACK);
    let white_stroke = Stroke::new(1.0, Color32::WHITE);
    let dash = 5.0_f32;
    let period = dash * 2.0;

    for &(p0, p1) in doc.selection.contour_runs() {
        let s0 = viewport.doc_to_screen(canvas_rect, pos2(p0[0] as f32, p0[1] as f32));
        let s1 = viewport.doc_to_screen(canvas_rect, pos2(p1[0] as f32, p1[1] as f32));
        let dx = s1.x - s0.x;
        let dy = s1.y - s0.y;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.5 {
            continue;
        }
        // Skip segments completely outside the canvas viewport.
        if (s0.x < canvas_rect.min.x && s1.x < canvas_rect.min.x)
            || (s0.x > canvas_rect.max.x && s1.x > canvas_rect.max.x)
            || (s0.y < canvas_rect.min.y && s1.y < canvas_rect.min.y)
            || (s0.y > canvas_rect.max.y && s1.y > canvas_rect.max.y)
        {
            continue;
        }

        let ux = dx / len;
        let uy = dy / len;
        painter.line_segment([s0, s1], black_stroke);

        let mut offset = -(phase % period);
        while offset < len {
            let seg_a = offset.max(0.0);
            let seg_b = (offset + dash).min(len);
            if seg_b > seg_a {
                let a = pos2(s0.x + ux * seg_a, s0.y + uy * seg_a);
                let b = pos2(s0.x + ux * seg_b, s0.y + uy * seg_b);
                painter.line_segment([a, b], white_stroke);
            }
            offset += period;
        }
    }
}

fn draw_crosshair(painter: &egui::Painter, center: Pos2, color: Color32) {
    let s = Stroke::new(1.5, color);
    painter.line_segment(
        [
            pos2(center.x - 6.0, center.y),
            pos2(center.x + 6.0, center.y),
        ],
        s,
    );
    painter.line_segment(
        [
            pos2(center.x, center.y - 6.0),
            pos2(center.x, center.y + 6.0),
        ],
        s,
    );
    painter.circle_stroke(center, 4.0, Stroke::new(1.0, Color32::BLACK));
}

fn draw_anchor_and_handles(
    painter: &egui::Painter,
    viewport: &ViewportState,
    canvas_rect: Rect,
    pt: AnchorPoint,
    highlight_start: bool,
) {
    let guide_cyan = current_palette(painter.ctx()).guide_cyan;
    let sp = viewport.doc_to_screen(canvas_rect, pos2(pt.pos[0], pt.pos[1]));
    let s_in = viewport.doc_to_screen(canvas_rect, pos2(pt.handle_in[0], pt.handle_in[1]));
    let s_out = viewport.doc_to_screen(canvas_rect, pos2(pt.handle_out[0], pt.handle_out[1]));
    let handle_stroke = Stroke::new(1.0, Color32::from_rgb(180, 230, 255));

    if s_in.distance(sp) > 1.5 {
        painter.line_segment([sp, s_in], handle_stroke);
        painter.circle_filled(s_in, 3.0, Color32::WHITE);
        painter.circle_stroke(s_in, 3.0, Stroke::new(1.0, guide_cyan));
    }
    if s_out.distance(sp) > 1.5 {
        painter.line_segment([sp, s_out], handle_stroke);
        painter.circle_filled(s_out, 3.0, Color32::WHITE);
        painter.circle_stroke(s_out, 3.0, Stroke::new(1.0, guide_cyan));
    }

    let box_rect = Rect::from_center_size(sp, vec2(6.0, 6.0));
    painter.rect_filled(
        box_rect,
        0.0,
        if highlight_start {
            guide_cyan
        } else {
            Color32::WHITE
        },
    );
    painter.rect_stroke(
        box_rect,
        0.0,
        Stroke::new(1.0, Color32::BLACK),
        egui::StrokeKind::Outside,
    );
}

#[inline]
fn effective_selection_op(shift: bool, subtract: bool, fallback: SelectionOp) -> SelectionOp {
    match (shift, subtract) {
        (true, true) => SelectionOp::Intersect,
        (true, false) => SelectionOp::Add,
        (false, true) => SelectionOp::Subtract,
        (false, false) => fallback,
    }
}

#[inline]
fn selection_op_for_modifiers(
    shift: bool,
    alt: bool,
    command: bool,
    fallback: SelectionOp,
) -> SelectionOp {
    effective_selection_op(shift, alt || command, fallback)
}

#[cfg(test)]
mod selection_modifier_tests {
    use super::*;

    #[test]
    fn shift_adds_control_subtracts_and_both_intersect() {
        assert_eq!(
            selection_op_for_modifiers(true, false, false, SelectionOp::Replace),
            SelectionOp::Add
        );
        assert_eq!(
            selection_op_for_modifiers(false, false, true, SelectionOp::Replace),
            SelectionOp::Subtract
        );
        assert_eq!(
            selection_op_for_modifiers(true, false, true, SelectionOp::Replace),
            SelectionOp::Intersect
        );
        assert_eq!(
            selection_op_for_modifiers(false, true, false, SelectionOp::Replace),
            SelectionOp::Subtract
        );
    }
}

/// A crop box of exactly `w` x `h` pixels, growing away from `anchor` towards the pointer and
/// kept inside the document.
fn sized_crop_rect(
    anchor: Pos2,
    pointer: Pos2,
    w: u32,
    h: u32,
    doc_w: u32,
    doc_h: u32,
) -> PixelRect {
    let w = w.clamp(1, doc_w.max(1)) as i32;
    let h = h.clamp(1, doc_h.max(1)) as i32;
    let ax = anchor.x.floor() as i32;
    let ay = anchor.y.floor() as i32;
    let x = if pointer.x < anchor.x { ax - w } else { ax };
    let y = if pointer.y < anchor.y { ay - h } else { ay };
    let x = x.clamp(0, (doc_w as i32 - w).max(0));
    let y = y.clamp(0, (doc_h as i32 - h).max(0));
    PixelRect::new(x, y, w as u32, h as u32)
}

/// What a fill was asked to paint over.
enum FillArea {
    /// A dragged box, in document pixels.
    Box(PixelRect),
    /// A paint-bucket or smart-fill click, in document coordinates.
    Point(Pos2),
    /// A gradient drag: its endpoints are free, so only the layer and opacity
    /// rules apply.
    Anywhere,
}

/// Why the active fill would put no paint down, phrased for the status bar.
///
/// All three fill modes write into a raster layer above zero opacity, and each
/// adds one area rule. Checking them in one place keeps the wording consistent
/// and stops a click or a box from failing silently — most often because a
/// vector or adjustment layer is active.
fn fill_refusal(
    doc: &CanvasDoc,
    mode: FillToolMode,
    area: FillArea,
    opacity: f32,
) -> Option<String> {
    let label = match mode {
        FillToolMode::Rect => "Box fill",
        FillToolMode::PaintBucket => "Paint bucket",
        FillToolMode::SmartFill => "Smart fill",
        FillToolMode::Gradient => "Gradient",
    };
    let paintable = doc
        .layer(doc.active_layer_id)
        .is_some_and(|layer| layer.as_raster().is_some());
    if !paintable {
        return Some(format!("{label} needs a raster layer"));
    }
    if opacity <= 0.0 {
        return Some(format!("{label} needs an opacity above 0 %"));
    }
    match area {
        FillArea::Box(rect) => {
            let on_sheet = rect.x < doc.width as i32
                && rect.y < doc.height as i32
                && rect.x + rect.w as i32 > 0
                && rect.y + rect.h as i32 > 0;
            if !on_sheet {
                return Some(format!("{label} needs the box on the sheet"));
            }
        }
        FillArea::Point(point) => {
            let (x, y) = (point.x.floor() as i32, point.y.floor() as i32);
            if x < 0 || y < 0 || x >= doc.width as i32 || y >= doc.height as i32 {
                return Some(format!("{label} needs the click on the sheet"));
            }
            if !doc.selection.is_empty() && doc.selection.sample(x, y) == 0 {
                return Some(format!("{label} needs the click inside the selection"));
            }
        }
        FillArea::Anywhere => {}
    }

    None
}

fn points_to_pixel_rect(a: Pos2, b: Pos2) -> PixelRect {
    let x0 = a.x.min(b.x).floor() as i32;
    let y0 = a.y.min(b.y).floor() as i32;
    let x1 = a.x.max(b.x).ceil() as i32;
    let y1 = a.y.max(b.y).ceil() as i32;
    PixelRect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
}

fn choose_ruler_step(px_per_unit_screen: f32) -> f32 {
    let target_px = 70.0;
    let raw = target_px / px_per_unit_screen.max(1e-4);
    let pow10 = 10_f32.powf(raw.log10().floor());
    let norm = raw / pow10;
    let nice = if norm < 1.5 {
        1.0
    } else if norm < 3.5 {
        2.0
    } else if norm < 7.5 {
        5.0
    } else {
        10.0
    };
    (nice * pow10).max(0.1)
}

fn format_unit_val(v: f32) -> String {
    if (v - v.round()).abs() < 1e-3 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

#[inline]
fn rgba_luma(c: ColorRgba8) -> u8 {
    (0.299 * c.r as f32 + 0.587 * c.g as f32 + 0.114 * c.b as f32)
        .round()
        .clamp(0.0, 255.0) as u8
}

fn crop_corners_screen(viewport: &ViewportState, canvas_rect: Rect, rect: PixelRect) -> [Pos2; 4] {
    [
        viewport.doc_to_screen(canvas_rect, pos2(rect.x as f32, rect.y as f32)),
        viewport.doc_to_screen(canvas_rect, pos2(rect.right() as f32, rect.y as f32)),
        viewport.doc_to_screen(canvas_rect, pos2(rect.right() as f32, rect.bottom() as f32)),
        viewport.doc_to_screen(canvas_rect, pos2(rect.x as f32, rect.bottom() as f32)),
    ]
}

fn constrain_point_aspect(anchor: Pos2, target: Pos2, aspect_w_over_h: f32) -> Pos2 {
    let dx = target.x - anchor.x;
    let dy = target.y - anchor.y;
    let sx = if dx >= 0.0 { 1.0 } else { -1.0 };
    let sy = if dy >= 0.0 { 1.0 } else { -1.0 };
    let aw = dx.abs();
    let ah = dy.abs();
    if aw / aspect_w_over_h.max(1e-4) >= ah {
        pos2(
            anchor.x + sx * aw,
            anchor.y + sy * (aw / aspect_w_over_h.max(1e-4)),
        )
    } else {
        pos2(anchor.x + sx * (ah * aspect_w_over_h), anchor.y + sy * ah)
    }
}

fn point_in_quad_screen(p: Pos2, corners: &[Pos2; 4]) -> bool {
    let mut sign = 0_i32;
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if cross.abs() > 1e-4 {
            let s = if cross > 0.0 { 1 } else { -1 };
            if sign == 0 {
                sign = s;
            } else if sign != s {
                return false;
            }
        }
    }
    true
}

fn quads_close(a: &FreeTransformQuad, b: &FreeTransformQuad) -> bool {
    a.corners
        .iter()
        .zip(b.corners.iter())
        .all(|(ca, cb)| (ca[0] - cb[0]).abs() < 0.5 && (ca[1] - cb[1]).abs() < 0.5)
}

/// Maps a transform box from the bounds it was authored on to the active layer's bounds.
fn remap_transform_quad(
    quad: FreeTransformQuad,
    from: PixelRect,
    to: PixelRect,
) -> FreeTransformQuad {
    let sx = to.w as f32 / from.w.max(1) as f32;
    let sy = to.h as f32 / from.h.max(1) as f32;
    FreeTransformQuad {
        corners: quad.corners.map(|[x, y]| {
            [
                to.x as f32 + (x - from.x as f32) * sx,
                to.y as f32 + (y - from.y as f32) * sy,
            ]
        }),
    }
}

fn text_box_hit(tl: &TextLayer, doc_pos: Pos2) -> bool {
    let p = tl.doc_to_local([doc_pos.x, doc_pos.y]);
    let [x, y, w, h] = tl.bounds;
    p[0] >= x - 4.0 && p[0] <= x + w + 4.0 && p[1] >= y - 4.0 && p[1] <= y + h + 4.0
}

/// Applies a text-box handle drag (move, scale from a corner, or rotate about the centre).
fn apply_text_handle_drag(doc: &mut CanvasDoc, drag: &TextHandleDrag, dp: Pos2, shift: bool) {
    let start = &drag.start;
    let mut next = start.clone();
    match drag.handle {
        TextHandle::Body => {
            let d = dp - drag.start_doc;
            next.pos = [start.pos[0] + d.x, start.pos[1] + d.y];
        }
        TextHandle::Rotate => {
            let (cx, cy) = start.centre();
            let a0 = (drag.start_doc.y - cy).atan2(drag.start_doc.x - cx);
            let a1 = (dp.y - cy).atan2(dp.x - cx);
            let mut angle = start.rotation + (a1 - a0);
            if shift {
                let step = std::f32::consts::PI / 12.0;
                angle = (angle / step).round() * step;
            }
            next.rotation = angle;
        }
        TextHandle::Corner(i) => {
            let cs = start.corners();
            let anchor = pos2(cs[(i + 2) % 4][0], cs[(i + 2) % 4][1]);
            if start.box_width.is_some() {
                // Area text: resize the box, keeping the opposite corner fixed; the text rewraps.
                let local = start.doc_to_local([dp.x, dp.y]);
                let [bx, by, bw, bh] = start.bounds;
                let (nx, ny, nw, nh) = match i {
                    0 => (local[0], local[1], bx + bw - local[0], by + bh - local[1]),
                    1 => (bx, local[1], local[0] - bx, by + bh - local[1]),
                    2 => (bx, by, local[0] - bx, local[1] - by),
                    _ => (local[0], by, bx + bw - local[0], local[1] - by),
                };
                next.pos = [nx, ny];
                next.box_width = Some(nw.max(8.0));
                if start.box_height.is_some() {
                    next.box_height = Some(nh.max(8.0));
                }
            } else {
                let handle = pos2(cs[i][0], cs[i][1]);
                let v0 = handle - anchor;
                let v1 = dp - anchor;
                let scale =
                    ((v0.x * v1.x + v0.y * v1.y) / v0.length_sq().max(1.0)).clamp(0.05, 20.0);
                next.font_size = (start.font_size * scale).clamp(4.0, 512.0);
            }
            next.rasterize(doc.width, doc.height);
            // Pin the opposite corner while the box changes.
            let after = next.corners();
            let pinned = after[(i + 2) % 4];
            next.pos[0] += anchor.x - pinned[0];
            next.pos[1] += anchor.y - pinned[1];
        }
    }
    next.rasterize(doc.width, doc.height);
    if let Some(t) = doc.layer_mut(drag.layer_id).and_then(|l| l.as_text_mut()) {
        *t = next;
    }
    doc.dirty.mark_full();
}

fn char_boundary(s: &str, index: usize) -> usize {
    s.char_indices()
        .nth(index)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

fn insert_at_char(s: &mut String, index: usize, inserted: &str) {
    let b = char_boundary(s, index);
    s.insert_str(b, inserted);
}

fn remove_char_before(s: &mut String, index: usize) {
    if index == 0 {
        return;
    }
    let b = char_boundary(s, index - 1);
    let e = char_boundary(s, index);
    s.replace_range(b..e, "");
}

fn remove_char_at(s: &mut String, index: usize) -> bool {
    if index >= s.chars().count() {
        return false;
    }
    let b = char_boundary(s, index);
    let e = char_boundary(s, index + 1);
    s.replace_range(b..e, "");
    true
}

#[cfg(test)]
mod crop_size_tests {
    use super::*;

    #[test]
    fn sized_crop_rect_places_and_clamps() {
        // Down/right of the anchor: the box starts at the anchor.
        let r = sized_crop_rect(pos2(100.0, 100.0), pos2(200.0, 200.0), 300, 400, 1000, 800);
        assert_eq!((r.x, r.y, r.w, r.h), (100, 100, 300, 400));

        // Up/left of the anchor: it grows towards the pointer and stays inside the document.
        let r = sized_crop_rect(pos2(100.0, 100.0), pos2(20.0, 20.0), 300, 400, 1000, 800);
        assert_eq!((r.x, r.y, r.w, r.h), (0, 0, 300, 400));

        // A size larger than the canvas shrinks to the canvas.
        let r = sized_crop_rect(pos2(10.0, 10.0), pos2(20.0, 20.0), 5000, 5000, 800, 600);
        assert_eq!((r.x, r.y, r.w, r.h), (0, 0, 800, 600));
    }

    #[test]
    fn grid_snapping_rounds_document_points() {
        let mut vp = ViewportState::new();
        vp.grid_size = 50.0;
        let p = pos2(12.0, 74.0);
        assert_eq!(vp.snap_doc_point(p), p, "snapping is opt-in");
        vp.snap_to_grid = true;
        assert_eq!(vp.snap_doc_point(p), pos2(0.0, 50.0));
        assert_eq!(vp.snap_doc_point(pos2(26.0, 75.0)), pos2(50.0, 100.0));
    }
}

#[cfg(test)]
mod edit_session_tests {
    use super::*;

    #[test]
    fn crop_session_is_reported_and_committed() {
        let mut doc = CanvasDoc::new_blank("Session", 200, 150, None);
        let mut vp = ViewportState::new();
        assert_eq!(vp.active_edit_session(), None);
        vp.crop_rect = Some(PixelRect::new(20, 10, 120, 90));
        assert_eq!(vp.active_edit_session(), Some(EditSession::Crop));
        assert!(vp.commit_edit_session(&mut doc, ResampleFilter::Lanczos3, false, 0.0));
        assert_eq!(vp.active_edit_session(), None);
        assert_eq!((doc.width, doc.height), (120, 90));
    }

    #[test]
    fn transform_session_is_reported_and_committed_by_a_tool_switch() {
        let mut doc = CanvasDoc::new_blank("Session", 200, 150, Some(ColorRgba8::WHITE));
        let mut vp = ViewportState::new();
        vp.begin_free_transform(&doc);
        assert_eq!(vp.active_edit_session(), Some(EditSession::Transform));
        if let Some(ft) = vp.free_transform.as_mut() {
            ft.quad.translate(20.0, 10.0);
        }
        let steps = doc.history.entries().len();
        assert!(vp.commit_edit_session(&mut doc, ResampleFilter::Lanczos3, false, 0.0));
        assert_eq!(vp.active_edit_session(), None);
        assert_eq!(doc.history.entries().len(), steps + 1);
    }

    #[test]
    fn discarding_a_crop_leaves_the_document_alone() {
        let mut doc = CanvasDoc::new_blank("Session", 200, 150, None);
        let mut vp = ViewportState::new();
        vp.crop_rect = Some(PixelRect::new(20, 10, 120, 90));
        vp.discard_edit_session(&mut doc);
        assert_eq!(vp.active_edit_session(), None);
        assert_eq!((doc.width, doc.height), (200, 150));
    }

    #[test]
    fn repeat_reapplies_the_last_free_transform() {
        let mut doc = CanvasDoc::new_blank("Repeat", 200, 150, Some(ColorRgba8::WHITE));
        let top = doc.add_raster_layer("Top");
        doc.layer_mut(top)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(20, 20, 10, 10),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );

        let mut vp = ViewportState::new();
        assert!(!vp.repeat_last_transform(&mut doc));
        vp.begin_free_transform(&doc);
        if let Some(ft) = vp.free_transform.as_mut() {
            ft.quad.translate(10.0, 0.0);
        }
        assert!(vp.commit_free_transform(&mut doc, ResampleFilter::Nearest));
        let first = doc.layer_bounds(top);
        assert_eq!(first, PixelRect::new(30, 20, 10, 10));

        assert!(vp.repeat_last_transform(&mut doc));
        assert_eq!(doc.layer_bounds(top), PixelRect::new(40, 20, 10, 10));
    }
}

#[cfg(test)]
mod brush_hud_tests {
    use super::*;

    #[test]
    fn brush_hud_covers_brush_tools_and_excludes_patch() {
        let mut opts = ToolOptions::default();
        for tool in [
            ToolId::Brush,
            ToolId::Pencil,
            ToolId::Eraser,
            ToolId::BackgroundEraser,
            ToolId::CloneStamp,
            ToolId::BlurSharpen,
            ToolId::DodgeBurn,
        ] {
            assert!(brush_hud_available(tool, &opts), "{tool:?}");
        }

        opts.healing.mode = HealingMode::SpotHealing;
        assert!(brush_hud_available(ToolId::SpotHealing, &opts));
        opts.healing.mode = HealingMode::Patch;
        assert!(!brush_hud_available(ToolId::SpotHealing, &opts));
    }

    #[test]
    fn brush_hud_titles_follow_the_active_mode() {
        let mut opts = ToolOptions::default();

        opts.filter_brush.mode = FilterBrushMode::Blur;
        assert_eq!(brush_hud_title(ToolId::BlurSharpen, &opts), "Blur");
        opts.filter_brush.mode = FilterBrushMode::Sharpen;
        assert_eq!(brush_hud_title(ToolId::BlurSharpen, &opts), "Sharpen");
        opts.filter_brush.mode = FilterBrushMode::Smudge;
        assert_eq!(brush_hud_title(ToolId::BlurSharpen, &opts), "Smudge");

        opts.dodge_burn.mode = ExposureMode::Dodge;
        assert_eq!(brush_hud_title(ToolId::DodgeBurn, &opts), "Dodge");
        opts.dodge_burn.mode = ExposureMode::Burn;
        assert_eq!(brush_hud_title(ToolId::DodgeBurn, &opts), "Burn");
        opts.dodge_burn.mode = ExposureMode::SpongeSaturate;
        assert_eq!(brush_hud_title(ToolId::DodgeBurn, &opts), "Sponge+");
        opts.dodge_burn.mode = ExposureMode::SpongeDesaturate;
        assert_eq!(brush_hud_title(ToolId::DodgeBurn, &opts), "Sponge-");
    }

    #[test]
    fn brush_hud_preview_maps_tool_tip_settings() {
        let mut opts = ToolOptions::default();
        opts.brush.diameter = 77.0;
        opts.brush.flow = 0.42;
        assert_eq!(brush_hud_preview_settings(ToolId::Brush, &opts), opts.brush);

        opts.filter_brush.hardness = 0.3;
        opts.filter_brush.strength = 0.65;
        let preview = brush_hud_preview_settings(ToolId::BlurSharpen, &opts);
        assert_eq!(preview.hardness, 0.3);
        assert_eq!(preview.flow, 0.65);

        let pencil = brush_hud_preview_settings(ToolId::Pencil, &opts);
        assert_eq!(pencil.tip_shape, BrushTipShape::Square);
        assert_eq!(pencil.hardness, 1.0);

        opts.eraser.mode = EraserMode::Brush;
        opts.eraser.hardness = 0.4;
        let eraser = brush_hud_preview_settings(ToolId::Eraser, &opts);
        assert_eq!(eraser.tip_shape, BrushTipShape::Round);
        assert_eq!(eraser.hardness, 0.4);

        opts.eraser.mode = EraserMode::Block;
        let block_eraser = brush_hud_preview_settings(ToolId::Eraser, &opts);
        assert_eq!(block_eraser.tip_shape, BrushTipShape::Square);
        assert_eq!(block_eraser.hardness, 1.0);
    }
}

#[cfg(test)]
mod canvas_press_latch_tests {
    use super::latch_canvas_press;

    #[test]
    fn a_same_frame_click_keeps_the_press_latched() {
        // Press and release land in one frame, so egui reports no button down: the press must
        // still win, or the dab, sample, or move press is dropped.
        let active = latch_canvas_press(false, true, false, true);
        assert!(active);
        // The next idle frame clears it.
        assert!(!latch_canvas_press(active, false, false, true));
    }

    #[test]
    fn a_press_that_belongs_to_a_popup_never_latches() {
        assert!(!latch_canvas_press(false, true, true, false));
        // The same held press moving over the canvas later must stay out.
        assert!(!latch_canvas_press(false, false, true, true));
    }

    #[test]
    fn a_canvas_drag_stays_latched_while_it_crosses_a_popup() {
        let active = latch_canvas_press(false, true, true, true);
        assert!(active);
        assert!(latch_canvas_press(active, false, true, false));
        assert!(!latch_canvas_press(active, false, false, false));
    }
}

#[cfg(test)]
mod same_frame_click_tests {
    use super::*;

    fn canvas() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))
    }

    fn viewport(doc: &CanvasDoc) -> ViewportState {
        let mut vp = ViewportState::new();
        vp.center_doc = vec2(doc.width as f32 * 0.5, doc.height as f32 * 0.5);
        vp
    }

    #[allow(clippy::too_many_arguments)]
    fn run_tool(
        vp: &mut ViewportState,
        doc: &mut CanvasDoc,
        tool: ToolId,
        pos: Pos2,
        pressed: bool,
        down: bool,
        released: bool,
    ) {
        let opts = ToolOptions::default();
        let mut status = None;
        vp.handle_tool_frame(
            doc,
            canvas(),
            tool,
            &opts,
            SelectionOp::Replace,
            Some(pos),
            pressed,
            down,
            released,
            false,
            false,
            false,
            false,
            1.0,
            &mut status,
        );
    }

    #[test]
    fn a_same_frame_click_finishes_the_move_gesture() {
        let mut doc = CanvasDoc::new_blank("Click", 200, 150, Some(ColorRgba8::WHITE));
        let mut vp = viewport(&doc);
        run_tool(
            &mut vp,
            &mut doc,
            ToolId::Move,
            pos2(200.0, 150.0),
            true,
            false,
            true,
        );
        assert!(vp.move_drag.is_none());
    }

    #[test]
    fn a_held_press_still_keeps_the_move_gesture_open() {
        let mut doc = CanvasDoc::new_blank("Click", 200, 150, Some(ColorRgba8::WHITE));
        let mut vp = viewport(&doc);
        run_tool(
            &mut vp,
            &mut doc,
            ToolId::Move,
            pos2(200.0, 150.0),
            true,
            true,
            false,
        );
        assert!(vp.move_drag.is_some());
    }

    #[test]
    fn a_release_from_an_older_click_leaves_a_held_press_open() {
        let mut doc = CanvasDoc::new_blank("Click", 200, 150, Some(ColorRgba8::WHITE));
        let mut vp = viewport(&doc);
        run_tool(
            &mut vp,
            &mut doc,
            ToolId::Move,
            pos2(200.0, 150.0),
            true,
            true,
            true,
        );
        assert!(vp.move_drag.is_some());
    }

    #[test]
    fn a_same_frame_click_finishes_the_text_gesture() {
        let mut doc = CanvasDoc::new_blank("Click", 200, 150, Some(ColorRgba8::WHITE));
        let before = doc.layers.len();
        let mut vp = viewport(&doc);
        run_tool(
            &mut vp,
            &mut doc,
            ToolId::Type,
            pos2(200.0, 150.0),
            true,
            false,
            true,
        );
        assert!(vp.text_pending.is_none());
        assert_eq!(doc.layers.len(), before + 1);
    }

    #[test]
    fn a_same_frame_click_paints_a_brush_dab() {
        let mut doc = CanvasDoc::new_blank("Click", 200, 150, Some(ColorRgba8::WHITE));
        let mut vp = viewport(&doc);
        run_tool(
            &mut vp,
            &mut doc,
            ToolId::Brush,
            pos2(200.0, 150.0),
            true,
            false,
            true,
        );
        let dab = doc.sample_composite_color(100, 75, 0).expect("dab pixel");
        assert_ne!(dab, ColorRgba8::WHITE, "the click must paint a dab");
    }

    #[test]
    fn a_same_frame_click_updates_the_eyedropper_foreground() {
        let mut doc = CanvasDoc::new_blank("Click", 200, 150, Some(ColorRgba8::WHITE));
        doc.foreground = ColorRgba8::BLACK;
        let mut vp = viewport(&doc);
        run_tool(
            &mut vp,
            &mut doc,
            ToolId::Eyedropper,
            pos2(200.0, 150.0),
            true,
            false,
            true,
        );
        assert_eq!(doc.foreground, ColorRgba8::WHITE);
    }
}

#[cfg(test)]
mod fill_refusal_tests {
    use super::*;

    fn white_doc() -> CanvasDoc {
        CanvasDoc::new_blank("Fill", 32, 32, Some(editor_core::ColorRgba8::WHITE))
    }

    fn vector_layer(doc: &mut CanvasDoc) {
        doc.add_vector_layer(
            "Shape",
            VectorContent::Path {
                path: VectorPath::rectangle(2.0, 2.0, 8.0, 8.0, 0.0),
                fill: VectorFill::Solid(editor_core::ColorRgba8::WHITE),
                stroke: None,
            },
            Affine2D::IDENTITY,
        );
    }

    #[test]
    fn box_fill_says_why_a_layer_cannot_take_paint() {
        let mut doc = white_doc();
        let box_rect = PixelRect::new(4, 4, 8, 8);
        let mode = FillToolMode::Rect;

        assert_eq!(fill_refusal(&doc, mode, FillArea::Box(box_rect), 1.0), None);
        assert_eq!(
            fill_refusal(&doc, mode, FillArea::Box(box_rect), 0.0),
            Some("Box fill needs an opacity above 0 %".to_string())
        );
        assert_eq!(
            fill_refusal(&doc, mode, FillArea::Box(PixelRect::new(40, 40, 4, 4)), 1.0),
            Some("Box fill needs the box on the sheet".to_string())
        );

        vector_layer(&mut doc);
        assert_eq!(
            fill_refusal(&doc, mode, FillArea::Box(box_rect), 1.0),
            Some("Box fill needs a raster layer".to_string())
        );
    }

    #[test]
    fn bucket_and_smart_fill_report_the_same_reasons() {
        let mut doc = white_doc();
        let inside = FillArea::Point(pos2(6.0, 6.0));

        for mode in [FillToolMode::PaintBucket, FillToolMode::SmartFill] {
            let label = if mode == FillToolMode::PaintBucket {
                "Paint bucket"
            } else {
                "Smart fill"
            };
            assert_eq!(
                fill_refusal(&doc, mode, FillArea::Point(pos2(6.0, 6.0)), 1.0),
                None,
                "{label} has nothing to complain about inside the sheet"
            );
            assert_eq!(
                fill_refusal(&doc, mode, FillArea::Point(pos2(40.0, 40.0)), 1.0),
                Some(format!("{label} needs the click on the sheet"))
            );
            assert_eq!(
                fill_refusal(&doc, mode, FillArea::Point(pos2(6.0, 6.0)), 0.0),
                Some(format!("{label} needs an opacity above 0 %"))
            );
        }

        // A click outside the selection is refused with the same wording.
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(20, 20, 4, 4),
            SelectionOp::Replace,
        );
        assert_eq!(
            fill_refusal(&doc, FillToolMode::PaintBucket, inside, 1.0),
            Some("Paint bucket needs the click inside the selection".to_string())
        );

        // And a vector layer on top refuses every mode.
        vector_layer(&mut doc);
        assert_eq!(
            fill_refusal(
                &doc,
                FillToolMode::SmartFill,
                FillArea::Point(pos2(22.0, 22.0)),
                1.0
            ),
            Some("Smart fill needs a raster layer".to_string())
        );
    }

    #[test]
    fn gradient_reports_the_same_layer_and_opacity_rules() {
        let mut doc = white_doc();
        assert_eq!(
            fill_refusal(&doc, FillToolMode::Gradient, FillArea::Anywhere, 1.0),
            None
        );
        assert_eq!(
            fill_refusal(&doc, FillToolMode::Gradient, FillArea::Anywhere, 0.0),
            Some("Gradient needs an opacity above 0 %".to_string())
        );

        vector_layer(&mut doc);
        assert_eq!(
            fill_refusal(&doc, FillToolMode::Gradient, FillArea::Anywhere, 1.0),
            Some("Gradient needs a raster layer".to_string())
        );
    }
}
