//! Preferences window: general editing, history/performance, appearance, and a
//! shortcut editor with capture and per-action resets.

use egui::Context;

use editor_ui::{
    MAX_HISTORY_MEMORY_MB, MAX_HISTORY_STATES, MIN_HISTORY_MEMORY_MB, MIN_HISTORY_STATES,
    ShortcutAction, ShortcutBinding, ShortcutKey,
};

use crate::preferences::{
    MAX_TEXTURE_CACHE_MB, MAX_UI_SCALE, MIN_TEXTURE_CACHE_MB, MIN_UI_SCALE, Preferences,
};

/// Settings changed by the dialog, so the app can apply the ones that live outside preferences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreferencesChanged {
    pub history: bool,
    pub texture_cache: bool,
    pub appearance: bool,
}

impl PreferencesChanged {
    pub fn any(self) -> bool {
        self.history || self.texture_cache || self.appearance
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    General,
    Performance,
    Shortcuts,
}

/// Persistent state for the Preferences window.
#[derive(Default)]
pub struct PreferencesDialog {
    pub open: bool,
    tab: Tab,
    capturing: Option<ShortcutAction>,
    shortcut_error: Option<String>,
}

/// Draws the modal and returns which settings need applying outside the preferences object.
pub fn show_preferences_modal(
    ctx: &Context,
    prefs: &mut Preferences,
    state: &mut PreferencesDialog,
) -> PreferencesChanged {
    if !state.open {
        return PreferencesChanged::default();
    }

    // Capture before drawing, so the button click that starts a capture cannot also bind the
    // click. A capture needs the command modifier: plain keys belong to the tools.
    if let Some(action) = state.capturing {
        let mut captured = None;
        let mut escape = false;
        ctx.input(|input| {
            escape = input.key_pressed(egui::Key::Escape);
            if let Some(key) = ShortcutKey::ALL
                .iter()
                .copied()
                .find(|key| input.key_pressed(key.key()))
            {
                captured = Some((key, input.modifiers));
            }
        });
        if escape {
            state.capturing = None;
            state.shortcut_error = None;
        } else if let Some((key, modifiers)) = captured {
            if !modifiers.command {
                state.shortcut_error =
                    Some("Hold Ctrl (Cmd on macOS) and press a key.".to_string());
            } else {
                let binding = ShortcutBinding {
                    key,
                    ctrl: true,
                    shift: modifiers.shift,
                    alt: modifiers.alt,
                };
                match prefs.set_shortcut(action, binding) {
                    Ok(()) => {
                        prefs.save();
                        state.capturing = None;
                        state.shortcut_error = None;
                    }
                    Err(other) => {
                        state.shortcut_error =
                            Some(format!("{binding} is already used by {}.", other.label()));
                    }
                }
            }
        }
        ctx.request_repaint();
    }

    let mut changed = PreferencesChanged::default();
    let mut open = state.open;
    let mut close = false;
    egui::Window::new("Preferences")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(430.0)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (Tab::General, "General"),
                    (Tab::Performance, "Performance"),
                    (Tab::Shortcuts, "Shortcuts"),
                ] {
                    if ui.selectable_label(state.tab == tab, label).clicked() {
                        state.tab = tab;
                    }
                }
            });
            ui.separator();

            match state.tab {
                Tab::General => {
                    ui.heading("Editing");
                    let mut reopen = prefs.reopen_last_session();
                    if ui
                        .checkbox(&mut reopen, "Reopen saved documents on startup")
                        .changed()
                    {
                        prefs.set_reopen_last_session(reopen);
                    }
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(
                            "Creative defaults, tool options and export settings save automatically.",
                        )
                        .small()
                        .weak(),
                    );
                    ui.add_space(10.0);
                    ui.heading("Updates");
                    let mut check_updates = prefs.check_updates_on_start();
                    if ui
                        .checkbox(&mut check_updates, "Check for new releases on startup")
                        .changed()
                    {
                        prefs.set_check_updates_on_start(check_updates);
                    }
                    ui.label(
                        egui::RichText::new(
                            "Off by default. At most one check a day asks GitHub for the latest release tag, and sends nothing about your documents.",
                        )
                        .small()
                        .weak(),
                    );
                }
                Tab::Performance => {
                    ui.heading("History");
                    let mut states = prefs.history_states();
                    if ui
                        .add(
                            egui::Slider::new(
                                &mut states,
                                MIN_HISTORY_STATES..=MAX_HISTORY_STATES,
                            )
                            .text("Undo states"),
                        )
                        .changed()
                        && prefs.set_history_states(states)
                    {
                        changed.history = true;
                    }
                    let mut memory = prefs.history_memory_mb_display();
                    if ui
                        .add(
                            egui::Slider::new(
                                &mut memory,
                                MIN_HISTORY_MEMORY_MB..=MAX_HISTORY_MEMORY_MB,
                            )
                            .text("History memory")
                            .suffix(" MB")
                            .logarithmic(true),
                        )
                        .changed()
                        && prefs.set_history_memory_mb(memory)
                    {
                        changed.history = true;
                    }
                    ui.add_space(8.0);
                    ui.heading("Autosave");
                    ui.label(
                        egui::RichText::new(
                            "Modified documents are snapshotted this often; a crash restores the latest snapshot.",
                        )
                        .small()
                        .weak(),
                    );
                    let mut seconds = prefs.autosave_seconds();
                    if ui
                        .add(
                            egui::Slider::new(
                                &mut seconds,
                                crate::preferences::MIN_AUTOSAVE_SECONDS
                                    ..=crate::preferences::MAX_AUTOSAVE_SECONDS,
                            )
                            .text("Recovery snapshot interval")
                            .suffix(" s"),
                        )
                        .changed()
                    {
                        // The next sweep reads the new interval; no other state to apply.
                        prefs.set_autosave_seconds(seconds);
                    }
                    ui.add_space(8.0);
                    ui.heading("Graphics");
                    let mut cache = prefs.texture_cache_mb();
                    if ui
                        .add(
                            egui::Slider::new(
                                &mut cache,
                                MIN_TEXTURE_CACHE_MB..=MAX_TEXTURE_CACHE_MB,
                            )
                            .text("Tile texture cache per document")
                            .suffix(" MB")
                            .logarithmic(true),
                        )
                        .changed()
                        && prefs.set_texture_cache_mb(cache)
                    {
                        changed.texture_cache = true;
                    }
                    ui.label(
                        egui::RichText::new(
                            "Off-screen tiles are evicted to stay under this budget and re-uploaded on demand.",
                        )
                        .small()
                        .weak(),
                    );
                }
                Tab::Shortcuts => {
                    ui.heading("Shortcuts");
                    ui.label(
                        egui::RichText::new(
                            "Click a shortcut, then press Ctrl (Cmd) plus a key. Esc cancels.",
                        )
                        .small()
                        .weak(),
                    );
                    if let Some(action) = state.capturing {
                        ui.colored_label(
                            egui::Color32::from_rgb(80, 160, 230),
                            format!("Press the new shortcut for {}…", action.label()),
                        );
                    }
                    if let Some(error) = &state.shortcut_error {
                        ui.colored_label(egui::Color32::from_rgb(225, 100, 90), error);
                    }
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            egui::Grid::new("shortcut_editor")
                                .num_columns(3)
                                .spacing([10.0, 5.0])
                                .striped(true)
                                .show(ui, |ui| {
                                    for action in ShortcutAction::ALL {
                                        let action = *action;
                                        ui.label(action.label());
                                        let capturing = state.capturing == Some(action);
                                        let text = if capturing {
                                            "Press keys…".to_string()
                                        } else {
                                            prefs.shortcut_binding(action).to_string()
                                        };
                                        if ui
                                            .add_sized([130.0, 20.0], egui::Button::new(text))
                                            .clicked()
                                        {
                                            state.capturing = Some(action);
                                            state.shortcut_error = None;
                                        }
                                        if prefs.shortcut_is_custom(action) {
                                            if ui
                                                .small_button("Reset")
                                                .on_hover_text(format!(
                                                    "Restore {}",
                                                    action.default_binding()
                                                ))
                                                .clicked()
                                            {
                                                match prefs.reset_shortcut(action) {
                                                    Ok(true) => {
                                                        prefs.save();
                                                        state.capturing = None;
                                                        state.shortcut_error = None;
                                                    }
                                                    Ok(false) => {}
                                                    Err(other) => {
                                                        state.shortcut_error = Some(format!(
                                                            "{} is already used by {}. Reset that action first.",
                                                            action.default_binding(),
                                                            other.label()
                                                        ));
                                                    }
                                                }
                                            }
                                        } else {
                                            ui.label("");
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                    ui.horizontal(|ui| {
                        if ui.button("Reset all").clicked() && prefs.reset_all_shortcuts() {
                            prefs.save();
                            state.capturing = None;
                            state.shortcut_error = None;
                        }
                        ui.label(
                            egui::RichText::new(
                                "Other built-in keys (effects, layer variants, tools and view) stay fixed.",
                            )
                            .small()
                            .weak(),
                        );
                    });
                }
            }

            ui.add_space(10.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Close").clicked() {
                    close = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "UI scale: {:.0}%",
                            prefs.ui_scale().unwrap_or_else(|| ctx.pixels_per_point()) * 100.0
                        ))
                        .small()
                        .weak(),
                    );
                });
            });

            if state.tab == Tab::General {
                ui.add_space(8.0);
                ui.heading("Interface");
                let mut automatic = prefs.ui_scale().is_none();
                if ui.checkbox(&mut automatic, "Automatic scale").changed() {
                    let scale = if automatic {
                        None
                    } else {
                        Some(ctx.pixels_per_point())
                    };
                    if prefs.set_ui_scale(scale) {
                        changed.appearance = true;
                    }
                }
                if let Some(scale) = prefs.ui_scale() {
                    let mut scale = scale;
                    if ui
                        .add(
                            egui::Slider::new(&mut scale, MIN_UI_SCALE..=MAX_UI_SCALE)
                                .text("Scale")
                                .suffix("×"),
                        )
                        .changed()
                        && prefs.set_ui_scale(Some(scale))
                    {
                        changed.appearance = true;
                    }
                }
            }
        });

    state.open = open && !close;
    if !state.open {
        state.capturing = None;
        state.shortcut_error = None;
    }
    changed
}
