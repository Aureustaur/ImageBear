//! Pixel color representations and sRGB/linear transfer functions.

/// Storage precision for raster tiles and exported layered files.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum BitDepth {
    #[default]
    Eight,
    Sixteen,
}

impl BitDepth {
    pub const fn bits(self) -> u16 {
        match self {
            Self::Eight => 8,
            Self::Sixteen => 16,
        }
    }

    pub const fn from_bits(bits: u16) -> Option<Self> {
        match bits {
            8 => Some(Self::Eight),
            16 => Some(Self::Sixteen),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Eight => "8-bit",
            Self::Sixteen => "16-bit",
        }
    }
}

/// 16-bit per channel straight-alpha color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ColorRgba16 {
    pub r: u16,
    pub g: u16,
    pub b: u16,
    pub a: u16,
}

impl ColorRgba16 {
    pub const TRANSPARENT: Self = Self::from_rgba(0, 0, 0, 0);
    pub const WHITE: Self = Self::from_rgba(u16::MAX, u16::MAX, u16::MAX, u16::MAX);

    #[inline]
    pub const fn from_rgba(r: u16, g: u16, b: u16, a: u16) -> Self {
        Self { r, g, b, a }
    }

    /// Expands an 8-bit color exactly (`v * 257`), so an 8-bit round-trip is lossless.
    #[inline]
    pub const fn from_rgba8(color: ColorRgba8) -> Self {
        Self {
            r: color.r as u16 * 257,
            g: color.g as u16 * 257,
            b: color.b as u16 * 257,
            a: color.a as u16 * 257,
        }
    }

    /// Rounds back to 8 bits with exact recovery for values produced by `from_rgba8`.
    #[inline]
    pub fn to_rgba8(self) -> ColorRgba8 {
        let to8 = |value: u16| ((value as u32 * 255 + 32767) / 65535) as u8;
        ColorRgba8::from_rgba(to8(self.r), to8(self.g), to8(self.b), to8(self.a))
    }

    #[inline]
    pub const fn to_array(self) -> [u16; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// 8-bit per channel straight-alpha sRGBA color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ColorRgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ColorRgba8 {
    pub const TRANSPARENT: Self = Self::from_rgba(0, 0, 0, 0);
    pub const BLACK: Self = Self::from_rgba(0, 0, 0, 255);
    pub const WHITE: Self = Self::from_rgba(255, 255, 255, 255);

    #[inline]
    pub const fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn from_array(rgba: [u8; 4]) -> Self {
        Self {
            r: rgba[0],
            g: rgba[1],
            b: rgba[2],
            a: rgba[3],
        }
    }

    #[inline]
    pub const fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    #[inline]
    pub fn to_f32(self) -> ColorF32 {
        ColorF32 {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: self.a as f32 / 255.0,
        }
    }
}

/// Normalized 32-bit float straight-alpha color (`0.0..=1.0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorF32 {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorF32 {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    #[inline]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub fn to_rgba8(self) -> ColorRgba8 {
        ColorRgba8 {
            r: (self.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            g: (self.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            b: (self.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            a: (self.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    /// Converts RGB channels from gamma-encoded sRGB to linear light; alpha stays linear.
    #[inline]
    pub fn to_linear_rgb(self) -> Self {
        Self {
            r: srgb_to_linear(self.r),
            g: srgb_to_linear(self.g),
            b: srgb_to_linear(self.b),
            a: self.a,
        }
    }

    /// Converts RGB channels from linear light to gamma-encoded sRGB; alpha stays unchanged.
    #[inline]
    pub fn to_srgb_rgb(self) -> Self {
        Self {
            r: linear_to_srgb(self.r),
            g: linear_to_srgb(self.g),
            b: linear_to_srgb(self.b),
            a: self.a,
        }
    }
}

/// IEC 61966-2-1 sRGB to linear transfer function.
#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// IEC 61966-2-1 linear to sRGB transfer function.
#[inline]
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba16_expands_and_narrows_eight_bit_exactly() {
        for v in 0..=255_u8 {
            let narrow = ColorRgba8::from_rgba(v, v, v, v);
            assert_eq!(ColorRgba16::from_rgba8(narrow).to_rgba8(), narrow);
        }
        let mid = ColorRgba16::from_rgba(32768, 1, 65534, 65535);
        assert_eq!(mid.to_rgba8(), ColorRgba8::from_rgba(128, 0, 255, 255));
    }

    #[test]
    fn rgba8_f32_boundary_roundtrip() {
        for v in [0_u8, 1, 127, 128, 254, 255] {
            let c = ColorRgba8::from_rgba(v, 255 - v, 128, v);
            assert_eq!(c.to_f32().to_rgba8(), c);
        }
    }

    #[test]
    fn srgb_linear_roundtrip_accuracy() {
        for i in 0..=1000 {
            let s = i as f32 / 1000.0;
            let lin = srgb_to_linear(s);
            let back = linear_to_srgb(lin);
            assert!(
                (s - back).abs() < 1e-5,
                "roundtrip error for {s}: got {back}"
            );
        }
        assert_eq!(srgb_to_linear(0.0), 0.0);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
        assert_eq!(linear_to_srgb(0.0), 0.0);
        assert!((linear_to_srgb(1.0) - 1.0).abs() < 1e-6);
    }
}
