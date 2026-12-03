//! All 27 CS6 standard blend modes and pixel compositing math.

use serde::{Deserialize, Serialize};

use crate::color::ColorF32;

/// All 27 Adobe Photoshop CS6 standard layer blend modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlendMode {
    Normal,
    Dissolve,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Lighten,
    Screen,
    ColorDodge,
    LinearDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    /// Ordered list of all 27 CS6 blend modes.
    pub const ALL: [Self; 27] = [
        Self::Normal,
        Self::Dissolve,
        Self::Darken,
        Self::Multiply,
        Self::ColorBurn,
        Self::LinearBurn,
        Self::DarkerColor,
        Self::Lighten,
        Self::Screen,
        Self::ColorDodge,
        Self::LinearDodge,
        Self::LighterColor,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::VividLight,
        Self::LinearLight,
        Self::PinLight,
        Self::HardMix,
        Self::Difference,
        Self::Exclusion,
        Self::Subtract,
        Self::Divide,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    /// Human-readable CS6 name for UI display.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Dissolve => "Dissolve",
            Self::Darken => "Darken",
            Self::Multiply => "Multiply",
            Self::ColorBurn => "Color Burn",
            Self::LinearBurn => "Linear Burn",
            Self::DarkerColor => "Darker Color",
            Self::Lighten => "Lighten",
            Self::Screen => "Screen",
            Self::ColorDodge => "Color Dodge",
            Self::LinearDodge => "Linear Dodge (Add)",
            Self::LighterColor => "Lighter Color",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft Light",
            Self::HardLight => "Hard Light",
            Self::VividLight => "Vivid Light",
            Self::LinearLight => "Linear Light",
            Self::PinLight => "Pin Light",
            Self::HardMix => "Hard Mix",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Subtract => "Subtract",
            Self::Divide => "Divide",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
        }
    }
}

/// Deterministic spatial hash in `[0.0, 1.0)` for `BlendMode::Dissolve`.
#[inline]
fn dissolve_hash(px: i32, py: i32) -> f32 {
    let mut h = (px as u32).wrapping_mul(0x27d4_eb2d) ^ (py as u32).wrapping_mul(0x85eb_ca6b);
    h ^= h >> 15;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_216.0
}

#[inline]
fn color_burn_ch(cb: f32, cs: f32) -> f32 {
    if cb >= 1.0 {
        1.0
    } else if cs <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - cb) / cs).min(1.0)
    }
}

#[inline]
fn color_dodge_ch(cb: f32, cs: f32) -> f32 {
    if cb <= 0.0 {
        0.0
    } else if cs >= 1.0 {
        1.0
    } else {
        (cb / (1.0 - cs)).min(1.0)
    }
}

#[inline]
fn hard_light_ch(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        2.0 * cb * cs
    } else {
        1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
    }
}

#[inline]
fn soft_light_ch(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
    } else {
        let g = if cb <= 0.25 {
            ((16.0 * cb - 12.0) * cb + 4.0) * cb
        } else {
            cb.sqrt()
        };
        cb + (2.0 * cs - 1.0) * (g - cb)
    }
}

#[inline]
fn vivid_light_ch(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        color_burn_ch(cb, 2.0 * cs)
    } else {
        color_dodge_ch(cb, 2.0 * cs - 1.0)
    }
}

#[inline]
fn pin_light_ch(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb.min(2.0 * cs)
    } else {
        cb.max(2.0 * cs - 1.0)
    }
}

#[inline]
fn lum(c: (f32, f32, f32)) -> f32 {
    0.30 * c.0 + 0.59 * c.1 + 0.11 * c.2
}

#[inline]
fn sat(c: (f32, f32, f32)) -> f32 {
    c.0.max(c.1).max(c.2) - c.0.min(c.1).min(c.2)
}

#[inline]
fn clip_color(c: (f32, f32, f32)) -> (f32, f32, f32) {
    let l = lum(c);
    let n = c.0.min(c.1).min(c.2);
    let x = c.0.max(c.1).max(c.2);
    let (mut r, mut g, mut b) = c;
    if n < 0.0 {
        let denom = (l - n).max(1e-6);
        r = l + ((r - l) * l) / denom;
        g = l + ((g - l) * l) / denom;
        b = l + ((b - l) * l) / denom;
    }
    if x > 1.0 {
        let denom = (x - l).max(1e-6);
        r = l + ((r - l) * (1.0 - l)) / denom;
        g = l + ((g - l) * (1.0 - l)) / denom;
        b = l + ((b - l) * (1.0 - l)) / denom;
    }
    (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
}

#[inline]
fn set_lum(c: (f32, f32, f32), l: f32) -> (f32, f32, f32) {
    let d = l - lum(c);
    clip_color((c.0 + d, c.1 + d, c.2 + d))
}

fn set_sat(c: (f32, f32, f32), s: f32) -> (f32, f32, f32) {
    let mut arr = [c.0, c.1, c.2];
    let mut idx = [0_usize, 1, 2];
    if arr[idx[0]] > arr[idx[1]] {
        idx.swap(0, 1);
    }
    if arr[idx[1]] > arr[idx[2]] {
        idx.swap(1, 2);
    }
    if arr[idx[0]] > arr[idx[1]] {
        idx.swap(0, 1);
    }

    let c_min = arr[idx[0]];
    let c_mid = arr[idx[1]];
    let c_max = arr[idx[2]];

    if c_max > c_min {
        arr[idx[1]] = ((c_mid - c_min) * s) / (c_max - c_min);
        arr[idx[2]] = s;
    } else {
        arr[idx[1]] = 0.0;
        arr[idx[2]] = 0.0;
    }
    arr[idx[0]] = 0.0;
    (arr[0], arr[1], arr[2])
}

#[inline]
fn blend_separable_ch(cb: f32, cs: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal | BlendMode::Dissolve => cs,
        BlendMode::Darken => cb.min(cs),
        BlendMode::Multiply => cb * cs,
        BlendMode::ColorBurn => color_burn_ch(cb, cs),
        BlendMode::LinearBurn => (cb + cs - 1.0).max(0.0),
        BlendMode::Lighten => cb.max(cs),
        BlendMode::Screen => cb + cs - cb * cs,
        BlendMode::ColorDodge => color_dodge_ch(cb, cs),
        BlendMode::LinearDodge => (cb + cs).min(1.0),
        BlendMode::Overlay => hard_light_ch(cs, cb),
        BlendMode::SoftLight => soft_light_ch(cb, cs),
        BlendMode::HardLight => hard_light_ch(cb, cs),
        BlendMode::VividLight => vivid_light_ch(cb, cs),
        BlendMode::LinearLight => (cb + 2.0 * cs - 1.0).clamp(0.0, 1.0),
        BlendMode::PinLight => pin_light_ch(cb, cs),
        BlendMode::HardMix => {
            if cb + cs >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        BlendMode::Difference => (cb - cs).abs(),
        BlendMode::Exclusion => cb + cs - 2.0 * cb * cs,
        BlendMode::Subtract => (cb - cs).max(0.0),
        BlendMode::Divide => {
            if cs <= 1e-6 {
                1.0
            } else {
                (cb / cs).clamp(0.0, 1.0)
            }
        }
        BlendMode::DarkerColor
        | BlendMode::LighterColor
        | BlendMode::Hue
        | BlendMode::Saturation
        | BlendMode::Color
        | BlendMode::Luminosity => cs,
    }
}

#[inline]
fn blend_rgb(d: (f32, f32, f32), s: (f32, f32, f32), mode: BlendMode) -> (f32, f32, f32) {
    match mode {
        BlendMode::DarkerColor => {
            if lum(s) < lum(d) {
                s
            } else {
                d
            }
        }
        BlendMode::LighterColor => {
            if lum(s) > lum(d) {
                s
            } else {
                d
            }
        }
        BlendMode::Hue => set_lum(set_sat(s, sat(d)), lum(d)),
        BlendMode::Saturation => set_lum(set_sat(d, sat(s)), lum(d)),
        BlendMode::Color => set_lum(s, lum(d)),
        BlendMode::Luminosity => set_lum(d, lum(s)),
        _ => (
            blend_separable_ch(d.0, s.0, mode),
            blend_separable_ch(d.1, s.1, mode),
            blend_separable_ch(d.2, s.2, mode),
        ),
    }
}

/// Composites straight-alpha `src` over straight-alpha `dst` at document pixel `(px, py)`.
///
/// Uses normalized sRGB `f32` (`0.0..=1.0`) by default for CS6/`.psd` parity,
/// or linear-light `f32` when `linear_blending` is `true`.
#[inline]
pub fn blend_pixel_at(
    dst: ColorF32,
    src: ColorF32,
    mode: BlendMode,
    linear_blending: bool,
    px: i32,
    py: i32,
) -> ColorF32 {
    if src.a <= 0.0 {
        return dst;
    }

    if matches!(mode, BlendMode::Dissolve) {
        let sa = src.a.clamp(0.0, 1.0);
        if sa < 1.0 && sa <= dissolve_hash(px, py) {
            return dst;
        }
        return ColorF32::new(
            src.r.clamp(0.0, 1.0),
            src.g.clamp(0.0, 1.0),
            src.b.clamp(0.0, 1.0),
            1.0,
        );
    }

    if src.a >= 1.0 && matches!(mode, BlendMode::Normal) {
        return src;
    }

    let (d, s) = if linear_blending {
        (dst.to_linear_rgb(), src.to_linear_rgb())
    } else {
        (dst, src)
    };

    let (br, bg, bb) = blend_rgb((d.r, d.g, d.b), (s.r, s.g, s.b), mode);

    let sa = s.a.clamp(0.0, 1.0);
    let da = d.a.clamp(0.0, 1.0);
    let out_a = sa + da * (1.0 - sa);

    if out_a <= 1e-7 {
        return ColorF32::TRANSPARENT;
    }

    // Standard Porter-Duff source-over with blend function B(Cb, Cs):
    // Co * ao = (1 - as) * ab * Cb + (1 - ab) * as * Cs + as * ab * B(Cb, Cs)
    let inv_sa = 1.0 - sa;
    let inv_da = 1.0 - da;
    let ab_sa = da * sa;

    let out_r = (inv_sa * da * d.r + inv_da * sa * s.r + ab_sa * br) / out_a;
    let out_g = (inv_sa * da * d.g + inv_da * sa * s.g + ab_sa * bg) / out_a;
    let out_b = (inv_sa * da * d.b + inv_da * sa * s.b + ab_sa * bb) / out_a;

    let result = ColorF32::new(
        out_r.clamp(0.0, 1.0),
        out_g.clamp(0.0, 1.0),
        out_b.clamp(0.0, 1.0),
        out_a.clamp(0.0, 1.0),
    );

    if linear_blending {
        result.to_srgb_rgb()
    } else {
        result
    }
}

/// Convenience wrapper for `blend_pixel_at` at `(0, 0)`.
#[inline]
pub fn blend_pixel(
    dst: ColorF32,
    src: ColorF32,
    mode: BlendMode,
    linear_blending: bool,
) -> ColorF32 {
    blend_pixel_at(dst, src, mode, linear_blending, 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(r: f32, g: f32, b: f32) -> ColorF32 {
        ColorF32::new(r, g, b, 1.0)
    }

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn approx_c(a: ColorF32, b: ColorF32) -> bool {
        approx(a.r, b.r) && approx(a.g, b.g) && approx(a.b, b.b) && approx(a.a, b.a)
    }

    #[test]
    fn all_27_modes_are_listed_and_named() {
        assert_eq!(BlendMode::ALL.len(), 27);
        for (i, &m) in BlendMode::ALL.iter().enumerate() {
            assert!(!m.display_name().is_empty());
            for &other in &BlendMode::ALL[i + 1..] {
                assert_ne!(m, other);
            }
        }
    }

    #[test]
    fn dissolve_is_deterministic_and_alpha_proportional() {
        let dst = c(0.0, 0.0, 0.0);
        let src = ColorF32::new(1.0, 0.0, 0.0, 0.5);
        let mut hits = 0_usize;
        for y in 0..32 {
            for x in 0..32 {
                let r1 = blend_pixel_at(dst, src, BlendMode::Dissolve, false, x, y);
                let r2 = blend_pixel_at(dst, src, BlendMode::Dissolve, false, x, y);
                assert_eq!(r1, r2);
                assert!(r1 == dst || r1 == c(1.0, 0.0, 0.0));
                if r1.r > 0.5 {
                    hits += 1;
                }
            }
        }
        assert!(hits > 420 && hits < 600, "expected ~512 hits, got {hits}");
    }

    #[test]
    fn darken_and_lighten_families() {
        let d = c(0.8, 0.4, 0.2);
        let s = c(0.5, 0.5, 0.5);

        assert_eq!(
            blend_pixel(d, s, BlendMode::Darken, false),
            c(0.5, 0.4, 0.2)
        );
        assert_eq!(
            blend_pixel(d, s, BlendMode::Lighten, false),
            c(0.8, 0.5, 0.5)
        );

        let mul = blend_pixel(d, s, BlendMode::Multiply, false);
        assert!(approx(mul.r, 0.4) && approx(mul.g, 0.2) && approx(mul.b, 0.1));

        let scr = blend_pixel(d, s, BlendMode::Screen, false);
        assert!(approx(scr.r, 0.9) && approx(scr.g, 0.7) && approx(scr.b, 0.6));

        // DarkerColor / LighterColor pick the full pixel with lower/higher luminance.
        let bright = c(0.9, 0.9, 0.1);
        let dark = c(0.1, 0.2, 0.9);
        assert_eq!(
            blend_pixel(bright, dark, BlendMode::DarkerColor, false),
            dark
        );
        assert_eq!(
            blend_pixel(bright, dark, BlendMode::LighterColor, false),
            bright
        );

        // ColorBurn / ColorDodge / LinearBurn / LinearDodge identities
        assert!(approx_c(
            blend_pixel(d, c(1.0, 1.0, 1.0), BlendMode::ColorBurn, false),
            d
        ));
        assert!(approx_c(
            blend_pixel(d, c(0.0, 0.0, 0.0), BlendMode::ColorDodge, false),
            d
        ));
        assert!(approx_c(
            blend_pixel(d, c(1.0, 1.0, 1.0), BlendMode::LinearBurn, false),
            d
        ));
        assert!(approx_c(
            blend_pixel(d, c(0.0, 0.0, 0.0), BlendMode::LinearDodge, false),
            d
        ));
    }

    #[test]
    fn contrast_and_inversion_families() {
        let d = c(0.3, 0.6, 0.8);
        let s = c(0.7, 0.2, 0.4);

        // Overlay(d, s) == HardLight(s, d)
        assert_eq!(
            blend_pixel(d, s, BlendMode::Overlay, false),
            blend_pixel(s, d, BlendMode::HardLight, false)
        );

        // 50% gray is neutral for Overlay, SoftLight, HardLight, VividLight, LinearLight
        let gray = c(0.5, 0.5, 0.5);
        for mode in [
            BlendMode::SoftLight,
            BlendMode::HardLight,
            BlendMode::VividLight,
            BlendMode::LinearLight,
        ] {
            let out = blend_pixel(d, gray, mode, false);
            assert!(
                approx(out.r, d.r) && approx(out.g, d.g) && approx(out.b, d.b),
                "{mode:?}: {out:?}"
            );
        }

        // PinLight checks
        assert_eq!(
            blend_pixel(
                c(0.8, 0.2, 0.5),
                c(0.25, 0.75, 0.5),
                BlendMode::PinLight,
                false
            ),
            c(0.5, 0.5, 0.5)
        );

        // HardMix produces strictly 0.0 or 1.0 channels
        let hm = blend_pixel(
            c(0.6, 0.4, 0.5),
            c(0.5, 0.5, 0.49),
            BlendMode::HardMix,
            false,
        );
        assert_eq!(hm, c(1.0, 0.0, 0.0));

        // Difference, Exclusion, Subtract, Divide
        assert_eq!(
            blend_pixel(d, d, BlendMode::Difference, false),
            c(0.0, 0.0, 0.0)
        );
        assert_eq!(
            blend_pixel(d, c(0.0, 0.0, 0.0), BlendMode::Exclusion, false),
            d
        );
        let sub = blend_pixel(
            c(0.6, 0.2, 0.8),
            c(0.2, 0.5, 0.3),
            BlendMode::Subtract,
            false,
        );
        assert!(approx(sub.r, 0.4) && approx(sub.g, 0.0) && approx(sub.b, 0.5));
        let div = blend_pixel(c(0.4, 0.8, 0.2), c(0.8, 0.4, 0.0), BlendMode::Divide, false);
        assert!(approx(div.r, 0.5) && approx(div.g, 1.0) && approx(div.b, 1.0));
    }

    #[test]
    fn component_hsl_modes_preserve_target_luma_and_sat() {
        let d = c(0.2, 0.6, 0.4);
        let s = c(0.9, 0.2, 0.3);

        let col = blend_pixel(d, s, BlendMode::Color, false);
        assert!((lum((col.r, col.g, col.b)) - lum((d.r, d.g, d.b))).abs() < 1e-3);

        let luma_blend = blend_pixel(d, s, BlendMode::Luminosity, false);
        assert!(
            (lum((luma_blend.r, luma_blend.g, luma_blend.b)) - lum((s.r, s.g, s.b))).abs() < 1e-3
        );

        let hue_blend = blend_pixel(d, s, BlendMode::Hue, false);
        assert!((lum((hue_blend.r, hue_blend.g, hue_blend.b)) - lum((d.r, d.g, d.b))).abs() < 1e-3);

        let sat_blend = blend_pixel(d, s, BlendMode::Saturation, false);
        assert!((lum((sat_blend.r, sat_blend.g, sat_blend.b)) - lum((d.r, d.g, d.b))).abs() < 1e-3);
    }
}
