//! Reusable egui editor UI (viewport, tool strip, options bar, docks, dialogs, menus, and
//! embeddable workspace controller) shared by ImageBear and CutBear.

pub mod canvas_cache;
pub mod fill_status;
pub mod icons;
pub mod panels;
pub mod shortcuts;
pub mod theme;
pub mod viewport;
pub mod workspace;

pub use canvas_cache::{
    CanvasTextureCache, DEFAULT_TILE_TEXTURE_BUDGET_BYTES, ThumbnailCache, clamped_tile_doc_rect,
};
pub use panels::color_panel::{MAX_RECENT_COLORS, remember_recent_color};
pub use panels::dialogs::{
    AdjustmentDialog, AdjustmentDialogMode, BlendingOptionsDialog, CanvasSizeDialog, FilterDialog,
    FilterDialogMode, ImageSizeDialog, SelectionFillDialog, SelectionStrokeDialog, StyleTab,
    show_adjustment_modal, show_blending_options_modal, show_canvas_size_modal, show_fill_modal,
    show_filter_modal, show_image_size_modal, show_stroke_modal,
};
pub use panels::menus::{
    EditorMenuAction, show_edit_menu, show_filter_menu, show_image_menu, show_layer_menu,
    show_select_menu, show_view_canvas_items,
};
pub use panels::options_bar::{
    OptionsBarAction, SavedBrush, ToolOptions, show_options_bar, show_options_bar_with_tail,
};
pub use panels::right_dock::{
    BotDockTab, HostDockTab, MAX_HISTORY_MEMORY_MB, MAX_HISTORY_STATES, MIN_HISTORY_MEMORY_MB,
    MIN_HISTORY_STATES, MidDockTab, RightDockAction, RightDockState, TopDockTab,
    show_mini_dock_rail, show_mini_dock_rail_with_host, show_right_dock, show_right_dock_with_host,
};
pub use panels::tool_strip::show_tool_strip;
pub use shortcuts::{ShortcutAction, ShortcutBinding, ShortcutKey, ShortcutSettings};
pub use theme::{
    ThemeBrightness, ThemePalette, apply_theme, current_palette, palette, set_palette,
};
pub use viewport::{
    CanvasScreenTransform, EditSession, FreeTransformState, RulerUnit, TransformQuickOp,
    TransformRecipe, TransformSubMode, ViewportAction, ViewportState,
};
pub use workspace::{
    DeleteShortcutOutcome, DockHistoryChange, DocumentViewState, EditorActionOutcome,
    EditorShortcutOutcome, EditorWorkspace, delete_shortcut_target,
};
