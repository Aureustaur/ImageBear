//! Custom pure-Rust binary Adobe Photoshop `.psd` reader & writer
//! supporting 27 blend modes, nested groups (`lsct`), PackBits RLE, Unicode names (`luni`),
//! layer masks (channel `-2`), and merged composite preview.

use std::path::Path;

use super::write_file_atomic;
use crate::blend::BlendMode;
use crate::color::{BitDepth, ColorRgba8};
use crate::document::CanvasDoc;
use crate::icc::IccProfile;
use crate::layer::{Layer, LayerId, LayerKind};
use crate::tile::{MaskTileGrid, PixelRect, TileGrid};

fn blend_to_psd_key(mode: BlendMode) -> [u8; 4] {
    match mode {
        BlendMode::Normal => *b"norm",
        BlendMode::Dissolve => *b"diss",
        BlendMode::Darken => *b"dark",
        BlendMode::Multiply => *b"mul ",
        BlendMode::ColorBurn => *b"idiv",
        BlendMode::LinearBurn => *b"lbrn",
        BlendMode::DarkerColor => *b"dkCl",
        BlendMode::Lighten => *b"lite",
        BlendMode::Screen => *b"scrn",
        BlendMode::ColorDodge => *b"div ",
        BlendMode::LinearDodge => *b"lddg",
        BlendMode::LighterColor => *b"lgCl",
        BlendMode::Overlay => *b"over",
        BlendMode::SoftLight => *b"sLit",
        BlendMode::HardLight => *b"hLit",
        BlendMode::VividLight => *b"vLit",
        BlendMode::LinearLight => *b"lLit",
        BlendMode::PinLight => *b"pLit",
        BlendMode::HardMix => *b"hMix",
        BlendMode::Difference => *b"diff",
        BlendMode::Exclusion => *b"smud",
        BlendMode::Subtract => *b"fsub",
        BlendMode::Divide => *b"fdiv",
        BlendMode::Hue => *b"hue ",
        BlendMode::Saturation => *b"sat ",
        BlendMode::Color => *b"colr",
        BlendMode::Luminosity => *b"lum ",
    }
}

fn psd_key_to_blend(key: [u8; 4]) -> (BlendMode, bool) {
    match &key {
        b"pass" => (BlendMode::Normal, true),
        b"norm" => (BlendMode::Normal, false),
        b"diss" => (BlendMode::Dissolve, false),
        b"dark" => (BlendMode::Darken, false),
        b"mul " => (BlendMode::Multiply, false),
        b"idiv" => (BlendMode::ColorBurn, false),
        b"lbrn" => (BlendMode::LinearBurn, false),
        b"dkCl" => (BlendMode::DarkerColor, false),
        b"lite" => (BlendMode::Lighten, false),
        b"scrn" => (BlendMode::Screen, false),
        b"div " => (BlendMode::ColorDodge, false),
        b"lddg" => (BlendMode::LinearDodge, false),
        b"lgCl" => (BlendMode::LighterColor, false),
        b"over" => (BlendMode::Overlay, false),
        b"sLit" => (BlendMode::SoftLight, false),
        b"hLit" => (BlendMode::HardLight, false),
        b"vLit" => (BlendMode::VividLight, false),
        b"lLit" => (BlendMode::LinearLight, false),
        b"pLit" => (BlendMode::PinLight, false),
        b"hMix" => (BlendMode::HardMix, false),
        b"diff" => (BlendMode::Difference, false),
        b"smud" => (BlendMode::Exclusion, false),
        b"fsub" => (BlendMode::Subtract, false),
        b"fdiv" => (BlendMode::Divide, false),
        b"hue " => (BlendMode::Hue, false),
        b"sat " => (BlendMode::Saturation, false),
        b"colr" => (BlendMode::Color, false),
        b"lum " => (BlendMode::Luminosity, false),
        _ => (BlendMode::Normal, false),
    }
}

/// Encodes one scanline with Apple/Adobe PackBits RLE.
pub fn packbits_encode_row(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0;
    let n = src.len();
    while i < n {
        // Check run of identical bytes (max 128)
        let mut run = 1;
        while i + run < n && run < 128 && src[i + run] == src[i] {
            run += 1;
        }
        if run >= 3 {
            out.push((257 - run) as u8);
            out.push(src[i]);
            i += run;
        } else {
            let lit_start = i;
            let mut lit_len = 0;
            while i < n && lit_len < 128 {
                let mut next_run = 1;
                while i + next_run < n && next_run < 3 && src[i + next_run] == src[i] {
                    next_run += 1;
                }
                if next_run >= 3 && lit_len > 0 {
                    break;
                }
                i += 1;
                lit_len += 1;
            }
            out.push((lit_len - 1) as u8);
            out.extend_from_slice(&src[lit_start..lit_start + lit_len]);
        }
    }
    out
}

/// Decodes one PackBits RLE scanline of expected byte length `expected_len`.
pub fn packbits_decode_row(src: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(expected_len);
    let mut i = 0;
    while i < src.len() && out.len() < expected_len {
        let header = src[i] as i8;
        i += 1;
        if header >= 0 {
            let count = header as usize + 1;
            if i + count > src.len() {
                return Err("truncated PackBits literal run".to_string());
            }
            let take = count.min(expected_len - out.len());
            out.extend_from_slice(&src[i..i + take]);
            i += count;
        } else if header != -128 {
            let count = (1 - header as i32) as usize;
            if i >= src.len() {
                return Err("truncated PackBits repeat run".to_string());
            }
            let val = src[i];
            i += 1;
            let take = count.min(expected_len - out.len());
            out.resize(out.len() + take, val);
        }
    }
    if out.len() < expected_len {
        out.resize(expected_len, 0);
    }
    Ok(out)
}

struct FlatPsdLayer {
    name: String,
    rect: PixelRect,
    visible: bool,
    opacity: u8,
    lock_alpha: bool,
    clipping: bool,
    blend_key: [u8; 4],
    lsct: Option<(u32, [u8; 4])>, // (type: 1=open, 2=closed, 3=divider; blend key)
    rgba_channels: Option<[Vec<u8>; 4]>, // [R, G, B, A] in row-major order inside `rect`
    rgba16_channels: Option<[Vec<u16>; 4]>, // full-depth channels for 16-bit files
    mask_info: Option<(PixelRect, u8, bool, Vec<u8>)>, // (rect, default_color, enabled, bytes)
}

fn extract_grid_channels16(
    tiles: &TileGrid,
    offset_x: i32,
    offset_y: i32,
    w: u32,
    h: u32,
) -> [Vec<u16>; 4] {
    let n = w as usize * h as usize;
    let mut r = vec![0_u16; n];
    let mut g = vec![0_u16; n];
    let mut b = vec![0_u16; n];
    let mut a = vec![0_u16; n];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let px = tiles.get_pixel16(x - offset_x, y - offset_y);
            let i = y as usize * w as usize + x as usize;
            r[i] = px.r;
            g[i] = px.g;
            b[i] = px.b;
            a[i] = px.a;
        }
    }
    [r, g, b, a]
}

fn flatten_layers_for_psd(
    layers: &[Layer],
    doc_w: u32,
    doc_h: u32,
    wide: bool,
    out: &mut Vec<FlatPsdLayer>,
) {
    let doc_rect = PixelRect::new(0, 0, doc_w, doc_h);
    for layer in layers {
        let mask_info = layer.mask.as_ref().map(|m| {
            let mut bytes = vec![m.default_value; doc_w as usize * doc_h as usize];
            for y in 0..doc_h as i32 {
                for x in 0..doc_w as i32 {
                    bytes[y as usize * doc_w as usize + x as usize] = m.sample(x, y);
                }
            }
            (doc_rect, m.default_value, layer.mask_enabled, bytes)
        });

        match &layer.kind {
            LayerKind::Group(g) => {
                // Bottom-to-top PSD group order: divider (type=3), children..., opener (type=1|2).
                out.push(FlatPsdLayer {
                    name: "</Layer group>".to_string(),
                    rect: PixelRect::EMPTY,
                    visible: true,
                    opacity: 255,
                    lock_alpha: false,
                    clipping: false,
                    blend_key: *b"norm",
                    lsct: Some((3, *b"norm")),
                    rgba_channels: None,
                    rgba16_channels: None,
                    mask_info: None,
                });
                flatten_layers_for_psd(&g.children, doc_w, doc_h, wide, out);
                let inner_key = blend_to_psd_key(layer.blend_mode);
                let header_key = if g.pass_through { *b"pass" } else { inner_key };
                let lsct_type = if g.expanded { 1 } else { 2 };
                out.push(FlatPsdLayer {
                    name: layer.name.clone(),
                    rect: PixelRect::EMPTY,
                    visible: layer.visible,
                    opacity: (layer.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                    lock_alpha: false,
                    clipping: layer.clipping_mask,
                    blend_key: header_key,
                    lsct: Some((lsct_type, inner_key)),
                    rgba_channels: None,
                    rgba16_channels: None,
                    mask_info,
                });
            }
            LayerKind::Raster(r) => {
                let channels =
                    extract_grid_channels(&r.tiles, r.offset_x, r.offset_y, doc_w, doc_h);
                let wide_channels = wide.then(|| {
                    extract_grid_channels16(&r.tiles, r.offset_x, r.offset_y, doc_w, doc_h)
                });
                out.push(FlatPsdLayer {
                    name: layer.name.clone(),
                    rect: doc_rect,
                    visible: layer.visible,
                    opacity: (layer.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                    lock_alpha: layer.lock_alpha,
                    clipping: layer.clipping_mask,
                    blend_key: blend_to_psd_key(layer.blend_mode),
                    lsct: None,
                    rgba_channels: Some(channels),
                    rgba16_channels: wide_channels,
                    mask_info,
                });
            }
            LayerKind::Vector(v) => {
                let channels = extract_grid_channels(&v.cached_tiles, 0, 0, doc_w, doc_h);
                let wide_channels =
                    wide.then(|| extract_grid_channels16(&v.cached_tiles, 0, 0, doc_w, doc_h));
                out.push(FlatPsdLayer {
                    name: layer.name.clone(),
                    rect: doc_rect,
                    visible: layer.visible,
                    opacity: (layer.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                    lock_alpha: false,
                    clipping: layer.clipping_mask,
                    blend_key: blend_to_psd_key(layer.blend_mode),
                    lsct: None,
                    rgba_channels: Some(channels),
                    rgba16_channels: wide_channels,
                    mask_info,
                });
            }
            LayerKind::Text(t) => {
                let channels = extract_grid_channels(&t.cached_tiles, 0, 0, doc_w, doc_h);
                let wide_channels =
                    wide.then(|| extract_grid_channels16(&t.cached_tiles, 0, 0, doc_w, doc_h));
                out.push(FlatPsdLayer {
                    name: layer.name.clone(),
                    rect: doc_rect,
                    visible: layer.visible,
                    opacity: (layer.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                    lock_alpha: false,
                    clipping: layer.clipping_mask,
                    blend_key: blend_to_psd_key(layer.blend_mode),
                    lsct: None,
                    rgba_channels: Some(channels),
                    rgba16_channels: wide_channels,
                    mask_info,
                });
            }
            LayerKind::SmartObject(s) => {
                let channels = extract_grid_channels(&s.cached_tiles, 0, 0, doc_w, doc_h);
                let wide_channels =
                    wide.then(|| extract_grid_channels16(&s.cached_tiles, 0, 0, doc_w, doc_h));
                out.push(FlatPsdLayer {
                    name: layer.name.clone(),
                    rect: doc_rect,
                    visible: layer.visible,
                    opacity: (layer.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                    lock_alpha: false,
                    clipping: layer.clipping_mask,
                    blend_key: blend_to_psd_key(layer.blend_mode),
                    lsct: None,
                    rgba_channels: Some(channels),
                    rgba16_channels: wide_channels,
                    mask_info,
                });
            }
            // PSD has no representation for ImageBear's live effect ops. Keep the layer slot and
            // its mask so structure survives, but leave it empty; save as `.rpsd` to keep the
            // adjustment/filter parameters (and the flattened pixels composed above them).
            LayerKind::Adjustment(_) | LayerKind::Filter(_) => {
                let n = doc_w as usize * doc_h as usize;
                out.push(FlatPsdLayer {
                    name: layer.name.clone(),
                    rect: doc_rect,
                    visible: layer.visible,
                    opacity: (layer.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                    lock_alpha: false,
                    clipping: layer.clipping_mask,
                    blend_key: blend_to_psd_key(layer.blend_mode),
                    lsct: None,
                    rgba_channels: Some([
                        vec![0_u8; n],
                        vec![0_u8; n],
                        vec![0_u8; n],
                        vec![0_u8; n],
                    ]),
                    rgba16_channels: wide.then(|| {
                        [
                            vec![0_u16; n],
                            vec![0_u16; n],
                            vec![0_u16; n],
                            vec![0_u16; n],
                        ]
                    }),
                    mask_info,
                });
            }
        }
    }
}

fn extract_grid_channels(
    tiles: &TileGrid,
    offset_x: i32,
    offset_y: i32,
    w: u32,
    h: u32,
) -> [Vec<u8>; 4] {
    let n = w as usize * h as usize;
    let mut r = vec![0_u8; n];
    let mut g = vec![0_u8; n];
    let mut b = vec![0_u8; n];
    let mut a = vec![0_u8; n];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let px = tiles.get_pixel(x - offset_x, y - offset_y);
            let i = y as usize * w as usize + x as usize;
            r[i] = px.r;
            g[i] = px.g;
            b[i] = px.b;
            a[i] = px.a;
        }
    }
    [r, g, b, a]
}

fn encode_channel_packbits16(raw: &[u16], w: u32, h: u32) -> Vec<u8> {
    if w == 0 || h == 0 || raw.is_empty() {
        return vec![0, 0];
    }
    let mut out = Vec::with_capacity(2 + h as usize * 2 + raw.len());
    out.extend_from_slice(&1_u16.to_be_bytes()); // compression = 1 (PackBits)
    let mut counts = Vec::with_capacity(h as usize);
    let mut rows_encoded = Vec::with_capacity(raw.len() * 2);
    for row in 0..h as usize {
        let start = row * w as usize;
        let row_bytes: Vec<u8> = raw[start..start + w as usize]
            .iter()
            .flat_map(|v| v.to_be_bytes())
            .collect();
        let enc = packbits_encode_row(&row_bytes);
        counts.push(enc.len() as u16);
        rows_encoded.extend_from_slice(&enc);
    }
    for c in counts {
        out.extend_from_slice(&c.to_be_bytes());
    }
    out.extend_from_slice(&rows_encoded);
    out
}

fn encode_channel_packbits(raw: &[u8], w: u32, h: u32) -> Vec<u8> {
    if w == 0 || h == 0 || raw.is_empty() {
        return vec![0, 0]; // compression = 0 (Raw, 0 bytes)
    }
    let mut out = Vec::with_capacity(2 + h as usize * 2 + raw.len() / 2);
    out.extend_from_slice(&1_u16.to_be_bytes()); // compression = 1 (PackBits)
    let mut counts = Vec::with_capacity(h as usize);
    let mut rows_encoded = Vec::with_capacity(raw.len());
    for row in 0..h as usize {
        let start = row * w as usize;
        let enc = packbits_encode_row(&raw[start..start + w as usize]);
        counts.push(enc.len() as u16);
        rows_encoded.extend_from_slice(&enc);
    }
    for c in counts {
        out.extend_from_slice(&c.to_be_bytes());
    }
    out.extend_from_slice(&rows_encoded);
    out
}

/// Serializes `doc` as a valid PackBits-RLE layered Adobe Photoshop `.psd` file.
pub fn write_psd_bytes(doc: &CanvasDoc) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();

    // 1. File Header (26 bytes)
    out.extend_from_slice(b"8BPS");
    out.extend_from_slice(&1_u16.to_be_bytes()); // version 1
    out.extend_from_slice(&[0_u8; 6]);
    out.extend_from_slice(&4_u16.to_be_bytes()); // RGBA channels
    out.extend_from_slice(&doc.height.to_be_bytes());
    out.extend_from_slice(&doc.width.to_be_bytes());
    out.extend_from_slice(&doc.bit_depth.bits().to_be_bytes());
    out.extend_from_slice(&3_u16.to_be_bytes()); // RGB mode

    // 2. Color Mode Data Section
    out.extend_from_slice(&0_u32.to_be_bytes());

    // 3. Image Resources Section (0x03ED ResolutionInfo)
    let mut resources = Vec::new();
    resources.extend_from_slice(b"8BIM");
    resources.extend_from_slice(&0x03ED_u16.to_be_bytes());
    resources.extend_from_slice(&0_u16.to_be_bytes()); // Pascal empty name (2 bytes)
    resources.extend_from_slice(&16_u32.to_be_bytes());
    let dpi_fixed = (doc.dpi.max(1.0) * 65536.0).round() as u32;
    resources.extend_from_slice(&dpi_fixed.to_be_bytes());
    resources.extend_from_slice(&1_u16.to_be_bytes()); // px/in
    resources.extend_from_slice(&1_u16.to_be_bytes()); // inches
    resources.extend_from_slice(&dpi_fixed.to_be_bytes());
    resources.extend_from_slice(&1_u16.to_be_bytes());
    resources.extend_from_slice(&1_u16.to_be_bytes());
    if let Some(profile) = doc.icc_profile() {
        let data = profile.raw();
        resources.extend_from_slice(b"8BIM");
        resources.extend_from_slice(&0x040F_u16.to_be_bytes());
        resources.extend_from_slice(&0_u16.to_be_bytes());
        resources.extend_from_slice(&(data.len() as u32).to_be_bytes());
        resources.extend_from_slice(data);
        if !data.len().is_multiple_of(2) {
            resources.push(0);
        }
    }
    out.extend_from_slice(&(resources.len() as u32).to_be_bytes());
    out.extend_from_slice(&resources);

    // 4. Layer & Mask Info Section
    let mut flat_layers = Vec::new();
    let wide = doc.bit_depth == BitDepth::Sixteen;
    flatten_layers_for_psd(&doc.layers, doc.width, doc.height, wide, &mut flat_layers);

    let mut layer_info = Vec::new();
    layer_info.extend_from_slice(&(flat_layers.len() as i16).to_be_bytes());

    let mut encoded_channels_per_layer: Vec<Vec<Vec<u8>>> = Vec::with_capacity(flat_layers.len());
    for fl in &flat_layers {
        let mut ch_blobs: Vec<(i16, Vec<u8>)> = Vec::new();
        if let Some([r, g, b, a]) = &fl.rgba16_channels {
            ch_blobs.push((-1, encode_channel_packbits16(a, fl.rect.w, fl.rect.h)));
            ch_blobs.push((0, encode_channel_packbits16(r, fl.rect.w, fl.rect.h)));
            ch_blobs.push((1, encode_channel_packbits16(g, fl.rect.w, fl.rect.h)));
            ch_blobs.push((2, encode_channel_packbits16(b, fl.rect.w, fl.rect.h)));
        } else if let Some([r, g, b, a]) = &fl.rgba_channels {
            ch_blobs.push((-1, encode_channel_packbits(a, fl.rect.w, fl.rect.h)));
            ch_blobs.push((0, encode_channel_packbits(r, fl.rect.w, fl.rect.h)));
            ch_blobs.push((1, encode_channel_packbits(g, fl.rect.w, fl.rect.h)));
            ch_blobs.push((2, encode_channel_packbits(b, fl.rect.w, fl.rect.h)));
        } else {
            for cid in [-1_i16, 0, 1, 2] {
                ch_blobs.push((cid, vec![0, 0]));
            }
        }
        if let Some((mrect, _, _, mbytes)) = &fl.mask_info {
            if wide {
                // Layer masks follow the document depth in Photoshop files.
                let wide_mask: Vec<u16> = mbytes.iter().map(|&v| v as u16 * 257).collect();
                ch_blobs.push((-2, encode_channel_packbits16(&wide_mask, mrect.w, mrect.h)));
            } else {
                ch_blobs.push((-2, encode_channel_packbits(mbytes, mrect.w, mrect.h)));
            }
        }

        // Layer bounds
        layer_info.extend_from_slice(&fl.rect.y.to_be_bytes());
        layer_info.extend_from_slice(&fl.rect.x.to_be_bytes());
        layer_info.extend_from_slice(&fl.rect.bottom().to_be_bytes());
        layer_info.extend_from_slice(&fl.rect.right().to_be_bytes());
        layer_info.extend_from_slice(&(ch_blobs.len() as u16).to_be_bytes());

        let mut blobs_only = Vec::with_capacity(ch_blobs.len());
        for (cid, blob) in ch_blobs {
            layer_info.extend_from_slice(&cid.to_be_bytes());
            layer_info.extend_from_slice(&(blob.len() as u32).to_be_bytes());
            blobs_only.push(blob);
        }
        encoded_channels_per_layer.push(blobs_only);

        layer_info.extend_from_slice(b"8BIM");
        layer_info.extend_from_slice(&fl.blend_key);
        layer_info.push(fl.opacity);
        layer_info.push(u8::from(fl.clipping)); // clipping: 0=base, 1=clipped
        let mut flags = 0_u8;
        if fl.lock_alpha {
            flags |= 0x01;
        }
        if !fl.visible {
            flags |= 0x02;
        }
        layer_info.push(flags);
        layer_info.push(0); // filler

        let mut extra = Vec::new();
        // Mask adjustment data
        if let Some((mrect, def_val, enabled, _)) = &fl.mask_info {
            extra.extend_from_slice(&20_u32.to_be_bytes());
            extra.extend_from_slice(&mrect.y.to_be_bytes());
            extra.extend_from_slice(&mrect.x.to_be_bytes());
            extra.extend_from_slice(&mrect.bottom().to_be_bytes());
            extra.extend_from_slice(&mrect.right().to_be_bytes());
            extra.push(*def_val);
            extra.push(if *enabled { 0 } else { 0x02 });
            extra.extend_from_slice(&0_u16.to_be_bytes());
        } else {
            extra.extend_from_slice(&0_u32.to_be_bytes());
        }
        // Blending ranges (0 bytes)
        extra.extend_from_slice(&0_u32.to_be_bytes());

        // Pascal name padded to 4 bytes
        let ascii: Vec<u8> = fl
            .name
            .bytes()
            .map(|b| if b.is_ascii() { b } else { b'?' })
            .take(255)
            .collect();
        extra.push(ascii.len() as u8);
        extra.extend_from_slice(&ascii);
        let pascal_total = 1 + ascii.len();
        let pad = (4 - (pascal_total % 4)) % 4;
        extra.resize(extra.len() + pad, 0);

        // `luni` Unicode layer name
        let utf16: Vec<u16> = fl.name.encode_utf16().collect();
        let mut luni = Vec::with_capacity(4 + utf16.len() * 2 + 2);
        luni.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
        for u in utf16 {
            luni.extend_from_slice(&u.to_be_bytes());
        }
        while luni.len() % 4 != 0 {
            luni.push(0);
        }
        extra.extend_from_slice(b"8BIMluni");
        extra.extend_from_slice(&(luni.len() as u32).to_be_bytes());
        extra.extend_from_slice(&luni);

        // `lsct` section divider for groups
        if let Some((ty, bkey)) = fl.lsct {
            extra.extend_from_slice(b"8BIMlsct");
            extra.extend_from_slice(&12_u32.to_be_bytes());
            extra.extend_from_slice(&ty.to_be_bytes());
            extra.extend_from_slice(b"8BIM");
            extra.extend_from_slice(&bkey);
        }

        layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        layer_info.extend_from_slice(&extra);
    }

    for blobs in encoded_channels_per_layer {
        for blob in blobs {
            layer_info.extend_from_slice(&blob);
        }
    }
    if layer_info.len() % 2 != 0 {
        layer_info.push(0);
    }

    let mut layer_mask_section = Vec::new();
    if wide {
        // Photoshop keeps high-bit-depth layer records in an Lr16 tagged block and leaves the
        // ordinary layer-info section empty. Reading either placement is supported, but writing
        // the Photoshop layout keeps files editable in Photoshop itself.
        layer_mask_section.extend_from_slice(&0_u32.to_be_bytes()); // empty layer info
        layer_mask_section.extend_from_slice(&0_u32.to_be_bytes()); // global layer mask info
        layer_mask_section.extend_from_slice(b"8BIM");
        layer_mask_section.extend_from_slice(b"Lr16");
        layer_mask_section.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
        layer_mask_section.extend_from_slice(&layer_info);
        while layer_mask_section.len() % 4 != 0 {
            layer_mask_section.push(0);
        }
    } else {
        layer_mask_section.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
        layer_mask_section.extend_from_slice(&layer_info);
        layer_mask_section.extend_from_slice(&0_u32.to_be_bytes()); // global layer mask info
    }

    out.extend_from_slice(&(layer_mask_section.len() as u32).to_be_bytes());
    out.extend_from_slice(&layer_mask_section);

    // 5. Merged Composite Image Data (PackBits RLE planar RGBA)
    let flat_rgba = doc.export_flattened_rgba8();
    let n_pix = doc.width as usize * doc.height as usize;
    let mut comp_channels = [
        vec![0_u16; n_pix],
        vec![0_u16; n_pix],
        vec![0_u16; n_pix],
        vec![0_u16; n_pix],
    ];
    for (i, px) in flat_rgba.as_chunks::<4>().0.iter().enumerate() {
        comp_channels[0][i] = px[0] as u16 * 257;
        comp_channels[1][i] = px[1] as u16 * 257;
        comp_channels[2][i] = px[2] as u16 * 257;
        comp_channels[3][i] = px[3] as u16 * 257;
    }

    out.extend_from_slice(&1_u16.to_be_bytes()); // compression = 1 (PackBits)
    let mut all_counts = Vec::with_capacity(4 * doc.height as usize);
    let mut all_rows = Vec::new();
    for ch in &comp_channels {
        for row in 0..doc.height as usize {
            let start = row * doc.width as usize;
            let row16 = &ch[start..start + doc.width as usize];
            let row_bytes: Vec<u8> = if wide {
                row16.iter().flat_map(|v| v.to_be_bytes()).collect()
            } else {
                row16.iter().map(|&v| (v / 257) as u8).collect()
            };
            let enc = packbits_encode_row(&row_bytes);
            all_counts.push(enc.len() as u16);
            all_rows.extend_from_slice(&enc);
        }
    }
    for c in all_counts {
        out.extend_from_slice(&c.to_be_bytes());
    }
    out.extend_from_slice(&all_rows);

    Ok(out)
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        if self.pos + len > self.data.len() {
            return Err("unexpected end of PSD data".to_string());
        }
        let s = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(s)
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn read_i16(&mut self) -> Result<i16, String> {
        let b = self.read_bytes(2)?;
        Ok(i16::from_be_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Result<i32, String> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn skip(&mut self, len: usize) -> Result<(), String> {
        if self.pos + len > self.data.len() {
            return Err("unexpected EOF while skipping PSD section".to_string());
        }
        self.pos += len;
        Ok(())
    }
}

fn find_lr16_block(cur: &Cursor<'_>, start: usize, end: usize) -> Option<(usize, usize)> {
    let read_u32_at = |offset: usize| {
        let bytes = cur.data.get(offset..offset.checked_add(4)?)?;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
    };
    // Skip the global layer mask info length and body.
    let mut pos = start.checked_add(4 + read_u32_at(start)?)?;
    while pos.checked_add(12)? <= end {
        let signature = cur.data.get(pos..pos + 4)?;
        if signature != b"8BIM" && signature != b"8B64" {
            return None;
        }
        let key = cur.data.get(pos + 4..pos + 8)?;
        let length = read_u32_at(pos + 8)?;
        let body_start = pos + 12;
        let body_end = body_start.checked_add(length)?;
        if body_end > end {
            return None;
        }
        if key == b"Lr16" {
            return Some((body_start, body_end));
        }
        // Additional layer-info blocks are padded to a four-byte boundary.
        pos = body_end;
        while !pos.is_multiple_of(4) {
            pos = pos.checked_add(1)?;
        }
    }
    None
}

fn decode_channel_data16(cur: &mut Cursor<'_>, w: u32, h: u32) -> Result<Vec<u16>, String> {
    let compression = cur.read_u16()?;
    let n_pix = w as usize * h as usize;
    if w == 0 || h == 0 {
        return Ok(Vec::new());
    }
    let parse = |bytes: &[u8]| -> Vec<u16> {
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_be_bytes(*b))
            .collect()
    };
    match compression {
        0 => {
            let raw = cur.read_bytes(n_pix * 2)?;
            Ok(parse(raw))
        }
        1 => {
            let mut counts = Vec::with_capacity(h as usize);
            for _ in 0..h {
                counts.push(cur.read_u16()? as usize);
            }
            let mut out = Vec::with_capacity(n_pix);
            for cnt in counts {
                let row_src = cur.read_bytes(cnt)?;
                let decoded = packbits_decode_row(row_src, w as usize * 2)?;
                out.extend(parse(&decoded));
            }
            Ok(out)
        }
        other => Err(format!("unsupported PSD channel compression {other}")),
    }
}

fn decode_channel_data(cur: &mut Cursor<'_>, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let compression = cur.read_u16()?;
    let n_pix = w as usize * h as usize;
    if w == 0 || h == 0 {
        return Ok(Vec::new());
    }
    match compression {
        0 => {
            let raw = cur.read_bytes(n_pix)?;
            Ok(raw.to_vec())
        }
        1 => {
            let mut counts = Vec::with_capacity(h as usize);
            for _ in 0..h {
                counts.push(cur.read_u16()? as usize);
            }
            let mut out = Vec::with_capacity(n_pix);
            for cnt in counts {
                let row_src = cur.read_bytes(cnt)?;
                let decoded = packbits_decode_row(row_src, w as usize)?;
                out.extend_from_slice(&decoded);
            }
            Ok(out)
        }
        other => Err(format!("unsupported PSD channel compression {other}")),
    }
}

struct ParsedLayerRecord {
    rect: PixelRect,
    channels: Vec<(i16, u32)>,
    blend_key: [u8; 4],
    opacity: f32,
    visible: bool,
    lock_alpha: bool,
    clipping: bool,
    mask_rect: Option<(PixelRect, u8, bool)>,
    name: String,
    lsct: Option<(u32, Option<[u8; 4]>)>,
}

/// Parses a binary `.psd` file into a layered `CanvasDoc`.
pub fn read_psd_bytes(data: &[u8], doc_name: impl Into<String>) -> Result<CanvasDoc, String> {
    let mut cur = Cursor::new(data);
    if cur.read_bytes(4)? != b"8BPS" {
        return Err("invalid PSD signature (expected 8BPS)".to_string());
    }
    let version = cur.read_u16()?;
    if version != 1 {
        return Err(format!(
            "unsupported PSD version {version} (PSB v2 not supported)"
        ));
    }
    cur.skip(6)?;
    let num_channels = cur.read_u16()?;
    let height = cur.read_u32()?.max(1);
    let width = cur.read_u32()?.max(1);
    let depth = cur.read_u16()?;
    let color_mode = cur.read_u16()?;
    let bit_depth = BitDepth::from_bits(depth).ok_or_else(|| {
        format!("unsupported PSD depth={depth} (only 8-bit and 16-bit RGB supported)")
    })?;
    if color_mode != 3 {
        return Err(format!(
            "unsupported PSD color_mode={color_mode} (only RGB supported)"
        ));
    }

    // Color mode data
    let color_mode_len = cur.read_u32()? as usize;
    cur.skip(color_mode_len)?;

    // Image resources (DPI 0x03ED, embedded ICC profile 0x040F)
    let mut dpi = 72.0_f32;
    let mut icc_profile = None;
    let res_len = cur.read_u32()? as usize;
    let res_end = cur.pos + res_len;
    while cur.pos + 12 <= res_end {
        let sig = cur.read_bytes(4)?;
        if sig != b"8BIM" {
            break;
        }
        let res_id = cur.read_u16()?;
        let pname_len = cur.read_u8()? as usize;
        cur.skip(pname_len)?;
        if !(1 + pname_len).is_multiple_of(2) {
            cur.skip(1)?;
        }
        let dlen = cur.read_u32()? as usize;
        if res_id == 0x03ED && dlen >= 4 {
            let hres_fixed = cur.read_u32()?;
            dpi = (hres_fixed as f32 / 65536.0).clamp(1.0, 2400.0);
            cur.skip(dlen - 4)?;
        } else if res_id == 0x040F {
            let profile_data = cur.read_bytes(dlen)?;
            icc_profile = IccProfile::from_bytes(profile_data).ok();
        } else {
            cur.skip(dlen)?;
        }
        if !dlen.is_multiple_of(2) && cur.pos < res_end {
            cur.skip(1)?;
        }
    }
    cur.pos = res_end;

    // Layer and mask info
    let lm_len = cur.read_u32()? as usize;
    let lm_end = cur.pos + lm_len;
    let mut layers_out = Vec::new();
    let mut next_id = 1_u64;

    if lm_len >= 4 {
        let layer_info_len = cur.read_u32()? as usize;
        let ordinary_end = cur
            .pos
            .checked_add(layer_info_len)
            .ok_or("layer info overflow")?;
        if ordinary_end > lm_end {
            return Err("PSD layer info exceeds its section".to_string());
        }
        // Photoshop-written 16-bit files leave the ordinary layer info empty (or with a zero
        // count) and put the real records in an `Lr16` tagged block after the global mask info.
        let (body_start, body_end) =
            find_lr16_block(&cur, ordinary_end, lm_end).unwrap_or((cur.pos, ordinary_end));
        if body_end >= body_start + 2 {
            cur.pos = body_start;
            let layer_info_end = body_end;
            let raw_count = cur.read_i16()?;
            let count = raw_count.unsigned_abs() as usize;

            let mut records = Vec::with_capacity(count);
            for _ in 0..count {
                let top = cur.read_i32()?;
                let left = cur.read_i32()?;
                let bottom = cur.read_i32()?;
                let right = cur.read_i32()?;
                let rect = PixelRect::new(
                    left,
                    top,
                    (right - left).max(0) as u32,
                    (bottom - top).max(0) as u32,
                );
                let ch_count = cur.read_u16()? as usize;
                let mut channels = Vec::with_capacity(ch_count);
                for _ in 0..ch_count {
                    let cid = cur.read_i16()?;
                    let clen = cur.read_u32()?;
                    channels.push((cid, clen));
                }
                let _sig = cur.read_bytes(4)?;
                let b_slice = cur.read_bytes(4)?;
                let blend_key = [b_slice[0], b_slice[1], b_slice[2], b_slice[3]];
                let opacity = cur.read_u8()? as f32 / 255.0;
                let clipping = cur.read_u8()? != 0;
                let flags = cur.read_u8()?;
                let lock_alpha = (flags & 0x01) != 0;
                let visible = (flags & 0x02) == 0;
                let _filler = cur.read_u8()?;

                let extra_len = cur.read_u32()? as usize;
                let extra_end = cur.pos + extra_len;

                // Layer mask data
                let mask_len = cur.read_u32()? as usize;
                let mut mask_rect = None;
                if mask_len >= 20 {
                    let mt = cur.read_i32()?;
                    let ml = cur.read_i32()?;
                    let mb = cur.read_i32()?;
                    let mr = cur.read_i32()?;
                    let def_col = cur.read_u8()?;
                    let mflags = cur.read_u8()?;
                    cur.skip(mask_len - 18)?;
                    mask_rect = Some((
                        PixelRect::new(ml, mt, (mr - ml).max(0) as u32, (mb - mt).max(0) as u32),
                        def_col,
                        (mflags & 0x02) == 0,
                    ));
                } else {
                    cur.skip(mask_len)?;
                }

                // Blending ranges
                let br_len = cur.read_u32()? as usize;
                cur.skip(br_len)?;

                // Pascal name
                let pname_len = cur.read_u8()? as usize;
                let pname_bytes = cur.read_bytes(pname_len)?;
                let mut name = String::from_utf8_lossy(pname_bytes).into_owned();
                let pad = (4 - ((1 + pname_len) % 4)) % 4;
                cur.skip(pad)?;

                // Additional layer info
                let mut lsct = None;
                while cur.pos + 12 <= extra_end {
                    let tag_sig = cur.read_bytes(4)?;
                    if tag_sig != b"8BIM" && tag_sig != b"8B64" {
                        break;
                    }
                    let key = cur.read_bytes(4)?;
                    let klen = cur.read_u32()? as usize;
                    let kstart = cur.pos;
                    if key == b"luni" && klen >= 4 {
                        let ucount = cur.read_u32()? as usize;
                        let mut units = Vec::with_capacity(ucount.min((klen - 4) / 2));
                        for _ in 0..units.capacity() {
                            units.push(cur.read_u16()?);
                        }
                        if let Ok(s) = String::from_utf16(&units)
                            && !s.is_empty()
                        {
                            name = s;
                        }
                    } else if (key == b"lsct" || key == b"lsdk") && klen >= 4 {
                        let ty = cur.read_u32()?;
                        let mut inner_key = None;
                        if klen >= 12 {
                            let bsig = cur.read_bytes(4)?;
                            if bsig == b"8BIM" {
                                let kb = cur.read_bytes(4)?;
                                inner_key = Some([kb[0], kb[1], kb[2], kb[3]]);
                            }
                        }
                        lsct = Some((ty, inner_key));
                    }
                    cur.pos = (kstart + klen).min(extra_end);
                }
                cur.pos = extra_end;

                records.push(ParsedLayerRecord {
                    rect,
                    channels,
                    blend_key,
                    opacity,
                    visible,
                    lock_alpha,
                    clipping,
                    mask_rect,
                    name,
                    lsct,
                });
            }

            // Read channel pixel payloads & reconstruct layer tree
            let mut group_stack: Vec<Vec<Layer>> = Vec::new();
            for rec in records {
                let mut ch_r: Option<Vec<u8>> = None;
                let mut ch_g: Option<Vec<u8>> = None;
                let mut ch_b: Option<Vec<u8>> = None;
                let mut ch_a: Option<Vec<u8>> = None;
                let mut ch_m: Option<Vec<u8>> = None;
                let mut ch_r16: Option<Vec<u16>> = None;
                let mut ch_g16: Option<Vec<u16>> = None;
                let mut ch_b16: Option<Vec<u16>> = None;
                let mut ch_a16: Option<Vec<u16>> = None;

                for (cid, clen) in rec.channels {
                    let next_pos = cur.pos + clen as usize;
                    let (cw, ch) = if cid == -2 {
                        rec.mask_rect.map_or((0, 0), |(mr, _, _)| (mr.w, mr.h))
                    } else {
                        (rec.rect.w, rec.rect.h)
                    };
                    if clen >= 2 {
                        if bit_depth == BitDepth::Sixteen && cid != -2 {
                            let decoded = decode_channel_data16(&mut cur, cw, ch)?;
                            match cid {
                                -1 => ch_a16 = Some(decoded),
                                0 => ch_r16 = Some(decoded),
                                1 => ch_g16 = Some(decoded),
                                2 => ch_b16 = Some(decoded),
                                _ => {}
                            }
                        } else if bit_depth == BitDepth::Sixteen && cid == -2 {
                            let decoded = decode_channel_data16(&mut cur, cw, ch)?;
                            ch_m = Some(
                                decoded
                                    .iter()
                                    .map(|&v| ((v as u32 * 255 + 32767) / 65535) as u8)
                                    .collect(),
                            );
                        } else {
                            let decoded = decode_channel_data(&mut cur, cw, ch)?;
                            match cid {
                                -1 => ch_a = Some(decoded),
                                0 => ch_r = Some(decoded),
                                1 => ch_g = Some(decoded),
                                2 => ch_b = Some(decoded),
                                -2 => ch_m = Some(decoded),
                                _ => {}
                            }
                        }
                    }
                    cur.pos = next_pos;
                }

                let mask = rec.mask_rect.map(|(mrect, def_col, enabled)| {
                    let mut grid = MaskTileGrid::new(def_col);
                    if let Some(bytes) = ch_m {
                        for row in 0..mrect.h as i32 {
                            for col in 0..mrect.w as i32 {
                                let v = bytes[row as usize * mrect.w as usize + col as usize];
                                grid.set_pixel(mrect.x + col, mrect.y + row, v);
                            }
                        }
                    }
                    (grid, enabled)
                });

                if let Some((ty, inner_key)) = rec.lsct {
                    if ty == 3 {
                        group_stack.push(Vec::new());
                        continue;
                    } else if ty == 1 || ty == 2 {
                        let children = group_stack.pop().unwrap_or_default();
                        let (bm, pass_through) = match (rec.blend_key, inner_key) {
                            ([b'p', b'a', b's', b's'], Some(ik)) => (psd_key_to_blend(ik).0, true),
                            ([b'p', b'a', b's', b's'], None) => (BlendMode::Normal, true),
                            (k, _) => psd_key_to_blend(k),
                        };
                        let id = LayerId(next_id);
                        next_id += 1;
                        let mut grp = Layer::new_group(id, rec.name);
                        grp.visible = rec.visible;
                        grp.opacity = rec.opacity;
                        grp.blend_mode = bm;
                        if let Some((mg, en)) = mask {
                            grp.mask = Some(mg);
                            grp.mask_enabled = en;
                        }
                        if let Some(g) = grp.as_group_mut() {
                            g.children = children;
                            g.expanded = ty == 1;
                            g.pass_through = pass_through;
                        }
                        if let Some(top) = group_stack.last_mut() {
                            top.push(grp);
                        } else {
                            layers_out.push(grp);
                        }
                        continue;
                    }
                }

                let id = LayerId(next_id);
                next_id += 1;
                let mut tiles = TileGrid::new_with_depth(bit_depth);
                if !rec.rect.is_empty()
                    && let (Some(r), Some(g), Some(b)) = (ch_r16, ch_g16, ch_b16)
                {
                    let n = rec.rect.w as usize * rec.rect.h as usize;
                    for row in 0..rec.rect.h as i32 {
                        for col in 0..rec.rect.w as i32 {
                            let idx = row as usize * rec.rect.w as usize + col as usize;
                            if idx >= n {
                                break;
                            }
                            let alpha = ch_a16.as_ref().map_or(u16::MAX, |a| a[idx]);
                            if alpha > 0 {
                                tiles.set_pixel16(
                                    rec.rect.x + col,
                                    rec.rect.y + row,
                                    crate::color::ColorRgba16::from_rgba(
                                        r[idx], g[idx], b[idx], alpha,
                                    ),
                                );
                            }
                        }
                    }
                } else if !rec.rect.is_empty()
                    && let (Some(r), Some(g), Some(b)) = (ch_r, ch_g, ch_b)
                {
                    let n = rec.rect.w as usize * rec.rect.h as usize;
                    for row in 0..rec.rect.h as i32 {
                        for col in 0..rec.rect.w as i32 {
                            let idx = row as usize * rec.rect.w as usize + col as usize;
                            if idx >= n {
                                break;
                            }
                            let alpha = ch_a.as_ref().map_or(255, |a| a[idx]);
                            if alpha > 0 {
                                tiles.set_pixel(
                                    rec.rect.x + col,
                                    rec.rect.y + row,
                                    ColorRgba8::from_rgba(r[idx], g[idx], b[idx], alpha),
                                );
                            }
                        }
                    }
                }

                let mut layer = Layer::new_raster(id, rec.name);
                layer.visible = rec.visible;
                layer.opacity = rec.opacity;
                layer.lock_alpha = rec.lock_alpha;
                layer.clipping_mask = rec.clipping;
                layer.blend_mode = psd_key_to_blend(rec.blend_key).0;
                if let Some((mg, en)) = mask {
                    layer.mask = Some(mg);
                    layer.mask_enabled = en;
                }
                if let Some(r) = layer.as_raster_mut() {
                    r.tiles = tiles;
                }
                if let Some(top) = group_stack.last_mut() {
                    top.push(layer);
                } else {
                    layers_out.push(layer);
                }
            }

            while let Some(dangling) = group_stack.pop() {
                layers_out.extend(dangling);
            }
            cur.pos = layer_info_end;
        }
    }
    cur.pos = lm_end;

    // Fallback: if PSD had no layers (flat PSD), read merged composite image data.
    if layers_out.is_empty() && cur.remaining() >= 2 {
        let comp = cur.read_u16()?;
        let n_pix = width as usize * height as usize;
        if bit_depth == BitDepth::Sixteen {
            let mut ch_data: Vec<Vec<u16>> = Vec::with_capacity(num_channels as usize);
            match comp {
                0 => {
                    for _ in 0..num_channels {
                        let raw = cur.read_bytes(n_pix * 2)?;
                        ch_data.push(
                            raw.as_chunks::<2>()
                                .0
                                .iter()
                                .map(|b| u16::from_be_bytes(*b))
                                .collect(),
                        );
                    }
                }
                1 => {
                    let mut counts = Vec::with_capacity(num_channels as usize * height as usize);
                    for _ in 0..(num_channels as usize * height as usize) {
                        counts.push(cur.read_u16()? as usize);
                    }
                    for c in 0..num_channels as usize {
                        let mut buf = Vec::with_capacity(n_pix);
                        for r in 0..height as usize {
                            let cnt = counts[c * height as usize + r];
                            let row_bytes = cur.read_bytes(cnt)?;
                            let decoded = packbits_decode_row(row_bytes, width as usize * 2)?;
                            buf.extend(
                                decoded
                                    .as_chunks::<2>()
                                    .0
                                    .iter()
                                    .map(|b| u16::from_be_bytes(*b)),
                            );
                        }
                        ch_data.push(buf);
                    }
                }
                other => return Err(format!("unsupported PSD composite compression {other}")),
            }
            if ch_data.len() >= 3 {
                let mut doc = CanvasDoc::new_blank(doc_name, width, height, None);
                doc.dpi = dpi;
                doc.set_icc_profile(icc_profile);
                doc.set_bit_depth(BitDepth::Sixteen);
                if let Some(raster) = doc.layers.first_mut().and_then(|l| l.as_raster_mut()) {
                    for i in 0..n_pix {
                        let alpha = ch_data.get(3).map_or(u16::MAX, |a| a[i]);
                        raster.tiles.set_pixel16(
                            (i % width as usize) as i32,
                            (i / width as usize) as i32,
                            crate::color::ColorRgba16::from_rgba(
                                ch_data[0][i],
                                ch_data[1][i],
                                ch_data[2][i],
                                alpha,
                            ),
                        );
                    }
                }
                return Ok(doc);
            }
        }
        let mut ch_data = Vec::with_capacity(num_channels as usize);
        match comp {
            0 => {
                for _ in 0..num_channels {
                    ch_data.push(cur.read_bytes(n_pix)?.to_vec());
                }
            }
            1 => {
                let mut counts = Vec::with_capacity(num_channels as usize * height as usize);
                for _ in 0..(num_channels as usize * height as usize) {
                    counts.push(cur.read_u16()? as usize);
                }
                for c in 0..num_channels as usize {
                    let mut buf = Vec::with_capacity(n_pix);
                    for r in 0..height as usize {
                        let cnt = counts[c * height as usize + r];
                        let row_bytes = cur.read_bytes(cnt)?;
                        buf.extend_from_slice(&packbits_decode_row(row_bytes, width as usize)?);
                    }
                    ch_data.push(buf);
                }
            }
            other => return Err(format!("unsupported PSD composite compression {other}")),
        }

        if ch_data.len() >= 3 {
            let mut rgba = vec![0_u8; n_pix * 4];
            for i in 0..n_pix {
                rgba[i * 4] = ch_data[0][i];
                rgba[i * 4 + 1] = ch_data[1][i];
                rgba[i * 4 + 2] = ch_data[2][i];
                rgba[i * 4 + 3] = ch_data.get(3).map_or(255, |a| a[i]);
            }
            let mut doc = CanvasDoc::from_rgba_image(doc_name, width, height, &rgba)?;
            doc.dpi = dpi;
            doc.set_icc_profile(icc_profile);
            doc.set_bit_depth(bit_depth);
            return Ok(doc);
        }
    }

    if layers_out.is_empty() {
        let mut doc = CanvasDoc::new_blank(doc_name, width, height, None);
        doc.dpi = dpi;
        doc.set_icc_profile(icc_profile);
        doc.set_bit_depth(bit_depth);
        return Ok(doc);
    }

    let mut doc =
        CanvasDoc::from_parsed_parts(doc_name, width, height, dpi, false, layers_out, next_id);
    doc.set_icc_profile(icc_profile);
    doc.set_bit_depth(bit_depth);
    Ok(doc)
}

pub fn save_psd_file(doc: &CanvasDoc, path: &Path) -> Result<(), String> {
    let bytes = write_psd_bytes(doc)?;
    write_file_atomic(path, &bytes).map_err(|e| format!("failed to write PSD: {e}"))
}

pub fn load_psd_file(path: &Path) -> Result<CanvasDoc, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("failed to read PSD: {e}"))?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled.psd");
    read_psd_bytes(&bytes, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packbits_roundtrip() {
        let row = vec![10, 10, 10, 10, 10, 1, 2, 3, 4, 5, 99, 99, 99, 99];
        let enc = packbits_encode_row(&row);
        let dec = packbits_decode_row(&enc, row.len()).unwrap();
        assert_eq!(dec, row);
    }

    #[test]
    fn psd_preserves_embedded_icc_profile() {
        let profile_bytes = crate::icc::tests::synthetic_profile("PSD ICC");
        let profile = IccProfile::from_bytes(&profile_bytes).unwrap();
        let mut doc = CanvasDoc::new_blank("Colored", 8, 8, Some(ColorRgba8::WHITE));
        doc.set_icc_profile(Some(profile));
        let bytes = write_psd_bytes(&doc).unwrap();
        let loaded = read_psd_bytes(&bytes, "Colored").unwrap();
        let loaded_profile = loaded.icc_profile().expect("ICC profile survives PSD");
        assert_eq!(loaded_profile.raw(), profile_bytes.as_slice());
        assert_eq!(loaded_profile.description(), "PSD ICC");
    }

    #[test]
    fn psd_sixteen_bit_layer_channels_roundtrip_exactly() {
        let mut doc = CanvasDoc::new_blank("Wide", 8, 8, Some(ColorRgba8::WHITE));
        doc.set_bit_depth(BitDepth::Sixteen);
        let color = crate::color::ColorRgba16::from_rgba(30000, 12345, 65535, 40000);
        doc.layers[0]
            .as_raster_mut()
            .unwrap()
            .tiles
            .set_pixel16(2, 3, color);
        let mut mask = MaskTileGrid::new(255);
        mask.set_pixel(1, 1, 10);
        doc.layers[0].mask = Some(mask);
        let bytes = write_psd_bytes(&doc).unwrap();
        assert_eq!(&bytes[22..24], &16_u16.to_be_bytes());
        assert!(
            bytes.windows(4).any(|window| window == b"Lr16"),
            "16-bit layer records must be in the Photoshop-readable Lr16 block"
        );
        let loaded = read_psd_bytes(&bytes, "Wide").unwrap();
        assert_eq!(loaded.bit_depth, BitDepth::Sixteen);
        let raster = loaded.layers[0].as_raster().unwrap();
        assert_eq!(raster.tiles.get_pixel16(2, 3), color);
        assert_eq!(
            raster.tiles.get_pixel16(7, 7),
            crate::color::ColorRgba16::WHITE
        );
        let loaded_mask = loaded.layers[0].mask.as_ref().unwrap();
        assert_eq!(loaded_mask.sample(1, 1), 10);
        assert_eq!(loaded_mask.sample(0, 0), 255);
    }

    #[test]
    fn psd_layered_groups_blend_modes_and_masks_roundtrip() {
        let mut doc = CanvasDoc::new_blank("PsdTest", 48, 32, Some(ColorRgba8::WHITE));
        let gid = doc.add_group_layer("Artwork ★");
        let lid = doc.add_raster_layer("RedMultiply");
        doc.set_layer_blend_mode(lid, BlendMode::Multiply);
        doc.layer_mut(lid).unwrap().opacity = 0.75;
        doc.layer_mut(lid)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(4, 4, 16, 16),
                ColorRgba8::from_rgba(255, 0, 0, 255),
            );
        doc.add_layer_mask(lid, false);
        doc.layer_mut(lid)
            .unwrap()
            .mask
            .as_mut()
            .unwrap()
            .set_pixel(10, 10, 255);

        // Set group to isolated Screen
        doc.set_layer_blend_mode(gid, BlendMode::Screen);

        let psd_bytes = write_psd_bytes(&doc).unwrap();
        let loaded = read_psd_bytes(&psd_bytes, "PsdTest").unwrap();

        assert_eq!(loaded.width, 48);
        assert_eq!(loaded.height, 32);
        assert_eq!(loaded.layers.len(), 2);

        let grp = &loaded.layers[1];
        assert_eq!(grp.name, "Artwork ★");
        assert!(grp.is_group());
        assert_eq!(grp.blend_mode, BlendMode::Screen);
        let g = grp.as_group().unwrap();
        assert!(!g.pass_through);
        assert_eq!(g.children.len(), 1);

        let child = &g.children[0];
        assert_eq!(child.name, "RedMultiply");
        assert_eq!(child.blend_mode, BlendMode::Multiply);
        assert!((child.opacity - 0.75).abs() < 0.01);
        assert_eq!(
            child.as_raster().unwrap().tiles.get_pixel(10, 10),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
        let m = child.mask.as_ref().unwrap();
        assert_eq!(m.default_value, 0);
        assert_eq!(m.sample(10, 10), 255);
        assert_eq!(m.sample(1, 1), 0);
    }
}
