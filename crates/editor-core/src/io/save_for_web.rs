//! CS6-style "Save for Web" encoding, pure-Rust median-cut PNG-8 quantization
//! with Floyd-Steinberg dithering, transparency/matte compositing, and WYSIWYG preview decoding.

use std::io::{Cursor, Write};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, RgbaImage};

use crate::animation::AnimationLoop;
use crate::color::ColorRgba8;
use crate::document::CanvasDoc;
use crate::io::animation_io::{
    decode_gif_frames, decode_webp_frames, encode_animated_webp, encode_gif_frames,
};
use crate::transform::{ResampleFilter, resize_rgba8};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveForWebFormat {
    Gif,
    Png24,
    Png8,
    Jpeg,
    WebP,
}

impl SaveForWebFormat {
    pub const ALL: [Self; 5] = [Self::Gif, Self::Png24, Self::Png8, Self::Jpeg, Self::WebP];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Gif => "GIF (Static / Animated)",
            Self::Png24 => "PNG-24",
            Self::Png8 => "PNG-8 (Indexed)",
            Self::Jpeg => "JPEG",
            Self::WebP => "WebP (Lossless / Animated)",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Gif => "GIF",
            Self::Png24 => "PNG-24",
            Self::Png8 => "PNG-8",
            Self::Jpeg => "JPEG",
            Self::WebP => "WebP",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Gif => "gif",
            Self::Png24 | Self::Png8 => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
        }
    }

    pub const fn supports_transparency(self) -> bool {
        !matches!(self, Self::Jpeg)
    }

    pub const fn supports_quality(self) -> bool {
        matches!(self, Self::Jpeg)
    }

    pub const fn is_indexed(self) -> bool {
        matches!(self, Self::Png8 | Self::Gif)
    }

    pub const fn supports_animation(self) -> bool {
        matches!(self, Self::Gif | Self::WebP)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveForWebPreset {
    Gif128Dithered,
    Gif64NoDither,
    Png24,
    Png8Colors256Dithered,
    Png8Colors64NoDither,
    JpegHigh,
    JpegMedium,
    WebpLossless,
    WebpAnimated,
}

impl SaveForWebPreset {
    pub const ALL: [Self; 9] = [
        Self::Gif128Dithered,
        Self::Gif64NoDither,
        Self::Png24,
        Self::Png8Colors256Dithered,
        Self::Png8Colors64NoDither,
        Self::JpegHigh,
        Self::JpegMedium,
        Self::WebpLossless,
        Self::WebpAnimated,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Gif128Dithered => "GIF 128 Dithered",
            Self::Gif64NoDither => "GIF 64 No Dither",
            Self::Png24 => "PNG-24",
            Self::Png8Colors256Dithered => "PNG-8 256 Dithered",
            Self::Png8Colors64NoDither => "PNG-8 64 No Dither",
            Self::JpegHigh => "JPEG High (80)",
            Self::JpegMedium => "JPEG Medium (60)",
            Self::WebpLossless => "WebP Lossless",
            Self::WebpAnimated => "WebP Animated",
        }
    }

    pub fn apply(self, opts: &mut SaveForWebOptions) {
        match self {
            Self::Gif128Dithered => {
                opts.format = SaveForWebFormat::Gif;
                opts.transparency = true;
                opts.colors = 128;
                opts.dither_pct = 88;
            }
            Self::Gif64NoDither => {
                opts.format = SaveForWebFormat::Gif;
                opts.transparency = true;
                opts.colors = 64;
                opts.dither_pct = 0;
            }
            Self::Png24 => {
                opts.format = SaveForWebFormat::Png24;
                opts.transparency = true;
            }
            Self::Png8Colors256Dithered => {
                opts.format = SaveForWebFormat::Png8;
                opts.transparency = true;
                opts.colors = 256;
                opts.dither_pct = 100;
            }
            Self::Png8Colors64NoDither => {
                opts.format = SaveForWebFormat::Png8;
                opts.transparency = true;
                opts.colors = 64;
                opts.dither_pct = 0;
            }
            Self::JpegHigh => {
                opts.format = SaveForWebFormat::Jpeg;
                opts.quality = 80;
            }
            Self::JpegMedium => {
                opts.format = SaveForWebFormat::Jpeg;
                opts.quality = 60;
            }
            Self::WebpLossless => {
                opts.format = SaveForWebFormat::WebP;
                opts.transparency = true;
                opts.animate = false;
            }
            Self::WebpAnimated => {
                opts.format = SaveForWebFormat::WebP;
                opts.transparency = true;
                opts.animate = true;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveForWebOptions {
    pub format: SaveForWebFormat,
    pub quality: u8,
    pub transparency: bool,
    pub matte: Option<ColorRgba8>,
    pub colors: u16,
    pub dither_pct: u8,
    pub width: u32,
    pub height: u32,
    pub resample: ResampleFilter,
    pub animate: bool,
    pub loop_mode: AnimationLoop,
}

impl SaveForWebOptions {
    pub fn for_dimensions(width: u32, height: u32) -> Self {
        Self {
            format: SaveForWebFormat::Png24,
            quality: 80,
            transparency: true,
            matte: None,
            colors: 256,
            dither_pct: 100,
            width: width.max(1),
            height: height.max(1),
            resample: ResampleFilter::Bicubic,
            animate: true,
            loop_mode: AnimationLoop::Forever,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SaveForWebResult {
    pub encoded_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub preview_rgba8: Vec<u8>,
    pub preview_frames: Vec<(Vec<u8>, u32)>,
    pub palette: Vec<[u8; 4]>,
}

/// Encodes one or more animation frames `(rgba8, delay_ms)` for Save for Web
/// and decodes back WYSIWYG optimized preview frames.
pub fn encode_save_for_web_animation(
    source_frames: &[(Vec<u8>, u32)],
    src_w: u32,
    src_h: u32,
    opts: &SaveForWebOptions,
) -> Result<SaveForWebResult, String> {
    if source_frames.is_empty() {
        return Err("Save for Web requires at least one frame".to_string());
    }
    let expected = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "image dimensions overflow".to_string())?;
    for (i, (px, _)) in source_frames.iter().enumerate() {
        if px.len() != expected {
            return Err(format!(
                "source frame {i} length {} does not match {}x{} RGBA8",
                px.len(),
                src_w,
                src_h
            ));
        }
    }

    let tw = opts.width.clamp(1, 16384);
    let th = opts.height.clamp(1, 16384);
    let default_matte = opts.matte.unwrap_or(ColorRgba8::WHITE);

    if opts.animate && opts.format.supports_animation() && source_frames.len() > 1 {
        let mut resized_storage: Vec<(Vec<u8>, u32)> = Vec::with_capacity(source_frames.len());
        for (px, delay) in source_frames {
            let buf = if (tw, th) != (src_w, src_h) {
                resize_rgba8(px, src_w, src_h, tw, th, opts.resample)?
            } else {
                px.clone()
            };
            resized_storage.push((buf, *delay));
        }
        let frame_refs: Vec<(&[u8], u32)> = resized_storage
            .iter()
            .map(|(b, d)| (b.as_slice(), *d))
            .collect();

        match opts.format {
            SaveForWebFormat::Gif => {
                let (encoded_bytes, palette) = encode_gif_frames(
                    &frame_refs,
                    tw,
                    th,
                    opts.colors,
                    opts.dither_pct,
                    opts.transparency,
                    opts.matte,
                    opts.loop_mode,
                )?;
                let (_, _, preview_frames) = decode_gif_frames(&encoded_bytes)?;
                let preview_rgba8 = preview_frames
                    .first()
                    .map(|f| f.0.clone())
                    .unwrap_or_default();
                return Ok(SaveForWebResult {
                    encoded_bytes,
                    width: tw,
                    height: th,
                    preview_rgba8,
                    preview_frames,
                    palette,
                });
            }
            SaveForWebFormat::WebP => {
                let encoded_bytes = encode_animated_webp(
                    &frame_refs,
                    tw,
                    th,
                    opts.transparency,
                    default_matte,
                    opts.loop_mode,
                )?;
                let (_, _, preview_frames) = decode_webp_frames(&encoded_bytes)?;
                let preview_rgba8 = preview_frames
                    .first()
                    .map(|f| f.0.clone())
                    .unwrap_or_default();
                return Ok(SaveForWebResult {
                    encoded_bytes,
                    width: tw,
                    height: th,
                    preview_rgba8,
                    preview_frames,
                    palette: Vec::new(),
                });
            }
            _ => {}
        }
    }

    let mut res = encode_save_for_web_from_rgba(&source_frames[0].0, src_w, src_h, opts)?;
    if res.preview_frames.is_empty() {
        res.preview_frames = vec![(res.preview_rgba8.clone(), source_frames[0].1)];
    }
    Ok(res)
}

/// Encodes an already-flattened RGBA8 buffer for Save for Web and decodes back
/// the WYSIWYG optimized preview pixels.
pub fn encode_save_for_web_from_rgba(
    source_rgba8: &[u8],
    src_w: u32,
    src_h: u32,
    opts: &SaveForWebOptions,
) -> Result<SaveForWebResult, String> {
    let expected = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "image dimensions overflow".to_string())?;
    if source_rgba8.len() != expected {
        return Err(format!(
            "source buffer length {} does not match {}x{} RGBA8",
            source_rgba8.len(),
            src_w,
            src_h
        ));
    }

    let tw = opts.width.clamp(1, 16384);
    let th = opts.height.clamp(1, 16384);
    let working_rgba = if (tw, th) != (src_w, src_h) {
        resize_rgba8(source_rgba8, src_w, src_h, tw, th, opts.resample)?
    } else {
        source_rgba8.to_vec()
    };

    let default_matte = opts.matte.unwrap_or(ColorRgba8::WHITE);
    let mut palette: Vec<[u8; 4]> = Vec::new();

    let encoded_bytes = match opts.format {
        SaveForWebFormat::Gif => {
            let frames = [(&working_rgba[..], 100)];
            let (bytes, pal) = encode_gif_frames(
                &frames,
                tw,
                th,
                opts.colors,
                opts.dither_pct,
                opts.transparency,
                opts.matte,
                opts.loop_mode,
            )?;
            palette = pal;
            bytes
        }
        SaveForWebFormat::Png24 => {
            if opts.transparency {
                let img = RgbaImage::from_raw(tw, th, working_rgba)
                    .ok_or_else(|| "invalid RGBA buffer".to_string())?;
                encode_dynamic_image(&DynamicImage::ImageRgba8(img), ImageFormat::Png)?
            } else {
                let rgb = flatten_over_matte_rgb(&working_rgba, default_matte);
                let img = image::RgbImage::from_raw(tw, th, rgb)
                    .ok_or_else(|| "invalid RGB buffer".to_string())?;
                encode_dynamic_image(&DynamicImage::ImageRgb8(img), ImageFormat::Png)?
            }
        }
        SaveForWebFormat::WebP => {
            if opts.transparency {
                let img = RgbaImage::from_raw(tw, th, working_rgba)
                    .ok_or_else(|| "invalid RGBA buffer".to_string())?;
                encode_dynamic_image(&DynamicImage::ImageRgba8(img), ImageFormat::WebP)?
            } else {
                let rgb = flatten_over_matte_rgb(&working_rgba, default_matte);
                let img = image::RgbImage::from_raw(tw, th, rgb)
                    .ok_or_else(|| "invalid RGB buffer".to_string())?;
                encode_dynamic_image(&DynamicImage::ImageRgb8(img), ImageFormat::WebP)?
            }
        }
        SaveForWebFormat::Jpeg => {
            let rgb = flatten_over_matte_rgb(&working_rgba, default_matte);
            let mut out = Cursor::new(Vec::new());
            let mut enc = JpegEncoder::new_with_quality(&mut out, opts.quality.clamp(1, 100));
            enc.encode(&rgb, tw, th, image::ExtendedColorType::Rgb8)
                .map_err(|e| format!("JPEG encode failed: {e}"))?;
            out.into_inner()
        }
        SaveForWebFormat::Png8 => {
            let prepared =
                prepare_indexed_rgba(&working_rgba, opts.transparency, opts.matte, false);
            let alpha_palette = opts.transparency && opts.matte.is_none();
            let (pal, has_zero_alpha) = build_global_palette(
                &[&prepared],
                opts.colors.clamp(2, 256) as usize,
                opts.transparency,
                alpha_palette,
            );
            let indexed = map_frame_to_palette(
                &prepared,
                tw,
                th,
                &pal,
                has_zero_alpha,
                alpha_palette,
                opts.dither_pct,
            );
            palette = pal;
            encode_indexed_png8(tw, th, &indexed, &palette)?
        }
    };

    let dec_fmt = match opts.format {
        SaveForWebFormat::Gif => ImageFormat::Gif,
        SaveForWebFormat::Png24 | SaveForWebFormat::Png8 => ImageFormat::Png,
        SaveForWebFormat::Jpeg => ImageFormat::Jpeg,
        SaveForWebFormat::WebP => ImageFormat::WebP,
    };
    let decoded = image::load_from_memory_with_format(&encoded_bytes, dec_fmt)
        .map_err(|e| format!("preview decode failed: {e}"))?
        .into_rgba8();
    let preview_rgba8 = decoded.into_raw();

    Ok(SaveForWebResult {
        encoded_bytes,
        width: tw,
        height: th,
        preview_frames: vec![(preview_rgba8.clone(), 100)],
        preview_rgba8,
        palette,
    })
}

/// Flattens `doc` (including timeline frames if animated) and encodes it for Save for Web.
pub fn encode_save_for_web(
    doc: &CanvasDoc,
    opts: &SaveForWebOptions,
) -> Result<SaveForWebResult, String> {
    let frames = doc.export_animation_frames_rgba8();
    encode_save_for_web_animation(&frames, doc.width, doc.height, opts)
}

fn encode_dynamic_image(img: &DynamicImage, fmt: ImageFormat) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, fmt)
        .map_err(|e| format!("encode failed: {e}"))?;
    Ok(out.into_inner())
}

pub(crate) fn flatten_over_matte_rgb(rgba: &[u8], matte: ColorRgba8) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3] as f32 / 255.0;
        let inv = 1.0 - a;
        rgb.push(
            (px[0] as f32 * a + matte.r as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8,
        );
        rgb.push(
            (px[1] as f32 * a + matte.g as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8,
        );
        rgb.push(
            (px[2] as f32 * a + matte.b as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8,
        );
    }
    rgb
}

pub(crate) fn prepare_indexed_rgba(
    rgba: &[u8],
    transparency: bool,
    matte: Option<ColorRgba8>,
    binary_alpha: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    if !transparency {
        let m = matte.unwrap_or(ColorRgba8::WHITE);
        for px in rgba.as_chunks::<4>().0 {
            let a = px[3] as f32 / 255.0;
            let inv = 1.0 - a;
            out.push(
                (px[0] as f32 * a + m.r as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            );
            out.push(
                (px[1] as f32 * a + m.g as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            );
            out.push(
                (px[2] as f32 * a + m.b as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            );
            out.push(255);
        }
    } else if let Some(m) = matte {
        // CS6 Matte fringe blending: <50% alpha becomes transparent, >=50% composites onto matte.
        for px in rgba.as_chunks::<4>().0 {
            if px[3] < 128 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let a = px[3] as f32 / 255.0;
                let inv = 1.0 - a;
                out.push(
                    (px[0] as f32 * a + m.r as f32 * inv)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
                out.push(
                    (px[1] as f32 * a + m.g as f32 * inv)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
                out.push(
                    (px[2] as f32 * a + m.b as f32 * inv)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                );
                out.push(255);
            }
        }
    } else if binary_alpha {
        for px in rgba.as_chunks::<4>().0 {
            if px[3] < 128 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
    } else {
        out.extend_from_slice(rgba);
    }
    out
}

pub(crate) fn build_global_palette(
    prepared_frames: &[&[u8]],
    max_colors: usize,
    transparency: bool,
    alpha_palette: bool,
) -> (Vec<[u8; 4]>, bool) {
    let max_colors = max_colors.clamp(2, 256);
    let mut has_zero_alpha = false;
    let mut total_pixels = 0usize;
    for frame in prepared_frames {
        let pixels = frame.as_chunks::<4>().0;
        total_pixels += pixels.len();
        if transparency && !has_zero_alpha && pixels.iter().any(|p| p[3] == 0) {
            has_zero_alpha = true;
        }
    }

    let stride = (total_pixels / 16_384).max(1);
    let mut samples: Vec<[u8; 4]> = Vec::new();
    for frame in prepared_frames {
        let pixels = frame.as_chunks::<4>().0;
        for px in pixels.iter().step_by(stride) {
            if has_zero_alpha && px[3] == 0 {
                continue;
            }
            samples.push(*px);
        }
    }
    if samples.is_empty() {
        'outer: for frame in prepared_frames {
            for px in frame.as_chunks::<4>().0 {
                if !(has_zero_alpha && px[3] == 0) {
                    samples.push(*px);
                    if samples.len() >= 4096 {
                        break 'outer;
                    }
                }
            }
        }
    }

    let mut palette: Vec<[u8; 4]> = Vec::new();
    let opaque_start = if has_zero_alpha {
        palette.push([0, 0, 0, 0]);
        1
    } else {
        0
    };

    let budget = max_colors.saturating_sub(opaque_start);
    if !samples.is_empty() && budget > 0 {
        let mut cut = median_cut_palette(&mut samples, budget, alpha_palette);
        palette.append(&mut cut);
    }
    if palette.is_empty() {
        palette.push([0, 0, 0, 255]);
    }
    (palette, has_zero_alpha)
}

pub(crate) fn map_frame_to_palette(
    rgba: &[u8],
    width: u32,
    height: u32,
    palette: &[[u8; 4]],
    has_zero_alpha: bool,
    alpha_palette: bool,
    dither_pct: u8,
) -> Vec<u8> {
    let pixels = rgba.as_chunks::<4>().0;
    let opaque_start = usize::from(has_zero_alpha && palette.first().is_some_and(|p| p[3] == 0));
    let search_pal = &palette[opaque_start..];
    let w = width as usize;
    let h = height as usize;
    let dither = dither_pct.min(100) as f32 / 100.0;
    let mut indices = vec![0u8; w * h];
    let mut err_curr = vec![[0.0f32; 4]; w];
    let mut err_next = vec![[0.0f32; 4]; w];

    for y in 0..h {
        let row_off = y * w;
        for x in 0..w {
            let src = pixels[row_off + x];
            if has_zero_alpha && src[3] == 0 {
                indices[row_off + x] = 0;
                continue;
            }
            if search_pal.is_empty() {
                indices[row_off + x] = 0;
                continue;
            }

            let e = err_curr[x];
            let tr = (src[0] as f32 + e[0]).clamp(0.0, 255.0);
            let tg = (src[1] as f32 + e[1]).clamp(0.0, 255.0);
            let tb = (src[2] as f32 + e[2]).clamp(0.0, 255.0);
            let ta = if alpha_palette {
                (src[3] as f32 + e[3]).clamp(0.0, 255.0)
            } else {
                255.0
            };

            let rel_idx = nearest_palette_index(search_pal, tr, tg, tb, ta, alpha_palette);
            let abs_idx = opaque_start + rel_idx;
            indices[row_off + x] = abs_idx as u8;

            if dither > 0.0 {
                let chosen = palette[abs_idx];
                let qr = (tr - chosen[0] as f32) * dither;
                let qg = (tg - chosen[1] as f32) * dither;
                let qb = (tb - chosen[2] as f32) * dither;
                let qa = if alpha_palette {
                    (ta - chosen[3] as f32) * dither
                } else {
                    0.0
                };
                let qerr = [qr, qg, qb, qa];

                if x + 1 < w && !(has_zero_alpha && pixels[row_off + x + 1][3] == 0) {
                    add_weighted_err(&mut err_curr[x + 1], qerr, 7.0 / 16.0);
                }
                if y + 1 < h {
                    let next_row = (y + 1) * w;
                    if x > 0 && !(has_zero_alpha && pixels[next_row + x - 1][3] == 0) {
                        add_weighted_err(&mut err_next[x - 1], qerr, 3.0 / 16.0);
                    }
                    if !(has_zero_alpha && pixels[next_row + x][3] == 0) {
                        add_weighted_err(&mut err_next[x], qerr, 5.0 / 16.0);
                    }
                    if x + 1 < w && !(has_zero_alpha && pixels[next_row + x + 1][3] == 0) {
                        add_weighted_err(&mut err_next[x + 1], qerr, 1.0 / 16.0);
                    }
                }
            }
        }
        std::mem::swap(&mut err_curr, &mut err_next);
        err_next.fill([0.0; 4]);
    }

    indices
}

#[inline]
fn add_weighted_err(dst: &mut [f32; 4], err: [f32; 4], weight: f32) {
    dst[0] += err[0] * weight;
    dst[1] += err[1] * weight;
    dst[2] += err[2] * weight;
    dst[3] += err[3] * weight;
}

#[inline]
fn nearest_palette_index(
    pal: &[[u8; 4]],
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    alpha_palette: bool,
) -> usize {
    let mut best_idx = 0usize;
    let mut best_dist = f32::INFINITY;
    for (idx, p) in pal.iter().enumerate() {
        let dr = r - p[0] as f32;
        let dg = g - p[1] as f32;
        let db = b - p[2] as f32;
        let da = if alpha_palette { a - p[3] as f32 } else { 0.0 };
        let dist = dr * dr + dg * dg + db * db + da * da;
        if dist < best_dist {
            best_dist = dist;
            best_idx = idx;
            if dist == 0.0 {
                break;
            }
        }
    }
    best_idx
}

fn median_cut_palette(
    samples: &mut [[u8; 4]],
    target_colors: usize,
    alpha_palette: bool,
) -> Vec<[u8; 4]> {
    let target = target_colors.clamp(1, 256);
    let mut boxes: Vec<(usize, usize)> = vec![(0, samples.len())];

    while boxes.len() < target {
        let mut best_box_idx = None;
        let mut best_axis = 0usize;
        let mut best_score = 0u64;

        for (bi, &(start, end)) in boxes.iter().enumerate() {
            if end - start < 2 {
                continue;
            }
            let (axis, range) = widest_channel(&samples[start..end], alpha_palette);
            if range == 0 {
                continue;
            }
            let score = (range as u64) * ((end - start) as u64).max(1);
            if score > best_score {
                best_score = score;
                best_axis = axis;
                best_box_idx = Some(bi);
            }
        }

        let Some(bi) = best_box_idx else {
            break;
        };
        let (start, end) = boxes[bi];
        samples[start..end].sort_unstable_by_key(|p| p[best_axis]);
        let mid = start + (end - start) / 2;
        boxes[bi] = (start, mid);
        boxes.push((mid, end));
    }

    let mut out = Vec::with_capacity(boxes.len());
    for (start, end) in boxes {
        let slice = &samples[start..end];
        if slice.is_empty() {
            continue;
        }
        let n = slice.len() as u64;
        let (mut sr, mut sg, mut sb, mut sa) = (0u64, 0u64, 0u64, 0u64);
        for p in slice {
            sr += p[0] as u64;
            sg += p[1] as u64;
            sb += p[2] as u64;
            sa += p[3] as u64;
        }
        let a = if alpha_palette {
            ((sa + n / 2) / n).min(255) as u8
        } else {
            255
        };
        out.push([
            ((sr + n / 2) / n).min(255) as u8,
            ((sg + n / 2) / n).min(255) as u8,
            ((sb + n / 2) / n).min(255) as u8,
            a,
        ]);
    }
    out
}

fn widest_channel(slice: &[[u8; 4]], alpha_palette: bool) -> (usize, u8) {
    let mut mins = [255u8; 4];
    let mut maxs = [0u8; 4];
    let ch_count = if alpha_palette { 4 } else { 3 };
    for p in slice {
        for c in 0..ch_count {
            mins[c] = mins[c].min(p[c]);
            maxs[c] = maxs[c].max(p[c]);
        }
    }
    let mut best_axis = 0usize;
    let mut best_range = 0u8;
    for c in 0..ch_count {
        let range = maxs[c].saturating_sub(mins[c]);
        if range > best_range {
            best_range = range;
            best_axis = c;
        }
    }
    (best_axis, best_range)
}

fn encode_indexed_png8(
    width: u32,
    height: u32,
    indices: &[u8],
    palette: &[[u8; 4]],
) -> Result<Vec<u8>, String> {
    if palette.is_empty() || palette.len() > 256 {
        return Err("PNG-8 palette must contain 1..=256 colors".to_string());
    }
    let expected = (width as usize) * (height as usize);
    if indices.len() != expected {
        return Err("PNG-8 index buffer length mismatch".to_string());
    }

    let mut out = Vec::with_capacity(indices.len() / 2 + 1024);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 3; // indexed-color
    ihdr[10] = 0; // deflate
    ihdr[11] = 0; // adaptive filtering
    ihdr[12] = 0; // no interlace
    write_png_chunk(&mut out, *b"IHDR", &ihdr);

    let mut plte = Vec::with_capacity(palette.len() * 3);
    for p in palette {
        plte.push(p[0]);
        plte.push(p[1]);
        plte.push(p[2]);
    }
    write_png_chunk(&mut out, *b"PLTE", &plte);

    if let Some(last_translucent) = palette.iter().rposition(|p| p[3] < 255) {
        let trns: Vec<u8> = palette[..=last_translucent].iter().map(|p| p[3]).collect();
        write_png_chunk(&mut out, *b"tRNS", &trns);
    }

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    let w = width as usize;
    for row in indices.chunks_exact(w) {
        enc.write_all(&[0])
            .map_err(|e| format!("PNG-8 zlib write failed: {e}"))?;
        enc.write_all(row)
            .map_err(|e| format!("PNG-8 zlib write failed: {e}"))?;
    }
    let idat = enc
        .finish()
        .map_err(|e| format!("PNG-8 zlib finish failed: {e}"))?;
    write_png_chunk(&mut out, *b"IDAT", &idat);
    write_png_chunk(&mut out, *b"IEND", &[]);
    Ok(out)
}

fn write_png_chunk(out: &mut Vec<u8>, tag: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&tag);
    out.extend_from_slice(data);
    let crc = crc32_png(&tag, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32_png(tag: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in tag.iter().chain(data.iter()) {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rgba_with_alpha_and_gradient(w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                if x < w / 4 {
                    // Transparent left quarter
                    buf[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
                } else {
                    buf[idx] = ((x * 255) / w.max(1)) as u8;
                    buf[idx + 1] = ((y * 255) / h.max(1)) as u8;
                    buf[idx + 2] = (((x + y) * 127) / (w + h).max(1)) as u8;
                    buf[idx + 3] = 255;
                }
            }
        }
        buf
    }

    #[test]
    fn png24_transparency_toggle_applies_matte() {
        let src = sample_rgba_with_alpha_and_gradient(16, 16);

        let mut opts_trans = SaveForWebOptions::for_dimensions(16, 16);
        opts_trans.format = SaveForWebFormat::Png24;
        opts_trans.transparency = true;
        let res_trans = encode_save_for_web_from_rgba(&src, 16, 16, &opts_trans).unwrap();
        assert_eq!(res_trans.preview_rgba8[3], 0);

        let mut opts_matte = SaveForWebOptions::for_dimensions(16, 16);
        opts_matte.format = SaveForWebFormat::Png24;
        opts_matte.transparency = false;
        opts_matte.matte = Some(ColorRgba8::from_rgba(12, 34, 56, 255));
        let res_matte = encode_save_for_web_from_rgba(&src, 16, 16, &opts_matte).unwrap();
        assert_eq!(&res_matte.preview_rgba8[0..4], &[12, 34, 56, 255]);
    }

    #[test]
    fn png8_indexed_palette_and_trns_roundtrip() {
        let src = sample_rgba_with_alpha_and_gradient(32, 32);
        let mut opts = SaveForWebOptions::for_dimensions(32, 32);
        opts.format = SaveForWebFormat::Png8;
        opts.colors = 16;
        opts.dither_pct = 50;
        opts.transparency = true;

        let res = encode_save_for_web_from_rgba(&src, 32, 32, &opts).unwrap();
        // PNG header + IHDR color type 3 at byte index 25.
        assert_eq!(&res.encoded_bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert_eq!(&res.encoded_bytes[12..16], b"IHDR");
        assert_eq!(res.encoded_bytes[25], 3);
        assert!(res.palette.len() <= 16);
        assert!(!res.palette.is_empty());
        // Transparent top-left pixel must round-trip transparent.
        assert_eq!(res.preview_rgba8[3], 0);
        // Opaque bottom-right pixel must remain opaque.
        let last = res.preview_rgba8.len() - 4;
        assert_eq!(res.preview_rgba8[last + 3], 255);
    }

    #[test]
    fn jpeg_quality_changes_encoded_size() {
        let src = sample_rgba_with_alpha_and_gradient(64, 64);
        let mut opts = SaveForWebOptions::for_dimensions(64, 64);
        opts.format = SaveForWebFormat::Jpeg;
        opts.quality = 95;
        let hi = encode_save_for_web_from_rgba(&src, 64, 64, &opts).unwrap();
        opts.quality = 15;
        let lo = encode_save_for_web_from_rgba(&src, 64, 64, &opts).unwrap();
        assert!(hi.encoded_bytes.len() > lo.encoded_bytes.len());
    }

    #[test]
    fn save_for_web_resizes_output() {
        let src = sample_rgba_with_alpha_and_gradient(64, 32);
        let mut opts = SaveForWebOptions::for_dimensions(32, 16);
        opts.format = SaveForWebFormat::WebP;
        let res = encode_save_for_web_from_rgba(&src, 64, 32, &opts).unwrap();
        assert_eq!((res.width, res.height), (32, 16));
        assert_eq!(res.preview_rgba8.len(), 32 * 16 * 4);
    }
}
