//! ICC profile parsing, preservation, and matrix/TRC RGB conversion.
//!
//! This is deliberately a small ICC implementation rather than a full CMM:
//! it understands the v2/v4 header, tag table, `desc`/`mluc` descriptions,
//! XYZ colorants/white point, `curv`/`para` tone curves, and matrix/TRC RGB
//! profiles. Profiles that use LUT tags or non-RGB spaces are still stored
//! and round-tripped byte-for-byte, but no pixel transform is offered.

use std::io::{Cursor, Read, Write};
use std::sync::Arc;

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

use crate::color::ColorRgba8;

/// D50 to D65 Bradford adaptation.
const D50_TO_D65: [[f32; 3]; 3] = [
    [0.955_576_6, -0.023_039_3, 0.063_163_6],
    [-0.028_289_5, 1.009_941_6, 0.021_007_7],
    [0.012_298_2, -0.020_483_0, 1.329_909_8],
];

/// D65 to D50 Bradford adaptation.
const D65_TO_D50: [[f32; 3]; 3] = [
    [1.047_811, 0.022_887, -0.050_127],
    [0.029_542, 0.990_484, -0.017_049],
    [-0.009_235, 0.015_044, 0.752_132],
];

/// XYZ D65 to linear sRGB (IEC 61966-2-1 primaries).
const XYZ_D65_TO_SRGB: [[f32; 3]; 3] = [
    [3.240_454, -1.537_139, -0.498_531],
    [-0.969_266, 1.876_011, 0.041_556],
    [0.055_643, -0.204_026, 1.057_225],
];

/// Linear sRGB to XYZ D65.
const SRGB_TO_XYZ_D65: [[f32; 3]; 3] = [
    [0.412_456, 0.357_576, 0.180_438],
    [0.212_673, 0.715_152, 0.072_175],
    [0.019_334, 0.119_192, 0.950_304],
];

/// A parsed ICC profile plus the original bytes for lossless round-tripping.
#[derive(Clone, Debug, PartialEq)]
pub struct IccProfile {
    raw: Arc<[u8]>,
    version_major: u8,
    device_class: [u8; 4],
    color_space: [u8; 4],
    pcs: [u8; 4],
    rendering_intent: u32,
    description: String,
    transform: Option<MatrixTrc>,
}

impl IccProfile {
    /// Parses a profile. Malformed or truncated profiles are rejected; unknown tags are ignored.
    pub fn from_bytes(data: &[u8]) -> Result<Self, String> {
        if data.len() < 132 {
            return Err("ICC profile is shorter than its header".to_string());
        }
        let declared = read_u32(data, 0).ok_or("missing ICC profile size")? as usize;
        if declared < 132 || declared > data.len() {
            return Err(format!(
                "ICC profile size {declared} does not fit in {} bytes",
                data.len()
            ));
        }
        if &data[36..40] != b"acsp" {
            return Err("ICC profile is missing the acsp signature".to_string());
        }
        let version_major = data[8];
        if version_major != 2 && version_major != 4 {
            return Err(format!("unsupported ICC version {version_major}"));
        }
        let device_class = fourcc(data, 12);
        let color_space = fourcc(data, 16);
        let pcs = fourcc(data, 20);
        let rendering_intent = read_u32(data, 64).unwrap_or(0);

        let tags = parse_tag_table(&data[..declared])?;
        let description = tags
            .get(b"desc")
            .and_then(|tag| parse_description(data, tag))
            .or_else(|| {
                tags.get(b"mluc")
                    .and_then(|tag| parse_description(data, tag))
            })
            .unwrap_or_else(|| {
                format!("{} profile ({} bytes)", fourcc_label(color_space), declared)
            });

        let transform = if &color_space == b"RGB " && &pcs == b"XYZ " {
            parse_matrix_trc(data, &tags)
        } else {
            None
        };

        Ok(Self {
            raw: Arc::from(data[..declared].to_vec().into_boxed_slice()),
            version_major,
            device_class,
            color_space,
            pcs,
            rendering_intent,
            description,
            transform,
        })
    }

    /// The original profile bytes, exactly as read from a file.
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn version_major(&self) -> u8 {
        self.version_major
    }

    pub fn device_class(&self) -> &[u8; 4] {
        &self.device_class
    }

    pub fn color_space(&self) -> &[u8; 4] {
        &self.color_space
    }

    pub fn pcs(&self) -> &[u8; 4] {
        &self.pcs
    }

    pub fn rendering_intent(&self) -> u32 {
        self.rendering_intent
    }

    /// True when the profile is an RGB matrix/TRC profile this build can transform.
    pub fn can_transform_rgb(&self) -> bool {
        self.transform.is_some()
    }

    /// Converts a profile-encoded color into gamma-encoded sRGB for display/export.
    ///
    /// Alpha is preserved and profiles without a supported transform leave the color untouched.
    pub fn to_srgb8(&self, color: ColorRgba8) -> ColorRgba8 {
        let Some(transform) = &self.transform else {
            return color;
        };
        let mut rgb = [
            color.r as f32 / 255.0,
            color.g as f32 / 255.0,
            color.b as f32 / 255.0,
        ];
        // The profile side is linearized in place; its channels are not sRGB-encoded here.
        for (channel, curve) in rgb.iter_mut().zip(&transform.trc) {
            *channel = curve.decode(*channel);
        }
        let xyz_d50 = mul3(&transform.to_xyz, rgb);
        let xyz_d65 = mul3(&D50_TO_D65, xyz_d50);
        let mut linear_srgb = mul3(&XYZ_D65_TO_SRGB, xyz_d65);
        for value in &mut linear_srgb {
            *value = encode_srgb(*value);
        }
        ColorRgba8::from_rgba(
            to_u8(linear_srgb[0]),
            to_u8(linear_srgb[1]),
            to_u8(linear_srgb[2]),
            color.a,
        )
    }

    /// Converts an sRGB color into this profile's encoding.
    pub fn from_srgb8(&self, color: ColorRgba8) -> ColorRgba8 {
        let Some(transform) = &self.transform else {
            return color;
        };
        let linear_srgb = [
            srgb_decode(color.r),
            srgb_decode(color.g),
            srgb_decode(color.b),
        ];
        let xyz_d65 = mul3(&SRGB_TO_XYZ_D65, linear_srgb);
        let xyz_d50 = mul3(&D65_TO_D50, xyz_d65);
        let mut profile_rgb = mul3(&transform.from_xyz, xyz_d50);
        for (channel, curve) in profile_rgb.iter_mut().zip(&transform.trc) {
            *channel = curve.encode(*channel);
        }
        ColorRgba8::from_rgba(
            to_u8(profile_rgb[0]),
            to_u8(profile_rgb[1]),
            to_u8(profile_rgb[2]),
            color.a,
        )
    }
}

struct Tag {
    offset: usize,
    size: usize,
}

fn parse_tag_table(data: &[u8]) -> Result<std::collections::HashMap<[u8; 4], Tag>, String> {
    let count = read_u32(data, 128).ok_or("missing ICC tag count")? as usize;
    let table_end = 132usize
        .checked_add(count.checked_mul(12).ok_or("ICC tag table overflow")?)
        .ok_or("ICC tag table overflow")?;
    if table_end > data.len() {
        return Err("ICC tag table is truncated".to_string());
    }
    let mut tags = std::collections::HashMap::with_capacity(count);
    for index in 0..count {
        let base = 132 + index * 12;
        let sig = fourcc(data, base);
        let offset = read_u32(data, base + 4).unwrap_or(0) as usize;
        let size = read_u32(data, base + 8).unwrap_or(0) as usize;
        let Some(end) = offset.checked_add(size) else {
            continue;
        };
        if offset >= 128 && end <= data.len() && size > 0 {
            tags.insert(sig, Tag { offset, size });
        }
    }
    Ok(tags)
}

fn parse_description(data: &[u8], tag: &Tag) -> Option<String> {
    let start = tag.offset;
    let end = start.checked_add(tag.size)?;
    let tag_data = data.get(start..end)?;
    match tag_data.get(..4)? {
        b"desc" => {
            let count = read_u32(tag_data, 8)? as usize;
            let end = 12usize.checked_add(count.saturating_sub(1))?;
            let bytes = tag_data.get(12..end)?;
            Some(
                String::from_utf8_lossy(bytes)
                    .trim_end_matches('\0')
                    .to_string(),
            )
        }
        b"mluc" => {
            let count = read_u32(tag_data, 8)?;
            if count == 0 {
                return None;
            }
            let length = read_u32(tag_data, 20)? as usize;
            let offset = read_u32(tag_data, 24)? as usize;
            let text = tag_data.get(offset..offset.checked_add(length)?)?;
            let units: Vec<u16> = text
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair))
                .collect();
            Some(
                String::from_utf16_lossy(&units)
                    .trim_end_matches('\0')
                    .to_string(),
            )
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
struct MatrixTrc {
    to_xyz: [[f32; 3]; 3],
    from_xyz: [[f32; 3]; 3],
    trc: [ToneCurve; 3],
}

fn parse_matrix_trc(
    data: &[u8],
    tags: &std::collections::HashMap<[u8; 4], Tag>,
) -> Option<MatrixTrc> {
    let r = parse_xyz(data, tags.get(b"rXYZ")?)?;
    let g = parse_xyz(data, tags.get(b"gXYZ")?)?;
    let b = parse_xyz(data, tags.get(b"bXYZ")?)?;
    // ICC stores colorants as the columns of the RGB-to-XYZ matrix.
    let to_xyz = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let from_xyz = invert3(to_xyz)?;
    if !to_xyz.iter().flatten().all(|v| v.is_finite())
        || !from_xyz.iter().flatten().all(|v| v.is_finite())
    {
        return None;
    }
    let trc = [
        parse_tone_curve(data, tags.get(b"rTRC")?)?,
        parse_tone_curve(data, tags.get(b"gTRC")?)?,
        parse_tone_curve(data, tags.get(b"bTRC")?)?,
    ];
    Some(MatrixTrc {
        to_xyz,
        from_xyz,
        trc,
    })
}

fn parse_xyz(data: &[u8], tag: &Tag) -> Option<[f32; 3]> {
    let tag_data = data.get(tag.offset..tag.offset.checked_add(tag.size)?)?;
    if tag_data.get(..4)? != b"XYZ " || tag_data.len() < 20 {
        return None;
    }
    Some([
        s15f16(tag_data, 8)?,
        s15f16(tag_data, 12)?,
        s15f16(tag_data, 16)?,
    ])
}

#[derive(Clone, Debug, PartialEq)]
enum ToneCurve {
    Gamma(f32),
    Table(Vec<u16>),
    Parametric {
        function: u16,
        gamma: f32,
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        e: f32,
        f: f32,
    },
}

impl ToneCurve {
    /// Maps an encoded channel value to linear light.
    fn decode(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Gamma(gamma) => x.powf(*gamma),
            Self::Table(values) => table_lookup(values, x),
            Self::Parametric {
                function,
                gamma,
                a,
                b,
                c,
                d,
                e: _e,
                f,
            } => {
                let value = match function {
                    0 => x.powf(*gamma),
                    1 => (*a * x + *b).max(0.0).powf(*gamma),
                    2 => (*a * x + *b).max(0.0).powf(*gamma) + *c,
                    3 => {
                        if x >= *d {
                            (*a * x + *b).max(0.0).powf(*gamma)
                        } else {
                            *c * x
                        }
                    }
                    4 => {
                        if x >= *d {
                            (*a * x + *b).max(0.0).powf(*gamma)
                        } else {
                            *c * x + *f
                        }
                    }
                    _ => x,
                };
                value.clamp(0.0, 1.0)
            }
        }
    }

    /// Maps linear light back to the profile's encoded channel value.
    fn encode(&self, y: f32) -> f32 {
        let y = y.clamp(0.0, 1.0);
        match self {
            Self::Gamma(gamma) => y.powf(1.0 / *gamma),
            Self::Table(values) => table_inverse(values, y),
            Self::Parametric {
                function,
                gamma,
                a,
                b,
                c,
                d,
                f,
                ..
            } => {
                let value = match function {
                    0 => y.powf(1.0 / *gamma),
                    1 => (y.powf(1.0 / *gamma) - *b) / *a,
                    2 => ((y - *c).max(0.0).powf(1.0 / *gamma) - *b) / *a,
                    3 => {
                        let threshold = (*a * *d + *b).max(0.0).powf(*gamma);
                        if y >= threshold {
                            (y.powf(1.0 / *gamma) - *b) / *a
                        } else {
                            y / *c
                        }
                    }
                    4 => {
                        let threshold = (*a * *d + *b).max(0.0).powf(*gamma);
                        if y >= threshold {
                            (y.powf(1.0 / *gamma) - *b) / *a
                        } else {
                            (y - *f) / *c
                        }
                    }
                    _ => y,
                };
                if value.is_finite() {
                    value.clamp(0.0, 1.0)
                } else {
                    y
                }
            }
        }
    }
}

fn parse_tone_curve(data: &[u8], tag: &Tag) -> Option<ToneCurve> {
    let tag_data = data.get(tag.offset..tag.offset.checked_add(tag.size)?)?;
    match tag_data.get(..4)? {
        b"curv" if tag_data.len() >= 12 => {
            let count = read_u32(tag_data, 8)? as usize;
            if count == 0 {
                Some(ToneCurve::Gamma(1.0))
            } else if count == 1 {
                let value = tag_data.get(12..14)?;
                Some(ToneCurve::Gamma(
                    u16::from_be_bytes([value[0], value[1]]) as f32 / 256.0,
                ))
            } else {
                let end = 12usize.checked_add(count.checked_mul(2)?)?;
                let values = tag_data
                    .get(12..end)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_be_bytes(*pair))
                    .collect();
                Some(ToneCurve::Table(values))
            }
        }
        b"para" if tag_data.len() >= 16 => {
            let function = u16::from_be_bytes([tag_data[8], tag_data[9]]);
            let params: Vec<f32> = (0..7)
                .filter_map(|index| s15f16(tag_data, 12 + index * 4))
                .collect();
            let param =
                |index: usize, fallback: f32| params.get(index).copied().unwrap_or(fallback);
            Some(ToneCurve::Parametric {
                function,
                gamma: param(0, 1.0),
                a: param(1, 1.0),
                b: param(2, 0.0),
                c: param(3, 0.0),
                d: param(4, 1.0),
                e: param(5, 0.0),
                f: param(6, 0.0),
            })
        }
        _ => None,
    }
}

fn table_lookup(values: &[u16], x: f32) -> f32 {
    if values.is_empty() {
        return x;
    }
    let pos = x * (values.len() - 1) as f32;
    let low = pos.floor() as usize;
    let high = (low + 1).min(values.len() - 1);
    let t = pos - low as f32;
    let a = values[low] as f32 / 65535.0;
    let b = values[high] as f32 / 65535.0;
    a + (b - a) * t
}

fn table_inverse(values: &[u16], y: f32) -> f32 {
    if values.len() < 2 {
        return y;
    }
    let mut low = 0usize;
    let mut high = values.len() - 1;
    while low < high {
        let mid = (low + high) / 2;
        if values[mid] as f32 / 65535.0 < y {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    if low == 0 {
        return 0.0;
    }
    let a = values[low - 1] as f32 / 65535.0;
    let b = values[low] as f32 / 65535.0;
    let t = if (b - a).abs() > f32::EPSILON {
        (y - a) / (b - a)
    } else {
        0.0
    };
    ((low - 1) as f32 + t) / (values.len() - 1) as f32
}

fn mul3(matrix: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        matrix[0][0] * v[0] + matrix[0][1] * v[1] + matrix[0][2] * v[2],
        matrix[1][0] * v[0] + matrix[1][1] * v[1] + matrix[1][2] * v[2],
        matrix[2][0] * v[0] + matrix[2][1] * v[1] + matrix[2][2] * v[2],
    ]
}

fn invert3(m: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * inv,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * inv,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * inv,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv,
        ],
    ])
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn s15f16(data: &[u8], offset: usize) -> Option<f32> {
    read_u32(data, offset).map(|value| value as i32 as f32 / 65536.0)
}

fn fourcc(data: &[u8], offset: usize) -> [u8; 4] {
    let mut out = *b"????";
    if let Some(bytes) = offset.checked_add(4).and_then(|end| data.get(offset..end)) {
        out.copy_from_slice(bytes);
    }
    out
}

fn fourcc_label(tag: [u8; 4]) -> String {
    String::from_utf8_lossy(&tag).trim().to_string()
}

fn srgb_decode(value: u8) -> f32 {
    crate::color::srgb_to_linear(value as f32 / 255.0)
}

fn encode_srgb(value: f32) -> f32 {
    crate::color::linear_to_srgb(value.clamp(0.0, 1.0))
}

fn to_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

// ---------------------------------------------------------------------------
// PNG iCCP helpers
// ---------------------------------------------------------------------------

/// Inserts (or replaces) an `iCCP` chunk before the first `IDAT`.
pub fn attach_png_icc(png: &[u8], profile: &IccProfile) -> Result<Vec<u8>, String> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if !png.starts_with(SIGNATURE) {
        return Err("not a PNG file".to_string());
    }
    let mut compressed = Vec::new();
    {
        let mut encoder = ZlibEncoder::new(&mut compressed, Compression::default());
        encoder
            .write_all(profile.raw())
            .map_err(|e| format!("ICC compression failed: {e}"))?;
        encoder
            .finish()
            .map_err(|e| format!("ICC compression failed: {e}"))?;
    }
    let mut chunk_data = b"ImageBear ICC".to_vec();
    chunk_data.push(0);
    chunk_data.push(0); // compression method: deflate
    chunk_data.extend_from_slice(&compressed);

    let mut out = Vec::with_capacity(png.len() + chunk_data.len() + 16);
    out.extend_from_slice(SIGNATURE);
    let mut pos = 8usize;
    let mut inserted = false;
    while pos + 12 <= png.len() {
        let length =
            u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]]) as usize;
        let end = pos
            .checked_add(12)
            .and_then(|v| v.checked_add(length))
            .ok_or("PNG chunk length overflow")?;
        if end > png.len() {
            return Err("truncated PNG chunk".to_string());
        }
        let kind = &png[pos + 4..pos + 8];
        if !inserted && kind == b"IDAT" {
            write_png_chunk(&mut out, b"iCCP", &chunk_data);
            inserted = true;
        }
        // Replace any previous profile rather than emitting a second iCCP chunk.
        if kind != b"iCCP" {
            out.extend_from_slice(&png[pos..end]);
        }
        pos = end;
        if kind == b"IEND" {
            break;
        }
    }
    if !inserted {
        return Err("PNG has no IDAT chunk".to_string());
    }
    out.extend_from_slice(&png[pos..]);
    Ok(out)
}

/// Extracts and decompresses an `iCCP` profile from a PNG, if present.
pub fn png_icc_profile(png: &[u8]) -> Option<Vec<u8>> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if !png.starts_with(SIGNATURE) {
        return None;
    }
    let mut pos = 8usize;
    while pos + 12 <= png.len() {
        let length =
            u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]]) as usize;
        let end = pos.checked_add(12)?.checked_add(length)?;
        if end > png.len() {
            return None;
        }
        let kind = &png[pos + 4..pos + 8];
        if kind == b"iCCP".as_slice() {
            let data = &png[pos + 8..pos + 8 + length];
            let nul = data.iter().position(|&b| b == 0)?;
            if data.get(nul + 1).copied()? != 0 {
                return None; // only deflate compression is defined
            }
            let mut decoder = ZlibDecoder::new(Cursor::new(&data[nul + 2..]));
            let mut profile = Vec::new();
            decoder.read_to_end(&mut profile).ok()?;
            return Some(profile);
        }
        if kind == b"IDAT".as_slice() || kind == b"IEND".as_slice() {
            break;
        }
        pos = end;
    }
    None
}

fn write_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = Crc32::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(&crc.finish().to_be_bytes());
}

struct Crc32(u32);

impl Crc32 {
    fn new() -> Self {
        Self(0xFFFF_FFFF)
    }

    fn update(&mut self, data: &[u8]) {
        for &byte in data {
            self.0 ^= byte as u32;
            for _ in 0..8 {
                let mask = (self.0 & 1).wrapping_neg();
                self.0 = (self.0 >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
    }

    fn finish(self) -> u32 {
        !self.0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a compact v2 RGB matrix/TRC profile with a gamma 2.2 curve.
    pub(crate) fn synthetic_profile(description: &str) -> Vec<u8> {
        synthetic_profile_with_gamma(description, 2.2)
    }

    /// Builds the same synthetic matrix profile with an explicit tone-curve gamma, so
    /// import tests can use a profile whose encoding is visibly different from sRGB.
    pub(crate) fn synthetic_profile_with_gamma(description: &str, gamma: f32) -> Vec<u8> {
        let tags: [([u8; 4], Vec<u8>); 8] = [
            (*b"desc", desc_tag(description)),
            (*b"wtpt", xyz_tag([0.9642, 1.0, 0.8249])),
            (*b"rXYZ", xyz_tag([0.436_074_7, 0.222_504_5, 0.013_932_2])),
            (*b"gXYZ", xyz_tag([0.385_064_9, 0.716_878_6, 0.097_104_5])),
            (*b"bXYZ", xyz_tag([0.143_080_4, 0.060_616_9, 0.714_173_3])),
            (*b"rTRC", curv_tag(gamma)),
            (*b"gTRC", curv_tag(gamma)),
            (*b"bTRC", curv_tag(gamma)),
        ];
        let mut data = vec![0_u8; 128 + 4 + tags.len() * 12];
        let header_size = data.len() as u32;
        data[0..4].copy_from_slice(&header_size.to_be_bytes());
        data[8] = 2;
        data[12..16].copy_from_slice(b"mntr");
        data[16..20].copy_from_slice(b"RGB ");
        data[20..24].copy_from_slice(b"XYZ ");
        data[36..40].copy_from_slice(b"acsp");
        data[64..68].copy_from_slice(&0_u32.to_be_bytes());
        data[68..72].copy_from_slice(&s15bytes(0.9642));
        data[72..76].copy_from_slice(&s15bytes(1.0));
        data[76..80].copy_from_slice(&s15bytes(0.8249));
        data[128..132].copy_from_slice(&(tags.len() as u32).to_be_bytes());
        for (index, (sig, tag)) in tags.iter().enumerate() {
            while !data.len().is_multiple_of(4) {
                data.push(0);
            }
            let offset = data.len() as u32;
            let base = 132 + index * 12;
            data[base..base + 4].copy_from_slice(sig);
            data[base + 4..base + 8].copy_from_slice(&offset.to_be_bytes());
            data[base + 8..base + 12].copy_from_slice(&(tag.len() as u32).to_be_bytes());
            data.extend_from_slice(tag);
        }
        let profile_size = data.len() as u32;
        data[0..4].copy_from_slice(&profile_size.to_be_bytes());
        data
    }

    fn desc_tag(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"desc");
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&((text.len() + 1) as u32).to_be_bytes());
        out.extend_from_slice(text.as_bytes());
        out.push(0);
        out.extend_from_slice(&[0; 4]);
        out
    }

    fn xyz_tag(xyz: [f32; 3]) -> Vec<u8> {
        let mut out = b"XYZ \0\0\0\0".to_vec();
        for value in xyz {
            out.extend_from_slice(&s15bytes(value));
        }
        out
    }

    fn curv_tag(gamma: f32) -> Vec<u8> {
        let mut out = b"curv\0\0\0\0".to_vec();
        out.extend_from_slice(&1_u32.to_be_bytes());
        out.extend_from_slice(&((gamma * 256.0).round() as u16).to_be_bytes());
        out
    }

    fn s15bytes(value: f32) -> [u8; 4] {
        ((value * 65536.0).round() as i32).to_be_bytes()
    }

    #[test]
    fn parses_rgb_matrix_profile_and_transform() {
        let bytes = synthetic_profile("Test sRGB-ish");
        let profile = IccProfile::from_bytes(&bytes).unwrap();
        assert_eq!(profile.description(), "Test sRGB-ish");
        assert_eq!(profile.version_major(), 2);
        assert_eq!(profile.color_space(), b"RGB ");
        assert!(profile.can_transform_rgb());
        assert_eq!(profile.raw(), bytes.as_slice());

        for (r, g, b) in [
            (0_u8, 0_u8, 0_u8),
            (255, 255, 255),
            (128, 64, 32),
            (20, 200, 90),
        ] {
            let source = ColorRgba8::from_rgba(r, g, b, 200);
            let roundtrip = profile.from_srgb8(source);
            let back = profile.to_srgb8(roundtrip);
            assert_eq!(back.a, 200);
            assert!(
                (back.r as i32 - r as i32).abs() <= 2
                    && (back.g as i32 - g as i32).abs() <= 2
                    && (back.b as i32 - b as i32).abs() <= 2,
                "sRGB roundtrip for {r},{g},{b} gave {}",
                back.to_array()[..3]
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
    }

    #[test]
    fn rejects_bad_headers_and_keeps_unknown_spaces_untransformed() {
        assert!(IccProfile::from_bytes(b"short").is_err());
        let mut bytes = synthetic_profile("Gray");
        bytes[16..20].copy_from_slice(b"GRAY");
        let profile = IccProfile::from_bytes(&bytes).unwrap();
        assert_eq!(profile.description(), "Gray");
        assert!(!profile.can_transform_rgb());
        let color = ColorRgba8::from_rgba(1, 2, 3, 4);
        assert_eq!(profile.to_srgb8(color), color);
    }

    fn set_tag_size(data: &mut [u8], signature: [u8; 4], size: u32) {
        let count = u32::from_be_bytes([data[128], data[129], data[130], data[131]]) as usize;
        for index in 0..count {
            let base = 132 + index * 12;
            if data[base..base + 4] == signature {
                data[base + 8..base + 12].copy_from_slice(&size.to_be_bytes());
                return;
            }
        }
        panic!("missing test tag");
    }

    #[test]
    fn short_tags_are_rejected_without_panicking() {
        let mut bytes = synthetic_profile("Truncated tags");
        set_tag_size(&mut bytes, *b"desc", 2);
        let profile = IccProfile::from_bytes(&bytes).expect("short desc falls back");
        assert_eq!(profile.raw(), bytes.as_slice());
        assert!(!profile.description().is_empty());

        let mut bytes = synthetic_profile("Truncated curve");
        set_tag_size(&mut bytes, *b"rTRC", 12);
        let profile = IccProfile::from_bytes(&bytes).expect("short curve is ignored");
        assert!(!profile.can_transform_rgb());
    }

    #[test]
    fn png_iccp_roundtrip_replaces_existing_chunk() {
        let profile_bytes = synthetic_profile("PNG ICC");
        let profile = IccProfile::from_bytes(&profile_bytes).unwrap();
        let mut png = Vec::new();
        {
            let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
        }
        let with_icc = attach_png_icc(&png, &profile).unwrap();
        assert_eq!(png_icc_profile(&with_icc).unwrap(), profile_bytes);
        // Attaching again must not leave two iCCP chunks.
        let twice = attach_png_icc(&with_icc, &profile).unwrap();
        let count = twice.windows(4).filter(|window| *window == b"iCCP").count();
        assert_eq!(count, 1);
        image::load_from_memory(&with_icc).unwrap();
    }
}
