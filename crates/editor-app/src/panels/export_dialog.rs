//! Background-threaded Export As modal dialog for ImageBear.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use editor_core::{
    CanvasDoc, ColorRgba8, ExportFormat, ExportOptions, ResampleFilter, encode_export_bytes,
    export_document_to_file,
};
use editor_ui::theme::current_palette;

use crate::preferences::{ExportRecipe, Preferences};

/// Identifies the exact options a size estimate belongs to, so a stale worker result is ignored.
type PreviewKey = (ExportOptions, u32, u64);

struct PreviewJob {
    key: PreviewKey,
    rx: Receiver<Result<usize, String>>,
}

struct ExportJob {
    path: PathBuf,
    /// `(result, output width, output height)` from the worker.
    rx: Receiver<(Result<(), String>, u32, u32)>,
}

pub struct ExportDialog {
    pub opts: ExportOptions,
    cached_size_bytes: usize,
    recipe_name: String,
    max_long_edge: u32,
    preview_key: PreviewKey,
    preview_dirty: bool,
    preview_job: Option<PreviewJob>,
    export_job: Option<ExportJob>,
}

impl ExportDialog {
    pub fn open(doc: &CanvasDoc, opts: ExportOptions) -> Self {
        Self {
            opts,
            cached_size_bytes: 0,
            recipe_name: String::new(),
            max_long_edge: 0,
            preview_key: (opts, 0, doc.history.revision()),
            preview_dirty: true,
            preview_job: None,
            export_job: None,
        }
    }
}

fn spawn_preview_job(
    doc: &CanvasDoc,
    opts: ExportOptions,
    edge: u32,
    key: PreviewKey,
) -> PreviewJob {
    let (tx, rx) = mpsc::channel();
    let doc = doc.clone();
    thread::Builder::new()
        .name("imagebear-export-preview".to_string())
        .spawn(move || {
            let export_doc = sized_export_doc(&doc, opts.format, edge);
            let result = encode_export_bytes(&export_doc, opts).map(|bytes| bytes.len());
            let _ = tx.send(result);
        })
        .expect("spawn export preview worker");
    PreviewJob { key, rx }
}

fn spawn_export_job(doc: &CanvasDoc, path: PathBuf, opts: ExportOptions, edge: u32) -> ExportJob {
    let (tx, rx) = mpsc::channel();
    let doc = doc.clone();
    let worker_path = path.clone();
    thread::Builder::new()
        .name("imagebear-export".to_string())
        .spawn(move || {
            let export_doc = sized_export_doc(&doc, opts.format, edge);
            let result = export_document_to_file(&export_doc, &worker_path, opts);
            let _ = tx.send((result, export_doc.width, export_doc.height));
        })
        .expect("spawn export worker");
    ExportJob { path, rx }
}

/// Output dimensions after fitting the longest edge, preserving aspect ratio.
fn scaled_export_size(doc: &CanvasDoc, max_long_edge: u32) -> (u32, u32) {
    let longest = doc.width.max(doc.height);
    if max_long_edge == 0 || max_long_edge >= longest {
        return (doc.width, doc.height);
    }
    let scale = max_long_edge as f32 / longest as f32;
    (
        ((doc.width as f32 * scale).round() as u32).max(1),
        ((doc.height as f32 * scale).round() as u32).max(1),
    )
}

/// A resized copy for raster export; layered/vector formats keep their native size.
fn sized_export_doc(doc: &CanvasDoc, format: ExportFormat, max_long_edge: u32) -> CanvasDoc {
    let (width, height) = scaled_export_size(doc, max_long_edge);
    let mut copy = doc.clone();
    if (width, height) != (doc.width, doc.height)
        && !matches!(
            format,
            ExportFormat::Psd | ExportFormat::Rpsd | ExportFormat::Svg
        )
    {
        copy.resize_image(width, height, ResampleFilter::Lanczos3);
    }
    copy
}

pub fn show_export_modal(
    ctx: &egui::Context,
    doc: &CanvasDoc,
    dlg_slot: &mut Option<ExportDialog>,
    status_message: &mut Option<String>,
    preferences: &mut Preferences,
) {
    let Some(mut dlg) = dlg_slot.take() else {
        return;
    };
    let pal = current_palette(ctx);
    let mut open = true;
    let mut cancel = false;
    let mut save_done = false;

    // Finish a background estimate, then start the newest one if the options changed.
    let mut finished_preview = None;
    if let Some(job) = &dlg.preview_job {
        match job.rx.try_recv() {
            Ok(result) => finished_preview = Some((job.key, result)),
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            Err(TryRecvError::Disconnected) => {
                finished_preview = Some((job.key, Err("preview worker stopped".to_string())))
            }
        }
    }
    if let Some((key, result)) = finished_preview {
        dlg.preview_job = None;
        if key == dlg.preview_key {
            match result {
                Ok(bytes) => dlg.cached_size_bytes = bytes,
                Err(err) => *status_message = Some(format!("Export preview failed: {err}")),
            }
            dlg.preview_dirty = false;
        } else {
            dlg.preview_dirty = true;
        }
    }
    let key = (dlg.opts, dlg.max_long_edge, doc.history.revision());
    if key != dlg.preview_key {
        dlg.preview_key = key;
        dlg.preview_dirty = true;
    }
    if dlg.preview_dirty && dlg.preview_job.is_none() {
        dlg.preview_job = Some(spawn_preview_job(doc, dlg.opts, dlg.max_long_edge, key));
        dlg.preview_dirty = false;
    }

    // Finish a background export; the modal stays open until the file is actually written.
    if let Some(job) = &dlg.export_job {
        match job.rx.try_recv() {
            Ok((result, width, height)) => {
                let path = job.path.clone();
                dlg.export_job = None;
                match result {
                    Ok(()) => {
                        if preferences.set_export_options(dlg.opts) {
                            preferences.save();
                        }
                        let bytes = std::fs::metadata(&path)
                            .map(|meta| meta.len())
                            .unwrap_or(dlg.cached_size_bytes as u64);
                        *status_message = Some(format!(
                            "Exported {} ({} × {}, {:.1} KB)",
                            path.display(),
                            width,
                            height,
                            bytes as f32 / 1024.0
                        ));
                        save_done = true;
                    }
                    Err(err) => *status_message = Some(format!("Export failed: {err}")),
                }
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            Err(TryRecvError::Disconnected) => {
                dlg.export_job = None;
                *status_message = Some("Export failed: worker stopped unexpectedly".to_string());
            }
        }
    }
    if save_done {
        return;
    }

    egui::Window::new("Export As")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .movable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Format:");
                egui::ComboBox::from_id_salt("export_format_combo")
                    .width(210.0)
                    .selected_text(dlg.opts.format.label())
                    .show_ui(ui, |ui| {
                        for fmt in ExportFormat::ALL {
                            ui.selectable_value(&mut dlg.opts.format, fmt, fmt.label());
                        }
                    });
            });

            if dlg.opts.format == ExportFormat::Jpeg {
                let mut q = dlg.opts.jpeg_quality as i32;
                if ui
                    .add(egui::Slider::new(&mut q, 1..=100).text("JPEG Quality"))
                    .changed()
                {
                    dlg.opts.jpeg_quality = q as u8;
                }
                let mut matte = dlg.opts.jpeg_matte.to_array();
                ui.horizontal(|ui| {
                    ui.label("Matte Background:");
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut matte)
                        .changed()
                    {
                        dlg.opts.jpeg_matte = ColorRgba8::from_array(matte);
                    }
                });
            }

            ui.horizontal(|ui| {
                ui.label("Recipe:");
                let selected = if dlg.recipe_name.is_empty() {
                    "Custom".to_string()
                } else {
                    dlg.recipe_name.clone()
                };
                egui::ComboBox::from_id_salt("export_recipe_combo")
                    .width(150.0)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for recipe in preferences.export_recipes() {
                            if ui
                                .selectable_label(dlg.recipe_name == recipe.name, &recipe.name)
                                .clicked()
                            {
                                dlg.opts = recipe.options;
                                dlg.max_long_edge = recipe.max_long_edge;
                                dlg.recipe_name = recipe.name.clone();
                            }
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Resize long edge:");
                let mut edge = dlg.max_long_edge;
                if ui
                    .add(
                        egui::DragValue::new(&mut edge)
                            .range(0..=16_384)
                            .speed(4.0)
                            .suffix(" px"),
                    )
                    .changed()
                {
                    dlg.max_long_edge = edge;
                }
                let (width, height) = scaled_export_size(doc, dlg.max_long_edge);
                ui.label(
                    egui::RichText::new(format!("{width} × {height} px"))
                        .small()
                        .color(pal.text_muted),
                );
            });
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut dlg.recipe_name)
                        .hint_text("Recipe name")
                        .desired_width(140.0),
                );
                if ui.button("Save recipe").clicked() {
                    let name = if dlg.recipe_name.trim().is_empty() {
                        "My Export".to_string()
                    } else {
                        dlg.recipe_name.trim().to_string()
                    };
                    dlg.recipe_name = name.clone();
                    preferences.save_export_recipe(ExportRecipe {
                        name,
                        options: dlg.opts,
                        max_long_edge: dlg.max_long_edge,
                    });
                    preferences.save();
                }
                let exists = !dlg.recipe_name.is_empty()
                    && preferences
                        .export_recipes()
                        .iter()
                        .any(|recipe| recipe.name == dlg.recipe_name);
                if exists && ui.button("Delete recipe").clicked() {
                    preferences.remove_export_recipe(&dlg.recipe_name);
                    preferences.save();
                    dlg.recipe_name.clear();
                }
            });

            ui.label(
                egui::RichText::new(
                    "XMP, EXIF, and IPTC metadata are not copied. ICC profiles are preserved where supported.",
                )
                .small()
                .color(pal.text_muted),
            );

            let previewing = dlg.preview_job.is_some() || dlg.preview_dirty;
            if dlg.cached_size_bytes == 0 && previewing {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Estimating file size…").color(pal.text_muted));
                });
            } else {
                let kb = dlg.cached_size_bytes as f32 / 1024.0;
                let suffix = if previewing { " (updating…)" } else { "" };
                ui.label(
                    egui::RichText::new(format!("Estimated file size: {:.1} KB{suffix}", kb))
                        .color(pal.text_muted),
                );
            }
            if dlg.export_job.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        egui::RichText::new("Exporting in the background…").color(pal.text_muted),
                    );
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                let exporting = dlg.export_job.is_some();
                if ui
                    .add_enabled(!exporting, egui::Button::new("Export..."))
                    .clicked()
                {
                    let ext = dlg.opts.format.extension();
                    let base = doc
                        .name
                        .rsplit_once('.')
                        .map_or(doc.name.as_str(), |(stem, _)| stem);
                    let mut dialog = rfd::FileDialog::new()
                        .set_file_name(format!("{base}.{ext}"))
                        .add_filter(dlg.opts.format.label(), &[ext]);
                    if let Some(folder) = preferences.last_folder() {
                        dialog = dialog.set_directory(folder);
                    }
                    if let Some(path) = dialog.save_file() {
                        if preferences.remember_file_path(&path) {
                            preferences.save();
                        }
                        dlg.export_job = Some(spawn_export_job(
                            doc,
                            path.clone(),
                            dlg.opts,
                            dlg.max_long_edge,
                        ));
                        *status_message = Some(format!("Exporting {}…", path.display()));
                    }
                }
                if ui
                    .add_enabled(!exporting, egui::Button::new("Cancel"))
                    .clicked()
                {
                    cancel = true;
                }
            });
        });

    // A running write owns the dialog until it finishes, even if the title-bar X was clicked.
    if dlg.export_job.is_some() {
        open = true;
        cancel = false;
    }
    if !save_done && !cancel && open {
        *dlg_slot = Some(dlg);
    }
}

#[cfg(test)]
mod export_dialog_tests {
    use super::*;

    #[test]
    fn scaled_export_size_fits_the_long_edge_and_keeps_aspect() {
        let doc = CanvasDoc::new_blank("test", 400, 200, None);
        assert_eq!(scaled_export_size(&doc, 0), (400, 200));
        assert_eq!(scaled_export_size(&doc, 10_000), (400, 200));
        assert_eq!(scaled_export_size(&doc, 100), (100, 50));
        assert_eq!(scaled_export_size(&doc, 1), (1, 1));
    }

    #[test]
    fn resized_copy_is_only_made_for_raster_formats() {
        let doc = CanvasDoc::new_blank("test", 400, 200, None);
        let png = sized_export_doc(&doc, ExportFormat::Png, 100);
        assert_eq!((png.width, png.height), (100, 50));
        let psd = sized_export_doc(&doc, ExportFormat::Psd, 100);
        assert_eq!((psd.width, psd.height), (400, 200));
    }

    #[test]
    fn opening_the_dialog_defers_encoding() {
        let doc = CanvasDoc::new_blank("test", 32, 32, None);
        let dlg = ExportDialog::open(&doc, ExportOptions::default());
        assert_eq!(dlg.cached_size_bytes, 0);
        assert!(dlg.preview_dirty);
        assert!(dlg.preview_job.is_none());
        assert!(dlg.export_job.is_none());
    }

    #[test]
    fn background_export_finishes_and_writes_the_file() {
        let doc = CanvasDoc::new_blank("test", 8, 8, Some(ColorRgba8::WHITE));
        let path = std::env::temp_dir().join(format!(
            "imagebear-export-test-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let job = spawn_export_job(&doc, path.clone(), ExportOptions::default(), 0);
        let mut finished = None;
        for _ in 0..200 {
            match job.rx.try_recv() {
                Ok(result) => {
                    finished = Some(result);
                    break;
                }
                Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(10)),
                Err(TryRecvError::Disconnected) => break,
            }
        }
        let (result, width, height) = finished.expect("background export finished");
        assert!(result.is_ok(), "{result:?}");
        assert_eq!((width, height), (8, 8));
        assert!(path.is_file());
        let _ = std::fs::remove_file(path);
    }
}
