//! Persisted application preferences that outlive documents and app restarts.

use std::fs;
use std::path::{Path, PathBuf};

use editor_core::{ColorRgba8, DEFAULT_HISTORY_LIMIT, ExportOptions, FillToolMode, ToolId};
use editor_plotter::{CAMM1_CM24, CUSTOM_CUTTER_ID, CustomCutter, cutter_profile};
use serde::{Deserialize, Serialize};

use crate::panels::cutbear::{CutJobPreset, CutUnits};
use crate::panels::options_bar::ToolOptions;
use crate::panels::right_dock::{BotDockTab, MidDockTab, TopDockTab};
use crate::shortcuts::{ShortcutAction, ShortcutBinding, ShortcutSettings};

/// Bounds offered by the History panel and accepted from the settings file.
pub const MIN_HISTORY_STATES: usize = 10;
pub const MAX_HISTORY_STATES: usize = 1000;

/// Undo-history memory budget bounds, in megabytes.
pub const MIN_HISTORY_MEMORY_MB: usize = 64;
pub const MAX_HISTORY_MEMORY_MB: usize = 16_384;
const DEFAULT_HISTORY_MEMORY_MB: usize = 1024;

/// Per-document tile-texture cache budget bounds, in megabytes.
pub const MIN_TEXTURE_CACHE_MB: usize = 64;
pub const MAX_TEXTURE_CACHE_MB: usize = 4096;
const DEFAULT_TEXTURE_CACHE_MB: usize = 256;

/// Bounds for the background recovery-snapshot interval.
pub const MIN_AUTOSAVE_SECONDS: usize = 10;
pub const MAX_AUTOSAVE_SECONDS: usize = 300;
const DEFAULT_AUTOSAVE_SECONDS: usize = 30;

/// Interface scales offered by View > Interface Scale.
pub const MIN_UI_SCALE: f32 = 0.75;
pub const MAX_UI_SCALE: f32 = 2.0;

/// Smallest window accepted when restoring a saved size.
pub const MIN_WINDOW_WIDTH: u32 = 1000;
pub const MIN_WINDOW_HEIGHT: u32 = 680;
const MAX_WINDOW_SIDE: u32 = 16_384;

/// Number of recently picked colors kept in the Swatches panel.
const MAX_RECENT_COLORS: usize = 12;
/// Upper bound on user-saved export recipes.
const MAX_EXPORT_RECIPES: usize = 32;
/// Upper bound on saved CutBear repeat jobs.
const MAX_CUT_JOBS: usize = 32;

/// Settings-file revision, used to migrate defaults that changed between releases.
const SETTINGS_REVISION: u32 = 2;

/// A named export configuration, including an optional long-edge resize.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportRecipe {
    pub name: String,
    pub options: ExportOptions,
    /// Longest output edge in pixels; `0` keeps the document size.
    pub max_long_edge: u32,
}

/// Creative settings shared by new documents and the tool options bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreativeDefaults {
    foreground: ColorRgba8,
    background: ColorRgba8,
    recent_colors: Vec<ColorRgba8>,
    tool_options: ToolOptions,
    export_options: ExportOptions,
    #[serde(default)]
    export_recipes: Vec<ExportRecipe>,
}

impl Default for CreativeDefaults {
    fn default() -> Self {
        Self {
            foreground: ColorRgba8::BLACK,
            background: ColorRgba8::WHITE,
            recent_colors: Vec::new(),
            tool_options: ToolOptions::default(),
            export_options: ExportOptions::default(),
            export_recipes: Vec::new(),
        }
    }
}

/// Settings shared by every document and loaded once at startup.
#[derive(Clone, Debug, PartialEq)]
pub struct Preferences {
    history_states: usize,
    history_memory_mb: usize,
    autosave_seconds: usize,
    texture_cache_mb: usize,
    ui_scale: Option<f32>,
    active_tool: ToolId,
    right_dock_open: bool,
    panels_hidden: bool,
    docks_hidden: bool,
    tool_strip_double_col: bool,
    dock_top_tab: TopDockTab,
    dock_mid_tab: MidDockTab,
    dock_bot_tab: BotDockTab,
    window_size: Option<(u32, u32)>,
    last_folder: Option<PathBuf>,
    /// Reopen documents that had a saved path when the app last exited cleanly.
    reopen_last_session: bool,
    /// User overrides for the rebindable command shortcuts.
    shortcuts: ShortcutSettings,
    /// Stable id of the cutter selected in CutBear.
    cut_profile_id: String,
    /// User-edited limits and connection settings for the custom cutter.
    custom_cutter: CustomCutter,
    /// Display units used by CutBear's linear controls.
    cut_units: CutUnits,
    /// Named CutBear layouts saved for repeat cuts.
    cut_jobs: Vec<CutJobPreset>,
    creative: CreativeDefaults,
    settings_revision: u32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            history_states: DEFAULT_HISTORY_LIMIT,
            history_memory_mb: DEFAULT_HISTORY_MEMORY_MB,
            autosave_seconds: DEFAULT_AUTOSAVE_SECONDS,
            texture_cache_mb: DEFAULT_TEXTURE_CACHE_MB,
            ui_scale: None,
            active_tool: ToolId::Brush,
            right_dock_open: true,
            panels_hidden: false,
            docks_hidden: false,
            tool_strip_double_col: false,
            dock_top_tab: TopDockTab::Color,
            dock_mid_tab: MidDockTab::Adjustments,
            dock_bot_tab: BotDockTab::Layers,
            window_size: None,
            last_folder: None,
            reopen_last_session: false,
            shortcuts: ShortcutSettings::default(),
            cut_profile_id: CAMM1_CM24.id.to_string(),
            custom_cutter: CustomCutter::default(),
            cut_units: CutUnits::Millimeters,
            cut_jobs: Vec::new(),
            creative: CreativeDefaults::default(),
            settings_revision: SETTINGS_REVISION,
        }
    }
}

impl Preferences {
    /// Loads the user's settings, falling back to defaults for a missing or invalid file.
    pub fn load() -> Self {
        let Some(path) = settings_path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .map(|text| Self::from_conf(&text))
            .unwrap_or_default()
    }

    #[inline]
    pub fn history_states(&self) -> usize {
        self.history_states
    }

    /// Clamps and stores the history depth, returning whether it changed.
    pub fn set_history_states(&mut self, states: usize) -> bool {
        let states = states.clamp(MIN_HISTORY_STATES, MAX_HISTORY_STATES);
        let changed = states != self.history_states;
        self.history_states = states;
        changed
    }

    #[inline]
    pub fn history_memory_mb_display(&self) -> usize {
        self.history_memory_mb
    }

    /// The undo-history budget in bytes, as expected by `HistoryStack::set_max_bytes`.
    #[inline]
    pub fn history_memory_bytes(&self) -> usize {
        self.history_memory_mb.saturating_mul(1024 * 1024)
    }

    #[inline]
    pub fn autosave_seconds(&self) -> usize {
        self.autosave_seconds
    }

    pub fn set_autosave_seconds(&mut self, seconds: usize) -> bool {
        let seconds = seconds.clamp(MIN_AUTOSAVE_SECONDS, MAX_AUTOSAVE_SECONDS);
        let changed = seconds != self.autosave_seconds;
        self.autosave_seconds = seconds;
        changed
    }

    #[inline]
    pub fn texture_cache_mb(&self) -> usize {
        self.texture_cache_mb
    }

    #[inline]
    pub fn texture_cache_bytes(&self) -> usize {
        self.texture_cache_mb.saturating_mul(1024 * 1024)
    }

    pub fn set_texture_cache_mb(&mut self, megabytes: usize) -> bool {
        let megabytes = megabytes.clamp(MIN_TEXTURE_CACHE_MB, MAX_TEXTURE_CACHE_MB);
        let changed = megabytes != self.texture_cache_mb;
        self.texture_cache_mb = megabytes;
        changed
    }

    /// Clamps and stores the history memory budget, returning whether it changed.
    pub fn set_history_memory_mb(&mut self, megabytes: usize) -> bool {
        let megabytes = megabytes.clamp(MIN_HISTORY_MEMORY_MB, MAX_HISTORY_MEMORY_MB);
        let changed = megabytes != self.history_memory_mb;
        self.history_memory_mb = megabytes;
        changed
    }

    #[inline]
    pub fn ui_scale(&self) -> Option<f32> {
        self.ui_scale
    }

    /// Stores an explicit interface scale; `None` returns to the automatic monitor-based scale.
    pub fn set_ui_scale(&mut self, scale: Option<f32>) -> bool {
        let scale = scale.map(|scale| scale.clamp(MIN_UI_SCALE, MAX_UI_SCALE));
        let changed = scale != self.ui_scale;
        self.ui_scale = scale;
        changed
    }

    #[inline]
    pub fn active_tool(&self) -> ToolId {
        self.active_tool
    }

    pub fn set_active_tool(&mut self, tool: ToolId) -> bool {
        let changed = tool != self.active_tool;
        self.active_tool = tool;
        changed
    }

    #[inline]
    pub fn right_dock_open(&self) -> bool {
        self.right_dock_open
    }

    pub fn set_right_dock_open(&mut self, open: bool) -> bool {
        let changed = open != self.right_dock_open;
        self.right_dock_open = open;
        changed
    }

    #[inline]
    pub fn panels_hidden(&self) -> bool {
        self.panels_hidden
    }

    pub fn set_panels_hidden(&mut self, hidden: bool) -> bool {
        let changed = hidden != self.panels_hidden;
        self.panels_hidden = hidden;
        changed
    }

    #[inline]
    pub fn docks_hidden(&self) -> bool {
        self.docks_hidden
    }

    pub fn set_docks_hidden(&mut self, hidden: bool) -> bool {
        let changed = hidden != self.docks_hidden;
        self.docks_hidden = hidden;
        changed
    }

    #[inline]
    pub fn tool_strip_double_col(&self) -> bool {
        self.tool_strip_double_col
    }

    pub fn set_tool_strip_double_col(&mut self, double: bool) -> bool {
        let changed = double != self.tool_strip_double_col;
        self.tool_strip_double_col = double;
        changed
    }

    #[inline]
    pub fn dock_tabs(&self) -> (TopDockTab, MidDockTab, BotDockTab) {
        (self.dock_top_tab, self.dock_mid_tab, self.dock_bot_tab)
    }

    #[inline]
    pub fn cut_profile_id(&self) -> &str {
        &self.cut_profile_id
    }

    /// Stores a built-in or custom cutter id. Unknown ids fall back to the CM-24.
    pub fn set_cut_profile_id(&mut self, id: &str) -> bool {
        let id = if id == CUSTOM_CUTTER_ID {
            CUSTOM_CUTTER_ID
        } else {
            cutter_profile(id).unwrap_or(&CAMM1_CM24).id
        };
        let changed = id != self.cut_profile_id;
        self.cut_profile_id.clear();
        self.cut_profile_id.push_str(id);
        changed
    }

    #[inline]
    pub fn custom_cutter(&self) -> &CustomCutter {
        &self.custom_cutter
    }

    /// Stores sanitized custom cutter settings.
    pub fn set_custom_cutter(&mut self, mut custom: CustomCutter) -> bool {
        custom.sanitize();
        let changed = custom != self.custom_cutter;
        self.custom_cutter = custom;
        changed
    }

    #[inline]
    pub fn cut_units(&self) -> CutUnits {
        self.cut_units
    }

    pub fn set_cut_units(&mut self, units: CutUnits) -> bool {
        let changed = units != self.cut_units;
        self.cut_units = units;
        changed
    }

    #[inline]
    pub fn cut_jobs(&self) -> &[CutJobPreset] {
        &self.cut_jobs
    }

    /// Stores named repeat jobs, trimming names and keeping the newest entry
    /// for a repeated name.
    pub fn set_cut_jobs(&mut self, jobs: &[CutJobPreset]) -> bool {
        let mut normalized: Vec<CutJobPreset> = Vec::new();
        for job in jobs {
            let name = job.name.trim();
            if name.is_empty() {
                continue;
            }
            let mut job = job.clone();
            job.name = name.to_string();
            if let Some(existing) = normalized
                .iter_mut()
                .find(|existing| existing.name.eq_ignore_ascii_case(name))
            {
                *existing = job;
            } else if normalized.len() < MAX_CUT_JOBS {
                normalized.push(job);
            }
        }
        if normalized == self.cut_jobs {
            return false;
        }
        self.cut_jobs = normalized;
        true
    }

    pub fn set_dock_tabs(&mut self, top: TopDockTab, mid: MidDockTab, bot: BotDockTab) -> bool {
        let changed =
            top != self.dock_top_tab || mid != self.dock_mid_tab || bot != self.dock_bot_tab;
        self.dock_top_tab = top;
        self.dock_mid_tab = mid;
        self.dock_bot_tab = bot;
        changed
    }

    #[inline]
    pub fn window_size(&self) -> Option<(u32, u32)> {
        self.window_size
    }

    /// Clamps and stores the restored window size, returning whether it changed.
    pub fn set_window_size(&mut self, (width, height): (u32, u32)) -> bool {
        let size = (
            width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_SIDE),
            height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_SIDE),
        );
        let changed = self.window_size != Some(size);
        self.window_size = Some(size);
        changed
    }

    /// The folder last used by an open, save, or export dialog.
    #[inline]
    pub fn last_folder(&self) -> Option<&Path> {
        self.last_folder.as_deref()
    }

    /// Remembers the folder containing `path`, returning whether it changed. Paths without a
    /// parent (for example a bare relative file name) leave the setting untouched.
    pub fn remember_file_path(&mut self, path: &Path) -> bool {
        let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        else {
            return false;
        };
        let parent = parent.to_path_buf();
        if self.last_folder.as_ref() == Some(&parent) {
            return false;
        }
        self.last_folder = Some(parent);
        true
    }

    #[inline]
    pub fn reopen_last_session(&self) -> bool {
        self.reopen_last_session
    }

    pub fn set_reopen_last_session(&mut self, enabled: bool) -> bool {
        let changed = enabled != self.reopen_last_session;
        self.reopen_last_session = enabled;
        changed
    }

    #[inline]
    pub fn foreground(&self) -> ColorRgba8 {
        self.creative.foreground
    }

    #[inline]
    pub fn background(&self) -> ColorRgba8 {
        self.creative.background
    }

    /// Stores the global foreground/background pair, returning whether it changed.
    pub fn set_colors(&mut self, foreground: ColorRgba8, background: ColorRgba8) -> bool {
        let changed =
            foreground != self.creative.foreground || background != self.creative.background;
        self.creative.foreground = foreground;
        self.creative.background = background;
        changed
    }

    #[cfg(test)]
    #[inline]
    pub fn recent_colors(&self) -> &[ColorRgba8] {
        &self.creative.recent_colors
    }

    #[inline]
    pub fn recent_colors_mut(&mut self) -> &mut Vec<ColorRgba8> {
        &mut self.creative.recent_colors
    }

    #[inline]
    pub fn tool_options(&self) -> &ToolOptions {
        &self.creative.tool_options
    }

    pub fn set_tool_options(&mut self, options: ToolOptions) -> bool {
        let changed = options != self.creative.tool_options;
        self.creative.tool_options = options;
        changed
    }

    #[inline]
    pub fn export_options(&self) -> ExportOptions {
        self.creative.export_options
    }

    pub fn set_export_options(&mut self, options: ExportOptions) -> bool {
        let changed = options != self.creative.export_options;
        self.creative.export_options = options;
        changed
    }

    #[inline]
    pub fn export_recipes(&self) -> &[ExportRecipe] {
        &self.creative.export_recipes
    }

    /// Adds or replaces a recipe by name, returning whether the stored set changed.
    pub fn save_export_recipe(&mut self, recipe: ExportRecipe) -> bool {
        let name = recipe.name.trim();
        if name.is_empty() {
            return false;
        }
        let recipe = ExportRecipe {
            name: name.to_string(),
            ..recipe
        };
        if let Some(existing) = self
            .creative
            .export_recipes
            .iter_mut()
            .find(|existing| existing.name == recipe.name)
        {
            if *existing == recipe {
                return false;
            }
            *existing = recipe;
            return true;
        }
        self.creative.export_recipes.insert(0, recipe);
        self.creative.export_recipes.truncate(MAX_EXPORT_RECIPES);
        true
    }

    pub fn remove_export_recipe(&mut self, name: &str) -> bool {
        let before = self.creative.export_recipes.len();
        self.creative
            .export_recipes
            .retain(|recipe| recipe.name != name);
        self.creative.export_recipes.len() != before
    }

    /// The whole shortcut map, used by the input handler each frame.
    #[inline]
    pub fn shortcuts(&self) -> &ShortcutSettings {
        &self.shortcuts
    }

    #[inline]
    pub fn shortcut_binding(&self, action: ShortcutAction) -> ShortcutBinding {
        self.shortcuts.binding(action)
    }

    #[inline]
    pub fn shortcut_is_custom(&self, action: ShortcutAction) -> bool {
        self.shortcuts.is_custom(action)
    }

    /// Rebinds a command, returning the other action that owns the combination on conflict.
    pub fn set_shortcut(
        &mut self,
        action: ShortcutAction,
        binding: ShortcutBinding,
    ) -> Result<(), ShortcutAction> {
        self.shortcuts.set(action, binding)
    }

    /// Restores one default, returning the action blocking it after a later rebind.
    pub fn reset_shortcut(&mut self, action: ShortcutAction) -> Result<bool, ShortcutAction> {
        self.shortcuts.reset(action)
    }

    pub fn reset_all_shortcuts(&mut self) -> bool {
        self.shortcuts.reset_all()
    }

    /// The whole creative block, so callers can detect edits that arrive through several paths.
    #[inline]
    pub fn creative_defaults(&self) -> &CreativeDefaults {
        &self.creative
    }

    /// Writes the settings file, creating the config directory if needed.
    ///
    /// Preferences are best-effort: an unwritable config directory must not block editing,
    /// so save failures are deliberately silent.
    pub fn save(&self) {
        let Some(path) = settings_path() else {
            return;
        };
        self.save_to(&path);
    }

    fn save_to(&self, path: &Path) {
        let Some(dir) = path.parent() else {
            return;
        };
        if fs::create_dir_all(dir).is_err() {
            return;
        }
        let tmp = path.with_extension("conf.tmp");
        if fs::write(&tmp, self.to_conf()).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }

    fn from_conf(text: &str) -> Self {
        // An absent revision marks a file written before defaults were versioned.
        let mut prefs = Self {
            settings_revision: 0,
            ..Self::default()
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            // Keep `#` inside a folder name and structured settings; every other setting
            // still accepts inline comments.
            let value = if matches!(key, "last_folder" | "creative") {
                value.trim()
            } else {
                value.split('#').next().unwrap_or("").trim()
            };
            match key {
                "history_states" => {
                    if let Ok(states) = value.parse::<usize>() {
                        prefs.set_history_states(states);
                    }
                }
                "history_memory_mb" => {
                    if let Ok(megabytes) = value.parse::<usize>() {
                        prefs.set_history_memory_mb(megabytes);
                    }
                }
                "autosave_seconds" => {
                    if let Ok(seconds) = value.parse::<usize>() {
                        prefs.set_autosave_seconds(seconds);
                    }
                }
                "texture_cache_mb" => {
                    if let Ok(megabytes) = value.parse::<usize>() {
                        prefs.set_texture_cache_mb(megabytes);
                    }
                }
                "ui_scale" => {
                    if let Ok(scale) = value.parse::<f32>() {
                        prefs.set_ui_scale(Some(scale));
                    }
                }
                "active_tool" => {
                    if let Some(tool) = ToolId::from_key(value) {
                        prefs.active_tool = tool;
                    }
                }
                "right_dock_open" => {
                    if let Some(open) = parse_bool(value) {
                        prefs.right_dock_open = open;
                    }
                }
                "panels_hidden" => {
                    if let Some(hidden) = parse_bool(value) {
                        prefs.panels_hidden = hidden;
                    }
                }
                "docks_hidden" => {
                    if let Some(hidden) = parse_bool(value) {
                        prefs.docks_hidden = hidden;
                    }
                }
                "tool_strip_double_col" => {
                    if let Some(double) = parse_bool(value) {
                        prefs.tool_strip_double_col = double;
                    }
                }
                "dock_top_tab" => {
                    if let Some(tab) = TopDockTab::from_key(value) {
                        prefs.dock_top_tab = tab;
                    }
                }
                "dock_mid_tab" => {
                    if let Some(tab) = MidDockTab::from_key(value) {
                        prefs.dock_mid_tab = tab;
                    }
                }
                "dock_bot_tab" => {
                    if let Some(tab) = BotDockTab::from_key(value) {
                        prefs.dock_bot_tab = tab;
                    }
                }
                "cut_profile_id" => {
                    prefs.set_cut_profile_id(value);
                }
                "custom_cutter" => {
                    if let Ok(custom) = serde_json::from_str(value) {
                        prefs.set_custom_cutter(custom);
                    }
                }
                "cut_units" => {
                    if let Some(units) = CutUnits::from_key(value) {
                        prefs.cut_units = units;
                    }
                }
                "cut_jobs" => {
                    if let Ok(jobs) = serde_json::from_str::<Vec<CutJobPreset>>(value) {
                        prefs.set_cut_jobs(&jobs);
                    }
                }
                "window_size" => {
                    if let Some(size) = parse_window_size(value) {
                        prefs.set_window_size(size);
                    }
                }
                "reopen_last_session" => {
                    if let Some(enabled) = parse_bool(value) {
                        prefs.reopen_last_session = enabled;
                    }
                }
                "shortcuts" => {
                    if let Ok(shortcuts) = serde_json::from_str(value) {
                        prefs.shortcuts = shortcuts;
                    }
                }
                "creative" => {
                    if let Ok(creative) = serde_json::from_str(value) {
                        prefs.creative = creative;
                    }
                }
                "settings_revision" => {
                    if let Ok(revision) = value.parse::<u32>() {
                        prefs.settings_revision = revision;
                    }
                }
                "last_folder" if !value.is_empty() => {
                    prefs.last_folder = Some(PathBuf::from(value));
                }
                "last_folder" => {}
                _ => {}
            }
        }
        if prefs.settings_revision < SETTINGS_REVISION {
            prefs.creative.tool_options.fill.mode = FillToolMode::PaintBucket;
            prefs.settings_revision = SETTINGS_REVISION;
        }
        prefs
    }

    fn to_conf(&self) -> String {
        let mut out = format!(
            "# PhotoBear settings\nsettings_revision={}\nhistory_states={}\nhistory_memory_mb={}\nautosave_seconds={}\ntexture_cache_mb={}\n",
            self.settings_revision,
            self.history_states,
            self.history_memory_mb,
            self.autosave_seconds,
            self.texture_cache_mb
        );
        if let Some(scale) = self.ui_scale {
            out.push_str(&format!("ui_scale={scale}\n"));
        }
        out.push_str(&format!("active_tool={}\n", self.active_tool.key()));
        out.push_str(&format!(
            "right_dock_open={}\npanels_hidden={}\ndocks_hidden={}\ntool_strip_double_col={}\n",
            self.right_dock_open, self.panels_hidden, self.docks_hidden, self.tool_strip_double_col
        ));
        out.push_str(&format!(
            "dock_top_tab={}\ndock_mid_tab={}\ndock_bot_tab={}\n",
            self.dock_top_tab.key(),
            self.dock_mid_tab.key(),
            self.dock_bot_tab.key()
        ));
        out.push_str(&format!("cut_profile_id={}\n", self.cut_profile_id));
        if let Ok(custom) = serde_json::to_string(&self.custom_cutter) {
            out.push_str(&format!("custom_cutter={custom}\n"));
        }
        out.push_str(&format!("cut_units={}\n", self.cut_units.key()));
        if !self.cut_jobs.is_empty()
            && let Ok(jobs) = serde_json::to_string(&self.cut_jobs)
        {
            out.push_str(&format!("cut_jobs={jobs}\n"));
        }
        if let Some((width, height)) = self.window_size {
            out.push_str(&format!("window_size={width}x{height}\n"));
        }
        out.push_str(&format!(
            "reopen_last_session={}\n",
            self.reopen_last_session
        ));
        if !self.shortcuts.is_empty()
            && let Ok(shortcuts) = serde_json::to_string(&self.shortcuts)
        {
            out.push_str(&format!("shortcuts={shortcuts}\n"));
        }
        if let Ok(creative) = serde_json::to_string(&self.creative) {
            out.push_str(&format!("creative={creative}\n"));
        }
        if let Some(folder) = &self.last_folder {
            out.push_str(&format!("last_folder={}\n", folder.display()));
        }
        out
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

fn parse_window_size(value: &str) -> Option<(u32, u32)> {
    let (width, height) = value
        .split_once('x')
        .or_else(|| value.split_once('X'))
        .or_else(|| value.split_once(','))?;
    Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
}

/// Moves `color` to the front of the recent-color list and caps it.
pub(crate) fn remember_recent_color(list: &mut Vec<ColorRgba8>, color: ColorRgba8) -> bool {
    if list.first() == Some(&color) {
        return false;
    }
    list.retain(|existing| existing != &color);
    list.insert(0, color);
    list.truncate(MAX_RECENT_COLORS);
    true
}

/// The folder used for crash-recovery snapshots, kept beside the settings file so a portable
/// install keeps both in the same place.
pub(crate) fn recovery_dir() -> Option<PathBuf> {
    settings_path().map(|settings| state_file_from(&settings, "recovery"))
}

/// The MRU file list, kept beside the settings file.
pub(crate) fn recent_files_path() -> Option<PathBuf> {
    settings_path().map(|settings| state_file_from(&settings, "recent-files"))
}

/// The saved-document paths used by optional Reopen Last Session.
pub(crate) fn last_session_path() -> Option<PathBuf> {
    settings_path().map(|settings| state_file_from(&settings, "last-session"))
}

fn state_file_from(settings: &Path, name: &str) -> PathBuf {
    settings
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(name)
}

/// `$PHOTOBEAR_CONFIG` overrides the full file path (portable installs and tests); otherwise
/// follow the platform's per-user config convention.
fn settings_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PHOTOBEAR_CONFIG").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }

    let base = if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    }?;
    Some(base.join("photobear").join("settings.conf"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_units_and_saved_jobs_round_trip() {
        let mut prefs = Preferences::default();
        assert!(prefs.set_cut_units(CutUnits::Inches));
        let job = CutJobPreset {
            name: "Stickers".to_string(),
            profile_id: CAMM1_CM24.id.to_string(),
            layout: editor_plotter::CutLayout::default(),
            settings: editor_plotter::CutterSettings::new(80, 100),
            vinyl_width_mm: 610.0,
            vinyl_length_mm: 3_000.0,
            lock_cut_ratio: true,
            production: cutbear_core::ProductionSettings::default(),
            material_id: String::new(),
        };
        assert!(prefs.set_cut_jobs(std::slice::from_ref(&job)));
        let restored = Preferences::from_conf(&prefs.to_conf());
        assert_eq!(restored, prefs);
        assert_eq!(restored.cut_units(), CutUnits::Inches);
        assert_eq!(restored.cut_jobs()[0].name, "Stickers");
        assert!(restored.cut_jobs()[0].lock_cut_ratio);
    }

    #[test]
    fn conf_round_trips_and_falls_back_to_defaults() {
        let prefs = Preferences {
            history_states: 250,
            ..Preferences::default()
        };
        assert_eq!(Preferences::from_conf(&prefs.to_conf()), prefs);
        assert_eq!(
            Preferences::from_conf("").history_states(),
            DEFAULT_HISTORY_LIMIT
        );
        assert_eq!(
            Preferences::from_conf("history_states = 42 # custom").history_states(),
            42
        );
        assert_eq!(
            Preferences::from_conf("unknown=1\nhistory_states=oops").history_states(),
            DEFAULT_HISTORY_LIMIT
        );
    }

    #[test]
    fn export_recipes_replace_by_name_and_remove() {
        let mut prefs = Preferences::default();
        let recipe = ExportRecipe {
            name: "Web 2048".to_string(),
            options: ExportOptions {
                format: editor_core::ExportFormat::WebP,
                ..ExportOptions::default()
            },
            max_long_edge: 2048,
        };
        assert!(prefs.save_export_recipe(recipe.clone()));
        assert_eq!(prefs.export_recipes(), std::slice::from_ref(&recipe));
        assert!(!prefs.save_export_recipe(recipe.clone()));

        let mut updated = recipe.clone();
        updated.max_long_edge = 1600;
        assert!(prefs.save_export_recipe(updated));
        assert_eq!(prefs.export_recipes().len(), 1);
        assert_eq!(prefs.export_recipes()[0].max_long_edge, 1600);

        assert!(prefs.remove_export_recipe("Web 2048"));
        assert!(prefs.export_recipes().is_empty());
        assert!(!prefs.remove_export_recipe("Web 2048"));
        assert_eq!(Preferences::from_conf(&prefs.to_conf()), prefs);
    }

    #[test]
    fn autosave_and_texture_cache_budgets_clamp_and_round_trip() {
        let mut prefs = Preferences::default();
        assert!(prefs.set_autosave_seconds(90));
        assert_eq!(prefs.autosave_seconds(), 90);
        prefs.set_autosave_seconds(0);
        assert_eq!(prefs.autosave_seconds(), MIN_AUTOSAVE_SECONDS);
        prefs.set_autosave_seconds(usize::MAX);
        assert_eq!(prefs.autosave_seconds(), MAX_AUTOSAVE_SECONDS);

        assert!(prefs.set_texture_cache_mb(512));
        assert_eq!(prefs.texture_cache_bytes(), 512 * 1024 * 1024);
        prefs.set_texture_cache_mb(1);
        assert_eq!(prefs.texture_cache_mb(), MIN_TEXTURE_CACHE_MB);
        prefs.set_texture_cache_mb(usize::MAX);
        assert_eq!(prefs.texture_cache_mb(), MAX_TEXTURE_CACHE_MB);
        let text = prefs.to_conf();
        assert!(text.contains("autosave_seconds=300"), "{text}");
        assert!(text.contains("texture_cache_mb=4096"), "{text}");
        assert_eq!(Preferences::from_conf(&text), prefs);
    }

    #[test]
    fn history_memory_budget_clamps_and_round_trips() {
        let mut prefs = Preferences::default();
        assert!(prefs.set_history_memory_mb(4096));
        assert_eq!(prefs.history_memory_bytes(), 4096 * 1024 * 1024);
        assert!(!prefs.set_history_memory_mb(4096));
        prefs.set_history_memory_mb(1);
        assert_eq!(
            prefs.history_memory_bytes() / (1024 * 1024),
            MIN_HISTORY_MEMORY_MB
        );
        prefs.set_history_memory_mb(usize::MAX);
        assert_eq!(
            prefs.history_memory_bytes() / (1024 * 1024),
            MAX_HISTORY_MEMORY_MB
        );
        let text = prefs.to_conf();
        assert!(text.contains("history_memory_mb=16384"), "{text}");
        assert_eq!(
            Preferences::from_conf(&text).history_memory_bytes() / (1024 * 1024),
            MAX_HISTORY_MEMORY_MB
        );
    }

    #[test]
    fn cutter_profile_preference_round_trips_and_rejects_unknown_ids() {
        let mut prefs = Preferences::default();
        assert_eq!(prefs.cut_profile_id(), CAMM1_CM24.id);
        assert!(prefs.set_cut_profile_id(editor_plotter::CAMM1_GX24.id));
        assert_eq!(prefs.cut_profile_id(), editor_plotter::CAMM1_GX24.id);

        let text = prefs.to_conf();
        assert!(text.contains("cut_profile_id=roland-camm1-gx24"), "{text}");
        assert_eq!(
            Preferences::from_conf(&text).cut_profile_id(),
            editor_plotter::CAMM1_GX24.id
        );

        assert!(prefs.set_cut_profile_id(CUSTOM_CUTTER_ID));
        assert_eq!(prefs.cut_profile_id(), CUSTOM_CUTTER_ID);
        assert!(prefs.set_cut_profile_id("unknown-cutter"));
        assert_eq!(prefs.cut_profile_id(), CAMM1_CM24.id);
        assert!(!prefs.set_cut_profile_id("unknown-cutter"));
    }

    #[test]
    fn custom_cutter_settings_round_trip_and_sanitize() {
        let mut prefs = Preferences::default();
        assert!(prefs.set_cut_profile_id(CUSTOM_CUTTER_ID));

        let custom = CustomCutter {
            limits: editor_plotter::CutterLimits {
                units_per_mm: 20,
                max_media_width_mm: 320.0,
                max_media_length_mm: 1_200.0,
                min_force_gf: 40,
                max_force_gf: 160,
                max_speed_mm_s: 300,
                default_force_gf: 90,
                default_speed_mm_s: 50,
            },
            serial: editor_plotter::SerialConfig {
                baud_rate: 19_200,
                parity: editor_plotter::SerialParity::Even,
                stop_bits: 2,
                flow_control: editor_plotter::SerialFlowControl::XonXoff,
                ..editor_plotter::CM24_SERIAL_CONFIG
            },
        };
        assert!(prefs.set_custom_cutter(custom));

        let text = prefs.to_conf();
        assert!(text.contains("cut_profile_id=custom-cutter"), "{text}");
        assert!(text.contains("custom_cutter={"), "{text}");
        let loaded = Preferences::from_conf(&text);
        assert_eq!(loaded.cut_profile_id(), CUSTOM_CUTTER_ID);
        assert_eq!(loaded.custom_cutter(), &custom);

        let partial = Preferences::from_conf("custom_cutter={\"units_per_mm\":20}\n");
        assert_eq!(partial.custom_cutter().units_per_mm, 20);
        assert_eq!(
            partial.custom_cutter().serial.baud_rate,
            editor_plotter::CM24_SERIAL_CONFIG.baud_rate
        );

        let invalid = CustomCutter {
            limits: editor_plotter::CutterLimits {
                max_media_width_mm: f32::NAN,
                units_per_mm: 0,
                ..editor_plotter::CutterLimits::default()
            },
            ..CustomCutter::default()
        };
        assert!(prefs.set_custom_cutter(invalid));
        assert_eq!(prefs.custom_cutter().max_media_width_mm, 584.0);
        assert_eq!(prefs.custom_cutter().units_per_mm, 1);
    }

    #[test]
    fn workspace_preferences_round_trip() {
        let mut prefs = Preferences::default();
        prefs.set_ui_scale(Some(1.25));
        prefs.set_active_tool(ToolId::DodgeBurn);
        prefs.set_right_dock_open(false);
        prefs.set_panels_hidden(true);
        prefs.set_docks_hidden(true);
        prefs.set_tool_strip_double_col(true);
        prefs.set_dock_tabs(TopDockTab::Swatches, MidDockTab::Mask, BotDockTab::History);
        prefs.set_window_size((1800, 1000));
        prefs.set_reopen_last_session(true);
        prefs.set_colors(
            ColorRgba8::from_rgba(12, 34, 56, 255),
            ColorRgba8::from_rgba(210, 220, 230, 255),
        );
        remember_recent_color(
            prefs.recent_colors_mut(),
            ColorRgba8::from_rgba(12, 34, 56, 255),
        );
        let mut options = ToolOptions::default();
        options.brush.diameter = 37.5;
        prefs.set_tool_options(options);
        prefs.set_export_options(ExportOptions {
            format: editor_core::ExportFormat::Jpeg,
            jpeg_quality: 77,
            jpeg_matte: ColorRgba8::from_rgba(1, 2, 3, 255),
        });
        prefs.remember_file_path(Path::new("/tmp/PhotoBear Projects/art.psd"));

        let text = prefs.to_conf();
        assert!(text.contains("active_tool=dodge_burn"), "{text}");
        assert!(text.contains("window_size=1800x1000"), "{text}");
        assert!(text.contains("reopen_last_session=true"), "{text}");
        assert!(text.contains("creative={"), "{text}");
        assert!(
            text.contains("last_folder=/tmp/PhotoBear Projects"),
            "{text}"
        );
        assert_eq!(Preferences::from_conf(&text), prefs);
    }

    #[test]
    fn shortcut_overrides_round_trip_and_reset() {
        use crate::shortcuts::ShortcutKey;

        let mut prefs = Preferences::default();
        let save = ShortcutAction::Save;
        let custom = ShortcutBinding::command(ShortcutKey::U);
        assert_eq!(prefs.set_shortcut(save, custom), Ok(()));
        assert_eq!(prefs.shortcut_binding(save), custom);
        assert!(prefs.shortcut_is_custom(save));

        let text = prefs.to_conf();
        assert!(text.contains("shortcuts={"), "{text}");
        let mut loaded = Preferences::from_conf(&text);
        assert_eq!(loaded.shortcut_binding(save), custom);
        assert_eq!(loaded, prefs);

        assert!(loaded.reset_all_shortcuts());
        assert_eq!(loaded.shortcut_binding(save), save.default_binding());
        assert_eq!(
            Preferences::from_conf("shortcuts=not-json").shortcut_binding(save),
            save.default_binding()
        );
    }

    #[test]
    fn recent_creative_colors_are_unique_and_capped() {
        let mut prefs = Preferences::default();
        let first = ColorRgba8::from_rgba(1, 2, 3, 255);
        let second = ColorRgba8::from_rgba(4, 5, 6, 255);
        assert!(remember_recent_color(prefs.recent_colors_mut(), first));
        assert!(remember_recent_color(prefs.recent_colors_mut(), second));
        assert_eq!(prefs.recent_colors(), &[second, first]);
        assert!(!remember_recent_color(prefs.recent_colors_mut(), second));

        for index in 0..MAX_RECENT_COLORS + 2 {
            remember_recent_color(
                prefs.recent_colors_mut(),
                ColorRgba8::from_rgba(index as u8, 0, 0, 255),
            );
        }
        assert_eq!(prefs.recent_colors().len(), MAX_RECENT_COLORS);

        let reloaded = Preferences::from_conf(&prefs.to_conf());
        assert_eq!(reloaded.recent_colors(), prefs.recent_colors());
    }

    #[test]
    fn malformed_creative_defaults_fall_back_without_resetting_other_settings() {
        let prefs = Preferences::from_conf(
            "history_states=321\ncreative={not-json}\nreopen_last_session=yes",
        );
        assert_eq!(prefs.history_states(), 321);
        assert!(prefs.reopen_last_session());
        assert_eq!(prefs.foreground(), ColorRgba8::BLACK);
        assert_eq!(prefs.background(), ColorRgba8::WHITE);
        assert_eq!(prefs.tool_options(), &ToolOptions::default());
        assert_eq!(prefs.export_options(), ExportOptions::default());
    }

    #[test]
    fn every_tool_has_a_stable_settings_key() {
        for tool in ToolId::ALL {
            assert_eq!(ToolId::from_key(tool.key()), Some(tool), "{tool:?}");
        }
        // Sub-tools are not in `ALL` but can still be the persisted active tool.
        assert_eq!(ToolId::from_key("pencil"), Some(ToolId::Pencil));
        assert_eq!(
            ToolId::from_key("background_eraser"),
            Some(ToolId::BackgroundEraser)
        );
        assert_eq!(ToolId::from_key("not_a_tool"), None);
    }

    #[test]
    fn workspace_values_are_clamped_and_invalid_keys_ignored() {
        let mut prefs = Preferences::default();
        prefs.set_ui_scale(Some(9.0));
        assert_eq!(prefs.ui_scale(), Some(MAX_UI_SCALE));
        prefs.set_window_size((10, 10));
        assert_eq!(
            prefs.window_size(),
            Some((MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT))
        );

        let parsed = Preferences::from_conf(
            "ui_scale=1.5\nactive_tool=not_a_tool\ndock_bot_tab=History\nwindow_size=800,600\nreopen_last_session=yes",
        );
        assert_eq!(parsed.ui_scale(), Some(1.5));
        assert!(parsed.reopen_last_session());
        assert_eq!(parsed.active_tool(), ToolId::Brush);
        assert_eq!(parsed.dock_tabs().2, BotDockTab::History);
        assert_eq!(
            parsed.window_size(),
            Some((MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT))
        );
    }

    #[test]
    fn legacy_settings_default_fill_to_paint_bucket_without_overriding_new_choices() {
        let mut prefs = Preferences::default();
        let mut options = ToolOptions::default();
        options.fill.mode = FillToolMode::Gradient;
        prefs.set_tool_options(options);

        let current = prefs.to_conf();
        assert_eq!(
            Preferences::from_conf(&current).tool_options().fill.mode,
            FillToolMode::Gradient
        );

        let legacy = current
            .lines()
            .filter(|line| !line.starts_with("settings_revision="))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            Preferences::from_conf(&legacy).tool_options().fill.mode,
            FillToolMode::PaintBucket
        );
    }

    #[test]
    fn last_folder_keeps_hashes_and_ignores_bare_file_names() {
        let prefs = Preferences::from_conf("last_folder=/tmp/Photos #1");
        assert_eq!(prefs.last_folder(), Some(Path::new("/tmp/Photos #1")));

        let mut prefs = Preferences::default();
        assert!(!prefs.remember_file_path(Path::new("art.psd")));
        assert_eq!(prefs.last_folder(), None);
        assert!(prefs.remember_file_path(Path::new("/tmp/art.psd")));
        assert_eq!(prefs.last_folder(), Some(Path::new("/tmp")));
        assert!(!prefs.remember_file_path(Path::new("/tmp/other.psd")));
    }

    #[test]
    fn settings_round_trip_through_a_file() {
        let path = std::env::temp_dir().join(format!(
            "photobear-preferences-test-{}.conf",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);

        let prefs = Preferences {
            history_states: 321,
            ..Preferences::default()
        };
        prefs.save_to(&path);
        assert_eq!(Preferences::load_from(&path), prefs);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("conf.tmp"));
    }

    #[test]
    fn recovery_and_file_history_live_beside_the_settings_file() {
        let settings = Path::new("/tmp/photobear/settings.conf");
        assert_eq!(
            state_file_from(settings, "recovery"),
            PathBuf::from("/tmp/photobear/recovery")
        );
        assert_eq!(
            state_file_from(settings, "recent-files"),
            PathBuf::from("/tmp/photobear/recent-files")
        );
        assert_eq!(
            state_file_from(settings, "last-session"),
            PathBuf::from("/tmp/photobear/last-session")
        );
        assert_eq!(
            state_file_from(Path::new("settings.conf"), "recovery"),
            PathBuf::from("recovery")
        );
    }

    #[test]
    fn history_states_are_clamped_to_the_panel_bounds() {
        let mut prefs = Preferences::default();
        assert!(prefs.set_history_states(500));
        assert_eq!(prefs.history_states(), 500);
        assert!(!prefs.set_history_states(500));

        prefs.set_history_states(1);
        assert_eq!(prefs.history_states(), MIN_HISTORY_STATES);
        prefs.set_history_states(usize::MAX);
        assert_eq!(prefs.history_states(), MAX_HISTORY_STATES);
        assert_eq!(
            Preferences::from_conf("history_states=99999").history_states(),
            MAX_HISTORY_STATES
        );
    }
}
