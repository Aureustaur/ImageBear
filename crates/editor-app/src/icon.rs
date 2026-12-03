//! Embedded PhotoBear application icon loader for window chrome and UI badges.

use editor_core::decode_image_bytes_rgba;
use egui::{ColorImage, IconData, TextureFilter, TextureHandle, TextureOptions};

const ICON_PNG_BYTES: &[u8] = include_bytes!("../../../assets/photobear-icon.png");

/// Decodes the embedded PhotoBear bear paw PNG into window `IconData`.
pub fn load_window_icon() -> Option<IconData> {
    let (width, height, rgba) = decode_image_bytes_rgba(ICON_PNG_BYTES).ok()?;
    Some(IconData {
        rgba,
        width,
        height,
    })
}

/// Uploads the embedded PhotoBear bear paw PNG as a smooth GPU texture for UI chrome.
pub fn load_ui_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let (width, height, rgba) = decode_image_bytes_rgba(ICON_PNG_BYTES).ok()?;
    let img = ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba);
    Some(ctx.load_texture(
        "photobear_app_icon",
        img,
        TextureOptions {
            magnification: TextureFilter::Linear,
            minification: TextureFilter::Linear,
            ..Default::default()
        },
    ))
}
