//! Main ImageBear eframe application shell: multi-document tabs, desktop docks, shortcuts, and dialogs.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use editor_core::{
    CanvasDoc, ColorRgba8, ExportFormat, ImageClipboard, PaintTarget, PasteMode, Recipe,
    RecipeStep, decode_image_bytes_rgba, encode_png_rgba8, import_svg_layer_from_file,
    load_image_file, load_psd_file, load_rpsd_file, open_svg_file,
};
use editor_ui::theme::{
    THEME_ACCENT, THEME_BORDER, THEME_TAB_ACTIVE, THEME_TAB_INACTIVE, THEME_TEXT, THEME_TEXT_MUTED,
    ThemeBrightness, apply_theme, palette,
};
use editor_ui::{
    DockHistoryChange, DocumentViewState, EditorWorkspace, OptionsBarAction, RightDockAction,
    RightDockState, ShortcutAction, ViewportAction,
};
use egui::{Color32, CornerRadius, Key, Stroke};

use crate::background::{RecoveryJob, WriteJob, WriteKind};
use crate::icon;
use crate::panels::export_dialog::{ExportDialog, show_export_modal};
use crate::panels::menu_bar::{MenuAction, show_menu_bar};
use crate::panels::preferences::{PreferencesDialog, show_preferences_modal};
use crate::panels::save_for_web::{SaveForWebDialog, show_save_for_web_modal};
use crate::panels::timeline::{TimelineState, show_timeline_panel};
use crate::panels::welcome::{WelcomeAction, show_welcome_page};
use crate::preferences::{
    CreativeDefaults, Preferences, last_session_path, recent_files_path, recovery_dir,
};
use crate::recent_files::{RecentFiles, load_last_session, save_last_session};
use crate::recovery::{PendingRecovery, RecoveryStore};
use crate::updates::{UpdateCheck, UpdateStatus, now_unix, startup_check_due};

/// Debounced preferences are written at most this long after a change, so a crash loses at most
/// the last moment of editing while a slider drag does not rewrite the settings file every frame.
const PREFERENCES_AUTOSAVE_DELAY: Duration = Duration::from_millis(750);
static TAB_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// Arms the next debounced preferences write without postponing one already pending.
fn schedule_autosave(due: &mut Option<Instant>, now: Instant) {
    due.get_or_insert(now + PREFERENCES_AUTOSAVE_DELAY);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackgroundFill {
    White,
    Transparent,
    Black,
}

/// Screen modes, cycled with F.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScreenMode {
    Standard,
    FullScreenWithMenu,
    FullScreen,
}

impl ScreenMode {
    fn next(self) -> Self {
        match self {
            Self::Standard => Self::FullScreenWithMenu,
            Self::FullScreenWithMenu => Self::FullScreen,
            Self::FullScreen => Self::Standard,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard Screen Mode",
            Self::FullScreenWithMenu => "Full Screen with Menu Bar",
            Self::FullScreen => "Full Screen Mode",
        }
    }

    fn fullscreen(self) -> bool {
        !matches!(self, Self::Standard)
    }

    fn hides_menu(self) -> bool {
        matches!(self, Self::FullScreen)
    }
}

/// How the New Document dialog is measured; pixel dimensions follow the document resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocUnit {
    Pixels,
    Inches,
    Centimeters,
    Millimeters,
    Points,
}

impl DocUnit {
    const ALL: [DocUnit; 5] = [
        Self::Pixels,
        Self::Inches,
        Self::Centimeters,
        Self::Millimeters,
        Self::Points,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Pixels => "Pixels",
            Self::Inches => "Inches",
            Self::Centimeters => "Centimeters",
            Self::Millimeters => "Millimeters",
            Self::Points => "Points",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Self::Pixels => "px",
            Self::Inches => "in",
            Self::Centimeters => "cm",
            Self::Millimeters => "mm",
            Self::Points => "pt",
        }
    }

    /// How many of this unit make up one inch. Pixels depend on the resolution instead.
    fn units_per_inch(self) -> f32 {
        match self {
            Self::Pixels => 1.0,
            Self::Inches => 1.0,
            Self::Centimeters => 2.54,
            Self::Millimeters => 25.4,
            Self::Points => 72.0,
        }
    }

    fn to_px(self, value: f32, dpi: f32) -> f32 {
        if self == Self::Pixels {
            value
        } else {
            value / self.units_per_inch() * dpi
        }
    }

    fn px_to_unit(self, px: f32, dpi: f32) -> f32 {
        if self == Self::Pixels {
            px
        } else {
            px / dpi * self.units_per_inch()
        }
    }
}

struct NewDocDialog {
    open: bool,
    name: String,
    /// Width/height expressed in `unit`; converted to pixels when the document is created.
    width: f32,
    height: f32,
    unit: DocUnit,
    dpi: f32,
    fill: BackgroundFill,
    /// Paste the system clipboard image into the new document after creating it.
    paste_clipboard: bool,
}

impl Default for NewDocDialog {
    fn default() -> Self {
        Self {
            open: false,
            name: "Untitled-1".to_string(),
            width: 1280.0,
            height: 800.0,
            unit: DocUnit::Pixels,
            dpi: 72.0,
            fill: BackgroundFill::White,
            paste_clipboard: false,
        }
    }
}

struct DocumentTab {
    /// Stable per-session id used for the recovery snapshot file name.
    id: u64,
    doc: CanvasDoc,
    /// Destination of the last Save As (or the file this document was opened from).
    path: Option<PathBuf>,
    /// Writer used by Ctrl+S; inferred from the opened or saved file extension.
    format: Option<ExportFormat>,
    /// History revision captured by the latest recovery snapshot; `None` when none exists.
    snapshot_revision: Option<u64>,
    /// Previous-session snapshot kept until a fresh one succeeds after Restore.
    snapshot_previous: Option<PathBuf>,
    view: DocumentViewState,
    timeline_state: TimelineState,
}

impl DocumentTab {
    fn new(doc: CanvasDoc) -> Self {
        let hist_len = doc.history.entries().len();
        let hist_idx = doc.history.current_index();
        let aid = doc.active_layer_id.0;
        let anim_open = doc.timeline.is_animated();
        let mut view = DocumentViewState::new();
        view.last_hist_len = hist_len;
        view.last_hist_idx = hist_idx;
        view.last_active_id = aid;
        Self {
            id: TAB_SEQUENCE.fetch_add(1, Ordering::Relaxed),
            doc,
            path: None,
            format: None,
            snapshot_revision: None,
            snapshot_previous: None,
            view,
            timeline_state: TimelineState::with_open(anim_open),
        }
    }
}

/// Maps a file extension to the format used for an in-place save.
fn format_from_path(path: &Path) -> Option<ExportFormat> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "rpsd" => ExportFormat::Rpsd,
        "psd" => ExportFormat::Psd,
        "svg" => ExportFormat::Svg,
        "png" => ExportFormat::Png,
        "jpg" | "jpeg" => ExportFormat::Jpeg,
        "webp" => ExportFormat::WebP,
        "gif" => ExportFormat::Gif,
        "tif" | "tiff" => ExportFormat::Tiff,
        "bmp" => ExportFormat::Bmp,
        "tga" => ExportFormat::Tga,
        "ico" => ExportFormat::Ico,
        _ => return None,
    })
}

/// Whether a dirty document has changed since its last recovery snapshot.
fn needs_recovery_snapshot(revision: u64, snapshot_revision: Option<u64>) -> bool {
    snapshot_revision != Some(revision)
}

/// The tab caption, with the leading asterisk for unsaved changes.
fn tab_title(tab: &DocumentTab) -> String {
    let dirty = if tab.doc.history.is_modified() {
        "* "
    } else {
        ""
    };
    format!(
        "{dirty}{} @ {:.0}% (RGB/{})",
        tab.doc.name,
        tab.view.viewport.zoom * 100.0,
        tab.doc.bit_depth.bits()
    )
}

/// A close that is waiting for the user to confirm discarding unsaved changes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PendingClose {
    Tab { index: usize, name: String },
    Quit { dirty: Vec<String> },
}

/// Decision state shared by tab close, menu Quit, and the window-manager close button.
#[derive(Default)]
struct CloseGuard {
    pending: Option<PendingClose>,
    window_close_approved: bool,
}

impl CloseGuard {
    /// Returns `true` when the tab may be removed immediately.
    fn request_tab(&mut self, index: usize, name: &str, modified: bool) -> bool {
        if !modified {
            return true;
        }
        self.pending = Some(PendingClose::Tab {
            index,
            name: name.to_string(),
        });
        false
    }

    /// Returns `true` when the app may quit immediately.
    fn request_quit(&mut self, dirty: &[String]) -> bool {
        if dirty.is_empty() {
            return true;
        }
        self.pending = Some(PendingClose::Quit {
            dirty: dirty.to_vec(),
        });
        false
    }

    fn cancel(&mut self) {
        self.pending = None;
    }

    fn take_pending(&mut self) -> Option<PendingClose> {
        self.pending.take()
    }

    fn approve_quit(&mut self) {
        self.pending = None;
        self.window_close_approved = true;
    }

    /// Returns `true` when a window-manager close must be cancelled and confirmed first.
    fn intercept_window_close(&mut self, close_requested: bool, dirty: &[String]) -> bool {
        if self.window_close_approved || !close_requested || dirty.is_empty() {
            return false;
        }
        self.pending = Some(PendingClose::Quit {
            dirty: dirty.to_vec(),
        });
        true
    }
}

/// Window size in the native points `ViewportBuilder` expects, undoing egui's interface zoom.
fn current_window_size(ctx: &egui::Context) -> Option<(u32, u32)> {
    let zoom = ctx.zoom_factor();
    ctx.input(|i| i.viewport().inner_rect).map(|rect| {
        (
            (rect.width() * zoom).round().max(1.0) as u32,
            (rect.height() * zoom).round().max(1.0) as u32,
        )
    })
}

/// The tab-close decision, kept free of egui so tests can exercise both outcomes.
fn close_tab_decision(tabs: &[DocumentTab], guard: &mut CloseGuard, idx: usize) -> Option<usize> {
    if tabs.len() <= 1 || idx >= tabs.len() {
        return None;
    }
    let tab = &tabs[idx];
    guard
        .request_tab(idx, &tab.doc.name, tab.doc.history.is_modified())
        .then_some(idx)
}

/// Top-level desktop application state.
pub struct ImageBearApp {
    tabs: Vec<DocumentTab>,
    active_tab: usize,
    /// Last laid-out tab strip rect, so file drops can tell "new tab" from "place as layer".
    tab_bar_rect: egui::Rect,
    editor: EditorWorkspace,
    panels_hidden: bool,
    docks_hidden: bool,
    screen_mode: ScreenMode,
    brightness: ThemeBrightness,
    ui_scale: f32,
    preferences: Preferences,
    pending_window_size: Option<(u32, u32)>,
    window_size_changed_at: Option<Instant>,
    /// Creative defaults as last written (or loaded), used to detect unsaved edits.
    persisted_creative: CreativeDefaults,
    /// When the pending debounced preferences write is due, if one is scheduled.
    autosave_at: Option<Instant>,
    close_guard: CloseGuard,
    recovery: RecoveryStore,
    recovery_prompt: Option<PendingRecovery>,
    recent: RecentFiles,
    /// Reopen only once, after the startup recovery prompt has been resolved.
    reopen_attempted: bool,
    last_recovery_sweep: Instant,
    clean_exit: bool,
    /// A save or export encoding on a worker thread.
    save_job: Option<WriteJob>,
    /// Recovery snapshots encoding in the background, at most two at a time.
    recovery_jobs: Vec<RecoveryJob>,
    /// A close request waiting for the in-flight write to finish.
    quit_when_idle: bool,
    /// Revisions at the moment a quit was deferred, so edits made while a write finishes are
    /// confirmed again instead of being discarded by the deferred close.
    quit_tab_revisions: Option<Vec<(u64, u64)>>,
    new_doc_dialog: NewDocDialog,
    export_dialog: Option<ExportDialog>,
    save_for_web_dialog: Option<SaveForWebDialog>,
    about_open: bool,
    system_info_open: bool,
    /// The optional GitHub release check, while a request is in flight.
    update_check: Option<UpdateCheck>,
    /// The last finished check, shown by the update dialog.
    update_status: Option<UpdateStatus>,
    update_dialog_open: bool,
    /// Whether this session has already considered the startup check setting.
    startup_update_considered: bool,
    /// The in-flight check came from the startup setting, so it stays quiet unless an update exists.
    update_check_quiet: bool,
    preferences_dialog: PreferencesDialog,
    app_icon: Option<egui::TextureHandle>,
    /// Last known size of an image on the desktop clipboard, for New/landing-page options.
    clipboard_preview: Option<(u32, u32)>,
    clipboard_preview_at: Option<Instant>,
    /// Actions recording in progress; `None` when the recorder is idle.
    action_recipe: Option<Recipe>,
    /// Files passed on the command line, opened on the first frame after any recovery prompt.
    pending_initial_files: Vec<PathBuf>,
    /// False on native Wayland, where winit cannot deliver file drops.
    file_drops_available: bool,
    /// Whether an X11/XWayland display exists, so a relaunch can actually reach X11.
    x11_available: bool,
}

impl ImageBearApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        file_drops_available: bool,
        x11_available: bool,
        preferences: Preferences,
        initial_files: Vec<PathBuf>,
    ) -> Self {
        let brightness = ThemeBrightness::Dark;
        apply_theme(&cc.egui_ctx, brightness);

        // Large low-DPI monitors (e.g. 2560x1080 at 100% OS scaling) otherwise render the
        // interface physically tiny. Nudge the whole UI up once unless the user picked an
        // explicit scale with View > Interface Scale.
        let ui_scale = preferences.ui_scale().unwrap_or_else(|| {
            let native_ppp = cc.egui_ctx.native_pixels_per_point().unwrap_or(1.0);
            if let Some(monitor) = cc.egui_ctx.input(|i| i.viewport().monitor_size)
                && native_ppp <= 1.01
                && monitor.x >= 2400.0
            {
                1.1
            } else {
                1.0
            }
        });
        cc.egui_ctx.set_zoom_factor(ui_scale);

        let (top_tab, mid_tab, bot_tab) = preferences.dock_tabs();
        let app_icon = icon::load_ui_texture(&cc.egui_ctx);
        let (recovery, recovery_prompt) = RecoveryStore::begin_session(recovery_dir());
        let recovery_available = recovery.enabled();
        let recent = RecentFiles::load(recent_files_path());
        let mut editor = EditorWorkspace::new();
        editor.active_tool = preferences.active_tool();
        editor.tool_opts = preferences.tool_options().clone();
        editor.tool_strip_double_col = preferences.tool_strip_double_col();
        editor.right_dock_open = preferences.right_dock_open();
        editor.right_dock_state = RightDockState {
            top_tab,
            mid_tab,
            bot_tab,
            ..RightDockState::default()
        };
        editor.recent_colors = preferences.recent_colors().to_vec();
        editor.shortcuts = preferences.shortcuts().clone();
        editor.system_clipboard_write = Some(Self::write_system_clipboard_image);
        editor.system_clipboard_read = Some(Self::clipboard_image_bytes);
        editor.status_message = (!recovery_available).then(|| {
            "Recovery autosave is unavailable; the recovery folder is in use or not writable"
                .to_string()
        });
        let persisted_creative = preferences.creative_defaults().clone();
        Self {
            tabs: Vec::new(),
            active_tab: 0,
            tab_bar_rect: egui::Rect::NOTHING,
            editor,
            panels_hidden: preferences.panels_hidden(),
            docks_hidden: preferences.docks_hidden(),
            screen_mode: ScreenMode::Standard,
            brightness,
            ui_scale,
            preferences,
            pending_window_size: None,
            window_size_changed_at: None,
            persisted_creative,
            autosave_at: None,
            close_guard: CloseGuard::default(),
            recovery,
            recovery_prompt,
            recent,
            reopen_attempted: false,
            last_recovery_sweep: Instant::now(),
            clean_exit: false,
            save_job: None,
            recovery_jobs: Vec::new(),
            quit_when_idle: false,
            quit_tab_revisions: None,
            new_doc_dialog: NewDocDialog::default(),
            export_dialog: None,
            save_for_web_dialog: None,
            about_open: false,
            system_info_open: false,
            update_check: None,
            update_status: None,
            update_dialog_open: false,
            startup_update_considered: false,
            update_check_quiet: false,
            preferences_dialog: PreferencesDialog::default(),
            app_icon,
            clipboard_preview: None,
            clipboard_preview_at: None,
            action_recipe: None,
            pending_initial_files: initial_files,
            file_drops_available,
            x11_available,
        }
    }

    #[inline]
    fn cur(&self) -> &DocumentTab {
        &self.tabs[self.active_tab.min(self.tabs.len() - 1)]
    }

    #[inline]
    fn cur_mut(&mut self) -> &mut DocumentTab {
        let idx = self.active_tab.min(self.tabs.len() - 1);
        &mut self.tabs[idx]
    }

    /// Builds a tab and applies the persisted history depth, so new and opened documents use
    /// the user's History States setting instead of always starting from the built-in default.
    fn make_tab(&self, mut doc: CanvasDoc) -> DocumentTab {
        doc.history
            .set_max_entries(self.preferences.history_states());
        doc.history
            .set_max_bytes(self.preferences.history_memory_bytes());
        let mut tab = DocumentTab::new(doc);
        tab.view
            .tex_cache
            .set_budget(self.preferences.texture_cache_bytes());
        tab
    }

    /// Commits an open transform, crop or stroke before the app moves to another tool or tab.
    fn commit_edit_session(&mut self, idx: usize) {
        if let Some(tab) = self.tabs.get_mut(idx) {
            self.editor.commit_edit_session(&mut tab.doc, &mut tab.view);
        }
    }

    fn clear_active_modals(&mut self) {
        // Dropping the filter dialog must not leave its document rendering proxy-resolution
        // previews; switching tabs ends the preview in every document.
        for tab in &mut self.tabs {
            tab.doc.end_filter_preview();
            tab.view.tex_cache.clear_filter_cache();
        }
        self.editor.clear_active_modals(None);
        self.export_dialog = None;
        self.save_for_web_dialog = None;
    }

    /// Drops keyboard focus from a closed dialog or stale text field so canvas shortcuts such as
    /// Ctrl+C/Ctrl+X/Ctrl+V start reaching the editor again.
    fn release_keyboard_focus(ctx: &egui::Context) {
        if let Some(id) = ctx.memory(|memory| memory.focused()) {
            ctx.memory_mut(|memory| memory.surrender_focus(id));
        }
    }

    /// True while a dialog owns the document. Global shortcuts must not edit the canvas behind
    /// one; a focused button in a dialog is not a text edit, so `text_edit_focused` alone is not
    /// enough.
    fn modal_open(&self) -> bool {
        self.new_doc_dialog.open
            || self.editor.modal_open()
            || self.export_dialog.is_some()
            || self.save_for_web_dialog.is_some()
            || self.about_open
            || self.system_info_open
            || self.update_dialog_open
            || self.preferences_dialog.open
            || self.close_guard.pending.is_some()
            || self.recovery_prompt.is_some()
    }

    fn close_tab(&mut self, idx: usize) {
        if let Some(idx) = close_tab_decision(&self.tabs, &mut self.close_guard, idx) {
            self.discard_tab(idx);
        }
    }

    /// Removes a tab without asking; callers must have confirmed any unsaved changes.
    fn discard_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return;
        }
        let snapshot_id = self.tabs.get(idx).map(|tab| tab.id);
        if let Some(id) = snapshot_id {
            self.recovery.remove_snapshot(id);
        }
        if let Some(previous) = self
            .tabs
            .get_mut(idx)
            .and_then(|tab| tab.snapshot_previous.take())
        {
            self.recovery.remove_snapshot_path(&previous);
        }
        // Closing takes the document away mid-edit: throw the session away instead of leaving a
        // half-applied preview in a tab that no longer exists.
        if let Some(tab) = self.tabs.get_mut(idx) {
            self.editor
                .discard_edit_session(&mut tab.doc, &mut tab.view);
        }
        self.tabs.remove(idx);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.clear_active_modals();
    }

    fn dirty_tab_names(&self) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|tab| tab.doc.history.is_modified())
            .map(|tab| tab.doc.name.clone())
            .collect()
    }

    fn tab_revisions(&self) -> Vec<(u64, u64)> {
        self.tabs
            .iter()
            .map(|tab| (tab.id, tab.doc.history.revision()))
            .collect()
    }

    /// Defers the already-approved close until the background write ends.
    fn defer_quit_for_write(&mut self) {
        self.close_guard.approve_quit();
        self.quit_tab_revisions = Some(self.tab_revisions());
        self.quit_when_idle = true;
    }

    /// Menu Quit and the window close button both come through here.
    fn request_quit(&mut self, ctx: &egui::Context) {
        if self.recovery_prompt.is_some() {
            return;
        }
        // A fresh Quit supersedes any close deferred behind a write; canceling this dialog must
        // also cancel that deferred quit.
        self.quit_when_idle = false;
        self.quit_tab_revisions = None;
        self.close_guard.window_close_approved = false;
        let dirty = self.dirty_tab_names();
        if self.close_guard.request_quit(&dirty) {
            self.quit_now(ctx);
        }
    }

    fn quit_now(&mut self, ctx: &egui::Context) {
        if self.recovery_prompt.is_some() {
            return;
        }
        if self.save_job.is_some() {
            // Let the write finish rather than tearing down its worker mid-encode.
            self.defer_quit_for_write();
            self.editor.status_message = Some("Finishing save…".to_string());
            return;
        }
        self.save_workspace_now(ctx);
        self.clean_exit = true;
        self.close_guard.approve_quit();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn handle_window_close(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if !close_requested {
            return;
        }
        if self.recovery_prompt.is_some() && !self.close_guard.window_close_approved {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            return;
        }
        // Confirm unsaved changes before deferring on a write; otherwise a close request while
        // a background save is running would silently discard edits made after its snapshot.
        let dirty = self.dirty_tab_names();
        if self
            .close_guard
            .intercept_window_close(close_requested, &dirty)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            return;
        }
        if self.save_job.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Some backends keep reporting the close request. Do not overwrite the revisions
            // approved for the first request with edits made while the write finishes.
            if !self.quit_when_idle {
                self.defer_quit_for_write();
            }
            return;
        }
        self.save_workspace_now(ctx);
        self.clean_exit = true;
    }

    /// Persists workspace choices that change outside a settings dialog. Values are compared
    /// before writing, so an idle frame performs no disk work. Continuously dragged values are
    /// collected by `autosave_preferences` instead of writing on every frame.
    fn persist_workspace(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        changed |= self.preferences.set_active_tool(self.editor.active_tool);
        changed |= self
            .preferences
            .set_right_dock_open(self.editor.right_dock_open);
        changed |= self.preferences.set_panels_hidden(self.panels_hidden);
        changed |= self.preferences.set_docks_hidden(self.docks_hidden);
        changed |= self
            .preferences
            .set_tool_strip_double_col(self.editor.tool_strip_double_col);
        changed |= self.preferences.set_dock_tabs(
            self.editor.right_dock_state.top_tab,
            self.editor.right_dock_state.mid_tab,
            self.editor.right_dock_state.bot_tab,
        );
        // A resize fires continuously; wait for it to settle before touching the settings file.
        if let Some(size) = current_window_size(ctx) {
            if self.preferences.window_size() == Some(size) {
                self.pending_window_size = None;
                self.window_size_changed_at = None;
            } else if self.pending_window_size != Some(size) {
                self.pending_window_size = Some(size);
                self.window_size_changed_at = Some(Instant::now());
            } else if self
                .window_size_changed_at
                .is_some_and(|changed_at| changed_at.elapsed() >= Duration::from_millis(400))
            {
                changed |= self.preferences.set_window_size(size);
                self.pending_window_size = None;
                self.window_size_changed_at = None;
            }
        }

        if changed {
            self.write_preferences();
        }
    }

    /// Writes preferences and records the debounced values as saved.
    fn write_preferences(&mut self) {
        self.preferences.save();
        self.persisted_creative = self.preferences.creative_defaults().clone();
        self.autosave_at = None;
    }

    fn flush_window_size(&mut self, ctx: &egui::Context) {
        if let Some(size) = current_window_size(ctx)
            && self.preferences.set_window_size(size)
        {
            self.preferences.save();
        }
        self.pending_window_size = None;
        self.window_size_changed_at = None;
    }

    fn save_workspace_now(&mut self, ctx: &egui::Context) {
        self.persist_workspace(ctx);
        self.flush_window_size(ctx);
        self.sync_creative_defaults();
        // Include anything the debounced autosave has not written yet.
        self.write_preferences();
        self.remember_saved_session();
    }

    /// Keeps the in-memory creative defaults current for new documents without disk I/O.
    fn sync_creative_defaults(&mut self) {
        // Compare before cloning: this runs every frame and most of them change nothing.
        if self.preferences.tool_options() != &self.editor.tool_opts {
            self.preferences
                .set_tool_options(self.editor.tool_opts.clone());
        }
        if self.preferences.recent_colors() != self.editor.recent_colors.as_slice() {
            *self.preferences.recent_colors_mut() = self.editor.recent_colors.clone();
        }
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.preferences
                .set_colors(tab.doc.foreground, tab.doc.background);
        }
    }

    /// Writes debounced preferences shortly after they change, so a crash or forced quit loses
    /// at most the last moment of edits instead of everything since the last clean exit.
    fn autosave_preferences(&mut self, ctx: &egui::Context) {
        self.sync_creative_defaults();

        let now = Instant::now();
        let creative_changed = self.preferences.creative_defaults() != &self.persisted_creative;
        if creative_changed {
            // Keep the first deadline so a long drag is still written instead of postponing the
            // save until the user lets go.
            schedule_autosave(&mut self.autosave_at, now);
        }
        match self.autosave_at {
            Some(due) if now >= due => self.write_preferences(),
            Some(due) => ctx.request_repaint_after(due.saturating_duration_since(now)),
            None => {}
        }
    }

    /// Writes the saved-document paths used by the optional next-startup reopen.
    fn remember_saved_session(&self) {
        let mut paths = Vec::new();
        for tab in &self.tabs {
            let Some(path) = &tab.path else {
                continue;
            };
            if !paths.contains(path) {
                paths.push(path.clone());
            }
        }
        let path = last_session_path();
        save_last_session(path.as_deref(), &paths);
    }

    fn try_reopen_last_session(&mut self) {
        if self.reopen_attempted || self.recovery_prompt.is_some() {
            return;
        }
        self.reopen_attempted = true;
        if !self.preferences.reopen_last_session() || !self.tabs.is_empty() {
            return;
        }

        let paths = load_last_session(last_session_path());
        let mut opened = 0usize;
        let mut skipped = 0usize;
        for path in paths {
            if !path.is_file() {
                skipped += 1;
                continue;
            }
            let before = self.tabs.len();
            self.open_path(&path, false);
            if self.tabs.len() > before {
                opened += 1;
            }
        }

        if opened > 0 {
            let documents = if opened == 1 { "document" } else { "documents" };
            self.editor.status_message = Some(if skipped == 0 {
                format!("Reopened {opened} saved {documents} from the last session")
            } else {
                let files = if skipped == 1 { "file" } else { "files" };
                format!("Reopened {opened} saved {documents}; skipped {skipped} missing {files}")
            });
        } else if skipped > 0 {
            let files = if skipped == 1 { "file" } else { "files" };
            self.editor.status_message = Some(format!(
                "Skipped {skipped} missing {files} from the last session"
            ));
        }
    }

    fn open_recent(&mut self, path: &Path) {
        if !path.is_file() {
            self.recent.forget(path);
            self.editor.status_message = Some(format!(
                "File no longer exists: {} (removed from Open Recent)",
                path.display()
            ));
            return;
        }
        let before = self.tabs.len();
        self.open_path(path, false);
        if self.tabs.len() == before && !path.is_file() {
            self.recent.forget(path);
        }
    }

    fn set_reopen_last_session(&mut self, enabled: bool) {
        if self.preferences.set_reopen_last_session(enabled) {
            self.preferences.save();
        }
        self.editor.status_message = Some(if enabled {
            "Saved documents will reopen when ImageBear starts".to_string()
        } else {
            "ImageBear will no longer reopen saved documents on startup".to_string()
        });
    }

    fn show_unsaved_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.close_guard.pending.clone() else {
            return;
        };
        let mut discard = false;
        let mut cancel = false;
        egui::Window::new("Unsaved Changes")
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .movable(true)
            .show(ctx, |ui| {
                match &pending {
                    PendingClose::Tab { name, .. } => {
                        ui.label(format!("“{name}” has unsaved changes."));
                        ui.weak("Closing it now will discard those changes.");
                    }
                    PendingClose::Quit { dirty } => {
                        let verb = if dirty.len() == 1 {
                            "document has"
                        } else {
                            "documents have"
                        };
                        ui.label(format!("{} {verb} unsaved changes.", dirty.len()));
                        for name in dirty.iter().take(5) {
                            ui.weak(format!("• {name}"));
                        }
                        if dirty.len() > 5 {
                            ui.weak(format!("…and {} more", dirty.len() - 5));
                        }
                        ui.weak("Quitting now will discard those changes.");
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let discard_label = if matches!(&pending, PendingClose::Tab { .. }) {
                        "Close Without Saving"
                    } else {
                        "Quit Without Saving"
                    };
                    if ui.button(discard_label).clicked() {
                        discard = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if discard {
            match pending {
                PendingClose::Tab { index, .. } => {
                    self.close_guard.take_pending();
                    self.discard_tab(index);
                }
                PendingClose::Quit { .. } => self.quit_now(ctx),
            }
        } else if cancel {
            self.close_guard.cancel();
        }
    }

    /// Offers to restore or discard snapshots left by an unclean exit.
    fn show_recovery_prompt(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.recovery_prompt.as_ref() else {
            return;
        };
        let count = pending.docs.len();
        let mut restore = false;
        let mut discard = false;
        egui::Window::new("Recovered Documents")
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .movable(true)
            .show(ctx, |ui| {
                let noun = if count == 1 { "snapshot" } else { "snapshots" };
                ui.label(format!(
                    "ImageBear found {count} autosave {noun} from an unclean exit."
                ));
                ui.weak(
                    "Your saved files were not changed. Restoring opens them as unsaved copies.",
                );
                ui.add_space(4.0);
                for recovered in pending.docs.iter().take(5) {
                    ui.label(format!("• {}", recovered.doc.name));
                }
                if count > 5 {
                    ui.weak(format!("…and {} more", count - 5));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Restore").clicked() {
                        restore = true;
                    }
                    if ui.button("Discard").clicked() {
                        discard = true;
                    }
                });
            });

        if restore {
            if let Some(pending) = self.recovery_prompt.take() {
                let count = pending.docs.len();
                for recovered in pending.docs {
                    let old_snapshot = recovered.path;
                    let mut doc = recovered.doc;
                    if !doc.name.ends_with(" (Recovered)") {
                        doc.name = format!("{} (Recovered)", doc.name);
                    }
                    let mut tab = self.make_tab(doc);
                    tab.path = None;
                    tab.format = None;
                    // Keep the old snapshot until a fresh one is written after the next edit.
                    // This avoids a synchronous full-document encode on the UI thread, and a
                    // crash before that snapshot still leaves the recovered work on disk.
                    tab.snapshot_revision = Some(tab.doc.history.revision());
                    tab.snapshot_previous = Some(old_snapshot);
                    tab.view.viewport.request_fit();
                    self.tabs.push(tab);
                }
                self.active_tab = self.tabs.len().saturating_sub(1);
                self.last_recovery_sweep = Instant::now();
                let noun = if count == 1 { "document" } else { "documents" };
                self.editor.status_message = Some(format!("Restored {count} recovered {noun}"));
            }
        } else if discard && let Some(pending) = self.recovery_prompt.take() {
            let count = pending.docs.len();
            self.recovery.clear_snapshots();
            let noun = if count == 1 { "snapshot" } else { "snapshots" };
            self.editor.status_message = Some(format!("Discarded {count} recovery {noun}"));
        }
    }

    /// Snapshots modified documents in the background, never writing to their saved files.
    fn autosave_recovery(&mut self, ctx: &egui::Context, now: Instant) {
        if self.tabs.is_empty() || self.recovery_prompt.is_some() || !self.recovery.enabled() {
            return;
        }
        let dirty = self.tabs.iter().any(|tab| tab.doc.history.is_modified());
        if !dirty {
            return;
        }
        let interval = Duration::from_secs(self.preferences.autosave_seconds() as u64);
        let since_last = now.saturating_duration_since(self.last_recovery_sweep);
        if since_last < interval {
            ctx.request_repaint_after(interval - since_last);
            return;
        }
        self.last_recovery_sweep = now;

        // Drop snapshots for documents that are no longer modified, unless a fresh snapshot for
        // that tab is still encoding and would otherwise be deleted out from under itself.
        for tab in &mut self.tabs {
            if tab.doc.history.is_modified()
                || self.recovery_jobs.iter().any(|job| job.tab_id == tab.id)
            {
                continue;
            }
            if tab.snapshot_revision.take().is_some() {
                self.recovery.remove_snapshot(tab.id);
            }
            if let Some(previous) = tab.snapshot_previous.take() {
                self.recovery.remove_snapshot_path(&previous);
            }
        }

        // Encode at most two snapshots at a time so a multi-tab session does not saturate disk.
        while self.recovery_jobs.len() < 2 {
            let candidate = self
                .tabs
                .iter()
                .find(|tab| {
                    tab.doc.history.is_modified()
                        && needs_recovery_snapshot(
                            tab.doc.history.revision(),
                            tab.snapshot_revision,
                        )
                        && !self.recovery_jobs.iter().any(|job| job.tab_id == tab.id)
                })
                .map(|tab| (tab.id, tab.doc.history.revision(), tab.doc.clone()));
            let Some((tab_id, revision, doc)) = candidate else {
                break;
            };
            let Some(path) = self.recovery.snapshot_path(tab_id) else {
                break;
            };
            match RecoveryJob::spawn(tab_id, revision, path, doc) {
                Ok(job) => self.recovery_jobs.push(job),
                Err(err) => {
                    self.editor.status_message = Some(format!("Recovery autosave failed: {err}"));
                    break;
                }
            }
        }
        ctx.request_repaint_after(interval);
    }

    fn next_untitled_name(&self) -> String {
        let mut n = self.tabs.len() + 1;
        loop {
            let name = format!("Untitled-{n}");
            if !self.tabs.iter().any(|t| t.doc.name == name) {
                return name;
            }
            n += 1;
        }
    }

    fn create_blank_document(&mut self, width: u32, height: u32) {
        let name = self.next_untitled_name();
        let mut doc = CanvasDoc::new_blank(
            name.as_str(),
            width.max(1),
            height.max(1),
            Some(ColorRgba8::WHITE),
        );
        doc.foreground = self.preferences.foreground();
        doc.background = self.preferences.background();
        let mut tab = self.make_tab(doc);
        tab.view.viewport.request_fit();
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.clear_active_modals();
        self.editor.status_message = Some(format!("Created {name} ({width}x{height})"));
    }

    fn open_new_document_dialog(&mut self) {
        // Probe the desktop clipboard when the dialog opens so its size and paste option are
        // immediately available instead of polling it every frame.
        self.refresh_clipboard_preview(true);
        self.new_doc_dialog.paste_clipboard = false;
        self.new_doc_dialog.open = true;
    }

    fn refresh_clipboard_preview(&mut self, force: bool) {
        if !force
            && self
                .clipboard_preview_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.clipboard_preview = Self::clipboard_image_rgba().map(|(w, h, _)| (w, h));
        self.clipboard_preview_at = Some(Instant::now());
    }

    fn clipboard_image_rgba() -> Option<(u32, u32, Vec<u8>)> {
        let bytes = Self::clipboard_image_bytes()?;
        decode_image_bytes_rgba(&bytes).ok()
    }

    /// Creates a canvas exactly the size of the clipboard image and pastes the image as its own
    /// editable layer. Used by the start page's "New from clipboard" option.
    fn create_document_from_clipboard(&mut self) {
        let Some((width, height, rgba)) = Self::clipboard_image_rgba() else {
            self.editor.status_message = Some(
                "Clipboard holds no image — copy an image (or install wl-clipboard) first"
                    .to_string(),
            );
            return;
        };
        let name = self.next_untitled_name();
        let mut doc = CanvasDoc::new_blank(name.as_str(), width, height, None);
        doc.foreground = self.preferences.foreground();
        doc.background = self.preferences.background();
        let Some(payload) = ImageClipboard::new("Clipboard", 0, 0, width, height, rgba)
            .map(|payload| payload.with_source_document(width, height))
        else {
            self.editor.status_message = Some("Clipboard image is empty".to_string());
            return;
        };
        let pasted = doc.paste_clipboard(&payload, PasteMode::Normal).is_some();
        let mut tab = self.make_tab(doc);
        tab.view.viewport.request_fit();
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.editor.clipboard = Some(payload);
        self.clear_active_modals();
        self.editor.status_message = Some(if pasted {
            format!("Created {name} ({width}x{height}) and pasted clipboard image")
        } else {
            format!("Created {name} ({width}x{height}); clipboard paste failed")
        });
    }

    /// Reads a PNG image off the desktop clipboard without pulling in a clipboard crate:
    /// `wl-paste` covers Wayland sessions, `xclip` covers X11 ones.
    fn clipboard_image_bytes() -> Option<Vec<u8>> {
        const CANDIDATES: [(&str, &[&str]); 2] = [
            ("wl-paste", &["--type", "image/png"]),
            (
                "xclip",
                &["-selection", "clipboard", "-t", "image/png", "-o"],
            ),
        ];
        for (cmd, args) in CANDIDATES {
            let Ok(out) = std::process::Command::new(cmd).args(args).output() else {
                continue;
            };
            if out.status.success() && !out.stdout.is_empty() {
                return Some(out.stdout);
            }
        }
        None
    }

    /// Publishes a copied payload as PNG on the desktop clipboard. `wl-copy` covers Wayland and
    /// `xclip` covers X11; failure only means other applications cannot see the copy.
    fn write_system_clipboard_image(payload: &ImageClipboard) -> bool {
        let Ok(png) = encode_png_rgba8(payload.width, payload.height, &payload.rgba) else {
            return false;
        };
        const CANDIDATES: [(&str, &[&str]); 2] = [
            ("wl-copy", &["--type", "image/png"]),
            (
                "xclip",
                &["-selection", "clipboard", "-t", "image/png", "-i"],
            ),
        ];
        for (cmd, args) in CANDIDATES {
            let Ok(mut child) = Command::new(cmd)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                continue;
            };
            let wrote = child
                .stdin
                .take()
                .is_some_and(|mut stdin| stdin.write_all(&png).is_ok());
            let succeeded = child.wait().is_ok_and(|status| status.success());
            if wrote && succeeded {
                return true;
            }
        }
        false
    }

    fn paste_clipboard_image(&mut self) {
        let Some(bytes) = Self::clipboard_image_bytes() else {
            self.editor.status_message = Some(
                "Clipboard holds no image — copy an image (or install wl-clipboard) first"
                    .to_string(),
            );
            return;
        };
        let (width, height, rgba) = match decode_image_bytes_rgba(&bytes) {
            Ok(decoded) => decoded,
            Err(err) => {
                self.editor.status_message = Some(format!("Clipboard paste failed: {err}"));
                return;
            }
        };
        match CanvasDoc::from_rgba_image("Clipboard", width, height, &rgba) {
            Ok(mut doc) => {
                doc.foreground = self.preferences.foreground();
                doc.background = self.preferences.background();
                let mut tab = self.make_tab(doc);
                tab.view.viewport.request_fit();
                self.tabs.push(tab);
                self.active_tab = self.tabs.len() - 1;
                self.clear_active_modals();
                self.editor.status_message =
                    Some(format!("Pasted {width}x{height} image from clipboard"));
            }
            Err(err) => self.editor.status_message = Some(format!("Clipboard paste failed: {err}")),
        }
    }

    /// Restarts this binary on the X11 backend (XWayland), where winit can deliver file drops,
    /// then closes this instance. Only reachable from the start page, so nothing is lost.
    fn relaunch_in_x11(&mut self, ctx: &egui::Context) {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(err) => {
                self.editor.status_message = Some(format!("Relaunch failed: {err}"));
                return;
            }
        };
        match std::process::Command::new(exe)
            .env(crate::BACKEND_ENV, "x11")
            .spawn()
        {
            Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(err) => self.editor.status_message = Some(format!("Relaunch failed: {err}")),
        }
    }

    /// File types that can be dropped onto a document as a layer.
    fn is_placeable(path: &Path) -> bool {
        matches!(
            path.extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some(
                "png"
                    | "jpg"
                    | "jpeg"
                    | "webp"
                    | "gif"
                    | "tif"
                    | "tiff"
                    | "bmp"
                    | "tga"
                    | "ico"
                    | "svg"
            )
        )
    }

    fn place_dropped_file(&mut self, path: &Path) {
        let is_svg = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let cur = self.cur_mut();
        let result = if is_svg {
            import_svg_layer_from_file(&mut cur.doc, path).map(|_| ())
        } else {
            editor_core::place_image_layer_from_file(&mut cur.doc, path).map(|_| ())
        };
        match result {
            Ok(()) => {
                let thumb_gen = self.cur().view.thumb_gen.saturating_add(1);
                self.cur_mut().view.thumb_gen = thumb_gen;
                self.clear_active_modals();
                self.editor.status_message = Some(format!("Placed {} as a layer", path.display()));
            }
            Err(err) => self.editor.status_message = Some(format!("Place failed: {err}")),
        }
    }

    /// Highlights the drop target while a file is dragged over the window.
    fn paint_drop_hint(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.raw.hovered_files.is_empty()) {
            return;
        }
        let canvas = self
            .tabs
            .get(self.active_tab)
            .map_or(egui::Rect::NOTHING, |t| t.view.viewport.canvas_rect());
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let (target, label) = if self.tabs.is_empty() {
            (ctx.content_rect(), "Drop to open as a new document")
        } else if pointer.is_some_and(|p| self.tab_bar_rect.contains(p)) {
            (self.tab_bar_rect, "Drop to open in a new tab")
        } else if canvas.is_positive() {
            (canvas, "Drop to place as a layer")
        } else {
            (ctx.content_rect(), "Drop to place as a layer")
        };

        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("imagebear_drop_hint"),
        ));
        painter.rect_stroke(
            target,
            egui::CornerRadius::same(2),
            egui::Stroke::new(2.0, THEME_ACCENT),
            egui::StrokeKind::Inside,
        );
        let galley = painter.layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(13.0),
            Color32::WHITE,
        );
        let chip = egui::Rect::from_center_size(
            egui::pos2(target.center().x, target.bottom() - 24.0),
            galley.size() + egui::vec2(18.0, 10.0),
        );
        painter.rect_filled(
            chip,
            egui::CornerRadius::same(4),
            Color32::from_black_alpha(205),
        );
        painter.rect_stroke(
            chip,
            egui::CornerRadius::same(4),
            egui::Stroke::new(1.0, THEME_ACCENT),
            egui::StrokeKind::Inside,
        );
        painter.galley(chip.center() - galley.size() * 0.5, galley, Color32::WHITE);
    }

    fn open_path(&mut self, path: &Path, place_svg_as_layer: bool) {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        if ext == "svg" && place_svg_as_layer {
            match import_svg_layer_from_file(&mut self.cur_mut().doc, path) {
                Ok(_) => {
                    self.cur_mut().view.thumb_gen += 1;
                    self.editor.status_message = Some(format!("Placed SVG {}", path.display()));
                }
                Err(err) => self.editor.status_message = Some(format!("Place SVG failed: {err}")),
            }
            return;
        }

        let res = match ext.as_str() {
            "psd" => load_psd_file(path),
            "rpsd" => load_rpsd_file(path),
            "svg" => open_svg_file(path),
            _ => load_image_file(path),
        };

        match res {
            Ok(mut doc) => {
                // Opening a file is the clean baseline: closing it right away must not prompt.
                doc.history.mark_saved();
                // Foreground/background are workspace colors, not file content, so an opened
                // document inherits the persisted pair instead of replacing it.
                doc.foreground = self.preferences.foreground();
                doc.background = self.preferences.background();
                if let Some(name) = path.file_name() {
                    doc.name = name.to_string_lossy().into_owned();
                }
                let mut tab = self.make_tab(doc);
                tab.path = Some(path.to_path_buf());
                tab.format = format_from_path(path);
                tab.view.viewport.request_fit();
                self.tabs.push(tab);
                self.active_tab = self.tabs.len() - 1;
                self.clear_active_modals();
                self.remember_folder(path);
                self.recent.remember(path);
                self.editor.status_message = Some(format!("Opened {}", path.display()));
            }
            Err(err) => {
                self.editor.status_message = Some(format!("Open failed: {err}"));
            }
        }
    }

    /// Applies the shared last folder to every open/save/export dialog.
    fn file_dialog(&self) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new();
        if let Some(folder) = self.preferences.last_folder() {
            dialog = dialog.set_directory(folder);
        }
        dialog
    }

    fn remember_folder(&mut self, path: &Path) {
        if self.preferences.remember_file_path(path) {
            self.preferences.save();
        }
    }

    /// Stops recording Actions and writes the recipe through a save dialog.
    ///
    /// A cancelled dialog or a failed write keeps the recording so the edits are not lost.
    fn stop_action_recording(&mut self) {
        let Some(recipe) = self.action_recipe.take() else {
            return;
        };
        if recipe.is_empty() {
            self.editor.status_message = Some("No actions were recorded".to_string());
            return;
        }
        let Some(path) = self
            .file_dialog()
            .set_file_name("actions.json")
            .add_filter("ImageBear actions", &["json"])
            .save_file()
        else {
            self.action_recipe = Some(recipe);
            return;
        };
        match recipe.save(&path) {
            Ok(()) => {
                self.remember_folder(&path);
                self.editor.status_message = Some(format!(
                    "Saved {} action(s) to {}",
                    recipe.len(),
                    path.display()
                ));
            }
            Err(err) => {
                self.action_recipe = Some(recipe);
                self.editor.status_message = Some(format!("Save actions failed: {err}"));
            }
        }
    }

    fn open_image_dialog(&mut self) {
        let Some(path) = self
            .file_dialog()
            .add_filter(
                "Images, GIF, WebP, PSD, RPSD & SVG",
                &[
                    "png", "jpg", "jpeg", "webp", "gif", "tif", "tiff", "bmp", "tga", "ico", "svg",
                    "psd", "rpsd",
                ],
            )
            .pick_file()
        else {
            return;
        };
        self.remember_folder(&path);
        self.open_path(&path, false);
    }

    fn place_svg_dialog(&mut self) {
        let Some(path) = self
            .file_dialog()
            .add_filter("SVG Vector", &["svg"])
            .pick_file()
        else {
            return;
        };
        self.remember_folder(&path);
        self.open_path(&path, true);
    }

    /// Ctrl+S: write straight to the remembered path, or ask for one on the first save.
    fn save_active(&mut self) {
        let Some(path) = self.cur().path.clone() else {
            self.save_active_as();
            return;
        };
        let Some(format) = self.cur().format else {
            self.save_active_as();
            return;
        };
        self.start_write(WriteKind::Save, &path, format);
    }

    /// Ctrl+Shift+S: choose a new path while keeping the document's current format.
    fn save_active_as(&mut self) {
        let format = self.cur().format.unwrap_or(ExportFormat::Rpsd);
        self.save_active_as_format(format);
    }

    /// Save As with an explicit default format, used by File > Save Layered .PSD.
    fn save_active_as_format(&mut self, default_format: ExportFormat) {
        let stem = Path::new(&self.cur().doc.name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Untitled")
            .to_string();
        let mut dialog = self.file_dialog();
        if let Some(folder) = self.cur().path.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(folder);
        }
        let dialog = dialog
            .set_file_name(format!("{stem}.{}", default_format.extension()))
            .add_filter(default_format.label(), &[default_format.extension()]);
        let Some(path) = dialog.save_file() else {
            return;
        };
        let Some(format) = format_from_path(&path).or_else(|| {
            if path.extension().is_none() {
                Some(default_format)
            } else {
                None
            }
        }) else {
            self.editor.status_message = Some(format!(
                "Unsupported save format: {} — use Export As to choose it",
                path.display()
            ));
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension(format.extension())
        } else {
            path
        };
        self.remember_folder(&path);
        self.start_write(WriteKind::Save, &path, format);
    }

    /// Starts a background save or export, or reports that one is already running.
    fn start_write(&mut self, kind: WriteKind, path: &Path, format: ExportFormat) {
        if self.save_job.is_some() {
            self.editor.status_message =
                Some("A save or export is already in progress".to_string());
            return;
        }
        let tab = self.cur();
        let doc = tab.doc.clone();
        let (verb, action) = if kind == WriteKind::Save {
            ("Saving", "save")
        } else {
            ("Exporting", "export")
        };
        match WriteJob::spawn(
            kind,
            tab.id,
            doc.history.revision(),
            doc,
            path.to_path_buf(),
            format,
        ) {
            Ok(job) => {
                self.save_job = Some(job);
                self.editor.status_message = Some(format!("{verb} {}…", path.display()));
            }
            Err(err) => {
                self.editor.status_message = Some(format!("Could not start {action}: {err}"))
            }
        }
    }

    /// Applies finished background writes and keeps repainting while one is running.
    fn poll_background(&mut self, ctx: &egui::Context) {
        if let Some(job) = self.save_job.as_ref() {
            if let Some(result) = job.poll() {
                let job = self.save_job.take().expect("checked above");
                self.finish_write(job, result);
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }

        let jobs = std::mem::take(&mut self.recovery_jobs);
        for job in jobs {
            match job.poll() {
                Some(result) => self.finish_recovery(job, result),
                None => self.recovery_jobs.push(job),
            }
        }

        if self.quit_when_idle && self.save_job.is_none() {
            self.quit_when_idle = false;
            let unchanged = self
                .quit_tab_revisions
                .take()
                .is_none_or(|revisions| revisions == self.tab_revisions());
            if unchanged {
                // No edits arrived while the write finished; the approved quit is still current.
                self.quit_now(ctx);
            } else {
                // Edits made during the deferred close were never confirmed.
                self.close_guard.window_close_approved = false;
                self.request_quit(ctx);
            }
        }
    }

    fn finish_write(&mut self, job: WriteJob, result: Result<(), String>) {
        match result {
            Ok(()) => {
                let mut saved_current_revision = false;
                if job.kind == WriteKind::Save
                    && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == job.tab_id)
                {
                    // A save taken before the latest edits must not clear the dirty marker or
                    // delete the recovery snapshot that still covers those newer edits.
                    let unchanged = tab.doc.history.revision() == job.revision;
                    tab.path = Some(job.path.clone());
                    tab.format = Some(job.format);
                    if let Some(name) = job.path.file_name() {
                        tab.doc.name = name.to_string_lossy().into_owned();
                    }
                    if unchanged {
                        tab.doc.history.mark_saved();
                        tab.snapshot_revision = None;
                        saved_current_revision = true;
                        if let Some(previous) = tab.snapshot_previous.take() {
                            self.recovery.remove_snapshot_path(&previous);
                        }
                    }
                }
                if job.kind == WriteKind::Save && saved_current_revision {
                    self.recovery.remove_snapshot(job.tab_id);
                }
                self.remember_folder(&job.path);
                self.recent.remember(&job.path);
                let verb = if job.kind == WriteKind::Save {
                    "Saved"
                } else {
                    "Exported"
                };
                self.editor.status_message = Some(format!("{verb} {}", job.path.display()));
            }
            Err(err) => {
                // A failed Save is not a safe moment to honor a pending quit, and an approval
                // must not outlive it and silently skip the next close confirmation.
                if job.kind == WriteKind::Save {
                    self.quit_when_idle = false;
                    self.quit_tab_revisions = None;
                    self.close_guard.window_close_approved = false;
                }
                let verb = if job.kind == WriteKind::Save {
                    "Save"
                } else {
                    "Export"
                };
                self.editor.status_message = Some(format!("{verb} failed: {err}"));
            }
        }
    }

    fn finish_recovery(&mut self, job: RecoveryJob, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == job.tab_id) {
                    if tab.doc.history.is_modified() {
                        tab.snapshot_revision = Some(job.revision);
                        // The fresh snapshot supersedes the restored previous-session file.
                        if let Some(previous) = tab.snapshot_previous.take() {
                            self.recovery.remove_snapshot_path(&previous);
                        }
                    } else {
                        tab.snapshot_revision = None;
                        self.recovery.remove_snapshot_path(&job.path);
                        if let Some(previous) = tab.snapshot_previous.take() {
                            self.recovery.remove_snapshot_path(&previous);
                        }
                    }
                } else {
                    self.recovery.remove_snapshot_path(&job.path);
                }
            }
            Err(err) => {
                self.editor.status_message = Some(format!("Recovery autosave failed: {err}"))
            }
        }
    }

    fn export_svg_dialog(&mut self) {
        let default_name = format!("{}.svg", self.cur().doc.name.trim_end_matches(".svg"));
        let Some(path) = self
            .file_dialog()
            .set_file_name(default_name)
            .add_filter("SVG Vector", &["svg"])
            .save_file()
        else {
            return;
        };
        self.remember_folder(&path);
        self.start_write(WriteKind::Export, &path, ExportFormat::Svg);
    }

    fn export_png_dialog(&mut self) {
        let default_name = format!("{}.png", self.cur().doc.name.trim_end_matches(".png"));
        let Some(path) = self
            .file_dialog()
            .set_file_name(default_name)
            .add_filter("PNG Image", &["png"])
            .save_file()
        else {
            return;
        };
        self.remember_folder(&path);
        self.start_write(WriteKind::Export, &path, ExportFormat::Png);
    }

    fn export_pdf_dialog(&mut self) {
        let default_name = format!("{}.pdf", self.cur().doc.name.trim_end_matches(".pdf"));
        let Some(path) = self
            .file_dialog()
            .set_file_name(default_name)
            .add_filter("PDF Document", &["pdf"])
            .save_file()
        else {
            return;
        };
        self.remember_folder(&path);
        self.start_write(WriteKind::Pdf, &path, ExportFormat::Png);
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) -> bool {
        let allow_shortcuts = !self.modal_open();
        let active_idx = self.active_tab.min(self.tabs.len() - 1);
        let outcome = {
            let tab = &mut self.tabs[active_idx];
            self.editor
                .handle_shortcuts(ctx, &mut tab.doc, &mut tab.view, allow_shortcuts, true)
        };
        if let Some(step) = outcome.recorded_step {
            record_action_step(&mut self.action_recipe, step);
        }
        if outcome.trigger_preferences {
            self.preferences_dialog.open = true;
        }
        if outcome.trigger_screen_mode {
            self.cycle_screen_mode(ctx);
        }
        if outcome.trigger_toggle_panels {
            self.panels_hidden = !self.panels_hidden;
            self.editor.status_message = Some(
                if self.panels_hidden {
                    "Panels hidden - press Tab to show them"
                } else {
                    "Panels shown"
                }
                .to_string(),
            );
        }
        if outcome.trigger_toggle_docks {
            self.docks_hidden = !self.docks_hidden;
            self.editor.status_message = Some(
                if self.docks_hidden {
                    "Dock panels hidden - press Shift+Tab to show them"
                } else {
                    "Dock panels shown"
                }
                .to_string(),
            );
        }
        if outcome.trigger_close_tab {
            self.close_tab(self.active_tab);
        }
        if outcome.trigger_cycle_tab && self.tabs.len() > 1 {
            self.commit_edit_session(self.active_tab);
            self.active_tab = (self.active_tab + 1) % self.tabs.len();
            self.clear_active_modals();
        }
        if outcome.trigger_new {
            self.open_new_document_dialog();
        }
        if outcome.trigger_open {
            self.open_image_dialog();
        }
        if outcome.trigger_save {
            self.save_active();
        }
        if outcome.trigger_save_as {
            self.save_active_as();
        }
        if outcome.trigger_save_for_web {
            self.save_for_web_dialog = Some(SaveForWebDialog::open(&self.cur().doc));
        }
        outcome.space_held
    }

    fn cycle_screen_mode(&mut self, ctx: &egui::Context) {
        self.screen_mode = self.screen_mode.next();
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(
            self.screen_mode.fullscreen(),
        ));
        self.editor.status_message = Some(format!(
            "{} - press F for the next screen mode",
            self.screen_mode.label()
        ));
    }

    fn show_new_document_modal(&mut self, ctx: &egui::Context) {
        if !self.new_doc_dialog.open {
            return;
        }
        let mut open = self.new_doc_dialog.open;
        let mut create_clicked = false;
        let mut cancel_clicked = false;
        let clipboard_size = self.clipboard_preview;

        egui::Window::new("New Document")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .movable(true)
            .show(ctx, |ui| {
                egui::Grid::new("new_doc_grid")
                    .num_columns(2)
                    .spacing([10.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Name:");
                        ui.text_edit_singleline(&mut self.new_doc_dialog.name);
                        ui.end_row();

                        ui.label("Clipboard:");
                        ui.horizontal(|ui| {
                            if let Some((clip_w, clip_h)) = clipboard_size {
                                if ui
                                    .button(format!("Use size {clip_w} × {clip_h}"))
                                    .on_hover_text("Set Width and Height from the clipboard image")
                                    .clicked()
                                {
                                    let d = &mut self.new_doc_dialog;
                                    d.unit = DocUnit::Pixels;
                                    d.width = clip_w as f32;
                                    d.height = clip_h as f32;
                                    d.paste_clipboard = true;
                                }
                            } else {
                                ui.weak("No image found");
                            }
                            ui.add_enabled(
                                clipboard_size.is_some(),
                                egui::Checkbox::new(
                                    &mut self.new_doc_dialog.paste_clipboard,
                                    "Paste image after creating",
                                ),
                            );
                        });
                        ui.end_row();

                        ui.label("Measured in:");
                        let mut unit = self.new_doc_dialog.unit;
                        egui::ComboBox::from_id_salt("new_doc_unit")
                            .selected_text(unit.label())
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for option in DocUnit::ALL {
                                    ui.selectable_value(&mut unit, option, option.label());
                                }
                            });
                        if unit != self.new_doc_dialog.unit {
                            // Keep the physical size: only the displayed numbers change.
                            let d = &mut self.new_doc_dialog;
                            let w_px = d.unit.to_px(d.width, d.dpi);
                            let h_px = d.unit.to_px(d.height, d.dpi);
                            d.width = unit.px_to_unit(w_px, d.dpi);
                            d.height = unit.px_to_unit(h_px, d.dpi);
                            d.unit = unit;
                        }
                        ui.end_row();

                        ui.label("Width:");
                        ui.horizontal(|ui| {
                            let d = &mut self.new_doc_dialog;
                            let pixels = d.unit == DocUnit::Pixels;
                            ui.add(
                                egui::DragValue::new(&mut d.width)
                                    .speed(if pixels { 1.0 } else { 0.02 })
                                    .max_decimals(if pixels { 0 } else { 2 })
                                    .range(0.01..=1_000_000.0),
                            );
                            ui.label(d.unit.short());
                        });
                        ui.end_row();

                        ui.label("Height:");
                        ui.horizontal(|ui| {
                            let d = &mut self.new_doc_dialog;
                            let pixels = d.unit == DocUnit::Pixels;
                            ui.add(
                                egui::DragValue::new(&mut d.height)
                                    .speed(if pixels { 1.0 } else { 0.02 })
                                    .max_decimals(if pixels { 0 } else { 2 })
                                    .range(0.01..=1_000_000.0),
                            );
                            ui.label(d.unit.short());
                        });
                        ui.end_row();

                        ui.label("Resolution (DPI):");
                        ui.add(
                            egui::DragValue::new(&mut self.new_doc_dialog.dpi).range(1.0..=1200.0),
                        );
                        ui.end_row();

                        ui.label("Background:");
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut self.new_doc_dialog.fill,
                                BackgroundFill::White,
                                "White",
                            );
                            ui.selectable_value(
                                &mut self.new_doc_dialog.fill,
                                BackgroundFill::Transparent,
                                "Transparent",
                            );
                            ui.selectable_value(
                                &mut self.new_doc_dialog.fill,
                                BackgroundFill::Black,
                                "Black",
                            );
                        });
                        ui.end_row();
                    });

                let d = &self.new_doc_dialog;
                let px_w = d.unit.to_px(d.width, d.dpi).round().clamp(1.0, 16384.0) as u32;
                let px_h = d.unit.to_px(d.height, d.dpi).round().clamp(1.0, 16384.0) as u32;
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!("= {px_w} × {px_h} px at {:.0} DPI", d.dpi))
                        .small()
                        .color(THEME_TEXT_MUTED),
                );

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Create").clicked() {
                        create_clicked = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if create_clicked {
            let paste_clipboard = self.new_doc_dialog.paste_clipboard;
            let fill = match self.new_doc_dialog.fill {
                BackgroundFill::White => Some(ColorRgba8::WHITE),
                BackgroundFill::Transparent => None,
                BackgroundFill::Black => Some(ColorRgba8::BLACK),
            };
            let dialog = &self.new_doc_dialog;
            let width = dialog
                .unit
                .to_px(dialog.width, dialog.dpi)
                .round()
                .clamp(1.0, 16384.0) as u32;
            let height = dialog
                .unit
                .to_px(dialog.height, dialog.dpi)
                .round()
                .clamp(1.0, 16384.0) as u32;
            let mut doc = CanvasDoc::new_blank(dialog.name.trim(), width, height, fill);
            doc.dpi = dialog.dpi;
            doc.foreground = self.preferences.foreground();
            doc.background = self.preferences.background();
            let mut pasted_clipboard = false;
            let mut clipboard_payload = None;
            if paste_clipboard
                && let Some((clip_w, clip_h, rgba)) = Self::clipboard_image_rgba()
                && let Some(payload) = ImageClipboard::centered(
                    "Clipboard",
                    doc.width,
                    doc.height,
                    clip_w,
                    clip_h,
                    rgba,
                )
            {
                pasted_clipboard = doc.paste_clipboard(&payload, PasteMode::Normal).is_some();
                clipboard_payload = Some(payload);
            }
            let mut tab = self.make_tab(doc);
            tab.view.viewport.request_fit();
            self.tabs.push(tab);
            self.active_tab = self.tabs.len() - 1;
            if clipboard_payload.is_some() {
                self.editor.clipboard = clipboard_payload;
            }
            self.clear_active_modals();
            self.editor.status_message = Some(if paste_clipboard {
                if pasted_clipboard {
                    format!(
                        "Created {} ({}x{}) and pasted clipboard image",
                        self.cur().doc.name,
                        self.cur().doc.width,
                        self.cur().doc.height
                    )
                } else {
                    format!(
                        "Created {} ({}x{}); clipboard paste failed",
                        self.cur().doc.name,
                        self.cur().doc.width,
                        self.cur().doc.height
                    )
                }
            } else {
                format!(
                    "Created {} ({}x{})",
                    self.cur().doc.name,
                    self.cur().doc.width,
                    self.cur().doc.height
                )
            });
            self.new_doc_dialog.open = false;
        } else if cancel_clicked || !open {
            self.new_doc_dialog.open = false;
        }
        if !self.new_doc_dialog.open {
            Self::release_keyboard_focus(ctx);
        }
    }

    fn show_preferences_window(&mut self, ctx: &egui::Context) {
        let changed =
            show_preferences_modal(ctx, &mut self.preferences, &mut self.preferences_dialog);
        if !changed.any() {
            return;
        }
        self.editor.shortcuts = self.preferences.shortcuts().clone();
        if changed.history {
            let states = self.preferences.history_states();
            let bytes = self.preferences.history_memory_bytes();
            for tab in &mut self.tabs {
                tab.doc.history.set_max_entries(states);
                tab.doc.history.set_max_bytes(bytes);
            }
        }
        if changed.texture_cache {
            let bytes = self.preferences.texture_cache_bytes();
            for tab in &mut self.tabs {
                tab.view.tex_cache.set_budget(bytes);
            }
        }
        if changed.appearance {
            let scale = self.preferences.ui_scale().unwrap_or(self.ui_scale);
            ctx.set_zoom_factor(scale);
        }
        self.preferences.save();
    }

    fn system_info_text(&self) -> String {
        let mut out = format!(
            "ImageBear {}\n{}/{} ({} build)\nBackend: {}\nFile drops: {}\nUI scale: {:.2}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
            if self.file_drops_available {
                "X11/native"
            } else {
                "Wayland"
            },
            if self.file_drops_available {
                "available"
            } else {
                "unavailable (set IMAGEBEAR_BACKEND=x11)"
            },
            self.ui_scale,
        );
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let doc = &tab.doc;
            out.push_str(&format!(
                "\nDocument: {} ({}x{}, {:.0} DPI, {} layers)\nHistory: {} states, {:.1} MB / {} MB\nTiles: {} allocated, {} cached, cache {:.1} MB\n",
                doc.name,
                doc.width,
                doc.height,
                doc.dpi,
                doc.layers.len(),
                doc.history.entries().len(),
                doc.history.memory_bytes() as f64 / (1024.0 * 1024.0),
                doc.history.max_bytes() / (1024 * 1024),
                doc.total_allocated_tiles(),
                tab.view.tex_cache.cached_tile_count(),
                tab.view.tex_cache.memory_bytes() as f64 / (1024.0 * 1024.0),
            ));
        }
        out
    }

    fn show_system_info_modal(&mut self, ctx: &egui::Context) {
        if !self.system_info_open {
            return;
        }
        let text = self.system_info_text();
        let mut open = self.system_info_open;
        let mut close = false;
        egui::Window::new("System Info")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .movable(true)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&text).monospace())
                                .wrap()
                                .selectable(true),
                        );
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Copy to clipboard").clicked() {
                        ctx.copy_text(text.clone());
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if close || !open {
            self.system_info_open = false;
        }
    }

    /// Runs the startup check when the user opted in and a day has passed since the last one.
    fn consider_startup_update_check(&mut self) {
        if self.startup_update_considered {
            return;
        }
        self.startup_update_considered = true;
        if !self.preferences.check_updates_on_start() {
            return;
        }
        let now = now_unix();
        if !startup_check_due(self.preferences.last_update_check(), now) {
            return;
        }
        // Record the attempt before the request, so an unreachable GitHub waits out the day too
        // rather than retrying on every launch.
        self.preferences.set_last_update_check(now);
        self.preferences.save();
        self.start_update_check(true);
    }

    /// Starts a release check; `quiet` checks started at startup only speak up for a new release.
    fn start_update_check(&mut self, quiet: bool) {
        if self.update_check.is_some() {
            return;
        }
        self.update_check = Some(UpdateCheck::start());
        self.update_check_quiet = quiet;
        if !quiet {
            self.update_status = None;
            self.editor.status_message = Some("Checking for updates...".to_string());
        }
    }

    /// Collects a finished release check without blocking the frame.
    fn poll_update_check(&mut self, ctx: &egui::Context) {
        let Some(check) = &self.update_check else {
            return;
        };
        let Some(status) = check.poll() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
            return;
        };
        self.update_check = None;
        let quiet = std::mem::take(&mut self.update_check_quiet);
        self.editor.status_message = Some(match &status {
            UpdateStatus::UpToDate { latest, .. } => {
                format!("ImageBear {latest} is the latest release.")
            }
            UpdateStatus::Available { latest, .. } => {
                format!("ImageBear {latest} is available.")
            }
            UpdateStatus::Failed { message } => format!("Update check failed: {message}"),
        });
        // A quiet startup check only interrupts the user when there is something to install.
        if !quiet || matches!(status, UpdateStatus::Available { .. }) {
            self.update_dialog_open = true;
        }
        self.update_status = Some(status);
    }

    fn show_update_modal(&mut self, ctx: &egui::Context) {
        if !self.update_dialog_open {
            return;
        }
        let checking = self.update_check.is_some();
        let mut open = self.update_dialog_open;
        let mut close_clicked = false;
        egui::Window::new("Check for Updates")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .movable(true)
            .show(ctx, |ui| {
                match &self.update_status {
                    Some(UpdateStatus::Available {
                        current,
                        latest,
                        url,
                    }) => {
                        ui.heading(format!("ImageBear {latest} is available"));
                        ui.label(format!("You are running {current}."));
                        ui.add_space(4.0);
                        ui.label("Download it from the releases page:");
                        ui.hyperlink_to(url.as_str(), url.as_str());
                    }
                    Some(UpdateStatus::UpToDate { current, latest }) => {
                        ui.heading("You are up to date");
                        ui.label(format!(
                            "ImageBear {current} is the latest release (GitHub lists {latest})."
                        ));
                    }
                    Some(UpdateStatus::Failed { message }) => {
                        ui.heading("The update check did not finish");
                        ui.label(message);
                        ui.add_space(4.0);
                        ui.weak("Check your connection, or open the releases page yourself.");
                        ui.hyperlink_to(
                            "Releases page",
                            "https://github.com/Aureustaur/ImageBear/releases",
                        );
                    }
                    None => {
                        ui.label("Asking GitHub for the latest release...");
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!checking, egui::Button::new("Check again"))
                        .clicked()
                    {
                        self.start_update_check(false);
                    }
                    if ui.button("Close").clicked() {
                        close_clicked = true;
                    }
                });
            });
        if close_clicked || !open {
            self.update_dialog_open = false;
        }
    }

    fn show_about_modal(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        let mut open = self.about_open;
        let mut close_clicked = false;
        egui::Window::new("About ImageBear")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .movable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(icon) = &self.app_icon {
                        ui.add(egui::Image::new((icon.id(), egui::vec2(64.0, 64.0))));
                    }
                    ui.vertical(|ui| {
                        ui.heading("ImageBear");
                        ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                        ui.add_space(4.0);
                        ui.label("Completely local raster and vector image editing in Rust.");
                        ui.weak(
                            "No account, no AI, no nonsense — no telemetry, and no network use unless you ask it to check for updates.",
                        );
                    });
                });
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                egui::Grid::new("about_details")
                    .num_columns(2)
                    .spacing([18.0, 4.0])
                    .show(ui, |ui| {
                        ui.weak("Build");
                        ui.label(if cfg!(debug_assertions) {
                            "Debug"
                        } else {
                            "Release"
                        });
                        ui.end_row();

                        ui.weak("Commit");
                        let commit = option_env!("IMAGEBEAR_GIT_COMMIT").unwrap_or("");
                        if commit.is_empty() {
                            ui.label("unknown, built without git metadata");
                        } else {
                            ui.horizontal(|ui| {
                                ui.hyperlink_to(
                                    commit,
                                    format!(
                                        "https://github.com/Aureustaur/ImageBear/commit/{commit}"
                                    ),
                                );
                                if option_env!("IMAGEBEAR_GIT_DIRTY") == Some("1") {
                                    ui.weak("with local changes");
                                }
                            });
                        }
                        ui.end_row();

                        ui.weak("Built");
                        ui.label(option_env!("IMAGEBEAR_BUILD_DATE").unwrap_or("unknown"));
                        ui.end_row();

                        ui.weak("Platform");
                        ui.label(format!(
                            "{} {}",
                            std::env::consts::OS,
                            std::env::consts::ARCH
                        ));
                        ui.end_row();

                        ui.weak("Built with");
                        ui.label("Rust, egui and eframe");
                        ui.end_row();

                        ui.weak("License");
                        ui.horizontal(|ui| {
                            ui.label("Apache-2.0");
                            ui.hyperlink_to(
                                "read it",
                                "https://github.com/Aureustaur/ImageBear/blob/main/LICENSE",
                            );
                        });
                        ui.end_row();

                        ui.weak("Source");
                        ui.hyperlink_to(
                            "github.com/Aureustaur/ImageBear",
                            "https://github.com/Aureustaur/ImageBear",
                        );
                        ui.end_row();

                        ui.weak("Releases");
                        ui.hyperlink_to(
                            "github.com/Aureustaur/ImageBear/releases",
                            "https://github.com/Aureustaur/ImageBear/releases",
                        );
                        ui.end_row();

                        ui.weak("Issues");
                        ui.hyperlink_to(
                            "github.com/Aureustaur/ImageBear/issues",
                            "https://github.com/Aureustaur/ImageBear/issues",
                        );
                        ui.end_row();
                    });
                if !self.file_drops_available {
                    ui.add_space(6.0);
                    ui.weak(format!(
                        "File drag & drop needs {}=x11 on Wayland.",
                        crate::BACKEND_ENV
                    ));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Close").clicked() {
                        close_clicked = true;
                    }
                });
            });
        if close_clicked || !open {
            self.about_open = false;
        }
    }
}

impl Drop for ImageBearApp {
    fn drop(&mut self) {
        // A confirmed clean exit removes the marker and snapshots. A crash, panic, or kill
        // leaves the marker behind so the next startup can offer recovery instead.
        if self.clean_exit {
            self.recovery.end_session_clean();
        }
    }
}

impl eframe::App for ImageBearApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let pal = palette(self.brightness);
        self.poll_background(&ctx);
        self.poll_update_check(&ctx);
        self.consider_startup_update_check();
        self.handle_window_close(&ctx);
        self.show_recovery_prompt(&ctx);
        if self.recovery_prompt.is_some() {
            return;
        }
        if !self.pending_initial_files.is_empty() {
            let files = std::mem::take(&mut self.pending_initial_files);
            for path in files {
                self.open_path(&path, false);
            }
        }
        self.try_reopen_last_session();
        self.persist_workspace(&ctx);

        // Editor-style drops: on the tab bar (or with nothing open) a file becomes a new
        // tab, anywhere else it is placed into the active document as a layer.
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            let drop_pos = ctx.input(|i| i.pointer.latest_pos());
            let on_tab_bar = drop_pos.is_some_and(|p| self.tab_bar_rect.contains(p));
            for df in dropped {
                let path = df.path();
                if self.tabs.is_empty() || on_tab_bar || !Self::is_placeable(path) {
                    self.open_path(path, false);
                } else {
                    self.place_dropped_file(path);
                }
            }
        }

        // Start page: no document is open yet, so the editor chrome is not shown.
        if self.tabs.is_empty() {
            self.refresh_clipboard_preview(false);
            let action = show_welcome_page(
                ui,
                self.app_icon.as_ref(),
                self.editor.status_message.as_deref(),
                self.clipboard_preview,
                self.file_drops_available,
                self.x11_available,
                self.recent.paths(),
                self.preferences.reopen_last_session(),
            );
            match action {
                WelcomeAction::None => {}
                WelcomeAction::New(width, height) => self.create_blank_document(width, height),
                WelcomeAction::NewCustom => self.open_new_document_dialog(),
                WelcomeAction::NewFromClipboard => self.create_document_from_clipboard(),
                WelcomeAction::OpenFile => self.open_image_dialog(),
                WelcomeAction::OpenRecent(index) => {
                    if let Some(path) = self.recent.paths().get(index).cloned() {
                        self.open_recent(&path);
                    }
                }
                WelcomeAction::SetReopenLastSession(enabled) => {
                    self.set_reopen_last_session(enabled);
                }
                WelcomeAction::PasteClipboard => self.paste_clipboard_image(),
                WelcomeAction::RelaunchX11 => self.relaunch_in_x11(&ctx),
            }
            self.show_new_document_modal(&ctx);
            if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::K)) {
                self.preferences_dialog.open = true;
            }
            self.show_preferences_window(&ctx);
            self.show_system_info_modal(&ctx);
            self.show_update_modal(&ctx);
            self.paint_drop_hint(&ctx);
            self.autosave_preferences(&ctx);
            return;
        }

        let space_held = self.handle_shortcuts(&ctx);
        let all_panels_hidden = self.panels_hidden || self.screen_mode == ScreenMode::FullScreen;
        let dock_panels_hidden = all_panels_hidden || self.docks_hidden;

        // Track changes on active tab so Layer & Navigator thumbnails stay fresh without idle work.
        {
            let cur = self.cur_mut();
            cur.view.sync_thumbnails(&ctx, &cur.doc);
        }

        self.autosave_recovery(&ctx, Instant::now());

        // 1. Top Frameless Menu Bar
        let mut menu_action = MenuAction::None;
        let bar_frame = egui::Frame::NONE
            .fill(pal.bar_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .inner_margin(egui::Margin::symmetric(10, 4));
        let has_style_clipboard = self.editor.style_clipboard.is_some();
        let last_filter = self.editor.last_filter;
        if !self.screen_mode.hides_menu() {
            egui::Panel::top("menu_bar")
                .frame(bar_frame)
                .show(ui, |ui| {
                    let dock_open = &mut self.editor.right_dock_open;
                    let brightness = self.brightness;
                    let cur = &mut self.tabs[self.active_tab];
                    menu_action = show_menu_bar(
                        ui,
                        &mut cur.doc,
                        &mut cur.view.viewport,
                        dock_open,
                        &mut cur.timeline_state.open,
                        brightness,
                        last_filter,
                        self.ui_scale,
                        self.recent.paths(),
                        self.preferences.reopen_last_session(),
                        self.preferences.shortcuts(),
                        has_style_clipboard,
                        self.action_recipe.as_ref().map(Recipe::len),
                    );
                });
        }

        match menu_action {
            MenuAction::None => {}
            MenuAction::Editor(action) => {
                let outcome = {
                    let cur = &mut self.tabs[self.active_tab];
                    self.editor
                        .apply_menu_action(&mut cur.doc, &mut cur.view, action)
                };
                if let Some(step) = outcome.recorded_step {
                    record_action_step(&mut self.action_recipe, step);
                }
                if outcome.open_preferences {
                    self.preferences_dialog.open = true;
                }
                if outcome.duplicate_document {
                    let mut doc = self.cur().doc.clone();
                    doc.name = format!("{} copy", doc.name);
                    doc.history = Default::default();
                    doc.dirty.mark_full();
                    let mut tab = self.make_tab(doc);
                    tab.view.viewport.request_fit();
                    self.tabs.push(tab);
                    self.active_tab = self.tabs.len() - 1;
                    self.clear_active_modals();
                    self.editor.status_message = Some("Duplicated document".to_string());
                }
            }
            MenuAction::ShowNewDocDialog => self.open_new_document_dialog(),
            MenuAction::OpenImage => self.open_image_dialog(),
            MenuAction::OpenRecent(index) => {
                if let Some(path) = self.recent.paths().get(index).cloned() {
                    self.open_recent(&path);
                }
            }
            MenuAction::SetReopenLastSession(enabled) => {
                self.set_reopen_last_session(enabled);
            }
            MenuAction::PlaceSvg => self.place_svg_dialog(),
            MenuAction::Save => self.save_active(),
            MenuAction::SaveAs => self.save_active_as(),
            MenuAction::SavePsdAs => self.save_active_as_format(ExportFormat::Psd),
            MenuAction::ShowSaveForWeb => {
                self.save_for_web_dialog = Some(SaveForWebDialog::open(&self.cur().doc));
            }
            MenuAction::ShowExportDialog => {
                self.export_dialog = Some(ExportDialog::open(
                    &self.cur().doc,
                    self.preferences.export_options(),
                ));
            }
            MenuAction::ExportPng => self.export_png_dialog(),
            MenuAction::ExportPdf => self.export_pdf_dialog(),
            MenuAction::ExportSvg => self.export_svg_dialog(),
            MenuAction::StartActionRecording => {
                self.action_recipe = Some(Recipe::new());
                self.editor.status_message = Some(
                    "Recording actions. Image Size, Rotate/Flip Canvas, a destructive Adjustment or a Filter are recorded; stop from File to save the recipe."
                        .to_string(),
                );
            }
            MenuAction::StopActionRecording => self.stop_action_recording(),
            MenuAction::CycleScreenMode => self.cycle_screen_mode(&ctx),
            MenuAction::SetTheme(b) => {
                self.brightness = b;
                apply_theme(&ctx, b);
            }
            MenuAction::SetUiScale(scale) => {
                self.ui_scale = scale.clamp(0.75, 2.0);
                ctx.set_zoom_factor(self.ui_scale);
                if self.preferences.set_ui_scale(Some(self.ui_scale)) {
                    self.preferences.save();
                }
            }
            MenuAction::CheckForUpdates => self.start_update_check(false),
            MenuAction::ShowSystemInfo => self.system_info_open = true,
            MenuAction::ShowAboutDialog => self.about_open = true,
            MenuAction::Quit => self.request_quit(&ctx),
        }

        // 2. Top Context-Sensitive Options Bar
        let mut opt_action = OptionsBarAction::None;
        let opts_frame = egui::Frame::NONE
            .fill(pal.panel_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .inner_margin(egui::Margin::symmetric(6, 3));
        if !all_panels_hidden {
            egui::Panel::top("options_bar")
                .frame(opts_frame)
                .show(ui, |ui| {
                    let cur = &mut self.tabs[self.active_tab];
                    opt_action = self.editor.show_options_bar_with_tail(
                        ui,
                        &mut cur.doc,
                        &mut cur.view,
                        |_| {},
                    );
                });
        }
        {
            let cur = &mut self.tabs[self.active_tab];
            self.editor
                .apply_options_action(&mut cur.doc, &mut cur.view, opt_action);
        }

        // 3. Multi-Document Tab Strip
        let tab_frame = egui::Frame::NONE
            .fill(pal.well_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .inner_margin(egui::Margin::symmetric(4, 2));
        egui::Panel::top("doc_tab_bar")
            .frame(tab_frame)
            .show(ui, |ui| {
                self.tab_bar_rect = ui.max_rect();
                let mut close_req: Option<usize> = None;
                let mut select_req: Option<usize> = None;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (idx, t) in self.tabs.iter().enumerate() {
                        let is_act = idx == self.active_tab;
                        let fill = if is_act {
                            THEME_TAB_ACTIVE
                        } else {
                            THEME_TAB_INACTIVE
                        };
                        let txt_col = if is_act {
                            Color32::WHITE
                        } else {
                            THEME_TEXT_MUTED
                        };
                        let title = tab_title(t);
                        egui::Frame::NONE
                            .fill(fill)
                            .stroke(Stroke::new(1.0, THEME_BORDER))
                            .corner_radius(CornerRadius {
                                nw: 2,
                                ne: 2,
                                sw: 0,
                                se: 0,
                            })
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Label::new(
                                                egui::RichText::new(title).small().color(txt_col),
                                            )
                                            .sense(egui::Sense::click()),
                                        )
                                        .clicked()
                                    {
                                        select_req = Some(idx);
                                    }
                                    if self.tabs.len() > 1
                                        && ui
                                            .add(
                                                egui::Button::new(egui::RichText::new("×").small())
                                                    .frame(false),
                                            )
                                            .clicked()
                                    {
                                        close_req = Some(idx);
                                    }
                                });
                            });
                    }
                    if ui
                        .small_button("+")
                        .on_hover_text(format!(
                            "New Document ({})",
                            self.preferences
                                .shortcut_binding(ShortcutAction::NewDocument)
                        ))
                        .clicked()
                    {
                        self.open_new_document_dialog();
                    }
                });
                if let Some(idx) = select_req
                    && idx != self.active_tab
                {
                    // Leaving a tab ends its edit session, as switching documents does in the editor.
                    self.commit_edit_session(self.active_tab);
                    self.active_tab = idx;
                    self.clear_active_modals();
                }
                if let Some(idx) = close_req {
                    self.close_tab(idx);
                }
            });

        // 4. Bottom Status Bar
        let mut toggle_tl = false;
        egui::Panel::bottom("status_bar").show(ui, |ui| {
            let cur = self.cur();
            ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
            ui.horizontal(|ui| {
                ui.label(format!("{:.0}%", cur.view.viewport.zoom * 100.0));
                ui.separator();
                ui.label(format!(
                    "Doc: {}x{} px ({:.0} DPI)",
                    cur.doc.width, cur.doc.height, cur.doc.dpi
                ));
                ui.separator();
                ui.label(if cur.doc.linear_blending {
                    "Linear 32f"
                } else {
                    "sRGB 32f"
                });
                ui.separator();
                ui.label(format!(
                    "Tiles: {} / {} GPU",
                    cur.doc.total_allocated_tiles(),
                    cur.view.tex_cache.cached_tile_count()
                ));
                if !cur.doc.selection.is_empty() {
                    let b = cur.doc.selection.bounds();
                    ui.separator();
                    ui.label(format!("Sel: {}x{}", b.w, b.h));
                }
                if cur.doc.quick_mask_active {
                    ui.separator();
                    ui.label("Quick Mask");
                }
                if cur.doc.solo_mask_layer.is_some() {
                    ui.separator();
                    ui.label("Solo Mask View");
                } else if cur.doc.paint_target == PaintTarget::LayerMask {
                    ui.separator();
                    ui.label("Target: Layer Mask");
                }
                if let Some(pos) = cur.view.viewport.last_cursor_doc {
                    ui.separator();
                    ui.label(format!("X:{:.0} Y:{:.0}", pos.x, pos.y));
                }
                if let Some(msg) = &self.editor.status_message {
                    ui.separator();
                    ui.label(egui::RichText::new(msg).color(THEME_TEXT));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let tl_lbl = if cur.timeline_state.open {
                        "Timeline ▾"
                    } else {
                        "Timeline ▸"
                    };
                    if ui
                        .selectable_label(cur.timeline_state.open, tl_lbl)
                        .clicked()
                    {
                        toggle_tl = true;
                    }
                });
            });
        });
        if toggle_tl {
            self.cur_mut().timeline_state.open = !self.cur().timeline_state.open;
        }

        // 4b. Collapsible Bottom Timeline Panel (Frame Animation)
        if self.cur().timeline_state.open && !dock_panels_hidden {
            let tl_frame = egui::Frame::NONE
                .fill(pal.panel_bg)
                .stroke(Stroke::new(1.0, pal.border))
                .inner_margin(egui::Margin::symmetric(8, 6));
            egui::Panel::bottom("timeline_panel")
                .resizable(false)
                .frame(tl_frame)
                .show(ui, |ui| {
                    let cur = &mut self.tabs[self.active_tab];
                    show_timeline_panel(
                        ui,
                        &ctx,
                        &mut cur.doc,
                        cur.view.thumb_gen,
                        &mut cur.timeline_state,
                    );
                });
        }

        // 5. Left Sleek Tool Strip (1-col 36px or 2-col 62px)
        let strip_w = if self.editor.tool_strip_double_col {
            74.0
        } else {
            42.0
        };
        let tool_strip_frame = egui::Frame::NONE
            .fill(pal.panel_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .inner_margin(egui::Margin::symmetric(3, 3));
        let tool_before_strip = self.editor.active_tool;
        if !all_panels_hidden {
            egui::Panel::left("tool_strip")
                .resizable(false)
                .exact_size(strip_w)
                .frame(tool_strip_frame)
                .show(ui, |ui| {
                    let cur = &mut self.tabs[self.active_tab];
                    self.editor.show_tool_strip(ui, &mut cur.doc);
                });
        }
        if self.editor.active_tool != tool_before_strip {
            self.commit_edit_session(self.active_tab);
        }

        // 6. Far-Right Mini Icon Rail (always visible)
        let rail_frame = egui::Frame::NONE
            .fill(pal.panel_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .inner_margin(egui::Margin::symmetric(2, 4));
        if !dock_panels_hidden {
            egui::Panel::right("mini_dock_rail")
                .resizable(false)
                .exact_size(34.0)
                .frame(rail_frame)
                .show(ui, |ui| {
                    self.editor.show_mini_dock_rail_with_host(ui, None);
                });
        }

        // 7. 3-Pane Right Dock (Color|Swatches, Adjustments|Styles, Layers|History|Navigator)
        let mut dock_action = RightDockAction::None;
        if self.editor.right_dock_open && !dock_panels_hidden {
            let dock_frame = egui::Frame::NONE
                .fill(pal.panel_bg)
                .stroke(Stroke::new(1.0, pal.border))
                .inner_margin(egui::Margin::symmetric(5, 4));
            egui::Panel::right("right_dock")
                .resizable(true)
                .default_size(300.0)
                .min_size(260.0)
                // Never let the dock eat the canvas (a long layer name used to do exactly that).
                .max_size(420.0)
                .frame(dock_frame)
                .show(ui, |ui| {
                    let cur = &mut self.tabs[self.active_tab];
                    dock_action = self.editor.show_right_dock_with_host(
                        ui,
                        &mut cur.doc,
                        &mut cur.view,
                        None,
                    );
                });
        }
        if let Some(change) = {
            let cur = &mut self.tabs[self.active_tab];
            self.editor.apply_dock_action(&mut cur.doc, dock_action)
        } {
            match change {
                DockHistoryChange::States(states) => {
                    let changed = self.preferences.set_history_states(states);
                    let states = self.preferences.history_states();
                    for tab in &mut self.tabs {
                        tab.doc.history.set_max_entries(states);
                    }
                    if changed {
                        self.preferences.save();
                    }
                }
                DockHistoryChange::MemoryMb(megabytes) => {
                    let changed = self.preferences.set_history_memory_mb(megabytes);
                    let bytes = self.preferences.history_memory_bytes();
                    for tab in &mut self.tabs {
                        tab.doc.history.set_max_bytes(bytes);
                    }
                    if changed {
                        self.preferences.save();
                    }
                }
            }
        }

        // 8. Central Canvas Viewport (must be added LAST in egui 0.37)
        let mut vp_action = ViewportAction::None;
        {
            let editor = &mut self.editor;
            let cur = &mut self.tabs[self.active_tab];
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    vp_action = editor.show_viewport_with_overlay(
                        ui,
                        &mut cur.doc,
                        &mut cur.view,
                        space_held,
                        |_, _| {},
                    );
                });
        }
        {
            let cur = &mut self.tabs[self.active_tab];
            self.editor
                .apply_viewport_action(&cur.doc, &mut cur.view, vp_action);
        }

        self.show_new_document_modal(&ctx);
        self.show_about_modal(&ctx);
        self.show_preferences_window(&ctx);
        self.show_system_info_modal(&ctx);
        self.show_unsaved_modal(&ctx);

        let recorded_step = {
            let cur = &mut self.tabs[self.active_tab];
            self.editor.show_modals(&ctx, &mut cur.doc)
        };
        let cur = &self.tabs[self.active_tab];
        show_export_modal(
            &ctx,
            &cur.doc,
            &mut self.export_dialog,
            &mut self.editor.status_message,
            &mut self.preferences,
        );
        show_save_for_web_modal(
            &ctx,
            &mut self.save_for_web_dialog,
            &mut self.editor.status_message,
            &mut self.preferences,
        );

        if let Some(step) = recorded_step {
            record_action_step(&mut self.action_recipe, step);
        }

        self.autosave_preferences(&ctx);

        self.paint_drop_hint(&ctx);
    }
}

/// Appends one edit to an Actions recording, if one is active.
fn record_action_step(recipe: &mut Option<Recipe>, step: RecipeStep) {
    if let Some(recipe) = recipe.as_mut() {
        recipe.push(step);
    }
}

#[cfg(test)]
mod autosave_tests {
    use super::{PREFERENCES_AUTOSAVE_DELAY, schedule_autosave};
    use std::time::Instant;

    #[test]
    fn a_pending_save_is_not_postponed_by_later_changes() {
        let start = Instant::now();
        let mut due = None;

        schedule_autosave(&mut due, start);
        assert_eq!(due, Some(start + PREFERENCES_AUTOSAVE_DELAY));

        schedule_autosave(&mut due, start + PREFERENCES_AUTOSAVE_DELAY / 2);
        assert_eq!(due, Some(start + PREFERENCES_AUTOSAVE_DELAY));
    }
}

#[cfg(test)]
mod screen_mode_tests {
    use super::*;

    #[test]
    fn screen_modes_cycle_back_to_standard() {
        assert_eq!(ScreenMode::Standard.next(), ScreenMode::FullScreenWithMenu);
        assert_eq!(
            ScreenMode::FullScreenWithMenu.next(),
            ScreenMode::FullScreen
        );
        assert_eq!(ScreenMode::FullScreen.next(), ScreenMode::Standard);
        assert!(!ScreenMode::Standard.fullscreen());
        assert!(ScreenMode::FullScreenWithMenu.fullscreen());
        assert!(ScreenMode::FullScreen.fullscreen());
        assert!(!ScreenMode::FullScreenWithMenu.hides_menu());
        assert!(ScreenMode::FullScreen.hides_menu());
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::needs_recovery_snapshot;

    #[test]
    fn only_changed_documents_need_a_snapshot() {
        assert!(needs_recovery_snapshot(3, None));
        assert!(!needs_recovery_snapshot(3, Some(3)));
        assert!(needs_recovery_snapshot(4, Some(3)));
    }
}

#[cfg(test)]
mod close_guard_tests {
    use super::{CloseGuard, DocumentTab, PendingClose, close_tab_decision};
    use editor_core::{CanvasDoc, ColorRgba8};

    fn tab(name: &str) -> DocumentTab {
        DocumentTab::new(CanvasDoc::new_blank(name, 8, 8, Some(ColorRgba8::WHITE)))
    }

    #[test]
    fn clean_tab_closes_without_a_prompt() {
        let mut tabs = vec![tab("A"), tab("B")];
        tabs[1].doc.history.mark_saved();
        let mut guard = CloseGuard::default();

        let idx = close_tab_decision(&tabs, &mut guard, 1).expect("clean tab should close");
        tabs.remove(idx);

        assert_eq!(tabs.len(), 1);
        assert!(guard.pending.is_none());
    }

    #[test]
    fn modified_tab_stays_open_until_the_discard_is_confirmed() {
        let mut tabs = vec![tab("A"), tab("B")];
        tabs[1].doc.history.mark_saved();
        tabs[1].doc.add_raster_layer("Edit");
        let mut guard = CloseGuard::default();

        assert_eq!(close_tab_decision(&tabs, &mut guard, 1), None);
        assert_eq!(tabs.len(), 2, "cancel is not an implicit discard");
        assert_eq!(
            guard.pending,
            Some(PendingClose::Tab {
                index: 1,
                name: "B".to_string()
            })
        );

        guard.cancel();
        assert_eq!(tabs.len(), 2);
        assert_eq!(close_tab_decision(&tabs, &mut guard, 1), None);

        match guard.take_pending() {
            Some(PendingClose::Tab { index, .. }) => {
                tabs.remove(index);
            }
            other => panic!("expected a tab confirmation, got {other:?}"),
        }
        assert_eq!(tabs.len(), 1);
    }

    #[test]
    fn the_last_tab_is_never_closed_by_the_tab_path() {
        let tabs = vec![tab("Only")];
        let mut guard = CloseGuard::default();

        assert_eq!(close_tab_decision(&tabs, &mut guard, 0), None);
        assert!(guard.pending.is_none());
    }

    #[test]
    fn quit_prompts_only_when_a_document_is_modified() {
        let mut guard = CloseGuard::default();
        assert!(guard.request_quit(&[]));
        assert!(guard.pending.is_none());

        let dirty = vec!["A".to_string(), "B".to_string()];
        assert!(!guard.request_quit(&dirty));
        assert_eq!(
            guard.pending,
            Some(PendingClose::Quit {
                dirty: dirty.clone()
            })
        );
        guard.approve_quit();
        assert!(guard.pending.is_none());
        assert!(
            !guard.intercept_window_close(true, &dirty),
            "confirmed quit passes the WM guard"
        );
    }

    #[test]
    fn window_close_is_cancelled_only_when_dirty_and_not_yet_approved() {
        let mut guard = CloseGuard::default();
        let dirty = vec!["A".to_string()];

        assert!(!guard.intercept_window_close(false, &dirty));
        assert!(guard.pending.is_none());
        assert!(!guard.intercept_window_close(true, &[]));
        assert!(guard.pending.is_none());

        assert!(guard.intercept_window_close(true, &dirty));
        assert_eq!(
            guard.pending,
            Some(PendingClose::Quit {
                dirty: dirty.clone()
            })
        );

        guard.approve_quit();
        assert!(
            !guard.intercept_window_close(true, &dirty),
            "an approved quit must not re-prompt on the next close event"
        );
    }
}

#[cfg(test)]
mod save_tracking_tests {
    use super::{DocumentTab, ExportFormat, format_from_path, tab_title};
    use crate::background::save_document_to_path;
    use editor_core::{BitDepth, CanvasDoc, ColorRgba8};
    use std::path::Path;

    #[test]
    fn extensions_choose_the_in_place_writer() {
        assert_eq!(
            format_from_path(Path::new("art.PSD")),
            Some(ExportFormat::Psd)
        );
        assert_eq!(
            format_from_path(Path::new("art.jpeg")),
            Some(ExportFormat::Jpeg)
        );
        assert_eq!(
            format_from_path(Path::new("art.tiff")),
            Some(ExportFormat::Tiff)
        );
        assert_eq!(
            format_from_path(Path::new("art.rpsd")),
            Some(ExportFormat::Rpsd)
        );
        assert_eq!(format_from_path(Path::new("art.unknown")), None);
        assert_eq!(format_from_path(Path::new("art")), None);
    }

    #[test]
    fn saving_marks_the_tab_clean_and_tracks_path_and_format() {
        let mut tab = DocumentTab::new(CanvasDoc::new_blank(
            "Untitled-1",
            8,
            8,
            Some(ColorRgba8::WHITE),
        ));
        tab.doc.history.mark_saved();
        assert!(!tab_title(&tab).starts_with('*'));
        assert!(tab_title(&tab).contains("RGB/8"));
        tab.doc.set_bit_depth(BitDepth::Sixteen);
        assert!(tab_title(&tab).contains("RGB/16"));

        tab.doc.add_raster_layer("Edit");
        assert!(tab.doc.history.is_modified());
        assert!(tab_title(&tab).starts_with("* "));

        let path = Path::new("/tmp/art.psd");
        tab.path = Some(path.to_path_buf());
        tab.format = Some(ExportFormat::Psd);
        tab.doc.name = "art.psd".to_string();
        tab.doc.history.mark_saved();

        assert!(!tab.doc.history.is_modified());
        assert!(!tab_title(&tab).starts_with('*'));
        assert_eq!(tab.doc.name, "art.psd");
        assert_eq!(tab.path.as_deref(), Some(path));
        assert_eq!(tab.format, Some(ExportFormat::Psd));
    }

    #[test]
    fn save_dispatch_writes_every_supported_format() {
        let dir =
            std::env::temp_dir().join(format!("imagebear-save-dispatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create save directory");
        let doc = CanvasDoc::new_blank("Save", 8, 8, Some(ColorRgba8::WHITE));

        for format in ExportFormat::ALL {
            let path = dir.join(format!("save.{}", format.extension()));
            save_document_to_path(&doc, &path, format)
                .unwrap_or_else(|err| panic!("{format:?} save failed: {err}"));
            assert!(
                std::fs::metadata(&path).unwrap().len() > 0,
                "{format:?} wrote an empty file"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod doc_unit_tests {
    use super::DocUnit;
    use editor_core::{CanvasDoc, ColorRgba8, PaintTarget, PixelRect};

    #[test]
    fn document_units_convert_through_dpi() {
        // A4 at 300 DPI is 2480 x 3508 px.
        assert_eq!(
            DocUnit::Millimeters.to_px(210.0, 300.0).round() as u32,
            2480
        );
        assert_eq!(
            DocUnit::Millimeters.to_px(297.0, 300.0).round() as u32,
            3508
        );
        // 1280 px at 72 DPI is 17.78 in / 45.16 cm / 1280 pt.
        assert!((DocUnit::Inches.px_to_unit(1280.0, 72.0) - 17.777).abs() < 0.01);
        assert!((DocUnit::Centimeters.px_to_unit(1280.0, 72.0) - 45.155).abs() < 0.01);
        assert!((DocUnit::Points.px_to_unit(1280.0, 72.0) - 1280.0).abs() < 0.01);
        // Round trips are stable in every unit.
        for unit in DocUnit::ALL {
            let px = unit.to_px(unit.px_to_unit(512.0, 96.0), 96.0);
            assert!((px - 512.0).abs() < 0.001, "{unit:?} round trip");
        }
    }

    #[test]
    fn delete_shortcut_clears_a_selection_then_deletes_the_layer() {
        use editor_ui::{DeleteShortcutOutcome, delete_shortcut_target};
        let mut doc = CanvasDoc::new_blank("Delete", 8, 8, Some(ColorRgba8::WHITE));
        doc.add_raster_layer("Layer 2");
        doc.active_layer_mut()
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(PixelRect::new(0, 0, 8, 8), ColorRgba8::WHITE);

        doc.select_all();
        assert_eq!(
            delete_shortcut_target(&mut doc),
            DeleteShortcutOutcome::Status("Deleted selected pixels")
        );
        assert!(!doc.selection.is_empty(), "clearing keeps the selection");

        assert!(doc.deselect());
        assert_eq!(
            delete_shortcut_target(&mut doc),
            DeleteShortcutOutcome::Status("Deleted layer")
        );
        assert_eq!(doc.layers.len(), 1);
        assert_eq!(
            delete_shortcut_target(&mut doc),
            DeleteShortcutOutcome::Status("Background layer is locked")
        );
        assert_eq!(doc.layers.len(), 1);
    }

    #[test]
    fn delete_background_selection_opens_fill_and_single_normal_layer_stays() {
        use editor_ui::{DeleteShortcutOutcome, delete_shortcut_target};
        let mut background = CanvasDoc::new_blank("Bg", 8, 8, Some(ColorRgba8::WHITE));
        background.select_all();
        assert_eq!(
            delete_shortcut_target(&mut background),
            DeleteShortcutOutcome::FillDialog
        );
        assert!(background.set_background_locked(false));
        assert_eq!(
            delete_shortcut_target(&mut background),
            DeleteShortcutOutcome::Status("Deleted selected pixels")
        );

        let mut single = CanvasDoc::new_blank("Single", 8, 8, None);
        assert_eq!(
            delete_shortcut_target(&mut single),
            DeleteShortcutOutcome::Status("Cannot delete the only layer")
        );
    }

    #[test]
    fn unlocking_background_allows_delete_key() {
        use editor_ui::{DeleteShortcutOutcome, delete_shortcut_target};
        let mut doc = CanvasDoc::new_blank("UnlockDelete", 8, 8, Some(ColorRgba8::WHITE));
        let background = doc.layers[0].id;
        doc.add_raster_layer("Top");
        doc.select_layer(background, PaintTarget::LayerContent);
        assert_eq!(
            delete_shortcut_target(&mut doc),
            DeleteShortcutOutcome::Status("Background layer is locked")
        );
        assert!(doc.set_background_locked(false));
        assert_eq!(
            delete_shortcut_target(&mut doc),
            DeleteShortcutOutcome::Status("Deleted layer")
        );
        assert_eq!(doc.layers.len(), 1);
        assert_eq!(doc.layers[0].name, "Top");
    }

    #[test]
    fn delete_mask_selection_clears_mask_before_layer_content() {
        use editor_ui::{DeleteShortcutOutcome, delete_shortcut_target};
        let mut doc = CanvasDoc::new_blank("Mask", 8, 8, Some(ColorRgba8::WHITE));
        let top = doc.add_raster_layer("Top");
        assert!(doc.add_layer_mask(top, true));
        doc.background = ColorRgba8::BLACK;
        doc.select_all();

        assert_eq!(
            delete_shortcut_target(&mut doc),
            DeleteShortcutOutcome::Status("Cleared mask selection")
        );
        assert_eq!(
            doc.layer(top)
                .and_then(|l| l.mask.as_ref())
                .map(|m| m.sample(4, 4)),
            Some(0)
        );
    }
}
