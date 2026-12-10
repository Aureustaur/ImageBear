//! Top menu bar (File, Edit, Image, Layer, Select, Filter, View, Help).

use std::path::PathBuf;

use editor_core::{CanvasDoc, FilterOp};
use editor_ui::icons::draw_paw_logo;
use editor_ui::panels::menus::{
    EditorMenuAction, show_edit_menu, show_filter_menu, show_image_menu, show_layer_menu,
    show_select_menu, show_view_canvas_items,
};
use editor_ui::theme::{THEME_LOGO_PAW, ThemeBrightness};
use editor_ui::{RulerUnit, ShortcutAction, ShortcutSettings, ViewportState};

use crate::recent_files::display_name;

#[derive(Clone, Debug, PartialEq)]
pub enum MenuAction {
    None,
    Editor(EditorMenuAction),
    ShowNewDocDialog,
    OpenImage,
    OpenRecent(usize),
    SetReopenLastSession(bool),
    PlaceSvg,
    CycleScreenMode,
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
    SetTheme(ThemeBrightness),
    SetUiScale(f32),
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
    let mut editor_action = EditorMenuAction::None;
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
        draw_paw_logo(ui.painter(), logo_rect, THEME_LOGO_PAW);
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
            show_edit_menu(ui, doc, viewport, shortcuts, true, &mut editor_action);
        });
        ui.menu_button("Image", |ui| {
            show_image_menu(ui, doc, true, &mut editor_action);
        });
        ui.menu_button("Layer", |ui| {
            show_layer_menu(ui, doc, shortcuts, has_style_clipboard, &mut editor_action);
        });
        ui.menu_button("Select", |ui| {
            show_select_menu(ui, doc, shortcuts, &mut editor_action);
        });
        ui.menu_button("Filter", |ui| {
            show_filter_menu(ui, doc, last_filter, &mut editor_action);
        });

        ui.menu_button("View", |ui| {
            show_view_canvas_items(
                ui,
                doc,
                viewport,
                shortcuts,
                &[RulerUnit::Pixels, RulerUnit::Inches, RulerUnit::Centimeters],
            );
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

    if !matches!(editor_action, EditorMenuAction::None) {
        return MenuAction::Editor(editor_action);
    }
    action
}
