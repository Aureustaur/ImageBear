//! Reusable menu builders (Edit, Image, Layer, Select, Filter, and canvas View items).

use editor_core::{AdjustmentOp, CanvasDoc, FilterOp, LayerStyles};

use crate::panels::dialogs::StyleTab;
use crate::shortcuts::{ShortcutAction, ShortcutSettings};
use crate::viewport::{RulerUnit, TransformQuickOp, ViewportState};

#[derive(Clone, Debug, PartialEq)]
pub enum EditorMenuAction {
    None,
    Cut,
    Copy,
    Paste,
    PasteInto,
    PasteOutside,
    ShowFillDialog,
    ShowStrokeDialog,
    StartFreeTransform,
    RepeatTransform,
    QuickTransform(TransformQuickOp),
    ShowPreferences,
    ShowImageSize,
    ShowCanvasSize,
    DuplicateDocument,
    RotateCanvas90CW,
    RotateCanvas90CCW,
    RotateCanvas180,
    FlipCanvasH,
    FlipCanvasV,
    TrimTransparent,
    AutoTone,
    AutoContrast,
    OpenAdjustment(AdjustmentOp),
    GroupLayers,
    UngroupLayers,
    BringToFront,
    SendToBack,
    OpenLayerStyle(StyleTab),
    CopyLayerStyle,
    PasteLayerStyle,
    ClearLayerStyle,
    StampVisible,
    FlattenImage,
    SetBackgroundLock(bool),
    ShowColorRangeDialog,
    ShowFeatherDialog,
    ShowExpandDialog,
    ShowBorderDialog,
    ShowSmoothDialog,
    GrowSelection,
    SimilarSelection,
    ShowTransformSelectionDialog,
    ShowRefineEdgeDialog,
    ShowSaveSelectionDialog,
    ShowLoadSelectionDialog,
    RepeatLastFilter,
    OpenFilter(FilterOp),
}

pub fn show_edit_menu(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    viewport: &ViewportState,
    shortcuts: &ShortcutSettings,
    show_preferences: bool,
    action: &mut EditorMenuAction,
) {
    let keys = |act: ShortcutAction| shortcuts.binding(act).to_string();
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
        *action = EditorMenuAction::Cut;
        ui.close();
    }
    if ui
        .add_enabled(
            can_copy,
            egui::Button::new(format!("Copy ({})", keys(ShortcutAction::Copy))),
        )
        .clicked()
    {
        *action = EditorMenuAction::Copy;
        ui.close();
    }
    if ui
        .button(format!("Paste ({})", keys(ShortcutAction::Paste)))
        .clicked()
    {
        *action = EditorMenuAction::Paste;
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
        *action = EditorMenuAction::PasteInto;
        ui.close();
    }
    if ui
        .add_enabled(
            has_selection,
            egui::Button::new("Paste Outside (Ctrl+Alt+V)"),
        )
        .clicked()
    {
        *action = EditorMenuAction::PasteOutside;
        ui.close();
    }
    ui.separator();
    if ui.button("Fill... (Shift+Backspace)").clicked() {
        *action = EditorMenuAction::ShowFillDialog;
        ui.close();
    }
    if ui.button("Stroke...").clicked() {
        *action = EditorMenuAction::ShowStrokeDialog;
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
        *action = EditorMenuAction::StartFreeTransform;
        ui.close();
    }
    ui.menu_button("Transform", |ui| {
        if ui.button("Rotate 180°").clicked() {
            *action = EditorMenuAction::QuickTransform(TransformQuickOp::Rotate180);
            ui.close();
        }
        if ui.button("Rotate 90° CW").clicked() {
            *action = EditorMenuAction::QuickTransform(TransformQuickOp::Rotate90CW);
            ui.close();
        }
        if ui.button("Rotate 90° CCW").clicked() {
            *action = EditorMenuAction::QuickTransform(TransformQuickOp::Rotate90CCW);
            ui.close();
        }
        ui.separator();
        if ui.button("Flip Horizontal").clicked() {
            *action = EditorMenuAction::QuickTransform(TransformQuickOp::FlipH);
            ui.close();
        }
        if ui.button("Flip Vertical").clicked() {
            *action = EditorMenuAction::QuickTransform(TransformQuickOp::FlipV);
            ui.close();
        }
        ui.separator();
        if ui
            .add_enabled(!session_open, egui::Button::new("Again (Ctrl+Shift+T)"))
            .clicked()
        {
            *action = EditorMenuAction::RepeatTransform;
            ui.close();
        }
    });
    if show_preferences {
        ui.separator();
        if ui
            .button(format!(
                "Preferences... ({})",
                keys(ShortcutAction::Preferences)
            ))
            .clicked()
        {
            *action = EditorMenuAction::ShowPreferences;
            ui.close();
        }
    }
}

pub fn show_image_menu(
    ui: &mut egui::Ui,
    doc: &CanvasDoc,
    show_duplicate_doc: bool,
    action: &mut EditorMenuAction,
) {
    if ui.button("Image Size... (Ctrl+Alt+I)").clicked() {
        *action = EditorMenuAction::ShowImageSize;
        ui.close();
    }
    if ui.button("Canvas Size... (Ctrl+Alt+C)").clicked() {
        *action = EditorMenuAction::ShowCanvasSize;
        ui.close();
    }
    if show_duplicate_doc && ui.button("Duplicate...").clicked() {
        *action = EditorMenuAction::DuplicateDocument;
        ui.close();
    }
    ui.menu_button("Image Rotation", |ui| {
        if ui.button("Rotate 90° CW").clicked() {
            *action = EditorMenuAction::RotateCanvas90CW;
            ui.close();
        }
        if ui.button("Rotate 90° CCW").clicked() {
            *action = EditorMenuAction::RotateCanvas90CCW;
            ui.close();
        }
        if ui.button("Rotate 180°").clicked() {
            *action = EditorMenuAction::RotateCanvas180;
            ui.close();
        }
        ui.separator();
        if ui.button("Flip Canvas Horizontal").clicked() {
            *action = EditorMenuAction::FlipCanvasH;
            ui.close();
        }
        if ui.button("Flip Canvas Vertical").clicked() {
            *action = EditorMenuAction::FlipCanvasV;
            ui.close();
        }
    });
    if ui.button("Trim Transparent Pixels").clicked() {
        *action = EditorMenuAction::TrimTransparent;
        ui.close();
    }
    ui.separator();
    let is_raster = doc.active_layer().is_some_and(|l| l.as_raster().is_some());
    if ui
        .add_enabled(is_raster, egui::Button::new("Auto Tone (Ctrl+Shift+L)"))
        .clicked()
    {
        *action = EditorMenuAction::AutoTone;
        ui.close();
    }
    if ui
        .add_enabled(
            is_raster,
            egui::Button::new("Auto Contrast (Ctrl+Alt+Shift+L)"),
        )
        .clicked()
    {
        *action = EditorMenuAction::AutoContrast;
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::BrightnessContrast {
                brightness: 0.0,
                contrast: 0.0,
            });
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Levels... (Ctrl+L)"))
            .clicked()
        {
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::Levels {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::Curves {
                points: vec![[0.0, 0.0], [1.0, 1.0]],
            });
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Exposure..."))
            .clicked()
        {
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::Exposure {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::HueSaturation {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::ColorBalance {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::Vibrance {
                vibrance: 0.0,
                saturation: 0.0,
            });
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Black & White..."))
            .clicked()
        {
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::BlackAndWhite {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::PhotoFilter {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::ChannelMixer {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::GradientMap {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::ShadowsHighlights {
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
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::Invert);
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Desaturate (Ctrl+Shift+U)"))
            .clicked()
        {
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::Desaturate);
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Threshold..."))
            .clicked()
        {
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::Threshold { level: 128 });
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Posterize..."))
            .clicked()
        {
            *action = EditorMenuAction::OpenAdjustment(AdjustmentOp::Posterize { levels: 6 });
            ui.close();
        }
    });
}

pub fn show_layer_menu(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    shortcuts: &ShortcutSettings,
    has_style_clipboard: bool,
    action: &mut EditorMenuAction,
) {
    let keys = |act: ShortcutAction| shortcuts.binding(act).to_string();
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
        *action = EditorMenuAction::GroupLayers;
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
        *action = EditorMenuAction::UngroupLayers;
        ui.close();
    }
    ui.menu_button("Arrange", |ui| {
        if ui.button("Bring to Front (Ctrl+Shift+])").clicked() {
            *action = EditorMenuAction::BringToFront;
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
            *action = EditorMenuAction::SendToBack;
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
            *action = EditorMenuAction::OpenLayerStyle(StyleTab::BlendIf);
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
                *action = EditorMenuAction::OpenLayerStyle(tab);
                ui.close();
            }
        }
        ui.separator();
        if ui
            .add_enabled(style_layer, egui::Button::new("Copy Layer Style"))
            .clicked()
        {
            *action = EditorMenuAction::CopyLayerStyle;
            ui.close();
        }
        if ui
            .add_enabled(
                style_layer && has_style_clipboard,
                egui::Button::new("Paste Layer Style"),
            )
            .clicked()
        {
            *action = EditorMenuAction::PasteLayerStyle;
            ui.close();
        }
        if ui
            .add_enabled(
                style_layer && has_style,
                egui::Button::new("Clear Layer Style"),
            )
            .clicked()
        {
            *action = EditorMenuAction::ClearLayerStyle;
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
        *action = EditorMenuAction::StampVisible;
        ui.close();
    }
    if ui.button("Flatten Image").clicked() {
        *action = EditorMenuAction::FlattenImage;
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
            *action = EditorMenuAction::SetBackgroundLock(!doc.background_locked);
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
}

pub fn show_select_menu(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    shortcuts: &ShortcutSettings,
    action: &mut EditorMenuAction,
) {
    let keys = |act: ShortcutAction| shortcuts.binding(act).to_string();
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
        *action = EditorMenuAction::ShowColorRangeDialog;
        ui.close();
    }
    if ui
        .add_enabled(has_sel, egui::Button::new("Feather..."))
        .clicked()
    {
        *action = EditorMenuAction::ShowFeatherDialog;
        ui.close();
    }
    if ui
        .add_enabled(has_sel, egui::Button::new("Expand / Contract..."))
        .clicked()
    {
        *action = EditorMenuAction::ShowExpandDialog;
        ui.close();
    }
    ui.menu_button("Modify", |ui| {
        if ui
            .add_enabled(has_sel, egui::Button::new("Border..."))
            .clicked()
        {
            *action = EditorMenuAction::ShowBorderDialog;
            ui.close();
        }
        if ui
            .add_enabled(has_sel, egui::Button::new("Smooth..."))
            .clicked()
        {
            *action = EditorMenuAction::ShowSmoothDialog;
            ui.close();
        }
    });
    if ui
        .add_enabled(has_sel, egui::Button::new("Grow (Tolerance 32)"))
        .clicked()
    {
        *action = EditorMenuAction::GrowSelection;
        ui.close();
    }
    if ui
        .add_enabled(has_sel, egui::Button::new("Similar (Tolerance 32)"))
        .clicked()
    {
        *action = EditorMenuAction::SimilarSelection;
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(has_sel, egui::Button::new("Transform Selection..."))
        .clicked()
    {
        *action = EditorMenuAction::ShowTransformSelectionDialog;
        ui.close();
    }
    if ui
        .add_enabled(has_sel, egui::Button::new("Refine Selection..."))
        .clicked()
    {
        *action = EditorMenuAction::ShowRefineEdgeDialog;
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(has_sel, egui::Button::new("Save Selection..."))
        .clicked()
    {
        *action = EditorMenuAction::ShowSaveSelectionDialog;
        ui.close();
    }
    if ui
        .add_enabled(
            !doc.saved_selections.is_empty(),
            egui::Button::new("Load Selection..."),
        )
        .clicked()
    {
        *action = EditorMenuAction::ShowLoadSelectionDialog;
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
}

pub fn show_filter_menu(
    ui: &mut egui::Ui,
    doc: &CanvasDoc,
    last_filter: Option<FilterOp>,
    action: &mut EditorMenuAction,
) {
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
        *action = EditorMenuAction::RepeatLastFilter;
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(is_raster, egui::Button::new("Gaussian Blur..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::GaussianBlur { radius: 4.0 });
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Box Blur..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::BoxBlur { radius: 4 });
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Motion Blur..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::MotionBlur {
            angle_deg: 0.0,
            distance: 14.0,
        });
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Radial Blur..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::RadialBlur {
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
        *action = EditorMenuAction::OpenFilter(FilterOp::UnsharpMask {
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
        *action = EditorMenuAction::OpenFilter(FilterOp::HighPass { radius: 4.0 });
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Sharpen..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::Sharpen { amount: 1.0 });
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Sharpen Edges"))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::SharpenEdges);
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(is_raster, egui::Button::new("Add Noise..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::AddNoise {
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
        *action = EditorMenuAction::OpenFilter(FilterOp::Median { radius: 2 });
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Reduce Noise..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::ReduceNoise { strength: 0.5 });
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(is_raster, egui::Button::new("Pixelate Mosaic..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::PixelateMosaic { cell_size: 8 });
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Emboss..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::Emboss {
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
        *action = EditorMenuAction::OpenFilter(FilterOp::FindEdges);
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Solarize..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::Solarize { threshold: 128 });
        ui.close();
    }
    if ui
        .add_enabled(is_raster, egui::Button::new("Vignette..."))
        .clicked()
    {
        *action = EditorMenuAction::OpenFilter(FilterOp::Vignette {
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
            *action = EditorMenuAction::OpenFilter(FilterOp::Pinch { amount: 0.35 });
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Twirl..."))
            .clicked()
        {
            *action = EditorMenuAction::OpenFilter(FilterOp::Twirl { angle_deg: 90.0 });
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Spherize..."))
            .clicked()
        {
            *action = EditorMenuAction::OpenFilter(FilterOp::Spherize { amount: 0.4 });
            ui.close();
        }
    });
    ui.menu_button("Render", |ui| {
        if ui
            .add_enabled(is_raster, egui::Button::new("Clouds"))
            .clicked()
        {
            *action = EditorMenuAction::OpenFilter(FilterOp::Clouds { seed: 7 });
            ui.close();
        }
        if ui
            .add_enabled(is_raster, egui::Button::new("Difference Clouds"))
            .clicked()
        {
            *action = EditorMenuAction::OpenFilter(FilterOp::DifferenceClouds { seed: 7 });
            ui.close();
        }
    });
}

/// Zoom, rulers, guides, grid, snap, ruler units, and linear-blending controls for a View menu.
/// Returns `Some(unit)` if the user changed `viewport.ruler_unit`.
pub fn show_view_canvas_items(
    ui: &mut egui::Ui,
    doc: &mut CanvasDoc,
    viewport: &mut ViewportState,
    shortcuts: &ShortcutSettings,
    ruler_units: &[RulerUnit],
) -> Option<RulerUnit> {
    let keys = |act: ShortcutAction| shortcuts.binding(act).to_string();
    let mut changed_unit = None;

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
    if !ruler_units.is_empty() {
        ui.menu_button("Ruler Units", |ui| {
            for &unit in ruler_units {
                if ui
                    .selectable_value(&mut viewport.ruler_unit, unit, unit.label())
                    .clicked()
                {
                    changed_unit = Some(unit);
                    ui.close();
                }
            }
        });
    }
    ui.separator();
    if ui
        .checkbox(&mut doc.linear_blending, "Linear Light Blending (32-bit)")
        .clicked()
    {
        doc.dirty.mark_full();
        ui.close();
    }

    changed_unit
}
