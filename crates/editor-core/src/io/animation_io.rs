//! Pure-Rust Animated/Static GIF & Animated/Static WebP encoding and decoding.

use std::io::Cursor;

use gif::{DisposalMethod, Encoder as GifEncoder, Frame as GifFrame, Repeat};
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, DynamicImage, ImageFormat, RgbImage, RgbaImage};

use crate::animation::AnimationLoop;
use crate::color::ColorRgba8;
use crate::io::save_for_web::{
    build_global_palette, flatten_over_matte_rgb, map_frame_to_palette, prepare_indexed_rgba,
};

/// Decoded animation dimensions and RGBA8 frames `(pixels, delay_ms)`.
pub type DecodedAnimation = (u32, u32, Vec<(Vec<u8>, u32)>);

/// Encodes one or more RGBA8 frames `(pixels, delay_ms)` into a GIF byte stream + global palette.
#[allow(clippy::too_many_arguments)]
pub fn encode_gif_frames(
    frames: &[(&[u8], u32)],
    width: u32,
    height: u32,
    max_colors: u16,
    dither_pct: u8,
    transparency: bool,
    matte: Option<ColorRgba8>,
    loop_mode: AnimationLoop,
) -> Result<(Vec<u8>, Vec<[u8; 4]>), String> {
    if frames.is_empty() {
        return Err("GIF encode requires at least one frame".to_string());
    }
    let w16 = u16::try_from(width).map_err(|_| "GIF width exceeds 65535 px".to_string())?;
    let h16 = u16::try_from(height).map_err(|_| "GIF height exceeds 65535 px".to_string())?;
    if w16 == 0 || h16 == 0 {
        return Err("GIF dimensions must be >= 1".to_string());
    }

    let prepared: Vec<Vec<u8>> = frames
        .iter()
        .map(|(px, _)| prepare_indexed_rgba(px, transparency, matte, true))
        .collect();
    let prep_slices: Vec<&[u8]> = prepared.iter().map(Vec::as_slice).collect();

    let (palette, has_zero_alpha) = build_global_palette(
        &prep_slices,
        max_colors.clamp(2, 256) as usize,
        transparency,
        false,
    );

    let mut global_pal_rgb = Vec::with_capacity(palette.len() * 3);
    for &[r, g, b, _] in &palette {
        global_pal_rgb.push(r);
        global_pal_rgb.push(g);
        global_pal_rgb.push(b);
    }

    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out, w16, h16, &global_pal_rgb)
            .map_err(|e| format!("GIF header encode failed: {e}"))?;

        if frames.len() > 1 {
            let repeat = match loop_mode {
                AnimationLoop::Forever => Repeat::Infinite,
                AnimationLoop::Once => Repeat::Finite(0),
                AnimationLoop::Count(n) => Repeat::Finite(n.saturating_sub(1)),
            };
            enc.set_repeat(repeat)
                .map_err(|e| format!("GIF repeat encode failed: {e}"))?;
        }

        for (prep, &(_, delay_ms)) in prepared.iter().zip(frames.iter()) {
            let indices = map_frame_to_palette(
                prep,
                width,
                height,
                &palette,
                has_zero_alpha,
                false,
                dither_pct,
            );
            let mut frame = GifFrame::from_indexed_pixels(
                w16,
                h16,
                indices,
                if has_zero_alpha { Some(0) } else { None },
            );
            frame.delay = ((delay_ms.clamp(20, 60_000) + 5) / 10).max(1) as u16;
            frame.dispose = if has_zero_alpha {
                DisposalMethod::Background
            } else {
                DisposalMethod::Keep
            };
            enc.write_frame(&frame)
                .map_err(|e| format!("GIF frame encode failed: {e}"))?;
        }
    }

    Ok((out, palette))
}

/// Decodes a static or animated GIF into `(width, height, Vec<(rgba8, delay_ms)>)`.
pub fn decode_gif_frames(bytes: &[u8]) -> Result<DecodedAnimation, String> {
    let dec = GifDecoder::new(Cursor::new(bytes)).map_err(|e| format!("GIF decode failed: {e}"))?;
    let mut frames_out = Vec::new();
    let mut dims = None;
    for res in dec.into_frames() {
        let f = res.map_err(|e| format!("GIF frame decode failed: {e}"))?;
        let (num, den) = f.delay().numer_denom_ms();
        let delay_ms = (num / den.max(1)).clamp(20, 60_000);
        let buf = f.into_buffer();
        if dims.is_none() {
            dims = Some(buf.dimensions());
        }
        frames_out.push((buf.into_raw(), delay_ms));
    }
    let (w, h) = dims.ok_or_else(|| "GIF contained no frames".to_string())?;
    Ok((w, h, frames_out))
}

/// Encodes one or more RGBA8 frames `(pixels, delay_ms)` into a lossless animated WebP bitstream.
pub fn encode_animated_webp(
    frames: &[(&[u8], u32)],
    width: u32,
    height: u32,
    transparency: bool,
    matte: ColorRgba8,
    loop_mode: AnimationLoop,
) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("WebP encode requires at least one frame".to_string());
    }
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err("WebP dimensions must be 1..=16384".to_string());
    }

    if frames.len() == 1 {
        let mut out = Cursor::new(Vec::new());
        if transparency {
            let img = RgbaImage::from_raw(width, height, frames[0].0.to_vec())
                .ok_or_else(|| "invalid RGBA buffer".to_string())?;
            DynamicImage::ImageRgba8(img)
                .write_to(&mut out, ImageFormat::WebP)
                .map_err(|e| format!("WebP encode failed: {e}"))?;
        } else {
            let rgb = flatten_over_matte_rgb(frames[0].0, matte);
            let img = RgbImage::from_raw(width, height, rgb)
                .ok_or_else(|| "invalid RGB buffer".to_string())?;
            DynamicImage::ImageRgb8(img)
                .write_to(&mut out, ImageFormat::WebP)
                .map_err(|e| format!("WebP encode failed: {e}"))?;
        }
        return Ok(out.into_inner());
    }

    let mut body = Vec::with_capacity(frames.len() * (width as usize * height as usize / 2 + 64));

    // VP8X extended header (10 bytes): bit 1 = animation, bit 4 = alpha
    let mut vp8x = [0u8; 10];
    vp8x[0] = 0x02 | if transparency { 0x10 } else { 0x00 };
    write_le24(&mut vp8x[4..7], width - 1);
    write_le24(&mut vp8x[7..10], height - 1);
    write_riff_chunk(&mut body, *b"VP8X", &vp8x);

    // ANIM chunk (6 bytes): BGRA canvas clear + loop count
    let loop_count: u16 = match loop_mode {
        AnimationLoop::Forever => 0,
        AnimationLoop::Once => 1,
        AnimationLoop::Count(n) => n.max(1),
    };
    let mut anim = [0u8; 6];
    anim[0] = matte.b;
    anim[1] = matte.g;
    anim[2] = matte.r;
    anim[3] = if transparency { 0 } else { 255 };
    anim[4..6].copy_from_slice(&loop_count.to_le_bytes());
    write_riff_chunk(&mut body, *b"ANIM", &anim);

    for &(rgba, delay_ms) in frames {
        let mut single = Cursor::new(Vec::new());
        if transparency {
            let img = RgbaImage::from_raw(width, height, rgba.to_vec())
                .ok_or_else(|| "invalid RGBA frame".to_string())?;
            DynamicImage::ImageRgba8(img)
                .write_to(&mut single, ImageFormat::WebP)
                .map_err(|e| format!("WebP frame encode failed: {e}"))?;
        } else {
            let rgb = flatten_over_matte_rgb(rgba, matte);
            let img = RgbImage::from_raw(width, height, rgb)
                .ok_or_else(|| "invalid RGB frame".to_string())?;
            DynamicImage::ImageRgb8(img)
                .write_to(&mut single, ImageFormat::WebP)
                .map_err(|e| format!("WebP frame encode failed: {e}"))?;
        }
        let bitstream = extract_webp_bitstream_chunk(single.get_ref())?;

        let mut anmf = Vec::with_capacity(16 + bitstream.len());
        let mut hdr = [0u8; 16];
        // Frame X = 0, Y = 0
        write_le24(&mut hdr[6..9], width - 1);
        write_le24(&mut hdr[9..12], height - 1);
        write_le24(&mut hdr[12..15], delay_ms.clamp(1, 0x00FF_FFFF));
        // bit 1 = do not blend (replace), bit 0 = dispose to background
        hdr[15] = 0b0000_0011;
        anmf.extend_from_slice(&hdr);
        anmf.extend_from_slice(&bitstream);
        write_riff_chunk(&mut body, *b"ANMF", &anmf);
    }

    let mut riff = Vec::with_capacity(12 + body.len());
    riff.extend_from_slice(b"RIFF");
    let riff_size = (4 + body.len()) as u32;
    riff.extend_from_slice(&riff_size.to_le_bytes());
    riff.extend_from_slice(b"WEBP");
    riff.extend_from_slice(&body);
    Ok(riff)
}

/// Decodes a static or animated WebP into `(width, height, Vec<(rgba8, delay_ms)>)`.
pub fn decode_webp_frames(bytes: &[u8]) -> Result<DecodedAnimation, String> {
    let dec =
        WebPDecoder::new(Cursor::new(bytes)).map_err(|e| format!("WebP decode failed: {e}"))?;
    if dec.has_animation() {
        let mut frames_out = Vec::new();
        let mut dims = None;
        for res in dec.into_frames() {
            let f = res.map_err(|e| format!("WebP frame decode failed: {e}"))?;
            let (num, den) = f.delay().numer_denom_ms();
            let delay_ms = (num / den.max(1)).clamp(20, 60_000);
            let buf = f.into_buffer();
            if dims.is_none() {
                dims = Some(buf.dimensions());
            }
            frames_out.push((buf.into_raw(), delay_ms));
        }
        let (w, h) = dims.ok_or_else(|| "WebP contained no animation frames".to_string())?;
        Ok((w, h, frames_out))
    } else {
        let img = image::load_from_memory_with_format(bytes, ImageFormat::WebP)
            .map_err(|e| format!("WebP static decode failed: {e}"))?
            .into_rgba8();
        let (w, h) = img.dimensions();
        Ok((w, h, vec![(img.into_raw(), 100)]))
    }
}

fn write_le24(dst: &mut [u8], v: u32) {
    dst[0] = (v & 0xFF) as u8;
    dst[1] = ((v >> 8) & 0xFF) as u8;
    dst[2] = ((v >> 16) & 0xFF) as u8;
}

fn write_riff_chunk(out: &mut Vec<u8>, fourcc: [u8; 4], payload: &[u8]) {
    out.extend_from_slice(&fourcc);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if !payload.len().is_multiple_of(2) {
        out.push(0);
    }
}

fn extract_webp_bitstream_chunk(webp: &[u8]) -> Result<Vec<u8>, String> {
    if webp.len() < 12 || &webp[0..4] != b"RIFF" || &webp[8..12] != b"WEBP" {
        return Err("not a valid RIFF WEBP frame".to_string());
    }
    let mut pos = 12usize;
    while pos + 8 <= webp.len() {
        let fourcc = &webp[pos..pos + 4];
        let size = u32::from_le_bytes([webp[pos + 4], webp[pos + 5], webp[pos + 6], webp[pos + 7]])
            as usize;
        let end = pos + 8 + size;
        if end > webp.len() {
            break;
        }
        if fourcc == b"VP8L" || fourcc == b"VP8 " {
            let mut chunk = Vec::with_capacity(8 + size + 1);
            chunk.extend_from_slice(fourcc);
            chunk.extend_from_slice(&(size as u32).to_le_bytes());
            chunk.extend_from_slice(&webp[pos + 8..end]);
            if !size.is_multiple_of(2) {
                chunk.push(0);
            }
            return Ok(chunk);
        }
        pos = end + (size & 1);
    }
    Err("WebP frame missing VP8L/VP8 chunk".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_rgba(w: u32, h: u32, px: [u8; 4], transparent_corner: bool) -> Vec<u8> {
        let mut buf = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                if transparent_corner && x < 4 && y < 4 {
                    buf.extend_from_slice(&[0, 0, 0, 0]);
                } else {
                    buf.extend_from_slice(&px);
                }
            }
        }
        buf
    }

    #[test]
    fn animated_gif_roundtrip_preserves_frames_delays_and_transparency() {
        let f1 = solid_rgba(16, 16, [255, 0, 0, 255], true);
        let f2 = solid_rgba(16, 16, [0, 255, 0, 255], true);
        let f3 = solid_rgba(16, 16, [0, 0, 255, 255], true);
        let frames = [(&f1[..], 80), (&f2[..], 160), (&f3[..], 240)];

        let (bytes, pal) =
            encode_gif_frames(&frames, 16, 16, 64, 0, true, None, AnimationLoop::Forever).unwrap();
        assert!(!pal.is_empty() && pal.len() <= 64);

        let (w, h, decoded) = decode_gif_frames(&bytes).unwrap();
        assert_eq!((w, h), (16, 16));
        assert_eq!(decoded.len(), 3);
        assert_eq!(decoded[0].1, 80);
        assert_eq!(decoded[1].1, 160);
        assert_eq!(decoded[2].1, 240);
        // Transparent top-left pixel stays transparent; opaque center has distinct colors.
        assert_eq!(decoded[0].0[3], 0);
        let center = (8 * 16 + 8) * 4;
        assert!(decoded[0].0[center] > 200);
        assert!(decoded[1].0[center + 1] > 200);
        assert!(decoded[2].0[center + 2] > 200);
    }

    #[test]
    fn animated_webp_roundtrip_preserves_frames_and_alpha() {
        let f1 = solid_rgba(16, 16, [240, 20, 30, 255], true);
        let f2 = solid_rgba(16, 16, [20, 220, 40, 255], true);
        let f3 = solid_rgba(16, 16, [30, 50, 230, 255], true);
        let frames = [(&f1[..], 90), (&f2[..], 140), (&f3[..], 210)];

        let bytes = encode_animated_webp(
            &frames,
            16,
            16,
            true,
            ColorRgba8::WHITE,
            AnimationLoop::Forever,
        )
        .unwrap();

        let (w, h, decoded) = decode_webp_frames(&bytes).unwrap();
        assert_eq!((w, h), (16, 16));
        assert_eq!(decoded.len(), 3);
        assert_eq!(decoded[0].0, f1);
        assert_eq!(decoded[1].0, f2);
        assert_eq!(decoded[2].0, f3);
        assert_eq!(decoded[0].1, 90);
        assert_eq!(decoded[1].1, 140);
        assert_eq!(decoded[2].1, 210);
    }
}
