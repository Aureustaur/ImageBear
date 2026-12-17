//! Deterministic editing tools and tool settings.

pub mod fill;
pub mod retouch;
pub mod stroke;

pub use fill::{
    FillToolMode, GradientSettings, GradientType, apply_gradient, apply_paint_bucket,
    apply_smart_fill,
};
pub use retouch::{
    CloneSession, CloneStampSettings, DodgeBurnSession, DodgeBurnSettings, ExposureMode,
    EyedropperSampleSize, EyedropperSettings, FilterBrushMode, FilterBrushSession,
    FilterBrushSettings, HealingMode, HealingSession, HealingSettings, ToneRange, apply_patch_tool,
    poisson_blend_patch,
};
pub use stroke::{
    BUILTIN_BRUSH_PRESETS, BackgroundEraserLimits, BackgroundEraserSampling,
    BackgroundEraserSettings, BrushPreset, BrushSettings, BrushTipShape, EraserMode,
    EraserSettings, PencilSettings, PressureSettings, StrokeMode, StrokeSession, dab_falloff,
};

/// Clamps a user-set brush value into `min..=max`; NaN or an infinity (a cleared numeric field)
/// falls back to `fallback`, so no stroke or retouch math can inherit a poisoned value.
#[inline]
pub(crate) fn clamp_finite(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum VectorShapeKind {
    Rectangle,
    RoundedRect,
    Ellipse,
    Polygon,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VectorShapeSettings {
    pub kind: VectorShapeKind,
    pub corner_radius: f32,
    pub polygon_sides: u32,
    pub has_fill: bool,
    pub has_stroke: bool,
    pub stroke_width: f32,
}

impl Default for VectorShapeSettings {
    fn default() -> Self {
        Self {
            kind: VectorShapeKind::Rectangle,
            corner_radius: 16.0,
            polygon_sides: 5,
            has_fill: true,
            has_stroke: true,
            stroke_width: 3.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PenSettings {
    pub has_fill: bool,
    pub has_stroke: bool,
    pub stroke_width: f32,
}

impl Default for PenSettings {
    fn default() -> Self {
        Self {
            has_fill: false,
            has_stroke: true,
            stroke_width: 3.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PathSelectMode {
    Direct,
    Path,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PathSelectSettings {
    pub mode: PathSelectMode,
}

impl Default for PathSelectSettings {
    fn default() -> Self {
        Self {
            mode: PathSelectMode::Direct,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TypeToolSettings {
    pub font_family: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
}

impl Default for TypeToolSettings {
    fn default() -> Self {
        Self {
            font_family: "Sans-Serif".to_string(),
            font_size: 48.0,
            bold: false,
            italic: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CropAspect {
    Free,
    Ratio1x1,
    Ratio4x3,
    Ratio16x9,
}

impl CropAspect {
    pub const ALL: [Self; 4] = [Self::Free, Self::Ratio1x1, Self::Ratio4x3, Self::Ratio16x9];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Free => "Unconstrained",
            Self::Ratio1x1 => "1:1 (Square)",
            Self::Ratio4x3 => "4:3",
            Self::Ratio16x9 => "16:9",
        }
    }

    pub const fn ratio(self) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Ratio1x1 => Some(1.0),
            Self::Ratio4x3 => Some(4.0 / 3.0),
            Self::Ratio16x9 => Some(16.0 / 9.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CropSettings {
    pub aspect: CropAspect,
    pub delete_cropped_pixels: bool,
    /// Exact crop size in pixels (crop W/H fields). When set, it wins over `aspect`.
    /// Session-only: typing a size must never leak into the next launch.
    #[serde(skip)]
    pub target_size: Option<(u32, u32)>,
    /// Straighten angle in degrees. Positive values rotate the image clockwise around the crop
    /// center before the crop rectangle is extracted.
    pub angle: f32,
    /// Keep the exact crop width and height proportional when either one changes.
    #[serde(default)]
    pub lock_ratio: bool,
}

impl Default for CropSettings {
    fn default() -> Self {
        Self {
            aspect: CropAspect::Free,
            delete_cropped_pixels: true,
            target_size: None,
            angle: 0.0,
            lock_ratio: false,
        }
    }
}

/// Tools shown in the vertical tool strip. Pencil and Background Eraser are sub-tools of
/// Brush and Eraser, reached through their flyouts or Shift+B / Shift+E.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolId {
    Move,
    Marquee,
    Lasso,
    MagicWand,
    Crop,
    Eyedropper,
    SpotHealing,
    Brush,
    CloneStamp,
    Eraser,
    Pencil,
    BackgroundEraser,
    Gradient,
    BlurSharpen,
    DodgeBurn,
    Pen,
    Type,
    PathSelection,
    VectorShape,
    Hand,
    Zoom,
}

impl ToolId {
    pub const ALL: [Self; 19] = [
        Self::Move,
        Self::Marquee,
        Self::Lasso,
        Self::MagicWand,
        Self::Crop,
        Self::Eyedropper,
        Self::SpotHealing,
        Self::Brush,
        Self::CloneStamp,
        Self::Eraser,
        Self::Gradient,
        Self::BlurSharpen,
        Self::DodgeBurn,
        Self::Pen,
        Self::Type,
        Self::PathSelection,
        Self::VectorShape,
        Self::Hand,
        Self::Zoom,
    ];

    /// Stable identifier used by the persisted settings file.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Marquee => "marquee",
            Self::Lasso => "lasso",
            Self::MagicWand => "magic_wand",
            Self::Crop => "crop",
            Self::Eyedropper => "eyedropper",
            Self::SpotHealing => "spot_healing",
            Self::Brush => "brush",
            Self::CloneStamp => "clone_stamp",
            Self::Eraser => "eraser",
            Self::Pencil => "pencil",
            Self::BackgroundEraser => "background_eraser",
            Self::Gradient => "gradient",
            Self::BlurSharpen => "blur_sharpen",
            Self::DodgeBurn => "dodge_burn",
            Self::Pen => "pen",
            Self::Type => "type",
            Self::PathSelection => "path_selection",
            Self::VectorShape => "vector_shape",
            Self::Hand => "hand",
            Self::Zoom => "zoom",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.to_ascii_lowercase();
        Some(match key.as_str() {
            "move" => Self::Move,
            "marquee" => Self::Marquee,
            "lasso" => Self::Lasso,
            "magic_wand" => Self::MagicWand,
            "crop" => Self::Crop,
            "eyedropper" => Self::Eyedropper,
            "spot_healing" => Self::SpotHealing,
            "brush" => Self::Brush,
            "clone_stamp" => Self::CloneStamp,
            "eraser" => Self::Eraser,
            "pencil" => Self::Pencil,
            "background_eraser" => Self::BackgroundEraser,
            "gradient" => Self::Gradient,
            "blur_sharpen" => Self::BlurSharpen,
            "dodge_burn" => Self::DodgeBurn,
            "pen" => Self::Pen,
            "type" => Self::Type,
            "path_selection" => Self::PathSelection,
            "vector_shape" => Self::VectorShape,
            "hand" => Self::Hand,
            "zoom" => Self::Zoom,
            _ => return None,
        })
    }

    pub const fn is_implemented(self) -> bool {
        matches!(
            self,
            Self::Move
                | Self::Marquee
                | Self::Lasso
                | Self::MagicWand
                | Self::Crop
                | Self::Eyedropper
                | Self::SpotHealing
                | Self::Brush
                | Self::CloneStamp
                | Self::Eraser
                | Self::Pencil
                | Self::BackgroundEraser
                | Self::Gradient
                | Self::BlurSharpen
                | Self::DodgeBurn
                | Self::Pen
                | Self::Type
                | Self::PathSelection
                | Self::VectorShape
                | Self::Hand
                | Self::Zoom
        )
    }

    pub const fn short_code(self) -> &'static str {
        match self {
            Self::Move => "MV",
            Self::Marquee => "MQ",
            Self::Lasso => "LS",
            Self::MagicWand => "MW",
            Self::Crop => "CR",
            Self::Eyedropper => "ED",
            Self::SpotHealing => "HL",
            Self::Brush => "BR",
            Self::CloneStamp => "CL",
            Self::Eraser => "ER",
            Self::Pencil => "PC",
            Self::BackgroundEraser => "BE",
            Self::Gradient => "GR",
            Self::BlurSharpen => "BL",
            Self::DodgeBurn => "DB",
            Self::Pen => "PN",
            Self::Type => "TX",
            Self::PathSelection => "PA",
            Self::VectorShape => "SH",
            Self::Hand => "HD",
            Self::Zoom => "ZM",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Move => "Move Tool (V)",
            Self::Marquee => "Marquee Tool (M)",
            Self::Lasso => "Lasso Tool (L)",
            Self::MagicWand => "Magic Wand (W)",
            Self::Crop => "Crop Tool (C)",
            Self::Eyedropper => "Eyedropper (I)",
            Self::SpotHealing => "Healing / Patch (J)",
            Self::Brush => "Brush Tool (B / Shift+B for Pencil)",
            Self::CloneStamp => "Clone Stamp (S)",
            Self::Eraser => "Eraser Tool (E / Shift+E for Background Eraser)",
            Self::Pencil => "Pencil Tool (Shift+B)",
            Self::BackgroundEraser => "Background Eraser (Shift+E)",
            Self::Gradient => "Paint Bucket / Gradient (G)",
            Self::BlurSharpen => "Blur / Sharpen / Smudge (R)",
            Self::DodgeBurn => "Dodge / Burn / Sponge (O)",
            Self::Pen => "Pen Tool (P)",
            Self::Type => "Horizontal Type (T)",
            Self::PathSelection => "Path Selection (A)",
            Self::VectorShape => "Vector Shape (U)",
            Self::Hand => "Hand Tool (H / Space)",
            Self::Zoom => "Zoom Tool (Z)",
        }
    }
}

#[cfg(test)]
mod crop_settings_tests {
    use super::CropSettings;

    #[test]
    fn typed_crop_target_size_is_not_persisted() {
        let crop = CropSettings {
            target_size: Some((1, 1)),
            ..CropSettings::default()
        };
        let json = serde_json::to_string(&crop).expect("serialize crop settings");
        assert!(!json.contains("target_size"));

        let loaded: CropSettings = serde_json::from_str(
            r#"{"aspect":"Free","delete_cropped_pixels":true,"target_size":[1,1],"angle":0.0,"lock_ratio":true}"#,
        )
        .expect("deserialize old crop settings");
        assert_eq!(loaded.target_size, None);
        assert!(loaded.lock_ratio);
    }
}
