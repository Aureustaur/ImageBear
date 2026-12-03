//! Non-destructive Layer Styles (Blending Options) and Blend If knockout settings.

use serde::{Deserialize, Serialize};

use crate::blend::BlendMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrokePosition {
    Outside,
    Inside,
    Center,
}

impl StrokePosition {
    pub const ALL: [Self; 3] = [Self::Outside, Self::Inside, Self::Center];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Outside => "Outside",
            Self::Inside => "Inside",
            Self::Center => "Center",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BevelDirection {
    Up,
    Down,
}

impl BevelDirection {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Up => "Up",
            Self::Down => "Down",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DropShadowStyle {
    pub enabled: bool,
    pub color: [u8; 4],
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub angle_deg: f32,
    pub distance: f32,
    pub spread: f32,
    pub size: f32,
}

impl Default for DropShadowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [0, 0, 0, 255],
            blend_mode: BlendMode::Multiply,
            opacity: 0.75,
            angle_deg: 120.0,
            distance: 6.0,
            spread: 0.0,
            size: 8.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct InnerShadowStyle {
    pub enabled: bool,
    pub color: [u8; 4],
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub angle_deg: f32,
    pub distance: f32,
    pub choke: f32,
    pub size: f32,
}

impl Default for InnerShadowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [0, 0, 0, 255],
            blend_mode: BlendMode::Multiply,
            opacity: 0.65,
            angle_deg: 120.0,
            distance: 4.0,
            choke: 0.0,
            size: 6.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OuterGlowStyle {
    pub enabled: bool,
    pub color: [u8; 4],
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub spread: f32,
    pub size: f32,
    pub noise: f32,
}

impl Default for OuterGlowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [255, 255, 190, 255],
            blend_mode: BlendMode::Screen,
            opacity: 0.75,
            spread: 0.0,
            size: 10.0,
            noise: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct InnerGlowStyle {
    pub enabled: bool,
    pub color: [u8; 4],
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub choke: f32,
    pub size: f32,
    pub noise: f32,
}

impl Default for InnerGlowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [255, 255, 190, 255],
            blend_mode: BlendMode::Screen,
            opacity: 0.65,
            choke: 0.0,
            size: 8.0,
            noise: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrokeStyle {
    pub enabled: bool,
    pub size: f32,
    pub position: StrokePosition,
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub color: [u8; 4],
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            size: 3.0,
            position: StrokePosition::Outside,
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            color: [0, 0, 0, 255],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorOverlayStyle {
    pub enabled: bool,
    pub color: [u8; 4],
    pub blend_mode: BlendMode,
    pub opacity: f32,
}

impl Default for ColorOverlayStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [255, 0, 0, 255],
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientOverlayStyle {
    pub enabled: bool,
    pub start_color: [u8; 4],
    pub end_color: [u8; 4],
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub angle_deg: f32,
}

impl Default for GradientOverlayStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            start_color: [0, 0, 0, 255],
            end_color: [255, 255, 255, 255],
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            angle_deg: 90.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BevelEmbossStyle {
    pub enabled: bool,
    pub depth: f32,
    pub direction: BevelDirection,
    pub size: f32,
    pub soften: f32,
    pub angle_deg: f32,
    pub highlight_color: [u8; 4],
    pub highlight_mode: BlendMode,
    pub highlight_opacity: f32,
    pub shadow_color: [u8; 4],
    pub shadow_mode: BlendMode,
    pub shadow_opacity: f32,
}

impl Default for BevelEmbossStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            depth: 1.0,
            direction: BevelDirection::Up,
            size: 5.0,
            soften: 0.0,
            angle_deg: 120.0,
            highlight_color: [255, 255, 255, 255],
            highlight_mode: BlendMode::Screen,
            highlight_opacity: 0.75,
            shadow_color: [0, 0, 0, 255],
            shadow_mode: BlendMode::Multiply,
            shadow_opacity: 0.75,
        }
    }
}

/// CS6 "Blend If" luma range sliders for This Layer and Underlying Layer,
/// supporting `Alt`-split feathering ranges (`[black_lo..black_hi]` and `[white_lo..white_hi]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlendIfSettings {
    pub this_black_lo: u8,
    pub this_black_hi: u8,
    pub this_white_lo: u8,
    pub this_white_hi: u8,
    pub under_black_lo: u8,
    pub under_black_hi: u8,
    pub under_white_lo: u8,
    pub under_white_hi: u8,
}

impl Default for BlendIfSettings {
    fn default() -> Self {
        Self {
            this_black_lo: 0,
            this_black_hi: 0,
            this_white_lo: 255,
            this_white_hi: 255,
            under_black_lo: 0,
            under_black_hi: 0,
            under_white_lo: 255,
            under_white_hi: 255,
        }
    }
}

impl BlendIfSettings {
    pub fn is_active(&self) -> bool {
        *self != Self::default()
    }

    #[inline]
    fn range_factor(v: f32, black_lo: u8, black_hi: u8, white_lo: u8, white_hi: u8) -> f32 {
        let bl = black_lo as f32 / 255.0;
        let bh = (black_hi.max(black_lo)) as f32 / 255.0;
        let wl = (white_lo.min(white_hi)) as f32 / 255.0;
        let wh = white_hi as f32 / 255.0;

        let black_pass = if v <= bl {
            if bl <= 0.0 { 1.0 } else { 0.0 }
        } else if v >= bh {
            1.0
        } else {
            ((v - bl) / (bh - bl).max(1e-5)).clamp(0.0, 1.0)
        };

        let white_pass = if v >= wh {
            if wh >= 1.0 { 1.0 } else { 0.0 }
        } else if v <= wl {
            1.0
        } else {
            ((wh - v) / (wh - wl).max(1e-5)).clamp(0.0, 1.0)
        };

        (black_pass * white_pass).clamp(0.0, 1.0)
    }

    /// Evaluates Blend If opacity factor (`0.0..=1.0`) given `src_luma` and `dst_luma` in `0.0..=1.0`.
    #[inline]
    pub fn eval_factor(&self, src_luma: f32, dst_luma: f32) -> f32 {
        if !self.is_active() {
            return 1.0;
        }
        let this_f = Self::range_factor(
            src_luma,
            self.this_black_lo,
            self.this_black_hi,
            self.this_white_lo,
            self.this_white_hi,
        );
        let under_f = Self::range_factor(
            dst_luma,
            self.under_black_lo,
            self.under_black_hi,
            self.under_white_lo,
            self.under_white_hi,
        );
        this_f * under_f
    }
}

fn default_true() -> bool {
    true
}

/// Complete non-destructive CS6 Layer Styles stack.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayerStyles {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub drop_shadow: DropShadowStyle,
    pub inner_shadow: InnerShadowStyle,
    pub outer_glow: OuterGlowStyle,
    pub inner_glow: InnerGlowStyle,
    pub stroke: StrokeStyle,
    pub color_overlay: ColorOverlayStyle,
    pub gradient_overlay: GradientOverlayStyle,
    pub bevel_emboss: BevelEmbossStyle,
    pub blend_if: BlendIfSettings,
}

impl Default for LayerStyles {
    fn default() -> Self {
        Self {
            enabled: true,
            drop_shadow: DropShadowStyle::default(),
            inner_shadow: InnerShadowStyle::default(),
            outer_glow: OuterGlowStyle::default(),
            inner_glow: InnerGlowStyle::default(),
            stroke: StrokeStyle::default(),
            color_overlay: ColorOverlayStyle::default(),
            gradient_overlay: GradientOverlayStyle::default(),
            bevel_emboss: BevelEmbossStyle::default(),
            blend_if: BlendIfSettings::default(),
        }
    }
}

impl LayerStyles {
    /// True if master styles switch is enabled and at least one layer effect is active.
    pub fn has_any_effect(&self) -> bool {
        self.enabled
            && (self.drop_shadow.enabled
                || self.inner_shadow.enabled
                || self.outer_glow.enabled
                || self.inner_glow.enabled
                || self.stroke.enabled
                || self.color_overlay.enabled
                || self.gradient_overlay.enabled
                || self.bevel_emboss.enabled)
    }

    /// Maximum pixel radius outside a layer's pixels needed to render outer effects cleanly.
    pub fn max_outset_px(&self) -> i32 {
        if !self.enabled {
            return 0;
        }
        let mut r = 0_i32;
        if self.drop_shadow.enabled {
            r = r
                .max((self.drop_shadow.distance.abs() + self.drop_shadow.size + 4.0).ceil() as i32);
        }
        if self.outer_glow.enabled {
            r = r.max((self.outer_glow.size + 4.0).ceil() as i32);
        }
        if self.inner_shadow.enabled {
            r = r.max(
                (self.inner_shadow.distance.abs() + self.inner_shadow.size + 2.0).ceil() as i32,
            );
        }
        if self.inner_glow.enabled {
            r = r.max((self.inner_glow.size + 2.0).ceil() as i32);
        }
        if self.bevel_emboss.enabled {
            r = r.max((self.bevel_emboss.size + self.bevel_emboss.soften + 3.0).ceil() as i32);
        }
        if self.stroke.enabled {
            let s = match self.stroke.position {
                StrokePosition::Outside => self.stroke.size,
                StrokePosition::Center => self.stroke.size * 0.5,
                StrokePosition::Inside => 0.0,
            };
            r = r.max((s + 2.0).ceil() as i32);
        }
        r.clamp(0, 48)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_if_knockout_and_feathering() {
        let mut bif = BlendIfSettings::default();
        assert!(!bif.is_active());
        assert_eq!(bif.eval_factor(0.0, 0.5), 1.0);

        // Split white knockout on This Layer: opaque below 120, feather 120..200, hidden >= 200
        bif.this_white_lo = 120;
        bif.this_white_hi = 200;
        assert!(bif.is_active());
        assert_eq!(bif.eval_factor(0.2, 0.5), 1.0);
        let mid = bif.eval_factor(160.0 / 255.0, 0.5);
        assert!(mid > 0.4 && mid < 0.6, "mid feather {mid}");
        assert_eq!(bif.eval_factor(220.0 / 255.0, 0.5), 0.0);
    }
}
