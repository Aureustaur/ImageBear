//! "Save for Web" (`Ctrl+Alt+Shift+S`) modal dialog with live Original / Optimized / 2-Up
//! preview, format/type picker, transparency & matte controls, PNG-8 Color Table, and export sizing.

use std::time::Duration;

use editor_core::{
    AnimationLoop, CanvasDoc, ColorRgba8, ResampleFilter, SaveForWebFormat, SaveForWebOptions,
    SaveForWebPreset, SaveForWebResult, encode_save_for_web_animation, resize_rgba8,
    write_file_atomic,
};
use egui::{
    Color32, ColorImage, CornerRadius, Margin, Pos2, Rect, Sense, Stroke, TextureFilter,
    TextureHandle, TextureOptions, TextureWrapMode, Vec2, pos2, vec2,
};

use editor_ui::theme::{
    THEME_ACCENT, THEME_BAR_BG, THEME_BORDER, THEME_PANEL_BG, THEME_TEXT, THEME_TEXT_MUTED,
    THEME_WELL_BG,
};

use crate::preferences::Preferences;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewViewMode {
    Original,
    Optimized,
    TwoUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MatteChoice {
    None,
    White,
    Black,
    Foreground,
    Background,
    Custom,
}

impl MatteChoice {
    const ALL: [Self; 6] = [
        Self::None,
        Self::White,
        Self::Black,
        Self::Foreground,
        Self::Background,
        Self::Custom,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::White => "White",
            Self::Black => "Black",
            Self::Foreground => "Foreground Color",
            Self::Background => "Background Color",
            Self::Custom => "Custom...",
        }
    }

    fn resolve(self, fg: ColorRgba8, bg: ColorRgba8, custom: ColorRgba8) -> Option<ColorRgba8> {
        match self {
            Self::None => None,
            Self::White => Some(ColorRgba8::WHITE),
            Self::Black => Some(ColorRgba8::BLACK),
            Self::Foreground => Some(fg),
            Self::Background => Some(bg),
            Self::Custom => Some(custom),
        }
    }
}

#[derive(Clone, Copy)]
struct HoverSample {
    rgba: [u8; 4],
    palette_idx: Option<usize>,
}

pub struct SaveForWebDialog {
    source_frames: Vec<(Vec<u8>, u32)>,
    orig_w: u32,
    orig_h: u32,
    orig_resized_rgba8: Vec<u8>,
    orig_dims_key: (u32, u32, ResampleFilter, usize),
    doc_name: String,
    fg_color: ColorRgba8,
    bg_color: ColorRgba8,

    opts: SaveForWebOptions,
    desired_transparency: bool,
    last_encoded_opts: Option<SaveForWebOptions>,
    matte_choice: MatteChoice,
    custom_matte: ColorRgba8,

    view_mode: PreviewViewMode,
    zoom: f32,
    fit_pending: bool,
    pan: Vec2,
    lock_aspect: bool,
    aspect: f32,
    percent: f32,

    current_frame: usize,
    playing: bool,
    last_step_time: f64,
    uploaded_opt_frame: Option<usize>,

    orig_tex: Option<TextureHandle>,
    opt_tex: Option<TextureHandle>,
    checker_tex: Option<TextureHandle>,
    tex_filter: TextureFilter,

    result: Option<SaveForWebResult>,
    error_msg: Option<String>,
    hover_sample: Option<HoverSample>,
}

impl SaveForWebDialog {
    pub fn open(doc: &CanvasDoc) -> Self {
        let source_frames = doc.export_animation_frames_rgba8();
        let first_rgba = source_frames
            .first()
            .map(|f| f.0.clone())
            .unwrap_or_else(|| doc.export_flattened_rgba8());
        let orig_w = doc.width.max(1);
        let orig_h = doc.height.max(1);
        let mut opts = SaveForWebOptions::for_dimensions(orig_w, orig_h);
        let animated = source_frames.len() > 1;
        opts.animate = animated;
        opts.loop_mode = doc.timeline.loop_mode;
        if animated {
            opts.format = SaveForWebFormat::Gif;
            opts.colors = 128;
            opts.dither_pct = 88;
        }
        Self {
            source_frames,
            orig_w,
            orig_h,
            orig_resized_rgba8: first_rgba,
            orig_dims_key: (orig_w, orig_h, opts.resample, 0),
            doc_name: doc.name.clone(),
            fg_color: doc.foreground,
            bg_color: doc.background,
            opts,
            desired_transparency: true,
            last_encoded_opts: None,
            matte_choice: MatteChoice::None,
            custom_matte: ColorRgba8::WHITE,
            view_mode: PreviewViewMode::Optimized,
            zoom: 1.0,
            fit_pending: true,
            pan: Vec2::ZERO,
            lock_aspect: true,
            aspect: orig_w as f32 / orig_h as f32,
            percent: 100.0,
            current_frame: 0,
            playing: animated,
            last_step_time: 0.0,
            uploaded_opt_frame: None,
            orig_tex: None,
            opt_tex: None,
            checker_tex: None,
            tex_filter: TextureFilter::Linear,
            result: None,
            error_msg: None,
            hover_sample: None,
        }
    }

    fn effective_opts(&self) -> SaveForWebOptions {
        let mut o = self.opts;
        o.matte = self
            .matte_choice
            .resolve(self.fg_color, self.bg_color, self.custom_matte);
        o.transparency = if o.format.supports_transparency() {
            self.desired_transparency
        } else {
            false
        };
        o.animate =
            self.opts.animate && self.source_frames.len() > 1 && o.format.supports_animation();
        o
    }

    fn matching_preset(&self) -> Option<SaveForWebPreset> {
        let cur = self.effective_opts();
        for p in SaveForWebPreset::ALL {
            let mut probe = cur;
            p.apply(&mut probe);
            if probe.format == cur.format
                && probe.transparency == cur.transparency
                && (!cur.format.supports_quality() || probe.quality == cur.quality)
                && (!cur.format.is_indexed()
                    || (probe.colors == cur.colors && probe.dither_pct == cur.dither_pct))
                && (cur.format != SaveForWebFormat::WebP || probe.animate == cur.animate)
            {
                return Some(p);
            }
        }
        None
    }

    fn tick_playback(&mut self, ctx: &egui::Context) {
        let total = self
            .result
            .as_ref()
            .map_or(self.source_frames.len(), |r| r.preview_frames.len().max(1));
        if total <= 1 {
            self.playing = false;
            self.current_frame = 0;
            return;
        }
        self.current_frame %= total;
        if !self.playing {
            return;
        }
        let now = ctx.input(|i| i.time);
        if self.last_step_time == 0.0 {
            self.last_step_time = now;
        }
        let delay_ms = self
            .result
            .as_ref()
            .and_then(|r| r.preview_frames.get(self.current_frame).map(|f| f.1))
            .or_else(|| self.source_frames.get(self.current_frame).map(|f| f.1))
            .unwrap_or(100)
            .max(20);
        let delay_s = delay_ms as f64 / 1000.0;
        if now - self.last_step_time >= delay_s {
            self.last_step_time = now;
            self.current_frame = (self.current_frame + 1) % total;
        }
        let cur_delay = self
            .result
            .as_ref()
            .and_then(|r| r.preview_frames.get(self.current_frame).map(|f| f.1))
            .unwrap_or(100)
            .max(20) as f64
            / 1000.0;
        let rem_ms = ((cur_delay - (now - self.last_step_time)).max(0.016) * 1000.0) as u64;
        ctx.request_repaint_after(Duration::from_millis(rem_ms));
    }

    fn sync_textures(&mut self, ctx: &egui::Context) {
        let eff = self.effective_opts();
        let desired_filter = if self.zoom >= 2.0 {
            TextureFilter::Nearest
        } else {
            TextureFilter::Linear
        };
        let filter_changed = desired_filter != self.tex_filter;
        self.tex_filter = desired_filter;

        let tex_opts = TextureOptions {
            magnification: desired_filter,
            minification: TextureFilter::Linear,
            ..Default::default()
        };

        let reencoded = self.last_encoded_opts != Some(eff);
        if reencoded {
            self.last_encoded_opts = Some(eff);
            match encode_save_for_web_animation(&self.source_frames, self.orig_w, self.orig_h, &eff)
            {
                Ok(res) => {
                    self.error_msg = None;
                    self.result = Some(res);
                    self.uploaded_opt_frame = None;
                }
                Err(err) => {
                    self.error_msg = Some(err);
                }
            }
        }

        self.tick_playback(ctx);

        let orig_idx = self
            .current_frame
            .min(self.source_frames.len().saturating_sub(1));
        let dims_key = (eff.width, eff.height, eff.resample, orig_idx);
        let dims_changed = self.orig_dims_key != dims_key;
        if dims_changed {
            self.orig_dims_key = dims_key;
            let raw = &self.source_frames[orig_idx].0;
            if (eff.width, eff.height) == (self.orig_w, self.orig_h) {
                self.orig_resized_rgba8.clone_from(raw);
            } else if let Ok(resized) = resize_rgba8(
                raw,
                self.orig_w,
                self.orig_h,
                eff.width,
                eff.height,
                eff.resample,
            ) {
                self.orig_resized_rgba8 = resized;
            }
        }

        if dims_changed || self.orig_tex.is_none() || filter_changed {
            let img = ColorImage::from_rgba_unmultiplied(
                [eff.width as usize, eff.height as usize],
                &self.orig_resized_rgba8,
            );
            match &mut self.orig_tex {
                Some(t) => t.set(img, tex_opts),
                None => {
                    self.orig_tex = Some(ctx.load_texture("sfw_orig_preview", img, tex_opts));
                }
            }
        }

        if let Some(res) = &self.result
            && !res.preview_frames.is_empty()
        {
            let opt_idx = self.current_frame.min(res.preview_frames.len() - 1);
            if self.uploaded_opt_frame != Some(opt_idx) || self.opt_tex.is_none() || filter_changed
            {
                self.uploaded_opt_frame = Some(opt_idx);
                let img = ColorImage::from_rgba_unmultiplied(
                    [res.width as usize, res.height as usize],
                    &res.preview_frames[opt_idx].0,
                );
                match &mut self.opt_tex {
                    Some(t) => t.set(img, tex_opts),
                    None => {
                        self.opt_tex = Some(ctx.load_texture("sfw_opt_preview", img, tex_opts));
                    }
                }
            }
        }
    }

    fn ensure_checkerboard(&mut self, ctx: &egui::Context) -> TextureHandle {
        self.checker_tex
            .get_or_insert_with(|| {
                let size = 16;
                let mut rgba = vec![0u8; size * size * 4];
                for y in 0..size {
                    for x in 0..size {
                        let light = ((x / 8) + (y / 8)).is_multiple_of(2);
                        let v = if light { 216u8 } else { 176u8 };
                        let i = (y * size + x) * 4;
                        rgba[i] = v;
                        rgba[i + 1] = v;
                        rgba[i + 2] = v;
                        rgba[i + 3] = 255;
                    }
                }
                let img = ColorImage::from_rgba_unmultiplied([size, size], &rgba);
                ctx.load_texture(
                    "sfw_checker",
                    img,
                    TextureOptions {
                        magnification: TextureFilter::Nearest,
                        minification: TextureFilter::Nearest,
                        wrap_mode: TextureWrapMode::Repeat,
                        ..Default::default()
                    },
                )
            })
            .clone()
    }
}

pub fn show_save_for_web_modal(
    ctx: &egui::Context,
    dlg_slot: &mut Option<SaveForWebDialog>,
    status_message: &mut Option<String>,
    preferences: &mut Preferences,
) {
    let Some(mut dlg) = dlg_slot.take() else {
        return;
    };

    if !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        return;
    }

    dlg.sync_textures(ctx);

    let mut open = true;
    let mut close = false;

    let screen = ctx.content_rect();
    let default_w = (screen.width() * 0.84).clamp(760.0, 1080.0);
    let default_h = (screen.height() * 0.84).clamp(540.0, 740.0);

    egui::Window::new("Save for Web")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([default_w, default_h])
        .min_size([720.0, 500.0])
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            let eff = dlg.effective_opts();
            let img_w = eff.width.max(1);
            let img_h = eff.height.max(1);

            ui.horizontal(|ui| {
                // Left/Center Preview Area
                let sidebar_w = 290.0;
                let left_w = (ui.available_width() - sidebar_w - 10.0).max(360.0);
                let total_h = (ui.available_height() - 36.0).max(360.0);

                ui.allocate_ui_with_layout(
                    vec2(left_w, total_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        // Top View Tabs
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut dlg.view_mode,
                                PreviewViewMode::Original,
                                "Original",
                            );
                            ui.selectable_value(
                                &mut dlg.view_mode,
                                PreviewViewMode::Optimized,
                                "Optimized",
                            );
                            ui.selectable_value(
                                &mut dlg.view_mode,
                                PreviewViewMode::TwoUp,
                                "2-Up",
                            );
                        });

                        let well_h = (ui.available_height() - 28.0).max(240.0);
                        let (well_rect, _) =
                            ui.allocate_exact_size(vec2(left_w, well_h), Sense::hover());

                        let checker = dlg.ensure_checkerboard(ctx);
                        dlg.hover_sample = None;

                        if dlg.fit_pending {
                            let pane_w = if dlg.view_mode == PreviewViewMode::TwoUp {
                                (well_rect.width() - 6.0) * 0.5
                            } else {
                                well_rect.width()
                            };
                            let fit = ((pane_w - 28.0) / img_w as f32)
                                .min((well_rect.height() - 48.0) / img_h as f32)
                                .clamp(0.05, 4.0);
                            dlg.zoom = fit;
                            dlg.pan = Vec2::ZERO;
                            dlg.fit_pending = false;
                        }

                        let orig_raw_bytes = (img_w as usize) * (img_h as usize) * 4;
                        let opt_bytes = dlg.result.as_ref().map_or(0, |r| r.encoded_bytes.len());
                        let opt_summary = format_opt_caption(&eff, opt_bytes);
                        let orig_summary = format!(
                            "Original  •  {}  •  {}×{} px",
                            format_bytes(orig_raw_bytes),
                            img_w,
                            img_h
                        );

                        match dlg.view_mode {
                            PreviewViewMode::Original => {
                                if let Some(tex) = dlg.orig_tex.clone() {
                                    let sample = show_preview_pane(
                                        ui,
                                        well_rect,
                                        "sfw_pane_orig",
                                        &tex,
                                        &checker,
                                        (img_w, img_h),
                                        &dlg.orig_resized_rgba8,
                                        None,
                                        &orig_summary,
                                        &mut dlg.zoom,
                                        &mut dlg.pan,
                                    );
                                    if sample.is_some() {
                                        dlg.hover_sample = sample;
                                    }
                                }
                            }
                            PreviewViewMode::Optimized => {
                                if let Some(tex) = dlg.opt_tex.clone()
                                    && let Some(res) = &dlg.result
                                    && !res.preview_frames.is_empty()
                                {
                                    let opt_f =
                                        dlg.current_frame.min(res.preview_frames.len() - 1);
                                    let pal_opt = if eff.format.is_indexed() {
                                        Some(res.palette.as_slice())
                                    } else {
                                        None
                                    };
                                    let sample = show_preview_pane(
                                        ui,
                                        well_rect,
                                        "sfw_pane_opt",
                                        &tex,
                                        &checker,
                                        (res.width, res.height),
                                        &res.preview_frames[opt_f].0,
                                        pal_opt,
                                        &opt_summary,
                                        &mut dlg.zoom,
                                        &mut dlg.pan,
                                    );
                                    if sample.is_some() {
                                        dlg.hover_sample = sample;
                                    }
                                }
                            }
                            PreviewViewMode::TwoUp => {
                                let gap = 6.0;
                                let half_w = ((well_rect.width() - gap) * 0.5).max(80.0);
                                let left_rect = Rect::from_min_size(
                                    well_rect.min,
                                    vec2(half_w, well_rect.height()),
                                );
                                let right_rect = Rect::from_min_size(
                                    pos2(well_rect.min.x + half_w + gap, well_rect.min.y),
                                    vec2(half_w, well_rect.height()),
                                );
                                if let Some(tex) = dlg.orig_tex.clone() {
                                    let sample = show_preview_pane(
                                        ui,
                                        left_rect,
                                        "sfw_pane_2up_orig",
                                        &tex,
                                        &checker,
                                        (img_w, img_h),
                                        &dlg.orig_resized_rgba8,
                                        None,
                                        &orig_summary,
                                        &mut dlg.zoom,
                                        &mut dlg.pan,
                                    );
                                    if sample.is_some() {
                                        dlg.hover_sample = sample;
                                    }
                                }
                                if let Some(tex) = dlg.opt_tex.clone()
                                    && let Some(res) = &dlg.result
                                    && !res.preview_frames.is_empty()
                                {
                                    let opt_f =
                                        dlg.current_frame.min(res.preview_frames.len() - 1);
                                    let pal_opt = if eff.format.is_indexed() {
                                        Some(res.palette.as_slice())
                                    } else {
                                        None
                                    };
                                    let sample = show_preview_pane(
                                        ui,
                                        right_rect,
                                        "sfw_pane_2up_opt",
                                        &tex,
                                        &checker,
                                        (res.width, res.height),
                                        &res.preview_frames[opt_f].0,
                                        pal_opt,
                                        &opt_summary,
                                        &mut dlg.zoom,
                                        &mut dlg.pan,
                                    );
                                    if sample.is_some() {
                                        dlg.hover_sample = sample;
                                    }
                                }
                            }
                        }

                        ui.add_space(4.0);
                        // Bottom Zoom + Live RGBA/Hex Readout Bar
                        ui.horizontal(|ui| {
                            if ui.small_button("−").clicked() {
                                dlg.zoom = (dlg.zoom / 1.25).clamp(0.05, 16.0);
                            }
                            let zoom_lbl = format!("{}%", (dlg.zoom * 100.0).round() as i32);
                            egui::ComboBox::from_id_salt("sfw_zoom_combo")
                                .width(66.0)
                                .selected_text(zoom_lbl)
                                .show_ui(ui, |ui| {
                                    for pct in [25, 50, 100, 200, 400] {
                                        if ui.button(format!("{pct}%")).clicked() {
                                            dlg.zoom = pct as f32 / 100.0;
                                        }
                                    }
                                    if ui.button("Fit").clicked() {
                                        dlg.fit_pending = true;
                                    }
                                });
                            if ui.small_button("+").clicked() {
                                dlg.zoom = (dlg.zoom * 1.25).clamp(0.05, 16.0);
                            }
                            if ui.small_button("Fit").clicked() {
                                dlg.fit_pending = true;
                            }
                            if ui.small_button("100%").clicked() {
                                dlg.zoom = 1.0;
                                dlg.pan = Vec2::ZERO;
                            }

                            ui.separator();
                            match dlg.hover_sample {
                                Some(s) => {
                                    let [r, g, b, a] = s.rgba;
                                    let hex = format!("#{r:02X}{g:02X}{b:02X}");
                                    let txt = if let Some(idx) = s.palette_idx {
                                        format!(
                                            "R:{r}  G:{g}  B:{b}  |  Alpha:{a}  Hex:{hex}  Index:{idx}"
                                        )
                                    } else {
                                        format!("R:{r}  G:{g}  B:{b}  |  Alpha:{a}  Hex:{hex}")
                                    };
                                    ui.monospace(egui::RichText::new(txt).size(11.0));
                                }
                                None => {
                                    ui.monospace(
                                        egui::RichText::new(
                                            "R: --  G: --  B: --  |  Alpha: --  Hex: --",
                                        )
                                        .size(11.0)
                                        .color(THEME_TEXT_MUTED),
                                    );
                                }
                            }
                        });
                    },
                );

                ui.add_space(4.0);

                // Right Settings Sidebar
                ui.allocate_ui_with_layout(
                    vec2(sidebar_w, total_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("sfw_sidebar_scroll")
                            .show(ui, |ui| {
                                show_right_controls(ui, &mut dlg);
                            });
                    },
                );
            });

            if let Some(err) = &dlg.error_msg {
                ui.colored_label(Color32::from_rgb(240, 100, 100), err);
            }

            ui.separator();
            ui.horizontal(|ui| {
                if let Some(res) = &dlg.result {
                    let speed_sec = res.encoded_bytes.len() as f32 / (125_000.0); // 1 Mbps
                    ui.weak(format!(
                        "{}  •  {}  •  {:.1}s @ 1 Mbps  •  {}×{} px",
                        eff.format.short_label(),
                        format_bytes(res.encoded_bytes.len()),
                        speed_sec,
                        res.width,
                        res.height
                    ));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }

                    let save_btn = egui::Button::new(
                        egui::RichText::new("  Save...  ").strong().color(Color32::WHITE),
                    )
                    .fill(THEME_ACCENT);
                    if ui.add_enabled(dlg.result.is_some(), save_btn).clicked()
                        && let Some(res) = &dlg.result
                    {
                        let ext = eff.format.extension();
                        let stem = dlg
                            .doc_name
                            .rsplit_once('.')
                            .map_or(dlg.doc_name.as_str(), |(s, _)| s);
                        let mut dialog = rfd::FileDialog::new()
                            .set_file_name(format!("{stem}.{ext}"))
                            .add_filter(eff.format.label(), &[ext]);
                        if let Some(folder) = preferences.last_folder() {
                            dialog = dialog.set_directory(folder);
                        }
                        if let Some(path) = dialog.save_file() {
                            if preferences.remember_file_path(&path) {
                                preferences.save();
                            }
                            match write_file_atomic(&path, &res.encoded_bytes) {
                                Ok(()) => {
                                    *status_message = Some(format!(
                                        "Saved for Web ({}) -> {} ({})",
                                        eff.format.short_label(),
                                        path.display(),
                                        format_bytes(res.encoded_bytes.len()),
                                    ));
                                    close = true;
                                }
                                Err(e) => {
                                    dlg.error_msg = Some(format!("Write failed: {e}"));
                                }
                            }
                        }
                    }
                });
            });
        });

    if !close && open {
        *dlg_slot = Some(dlg);
    }
}

#[allow(clippy::too_many_arguments)]
fn show_preview_pane(
    ui: &mut egui::Ui,
    rect: Rect,
    id_salt: &str,
    tex: &TextureHandle,
    checker: &TextureHandle,
    img_dims: (u32, u32),
    rgba8: &[u8],
    palette: Option<&[[u8; 4]]>,
    caption: &str,
    zoom: &mut f32,
    pan: &mut Vec2,
) -> Option<HoverSample> {
    let footer_h = 20.0;
    let canvas_rect = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - footer_h));
    let footer_rect = Rect::from_min_max(pos2(rect.min.x, canvas_rect.max.y), rect.max);

    let resp = ui.interact(
        canvas_rect,
        ui.scope_id().with(id_salt),
        Sense::click_and_drag(),
    );

    if resp.dragged() {
        *pan += resp.drag_delta();
    }
    if resp.double_clicked() {
        *zoom = 1.0;
        *pan = Vec2::ZERO;
    }

    if resp.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.1 {
            let factor = (1.0 + scroll_y * 0.0025).clamp(0.5, 2.0);
            let old_z = *zoom;
            let new_z = (old_z * factor).clamp(0.05, 16.0);
            if let Some(pointer) = resp.hover_pos() {
                let center = canvas_rect.center() + *pan;
                let offset = pointer - center;
                *pan += offset * (1.0 - new_z / old_z);
            }
            *zoom = new_z;
        }
    }

    let painter = ui.painter_at(canvas_rect);
    painter.rect_filled(canvas_rect, 0.0, THEME_WELL_BG);

    let draw_size = vec2(img_dims.0 as f32 * *zoom, img_dims.1 as f32 * *zoom);
    let img_center = canvas_rect.center() + *pan;
    let img_rect = Rect::from_center_size(img_center, draw_size);

    let uv_repeat = Rect::from_min_max(
        Pos2::ZERO,
        pos2((draw_size.x / 16.0).max(1.0), (draw_size.y / 16.0).max(1.0)),
    );
    painter.image(checker.id(), img_rect, uv_repeat, Color32::WHITE);
    painter.image(
        tex.id(),
        img_rect,
        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    painter.rect_stroke(
        img_rect,
        0.0,
        Stroke::new(1.0, Color32::from_rgb(95, 95, 95)),
        egui::StrokeKind::Outside,
    );
    painter.rect_stroke(
        canvas_rect,
        0.0,
        Stroke::new(1.0, THEME_BORDER),
        egui::StrokeKind::Inside,
    );

    // Footer caption bar (metadata strip under preview)
    let fp = ui.painter_at(footer_rect);
    fp.rect_filled(footer_rect, 0.0, THEME_BAR_BG);
    fp.rect_stroke(
        footer_rect,
        0.0,
        Stroke::new(1.0, THEME_BORDER),
        egui::StrokeKind::Inside,
    );
    fp.text(
        pos2(footer_rect.min.x + 6.0, footer_rect.center().y),
        egui::Align2::LEFT_CENTER,
        caption,
        egui::FontId::proportional(11.0),
        THEME_TEXT,
    );

    if let Some(pos) = resp.hover_pos()
        && img_rect.contains(pos)
    {
        let u = ((pos.x - img_rect.min.x) / draw_size.x.max(1.0)).clamp(0.0, 0.99999);
        let v = ((pos.y - img_rect.min.y) / draw_size.y.max(1.0)).clamp(0.0, 0.99999);
        let px_x = (u * img_dims.0 as f32) as usize;
        let px_y = (v * img_dims.1 as f32) as usize;
        let off = (px_y * img_dims.0 as usize + px_x) * 4;
        if let Some(slice) = rgba8.get(off..off + 4) {
            let rgba = [slice[0], slice[1], slice[2], slice[3]];
            let palette_idx = palette.and_then(|pal| pal.iter().position(|p| *p == rgba));
            return Some(HoverSample { rgba, palette_idx });
        }
    }
    None
}

fn show_right_controls(ui: &mut egui::Ui, dlg: &mut SaveForWebDialog) {
    // 1. Preset & Type Picker
    egui::Frame::group(ui.style())
        .fill(THEME_PANEL_BG)
        .stroke(Stroke::new(1.0, THEME_BORDER))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let preset_text = dlg
                .matching_preset()
                .map_or("[Custom]", SaveForWebPreset::label);
            ui.horizontal(|ui| {
                ui.label("Preset:");
                egui::ComboBox::from_id_salt("sfw_preset_combo")
                    .width(195.0)
                    .selected_text(preset_text)
                    .show_ui(ui, |ui| {
                        for p in SaveForWebPreset::ALL {
                            if ui
                                .selectable_label(dlg.matching_preset() == Some(p), p.label())
                                .clicked()
                            {
                                p.apply(&mut dlg.opts);
                                dlg.desired_transparency = dlg.opts.transparency;
                            }
                        }
                    });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Format:");
                egui::ComboBox::from_id_salt("sfw_format_combo")
                    .width(195.0)
                    .selected_text(dlg.opts.format.label())
                    .show_ui(ui, |ui| {
                        for fmt in SaveForWebFormat::ALL {
                            ui.selectable_value(&mut dlg.opts.format, fmt, fmt.label());
                        }
                    });
            });

            ui.separator();

            // Transparency & Matte
            if dlg.opts.format.supports_transparency() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut dlg.desired_transparency, "Transparency");
                });
            } else {
                ui.weak("Transparency: Not supported by JPEG (flattens onto Matte)");
            }

            ui.horizontal(|ui| {
                ui.label("Matte:");
                egui::ComboBox::from_id_salt("sfw_matte_combo")
                    .width(150.0)
                    .selected_text(dlg.matte_choice.label())
                    .show_ui(ui, |ui| {
                        for m in MatteChoice::ALL {
                            ui.selectable_value(&mut dlg.matte_choice, m, m.label());
                        }
                    });
                if dlg.matte_choice == MatteChoice::Custom {
                    let mut arr = dlg.custom_matte.to_array();
                    if ui.color_edit_button_srgba_unmultiplied(&mut arr).changed() {
                        dlg.custom_matte = ColorRgba8::from_array(arr);
                    }
                } else if let Some(col) =
                    dlg.matte_choice
                        .resolve(dlg.fg_color, dlg.bg_color, dlg.custom_matte)
                {
                    let (sw, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    ui.painter().rect_filled(
                        sw,
                        CornerRadius::same(2),
                        Color32::from_rgb(col.r, col.g, col.b),
                    );
                    ui.painter().rect_stroke(
                        sw,
                        CornerRadius::same(2),
                        Stroke::new(1.0, THEME_BORDER),
                        egui::StrokeKind::Inside,
                    );
                }
            });

            // Format-specific sliders
            match dlg.opts.format {
                SaveForWebFormat::Jpeg => {
                    ui.add_space(4.0);
                    let q_label = match dlg.opts.quality {
                        1..=20 => "Low",
                        21..=45 => "Medium",
                        46..=70 => "High",
                        71..=90 => "Very High",
                        _ => "Maximum",
                    };
                    ui.horizontal(|ui| {
                        ui.label("Preset:");
                        egui::ComboBox::from_id_salt("sfw_jpeg_q_preset")
                            .width(120.0)
                            .selected_text(q_label)
                            .show_ui(ui, |ui| {
                                for (lbl, val) in [
                                    ("Low (15)", 15u8),
                                    ("Medium (30)", 30),
                                    ("High (60)", 60),
                                    ("Very High (80)", 80),
                                    ("Maximum (100)", 100),
                                ] {
                                    if ui.selectable_label(dlg.opts.quality == val, lbl).clicked() {
                                        dlg.opts.quality = val;
                                    }
                                }
                            });
                    });
                    let mut q = dlg.opts.quality as i32;
                    if ui
                        .add(egui::Slider::new(&mut q, 1..=100).text("Quality"))
                        .changed()
                    {
                        dlg.opts.quality = q as u8;
                    }
                }
                SaveForWebFormat::Gif | SaveForWebFormat::Png8 => {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Colors:");
                        egui::ComboBox::from_id_salt("sfw_png8_colors")
                            .width(72.0)
                            .selected_text(dlg.opts.colors.to_string())
                            .show_ui(ui, |ui| {
                                for c in [256u16, 128, 64, 32, 16, 8, 4, 2] {
                                    ui.selectable_value(&mut dlg.opts.colors, c, c.to_string());
                                }
                            });
                        let mut c_val = dlg.opts.colors as i32;
                        if ui
                            .add(egui::DragValue::new(&mut c_val).range(2..=256))
                            .changed()
                        {
                            dlg.opts.colors = c_val.clamp(2, 256) as u16;
                        }
                    });
                    let mut dither = dlg.opts.dither_pct as i32;
                    if ui
                        .add(
                            egui::Slider::new(&mut dither, 0..=100)
                                .text("Dither")
                                .suffix("%"),
                        )
                        .changed()
                    {
                        dlg.opts.dither_pct = dither.clamp(0, 100) as u8;
                    }
                }
                SaveForWebFormat::Png24 => {
                    ui.add_space(2.0);
                    ui.weak("24-bit RGB + 8-bit Alpha (Lossless)");
                }
                SaveForWebFormat::WebP => {
                    ui.add_space(2.0);
                    if dlg.source_frames.len() > 1 && dlg.opts.animate {
                        ui.weak("Pure-Rust Animated Lossless WebP");
                    } else {
                        ui.weak("Pure-Rust Lossless WebP");
                    }
                }
            }
        });

    // 2. Color Table (for PNG-8)
    if dlg.opts.format.is_indexed()
        && let Some(res) = &dlg.result
    {
        ui.add_space(6.0);
        egui::Frame::group(ui.style())
            .fill(THEME_PANEL_BG)
            .stroke(Stroke::new(1.0, THEME_BORDER))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.strong("Color Table");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak(format!("{} colors", res.palette.len()));
                    });
                });
                ui.add_space(4.0);
                let cols = 16usize;
                let cell = 13.0;
                let spacing = 2.0;
                let rows = res.palette.len().div_ceil(cols).max(1);
                let grid_w = cols as f32 * (cell + spacing) - spacing;
                let grid_h = rows as f32 * (cell + spacing) - spacing;
                let (grid_rect, grid_resp) =
                    ui.allocate_exact_size(vec2(grid_w, grid_h), Sense::hover());
                let painter = ui.painter_at(grid_rect);
                let mut hovered_entry: Option<(usize, [u8; 4])> = None;
                let hover_pos = grid_resp.hover_pos();
                for (i, &[r, g, b, a]) in res.palette.iter().enumerate() {
                    let row = i / cols;
                    let col = i % cols;
                    let sw_rect = Rect::from_min_size(
                        pos2(
                            grid_rect.min.x + col as f32 * (cell + spacing),
                            grid_rect.min.y + row as f32 * (cell + spacing),
                        ),
                        vec2(cell, cell),
                    );
                    if a == 0 {
                        painter.rect_filled(sw_rect, 0.0, Color32::WHITE);
                        painter.line_segment(
                            [sw_rect.min, sw_rect.max],
                            Stroke::new(1.2, Color32::from_rgb(200, 60, 60)),
                        );
                    } else {
                        painter.rect_filled(sw_rect, 0.0, Color32::from_rgb(r, g, b));
                    }
                    let is_hov = hover_pos.is_some_and(|p| sw_rect.contains(p));
                    if is_hov {
                        hovered_entry = Some((i, [r, g, b, a]));
                    }
                    painter.rect_stroke(
                        sw_rect,
                        0.0,
                        Stroke::new(
                            1.0,
                            if is_hov {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(35, 35, 35)
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                }
                if let Some((idx, [r, g, b, a])) = hovered_entry {
                    grid_resp.on_hover_text(format!(
                        "Index {idx}: #{r:02X}{g:02X}{b:02X} (RGBA {r}, {g}, {b}, {a})"
                    ));
                }
            });
    }

    // 3. Image Size Section
    ui.add_space(6.0);
    egui::Frame::group(ui.style())
        .fill(THEME_PANEL_BG)
        .stroke(Stroke::new(1.0, THEME_BORDER))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.strong("Image Size");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let lock_lbl = if dlg.lock_aspect { "🔒" } else { "🔓" };
                    if ui
                        .selectable_label(dlg.lock_aspect, lock_lbl)
                        .on_hover_text("Constrain Proportions")
                        .clicked()
                    {
                        dlg.lock_aspect = !dlg.lock_aspect;
                    }
                });
            });
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                ui.label("W:");
                let mut w = dlg.opts.width as i32;
                if ui
                    .add(egui::DragValue::new(&mut w).range(1..=8192).suffix(" px"))
                    .changed()
                {
                    dlg.opts.width = w.clamp(1, 8192) as u32;
                    if dlg.lock_aspect {
                        dlg.opts.height =
                            ((dlg.opts.width as f32 / dlg.aspect).round() as u32).clamp(1, 8192);
                    }
                    dlg.percent = (dlg.opts.width as f32 / dlg.orig_w as f32) * 100.0;
                }
                ui.label("H:");
                let mut h = dlg.opts.height as i32;
                if ui
                    .add(egui::DragValue::new(&mut h).range(1..=8192).suffix(" px"))
                    .changed()
                {
                    dlg.opts.height = h.clamp(1, 8192) as u32;
                    if dlg.lock_aspect {
                        dlg.opts.width =
                            ((dlg.opts.height as f32 * dlg.aspect).round() as u32).clamp(1, 8192);
                    }
                    dlg.percent = (dlg.opts.width as f32 / dlg.orig_w as f32) * 100.0;
                }
            });

            ui.horizontal(|ui| {
                ui.label("Percent:");
                if ui
                    .add(
                        egui::DragValue::new(&mut dlg.percent)
                            .range(1.0..=400.0)
                            .speed(0.5)
                            .suffix("%"),
                    )
                    .changed()
                {
                    let scale = dlg.percent / 100.0;
                    dlg.opts.width = ((dlg.orig_w as f32 * scale).round() as u32).clamp(1, 8192);
                    dlg.opts.height = ((dlg.orig_h as f32 * scale).round() as u32).clamp(1, 8192);
                }
                if (dlg.opts.width, dlg.opts.height) != (dlg.orig_w, dlg.orig_h)
                    && ui.small_button("Reset").clicked()
                {
                    dlg.opts.width = dlg.orig_w;
                    dlg.opts.height = dlg.orig_h;
                    dlg.percent = 100.0;
                }
            });

            ui.horizontal(|ui| {
                ui.label("Quality:");
                egui::ComboBox::from_id_salt("sfw_resample_combo")
                    .width(175.0)
                    .selected_text(dlg.opts.resample.label())
                    .show_ui(ui, |ui| {
                        for f in [
                            ResampleFilter::Bicubic,
                            ResampleFilter::Lanczos3,
                            ResampleFilter::Nearest,
                        ] {
                            ui.selectable_value(&mut dlg.opts.resample, f, f.label());
                        }
                    });
            });
        });

    // 4. Animation Section
    if dlg.source_frames.len() > 1 || dlg.opts.format.supports_animation() {
        ui.add_space(6.0);
        egui::Frame::group(ui.style())
            .fill(THEME_PANEL_BG)
            .stroke(Stroke::new(1.0, THEME_BORDER))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.strong("Animation");
                ui.add_space(3.0);

                let can_anim = dlg.source_frames.len() > 1 && dlg.opts.format.supports_animation();
                ui.horizontal(|ui| {
                    ui.add_enabled(
                        can_anim,
                        egui::Checkbox::new(
                            &mut dlg.opts.animate,
                            format!("Animate ({} frames)", dlg.source_frames.len()),
                        ),
                    );
                });

                ui.horizontal(|ui| {
                    ui.label("Looping Options:");
                    egui::ComboBox::from_id_salt("sfw_loop_combo")
                        .width(110.0)
                        .selected_text(dlg.opts.loop_mode.label())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut dlg.opts.loop_mode,
                                AnimationLoop::Forever,
                                "Forever",
                            );
                            ui.selectable_value(
                                &mut dlg.opts.loop_mode,
                                AnimationLoop::Once,
                                "Once",
                            );
                            ui.selectable_value(
                                &mut dlg.opts.loop_mode,
                                AnimationLoop::Count(3),
                                "Custom Count",
                            );
                        });
                    if let AnimationLoop::Count(ref mut n) = dlg.opts.loop_mode {
                        let mut c = *n as i32;
                        if ui
                            .add(egui::DragValue::new(&mut c).range(1..=999))
                            .changed()
                        {
                            *n = c.clamp(1, 999) as u16;
                        }
                    }
                });

                let total = dlg
                    .result
                    .as_ref()
                    .map_or(dlg.source_frames.len(), |r| r.preview_frames.len().max(1));
                let cur = dlg.current_frame.min(total.saturating_sub(1));
                let cur_delay = dlg
                    .result
                    .as_ref()
                    .and_then(|r| r.preview_frames.get(cur).map(|f| f.1))
                    .unwrap_or(100);

                ui.horizontal(|ui| {
                    ui.add_enabled_ui(total > 1, |ui| {
                        if ui.small_button("|<").clicked() {
                            dlg.playing = false;
                            dlg.current_frame = 0;
                        }
                        if ui.small_button("<").clicked() {
                            dlg.playing = false;
                            dlg.current_frame = if cur == 0 { total - 1 } else { cur - 1 };
                        }
                        let play_lbl = if dlg.playing { "■" } else { "▶" };
                        if ui.small_button(play_lbl).clicked() {
                            dlg.playing = !dlg.playing;
                            dlg.last_step_time = 0.0;
                        }
                        if ui.small_button(">").clicked() {
                            dlg.playing = false;
                            dlg.current_frame = (cur + 1) % total;
                        }
                        if ui.small_button(">|").clicked() {
                            dlg.playing = false;
                            dlg.current_frame = total - 1;
                        }
                    });
                    ui.weak(format!("{} of {} ({cur_delay}ms)", cur + 1, total));
                });
            });
    }
}

fn format_opt_caption(opts: &SaveForWebOptions, bytes: usize) -> String {
    let size = format_bytes(bytes);
    match opts.format {
        SaveForWebFormat::Gif => {
            let mode = if opts.animate { "Animated GIF" } else { "GIF" };
            format!(
                "{mode}  •  {size}  •  {} colors  •  {}% dither",
                opts.colors, opts.dither_pct
            )
        }
        SaveForWebFormat::Png8 => format!(
            "PNG-8  •  {size}  •  {} colors  •  {}% dither",
            opts.colors, opts.dither_pct
        ),
        SaveForWebFormat::Jpeg => format!("JPEG  •  {size}  •  Quality {}", opts.quality),
        SaveForWebFormat::Png24 => {
            let trans = if opts.transparency { "RGBA" } else { "RGB" };
            format!("PNG-24 ({trans})  •  {size}")
        }
        SaveForWebFormat::WebP => {
            let mode = if opts.animate {
                "Animated WebP"
            } else {
                "WebP"
            };
            let trans = if opts.transparency { "RGBA" } else { "RGB" };
            format!("{mode} ({trans})  •  {size}")
        }
    }
}

fn format_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f32 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f32 / (1024.0 * 1024.0))
    }
}
