//! CS6 Essentials 3-Pane Tabbed Right Dock (Color|Swatches, Adjustments|Styles,
//! Layers|History|Navigator|Channels|Paths) plus the collapsible vertical Mini Icon Rail.

use std::path::PathBuf;

use editor_core::document::{LayerAlign, LayerDistribute, LayerSelectionMode};
use editor_core::{
    AdjustmentOp, BevelEmbossStyle, BlendMode, CanvasDoc, ColorOverlayStyle, ColorRgba8,
    DropShadowStyle, Layer, LayerId, LayerKind, LayerStyles, OuterGlowStyle, PaintTarget,
    SavedPath, SavedSelection, StrokeStyle, VectorContent,
};
use editor_plotter::{CutJob, CutterProfile};
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, pos2, vec2};

use crate::canvas_cache::ThumbnailCache;
use crate::icons::{UiIcon, draw_ui_icon, icon_button};
use crate::panels::color_panel::{ColorPanelState, show_color_tab, show_swatches_tab};
use crate::panels::cutbear::{CutBearAction, CutBearState, show_cutbear_panel};
use crate::preferences::{
    MAX_HISTORY_MEMORY_MB, MAX_HISTORY_STATES, MIN_HISTORY_MEMORY_MB, MIN_HISTORY_STATES,
};
use crate::theme::{
    CS6_ACCENT, CS6_BORDER, CS6_DIVIDER, CS6_GUIDE_CYAN, CS6_SURFACE_ALT, CS6_TAB_ACTIVE,
    CS6_TAB_INACTIVE, CS6_TEXT, CS6_TEXT_MUTED, CS6_WELL_BG,
};
use crate::viewport::ViewportState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopDockTab {
    Color,
    Swatches,
}

impl TopDockTab {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Swatches => "swatches",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().as_str() {
            "color" => Some(Self::Color),
            "swatches" => Some(Self::Swatches),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidDockTab {
    Adjustments,
    Mask,
    Styles,
}

impl MidDockTab {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Adjustments => "adjustments",
            Self::Mask => "mask",
            Self::Styles => "styles",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().as_str() {
            "adjustments" => Some(Self::Adjustments),
            "mask" => Some(Self::Mask),
            "styles" => Some(Self::Styles),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotDockTab {
    Layers,
    History,
    Navigator,
    Channels,
    Paths,
}

/// Which workspace the right dock is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightDockMode {
    /// The CS6 Essentials color, adjustments, styles, and layers panes.
    Essentials,
    /// The CutBear cutter workspace.
    CutBear,
}

impl BotDockTab {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Layers => "layers",
            Self::History => "history",
            Self::Navigator => "navigator",
            Self::Channels => "channels",
            Self::Paths => "paths",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().as_str() {
            "layers" => Some(Self::Layers),
            "history" => Some(Self::History),
            "navigator" => Some(Self::Navigator),
            "channels" => Some(Self::Channels),
            "paths" => Some(Self::Paths),
            _ => None,
        }
    }
}

pub enum RightDockAction {
    None,
    StartCut {
        port: PathBuf,
        profile: CutterProfile,
        job: CutJob,
    },
    CancelCut,
    CancelCutBatch,
    OpenInCutBear,
    SelectCutArea,
    SelectCutArtwork,
    ClearCutSelection,
    HistoryStatesChanged(usize),
    HistoryMemoryChanged(usize),
    AlignSelected(LayerAlign),
    DistributeSelected(LayerDistribute),
    OpenBlendingOptions(LayerId),
    CopyLayerStyle(LayerId),
    PasteLayerStyle(LayerId),
    ClearLayerStyle(LayerId),
    OpenAdjustment(AdjustmentOp),
    EditEffect(LayerId),
}

/// Persistent UI interaction state for the Layers sub-pane.
#[derive(Default)]
pub struct LayersPanelState {
    renaming_layer: Option<(LayerId, String)>,
    opacity_drag_start: Option<(LayerId, f32)>,
    fill_drag_start: Option<(LayerId, f32)>,
    dragging_layer: Option<LayerId>,
    /// Last layer picked without Shift, used as the Shift-click range anchor.
    selection_anchor: Option<LayerId>,
}

/// Persistent interaction state for the Channels pane.
#[derive(Default)]
pub struct ChannelsPanelState {
    pub selected_alpha: Option<String>,
    pub channel_name: String,
}

/// Persistent interaction state for the Paths pane.
#[derive(Default)]
pub struct PathsPanelState {
    pub selected_path: Option<String>,
    pub path_name: String,
}

pub struct RightDockState {
    pub mode: RightDockMode,
    pub top_tab: TopDockTab,
    pub mid_tab: MidDockTab,
    pub bot_tab: BotDockTab,
    pub color_state: ColorPanelState,
    pub layers_ui: LayersPanelState,
    pub channels_ui: ChannelsPanelState,
    pub paths_ui: PathsPanelState,
    pub cutbear: CutBearState,
}

impl Default for RightDockState {
    fn default() -> Self {
        Self {
            mode: RightDockMode::Essentials,
            top_tab: TopDockTab::Color,
            mid_tab: MidDockTab::Adjustments,
            bot_tab: BotDockTab::Layers,
            color_state: ColorPanelState::default(),
            layers_ui: LayersPanelState::default(),
            channels_ui: ChannelsPanelState::default(),
            paths_ui: PathsPanelState::default(),
            cutbear: CutBearState::default(),
        }
    }
}

fn cs6_tab_bar<T: Copy + PartialEq>(ui: &mut egui::Ui, current: &mut T, tabs: &[(T, &str)]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for &(val, label) in tabs {
            let active = *current == val;
            let fill = if active {
                CS6_TAB_ACTIVE
            } else {
                CS6_TAB_INACTIVE
            };
            let txt_col = if active {
                Color32::WHITE
            } else {
                CS6_TEXT_MUTED
            };
            let btn = egui::Button::new(egui::RichText::new(label).small().color(txt_col))
                .fill(fill)
                .corner_radius(CornerRadius {
                    nw: 2,
                    ne: 2,
                    sw: 0,
                    se: 0,
                })
                .stroke(Stroke::new(
                    1.0,
                    if active { CS6_BORDER } else { CS6_DIVIDER },
                ));
            if ui.add(btn).clicked() {
                *current = val;
            }
        }
    });
    let r = ui.available_rect_before_wrap();
    ui.painter().line_segment(
        [pos2(r.min.x, r.min.y), pos2(r.max.x, r.min.y)],
        Stroke::new(1.0, CS6_BORDER),
    );
}

/// Thin 28px CS6 Mini Icon Rail along the right edge for quick switching/opening panels.
pub fn show_mini_dock_rail(ui: &mut egui::Ui, state: &mut RightDockState, dock_open: &mut bool) {
    ui.vertical_centered(|ui| {
        ui.add_space(4.0);
        let chev = if *dock_open { "»" } else { "«" };
        if ui
            .small_button(chev)
            .on_hover_text(if *dock_open {
                "Collapse Panels"
            } else {
                "Expand Panels"
            })
            .clicked()
        {
            *dock_open = !*dock_open;
        }
        ui.separator();

        let essentials = state.mode == RightDockMode::Essentials;
        if icon_button(
            ui,
            UiIcon::ColorIcon,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.top_tab, TopDockTab::Color),
            "Color & Swatches",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.top_tab = TopDockTab::Color;
            *dock_open = true;
        }
        if icon_button(
            ui,
            UiIcon::AdjBrightness,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.mid_tab, MidDockTab::Adjustments),
            "Adjustments",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.mid_tab = MidDockTab::Adjustments;
            *dock_open = true;
        }
        if icon_button(
            ui,
            UiIcon::AddMask,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.mid_tab, MidDockTab::Mask),
            "Masks",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.mid_tab = MidDockTab::Mask;
            *dock_open = true;
        }
        if icon_button(
            ui,
            UiIcon::StylesIcon,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.mid_tab, MidDockTab::Styles),
            "Layer Styles Presets",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.mid_tab = MidDockTab::Styles;
            *dock_open = true;
        }
        ui.separator();
        if icon_button(
            ui,
            UiIcon::LayerRaster,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.bot_tab, BotDockTab::Layers),
            "Layers Panel",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.bot_tab = BotDockTab::Layers;
            *dock_open = true;
        }
        if icon_button(
            ui,
            UiIcon::HistoryIcon,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.bot_tab, BotDockTab::History),
            "History Panel",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.bot_tab = BotDockTab::History;
            *dock_open = true;
        }
        if icon_button(
            ui,
            UiIcon::NavigatorIcon,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.bot_tab, BotDockTab::Navigator),
            "Navigator Panel",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.bot_tab = BotDockTab::Navigator;
            *dock_open = true;
        }
        if icon_button(
            ui,
            UiIcon::ChannelsIcon,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.bot_tab, BotDockTab::Channels),
            "Channels Panel",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.bot_tab = BotDockTab::Channels;
            *dock_open = true;
        }
        if icon_button(
            ui,
            UiIcon::PathsIcon,
            vec2(26.0, 26.0),
            *dock_open && essentials && matches!(state.bot_tab, BotDockTab::Paths),
            "Paths Panel",
        )
        .clicked()
        {
            state.mode = RightDockMode::Essentials;
            state.bot_tab = BotDockTab::Paths;
            *dock_open = true;
        }
        ui.separator();
        if icon_button(
            ui,
            UiIcon::Scissors,
            vec2(26.0, 26.0),
            *dock_open && state.mode == RightDockMode::CutBear,
            "CutBear cutter workspace",
        )
        .clicked()
        {
            state.mode = RightDockMode::CutBear;
            *dock_open = true;
        }
    });
}

struct FlatLayerRow {
    id: LayerId,
    name: String,
    visible: bool,
    kind_icon: UiIcon,
    is_group: bool,
    expanded: bool,
    child_count: usize,
    clipping_mask: bool,
    has_styles: bool,
    has_mask: bool,
    mask_enabled: bool,
    can_rasterize: bool,
    can_convert_to_smart: bool,
    can_replace_contents: bool,
    can_edit_effect: bool,
    effect_label: String,
    depth: usize,
    parent_id: Option<LayerId>,
    index_in_parent: usize,
}

fn collect_rows_top_to_bottom(
    layers: &[Layer],
    parent_id: Option<LayerId>,
    depth: usize,
    out: &mut Vec<FlatLayerRow>,
) {
    for (idx, layer) in layers.iter().enumerate().rev() {
        let (kind_icon, is_group, expanded, child_count) = match &layer.kind {
            LayerKind::Group(g) => (
                if g.expanded {
                    UiIcon::FolderOpen
                } else {
                    UiIcon::Folder
                },
                true,
                g.expanded,
                g.children.len(),
            ),
            LayerKind::Raster(_) => (UiIcon::LayerRaster, false, false, 0),
            LayerKind::Vector(_) => (UiIcon::LayerVector, false, false, 0),
            LayerKind::Text(_) => (UiIcon::LayerText, false, false, 0),
            LayerKind::Adjustment(_) => (UiIcon::LayerAdjustment, false, false, 0),
            LayerKind::Filter(_) => (UiIcon::LayerFilter, false, false, 0),
            LayerKind::SmartObject(_) => (UiIcon::LayerSmartObject, false, false, 0),
        };
        let effect_label = match &layer.kind {
            LayerKind::Adjustment(op) => Some(format!("{} Adjustment", op.label())),
            LayerKind::Filter(op) => Some(format!("{} Filter", op.label())),
            _ => None,
        };
        out.push(FlatLayerRow {
            id: layer.id,
            name: layer.name.clone(),
            visible: layer.visible,
            kind_icon,
            is_group,
            expanded,
            child_count,
            clipping_mask: layer.clipping_mask,
            has_styles: layer.styles != LayerStyles::default(),
            has_mask: layer.mask.is_some(),
            mask_enabled: layer.mask_enabled,
            can_rasterize: layer.is_vector() || layer.is_text() || layer.is_smart_object(),
            can_convert_to_smart: layer.is_raster() || layer.is_vector() || layer.is_text(),
            can_replace_contents: layer.is_smart_object() && idx > 0,
            can_edit_effect: effect_label.is_some(),
            effect_label: effect_label.unwrap_or_default(),
            depth,
            parent_id,
            index_in_parent: idx,
        });
        if let LayerKind::Group(g) = &layer.kind
            && g.expanded
        {
            collect_rows_top_to_bottom(&g.children, Some(layer.id), depth + 1, out);
        }
    }
}

#[derive(Clone, Copy)]
enum DropAction {
    IntoGroup {
        group_id: LayerId,
        index: usize,
    },
    Reorder {
        parent_id: Option<LayerId>,
        index: usize,
    },
}

enum ContextCmd {
    OpenBlending(LayerId),
    Duplicate(LayerId),
    Delete(LayerId),
    ToggleClipping(LayerId),
    Rasterize(LayerId),
    ConvertToSmartObject(LayerId),
    ReplaceSmartContents(LayerId),
    MergeDown(LayerId),
    MergeVisible,
    AddMask(LayerId, bool),
    InvertMask(LayerId),
    ToggleMaskEnabled(LayerId),
    DeleteMask(LayerId),
    StartRename(LayerId, String),
}

// The dock is data-in/action-out; the document, viewport, thumbnails, and session context are
// distinct inputs, so bundling them would only add a wrapper with no behaviour.
#[allow(clippy::too_many_arguments)]
pub fn show_right_dock(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    viewport: &mut ViewportState,
    thumbs: &ThumbnailCache,
    state: &mut RightDockState,
    recent_colors: &mut Vec<ColorRgba8>,
    has_style_clipboard: bool,
    tab_id: u64,
) -> RightDockAction {
    if state.mode == RightDockMode::CutBear {
        return match show_cutbear_panel(ui, doc, tab_id, &mut state.cutbear) {
            CutBearAction::None => RightDockAction::None,
            CutBearAction::Send { port, profile, job } => {
                RightDockAction::StartCut { port, profile, job }
            }
            CutBearAction::Cancel => RightDockAction::CancelCut,
            CutBearAction::CancelBatch => RightDockAction::CancelCutBatch,
            CutBearAction::SelectArea => RightDockAction::SelectCutArea,
            CutBearAction::SelectArtwork => RightDockAction::SelectCutArtwork,
            CutBearAction::ClearSelection => RightDockAction::ClearCutSelection,
            CutBearAction::OpenInCutBear => RightDockAction::OpenInCutBear,
            CutBearAction::ShowEssentials => {
                state.mode = RightDockMode::Essentials;
                RightDockAction::None
            }
        };
    }

    let mut action = RightDockAction::None;

    // 1. Top Pane: Color | Swatches (always visible like CS6)
    cs6_tab_bar(
        ui,
        &mut state.top_tab,
        &[
            (TopDockTab::Color, "Color"),
            (TopDockTab::Swatches, "Swatches"),
        ],
    );
    ui.add_space(4.0);
    match state.top_tab {
        TopDockTab::Color => show_color_tab(ui, doc, &mut state.color_state, recent_colors),
        TopDockTab::Swatches => show_swatches_tab(ui, doc, &mut state.color_state, recent_colors),
    }

    ui.add_space(6.0);
    ui.separator();

    // 2. Middle Pane: Adjustments | Styles
    cs6_tab_bar(
        ui,
        &mut state.mid_tab,
        &[
            (MidDockTab::Adjustments, "Adjustments"),
            (MidDockTab::Mask, "Mask"),
            (MidDockTab::Styles, "Styles"),
        ],
    );
    ui.add_space(4.0);
    match state.mid_tab {
        MidDockTab::Adjustments => {
            if let Some(op) = show_adjustments_grid(ui) {
                action = RightDockAction::OpenAdjustment(op);
            }
        }
        MidDockTab::Mask => show_mask_panel(ui, doc),
        MidDockTab::Styles => show_style_presets_grid(ui, doc),
    }

    ui.add_space(6.0);
    ui.separator();

    // 3. Bottom Pane (expands to fill remaining height): Layers | History | Navigator
    cs6_tab_bar(
        ui,
        &mut state.bot_tab,
        &[
            (BotDockTab::Layers, "Layers"),
            (BotDockTab::History, "History"),
            (BotDockTab::Navigator, "Navigator"),
            (BotDockTab::Channels, "Channels"),
            (BotDockTab::Paths, "Paths"),
        ],
    );
    ui.add_space(4.0);

    match state.bot_tab {
        BotDockTab::Layers => {
            let layer_action =
                show_layers_pane(ui, doc, thumbs, &mut state.layers_ui, has_style_clipboard);
            if !matches!(layer_action, RightDockAction::None) {
                action = layer_action;
            }
        }
        BotDockTab::History => {
            let (states, memory) = show_history_pane(ui, doc, viewport);
            if let Some(states) = states {
                action = RightDockAction::HistoryStatesChanged(states);
            } else if let Some(megabytes) = memory {
                action = RightDockAction::HistoryMemoryChanged(megabytes);
            }
        }
        BotDockTab::Navigator => show_navigator_pane(ui, doc, viewport, thumbs),
        BotDockTab::Channels => show_channels_pane(ui, doc, &mut state.channels_ui),
        BotDockTab::Paths => show_paths_pane(ui, doc, &mut state.paths_ui),
    }

    action
}

/// Mask tab: status, a live preview, and the mask operations that keep history transactional.
fn show_mask_panel(ui: &mut egui::Ui, doc: &mut CanvasDoc) {
    let Some(active) = doc.active_layer() else {
        return;
    };
    let id = active.id;
    let name = active.name.clone();
    let has_mask = active.mask.is_some();
    let enabled = active.mask_enabled;
    let painting = doc.paint_target == PaintTarget::LayerMask;

    ui.label(egui::RichText::new("Layer Mask").strong().color(CS6_TEXT));
    ui.label(egui::RichText::new(&name).small().color(CS6_TEXT_MUTED));
    ui.add_space(4.0);

    if !has_mask {
        ui.label(
            egui::RichText::new("This layer has no mask.")
                .small()
                .color(CS6_TEXT_MUTED),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button("Add Reveal All").clicked() {
                doc.add_layer_mask(id, true);
            }
            if ui.button("Add Hide All").clicked() {
                doc.add_layer_mask(id, false);
            }
        });
        return;
    }

    // Paint the mask itself (sampled at 48x30) instead of a generic icon.
    let pw = ui.available_width().clamp(80.0, 170.0);
    let ph = 92.0;
    let (rect, _) = ui.allocate_exact_size(vec2(pw, ph), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 1.0, Color32::from_rgb(28, 28, 28));
    if let Some(mask) = doc.layer(id).and_then(|l| l.mask.as_ref()) {
        let cols = 48usize;
        let rows = 30usize;
        let cw = rect.width() / cols as f32;
        let ch = rect.height() / rows as f32;
        for row in 0..rows {
            let y = ((row as f32 + 0.5) * doc.height as f32 / rows as f32) as i32;
            for col in 0..cols {
                let x = ((col as f32 + 0.5) * doc.width as f32 / cols as f32) as i32;
                let v = mask.sample(x, y);
                if v == 0 {
                    continue;
                }
                let cell = Rect::from_min_size(
                    pos2(rect.min.x + col as f32 * cw, rect.min.y + row as f32 * ch),
                    vec2(cw + 0.5, ch + 0.5),
                );
                painter.rect_filled(cell, 0.0, Color32::from_gray(v));
            }
        }
    }
    painter.rect_stroke(
        rect,
        1.0,
        Stroke::new(1.0, CS6_BORDER),
        egui::StrokeKind::Inside,
    );
    if !enabled {
        painter.line_segment(
            [rect.min, rect.max],
            Stroke::new(1.5, Color32::from_rgb(220, 70, 70)),
        );
        painter.line_segment(
            [pos2(rect.max.x, rect.min.y), pos2(rect.min.x, rect.max.y)],
            Stroke::new(1.5, Color32::from_rgb(220, 70, 70)),
        );
    }

    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(painting, "Paint Mask")
            .on_hover_text("Brush strokes now paint the mask")
            .clicked()
        {
            doc.select_layer(id, PaintTarget::LayerMask);
        }
        if ui.button("Invert").clicked() {
            doc.invert_layer_mask(id);
        }
        if ui
            .button(if enabled { "Disable" } else { "Enable" })
            .clicked()
        {
            doc.toggle_layer_mask_enabled(id);
        }
        if ui.button("Delete").clicked() {
            doc.delete_layer_mask(id);
        }
    });
}

fn show_adjustments_grid(ui: &mut egui::Ui) -> Option<AdjustmentOp> {
    let mut triggered = None;

    // Adjustment icons stay available on every layer kind: the dialog's "Layer" button can
    // always create a new live adjustment layer, even when there is no raster target.

    let items: [(UiIcon, &str, AdjustmentOp); 15] = [
        (
            UiIcon::AdjBrightness,
            "Brightness / Contrast",
            AdjustmentOp::BrightnessContrast {
                brightness: 0.0,
                contrast: 0.0,
            },
        ),
        (
            UiIcon::AdjLevels,
            "Levels (Ctrl+L)",
            AdjustmentOp::Levels {
                in_black: 0.0,
                in_white: 1.0,
                gamma: 1.0,
                out_black: 0.0,
                out_white: 1.0,
            },
        ),
        (
            UiIcon::AdjCurves,
            "Curves (Ctrl+M)",
            AdjustmentOp::Curves {
                points: vec![[0.0, 0.0], [1.0, 1.0]],
            },
        ),
        (
            UiIcon::AdjExposure,
            "Exposure",
            AdjustmentOp::Exposure {
                exposure: 0.0,
                offset: 0.0,
                gamma: 1.0,
            },
        ),
        (
            UiIcon::AdjVibrance,
            "Vibrance",
            AdjustmentOp::Vibrance {
                vibrance: 0.0,
                saturation: 0.0,
            },
        ),
        (
            UiIcon::AdjHueSat,
            "Hue / Saturation (Ctrl+U)",
            AdjustmentOp::HueSaturation {
                hue_deg: 0.0,
                saturation: 0.0,
                lightness: 0.0,
            },
        ),
        (
            UiIcon::AdjColorBal,
            "Color Balance",
            AdjustmentOp::ColorBalance {
                cyan_red: 0.0,
                magenta_green: 0.0,
                yellow_blue: 0.0,
            },
        ),
        (
            UiIcon::AdjBlackWhite,
            "Black & White",
            AdjustmentOp::BlackAndWhite {
                r: 0.30,
                g: 0.59,
                b: 0.11,
            },
        ),
        (UiIcon::AdjInvert, "Invert (Ctrl+I)", AdjustmentOp::Invert),
        (
            UiIcon::AdjPosterize,
            "Posterize",
            AdjustmentOp::Posterize { levels: 6 },
        ),
        (
            UiIcon::AdjThreshold,
            "Threshold",
            AdjustmentOp::Threshold { level: 128 },
        ),
        (
            UiIcon::AdjColorBal,
            "Photo Filter",
            AdjustmentOp::PhotoFilter {
                color: [236, 138, 0],
                density: 0.25,
                preserve_luminosity: true,
            },
        ),
        (
            UiIcon::AdjLevels,
            "Gradient Map",
            AdjustmentOp::GradientMap {
                shadow: [16, 24, 64],
                mid: [128, 128, 128],
                highlight: [255, 240, 200],
                mid_pos: 0.5,
            },
        ),
        (
            UiIcon::AdjExposure,
            "Shadows / Highlights",
            AdjustmentOp::ShadowsHighlights {
                shadows: 0.0,
                highlights: 0.0,
                tonal_width: 0.5,
            },
        ),
        (
            UiIcon::AdjHueSat,
            "Channel Mixer",
            AdjustmentOp::ChannelMixer {
                rr: 1.0,
                rg: 0.0,
                rb: 0.0,
                gr: 0.0,
                gg: 1.0,
                gb: 0.0,
                br: 0.0,
                bg: 0.0,
                bb: 1.0,
                monochrome: false,
            },
        ),
    ];

    egui::Grid::new("cs6_adj_grid")
        .spacing([3.0, 3.0])
        .show(ui, |ui| {
            for (idx, (icon, tip, op)) in items.into_iter().enumerate() {
                if icon_button(ui, icon, vec2(30.0, 26.0), false, tip).clicked() {
                    triggered = Some(op);
                }
                if idx == 5 {
                    ui.end_row();
                }
            }
        });
    triggered
}

fn show_style_presets_grid(ui: &mut egui::Ui, doc: &mut CanvasDoc) {
    let can_style = doc.active_layer().is_some_and(|l| !l.is_group());
    let aid = doc.active_layer_id;

    let presets: [(&str, Color32, LayerStyles); 8] = [
        (
            "Drop Shadow",
            Color32::from_rgb(52, 52, 52),
            LayerStyles {
                drop_shadow: DropShadowStyle {
                    enabled: true,
                    ..DropShadowStyle::default()
                },
                ..LayerStyles::default()
            },
        ),
        (
            "Warm Glow",
            Color32::from_rgb(160, 140, 75),
            LayerStyles {
                outer_glow: OuterGlowStyle {
                    enabled: true,
                    ..OuterGlowStyle::default()
                },
                ..LayerStyles::default()
            },
        ),
        (
            "Neon Cyan",
            Color32::from_rgb(35, 175, 210),
            LayerStyles {
                outer_glow: OuterGlowStyle {
                    enabled: true,
                    color: [0, 225, 255, 255],
                    size: 12.0,
                    ..OuterGlowStyle::default()
                },
                ..LayerStyles::default()
            },
        ),
        (
            "White Outline",
            Color32::from_rgb(230, 230, 230),
            LayerStyles {
                stroke: StrokeStyle {
                    enabled: true,
                    color: [255, 255, 255, 255],
                    size: 3.0,
                    ..StrokeStyle::default()
                },
                ..LayerStyles::default()
            },
        ),
        (
            "Black Outline",
            Color32::from_rgb(24, 24, 24),
            LayerStyles {
                stroke: StrokeStyle {
                    enabled: true,
                    color: [0, 0, 0, 255],
                    size: 3.0,
                    ..StrokeStyle::default()
                },
                ..LayerStyles::default()
            },
        ),
        (
            "Bevel 3D",
            Color32::from_rgb(120, 132, 148),
            LayerStyles {
                bevel_emboss: BevelEmbossStyle {
                    enabled: true,
                    ..BevelEmbossStyle::default()
                },
                ..LayerStyles::default()
            },
        ),
        (
            "Crimson Tint",
            Color32::from_rgb(185, 45, 55),
            LayerStyles {
                color_overlay: ColorOverlayStyle {
                    enabled: true,
                    color: [200, 35, 45, 255],
                    blend_mode: BlendMode::Color,
                    opacity: 0.75,
                },
                ..LayerStyles::default()
            },
        ),
        (
            "Clear Effects",
            Color32::from_rgb(65, 65, 65),
            LayerStyles::default(),
        ),
    ];

    egui::Grid::new("cs6_style_presets")
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            for (idx, (label, swatch_col, style)) in presets.into_iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(56.0, 26.0), Sense::click());
                ui.painter()
                    .rect_filled(r, CornerRadius::same(2), swatch_col);
                ui.painter().rect_stroke(
                    r,
                    CornerRadius::same(2),
                    Stroke::new(1.0, CS6_BORDER),
                    egui::StrokeKind::Inside,
                );
                if idx == 7 {
                    ui.painter().line_segment(
                        [r.min, r.max],
                        Stroke::new(1.2, Color32::from_rgb(210, 80, 80)),
                    );
                }
                if resp.on_hover_text(label).clicked() && can_style {
                    doc.set_layer_styles(aid, style);
                }
                if (idx + 1) % 4 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn show_history_pane(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    viewport: &ViewportState,
) -> (Option<usize>, Option<usize>) {
    // Jumping through history under an open session would replay it on a stale state.
    let locked = viewport.active_edit_session().is_some();
    let mut requested_states = None;
    let mut requested_memory = None;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(doc.history.can_undo() && !locked, egui::Button::new("Undo"))
            .clicked()
        {
            doc.undo();
        }
        if ui
            .add_enabled(doc.history.can_redo() && !locked, egui::Button::new("Redo"))
            .clicked()
        {
            doc.redo();
        }
        ui.separator();
        ui.label("States:");
        let mut depth = doc.history.max_entries() as u32;
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut depth)
                    .range(MIN_HISTORY_STATES as u32..=MAX_HISTORY_STATES as u32)
                    .speed(1.0),
            )
            .on_hover_text(format!(
                "Undo states kept for all documents ({MIN_HISTORY_STATES}-{MAX_HISTORY_STATES})"
            ))
            .changed()
        {
            let states = depth as usize;
            doc.history.set_max_entries(states);
            requested_states = Some(states);
        }
    });
    ui.horizontal(|ui| {
        let used_mb = doc.history.memory_bytes() as f64 / (1024.0 * 1024.0);
        ui.label("Memory:");
        ui.label(format!("{used_mb:.0} MB"));
        ui.separator();
        let mut budget_mb = (doc.history.max_bytes() / (1024 * 1024))
            .clamp(MIN_HISTORY_MEMORY_MB, MAX_HISTORY_MEMORY_MB) as u32;
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut budget_mb)
                    .range(MIN_HISTORY_MEMORY_MB as u32..=MAX_HISTORY_MEMORY_MB as u32)
                    .speed(8.0)
                    .suffix(" MB"),
            )
            .on_hover_text(
                "Undo memory kept for this document; oldest states are dropped to stay under it",
            )
            .changed()
        {
            requested_memory = Some(budget_mb as usize);
        }
    });
    ui.add_space(2.0);

    let current_idx = doc.history.current_index();
    let mut jump_target = None;
    egui::ScrollArea::vertical()
        .id_salt("history_list_scroll")
        .show(ui, |ui| {
            let init_selected = current_idx == 0;
            if !locked
                && ui
                    .selectable_label(init_selected, "Initial State")
                    .clicked()
            {
                jump_target = Some(0);
            }
            for (i, entry) in doc.history.entries().iter().enumerate() {
                let state_idx = i + 1;
                let is_current = state_idx == current_idx;
                let is_future = state_idx > current_idx;
                let color = if is_future {
                    CS6_TEXT_MUTED
                } else if is_current {
                    Color32::WHITE
                } else {
                    CS6_TEXT
                };
                if !locked
                    && ui
                        .selectable_label(
                            is_current,
                            egui::RichText::new(&entry.label).color(color),
                        )
                        .clicked()
                {
                    jump_target = Some(state_idx);
                }
            }
        });
    if let Some(target) = jump_target {
        doc.jump_to_history(target);
    }
    (requested_states, requested_memory)
}

fn draw_channel_thumb(ui: &mut egui::Ui, tw: u32, th: u32, rgba: &[u8], band: Option<usize>) {
    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 24.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 1.0, CS6_WELL_BG);
    let cw = rect.width() / tw.max(1) as f32;
    let ch = rect.height() / th.max(1) as f32;
    for y in 0..th {
        for x in 0..tw {
            let idx = (y as usize * tw as usize + x as usize) * 4;
            if idx + 3 >= rgba.len() {
                continue;
            }
            let color = if let Some(channel) = band {
                let v = rgba[idx + channel];
                Color32::from_gray(v)
            } else {
                Color32::from_rgba_unmultiplied(
                    rgba[idx],
                    rgba[idx + 1],
                    rgba[idx + 2],
                    rgba[idx + 3],
                )
            };
            painter.rect_filled(
                Rect::from_min_size(
                    pos2(rect.min.x + x as f32 * cw, rect.min.y + y as f32 * ch),
                    vec2(cw + 0.5, ch + 0.5),
                ),
                0.0,
                color,
            );
        }
    }
    painter.rect_stroke(
        rect,
        1.0,
        Stroke::new(1.0, CS6_BORDER),
        egui::StrokeKind::Inside,
    );
}

fn draw_alpha_thumb(ui: &mut egui::Ui, selection: &editor_core::SelectionMask) {
    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 24.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 1.0, Color32::from_rgb(18, 18, 18));
    let cols = 24usize;
    let rows = 16usize;
    let cw = rect.width() / cols as f32;
    let ch = rect.height() / rows as f32;
    let bounds = selection.bounds();
    let sw = bounds.w.max(1);
    let sh = bounds.h.max(1);
    for row in 0..rows {
        let y = bounds.y + ((row as f32 + 0.5) * sh as f32 / rows as f32) as i32;
        for col in 0..cols {
            let x = bounds.x + ((col as f32 + 0.5) * sw as f32 / cols as f32) as i32;
            let v = selection.sample(x, y);
            if v == 0 {
                continue;
            }
            painter.rect_filled(
                Rect::from_min_size(
                    pos2(rect.min.x + col as f32 * cw, rect.min.y + row as f32 * ch),
                    vec2(cw + 0.5, ch + 0.5),
                ),
                0.0,
                Color32::from_gray(v),
            );
        }
    }
    painter.rect_stroke(
        rect,
        1.0,
        Stroke::new(1.0, CS6_BORDER),
        egui::StrokeKind::Inside,
    );
}

fn show_channels_pane(ui: &mut egui::Ui, doc: &mut CanvasDoc, state: &mut ChannelsPanelState) {
    enum ChannelAction {
        Save,
        Load(String),
        Duplicate(String),
        Delete(String),
    }

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Channels").strong().color(CS6_TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.weak(format!("{} alpha", doc.saved_selections.len()));
        });
    });
    ui.label(
        egui::RichText::new("RGB channels and saved selections")
            .small()
            .color(CS6_TEXT_MUTED),
    );
    ui.add_space(2.0);

    let (tw, th, rgba) = doc.render_composite_thumbnail_rgba8(24, 16);
    ui.horizontal(|ui| {
        draw_channel_thumb(ui, tw, th, &rgba, None);
        ui.label("RGB");
    });
    for (band, label, color) in [
        (0usize, "Red", Color32::from_rgb(235, 105, 105)),
        (1usize, "Green", Color32::from_rgb(120, 215, 130)),
        (2usize, "Blue", Color32::from_rgb(120, 165, 240)),
    ] {
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            draw_channel_thumb(ui, tw, th, &rgba, Some(band));
            ui.label(egui::RichText::new(label).color(color));
        });
    }

    ui.add_space(4.0);
    ui.separator();
    let quick_mask = doc.quick_mask_active;
    let mut toggle_quick_mask = false;
    ui.horizontal(|ui| {
        draw_alpha_thumb(ui, &doc.selection);
        if ui
            .selectable_label(quick_mask, "Quick Mask (Q)")
            .on_hover_text("Paint selection coverage on the canvas; red marks the unselected area")
            .clicked()
        {
            toggle_quick_mask = true;
        }
    });
    if quick_mask {
        ui.label(
            egui::RichText::new("Brush adds, Eraser subtracts. Press Q to exit.")
                .small()
                .color(CS6_GUIDE_CYAN),
        );
    }
    if toggle_quick_mask {
        doc.toggle_quick_mask();
    }

    ui.add_space(2.0);
    if doc.saved_selections.is_empty() {
        ui.label(
            egui::RichText::new("No alpha channels yet. Save a selection to create one.")
                .small()
                .color(CS6_TEXT_MUTED),
        );
    }

    let mut action = None;
    let alpha_names: Vec<(String, SavedSelection)> = doc
        .saved_selections
        .iter()
        .map(|s| (s.name.clone(), s.clone()))
        .collect();
    for (name, saved) in &alpha_names {
        let selected = state.selected_alpha.as_deref() == Some(name.as_str());
        let clicked = ui
            .horizontal(|ui| {
                draw_alpha_thumb(ui, &saved.selection);
                ui.selectable_label(selected, name).clicked()
            })
            .inner;
        if clicked {
            state.selected_alpha = Some(name.clone());
            action = Some(ChannelAction::Load(name.clone()));
        }
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let has_selection = !doc.selection.is_empty();
        ui.add(
            egui::TextEdit::singleline(&mut state.channel_name)
                .hint_text("Alpha name")
                .desired_width(92.0),
        );
        if ui
            .add_enabled(has_selection, egui::Button::new("Save"))
            .on_hover_text("Save the current selection as an alpha channel")
            .clicked()
        {
            action = Some(ChannelAction::Save);
        }
    });
    let selected = state.selected_alpha.clone();
    let selected_exists = selected
        .as_ref()
        .is_some_and(|name| doc.saved_selections.iter().any(|s| &s.name == name));
    ui.horizontal(|ui| {
        if ui
            .add_enabled(selected_exists, egui::Button::new("Load"))
            .on_hover_text("Load the selected alpha channel as the active selection")
            .clicked()
            && let Some(name) = &selected
        {
            action = Some(ChannelAction::Load(name.clone()));
        }
        if ui
            .add_enabled(selected_exists, egui::Button::new("Duplicate"))
            .clicked()
            && let Some(name) = &selected
        {
            action = Some(ChannelAction::Duplicate(name.clone()));
        }
        if ui
            .add_enabled(selected_exists, egui::Button::new("Delete"))
            .clicked()
            && let Some(name) = &selected
        {
            action = Some(ChannelAction::Delete(name.clone()));
        }
    });

    match action {
        Some(ChannelAction::Save) => {
            if let Some(name) = doc.save_selection_channel(&state.channel_name) {
                state.selected_alpha = Some(name);
                state.channel_name.clear();
            }
        }
        Some(ChannelAction::Load(name)) => {
            doc.load_selection(&name);
        }
        Some(ChannelAction::Duplicate(name)) => {
            if let Some(copy) = doc.duplicate_saved_selection(&name) {
                state.selected_alpha = Some(copy);
            }
        }
        Some(ChannelAction::Delete(name)) => {
            doc.delete_saved_selection(&name);
            state.selected_alpha = None;
        }
        None => {}
    }
}

fn draw_path_thumb(ui: &mut egui::Ui, doc: &CanvasDoc, path: &SavedPath) {
    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 24.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 1.0, Color32::from_rgb(28, 28, 28));
    let scale =
        (rect.width() / doc.width.max(1) as f32).min(rect.height() / doc.height.max(1) as f32);
    let ox = rect.center().x - doc.width as f32 * scale * 0.5;
    let oy = rect.center().y - doc.height as f32 * scale * 0.5;
    let map = |p: [f32; 2]| {
        let p = path.transform.transform_point(p);
        pos2(ox + p[0] * scale, oy + p[1] * scale)
    };
    let stroke = Stroke::new(1.2, Color32::from_rgb(190, 220, 245));
    for sub in &path.path.subpaths {
        for win in sub.points.windows(2) {
            painter.line_segment([map(win[0].pos), map(win[1].pos)], stroke);
        }
        if sub.closed && sub.points.len() > 1 {
            painter.line_segment(
                [map(sub.points.last().unwrap().pos), map(sub.points[0].pos)],
                stroke,
            );
        }
        for p in &sub.points {
            painter.rect_filled(
                Rect::from_center_size(map(p.pos), vec2(2.0, 2.0)),
                0.0,
                CS6_TEXT,
            );
        }
    }
    painter.rect_stroke(
        rect,
        1.0,
        Stroke::new(1.0, CS6_BORDER),
        egui::StrokeKind::Inside,
    );
}

fn show_paths_pane(ui: &mut egui::Ui, doc: &mut CanvasDoc, state: &mut PathsPanelState) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Paths").strong().color(CS6_TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.weak(format!("{} saved", doc.saved_paths.len()));
        });
    });
    ui.label(
        egui::RichText::new("Work path and reusable vector paths")
            .small()
            .color(CS6_TEXT_MUTED),
    );
    ui.add_space(2.0);

    if let Some(work) = doc.work_path.clone() {
        ui.horizontal(|ui| {
            draw_path_thumb(ui, doc, &work);
            ui.label(egui::RichText::new("Work Path").color(CS6_TEXT));
        });
    } else {
        ui.label(
            egui::RichText::new("No work path. Draw with the Pen tool or create one below.")
                .small()
                .color(CS6_TEXT_MUTED),
        );
    }

    let can_from_vector = doc
        .active_layer()
        .and_then(|l| l.as_vector())
        .is_some_and(|v| matches!(&v.content, VectorContent::Path { .. }));
    let active_id = doc.active_layer_id;
    let has_work = doc.work_path.is_some();
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(can_from_vector, egui::Button::new("From Active Vector"))
            .on_hover_text("Use the active vector layer's Bezier path as the work path")
            .clicked()
        {
            doc.set_work_path_from_vector_layer(active_id);
        }
        if ui
            .add_enabled(has_work, egui::Button::new("Make Selection"))
            .clicked()
        {
            doc.work_path_to_selection();
        }
        if ui
            .add_enabled(has_work, egui::Button::new("Delete Work Path"))
            .clicked()
        {
            doc.clear_work_path();
        }
    });
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.path_name)
                .hint_text("Path name")
                .desired_width(120.0),
        );
        if ui
            .add_enabled(has_work, egui::Button::new("Save Work Path"))
            .clicked()
            && let Some(name) = doc.save_work_path_as(&state.path_name)
        {
            state.selected_path = Some(name);
            state.path_name.clear();
        }
    });

    ui.add_space(3.0);
    ui.separator();
    if doc.saved_paths.is_empty() {
        ui.label(
            egui::RichText::new("No saved paths yet.")
                .small()
                .color(CS6_TEXT_MUTED),
        );
    }
    let paths = doc.saved_paths.clone();
    for path in &paths {
        let selected = state.selected_path.as_deref() == Some(path.name.as_str());
        let clicked = ui
            .horizontal(|ui| {
                draw_path_thumb(ui, doc, path);
                ui.selectable_label(selected, &path.name).clicked()
            })
            .inner;
        if clicked {
            state.selected_path = Some(path.name.clone());
        }
    }

    let selected = state.selected_path.clone();
    let selected_exists = selected
        .as_ref()
        .is_some_and(|name| doc.saved_paths.iter().any(|p| &p.name == name));
    ui.horizontal(|ui| {
        if ui
            .add_enabled(selected_exists, egui::Button::new("Load Selection"))
            .clicked()
            && let Some(name) = &selected
        {
            doc.saved_path_to_selection(name);
        }
        if ui
            .add_enabled(selected_exists, egui::Button::new("Duplicate"))
            .clicked()
            && let Some(name) = &selected
            && let Some(copy) = doc.duplicate_saved_path(name)
        {
            state.selected_path = Some(copy);
        }
        if ui
            .add_enabled(selected_exists, egui::Button::new("Delete"))
            .clicked()
            && let Some(name) = &selected
        {
            doc.delete_saved_path(name);
            state.selected_path = None;
        }
    });
}

fn show_navigator_pane(
    ui: &mut egui::Ui,
    doc: &CanvasDoc,
    viewport: &mut ViewportState,
    thumbs: &ThumbnailCache,
) {
    if let Some(nav_tex) = &thumbs.nav_thumb {
        let tex_sz = nav_tex.size_vec2();
        let avail_w = ui.available_width().max(60.0);
        let scale = (avail_w / tex_sz.x).min(120.0 / tex_sz.y);
        let draw_sz = tex_sz * scale;
        let (rect, resp) = ui.allocate_exact_size(draw_sz, Sense::click_and_drag());
        ui.painter().rect_filled(rect, 0.0, CS6_WELL_BG);
        ui.painter().image(
            nav_tex.id(),
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );

        let view_doc = viewport.doc_view_rect();
        if view_doc.width() > 0.0 {
            let sx = rect.width() / doc.width.max(1) as f32;
            let sy = rect.height() / doc.height.max(1) as f32;
            let vr = Rect::from_min_max(
                pos2(
                    (rect.min.x + view_doc.min.x * sx).clamp(rect.min.x, rect.max.x),
                    (rect.min.y + view_doc.min.y * sy).clamp(rect.min.y, rect.max.y),
                ),
                pos2(
                    (rect.min.x + view_doc.max.x * sx).clamp(rect.min.x, rect.max.x),
                    (rect.min.y + view_doc.max.y * sy).clamp(rect.min.y, rect.max.y),
                ),
            );
            ui.painter().rect_stroke(
                vr,
                0.0,
                Stroke::new(1.5, Color32::from_rgb(235, 65, 65)),
                egui::StrokeKind::Inside,
            );
        }

        if (resp.clicked() || resp.dragged())
            && let Some(p) = resp.interact_pointer_pos()
        {
            let u = ((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
            let v = ((p.y - rect.min.y) / rect.height()).clamp(0.0, 1.0);
            viewport.center_doc = vec2(u * doc.width as f32, v * doc.height as f32);
        }
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(format!("{:.0}%", viewport.zoom * 100.0));
        let mut zoom_pct = viewport.zoom * 100.0;
        if ui
            .add(
                egui::Slider::new(&mut zoom_pct, 5.0..=1600.0)
                    .logarithmic(true)
                    .fixed_decimals(0)
                    .suffix("%"),
            )
            .changed()
        {
            viewport.zoom = (zoom_pct / 100.0).clamp(0.05, 64.0);
        }
    });
    ui.horizontal(|ui| {
        if ui.small_button("Fit").clicked() {
            viewport.fit_to_last_rect(doc);
        }
        if ui.small_button("100%").clicked() {
            viewport.set_zoom_100(doc);
        }
        if let Some(p) = viewport.last_cursor_doc {
            ui.weak(format!("X:{:.0} Y:{:.0}", p.x, p.y));
        }
    });
}

fn show_layers_pane(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    thumbs: &ThumbnailCache,
    layers_ui: &mut LayersPanelState,
    has_style_clipboard: bool,
) -> RightDockAction {
    let mut open_blending = None;
    let mut copy_style = None;
    let mut paste_style = None;
    let mut clear_style = None;
    let mut edit_effect = None;
    let active_id = doc.active_layer_id;
    let (
        mut opacity,
        mut fill_opacity,
        blend_mode,
        lock_alpha,
        is_group,
        is_pass_through,
        active_has_mask,
        active_mask_enabled,
    ) = match doc.active_layer() {
        Some(l) => (
            l.opacity,
            l.fill_opacity,
            l.blend_mode,
            l.lock_alpha,
            l.is_group(),
            l.as_group().is_some_and(|g| g.pass_through),
            l.mask.is_some(),
            l.mask_enabled,
        ),
        None => (
            1.0,
            1.0,
            BlendMode::Normal,
            false,
            false,
            false,
            false,
            true,
        ),
    };

    // Row 1: Blend Mode + Opacity
    let current_blend_label = if is_group && is_pass_through {
        "Pass Through"
    } else {
        blend_mode.display_name()
    };

    let mut set_pass_through = false;
    let mut chosen_blend: Option<BlendMode> = None;

    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("layer_blend_mode")
            .width(102.0)
            .selected_text(current_blend_label)
            .show_ui(ui, |ui| {
                if is_group {
                    if ui
                        .selectable_label(is_pass_through, "Pass Through")
                        .clicked()
                    {
                        set_pass_through = true;
                    }
                    ui.separator();
                }
                for (i, &mode) in BlendMode::ALL.iter().enumerate() {
                    if matches!(i, 2 | 7 | 12 | 19 | 23) {
                        ui.separator();
                    }
                    let selected = !(is_group && is_pass_through) && blend_mode == mode;
                    if ui.selectable_label(selected, mode.display_name()).clicked() {
                        chosen_blend = Some(mode);
                    }
                }
            });

        ui.label("Opacity:");
        let mut op_pct = opacity * 100.0;
        let op_resp = ui.add(
            egui::Slider::new(&mut op_pct, 0.0..=100.0)
                .fixed_decimals(0)
                .suffix("%"),
        );
        if op_resp.drag_started() {
            layers_ui.opacity_drag_start = Some((active_id, opacity));
        }
        if op_resp.changed() {
            let new_op = (op_pct / 100.0).clamp(0.0, 1.0);
            if layers_ui.opacity_drag_start.is_none() {
                layers_ui.opacity_drag_start = Some((active_id, opacity));
            }
            opacity = new_op;
            if let Some(l) = doc.layer_mut(active_id) {
                l.opacity = new_op;
            }
            doc.dirty.mark_full();
        }
        if (op_resp.drag_stopped() || (!op_resp.dragged() && op_resp.changed()))
            && let Some((start_id, start_op)) = layers_ui.opacity_drag_start.take()
            && start_id == active_id
        {
            doc.set_layer_opacity_commit(active_id, start_op, opacity);
        }
    });

    if set_pass_through {
        doc.set_group_pass_through(active_id, true);
    } else if let Some(mode) = chosen_blend {
        doc.set_layer_blend_mode(active_id, mode);
    }

    // Row 2: Lock Alpha + Fill Opacity
    ui.horizontal(|ui| {
        if !is_group
            && icon_button(
                ui,
                UiIcon::LockAlpha,
                vec2(24.0, 22.0),
                lock_alpha,
                "Lock Transparent Pixels",
            )
            .clicked()
        {
            doc.toggle_selected_layers_lock_alpha();
        }

        ui.label("Fill:");
        let mut fill_pct = fill_opacity * 100.0;
        let fill_resp = ui.add(
            egui::Slider::new(&mut fill_pct, 0.0..=100.0)
                .fixed_decimals(0)
                .suffix("%"),
        );
        if fill_resp.drag_started() {
            layers_ui.fill_drag_start = Some((active_id, fill_opacity));
        }
        if fill_resp.changed() {
            let new_fill = (fill_pct / 100.0).clamp(0.0, 1.0);
            if layers_ui.fill_drag_start.is_none() {
                layers_ui.fill_drag_start = Some((active_id, fill_opacity));
            }
            fill_opacity = new_fill;
            if let Some(l) = doc.layer_mut(active_id) {
                l.fill_opacity = new_fill;
            }
            doc.dirty.mark_full();
        }
        if (fill_resp.drag_stopped() || (!fill_resp.dragged() && fill_resp.changed()))
            && let Some((start_id, start_fill)) = layers_ui.fill_drag_start.take()
            && start_id == active_id
        {
            doc.set_layer_fill_opacity_commit(active_id, start_fill, fill_opacity);
        }
    });

    if doc.solo_mask_layer.is_some() {
        ui.label(
            egui::RichText::new("[Alt+Click Mask: Solo View]")
                .small()
                .color(CS6_GUIDE_CYAN),
        );
    } else if active_has_mask && doc.paint_target == PaintTarget::LayerMask {
        ui.label(
            egui::RichText::new("Target: Mask (Shift=Toggle, Alt=Solo)")
                .small()
                .color(CS6_GUIDE_CYAN),
        );
    }

    // Reserve 30px at bottom for the pinned CS6 layer action strip.
    let list_max_h = (ui.available_height() - 30.0).max(90.0);

    let mut rows = Vec::new();
    collect_rows_top_to_bottom(&doc.layers, None, 0, &mut rows);

    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    let pointer_released = ui.input(|i| i.pointer.any_released());
    let shift_held = ui.input(|i| i.modifiers.shift);
    let alt_held = ui.input(|i| i.modifiers.alt);
    let cmd_held = ui.input(|i| i.modifiers.command);

    let mut toggle_vis: Option<LayerId> = None;
    let mut toggle_expand: Option<LayerId> = None;
    let mut select_req: Option<(LayerId, PaintTarget, LayerSelectionMode)> = None;
    let mut toggle_mask_en: Option<LayerId> = None;
    let mut toggle_solo_m: Option<LayerId> = None;
    let mut rename_commit: Option<(LayerId, String)> = None;
    let mut pending_drop: Option<(LayerId, DropAction)> = None;
    let mut context_cmd: Option<ContextCmd> = None;
    let mut align_req: Option<LayerAlign> = None;
    let mut distribute_req: Option<LayerDistribute> = None;

    egui::ScrollArea::vertical()
        .id_salt("layers_tree_scroll")
        .max_height(list_max_h)
        .show(ui, |ui| {
            for row in &rows {
                let is_active = row.id == doc.active_layer_id;
                let is_selected = doc.is_layer_selected(row.id);
                let row_fill = if is_active {
                    CS6_ACCENT
                } else if is_selected {
                    // A softer shade than the active row keeps the whole selection visible.
                    Color32::from_rgb(50, 66, 82)
                } else {
                    CS6_SURFACE_ALT
                };

                let frame_resp = egui::Frame::NONE
                    .fill(row_fill)
                    .stroke(Stroke::new(1.0, CS6_BORDER))
                    .inner_margin(egui::Margin::symmetric(4, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if row.depth > 0 {
                                ui.add_space(row.depth as f32 * 14.0);
                            }

                            let (eye_r, eye_resp) =
                                ui.allocate_exact_size(vec2(17.0, 24.0), Sense::click());
                            let icon_box = Rect::from_center_size(eye_r.center(), vec2(16.0, 16.0));
                            draw_ui_icon(
                                ui.painter(),
                                icon_box,
                                if row.visible {
                                    UiIcon::EyeOpen
                                } else {
                                    UiIcon::EyeClosed
                                },
                                if row.visible {
                                    CS6_TEXT
                                } else {
                                    CS6_TEXT_MUTED
                                },
                            );
                            if eye_resp.on_hover_text("Toggle Visibility").clicked() {
                                toggle_vis = Some(row.id);
                            }

                            if row.clipping_mask {
                                let (clip_r, _) =
                                    ui.allocate_exact_size(vec2(12.0, 24.0), Sense::hover());
                                draw_ui_icon(
                                    ui.painter(),
                                    Rect::from_center_size(clip_r.center(), vec2(12.0, 12.0)),
                                    UiIcon::ClippingMask,
                                    CS6_GUIDE_CYAN,
                                );
                            }

                            if row.is_group {
                                let arrow = if row.expanded { "▾" } else { "▸" };
                                if ui.small_button(arrow).clicked() {
                                    toggle_expand = Some(row.id);
                                }
                            }

                            let content_active =
                                is_active && doc.paint_target == PaintTarget::LayerContent;
                            let thumb_sz = if row.is_group {
                                vec2(22.0, 20.0)
                            } else {
                                vec2(36.0, 26.0)
                            };
                            let (thumb_r, thumb_resp) =
                                ui.allocate_exact_size(thumb_sz, Sense::click());
                            ui.painter().rect_filled(thumb_r, 1.0, CS6_WELL_BG);
                            if let Some(tex) = thumbs.layer_thumbs.get(&row.id) {
                                ui.painter().image(
                                    tex.id(),
                                    thumb_r.shrink(1.0),
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else {
                                draw_ui_icon(
                                    ui.painter(),
                                    Rect::from_center_size(thumb_r.center(), vec2(16.0, 16.0)),
                                    row.kind_icon,
                                    CS6_TEXT,
                                );
                            }
                            ui.painter().rect_stroke(
                                thumb_r,
                                1.0,
                                Stroke::new(
                                    1.2,
                                    if content_active {
                                        Color32::WHITE
                                    } else {
                                        CS6_BORDER
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );
                            if thumb_resp.on_hover_text("Select Layer Content").clicked() {
                                let mode = if shift_held {
                                    LayerSelectionMode::Extend
                                } else if cmd_held {
                                    LayerSelectionMode::Toggle
                                } else {
                                    LayerSelectionMode::Replace
                                };
                                select_req = Some((row.id, PaintTarget::LayerContent, mode));
                            }

                            let is_renaming = layers_ui
                                .renaming_layer
                                .as_ref()
                                .is_some_and(|(rid, _)| *rid == row.id);
                            if is_renaming {
                                if let Some((_, buf)) = layers_ui.renaming_layer.as_mut() {
                                    let te =
                                        ui.add(egui::TextEdit::singleline(buf).desired_width(86.0));
                                    let enter = te.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if enter || te.lost_focus() {
                                        rename_commit = Some((row.id, buf.clone()));
                                    }
                                }
                            } else {
                                // Long layer names must never widen the dock.
                                let name_resp = ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&row.name).color(CS6_TEXT),
                                    )
                                    .sense(Sense::click_and_drag())
                                    .truncate(),
                                );
                                if name_resp.double_clicked() {
                                    if row.can_edit_effect {
                                        edit_effect = Some(row.id);
                                    } else {
                                        context_cmd = Some(ContextCmd::OpenBlending(row.id));
                                    }
                                } else if name_resp.clicked() {
                                    let mode = if shift_held {
                                        LayerSelectionMode::Extend
                                    } else if cmd_held {
                                        LayerSelectionMode::Toggle
                                    } else {
                                        LayerSelectionMode::Replace
                                    };
                                    select_req = Some((row.id, PaintTarget::LayerContent, mode));
                                }
                                if name_resp.drag_started() {
                                    layers_ui.dragging_layer = Some(row.id);
                                }
                            }

                            if row.has_styles {
                                let fx_btn = egui::Button::new(
                                    egui::RichText::new("fx")
                                        .small()
                                        .italics()
                                        .color(Color32::from_rgb(240, 210, 120)),
                                )
                                .small();
                                if ui
                                    .add(fx_btn)
                                    .on_hover_text("Edit Layer Styles (Blending Options)")
                                    .clicked()
                                {
                                    context_cmd = Some(ContextCmd::OpenBlending(row.id));
                                }
                            }

                            if row.has_mask {
                                let mask_active =
                                    is_active && doc.paint_target == PaintTarget::LayerMask;
                                let mask_solo = doc.solo_mask_layer == Some(row.id);
                                let (mr, mresp) =
                                    ui.allocate_exact_size(vec2(22.0, 24.0), Sense::click());
                                ui.painter()
                                    .rect_filled(mr, 1.0, Color32::from_rgb(235, 235, 235));
                                ui.painter().circle_filled(
                                    mr.center(),
                                    5.0,
                                    Color32::from_rgb(30, 30, 30),
                                );
                                if !row.mask_enabled {
                                    let x_s = Stroke::new(1.5, Color32::from_rgb(235, 60, 60));
                                    ui.painter().line_segment([mr.min, mr.max], x_s);
                                    ui.painter().line_segment(
                                        [pos2(mr.max.x, mr.min.y), pos2(mr.min.x, mr.max.y)],
                                        x_s,
                                    );
                                }
                                ui.painter().rect_stroke(
                                    mr,
                                    1.0,
                                    Stroke::new(
                                        1.4,
                                        if mask_solo || mask_active {
                                            CS6_GUIDE_CYAN
                                        } else {
                                            CS6_BORDER
                                        },
                                    ),
                                    egui::StrokeKind::Outside,
                                );
                                if mresp
                                    .on_hover_text(
                                        "Click: Paint Mask • Shift+Click: Toggle • Alt+Click: Solo",
                                    )
                                    .clicked()
                                {
                                    if alt_held {
                                        toggle_solo_m = Some(row.id);
                                    } else if shift_held {
                                        toggle_mask_en = Some(row.id);
                                    } else {
                                        select_req = Some((
                                            row.id,
                                            PaintTarget::LayerMask,
                                            LayerSelectionMode::Replace,
                                        ));
                                    }
                                }
                            }
                        });
                    });

                frame_resp.response.context_menu(|ui| {
                    if row.can_edit_effect
                        && ui.button(format!("Edit {}...", row.effect_label)).clicked()
                    {
                        edit_effect = Some(row.id);
                        ui.close();
                    }
                    if !row.is_group && ui.button("Blending Options...").clicked() {
                        context_cmd = Some(ContextCmd::OpenBlending(row.id));
                        ui.close();
                    }
                    if !row.is_group {
                        if ui.button("Copy Layer Style").clicked() {
                            copy_style = Some(row.id);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                has_style_clipboard,
                                egui::Button::new("Paste Layer Style"),
                            )
                            .clicked()
                        {
                            paste_style = Some(row.id);
                            ui.close();
                        }
                        if ui
                            .add_enabled(row.has_styles, egui::Button::new("Clear Layer Style"))
                            .clicked()
                        {
                            clear_style = Some(row.id);
                            ui.close();
                        }
                    }
                    if ui.button("Duplicate Layer (Ctrl+J)").clicked() {
                        context_cmd = Some(ContextCmd::Duplicate(row.id));
                        ui.close();
                    }
                    if ui.button("Rename Layer").clicked() {
                        context_cmd = Some(ContextCmd::StartRename(row.id, row.name.clone()));
                        ui.close();
                    }
                    if doc.background_layer_id() == Some(row.id) {
                        let label = if doc.background_locked {
                            "Unlock Background"
                        } else {
                            "Lock Background"
                        };
                        if ui.button(label).clicked() {
                            doc.set_background_locked(!doc.background_locked);
                            ui.close();
                        }
                    }
                    ui.separator();
                    let clip_label = if row.clipping_mask {
                        "Release Clipping Mask (Ctrl+Alt+G)"
                    } else {
                        "Create Clipping Mask (Ctrl+Alt+G)"
                    };
                    if ui.button(clip_label).clicked() {
                        context_cmd = Some(ContextCmd::ToggleClipping(row.id));
                        ui.close();
                    }
                    if row.can_convert_to_smart && ui.button("Convert to Smart Object").clicked() {
                        context_cmd = Some(ContextCmd::ConvertToSmartObject(row.id));
                        ui.close();
                    }
                    if row.can_replace_contents
                        && ui.button("Replace Contents with Layer Below").clicked()
                    {
                        context_cmd = Some(ContextCmd::ReplaceSmartContents(row.id));
                        ui.close();
                    }
                    if row.can_rasterize && ui.button("Rasterize Layer").clicked() {
                        context_cmd = Some(ContextCmd::Rasterize(row.id));
                        ui.close();
                    }
                    if row.index_in_parent > 0 && ui.button("Merge Down (Ctrl+E)").clicked() {
                        context_cmd = Some(ContextCmd::MergeDown(row.id));
                        ui.close();
                    }
                    if ui.button("Merge Visible (Ctrl+Shift+E)").clicked() {
                        context_cmd = Some(ContextCmd::MergeVisible);
                        ui.close();
                    }
                    ui.separator();
                    if !row.has_mask {
                        if ui.button("Add Reveal-All Mask").clicked() {
                            context_cmd = Some(ContextCmd::AddMask(row.id, true));
                            ui.close();
                        }
                        if ui.button("Add Hide-All Mask").clicked() {
                            context_cmd = Some(ContextCmd::AddMask(row.id, false));
                            ui.close();
                        }
                    } else {
                        if ui.button("Invert Mask").clicked() {
                            context_cmd = Some(ContextCmd::InvertMask(row.id));
                            ui.close();
                        }
                        let m_lbl = if row.mask_enabled {
                            "Disable Layer Mask"
                        } else {
                            "Enable Layer Mask"
                        };
                        if ui.button(m_lbl).clicked() {
                            context_cmd = Some(ContextCmd::ToggleMaskEnabled(row.id));
                            ui.close();
                        }
                        if ui.button("Delete Layer Mask").clicked() {
                            context_cmd = Some(ContextCmd::DeleteMask(row.id));
                            ui.close();
                        }
                    }
                    ui.separator();
                    let can_del = (row.parent_id.is_some() || doc.layers.len() > 1)
                        && !doc.is_background_locked(row.id);
                    if ui
                        .add_enabled(can_del, egui::Button::new("Delete Layer"))
                        .clicked()
                    {
                        context_cmd = Some(ContextCmd::Delete(row.id));
                        ui.close();
                    }
                    ui.separator();
                    ui.menu_button("Align Selection", |ui| {
                        for (label, align) in [
                            ("Left", LayerAlign::Left),
                            ("Center", LayerAlign::CenterHorizontal),
                            ("Right", LayerAlign::Right),
                            ("Top", LayerAlign::Top),
                            ("Middle", LayerAlign::MiddleVertical),
                            ("Bottom", LayerAlign::Bottom),
                        ] {
                            if ui.button(label).clicked() {
                                align_req = Some(align);
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button("Distribute Selection", |ui| {
                        if ui.button("Horizontally").clicked() {
                            distribute_req = Some(LayerDistribute::Horizontal);
                            ui.close();
                        }
                        if ui.button("Vertically").clicked() {
                            distribute_req = Some(LayerDistribute::Vertical);
                            ui.close();
                        }
                    });
                });

                let row_rect = frame_resp.response.rect;
                if let Some(drag_id) = layers_ui.dragging_layer
                    && drag_id != row.id
                    && let Some(pos) = pointer_pos
                    && row_rect.contains(pos)
                {
                    let h = row_rect.height().max(1.0);
                    let rel_y = (pos.y - row_rect.min.y) / h;
                    let drop = if row.is_group && (0.25..=0.75).contains(&rel_y) {
                        ui.painter().rect_stroke(
                            row_rect,
                            CornerRadius::same(2),
                            Stroke::new(2.0, CS6_GUIDE_CYAN),
                            egui::StrokeKind::Inside,
                        );
                        DropAction::IntoGroup {
                            group_id: row.id,
                            index: row.child_count,
                        }
                    } else if rel_y < 0.5 {
                        draw_drop_line(ui, row_rect.min, row_rect.max.x, row_rect.min.y);
                        DropAction::Reorder {
                            parent_id: row.parent_id,
                            index: row.index_in_parent + 1,
                        }
                    } else {
                        draw_drop_line(ui, row_rect.min, row_rect.max.x, row_rect.max.y);
                        DropAction::Reorder {
                            parent_id: row.parent_id,
                            index: row.index_in_parent,
                        }
                    };
                    if pointer_released {
                        pending_drop = Some((drag_id, drop));
                    }
                }
            }
        });

    if pointer_released {
        if let Some((drag_id, drop)) = pending_drop {
            match drop {
                DropAction::IntoGroup { group_id, index } => {
                    doc.move_selected_layers(drag_id, Some(group_id), index);
                }
                DropAction::Reorder { parent_id, index } => {
                    doc.move_selected_layers(drag_id, parent_id, index);
                }
            }
        }
        layers_ui.dragging_layer = None;
    }

    if let Some((rid, new_name)) = rename_commit {
        doc.rename_layer(rid, new_name);
        layers_ui.renaming_layer = None;
    }
    if let Some(id) = toggle_vis {
        if doc.is_layer_selected(id) && doc.selected_layer_ids().len() > 1 {
            doc.toggle_selected_layers_visible();
        } else {
            doc.toggle_layer_visible(id);
        }
        doc.sync_active_frame_visibility();
    }
    if let Some(id) = toggle_expand
        && let Some(l) = doc.layer_mut(id)
        && let Some(g) = l.as_group_mut()
    {
        g.expanded = !g.expanded;
    }
    if let Some((id, target, mode)) = select_req {
        let anchor = layers_ui.selection_anchor.unwrap_or(doc.active_layer_id);
        doc.select_layer_with(id, target, mode, anchor);
        if mode != LayerSelectionMode::Extend {
            layers_ui.selection_anchor = Some(id);
        }
    }
    if let Some(id) = toggle_mask_en {
        doc.toggle_layer_mask_enabled(id);
    }
    if let Some(id) = toggle_solo_m {
        doc.toggle_solo_mask(id);
    }

    if let Some(cmd) = context_cmd {
        match cmd {
            ContextCmd::OpenBlending(id) => {
                doc.select_layer(id, PaintTarget::LayerContent);
                open_blending = Some(id);
            }
            ContextCmd::Duplicate(id) => {
                if doc.is_layer_selected(id) && doc.selected_layer_ids().len() > 1 {
                    doc.duplicate_selected_layers();
                } else {
                    doc.duplicate_layer(id);
                }
            }
            ContextCmd::Delete(id) => {
                if doc.is_layer_selected(id) && doc.selected_layer_ids().len() > 1 {
                    doc.delete_selected_layers();
                } else if !doc.is_background_locked(id) {
                    doc.delete_layer(id);
                }
            }
            ContextCmd::ToggleClipping(id) => {
                doc.toggle_clipping_mask(id);
            }
            ContextCmd::Rasterize(id) => {
                doc.rasterize_layer(id);
            }
            ContextCmd::ConvertToSmartObject(id) => {
                doc.convert_to_smart_object(id);
            }
            ContextCmd::ReplaceSmartContents(id) => {
                doc.replace_smart_object_from_layer_below(id);
            }
            ContextCmd::MergeDown(id) => {
                doc.merge_down(id);
            }
            ContextCmd::MergeVisible => {
                doc.merge_visible();
            }
            ContextCmd::AddMask(id, reveal) => {
                doc.add_layer_mask(id, reveal);
            }
            ContextCmd::InvertMask(id) => {
                doc.invert_layer_mask(id);
            }
            ContextCmd::ToggleMaskEnabled(id) => {
                doc.toggle_layer_mask_enabled(id);
            }
            ContextCmd::DeleteMask(id) => {
                doc.delete_layer_mask(id);
            }
            ContextCmd::StartRename(id, name) => {
                layers_ui.renaming_layer = Some((id, name));
            }
        }
    }

    // Bottom CS6 Layers Icon Action Strip
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if !is_group
            && icon_button(
                ui,
                UiIcon::Fx,
                vec2(23.0, 21.0),
                false,
                "Blending Options (Layer Styles)",
            )
            .clicked()
        {
            open_blending = Some(active_id);
        }

        if !active_has_mask {
            if icon_button(
                ui,
                UiIcon::AddMask,
                vec2(23.0, 21.0),
                false,
                "Add Layer Mask (Click: Reveal All)",
            )
            .clicked()
            {
                doc.add_layer_mask(active_id, true);
            }
        } else if icon_button(
            ui,
            UiIcon::AddMask,
            vec2(23.0, 21.0),
            active_mask_enabled,
            "Toggle Mask Enabled",
        )
        .clicked()
        {
            doc.toggle_layer_mask_enabled(active_id);
        }

        if icon_button(
            ui,
            UiIcon::AddGroup,
            vec2(23.0, 21.0),
            false,
            "Create New Group",
        )
        .clicked()
        {
            let n = doc.layers.len() + 1;
            doc.add_group_layer(format!("Group {n}"));
        }
        if icon_button(
            ui,
            UiIcon::AddLayer,
            vec2(23.0, 21.0),
            false,
            "Create New Layer",
        )
        .clicked()
        {
            let n = doc.layers.len() + 1;
            doc.add_raster_layer(format!("Layer {n}"));
        }
        if icon_button(
            ui,
            UiIcon::Duplicate,
            vec2(23.0, 21.0),
            false,
            "Duplicate Layer (Ctrl+J)",
        )
        .clicked()
        {
            doc.duplicate_selected_layers();
        }
        if icon_button(
            ui,
            UiIcon::ArrowUp,
            vec2(21.0, 21.0),
            false,
            "Move Layer Up",
        )
        .clicked()
        {
            doc.move_layer_up(active_id);
        }
        if icon_button(
            ui,
            UiIcon::ArrowDown,
            vec2(21.0, 21.0),
            false,
            "Move Layer Down",
        )
        .clicked()
        {
            doc.move_layer_down(active_id);
        }
        let can_delete = doc.selected_layer_ids().iter().any(|id| {
            doc.find_parent_and_index(*id)
                .is_some_and(|(p, _)| p.is_some() || doc.layers.len() > 1)
                && !doc.is_background_locked(*id)
        });
        if can_delete
            && icon_button(ui, UiIcon::Trash, vec2(23.0, 21.0), false, "Delete Layer").clicked()
        {
            doc.delete_selected_layers();
        }
    });

    if let Some(align) = align_req {
        RightDockAction::AlignSelected(align)
    } else if let Some(axis) = distribute_req {
        RightDockAction::DistributeSelected(axis)
    } else if let Some(id) = edit_effect {
        doc.select_layer(id, PaintTarget::LayerContent);
        RightDockAction::EditEffect(id)
    } else if let Some(id) = open_blending {
        RightDockAction::OpenBlendingOptions(id)
    } else if let Some(id) = copy_style {
        RightDockAction::CopyLayerStyle(id)
    } else if let Some(id) = paste_style {
        RightDockAction::PasteLayerStyle(id)
    } else if let Some(id) = clear_style {
        RightDockAction::ClearLayerStyle(id)
    } else {
        RightDockAction::None
    }
}

fn draw_drop_line(ui: &egui::Ui, left: Pos2, right_x: f32, y: f32) {
    let rect = Rect::from_min_max(pos2(left.x, y - 1.0), pos2(right_x, y + 1.0));
    ui.painter().rect_filled(rect, 0.0, CS6_GUIDE_CYAN);
    ui.painter()
        .circle_filled(pos2(left.x + 3.0, y), 3.0, CS6_GUIDE_CYAN);
}
