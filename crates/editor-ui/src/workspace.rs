//! Embeddable editor workspace controller and per-document viewport/cache state.

use editor_core::document::{LayerAlign, LayerDistribute};
use editor_core::{
    AdjustmentOp, CanvasDoc, ColorRgba8, FilterOp, HealingMode, ImageClipboard, LayerStyles,
    PaintTarget, PasteMode, RecipeStep, SelectionOp, ToolId, apply_adjustment_commit,
    apply_filter_commit, decode_image_bytes_rgba,
};
use egui::{Key, Modifiers};

use crate::canvas_cache::{CanvasTextureCache, DEFAULT_TILE_TEXTURE_BUDGET_BYTES, ThumbnailCache};
use crate::fill_status::{FillCommand, status_for};
use crate::panels::dialogs::{
    AdjustmentDialog, BlendingOptionsDialog, CanvasSizeDialog, FillDialogOutcome, FilterDialog,
    ImageSizeDialog, SelectionFillDialog, SelectionStrokeDialog, show_adjustment_modal,
    show_blending_options_modal, show_canvas_size_modal, show_fill_modal, show_filter_modal,
    show_image_size_modal, show_stroke_modal,
};
use crate::panels::menus::EditorMenuAction;
use crate::panels::options_bar::{OptionsBarAction, ToolOptions, show_options_bar_with_tail};
use crate::panels::right_dock::{
    HostDockTab, RightDockAction, RightDockState, show_mini_dock_rail_with_host,
    show_right_dock_with_host,
};
use crate::panels::tool_strip::show_tool_strip;
use crate::shortcuts::{ShortcutAction, ShortcutSettings};
use crate::viewport::{
    CanvasScreenTransform, RulerUnit, TransformQuickOp, TransformRecipe, ViewportAction,
    ViewportState,
};

/// Per-document viewport camera, GPU tile cache, and layer/navigator thumbnails.
pub struct DocumentViewState {
    pub viewport: ViewportState,
    pub tex_cache: CanvasTextureCache,
    pub thumb_cache: ThumbnailCache,
    pub thumb_gen: u64,
    pub last_hist_len: usize,
    pub last_hist_idx: usize,
    pub last_active_id: u64,
}

impl Default for DocumentViewState {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentViewState {
    pub fn new() -> Self {
        Self::with_texture_budget(DEFAULT_TILE_TEXTURE_BUDGET_BYTES)
    }

    pub fn with_texture_budget(budget_bytes: usize) -> Self {
        let mut viewport = ViewportState::new();
        viewport.request_fit();
        let mut tex_cache = CanvasTextureCache::new();
        tex_cache.set_budget(budget_bytes);
        Self {
            viewport,
            tex_cache,
            thumb_cache: ThumbnailCache::default(),
            thumb_gen: 1,
            last_hist_len: 0,
            last_hist_idx: 0,
            last_active_id: 0,
        }
    }

    /// Initializes a document viewport configured for sign/vinyl work (white paper + physical rulers).
    pub fn new_for_sign_studio(ruler_unit: RulerUnit) -> Self {
        let mut view = Self::new();
        view.viewport.white_paper = true;
        view.viewport.show_rulers = true;
        view.viewport.show_guides = true;
        view.viewport.ruler_unit = ruler_unit;
        view
    }

    /// Rebuilds layer and navigator thumbnails when history, active layer, or dirty tiles change.
    pub fn sync_thumbnails(&mut self, ctx: &egui::Context, doc: &CanvasDoc) {
        let hlen = doc.history.entries().len();
        let hidx = doc.history.current_index();
        let aid = doc.active_layer_id.0;
        if !doc.dirty.is_empty()
            || hlen != self.last_hist_len
            || hidx != self.last_hist_idx
            || aid != self.last_active_id
        {
            self.last_hist_len = hlen;
            self.last_hist_idx = hidx;
            self.last_active_id = aid;
            self.thumb_gen = self.thumb_gen.saturating_add(1);
        }
        self.thumb_cache.sync_if_needed(ctx, doc, self.thumb_gen);
    }
}

/// Host-level shortcut intents returned by [`EditorWorkspace::handle_shortcuts`].
#[derive(Clone, Debug, Default)]
pub struct EditorShortcutOutcome {
    pub space_held: bool,
    pub trigger_new: bool,
    pub trigger_open: bool,
    pub trigger_save: bool,
    pub trigger_save_as: bool,
    pub trigger_save_for_web: bool,
    pub trigger_close_tab: bool,
    pub trigger_cycle_tab: bool,
    pub trigger_preferences: bool,
    pub trigger_screen_mode: bool,
    pub trigger_toggle_panels: bool,
    pub trigger_toggle_docks: bool,
    pub recorded_step: Option<RecipeStep>,
}

/// Host-level intents returned by [`EditorWorkspace::apply_menu_action`].
#[derive(Clone, Debug, Default)]
pub struct EditorActionOutcome {
    pub recorded_step: Option<RecipeStep>,
    pub duplicate_document: bool,
    pub open_preferences: bool,
}

/// History limit changes requested from the History dock pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockHistoryChange {
    States(usize),
    MemoryMb(usize),
}

/// Delete precedence outcome, kept public for host testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteShortcutOutcome {
    Status(&'static str),
    FillDialog,
}

/// Delete precedence: a targeted mask clears its selection; a pixel selection clears to
/// transparency except on a locked Background layer, which opens the Fill dialog; with no selection
/// Delete removes the selected layer.
pub fn delete_shortcut_target(doc: &mut CanvasDoc) -> DeleteShortcutOutcome {
    use DeleteShortcutOutcome::{FillDialog, Status};

    if doc.paint_target == PaintTarget::LayerMask {
        if doc.selection.is_empty() {
            return Status("Select an area to clear the mask");
        }
        return if doc.delete_selected_mask_pixels() {
            Status("Cleared mask selection")
        } else {
            Status("Nothing to clear in the mask selection")
        };
    }

    if doc.selection.is_empty() {
        let id = doc.active_layer_id;
        if doc.is_background_locked(id) {
            Status("Background layer is locked")
        } else if doc.delete_layer(id) {
            Status("Deleted layer")
        } else {
            Status("Cannot delete the only layer")
        }
    } else if doc.is_background_locked(doc.active_layer_id) {
        FillDialog
    } else if doc.delete_selected_pixels() {
        Status("Deleted selected pixels")
    } else if doc.active_layer().is_some_and(|l| l.lock_alpha) {
        Status("Layer alpha is locked")
    } else if doc.active_layer().is_some_and(|l| l.as_raster().is_none()) {
        Status("Delete needs a raster layer")
    } else {
        Status("Nothing to delete in the selection")
    }
}

/// True when the pointer press that started this frame landed on the canvas, not on a panel.
fn canvas_pointer_pressed(ctx: &egui::Context, view: &DocumentViewState) -> bool {
    let canvas = view.viewport.canvas_rect();
    ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|pos| canvas.contains(pos))
    })
}

/// Shared editor state (tools, docks, modals, clipboard, shortcuts) that edits any `&mut CanvasDoc`.
pub struct EditorWorkspace {
    pub active_tool: ToolId,
    pub tool_opts: ToolOptions,
    pub tool_strip_double_col: bool,
    pub right_dock_open: bool,
    pub right_dock_state: RightDockState,
    pub recent_colors: Vec<ColorRgba8>,
    pub style_clipboard: Option<LayerStyles>,
    pub clipboard: Option<ImageClipboard>,
    pub last_filter: Option<FilterOp>,
    pub shortcuts: ShortcutSettings,
    pub status_message: Option<String>,
    /// True after a UI field or button takes focus. Tab stays focus navigation until the user
    /// clicks back on the canvas, so Enter-then-Tab cannot hide the panels.
    suppress_tab_panels: bool,
    /// Optional OS clipboard PNG writer hook supplied by the host shell.
    pub system_clipboard_write: Option<fn(&ImageClipboard) -> bool>,
    /// Optional OS clipboard PNG reader hook supplied by the host shell.
    pub system_clipboard_read: Option<fn() -> Option<Vec<u8>>>,
    pub blending_dialog: Option<BlendingOptionsDialog>,
    pub adjustment_dialog: Option<AdjustmentDialog>,
    pub filter_dialog: Option<FilterDialog>,
    pub image_size_dialog: Option<ImageSizeDialog>,
    pub canvas_size_dialog: Option<CanvasSizeDialog>,
    pub fill_dialog: Option<SelectionFillDialog>,
    pub stroke_dialog: Option<SelectionStrokeDialog>,
    pub feather_open: bool,
    pub feather_radius: f32,
    pub expand_open: bool,
    pub expand_delta: i32,
    pub border_open: bool,
    pub border_width: u32,
    pub smooth_open: bool,
    pub smooth_radius: u32,
    pub transform_selection_open: bool,
    pub transform_selection_x: f32,
    pub transform_selection_y: f32,
    pub transform_selection_width: f32,
    pub transform_selection_height: f32,
    pub transform_selection_angle: f32,
    pub color_range_open: bool,
    pub color_range_target: [u8; 3],
    pub color_range_tolerance: u8,
    pub color_range_contiguous: bool,
    pub color_range_op: SelectionOp,
    pub refine_edge_open: bool,
    pub refine_smooth: u32,
    pub refine_feather: f32,
    pub refine_contrast: f32,
    pub refine_shift: i32,
    pub save_selection_open: bool,
    pub save_selection_name: String,
    pub load_selection_open: bool,
    pub load_selection_choice: String,
}

impl Default for EditorWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorWorkspace {
    pub fn new() -> Self {
        Self {
            active_tool: ToolId::Brush,
            tool_opts: ToolOptions::default(),
            tool_strip_double_col: false,
            right_dock_open: true,
            right_dock_state: RightDockState::default(),
            recent_colors: Vec::new(),
            style_clipboard: None,
            clipboard: None,
            last_filter: None,
            shortcuts: ShortcutSettings::default(),
            status_message: None,
            suppress_tab_panels: false,
            system_clipboard_write: None,
            system_clipboard_read: None,
            blending_dialog: None,
            adjustment_dialog: None,
            filter_dialog: None,
            image_size_dialog: None,
            canvas_size_dialog: None,
            fill_dialog: None,
            stroke_dialog: None,
            feather_open: false,
            feather_radius: 5.0,
            expand_open: false,
            expand_delta: 4,
            border_open: false,
            border_width: 4,
            smooth_open: false,
            smooth_radius: 3,
            transform_selection_open: false,
            transform_selection_x: 0.0,
            transform_selection_y: 0.0,
            transform_selection_width: 100.0,
            transform_selection_height: 100.0,
            transform_selection_angle: 0.0,
            color_range_open: false,
            color_range_target: [0, 0, 0],
            color_range_tolerance: 32,
            color_range_contiguous: true,
            color_range_op: SelectionOp::Replace,
            refine_edge_open: false,
            refine_smooth: 0,
            refine_feather: 0.0,
            refine_contrast: 0.0,
            refine_shift: 0,
            save_selection_open: false,
            save_selection_name: String::new(),
            load_selection_open: false,
            load_selection_choice: String::new(),
        }
    }

    pub fn modal_open(&self) -> bool {
        self.blending_dialog.is_some()
            || self.adjustment_dialog.is_some()
            || self.filter_dialog.is_some()
            || self.image_size_dialog.is_some()
            || self.canvas_size_dialog.is_some()
            || self.fill_dialog.is_some()
            || self.stroke_dialog.is_some()
            || self.feather_open
            || self.expand_open
            || self.border_open
            || self.smooth_open
            || self.transform_selection_open
            || self.color_range_open
            || self.refine_edge_open
            || self.save_selection_open
            || self.load_selection_open
    }

    /// True while an adjustment or filter dialog holds a live uncommitted document preview.
    pub fn has_live_preview_modal(&self) -> bool {
        self.adjustment_dialog.is_some() || self.filter_dialog.is_some()
    }

    /// Discards or closes any open editing modals (restoring adjustment/filter live previews first).
    pub fn clear_active_modals(&mut self, doc: Option<&mut CanvasDoc>) {
        if let Some(doc) = doc {
            if let Some(adj) = self.adjustment_dialog.take() {
                adj.restore_uncommitted(doc);
            }
            if let Some(filt) = self.filter_dialog.take() {
                filt.restore_uncommitted(doc);
            }
        } else {
            self.adjustment_dialog = None;
            self.filter_dialog = None;
        }
        self.blending_dialog = None;
        self.image_size_dialog = None;
        self.canvas_size_dialog = None;
        self.fill_dialog = None;
        self.stroke_dialog = None;
        self.feather_open = false;
        self.expand_open = false;
        self.border_open = false;
        self.smooth_open = false;
        self.transform_selection_open = false;
        self.color_range_open = false;
        self.refine_edge_open = false;
        self.save_selection_open = false;
        self.load_selection_open = false;
    }

    /// Commits any active Free Transform, Crop, or paint stroke session on `doc`.
    pub fn commit_edit_session(
        &mut self,
        doc: &mut CanvasDoc,
        view: &mut DocumentViewState,
    ) -> bool {
        let filter = self.tool_opts.transform_filter;
        let delete_cropped = self.tool_opts.crop.delete_cropped_pixels;
        let crop_angle = self.tool_opts.crop.angle;
        let had_crop = view.viewport.crop_rect.is_some();
        let committed = view
            .viewport
            .commit_edit_session(doc, filter, delete_cropped, crop_angle);
        if had_crop {
            self.clear_crop_target_size();
        }
        committed
    }

    /// A typed pixel size belongs to one crop session, never the next one.
    fn clear_crop_target_size(&mut self) {
        self.tool_opts.crop.target_size = None;
    }

    fn commit_active_crop(&mut self, doc: &mut CanvasDoc, view: &mut DocumentViewState) -> bool {
        let delete_cropped = self.tool_opts.crop.delete_cropped_pixels;
        let crop_angle = self.tool_opts.crop.angle;
        let committed = view.viewport.commit_crop(doc, delete_cropped, crop_angle);
        self.clear_crop_target_size();
        committed
    }

    fn cancel_active_crop(&mut self, view: &mut DocumentViewState) {
        view.viewport.cancel_crop();
        self.clear_crop_target_size();
    }

    /// Ends any edit session in `view` without applying it; used before a tab is closed.
    pub fn discard_edit_session(&mut self, doc: &mut CanvasDoc, view: &mut DocumentViewState) {
        let had_crop = view.viewport.crop_rect.is_some();
        view.viewport.discard_edit_session(doc);
        if had_crop {
            self.clear_crop_target_size();
        }
    }

    pub fn show_tool_strip(&mut self, ui: &mut egui::Ui, doc: &mut CanvasDoc) {
        show_tool_strip(
            ui,
            &mut self.active_tool,
            &mut self.tool_opts,
            doc,
            &mut self.tool_strip_double_col,
        );
    }

    pub fn show_options_bar_with_tail(
        &mut self,
        ui: &mut egui::Ui,
        doc: &mut CanvasDoc,
        view: &mut DocumentViewState,
        tail_ui: impl FnOnce(&mut egui::Ui),
    ) -> OptionsBarAction {
        show_options_bar_with_tail(
            ui,
            self.active_tool,
            &mut self.tool_opts,
            doc,
            &mut view.viewport,
            tail_ui,
        )
    }

    pub fn show_mini_dock_rail_with_host(&mut self, ui: &mut egui::Ui, host_tooltip: Option<&str>) {
        show_mini_dock_rail_with_host(
            ui,
            &mut self.right_dock_state,
            &mut self.right_dock_open,
            host_tooltip,
        );
    }

    pub fn show_right_dock_with_host(
        &mut self,
        ui: &mut egui::Ui,
        doc: &mut CanvasDoc,
        view: &mut DocumentViewState,
        host_tab: Option<HostDockTab<'_>>,
    ) -> RightDockAction {
        show_right_dock_with_host(
            ui,
            doc,
            &mut view.viewport,
            &view.thumb_cache,
            &mut self.right_dock_state,
            &mut self.recent_colors,
            self.style_clipboard.is_some(),
            host_tab,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_viewport_with_overlay(
        &mut self,
        ui: &mut egui::Ui,
        doc: &mut CanvasDoc,
        view: &mut DocumentViewState,
        space_held: bool,
        overlay: impl FnMut(&egui::Painter, &CanvasScreenTransform),
    ) -> ViewportAction {
        view.viewport.show_with_overlay(
            ui,
            doc,
            &mut view.tex_cache,
            self.active_tool,
            &mut self.tool_opts,
            space_held,
            &mut self.status_message,
            overlay,
        )
    }

    pub fn copy_to_clipboard(&mut self, doc: &CanvasDoc) {
        let had_selection = !doc.selection.is_empty();
        let Some(payload) = doc.copy_selection_to_clipboard() else {
            self.status_message =
                Some("Copy needs a raster, text, vector, or embedded-object layer".to_string());
            return;
        };
        let (width, height) = (payload.width, payload.height);
        let desktop_clipboard = self
            .system_clipboard_write
            .is_some_and(|write_fn| write_fn(&payload));
        self.clipboard = Some(payload);
        let copied = if had_selection {
            format!("Copied {width}x{height} selection")
        } else {
            format!("Copied layer content ({width}x{height})")
        };
        self.status_message = Some(if desktop_clipboard {
            copied
        } else {
            format!("{copied} (in-app clipboard)")
        });
    }

    pub fn cut_to_clipboard(&mut self, doc: &mut CanvasDoc) {
        let Some(payload) = doc.cut_selection_to_clipboard() else {
            self.status_message = Some("Cut needs a selection on a raster layer".to_string());
            return;
        };
        let (width, height) = (payload.width, payload.height);
        let desktop_clipboard = self
            .system_clipboard_write
            .is_some_and(|write_fn| write_fn(&payload));
        self.clipboard = Some(payload);
        self.status_message = Some(if desktop_clipboard {
            format!("Cut {width}x{height} selection")
        } else {
            format!("Cut {width}x{height} selection (in-app clipboard)")
        });
    }

    pub fn paste_from_clipboard(&mut self, doc: &mut CanvasDoc, mode: PasteMode) {
        if let Some(payload) = self.clipboard.clone() {
            let pasted = doc.paste_clipboard(&payload, mode);
            self.status_message = Some(if pasted.is_some() {
                match mode {
                    PasteMode::Normal => "Pasted layer".to_string(),
                    PasteMode::Into => "Pasted into selection".to_string(),
                    PasteMode::Outside => "Pasted outside selection".to_string(),
                }
            } else if mode != PasteMode::Normal {
                "Paste Into/Outside needs an active selection".to_string()
            } else {
                "Paste failed".to_string()
            });
            return;
        }

        let Some(bytes) = self.system_clipboard_read.and_then(|read_fn| read_fn()) else {
            self.status_message =
                Some("Clipboard is empty — copy layer pixels or an image first".to_string());
            return;
        };
        let (width, height, rgba) = match decode_image_bytes_rgba(&bytes) {
            Ok(decoded) => decoded,
            Err(err) => {
                self.status_message = Some(format!("Clipboard paste failed: {err}"));
                return;
            }
        };
        let (doc_w, doc_h) = (doc.width, doc.height);
        let Some(payload) =
            ImageClipboard::centered("Clipboard", doc_w, doc_h, width, height, rgba)
        else {
            self.status_message = Some("Clipboard image is empty".to_string());
            return;
        };
        self.clipboard = Some(payload.clone());
        let pasted = doc.paste_clipboard(&payload, mode);
        self.status_message = Some(if pasted.is_some() {
            format!("Pasted {width}x{height} image from clipboard")
        } else if mode != PasteMode::Normal {
            "Paste Into/Outside needs an active selection".to_string()
        } else {
            "Clipboard paste failed".to_string()
        });
    }

    pub fn run_quick_transform(
        &mut self,
        doc: &mut CanvasDoc,
        view: &mut DocumentViewState,
        op: TransformQuickOp,
    ) {
        let filter = self.tool_opts.transform_filter;
        if view.viewport.free_transform.is_some() {
            view.viewport.apply_transform_quick_op(op);
            return;
        }
        let id = doc.active_layer_id;
        match op {
            TransformQuickOp::FlipH => {
                if doc.flip_layer(id, true) {
                    view.viewport.last_transform = Some(TransformRecipe::FlipH);
                }
            }
            TransformQuickOp::FlipV => {
                if doc.flip_layer(id, false) {
                    view.viewport.last_transform = Some(TransformRecipe::FlipV);
                }
            }
            TransformQuickOp::Rotate180 => {
                view.viewport.begin_free_transform(doc);
                view.viewport
                    .apply_transform_quick_op(TransformQuickOp::Rotate180);
                view.viewport.commit_free_transform(doc, filter);
            }
            TransformQuickOp::Rotate90CW => {
                view.viewport.begin_free_transform(doc);
                view.viewport
                    .apply_transform_quick_op(TransformQuickOp::Rotate90CW);
                view.viewport.commit_free_transform(doc, filter);
            }
            TransformQuickOp::Rotate90CCW => {
                view.viewport.begin_free_transform(doc);
                view.viewport
                    .apply_transform_quick_op(TransformQuickOp::Rotate90CCW);
                view.viewport.commit_free_transform(doc, filter);
            }
        }
    }

    pub fn repeat_last_transform(&mut self, doc: &mut CanvasDoc, view: &mut DocumentViewState) {
        let message = if view.viewport.active_edit_session().is_some() {
            "Finish the current edit before repeating a transform"
        } else if view.viewport.repeat_last_transform(doc) {
            "Repeated last transform"
        } else {
            "No transform to repeat"
        };
        self.status_message = Some(message.to_string());
    }

    pub fn align_selected_layers(&mut self, doc: &mut CanvasDoc, align: LayerAlign) {
        let moved = doc.align_selected_layers(align);
        self.status_message = Some(if moved {
            "Aligned layers".to_string()
        } else {
            "Select at least two movable layers to align".to_string()
        });
    }

    pub fn distribute_selected_layers(&mut self, doc: &mut CanvasDoc, axis: LayerDistribute) {
        let moved = doc.distribute_selected_layers(axis);
        self.status_message = Some(if moved {
            "Distributed layers".to_string()
        } else {
            "Select at least three movable layers to distribute".to_string()
        });
    }

    pub fn adjust_active_brush_size(&mut self, delta: f32) {
        let target = match self.active_tool {
            ToolId::Brush => Some(&mut self.tool_opts.brush.diameter),
            ToolId::Pencil => Some(&mut self.tool_opts.pencil.diameter),
            ToolId::Eraser => Some(&mut self.tool_opts.eraser.diameter),
            ToolId::BackgroundEraser => Some(&mut self.tool_opts.background_eraser.diameter),
            ToolId::CloneStamp => Some(&mut self.tool_opts.clone_stamp.diameter),
            ToolId::SpotHealing if self.tool_opts.healing.mode != HealingMode::Patch => {
                Some(&mut self.tool_opts.healing.diameter)
            }
            ToolId::BlurSharpen => Some(&mut self.tool_opts.filter_brush.diameter),
            ToolId::DodgeBurn => Some(&mut self.tool_opts.dodge_burn.diameter),
            _ => None,
        };
        if let Some(d) = target {
            *d = (*d + delta).clamp(1.0, 500.0);
        }
    }

    pub fn adjust_active_brush_hardness(&mut self, delta: f32) {
        let target = match self.active_tool {
            ToolId::Brush => Some(&mut self.tool_opts.brush.hardness),
            ToolId::Eraser => Some(&mut self.tool_opts.eraser.hardness),
            ToolId::BackgroundEraser => Some(&mut self.tool_opts.background_eraser.hardness),
            ToolId::CloneStamp => Some(&mut self.tool_opts.clone_stamp.hardness),
            ToolId::SpotHealing if self.tool_opts.healing.mode != HealingMode::Patch => {
                Some(&mut self.tool_opts.healing.hardness)
            }
            ToolId::BlurSharpen => Some(&mut self.tool_opts.filter_brush.hardness),
            ToolId::DodgeBurn => Some(&mut self.tool_opts.dodge_burn.hardness),
            _ => None,
        };
        if let Some(h) = target {
            *h = (*h + delta).clamp(0.0, 1.0);
        }
    }

    pub fn handle_shortcuts(
        &mut self,
        ctx: &egui::Context,
        doc: &mut CanvasDoc,
        view: &mut DocumentViewState,
        allow_shortcuts: bool,
        allow_tab_panel_keys: bool,
    ) -> EditorShortcutOutcome {
        let mut outcome = EditorShortcutOutcome::default();
        let widget_focused =
            ctx.text_edit_focused() || ctx.memory(|memory| memory.focused().is_some());
        if canvas_pointer_pressed(ctx, view) {
            self.suppress_tab_panels = false;
        } else if widget_focused {
            self.suppress_tab_panels = true;
        }
        if !allow_shortcuts || ctx.text_edit_focused() || self.modal_open() {
            return outcome;
        }

        let shortcuts = self.shortcuts.clone();
        if ctx.input(|i| shortcuts.binding(ShortcutAction::Preferences).matches(i)) {
            outcome.trigger_preferences = true;
            return outcome;
        }

        let tool_before = self.active_tool;
        let mut trigger_free_transform = false;
        let mut trigger_repeat_transform = false;
        let mut trigger_open_adj: Option<AdjustmentOp> = None;
        let mut commit_active = false;
        let mut cancel_active = false;
        let mut size_delta: Option<f32> = None;
        let mut hardness_delta: Option<f32> = None;
        let mut trigger_group = false;
        let mut trigger_ungroup = false;
        let mut trigger_repeat_filter = false;
        let mut trigger_copy = false;
        let mut trigger_cut = false;
        let mut trigger_paste: Option<PasteMode> = None;
        let mut trigger_toggle_grid = false;
        let mut trigger_toggle_snap = false;
        let mut arrange: Option<u8> = None;
        let mut delete_pressed = false;
        let mut trigger_merge_visible = false;
        let mut nudge: Option<(i32, i32)> = None;
        let mut trigger_image_size = false;
        let mut trigger_canvas_size = false;
        let mut fill_foreground = false;
        let mut fill_background = false;
        let mut trigger_fill_dialog = false;

        ctx.input(|i| {
            outcome.space_held = i.key_down(Key::Space);

            let cmd = i.modifiers.command;
            let shift = i.modifiers.shift;
            let alt = i.modifiers.alt;
            let pressed = |action: ShortcutAction| shortcuts.binding(action).matches(i);

            for event in &i.events {
                match event {
                    egui::Event::Copy => trigger_copy = true,
                    egui::Event::Cut => trigger_cut = true,
                    egui::Event::Paste(_) if trigger_paste.is_none() => {
                        trigger_paste = Some(PasteMode::Normal);
                    }
                    _ => {}
                }
            }

            if pressed(ShortcutAction::NewLayer) {
                let n = doc.layers.len() + 1;
                doc.add_raster_layer(format!("Layer {n}"));
            } else if pressed(ShortcutAction::NewDocument) {
                outcome.trigger_new = true;
            } else if pressed(ShortcutAction::OpenImage) {
                outcome.trigger_open = true;
            } else if pressed(ShortcutAction::CloseTab) {
                outcome.trigger_close_tab = true;
            } else if pressed(ShortcutAction::Copy) {
                trigger_copy = true;
            } else if pressed(ShortcutAction::Cut) {
                trigger_cut = true;
            } else if pressed(ShortcutAction::Paste) {
                trigger_paste = Some(PasteMode::Normal);
            } else if pressed(ShortcutAction::SaveForWeb) {
                outcome.trigger_save_for_web = true;
            } else if pressed(ShortcutAction::SaveAs) {
                outcome.trigger_save_as = true;
            } else if pressed(ShortcutAction::Save) {
                outcome.trigger_save = true;
            } else if pressed(ShortcutAction::Redo) {
                if view.viewport.active_edit_session().is_none() {
                    doc.redo();
                }
            } else if pressed(ShortcutAction::Undo) {
                if view.viewport.active_edit_session().is_none() {
                    doc.undo();
                }
            } else if pressed(ShortcutAction::FreeTransform) {
                trigger_free_transform = true;
            } else if pressed(ShortcutAction::Group) {
                trigger_group = true;
            } else if pressed(ShortcutAction::Ungroup) {
                trigger_ungroup = true;
            } else if pressed(ShortcutAction::DuplicateLayer) {
                doc.layer_via_copy();
            } else if pressed(ShortcutAction::MergeDown) {
                doc.merge_down(doc.active_layer_id);
            } else if pressed(ShortcutAction::MergeVisible) {
                trigger_merge_visible = true;
            } else if pressed(ShortcutAction::SelectAll) {
                doc.select_all();
            } else if pressed(ShortcutAction::Deselect) {
                doc.deselect();
            } else if pressed(ShortcutAction::FitOnScreen) {
                view.viewport.fit_to_last_rect(doc);
            } else if pressed(ShortcutAction::Zoom100) {
                view.viewport.set_zoom_100(doc);
            } else if cmd && i.key_pressed(Key::Tab) {
                outcome.trigger_cycle_tab = true;
            } else if cmd && shift && !alt && i.key_pressed(Key::V) {
                trigger_paste = Some(PasteMode::Into);
            } else if cmd && alt && !shift && i.key_pressed(Key::V) {
                trigger_paste = Some(PasteMode::Outside);
            } else if cmd && alt && shift && i.key_pressed(Key::E) {
                doc.stamp_visible();
            } else if cmd && shift && i.key_pressed(Key::T) {
                trigger_repeat_transform = true;
            } else if cmd && alt && i.key_pressed(Key::G) {
                doc.toggle_clipping_mask(doc.active_layer_id);
            } else if cmd && shift && i.key_pressed(Key::J) {
                doc.layer_via_cut();
            } else if cmd && i.key_pressed(Key::F) {
                trigger_repeat_filter = true;
            } else if cmd && alt && shift && i.key_pressed(Key::L) {
                doc.auto_contrast();
            } else if cmd && shift && i.key_pressed(Key::L) {
                doc.auto_tone();
            } else if cmd && i.key_pressed(Key::L) {
                trigger_open_adj = Some(AdjustmentOp::Levels {
                    in_black: 0.0,
                    in_white: 1.0,
                    gamma: 1.0,
                    out_black: 0.0,
                    out_white: 1.0,
                });
            } else if cmd && i.key_pressed(Key::M) {
                trigger_open_adj = Some(AdjustmentOp::Curves {
                    points: vec![[0.0, 0.0], [1.0, 1.0]],
                });
            } else if cmd && shift && i.key_pressed(Key::U) {
                let aid = doc.active_layer_id;
                if apply_adjustment_commit(doc, aid, &AdjustmentOp::Desaturate) {
                    outcome.recorded_step = Some(RecipeStep::adjustment(AdjustmentOp::Desaturate));
                }
            } else if cmd && i.key_pressed(Key::U) {
                trigger_open_adj = Some(AdjustmentOp::HueSaturation {
                    hue_deg: 0.0,
                    saturation: 0.0,
                    lightness: 0.0,
                });
            } else if cmd && alt && !shift && i.key_pressed(Key::I) {
                trigger_image_size = true;
            } else if cmd && alt && !shift && i.key_pressed(Key::C) {
                trigger_canvas_size = true;
            } else if cmd && i.key_pressed(Key::I) && !shift {
                let aid = doc.active_layer_id;
                if apply_adjustment_commit(doc, aid, &AdjustmentOp::Invert) {
                    outcome.recorded_step = Some(RecipeStep::adjustment(AdjustmentOp::Invert));
                }
            } else if cmd && shift && i.key_pressed(Key::I) {
                doc.invert_selection();
            } else if cmd && shift && i.key_pressed(Key::CloseBracket) {
                arrange = Some(0);
            } else if cmd && i.key_pressed(Key::CloseBracket) {
                arrange = Some(1);
            } else if cmd && shift && i.key_pressed(Key::OpenBracket) {
                arrange = Some(3);
            } else if cmd && i.key_pressed(Key::OpenBracket) {
                arrange = Some(2);
            } else if cmd && i.key_pressed(Key::R) {
                view.viewport.show_rulers = !view.viewport.show_rulers;
            } else if cmd && i.key_pressed(Key::Quote) {
                trigger_toggle_grid = true;
            } else if cmd && shift && i.key_pressed(Key::Semicolon) {
                trigger_toggle_snap = true;
            } else if cmd && !shift && i.key_pressed(Key::Semicolon) {
                view.viewport.show_guides = !view.viewport.show_guides;
            } else if cmd && (i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)) {
                view.viewport.step_zoom(1.25);
            } else if cmd && i.key_pressed(Key::Minus) {
                view.viewport.step_zoom(0.8);
            } else if allow_tab_panel_keys
                && !view.viewport.text_edit_active()
                && !self.suppress_tab_panels
                && (i.modifiers == Modifiers::NONE || i.modifiers == Modifiers::SHIFT)
                && i.key_pressed(Key::Tab)
            {
                if shift {
                    outcome.trigger_toggle_docks = true;
                } else {
                    outcome.trigger_toggle_panels = true;
                }
            } else if i.modifiers == Modifiers::SHIFT && i.key_pressed(Key::Backspace) {
                trigger_fill_dialog = true;
            } else if i.modifiers == Modifiers::ALT
                && (i.key_pressed(Key::Backspace) || i.key_pressed(Key::Delete))
            {
                fill_foreground = true;
            } else if cmd
                && !alt
                && !shift
                && (i.key_pressed(Key::Backspace) || i.key_pressed(Key::Delete))
            {
                fill_background = true;
            } else if view.viewport.active_edit_session().is_none()
                && !view.viewport.text_edit_active()
                && (i.modifiers == Modifiers::NONE || i.modifiers == Modifiers::SHIFT)
                && (i.key_pressed(Key::ArrowLeft)
                    || i.key_pressed(Key::ArrowRight)
                    || i.key_pressed(Key::ArrowUp)
                    || i.key_pressed(Key::ArrowDown))
            {
                let amount = if shift { 10 } else { 1 };
                let dx = if i.key_pressed(Key::ArrowLeft) {
                    -amount
                } else if i.key_pressed(Key::ArrowRight) {
                    amount
                } else {
                    0
                };
                let dy = if i.key_pressed(Key::ArrowUp) {
                    -amount
                } else if i.key_pressed(Key::ArrowDown) {
                    amount
                } else {
                    0
                };
                nudge = Some((dx, dy));
            // Shift + a printable key is also how capitals and braces are typed,
            // so these only run when the canvas is not taking text input.
            } else if shift && !view.viewport.text_edit_active() && i.key_pressed(Key::OpenBracket)
            {
                hardness_delta = Some(-0.10);
            } else if shift && !view.viewport.text_edit_active() && i.key_pressed(Key::CloseBracket)
            {
                hardness_delta = Some(0.10);
            } else if i.modifiers == Modifiers::SHIFT
                && !view.viewport.text_edit_active()
                && i.key_pressed(Key::B)
            {
                self.active_tool = if self.active_tool == ToolId::Pencil {
                    ToolId::Brush
                } else {
                    ToolId::Pencil
                };
            } else if i.modifiers == Modifiers::SHIFT
                && !view.viewport.text_edit_active()
                && i.key_pressed(Key::E)
            {
                self.active_tool = if self.active_tool == ToolId::BackgroundEraser {
                    ToolId::Eraser
                } else {
                    ToolId::BackgroundEraser
                };
            } else if i.modifiers == Modifiers::NONE && !view.viewport.text_edit_active() {
                if i.key_pressed(Key::Q) {
                    doc.toggle_quick_mask();
                } else if i.key_pressed(Key::V) {
                    self.active_tool = ToolId::Move;
                } else if i.key_pressed(Key::C) {
                    self.active_tool = ToolId::Crop;
                } else if i.key_pressed(Key::B) {
                    self.active_tool = ToolId::Brush;
                } else if i.key_pressed(Key::E) {
                    self.active_tool = ToolId::Eraser;
                } else if i.key_pressed(Key::H) {
                    self.active_tool = ToolId::Hand;
                } else if i.key_pressed(Key::Z) {
                    self.active_tool = ToolId::Zoom;
                } else if i.key_pressed(Key::F) {
                    outcome.trigger_screen_mode = true;
                } else if i.key_pressed(Key::M) {
                    self.active_tool = ToolId::Marquee;
                } else if i.key_pressed(Key::L) {
                    self.active_tool = ToolId::Lasso;
                } else if i.key_pressed(Key::W) {
                    self.active_tool = ToolId::MagicWand;
                } else if i.key_pressed(Key::I) {
                    self.active_tool = ToolId::Eyedropper;
                } else if i.key_pressed(Key::J) {
                    self.active_tool = ToolId::SpotHealing;
                } else if i.key_pressed(Key::S) {
                    self.active_tool = ToolId::CloneStamp;
                } else if i.key_pressed(Key::R) {
                    self.active_tool = ToolId::BlurSharpen;
                } else if i.key_pressed(Key::O) {
                    self.active_tool = ToolId::DodgeBurn;
                } else if i.key_pressed(Key::G) {
                    self.active_tool = ToolId::Gradient;
                } else if i.key_pressed(Key::P) {
                    self.active_tool = ToolId::Pen;
                } else if i.key_pressed(Key::T) {
                    self.active_tool = ToolId::Type;
                } else if i.key_pressed(Key::A) {
                    self.active_tool = ToolId::PathSelection;
                } else if i.key_pressed(Key::U) {
                    self.active_tool = ToolId::VectorShape;
                } else if i.key_pressed(Key::X) {
                    doc.swap_fg_bg();
                } else if i.key_pressed(Key::D) {
                    doc.reset_fg_bg();
                } else if i.key_pressed(Key::OpenBracket) {
                    size_delta = Some(-4.0);
                } else if i.key_pressed(Key::CloseBracket) {
                    size_delta = Some(4.0);
                } else if i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace) {
                    delete_pressed = true;
                } else if i.key_pressed(Key::Enter) {
                    commit_active = true;
                } else if i.key_pressed(Key::Escape) {
                    cancel_active = true;
                }
            }
        });

        if self.active_tool != tool_before {
            self.commit_edit_session(doc, view);
        }

        if let Some(sd) = size_delta {
            self.adjust_active_brush_size(sd);
        }
        if let Some(hd) = hardness_delta {
            self.adjust_active_brush_hardness(hd);
        }
        if trigger_copy {
            self.copy_to_clipboard(doc);
        }
        if trigger_cut {
            self.cut_to_clipboard(doc);
        }
        if let Some(mode) = trigger_paste {
            self.paste_from_clipboard(doc, mode);
        }

        if commit_active {
            let filter = self.tool_opts.transform_filter;
            let sel_op = self.tool_opts.selection_op;
            let pen_opts = self.tool_opts.pen;
            if view.viewport.free_transform.is_some() {
                view.viewport.commit_free_transform(doc, filter);
            } else if view.viewport.crop_rect.is_some() {
                self.commit_active_crop(doc, view);
            } else {
                view.viewport.commit_active_lasso(doc, sel_op);
                if view.viewport.has_pen_points() {
                    view.viewport.commit_pen_path(doc, &pen_opts, false);
                }
            }
        }
        if cancel_active {
            view.viewport.cancel_free_transform(doc);
            self.cancel_active_crop(view);
            view.viewport.cancel_active_lasso();
            view.viewport.cancel_pen_path();
        }
        if trigger_free_transform {
            view.viewport.begin_free_transform(doc);
        }
        if trigger_repeat_transform {
            self.repeat_last_transform(doc, view);
        }
        if trigger_group {
            let n = doc.layers.len() + 1;
            let ids = doc.selected_layer_ids();
            doc.group_layers(&ids, format!("Group {n}"));
        }
        if trigger_ungroup {
            let id = doc.active_layer_id;
            doc.ungroup_layer(id);
        }
        if trigger_repeat_filter && let Some(op) = self.last_filter {
            let aid = doc.active_layer_id;
            if apply_filter_commit(doc, aid, op) {
                self.status_message = Some(format!("Applied {}", op.label()));
            } else {
                self.status_message = Some("Filter needs a raster layer".to_string());
            }
        }
        if trigger_toggle_grid {
            view.viewport.show_grid = !view.viewport.show_grid;
            self.status_message = Some(
                if view.viewport.show_grid {
                    "Grid shown"
                } else {
                    "Grid hidden"
                }
                .to_string(),
            );
        }
        if trigger_toggle_snap {
            view.viewport.snap_to_grid = !view.viewport.snap_to_grid;
            self.status_message = Some(
                if view.viewport.snap_to_grid {
                    "Snap to grid enabled"
                } else {
                    "Snap to grid disabled"
                }
                .to_string(),
            );
        }
        if let Some(kind) = arrange {
            let id = doc.active_layer_id;
            match kind {
                0 => {
                    doc.bring_layer_to_front(id);
                }
                1 => {
                    doc.move_layer_up(id);
                }
                2 => {
                    doc.move_layer_down(id);
                }
                _ => {
                    doc.send_layer_to_back(id);
                }
            }
        }
        if delete_pressed {
            match delete_shortcut_target(doc) {
                DeleteShortcutOutcome::Status(message) => {
                    self.status_message = Some(message.to_string());
                }
                DeleteShortcutOutcome::FillDialog => {
                    let mut dialog = SelectionFillDialog::open(doc);
                    dialog.color = doc.background.to_array();
                    self.fill_dialog = Some(dialog);
                    self.status_message =
                        Some("Choose a fill for the background selection".to_string());
                }
            }
        }
        if trigger_merge_visible {
            doc.merge_visible();
            self.status_message = Some("Merged visible layers".to_string());
        }
        if let Some((dx, dy)) = nudge {
            if self.active_tool == ToolId::Move {
                if doc.nudge_selected_layers(dx, dy) {
                    self.status_message = Some(format!("Nudged layers by {dx}, {dy} px"));
                }
            } else if matches!(
                self.active_tool,
                ToolId::Marquee | ToolId::Lasso | ToolId::MagicWand
            ) {
                if doc.nudge_selection(dx, dy) {
                    self.status_message = Some(format!("Nudged selection by {dx}, {dy} px"));
                } else {
                    self.status_message = Some("No selection to nudge".to_string());
                }
            }
        }
        if trigger_fill_dialog {
            self.fill_dialog = Some(SelectionFillDialog::open(doc));
        }
        if fill_foreground {
            let color = doc.foreground;
            let (command, result) = if doc.paint_target == PaintTarget::LayerMask {
                (FillCommand::Mask, doc.fill_selected_mask(color, 1.0))
            } else {
                (FillCommand::Menu, doc.fill_selection(color, 1.0))
            };
            self.status_message = Some(
                status_for(command, result)
                    .unwrap_or_else(|| "Filled with foreground color".to_string()),
            );
        }
        if fill_background {
            let color = doc.background;
            let (command, result) = if doc.paint_target == PaintTarget::LayerMask {
                (FillCommand::Mask, doc.fill_selected_mask(color, 1.0))
            } else {
                (FillCommand::Menu, doc.fill_selection(color, 1.0))
            };
            self.status_message = Some(
                status_for(command, result)
                    .unwrap_or_else(|| "Filled with background color".to_string()),
            );
        }
        if let Some(op) = trigger_open_adj {
            self.adjustment_dialog = AdjustmentDialog::open(doc, op);
        }
        if trigger_image_size {
            self.image_size_dialog = Some(ImageSizeDialog::open(doc));
        }
        if trigger_canvas_size {
            self.canvas_size_dialog = Some(CanvasSizeDialog::open(doc));
        }

        outcome
    }

    pub fn apply_menu_action(
        &mut self,
        doc: &mut CanvasDoc,
        view: &mut DocumentViewState,
        action: EditorMenuAction,
    ) -> EditorActionOutcome {
        let mut outcome = EditorActionOutcome::default();
        match action {
            EditorMenuAction::None => {}
            EditorMenuAction::Cut => self.cut_to_clipboard(doc),
            EditorMenuAction::Copy => self.copy_to_clipboard(doc),
            EditorMenuAction::Paste => self.paste_from_clipboard(doc, PasteMode::Normal),
            EditorMenuAction::PasteInto => self.paste_from_clipboard(doc, PasteMode::Into),
            EditorMenuAction::PasteOutside => self.paste_from_clipboard(doc, PasteMode::Outside),
            EditorMenuAction::ShowFillDialog => {
                self.fill_dialog = Some(SelectionFillDialog::open(doc));
            }
            EditorMenuAction::ShowStrokeDialog => {
                self.stroke_dialog = Some(SelectionStrokeDialog::open(doc));
            }
            EditorMenuAction::StartFreeTransform => {
                view.viewport.begin_free_transform(doc);
            }
            EditorMenuAction::RepeatTransform => self.repeat_last_transform(doc, view),
            EditorMenuAction::QuickTransform(op) => self.run_quick_transform(doc, view, op),
            EditorMenuAction::ShowPreferences => outcome.open_preferences = true,
            EditorMenuAction::ShowImageSize => {
                self.image_size_dialog = Some(ImageSizeDialog::open(doc));
            }
            EditorMenuAction::ShowCanvasSize => {
                self.canvas_size_dialog = Some(CanvasSizeDialog::open(doc));
            }
            EditorMenuAction::DuplicateDocument => outcome.duplicate_document = true,
            EditorMenuAction::RotateCanvas90CW => {
                if doc.rotate_canvas(1) {
                    outcome.recorded_step = Some(RecipeStep::RotateCanvas { quarter_turns: 1 });
                }
            }
            EditorMenuAction::RotateCanvas90CCW => {
                if doc.rotate_canvas(-1) {
                    outcome.recorded_step = Some(RecipeStep::RotateCanvas { quarter_turns: -1 });
                }
            }
            EditorMenuAction::RotateCanvas180 => {
                if doc.rotate_canvas(2) {
                    outcome.recorded_step = Some(RecipeStep::RotateCanvas { quarter_turns: 2 });
                }
            }
            EditorMenuAction::FlipCanvasH => {
                if doc.flip_canvas(true) {
                    outcome.recorded_step = Some(RecipeStep::FlipCanvas { horizontal: true });
                }
            }
            EditorMenuAction::FlipCanvasV => {
                if doc.flip_canvas(false) {
                    outcome.recorded_step = Some(RecipeStep::FlipCanvas { horizontal: false });
                }
            }
            EditorMenuAction::TrimTransparent => {
                if !doc.trim_transparent() {
                    self.status_message = Some("Nothing to trim (edges already tight)".to_string());
                }
            }
            EditorMenuAction::AutoTone => {
                doc.auto_tone();
            }
            EditorMenuAction::AutoContrast => {
                doc.auto_contrast();
            }
            EditorMenuAction::OpenAdjustment(op) => {
                if matches!(op, AdjustmentOp::Invert | AdjustmentOp::Desaturate) {
                    let aid = doc.active_layer_id;
                    if apply_adjustment_commit(doc, aid, &op) {
                        outcome.recorded_step = Some(RecipeStep::adjustment(op));
                    }
                } else {
                    self.adjustment_dialog = AdjustmentDialog::open(doc, op);
                }
            }
            EditorMenuAction::GroupLayers => {
                let n = doc.layers.len() + 1;
                if doc.group_active_layer(format!("Group {n}")).is_some() {
                    self.status_message = Some("Grouped layer".to_string());
                }
            }
            EditorMenuAction::UngroupLayers => {
                let id = doc.active_layer_id;
                if doc.ungroup_layer(id) {
                    self.status_message = Some("Ungrouped layers".to_string());
                } else {
                    self.status_message = Some("Select a group layer to ungroup".to_string());
                }
            }
            EditorMenuAction::BringToFront => {
                let id = doc.active_layer_id;
                doc.bring_layer_to_front(id);
            }
            EditorMenuAction::SendToBack => {
                let id = doc.active_layer_id;
                doc.send_layer_to_back(id);
            }
            EditorMenuAction::OpenLayerStyle(tab) => {
                let aid = doc.active_layer_id;
                self.blending_dialog = BlendingOptionsDialog::open_at(doc, aid, tab);
            }
            EditorMenuAction::CopyLayerStyle => {
                if let Some(styles) = doc.active_layer().map(|l| l.styles) {
                    self.style_clipboard = Some(styles);
                    self.status_message = Some("Copied layer style".to_string());
                }
            }
            EditorMenuAction::PasteLayerStyle => {
                let aid = doc.active_layer_id;
                let can_paste = doc.layer(aid).is_some_and(|l| !l.is_group());
                if let Some(styles) = self.style_clipboard
                    && can_paste
                    && doc.set_layer_styles(aid, styles)
                {
                    self.status_message = Some("Pasted layer style".to_string());
                }
            }
            EditorMenuAction::ClearLayerStyle => {
                let aid = doc.active_layer_id;
                let can_clear = doc.layer(aid).is_some_and(|l| !l.is_group());
                if can_clear && doc.set_layer_styles(aid, LayerStyles::default()) {
                    self.status_message = Some("Cleared layer style".to_string());
                }
            }
            EditorMenuAction::StampVisible => {
                doc.stamp_visible();
            }
            EditorMenuAction::FlattenImage => {
                doc.flatten_image(ColorRgba8::WHITE);
            }
            EditorMenuAction::SetBackgroundLock(locked) => {
                if doc.set_background_locked(locked) {
                    self.status_message = Some(
                        if locked {
                            "Background locked"
                        } else {
                            "Background unlocked"
                        }
                        .to_string(),
                    );
                }
            }
            EditorMenuAction::ShowColorRangeDialog => {
                let fg = doc.foreground;
                self.color_range_target = [fg.r, fg.g, fg.b];
                self.color_range_open = true;
            }
            EditorMenuAction::ShowFeatherDialog => self.feather_open = true,
            EditorMenuAction::ShowExpandDialog => self.expand_open = true,
            EditorMenuAction::ShowBorderDialog => self.border_open = true,
            EditorMenuAction::ShowSmoothDialog => self.smooth_open = true,
            EditorMenuAction::GrowSelection => {
                if !doc.grow_selection(32) {
                    self.status_message = Some("Nothing to grow".to_string());
                }
            }
            EditorMenuAction::SimilarSelection => {
                if !doc.similar_selection(32) {
                    self.status_message = Some("Nothing to extend".to_string());
                }
            }
            EditorMenuAction::ShowTransformSelectionDialog => {
                self.transform_selection_x = 0.0;
                self.transform_selection_y = 0.0;
                self.transform_selection_width = 100.0;
                self.transform_selection_height = 100.0;
                self.transform_selection_angle = 0.0;
                self.transform_selection_open = true;
            }
            EditorMenuAction::ShowRefineEdgeDialog => {
                self.refine_smooth = 0;
                self.refine_feather = 0.0;
                self.refine_contrast = 0.0;
                self.refine_shift = 0;
                self.refine_edge_open = true;
            }
            EditorMenuAction::ShowSaveSelectionDialog => {
                self.save_selection_name = format!("Alpha {}", doc.saved_selections.len() + 1);
                self.save_selection_open = true;
            }
            EditorMenuAction::ShowLoadSelectionDialog => {
                self.load_selection_choice = doc
                    .saved_selections
                    .first()
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                self.load_selection_open = true;
            }
            EditorMenuAction::RepeatLastFilter => {
                if let Some(op) = self.last_filter {
                    let aid = doc.active_layer_id;
                    if apply_filter_commit(doc, aid, op) {
                        self.status_message = Some(format!("Applied {}", op.label()));
                        outcome.recorded_step = Some(RecipeStep::filter(op));
                    } else {
                        self.status_message = Some("Filter needs a raster layer".to_string());
                    }
                }
            }
            EditorMenuAction::OpenFilter(op) => {
                self.last_filter = Some(op);
                self.filter_dialog = FilterDialog::open(doc, op);
            }
        }
        outcome
    }

    pub fn apply_options_action(
        &mut self,
        doc: &mut CanvasDoc,
        view: &mut DocumentViewState,
        action: OptionsBarAction,
    ) {
        match action {
            OptionsBarAction::None => {}
            OptionsBarAction::StartFreeTransform => view.viewport.begin_free_transform(doc),
            OptionsBarAction::CommitTransform => {
                let filter = self.tool_opts.transform_filter;
                view.viewport.commit_free_transform(doc, filter);
            }
            OptionsBarAction::CancelTransform => view.viewport.cancel_free_transform(doc),
            OptionsBarAction::FlipActiveH => {
                self.run_quick_transform(doc, view, TransformQuickOp::FlipH);
            }
            OptionsBarAction::FlipActiveV => {
                self.run_quick_transform(doc, view, TransformQuickOp::FlipV);
            }
            OptionsBarAction::RotateActive90CW => {
                self.run_quick_transform(doc, view, TransformQuickOp::Rotate90CW);
            }
            OptionsBarAction::RotateActive90CCW => {
                self.run_quick_transform(doc, view, TransformQuickOp::Rotate90CCW);
            }
            OptionsBarAction::CommitCrop => {
                let _ = self.commit_active_crop(doc, view);
            }
            OptionsBarAction::CancelCrop => self.cancel_active_crop(view),
            OptionsBarAction::OpenBlendingOptions => {
                let aid = doc.active_layer_id;
                self.blending_dialog = BlendingOptionsDialog::open(doc, aid);
            }
        }
    }

    pub fn apply_dock_action(
        &mut self,
        doc: &mut CanvasDoc,
        action: RightDockAction,
    ) -> Option<DockHistoryChange> {
        match action {
            RightDockAction::None => None,
            RightDockAction::HistoryStatesChanged(states) => {
                Some(DockHistoryChange::States(states))
            }
            RightDockAction::HistoryMemoryChanged(mb) => Some(DockHistoryChange::MemoryMb(mb)),
            RightDockAction::OpenBlendingOptions(lid) => {
                self.blending_dialog = BlendingOptionsDialog::open(doc, lid);
                None
            }
            RightDockAction::CopyLayerStyle(lid) => {
                if let Some(styles) = doc.layer(lid).map(|l| l.styles) {
                    self.style_clipboard = Some(styles);
                    self.status_message = Some("Copied layer style".to_string());
                }
                None
            }
            RightDockAction::PasteLayerStyle(lid) => {
                if let Some(styles) = self.style_clipboard
                    && doc.set_layer_styles(lid, styles)
                {
                    self.status_message = Some("Pasted layer style".to_string());
                }
                None
            }
            RightDockAction::ClearLayerStyle(lid) => {
                if doc.set_layer_styles(lid, LayerStyles::default()) {
                    self.status_message = Some("Cleared layer style".to_string());
                }
                None
            }
            RightDockAction::AlignSelected(align) => {
                self.align_selected_layers(doc, align);
                None
            }
            RightDockAction::DistributeSelected(axis) => {
                self.distribute_selected_layers(doc, axis);
                None
            }
            RightDockAction::OpenAdjustment(op) => {
                self.adjustment_dialog = AdjustmentDialog::open(doc, op);
                None
            }
            RightDockAction::EditEffect(lid) => {
                if doc.layer(lid).is_some_and(|l| l.is_adjustment()) {
                    self.adjustment_dialog = AdjustmentDialog::open_existing(doc, lid);
                } else if doc.layer(lid).is_some_and(|l| l.is_filter()) {
                    self.filter_dialog = FilterDialog::open_existing(doc, lid);
                }
                None
            }
        }
    }

    pub fn apply_viewport_action(
        &mut self,
        doc: &CanvasDoc,
        view: &mut DocumentViewState,
        action: ViewportAction,
    ) {
        match action {
            ViewportAction::None => {}
            ViewportAction::StartFreeTransform => view.viewport.begin_free_transform(doc),
            ViewportAction::ShowFeatherDialog => self.feather_open = true,
            ViewportAction::ShowFillDialog => {
                self.fill_dialog = Some(SelectionFillDialog::open(doc));
            }
            ViewportAction::ShowStrokeDialog => {
                self.stroke_dialog = Some(SelectionStrokeDialog::open(doc));
            }
        }
    }

    pub fn show_modals(&mut self, ctx: &egui::Context, doc: &mut CanvasDoc) -> Option<RecipeStep> {
        self.show_selection_modals(ctx, doc);
        show_blending_options_modal(ctx, doc, &mut self.blending_dialog);
        let mut recorded_step = show_adjustment_modal(ctx, doc, &mut self.adjustment_dialog);
        if recorded_step.is_none() {
            recorded_step = show_filter_modal(ctx, doc, &mut self.filter_dialog);
        }
        if recorded_step.is_none() {
            recorded_step = show_image_size_modal(ctx, doc, &mut self.image_size_dialog);
        }
        show_canvas_size_modal(ctx, doc, &mut self.canvas_size_dialog);
        if let FillDialogOutcome::Filled(command, result) =
            show_fill_modal(ctx, doc, &mut self.fill_dialog)
            && let Some(message) = status_for(command, result)
        {
            self.status_message = Some(message);
        }
        show_stroke_modal(ctx, doc, &mut self.stroke_dialog);
        recorded_step
    }

    pub fn show_selection_modals(&mut self, ctx: &egui::Context, doc: &mut CanvasDoc) {
        if self.feather_open {
            let mut open = self.feather_open;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new("Feather Selection")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Feather Radius:");
                        ui.add(
                            egui::DragValue::new(&mut self.feather_radius)
                                .range(0.5..=100.0)
                                .speed(0.5)
                                .suffix(" px"),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if apply {
                doc.feather_selection(self.feather_radius);
                self.feather_open = false;
            } else if cancel || !open {
                self.feather_open = false;
            }
        }

        if self.expand_open {
            let mut open = self.expand_open;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new("Expand / Contract Selection")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Delta (+Expand / -Contract):");
                        ui.add(
                            egui::DragValue::new(&mut self.expand_delta)
                                .range(-100..=100)
                                .suffix(" px"),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if apply {
                doc.expand_contract_selection(self.expand_delta);
                self.expand_open = false;
            } else if cancel || !open {
                self.expand_open = false;
            }
        }

        if self.border_open {
            let mut open = self.border_open;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new("Border Selection")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Width:");
                        ui.add(
                            egui::DragValue::new(&mut self.border_width)
                                .range(1..=100)
                                .suffix(" px"),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if apply {
                doc.border_selection(self.border_width);
                self.border_open = false;
            } else if cancel || !open {
                self.border_open = false;
            }
        }

        if self.smooth_open {
            let mut open = self.smooth_open;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new("Smooth Selection")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Sample Radius:");
                        ui.add(
                            egui::DragValue::new(&mut self.smooth_radius)
                                .range(1..=50)
                                .suffix(" px"),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if apply {
                doc.smooth_selection(self.smooth_radius);
                self.smooth_open = false;
            } else if cancel || !open {
                self.smooth_open = false;
            }
        }

        if self.transform_selection_open {
            let mut open = self.transform_selection_open;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new("Transform Selection")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    ui.weak("Transforms the selection around its bounding-box centre.");
                    egui::Grid::new("transform_selection_grid")
                        .num_columns(2)
                        .spacing([10.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("X Offset:");
                            ui.add(
                                egui::DragValue::new(&mut self.transform_selection_x)
                                    .speed(1.0)
                                    .suffix(" px"),
                            );
                            ui.end_row();
                            ui.label("Y Offset:");
                            ui.add(
                                egui::DragValue::new(&mut self.transform_selection_y)
                                    .speed(1.0)
                                    .suffix(" px"),
                            );
                            ui.end_row();
                            ui.label("Width:");
                            ui.add(
                                egui::DragValue::new(&mut self.transform_selection_width)
                                    .range(1.0..=1000.0)
                                    .speed(1.0)
                                    .suffix(" %"),
                            );
                            ui.end_row();
                            ui.label("Height:");
                            ui.add(
                                egui::DragValue::new(&mut self.transform_selection_height)
                                    .range(1.0..=1000.0)
                                    .speed(1.0)
                                    .suffix(" %"),
                            );
                            ui.end_row();
                            ui.label("Angle:");
                            ui.add(
                                egui::DragValue::new(&mut self.transform_selection_angle)
                                    .range(-360.0..=360.0)
                                    .speed(0.5)
                                    .suffix("°"),
                            );
                            ui.end_row();
                        });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if apply {
                let sx = self.transform_selection_width / 100.0;
                let sy = self.transform_selection_height / 100.0;
                let transformed = doc.transform_selection(
                    self.transform_selection_x,
                    self.transform_selection_y,
                    sx,
                    sy,
                    self.transform_selection_angle,
                );
                self.status_message = Some(
                    if transformed {
                        "Transformed selection"
                    } else {
                        "No selection to transform"
                    }
                    .to_string(),
                );
                self.transform_selection_open = false;
            } else if cancel || !open {
                self.transform_selection_open = false;
            }
        }

        if self.color_range_open {
            let mut open = self.color_range_open;
            let mut apply = false;
            let mut cancel = false;
            let fg = doc.foreground;
            egui::Window::new("Color Range")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Color:");
                        ui.color_edit_button_srgb(&mut self.color_range_target);
                        if ui.button("Use Foreground").clicked() {
                            self.color_range_target = [fg.r, fg.g, fg.b];
                        }
                    });
                    ui.add(
                        egui::Slider::new(&mut self.color_range_tolerance, 0..=255)
                            .text("Fuzziness"),
                    );
                    ui.checkbox(&mut self.color_range_contiguous, "Contiguous");
                    egui::ComboBox::from_label("Operation")
                        .selected_text(match self.color_range_op {
                            SelectionOp::Replace => "Replace",
                            SelectionOp::Add => "Add to Selection",
                            SelectionOp::Subtract => "Subtract from Selection",
                            SelectionOp::Intersect => "Intersect with Selection",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.color_range_op,
                                SelectionOp::Replace,
                                "Replace",
                            );
                            ui.selectable_value(
                                &mut self.color_range_op,
                                SelectionOp::Add,
                                "Add to Selection",
                            );
                            ui.selectable_value(
                                &mut self.color_range_op,
                                SelectionOp::Subtract,
                                "Subtract from Selection",
                            );
                            ui.selectable_value(
                                &mut self.color_range_op,
                                SelectionOp::Intersect,
                                "Intersect with Selection",
                            );
                        });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if apply {
                let [r, g, b] = self.color_range_target;
                let target = ColorRgba8::from_rgba(r, g, b, 255);
                doc.color_range_selection(
                    target,
                    self.color_range_tolerance,
                    self.color_range_contiguous,
                    self.color_range_op,
                );
                self.status_message = Some("Applied Color Range selection".to_string());
                self.color_range_open = false;
            } else if cancel || !open {
                self.color_range_open = false;
            }
        }

        if self.refine_edge_open {
            let mut open = self.refine_edge_open;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new("Refine Selection")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    egui::Grid::new("refine_edge_grid")
                        .num_columns(2)
                        .spacing([10.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Smooth:");
                            ui.add(
                                egui::DragValue::new(&mut self.refine_smooth)
                                    .range(0..=50)
                                    .suffix(" px"),
                            );
                            ui.end_row();
                            ui.label("Feather:");
                            ui.add(
                                egui::DragValue::new(&mut self.refine_feather)
                                    .range(0.0..=100.0)
                                    .speed(0.5)
                                    .suffix(" px"),
                            );
                            ui.end_row();
                            ui.label("Contrast:");
                            ui.add(
                                egui::DragValue::new(&mut self.refine_contrast)
                                    .range(-100.0..=100.0)
                                    .speed(1.0)
                                    .suffix(" %"),
                            );
                            ui.end_row();
                            ui.label("Shift Edge:");
                            ui.add(
                                egui::DragValue::new(&mut self.refine_shift)
                                    .range(-100..=100)
                                    .suffix(" px"),
                            );
                            ui.end_row();
                        });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if apply {
                let refined = doc.refine_selection(
                    self.refine_smooth,
                    self.refine_feather,
                    self.refine_contrast / 100.0,
                    self.refine_shift,
                );
                self.status_message = Some(
                    if refined {
                        "Refined selection edge"
                    } else {
                        "No selection edge to refine"
                    }
                    .to_string(),
                );
                self.refine_edge_open = false;
            } else if cancel || !open {
                self.refine_edge_open = false;
            }
        }

        if self.save_selection_open {
            let mut open = self.save_selection_open;
            let mut apply = false;
            let mut cancel = false;
            let has_sel = !doc.selection.is_empty();
            egui::Window::new("Save Selection")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    if !has_sel {
                        ui.weak("There is no active selection to save.");
                    }
                    ui.horizontal(|ui| {
                        ui.label("Name:");
                        ui.text_edit_singleline(&mut self.save_selection_name);
                    });
                    ui.weak("An existing name is replaced.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                has_sel && !self.save_selection_name.trim().is_empty(),
                                egui::Button::new("Save"),
                            )
                            .clicked()
                        {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if apply {
                let name = self.save_selection_name.trim().to_string();
                if doc.save_selection(&name) {
                    self.status_message = Some(format!("Saved selection \"{name}\""));
                }
                self.save_selection_open = false;
            } else if cancel || !open {
                self.save_selection_open = false;
            }
        }

        if self.load_selection_open {
            let mut open = self.load_selection_open;
            let mut load = false;
            let mut delete = false;
            let mut cancel = false;
            let names: Vec<String> = doc
                .saved_selections
                .iter()
                .map(|s| s.name.clone())
                .collect();
            egui::Window::new("Load Selection")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .movable(true)
                .show(ctx, |ui| {
                    if names.is_empty() {
                        ui.weak("No saved selections in this document.");
                    }
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for name in &names {
                                ui.selectable_value(
                                    &mut self.load_selection_choice,
                                    name.clone(),
                                    name,
                                );
                            }
                        });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !self.load_selection_choice.is_empty(),
                                egui::Button::new("Load"),
                            )
                            .clicked()
                        {
                            load = true;
                        }
                        if ui
                            .add_enabled(!names.is_empty(), egui::Button::new("Delete"))
                            .clicked()
                        {
                            delete = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if delete {
                let name = self.load_selection_choice.clone();
                if doc.delete_saved_selection(&name) {
                    self.status_message = Some(format!("Deleted saved selection \"{name}\""));
                }
                self.load_selection_choice = doc
                    .saved_selections
                    .first()
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
            } else if load {
                let name = self.load_selection_choice.clone();
                if doc.load_selection(&name) {
                    self.status_message = Some(format!("Loaded selection \"{name}\""));
                }
                self.load_selection_open = false;
            } else if cancel || !open {
                self.load_selection_open = false;
            }
        }
    }
}

#[cfg(test)]
mod crop_session_tests {
    use super::*;
    use editor_core::PixelRect;

    #[test]
    fn discarding_a_crop_clears_the_typed_size() {
        let mut ws = EditorWorkspace::new();
        ws.tool_opts.crop.target_size = Some((1, 1));
        let mut doc = CanvasDoc::new_blank("Crop", 200, 150, None);
        let mut view = DocumentViewState::new();
        view.viewport.crop_rect = Some(PixelRect::new(20, 10, 120, 90));
        ws.discard_edit_session(&mut doc, &mut view);
        assert_eq!(ws.tool_opts.crop.target_size, None);
        assert_eq!((doc.width, doc.height), (200, 150));
        assert_eq!(view.viewport.crop_rect, None);
    }

    #[test]
    fn committing_a_crop_clears_the_typed_size() {
        let mut ws = EditorWorkspace::new();
        ws.tool_opts.crop.target_size = Some((1, 1));
        let mut doc = CanvasDoc::new_blank("Crop", 200, 150, None);
        let mut view = DocumentViewState::new();
        view.viewport.crop_rect = Some(PixelRect::new(20, 10, 120, 90));
        assert!(ws.commit_active_crop(&mut doc, &mut view));
        assert_eq!(ws.tool_opts.crop.target_size, None);
        assert_eq!((doc.width, doc.height), (120, 90));
    }
}
