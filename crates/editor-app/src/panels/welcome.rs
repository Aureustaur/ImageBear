//! Start page shown when no document is open: new sizes, open a file, or paste.

use std::path::PathBuf;

use egui::{
    Align2, CornerRadius, FontId, Key, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, pos2,
    vec2,
};

use editor_ui::theme::{
    THEME_ACCENT, THEME_BORDER, THEME_CANVAS_BG, THEME_TAB_INACTIVE, THEME_TEXT, THEME_TEXT_MUTED,
    THEME_WARNING, THEME_WIDGET_HOVER,
};

use crate::recent_files::display_name;

/// Common canvas sizes offered as one-click cards: (title, caption, width, height).
const PRESETS: [(&str, &str, u32, u32); 4] = [
    ("1280 × 800", "Screen", 1280, 800),
    ("1920 × 1080", "HD 16:9", 1920, 1080),
    ("1080 × 1080", "Square", 1080, 1080),
    ("3840 × 2160", "4K UHD", 3840, 2160),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WelcomeAction {
    None,
    New(u32, u32),
    NewCustom,
    /// Creates a canvas exactly the size of the clipboard image and pastes the image.
    NewFromClipboard,
    OpenFile,
    OpenRecent(usize),
    SetReopenLastSession(bool),
    PasteClipboard,
    /// Restart the process on the X11 backend, where file drops work.
    RelaunchX11,
}

/// Draws a clickable flat tile with a primary and secondary line of text.
fn card(ui: &mut Ui, size: Vec2, title: &str, caption: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let fill = if hovered {
        THEME_WIDGET_HOVER
    } else {
        THEME_TAB_INACTIVE
    };
    let stroke = Stroke::new(1.0, if hovered { THEME_ACCENT } else { THEME_BORDER });
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(4),
        fill,
        stroke,
        StrokeKind::Inside,
    );
    painter.text(
        pos2(rect.center().x, rect.top() + size.y * 0.34),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(14.0),
        THEME_TEXT,
    );
    if !caption.is_empty() {
        painter.text(
            pos2(rect.center().x, rect.top() + size.y * 0.70),
            Align2::CENTER_CENTER,
            caption,
            FontId::proportional(11.0),
            THEME_TEXT_MUTED,
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Lays out a row of fixed-width cards centred on the page. `vertical_centered` only centres
/// single widgets, so a plain `horizontal` row would otherwise hug the left edge.
fn centered_row(ui: &mut Ui, row_width: f32, add: impl FnOnce(&mut Ui)) {
    let pad = ((ui.available_width() - row_width) * 0.5).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(pad);
        add(ui);
    });
}

fn section(ui: &mut Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(10.5)
            .strong()
            .color(THEME_TEXT_MUTED),
    );
}

// The start page is deliberately data-in/action-out, like the menu bar.
#[allow(clippy::too_many_arguments)]
pub fn show_welcome_page(
    ui: &mut Ui,
    app_icon: Option<&TextureHandle>,
    status: Option<&str>,
    clipboard_size: Option<(u32, u32)>,
    file_drops_available: bool,
    x11_available: bool,
    recent_files: &[PathBuf],
    reopen_last_session: bool,
) -> WelcomeAction {
    let mut action = WelcomeAction::None;

    // The start page owns the whole window when no document is open.
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(THEME_CANVAS_BG))
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.10).clamp(12.0, 96.0));

                if let Some(tex) = app_icon {
                    ui.add(egui::Image::new((tex.id(), vec2(80.0, 80.0))));
                }
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new("ImageBear")
                        .size(31.0)
                        .strong()
                        .color(THEME_TEXT),
                );
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new("A familiar way to edit your images in RUST")
                        .size(13.0)
                        .color(THEME_TEXT_MUTED),
                );
                ui.add_space(28.0);

                section(ui, "START NEW");
                ui.add_space(8.0);
                let gap = ui.spacing().item_spacing.x;
                let presets_w = 4.0 * 150.0 + 3.0 * gap;
                centered_row(ui, presets_w, |ui| {
                    for (title, caption, w, h) in PRESETS {
                        if card(ui, vec2(150.0, 62.0), title, caption).clicked() {
                            action = WelcomeAction::New(w, h);
                        }
                    }
                });
                ui.add_space(10.0);
                if ui
                    .add_sized(
                        [220.0, 30.0],
                        egui::Button::new(egui::RichText::new("Custom size…  (Ctrl+N)").size(12.5)),
                    )
                    .clicked()
                {
                    action = WelcomeAction::NewCustom;
                }
                if let Some((clip_w, clip_h)) = clipboard_size {
                    ui.add_space(8.0);
                    if card(
                        ui,
                        vec2(300.0, 54.0),
                        "New from clipboard",
                        &format!("{clip_w} × {clip_h} · creates canvas and pastes the image"),
                    )
                    .clicked()
                    {
                        action = WelcomeAction::NewFromClipboard;
                    }
                }

                ui.add_space(26.0);
                section(ui, "OPEN");
                ui.add_space(8.0);
                let open_row_w = 2.0 * 220.0 + ui.spacing().item_spacing.x;
                centered_row(ui, open_row_w, |ui| {
                    if card(
                        ui,
                        vec2(220.0, 54.0),
                        "Open a file…",
                        "Ctrl+O  ·  PNG, JPG, PSD, SVG",
                    )
                    .clicked()
                    {
                        action = WelcomeAction::OpenFile;
                    }
                    let paste_caption = clipboard_size
                        .map(|(w, h)| format!("{w} × {h} · Ctrl+V"))
                        .unwrap_or_else(|| "Ctrl+V".to_string());
                    if card(
                        ui,
                        vec2(220.0, 54.0),
                        "Paste from clipboard",
                        &paste_caption,
                    )
                    .clicked()
                    {
                        action = WelcomeAction::PasteClipboard;
                    }
                });

                ui.add_space(22.0);
                section(ui, "RECENT");
                ui.add_space(8.0);
                if recent_files.is_empty() {
                    ui.label(
                        egui::RichText::new("No saved documents yet.")
                            .size(11.5)
                            .color(THEME_TEXT_MUTED),
                    );
                } else {
                    let count = recent_files.len().min(4);
                    let recent_button_w =
                        (440.0 - ui.spacing().item_spacing.x) * 0.5;
                    centered_row(ui, 440.0, |ui| {
                        ui.vertical(|ui| {
                            for row_start in (0..count).step_by(2) {
                                ui.horizontal(|ui| {
                                    for (index, path) in recent_files
                                        .iter()
                                        .enumerate()
                                        .take((row_start + 2).min(count))
                                        .skip(row_start)
                                    {
                                        if ui
                                            .add_sized(
                                                [recent_button_w, 25.0],
                                                egui::Button::new(display_name(path)),
                                            )
                                            .on_hover_text(path.display().to_string())
                                            .clicked()
                                        {
                                            action = WelcomeAction::OpenRecent(index);
                                        }
                                    }
                                });
                            }
                        });
                    });
                    if recent_files.len() > 4 {
                        ui.label(
                            egui::RichText::new(format!(
                                "+{} more in File → Open Recent",
                                recent_files.len() - 4
                            ))
                            .size(11.0)
                            .color(THEME_TEXT_MUTED),
                        );
                    }
                }
                ui.add_space(8.0);
                let mut reopen = reopen_last_session;
                if ui
                    .checkbox(&mut reopen, "Reopen last session on startup")
                    .changed()
                {
                    action = WelcomeAction::SetReopenLastSession(reopen);
                }

                ui.add_space(22.0);
                if file_drops_available {
                    ui.label(
                        egui::RichText::new("Tip: you can also drag an image file onto this window.")
                            .size(11.5)
                            .color(THEME_TEXT_MUTED),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(
                            "Drag & drop is unavailable on native Wayland — restart on X11 to enable \
                             it.",
                        )
                        .size(11.5)
                        .color(THEME_WARNING),
                    );
                    ui.add_space(8.0);
                    if x11_available {
                        if ui
                            .add_sized(
                                [200.0, 28.0],
                                egui::Button::new(
                                    egui::RichText::new("Relaunch in X11").size(12.5),
                                ),
                            )
                            .on_hover_text(
                                "Restarts ImageBear on XWayland so files can be dropped onto \
                                 the window",
                            )
                            .clicked()
                        {
                            action = WelcomeAction::RelaunchX11;
                        }
                    } else {
                        ui.label(
                            egui::RichText::new("No X11/XWayland display is available here.")
                                .size(11.0)
                                .color(THEME_TEXT_MUTED),
                        );
                    }
                }
                if let Some(msg) = status {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(msg).size(11.5).color(THEME_TEXT));
                }
            });
        });

    ui.ctx().input(|i| {
        if i.modifiers.command {
            if i.key_pressed(Key::N) {
                action = WelcomeAction::NewCustom;
            } else if i.key_pressed(Key::O) {
                action = WelcomeAction::OpenFile;
            } else if i.key_pressed(Key::V) {
                action = WelcomeAction::PasteClipboard;
            }
        }
    });

    action
}
