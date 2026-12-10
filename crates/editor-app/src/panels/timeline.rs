//! Frame Animation Timeline panel with filmstrip thumbnails, playback, delays,
//! loop count, frame creation/reordering, and Onion Skin toggle.

use std::collections::HashMap;
use std::time::Duration;

use editor_core::{AnimationLoop, CanvasDoc};
use egui::{
    Color32, ColorImage, CornerRadius, Margin, Pos2, Rect, Sense, Stroke, TextureFilter,
    TextureHandle, TextureOptions, pos2, vec2,
};

use editor_ui::theme::{THEME_ACCENT, THEME_BAR_BG, THEME_BORDER, THEME_PANEL_BG, THEME_WELL_BG};

pub struct TimelineState {
    pub open: bool,
    pub playing: bool,
    pub last_step_time: f64,
    pub loops_done: u16,
    thumb_cache: HashMap<u64, (u64, TextureHandle)>,
}

impl TimelineState {
    pub fn with_open(open: bool) -> Self {
        Self {
            open,
            ..Default::default()
        }
    }
}

impl Default for TimelineState {
    fn default() -> Self {
        Self {
            open: false,
            playing: false,
            last_step_time: 0.0,
            loops_done: 0,
            thumb_cache: HashMap::new(),
        }
    }
}

pub fn show_timeline_panel(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    doc: &mut CanvasDoc,
    thumb_gen: u64,
    state: &mut TimelineState,
) {
    if doc.timeline.frames.is_empty() {
        state.playing = false;
        ui.horizontal(|ui| {
            ui.strong("TIMELINE");
            ui.separator();
            if ui.button("Create Frame Animation").clicked() {
                doc.ensure_timeline_initialized();
            }
            if ui.button("Make Frames From Layers").clicked() {
                doc.make_frames_from_layers(100);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("×")
                    .on_hover_text("Hide Timeline")
                    .clicked()
                {
                    state.open = false;
                }
            });
        });
        return;
    }

    // Playback scheduler
    if state.playing && doc.timeline.frames.len() > 1 {
        let now = ctx.input(|i| i.time);
        let cur = doc
            .timeline
            .active_frame
            .min(doc.timeline.frames.len().saturating_sub(1));
        let delay_s = (doc.timeline.frames[cur].delay_ms.max(20) as f64) / 1000.0;
        if state.last_step_time == 0.0 {
            state.last_step_time = now;
        }
        let elapsed = now - state.last_step_time;
        if elapsed >= delay_s {
            state.last_step_time = now;
            let next = cur + 1;
            if next < doc.timeline.frames.len() {
                doc.select_animation_frame(next);
            } else {
                match doc.timeline.loop_mode {
                    AnimationLoop::Forever => {
                        doc.select_animation_frame(0);
                    }
                    AnimationLoop::Once => {
                        state.playing = false;
                        state.loops_done = 0;
                    }
                    AnimationLoop::Count(limit) => {
                        state.loops_done += 1;
                        if state.loops_done >= limit.max(1) {
                            state.playing = false;
                            state.loops_done = 0;
                        } else {
                            doc.select_animation_frame(0);
                        }
                    }
                }
            }
        }
        if state.playing {
            let cur_after = doc
                .timeline
                .active_frame
                .min(doc.timeline.frames.len().saturating_sub(1));
            let next_delay = doc.timeline.frames[cur_after].delay_ms.max(20) as f64 / 1000.0;
            let rem_ms = ((next_delay - (now - state.last_step_time)).max(0.016) * 1000.0) as u64;
            ctx.request_repaint_after(Duration::from_millis(rem_ms));
        }
    } else if doc.timeline.frames.len() <= 1 {
        state.playing = false;
    }

    // Toolbar row
    ui.horizontal(|ui| {
        ui.strong("TIMELINE");
        ui.separator();

        let n_frames = doc.timeline.frames.len();
        let active = doc.timeline.active_frame.min(n_frames.saturating_sub(1));

        if ui.small_button("|<").on_hover_text("First Frame").clicked() {
            state.playing = false;
            doc.select_animation_frame(0);
        }
        if ui
            .small_button("<")
            .on_hover_text("Previous Frame")
            .clicked()
        {
            state.playing = false;
            let prev = if active == 0 {
                n_frames - 1
            } else {
                active - 1
            };
            doc.select_animation_frame(prev);
        }
        let play_lbl = if state.playing {
            "■ Stop"
        } else {
            "▶ Play"
        };
        if ui
            .small_button(play_lbl)
            .on_hover_text("Play / Stop Animation")
            .clicked()
        {
            state.playing = !state.playing;
            state.loops_done = 0;
            state.last_step_time = ctx.input(|i| i.time);
        }
        if ui.small_button(">").on_hover_text("Next Frame").clicked() {
            state.playing = false;
            doc.select_animation_frame((active + 1) % n_frames);
        }
        if ui.small_button(">|").on_hover_text("Last Frame").clicked() {
            state.playing = false;
            doc.select_animation_frame(n_frames - 1);
        }

        ui.separator();
        ui.label("Loop:");
        egui::ComboBox::from_id_salt("timeline_loop_combo")
            .width(86.0)
            .selected_text(doc.timeline.loop_mode.label())
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut doc.timeline.loop_mode,
                    AnimationLoop::Forever,
                    "Forever",
                );
                ui.selectable_value(&mut doc.timeline.loop_mode, AnimationLoop::Once, "Once");
                ui.selectable_value(
                    &mut doc.timeline.loop_mode,
                    AnimationLoop::Count(3),
                    "3 Times",
                );
            });
        if let AnimationLoop::Count(ref mut n) = doc.timeline.loop_mode {
            let mut cnt = *n as i32;
            if ui
                .add(egui::DragValue::new(&mut cnt).range(1..=999).suffix("x"))
                .changed()
            {
                *n = cnt.clamp(1, 999) as u16;
            }
        }

        ui.separator();
        ui.checkbox(&mut doc.timeline.onion_skin, "Onion Skin");

        ui.separator();
        if ui
            .small_button("+ Frame")
            .on_hover_text("Duplicate Selected Frame")
            .clicked()
        {
            let cur_delay = doc.timeline.frames.get(active).map_or(100, |f| f.delay_ms);
            doc.add_animation_frame(cur_delay);
        }
        if ui
            .add_enabled(n_frames > 1, egui::Button::new("🗑").small())
            .on_hover_text("Delete Selected Frame")
            .clicked()
        {
            state.playing = false;
            doc.delete_animation_frame(active);
        }
        if ui
            .add_enabled(active > 0, egui::Button::new("◀").small())
            .on_hover_text("Move Frame Left")
            .clicked()
        {
            doc.move_animation_frame(active, active - 1);
        }
        if ui
            .add_enabled(active + 1 < n_frames, egui::Button::new("▶").small())
            .on_hover_text("Move Frame Right")
            .clicked()
        {
            doc.move_animation_frame(active, active + 1);
        }
        if ui
            .small_button("From Layers")
            .on_hover_text("Create One Frame Per Top-Level Layer")
            .clicked()
        {
            state.playing = false;
            doc.make_frames_from_layers(100);
        }
        if ui
            .add_enabled(n_frames > 1, egui::Button::new("Reverse").small())
            .on_hover_text("Reverse Frame Order")
            .clicked()
        {
            doc.reverse_animation_frames();
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("×")
                .on_hover_text("Hide Timeline")
                .clicked()
            {
                state.playing = false;
                state.open = false;
            }
            ui.weak(format!("{} frames", n_frames));
        });
    });

    ui.add_space(4.0);

    // Prune deleted frame thumbnails lazily
    state
        .thumb_cache
        .retain(|fid, _| doc.timeline.frames.iter().any(|f| f.id == *fid));

    // Horizontal filmstrip of frame cards
    let mut select_req: Option<usize> = None;
    let mut delay_edit: Option<(usize, u32)> = None;

    egui::ScrollArea::horizontal()
        .id_salt("timeline_filmstrip_scroll")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for idx in 0..doc.timeline.frames.len() {
                    let frame = &doc.timeline.frames[idx];
                    let fid = frame.id;
                    let delay_ms = frame.delay_ms;
                    let is_active = idx == doc.timeline.active_frame;

                    let needs_render = state
                        .thumb_cache
                        .get(&fid)
                        .is_none_or(|(g, _)| *g != thumb_gen);
                    if needs_render
                        && let Some((tw, th, rgba)) = doc.render_frame_thumbnail_rgba8(idx, 60)
                    {
                        let img =
                            ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], &rgba);
                        let opts = TextureOptions {
                            magnification: TextureFilter::Linear,
                            minification: TextureFilter::Linear,
                            ..Default::default()
                        };
                        match state.thumb_cache.get_mut(&fid) {
                            Some((g, tex)) => {
                                *g = thumb_gen;
                                tex.set(img, opts);
                            }
                            None => {
                                let tex = ctx.load_texture(format!("tl_thumb_{fid}"), img, opts);
                                state.thumb_cache.insert(fid, (thumb_gen, tex));
                            }
                        }
                    }

                    let card_fill = if is_active {
                        THEME_BAR_BG
                    } else {
                        THEME_PANEL_BG
                    };
                    let card_stroke = if is_active {
                        Stroke::new(1.5, THEME_ACCENT)
                    } else {
                        Stroke::new(1.0, THEME_BORDER)
                    };

                    egui::Frame::NONE
                        .fill(card_fill)
                        .stroke(card_stroke)
                        .corner_radius(CornerRadius::same(2))
                        .inner_margin(Margin::same(4))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                let (thumb_r, resp) =
                                    ui.allocate_exact_size(vec2(64.0, 48.0), Sense::click());
                                ui.painter().rect_filled(thumb_r, 1.0, THEME_WELL_BG);
                                if let Some((_, tex)) = state.thumb_cache.get(&fid) {
                                    let ts = tex.resolution_vec2();
                                    let scale = (thumb_r.width() / ts.x.max(1.0))
                                        .min(thumb_r.height() / ts.y.max(1.0));
                                    let fit_rect =
                                        Rect::from_center_size(thumb_r.center(), ts * scale);
                                    ui.painter().image(
                                        tex.id(),
                                        fit_rect,
                                        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                }
                                ui.painter().text(
                                    pos2(thumb_r.min.x + 3.0, thumb_r.min.y + 2.0),
                                    egui::Align2::LEFT_TOP,
                                    format!("{}", idx + 1),
                                    egui::FontId::proportional(10.0),
                                    Color32::WHITE,
                                );
                                if resp.clicked() {
                                    select_req = Some(idx);
                                }

                                let delay_lbl = if delay_ms >= 1000 && delay_ms.is_multiple_of(1000)
                                {
                                    format!("{}s", delay_ms / 1000)
                                } else {
                                    format!("{:.2}s", delay_ms as f32 / 1000.0)
                                };
                                egui::ComboBox::from_id_salt(("tl_delay", fid))
                                    .width(60.0)
                                    .selected_text(delay_lbl)
                                    .show_ui(ui, |ui| {
                                        for &(lbl, ms) in &[
                                            ("0.03s (30ms)", 30u32),
                                            ("0.05s (50ms)", 50),
                                            ("0.10s (100ms)", 100),
                                            ("0.20s (200ms)", 200),
                                            ("0.50s (500ms)", 500),
                                            ("1.00s (1000ms)", 1000),
                                        ] {
                                            if ui.selectable_label(delay_ms == ms, lbl).clicked() {
                                                delay_edit = Some((idx, ms));
                                            }
                                        }
                                        ui.separator();
                                        let mut cur_ms = delay_ms as i32;
                                        if ui
                                            .add(
                                                egui::DragValue::new(&mut cur_ms)
                                                    .range(20..=10_000)
                                                    .suffix(" ms"),
                                            )
                                            .changed()
                                        {
                                            delay_edit =
                                                Some((idx, cur_ms.clamp(20, 10_000) as u32));
                                        }
                                    });
                            });
                        });
                }
            });
        });

    if let Some((idx, ms)) = delay_edit
        && let Some(f) = doc.timeline.frames.get_mut(idx)
    {
        f.delay_ms = ms;
    }
    if let Some(idx) = select_req {
        state.playing = false;
        doc.select_animation_frame(idx);
    }
}
