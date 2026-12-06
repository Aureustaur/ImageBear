//! Top menu bar (File, Edit, Image, Layer, Select, Filter, View, Help).

use std::path::PathBuf;

use editor_core::{AdjustmentOp, CanvasDoc, FilterOp, LayerStyles};

use crate::panels::dialogs::StyleTab;
use crate::recent_files::display_name;
use crate::shortcuts::{ShortcutAction, ShortcutSettings};
use crate::theme::ThemeBrightness;
use crate::viewport::{RulerUnit, TransformQuickOp, ViewportState};

#[derive(Clone, Debug, PartialEq)]
pub enum MenuAction {
    None,
    ShowNewDocDialog,
    OpenImage,
    OpenRecent(usize),
    SetReopenLastSession(bool),
    PlaceSvg,
    DuplicateDocument,
    CycleScreenMode,
    RepeatLastFilter,
    Cut,
    Copy,
    Paste,
    PasteInto,
    PasteOutside,
    Save,
    SaveAs,
    SavePsdAs,
    ShowSaveForWeb,
    ShowExportDialog,
    StartActionRecording,
    StopActionRecording,
    ExportPng,
    ExportPdf,
    ExportSvg,
    StartFreeTransform,
    RepeatTransform,
    SetBackgroundLock(bool),
    QuickTransform(TransformQuickOp),
    ShowFillDialog,
    ShowStrokeDialog,
    ShowImageSize,
    ShowCanvasSize,
    OpenAdjustment(AdjustmentOp),
    OpenFilter(FilterOp),
    RotateCanvas90CW,
    RotateCanvas90CCW,
    RotateCanvas180,
    FlipCanvasH,
    FlipCanvasV,
    GroupLayers,
    UngroupLayers,
    BringToFront,
    SendToBack,
    ShowBorderDialog,
    ShowSmoothDialog,
    ShowTransformSelectionDialog,
    ShowColorRangeDialog,
    ShowRefineEdgeDialog,
    ShowSaveSelectionDialog,
    ShowLoadSelectionDialog,
    GrowSelection,
    SimilarSelection,
    OpenLayerStyle(StyleTab),
    CopyLayerStyle,
    PasteLayerStyle,
    ClearLayerStyle,
    ShowFeatherDialog,
    ShowExpandDialog,
    AutoTone,
    AutoContrast,
    TrimTransparent,
    StampVisible,
    FlattenImage,
    SetTheme(ThemeBrightness),
    SetUiScale(f32),
    ShowPreferences,
    ShowSystemInfo,
    CheckForUpdates,
    ShowAboutDialog,
    Quit,
}

// A menu bar is data-in/action-out: grouping its flags into a struct for the lints would only add
// a wrapper with no behaviour.
#[allow(clippy::too_many_arguments)]
pub fn show_menu_bar(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    viewport: &mut ViewportState,
    right_dock_open: &mut bool,
    timeline_open: &mut bool,
    brightness: ThemeBrightness,
    last_filter: Option<FilterOp>,
    ui_scale: f32,
    recent_files: &[PathBuf],
    reopen_last_session: bool,
    shortcuts: &ShortcutSettings,
    has_style_clipboard: bool,
    action_recording: Option<usize>,
) -> MenuAction {
    let mut action = MenuAction::None;
    let keys = |action: ShortcutAction| shortcuts.binding(action).to_string();
    ui.style_mut().visuals.button_frame = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.spacing_mut().button_padding = egui::vec2(9.0, 5.0);
        ui.spacing_mut().interact_size.y = 24.0;
        // The 256px raster app icon turns to mush at menu-bar size, so the mark is drawn as a
        // vector paw here and the PNG stays reserved for the window icon and start page.
        let (logo_rect, logo_resp) =
            ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
        crate::icons::draw_paw_logo(ui.painter(), logo_rect, crate::theme::THEME_LOGO_PAW);
        logo_resp.on_hover_text("ImageBear");
        ui.add_space(6.0);

        ui.menu_button("File", |ui| {
            if ui
                .button(format!("New... ({})", keys(ShortcutAction::NewDocument)))
                .clicked()
            {
                action = MenuAction::ShowNewDocDialog;
                ui.close();
            }
            if ui
                .button(format!(
                    "Open Image / PSD / RPSD / SVG... ({})",
                    keys(ShortcutAction::OpenImage)
                ))
                .clicked()
            {
                action = MenuAction::OpenImage;
                ui.close();
            }
            ui.menu_button("Open Recent", |ui| {
                if recent_files.is_empty() {
                    ui.add_enabled(false, egui::Button::new("No Recent Files"));
                } else {
                    for (index, path) in recent_files.iter().enumerate() {
                        if ui
                            .button(display_name(path))
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            action = MenuAction::OpenRecent(index);
                            ui.close();
                        }
                    }
                }
            });
            let mut reopen = reopen_last_session;
            if ui
                .checkbox(&mut reopen, "Reopen Last Session on Startup")
                .changed()
            {
                action = MenuAction::SetReopenLastSession(reopen);
                ui.close();
            }
            if ui.button("Place SVG as Vector Layer...").clicked() {
                action = MenuAction::PlaceSvg;
                ui.close();
            }
            ui.separator();
            if ui
                .button(format!("Save ({})", keys(ShortcutAction::Save)))
                .clicked()
            {
                action = MenuAction::Save;
                ui.close();
            }
            if ui
                .button(format!("Save As... ({})", keys(ShortcutAction::SaveAs)))
                .clicked()
            {
                action = MenuAction::SaveAs;
                ui.close();
            }
            if ui.button("Save Layered .PSD...").clicked() {
                action = MenuAction::SavePsdAs;
                ui.close();
            }
            if ui
                .button(format!(
                    "Save for Web... ({})",
                    keys(ShortcutAction::SaveForWeb)
                ))
                .clicked()
            {
                action = MenuAction::ShowSaveForWeb;
                ui.close();
            }
            if ui.button("Export As...").clicked() {
                action = MenuAction::ShowExportDialog;
                ui.close();
            }
            if ui.button("Quick Export PNG...").clicked() {
                action = MenuAction::ExportPng;
                ui.close();
            }
            if ui.button("Export PDF...").clicked() {
                action = MenuAction::ExportPdf;
                ui.close();
            }
            if ui.button("Export Vectors to SVG...").clicked() {
                action = MenuAction::ExportSvg;
                ui.close();
            }
            ui.separator();
            match action_recording {
                None => {
                    if ui.button("Start Recording Actions").clicked() {
                        action = MenuAction::StartActionRecording;
                        ui.close();
                    }
                }
                Some(steps) => {
                    ui.add_enabled(
                        false,
                        egui::Button::new(format!("Recording Actions ({steps} steps)")),
                    );
                    if ui.button("Stop Recording Actions and Save...").clicked() {
                        action = MenuAction::StopActionRecording;
                        ui.close();
                    }
                }
            }
            ui.separator();
            if ui.button("Quit").clicked() {
                action = MenuAction::Quit;
                ui.close();
            }
        });

        ui.menu_button("Edit", |ui| {
            // A live transform, crop or stroke owns the document; history can't move under it.
            let session_open = viewport.active_edit_session().is_some();
            let can_undo = doc.history.can_undo() && !session_open;
            if ui
                .add_enabled(
                    can_undo,
                    egui::Button::new(format!("Undo ({})", keys(ShortcutAction::Undo))),
                )
                .clicked()
            {
                doc.undo();
                ui.close();
            }
            let can_redo = doc.history.can_redo() && !session_open;
            if ui
                .add_enabled(
                    can_redo,
                    egui::Button::new(format!("Redo ({})", keys(ShortcutAction::Redo))),
                )
                .clicked()
            {
                doc.redo();
                ui.close();
            }
            ui.separator();
            let can_copy = doc.active_layer().is_some_and(|layer| {
                layer.is_raster() || layer.is_vector() || layer.is_text() || layer.is_smart_object()
            });
            let can_cut = can_copy
                && doc.active_layer().is_some_and(|layer| layer.is_raster())
                && !doc.selection.is_empty();
            if ui
                .add_enabled(
                    can_cut,
                    egui::Button::new(format!("Cut ({})", keys(ShortcutAction::Cut))),
                )
                .clicked()
            {
                action = MenuAction::Cut;
                ui.close();
            }
            if ui
                .add_enabled(
                    can_copy,
                    egui::Button::new(format!("Copy ({})", keys(ShortcutAction::Copy))),
                )
                .clicked()
            {
                action = MenuAction::Copy;
                ui.close();
            }
            if ui
                .button(format!("Paste ({})", keys(ShortcutAction::Paste)))
                .clicked()
            {
                action = MenuAction::Paste;
                ui.close();
            }
            let has_selection = !doc.selection.is_empty();
            if ui
                .add_enabled(
                    has_selection,
                    egui::Button::new("Paste Into (Ctrl+Shift+V)"),
                )
                .clicked()
            {
                action = MenuAction::PasteInto;
                ui.close();
            }
            if ui
                .add_enabled(
                    has_selection,
                    egui::Button::new("Paste Outside (Ctrl+Alt+V)"),
                )
                .clicked()
            {
                action = MenuAction::PasteOutside;
                ui.close();
            }
            ui.separator();
            if ui.button("Fill... (Shift+Backspace)").clicked() {
                action = MenuAction::ShowFillDialog;
                ui.close();
            }
            if ui.button("Stroke...").clicked() {
                action = MenuAction::ShowStrokeDialog;
                ui.close();
            }
            ui.separator();
            if ui
                .button(format!(
                    "Free Transform ({})",
                    keys(ShortcutAction::FreeTransform)
                ))
                .clicked()
            {
                action = MenuAction::StartFreeTransform;
                ui.close();
            }
            ui.menu_button("Transform", |ui| {
                if ui.button("Rotate 180°").clicked() {
                    action = MenuAction::QuickTransform(TransformQuickOp::Rotate180);
                    ui.close();
                }
                if ui.button("Rotate 90° CW").clicked() {
                    action = MenuAction::QuickTransform(TransformQuickOp::Rotate90CW);
                    ui.close();
                }
                if ui.button("Rotate 90° CCW").clicked() {
                    action = MenuAction::QuickTransform(TransformQuickOp::Rotate90CCW);
                    ui.close();
                }
                ui.separator();
                if ui.button("Flip Horizontal").clicked() {
                    action = MenuAction::QuickTransform(TransformQuickOp::FlipH);
                    ui.close();
                }
                if ui.button("Flip Vertical").clicked() {
                    action = MenuAction::QuickTransform(TransformQuickOp::FlipV);
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(!session_open, egui::Button::new("Again (Ctrl+Shift+T)"))
                    .clicked()
                {
                    action = MenuAction::RepeatTransform;
                    ui.close();
                }
            });
            ui.separator();
            if ui
                .button(format!(
                    "Preferences... ({})",
                    keys(ShortcutAction::Preferences)
                ))
                .clicked()
            {
                action = MenuAction::ShowPreferences;
                ui.close();
            }
        });

        ui.menu_button("Image", |ui| {
            if ui.button("Image Size... (Ctrl+Alt+I)").clicked() {
                action = MenuAction::ShowImageSize;
                ui.close();
            }
            if ui.button("Canvas Size... (Ctrl+Alt+C)").clicked() {
                action = MenuAction::ShowCanvasSize;
                ui.close();
            }
            if ui.button("Duplicate...").clicked() {
                action = MenuAction::DuplicateDocument;
                ui.close();
            }
            ui.menu_button("Image Rotation", |ui| {
                if ui.button("Rotate 90° CW").clicked() {
                    action = MenuAction::RotateCanvas90CW;
                    ui.close();
                }
                if ui.button("Rotate 90° CCW").clicked() {
                    action = MenuAction::RotateCanvas90CCW;
                    ui.close();
                }
                if ui.button("Rotate 180°").clicked() {
                    action = MenuAction::RotateCanvas180;
                    ui.close();
                }
                ui.separator();
                if ui.button("Flip Canvas Horizontal").clicked() {
                    action = MenuAction::FlipCanvasH;
                    ui.close();
                }
                if ui.button("Flip Canvas Vertical").clicked() {
                    action = MenuAction::FlipCanvasV;
                    ui.close();
                }
            });
            if ui.button("Trim Transparent Pixels").clicked() {
                action = MenuAction::TrimTransparent;
                ui.close();
            }
            ui.separator();
            let is_raster = doc.active_layer().is_some_and(|l| l.as_raster().is_some());
            if ui
                .add_enabled(is_raster, egui::Button::new("Auto Tone (Ctrl+Shift+L)"))
                .clicked()
            {
                action = MenuAction::AutoTone;
                ui.close();
            }
            if ui
                .add_enabled(
                    is_raster,
                    egui::Button::new("Auto Contrast (Ctrl+Alt+Shift+L)"),
                )
                .clicked()
            {
                action = MenuAction::AutoContrast;
                ui.close();
            }
            ui.menu_button("Adjustments", |ui| {
                if !is_raster {
                    ui.weak("(Requires active Raster layer)");
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Brightness / Contrast..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::BrightnessContrast {
                        brightness: 0.0,
                        contrast: 0.0,
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Levels... (Ctrl+L)"))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::Levels {
                        in_black: 0.0,
                        in_white: 1.0,
                        gamma: 1.0,
                        out_black: 0.0,
                        out_white: 1.0,
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Curves... (Ctrl+M)"))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::Curves {
                        points: vec![[0.0, 0.0], [1.0, 1.0]],
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Exposure..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::Exposure {
                        exposure: 0.0,
                        offset: 0.0,
                        gamma: 1.0,
                    });
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(is_raster, egui::Button::new("Hue / Saturation... (Ctrl+U)"))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::HueSaturation {
                        hue_deg: 0.0,
                        saturation: 0.0,
                        lightness: 0.0,
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Color Balance..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::ColorBalance {
                        cyan_red: 0.0,
                        magenta_green: 0.0,
                        yellow_blue: 0.0,
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Vibrance..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::Vibrance {
                        vibrance: 0.0,
                        saturation: 0.0,
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Black & White..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::BlackAndWhite {
                        r: 0.30,
                        g: 0.59,
                        b: 0.11,
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Photo Filter..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::PhotoFilter {
                        color: [236, 138, 0],
                        density: 0.25,
                        preserve_luminosity: true,
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Channel Mixer..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::ChannelMixer {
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
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Gradient Map..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::GradientMap {
                        shadow: [16, 24, 64],
                        mid: [128, 128, 128],
                        highlight: [255, 240, 200],
                        mid_pos: 0.5,
                    });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Shadows / Highlights..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::ShadowsHighlights {
                        shadows: 0.0,
                        highlights: 0.0,
                        tonal_width: 0.5,
                    });
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(is_raster, egui::Button::new("Invert (Ctrl+I)"))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::Invert);
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Desaturate (Ctrl+Shift+U)"))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::Desaturate);
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Threshold..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::Threshold { level: 128 });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Posterize..."))
                    .clicked()
                {
                    action = MenuAction::OpenAdjustment(AdjustmentOp::Posterize { levels: 6 });
                    ui.close();
                }
            });
        });

        ui.menu_button("Layer", |ui| {
            if ui
                .button(format!(
                    "New Raster Layer ({})",
                    keys(ShortcutAction::NewLayer)
                ))
                .clicked()
            {
                let n = doc.layers.len() + 1;
                doc.add_raster_layer(format!("Layer {n}"));
                ui.close();
            }
            if ui.button("New Group").clicked() {
                let n = doc.layers.len() + 1;
                doc.add_group_layer(format!("Group {n}"));
                ui.close();
            }
            if ui
                .button(format!("Group Layers ({})", keys(ShortcutAction::Group)))
                .clicked()
            {
                action = MenuAction::GroupLayers;
                ui.close();
            }
            let is_group = doc.active_layer().is_some_and(|l| l.is_group());
            if ui
                .add_enabled(
                    is_group,
                    egui::Button::new(format!(
                        "Ungroup Layers ({})",
                        keys(ShortcutAction::Ungroup)
                    )),
                )
                .clicked()
            {
                action = MenuAction::UngroupLayers;
                ui.close();
            }
            ui.menu_button("Arrange", |ui| {
                if ui.button("Bring to Front (Ctrl+Shift+])").clicked() {
                    action = MenuAction::BringToFront;
                    ui.close();
                }
                if ui.button("Bring Forward (Ctrl+])").clicked() {
                    doc.move_layer_up(doc.active_layer_id);
                    ui.close();
                }
                if ui.button("Send Backward (Ctrl+[)").clicked() {
                    doc.move_layer_down(doc.active_layer_id);
                    ui.close();
                }
                if ui.button("Send to Back (Ctrl+Shift+[)").clicked() {
                    action = MenuAction::SendToBack;
                    ui.close();
                }
            });
            if ui
                .button(format!(
                    "Layer Via Copy / Duplicate ({})",
                    keys(ShortcutAction::DuplicateLayer)
                ))
                .clicked()
            {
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
            ui.separator();
            let style_layer = doc.active_layer().is_some_and(|l| !l.is_group());
            let active_styles = doc.active_layer().map(|l| l.styles);
            let has_style = active_styles.is_some_and(|s| s != LayerStyles::default());
            let effect_enabled = |tab: StyleTab| {
                active_styles.is_some_and(|styles| match tab {
                    StyleTab::BlendIf => false,
                    StyleTab::BevelEmboss => styles.bevel_emboss.enabled,
                    StyleTab::Stroke => styles.stroke.enabled,
                    StyleTab::InnerShadow => styles.inner_shadow.enabled,
                    StyleTab::InnerGlow => styles.inner_glow.enabled,
                    StyleTab::ColorOverlay => styles.color_overlay.enabled,
                    StyleTab::GradientOverlay => styles.gradient_overlay.enabled,
                    StyleTab::OuterGlow => styles.outer_glow.enabled,
                    StyleTab::DropShadow => styles.drop_shadow.enabled,
                })
            };
            ui.menu_button("Layer Style", |ui| {
                if ui
                    .add_enabled(style_layer, egui::Button::new("Blending Options..."))
                    .clicked()
                {
                    action = MenuAction::OpenLayerStyle(StyleTab::BlendIf);
                    ui.close();
                }
                ui.separator();
                for tab in [
                    StyleTab::DropShadow,
                    StyleTab::InnerShadow,
                    StyleTab::OuterGlow,
                    StyleTab::InnerGlow,
                    StyleTab::BevelEmboss,
                    StyleTab::Stroke,
                    StyleTab::ColorOverlay,
                    StyleTab::GradientOverlay,
                ] {
                    let mark = if effect_enabled(tab) { "✓" } else { "  " };
                    if ui
                        .add_enabled(
                            style_layer,
                            egui::Button::new(format!("{mark} {}", tab.label())),
                        )
                        .clicked()
                    {
                        action = MenuAction::OpenLayerStyle(tab);
                        ui.close();
                    }
                }
                ui.separator();
                if ui
                    .add_enabled(style_layer, egui::Button::new("Copy Layer Style"))
                    .clicked()
                {
                    action = MenuAction::CopyLayerStyle;
                    ui.close();
                }
                if ui
                    .add_enabled(
                        style_layer && has_style_clipboard,
                        egui::Button::new("Paste Layer Style"),
                    )
                    .clicked()
                {
                    action = MenuAction::PasteLayerStyle;
                    ui.close();
                }
                if ui
                    .add_enabled(
                        style_layer && has_style,
                        egui::Button::new("Clear Layer Style"),
                    )
                    .clicked()
                {
                    action = MenuAction::ClearLayerStyle;
                    ui.close();
                }
            });
            let clip_lbl = if doc.active_layer().is_some_and(|l| l.clipping_mask) {
                "Release Clipping Mask (Ctrl+Alt+G)"
            } else {
                "Create Clipping Mask (Ctrl+Alt+G)"
            };
            if ui.button(clip_lbl).clicked() {
                doc.toggle_clipping_mask(doc.active_layer_id);
                ui.close();
            }
            ui.separator();
            if ui
                .button(format!("Merge Down ({})", keys(ShortcutAction::MergeDown)))
                .clicked()
            {
                doc.merge_down(doc.active_layer_id);
                ui.close();
            }
            if ui
                .button(format!(
                    "Merge Visible ({})",
                    keys(ShortcutAction::MergeVisible)
                ))
                .clicked()
            {
                doc.merge_visible();
                ui.close();
            }
            if ui
                .button("Stamp Visible to New Layer (Ctrl+Alt+Shift+E)")
                .clicked()
            {
                action = MenuAction::StampVisible;
                ui.close();
            }
            if ui.button("Flatten Image").clicked() {
                action = MenuAction::FlattenImage;
                ui.close();
            }
            ui.separator();
            let has_mask = doc.active_layer().is_some_and(|l| l.mask.is_some());
            if ui
                .add_enabled(!has_mask, egui::Button::new("Add Reveal-All Mask"))
                .clicked()
            {
                doc.add_layer_mask(doc.active_layer_id, true);
                ui.close();
            }
            if ui
                .add_enabled(!has_mask, egui::Button::new("Add Hide-All Mask"))
                .clicked()
            {
                doc.add_layer_mask(doc.active_layer_id, false);
                ui.close();
            }
            if ui
                .add_enabled(has_mask, egui::Button::new("Invert Mask"))
                .clicked()
            {
                doc.invert_layer_mask(doc.active_layer_id);
                ui.close();
            }
            if ui
                .add_enabled(has_mask, egui::Button::new("Delete Mask"))
                .clicked()
            {
                doc.delete_layer_mask(doc.active_layer_id);
                ui.close();
            }
            ui.separator();
            let can_convert = doc
                .active_layer()
                .is_some_and(|l| l.is_raster() || l.is_vector() || l.is_text());
            if ui
                .add_enabled(can_convert, egui::Button::new("Convert to Embedded Object"))
                .clicked()
            {
                doc.convert_to_smart_object(doc.active_layer_id);
                ui.close();
            }
            let can_replace = doc.active_layer().is_some_and(|l| l.is_smart_object())
                && doc
                    .find_parent_and_index(doc.active_layer_id)
                    .is_some_and(|(_, idx)| idx > 0);
            if ui
                .add_enabled(
                    can_replace,
                    egui::Button::new("Replace Contents with Layer Below"),
                )
                .clicked()
            {
                doc.replace_smart_object_from_layer_below(doc.active_layer_id);
                ui.close();
            }
            let can_rasterize = doc
                .active_layer()
                .is_some_and(|l| l.is_vector() || l.is_text() || l.is_smart_object());
            if ui
                .add_enabled(can_rasterize, egui::Button::new("Rasterize Layer"))
                .clicked()
            {
                doc.rasterize_layer(doc.active_layer_id);
                ui.close();
            }
            let is_vec = doc.active_layer().is_some_and(|l| l.is_vector());
            if ui
                .add_enabled(is_vec, egui::Button::new("Path to Selection"))
                .clicked()
            {
                doc.vector_layer_to_selection(doc.active_layer_id);
                ui.close();
            }
            ui.separator();
            if doc.background_layer_id().is_some() {
                let label = if doc.background_locked {
                    "Unlock Background"
                } else {
                    "Lock Background"
                };
                if ui.button(label).clicked() {
                    action = MenuAction::SetBackgroundLock(!doc.background_locked);
                    ui.close();
                }
                ui.separator();
            }
            let can_delete = doc
                .find_parent_and_index(doc.active_layer_id)
                .is_some_and(|(p, _)| p.is_some() || doc.layers.len() > 1)
                && !doc.is_background_locked(doc.active_layer_id);
            if ui
                .add_enabled(can_delete, egui::Button::new("Delete Layer"))
                .clicked()
            {
                doc.delete_layer(doc.active_layer_id);
                ui.close();
            }
        });

        ui.menu_button("Select", |ui| {
            if ui
                .button(format!("All ({})", keys(ShortcutAction::SelectAll)))
                .clicked()
            {
                doc.select_all();
                ui.close();
            }
            let has_sel = !doc.selection.is_empty();
            if ui
                .add_enabled(
                    has_sel,
                    egui::Button::new(format!("Deselect ({})", keys(ShortcutAction::Deselect))),
                )
                .clicked()
            {
                doc.deselect();
                ui.close();
            }
            if ui
                .selectable_label(doc.quick_mask_active, "Quick Mask (Q)")
                .clicked()
            {
                doc.toggle_quick_mask();
                ui.close();
            }
            if ui.button("Inverse (Ctrl+Shift+I)").clicked() {
                doc.invert_selection();
                ui.close();
            }
            ui.separator();
            if ui.button("Color Range...").clicked() {
                action = MenuAction::ShowColorRangeDialog;
                ui.close();
            }
            if ui
                .add_enabled(has_sel, egui::Button::new("Feather..."))
                .clicked()
            {
                action = MenuAction::ShowFeatherDialog;
                ui.close();
            }
            if ui
                .add_enabled(has_sel, egui::Button::new("Expand / Contract..."))
                .clicked()
            {
                action = MenuAction::ShowExpandDialog;
                ui.close();
            }
            ui.menu_button("Modify", |ui| {
                if ui
                    .add_enabled(has_sel, egui::Button::new("Border..."))
                    .clicked()
                {
                    action = MenuAction::ShowBorderDialog;
                    ui.close();
                }
                if ui
                    .add_enabled(has_sel, egui::Button::new("Smooth..."))
                    .clicked()
                {
                    action = MenuAction::ShowSmoothDialog;
                    ui.close();
                }
            });
            if ui
                .add_enabled(has_sel, egui::Button::new("Grow (Tolerance 32)"))
                .clicked()
            {
                action = MenuAction::GrowSelection;
                ui.close();
            }
            if ui
                .add_enabled(has_sel, egui::Button::new("Similar (Tolerance 32)"))
                .clicked()
            {
                action = MenuAction::SimilarSelection;
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(has_sel, egui::Button::new("Transform Selection..."))
                .clicked()
            {
                action = MenuAction::ShowTransformSelectionDialog;
                ui.close();
            }
            if ui
                .add_enabled(has_sel, egui::Button::new("Refine Selection..."))
                .clicked()
            {
                action = MenuAction::ShowRefineEdgeDialog;
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(has_sel, egui::Button::new("Save Selection..."))
                .clicked()
            {
                action = MenuAction::ShowSaveSelectionDialog;
                ui.close();
            }
            if ui
                .add_enabled(
                    !doc.saved_selections.is_empty(),
                    egui::Button::new("Load Selection..."),
                )
                .clicked()
            {
                action = MenuAction::ShowLoadSelectionDialog;
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(has_sel, egui::Button::new("Delete Selected Pixels (Del)"))
                .clicked()
            {
                doc.delete_selected_pixels();
                ui.close();
            }
        });

        ui.menu_button("Filter", |ui| {
            let is_raster = doc.active_layer().is_some_and(|l| l.as_raster().is_some());
            if !is_raster {
                ui.weak("(Requires active Raster layer)");
            }
            let repeat_label = last_filter.map_or_else(
                || "Repeat Last Filter".to_string(),
                |op| format!("Repeat {} (Ctrl+F)", op.label()),
            );
            if ui
                .add_enabled(
                    is_raster && last_filter.is_some(),
                    egui::Button::new(repeat_label),
                )
                .clicked()
            {
                action = MenuAction::RepeatLastFilter;
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(is_raster, egui::Button::new("Gaussian Blur..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::GaussianBlur { radius: 4.0 });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Box Blur..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::BoxBlur { radius: 4 });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Motion Blur..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::MotionBlur {
                    angle_deg: 0.0,
                    distance: 14.0,
                });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Radial Blur..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::RadialBlur {
                    amount: 0.35,
                    spin: false,
                });
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(is_raster, egui::Button::new("Unsharp Mask..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::UnsharpMask {
                    amount: 1.2,
                    radius: 2.0,
                    threshold: 4,
                });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("High Pass..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::HighPass { radius: 4.0 });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Sharpen..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::Sharpen { amount: 1.0 });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Sharpen Edges"))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::SharpenEdges);
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(is_raster, egui::Button::new("Add Noise..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::AddNoise {
                    amount: 0.12,
                    monochrome: true,
                    seed: 42,
                });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Median..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::Median { radius: 2 });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Reduce Noise..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::ReduceNoise { strength: 0.5 });
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(is_raster, egui::Button::new("Pixelate Mosaic..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::PixelateMosaic { cell_size: 8 });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Emboss..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::Emboss {
                    angle_deg: 135.0,
                    height: 2,
                    amount: 1.2,
                });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Find Edges"))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::FindEdges);
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Solarize..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::Solarize { threshold: 128 });
                ui.close();
            }
            if ui
                .add_enabled(is_raster, egui::Button::new("Vignette..."))
                .clicked()
            {
                action = MenuAction::OpenFilter(FilterOp::Vignette {
                    amount: -0.6,
                    midpoint: 0.35,
                });
                ui.close();
            }
            ui.separator();
            ui.menu_button("Distort", |ui| {
                if ui
                    .add_enabled(is_raster, egui::Button::new("Pinch..."))
                    .clicked()
                {
                    action = MenuAction::OpenFilter(FilterOp::Pinch { amount: 0.35 });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Twirl..."))
                    .clicked()
                {
                    action = MenuAction::OpenFilter(FilterOp::Twirl { angle_deg: 90.0 });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Spherize..."))
                    .clicked()
                {
                    action = MenuAction::OpenFilter(FilterOp::Spherize { amount: 0.4 });
                    ui.close();
                }
            });
            ui.menu_button("Render", |ui| {
                if ui
                    .add_enabled(is_raster, egui::Button::new("Clouds"))
                    .clicked()
                {
                    action = MenuAction::OpenFilter(FilterOp::Clouds { seed: 7 });
                    ui.close();
                }
                if ui
                    .add_enabled(is_raster, egui::Button::new("Difference Clouds"))
                    .clicked()
                {
                    action = MenuAction::OpenFilter(FilterOp::DifferenceClouds { seed: 7 });
                    ui.close();
                }
            });
        });

        ui.menu_button("View", |ui| {
            if ui.button("Zoom In (Ctrl++)").clicked() {
                viewport.step_zoom(1.25);
                ui.close();
            }
            if ui.button("Zoom Out (Ctrl+-)").clicked() {
                viewport.step_zoom(0.8);
                ui.close();
            }
            if ui
                .button(format!(
                    "Fit on Screen ({})",
                    keys(ShortcutAction::FitOnScreen)
                ))
                .clicked()
            {
                viewport.fit_to_last_rect(doc);
                ui.close();
            }
            if ui
                .button(format!(
                    "100% Actual Pixels ({})",
                    keys(ShortcutAction::Zoom100)
                ))
                .clicked()
            {
                viewport.set_zoom_100(doc);
                ui.close();
            }
            ui.separator();
            if ui
                .checkbox(&mut viewport.show_rulers, "Rulers (Ctrl+R)")
                .clicked()
            {
                ui.close();
            }
            if ui
                .checkbox(&mut viewport.show_guides, "Guides (Ctrl+;)")
                .clicked()
            {
                ui.close();
            }
            if ui.button("Clear Guides").clicked() {
                doc.clear_guides();
                ui.close();
            }
            if ui
                .checkbox(&mut viewport.show_grid, "Grid (Ctrl+')")
                .clicked()
            {
                ui.close();
            }
            ui.menu_button("Grid Size", |ui| {
                for size in [10.0_f32, 25.0, 50.0, 100.0, 200.0] {
                    if ui
                        .selectable_value(&mut viewport.grid_size, size, format!("{size:.0} px"))
                        .clicked()
                    {
                        ui.close();
                    }
                }
            });
            if ui
                .checkbox(&mut viewport.snap_to_grid, "Snap to Grid (Ctrl+Shift+;)")
                .clicked()
            {
                ui.close();
            }
            ui.menu_button("Ruler Units", |ui| {
                for unit in [RulerUnit::Pixels, RulerUnit::Inches, RulerUnit::Centimeters] {
                    if ui
                        .selectable_value(&mut viewport.ruler_unit, unit, unit.label())
                        .clicked()
                    {
                        ui.close();
                    }
                }
            });
            ui.separator();
            if ui
                .checkbox(&mut doc.linear_blending, "Linear Light Blending (32-bit)")
                .clicked()
            {
                doc.dirty.mark_full();
                ui.close();
            }
            ui.menu_button("Interface Theme", |ui| {
                for b in ThemeBrightness::ALL {
                    if ui.selectable_label(brightness == b, b.label()).clicked() {
                        action = MenuAction::SetTheme(b);
                        ui.close();
                    }
                }
            });
            if ui.button("Cycle Screen Mode (F)").clicked() {
                action = MenuAction::CycleScreenMode;
                ui.close();
            }
            ui.menu_button("Interface Scale", |ui| {
                for (label, scale) in [
                    ("90%", 0.9_f32),
                    ("100%", 1.0),
                    ("110%", 1.1),
                    ("125%", 1.25),
                    ("150%", 1.5),
                ] {
                    if ui
                        .selectable_label((ui_scale - scale).abs() < 0.001, label)
                        .clicked()
                    {
                        action = MenuAction::SetUiScale(scale);
                        ui.close();
                    }
                }
            });
            ui.checkbox(right_dock_open, "Right Panels (Essentials)");
            ui.checkbox(timeline_open, "Timeline (Frame Animation)");
        });

        ui.menu_button("Help", |ui| {
            if ui.button("System Info...").clicked() {
                action = MenuAction::ShowSystemInfo;
                ui.close();
            }
            ui.separator();
            if ui.button("Check for Updates...").clicked() {
                action = MenuAction::CheckForUpdates;
                ui.close();
            }
            ui.separator();
            if ui.button("About ImageBear").clicked() {
                action = MenuAction::ShowAboutDialog;
                ui.close();
            }
        });
    });

    action
}
