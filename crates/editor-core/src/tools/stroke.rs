//! Deterministic Brush & Eraser stroke engine for raster layers and layer masks.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::blend::{BlendMode, blend_pixel_at};
use crate::color::{ColorF32, ColorRgba8};
use crate::document::CanvasDoc;
use crate::history::{HistoryAction, HistoryEntry, LayerMaskDiff, LayerTileDiff};
use crate::layer::LayerId;
use crate::selection::{SelectionMask, composite_doc_rect};
use crate::tile::{MaskTile, PixelRect, TILE_PIXELS, TILE_SIZE, Tile, TileCoord};

use super::clamp_finite;

/// Brush tip geometry & texture style for brush presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BrushTipShape {
    Round,
    Square,
    Chalk,
    Charcoal,
    Spatter,
    WetEdge,
    Bristle,
    Halftone,
}

impl BrushTipShape {
    pub const ALL: [Self; 8] = [
        Self::Round,
        Self::Square,
        Self::Chalk,
        Self::Charcoal,
        Self::Spatter,
        Self::WetEdge,
        Self::Bristle,
        Self::Halftone,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Round => "Round",
            Self::Square => "Square",
            Self::Chalk => "Chalk",
            Self::Charcoal => "Charcoal",
            Self::Spatter => "Spatter",
            Self::WetEdge => "Wet Edge",
            Self::Bristle => "Bristle",
            Self::Halftone => "Halftone",
        }
    }
}

fn default_curl() -> f32 {
    1.0
}

fn default_hair_count() -> u32 {
    7
}

fn default_strand_length() -> f32 {
    1.0
}

fn default_taper() -> f32 {
    1.0
}

fn default_hair_coverage() -> f32 {
    0.7
}

/// Parameters controlling the Brush tool.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BrushSettings {
    pub diameter: f32,
    /// `0.0` = soft radial falloff, `1.0` = crisp edge.
    pub hardness: f32,
    /// Per-stroke alpha ceiling (`0.0..=1.0`).
    pub opacity: f32,
    /// Per-dab alpha buildup rate (`0.0..=1.0`).
    pub flow: f32,
    /// Step spacing as a fraction of diameter (e.g., `0.15` = 15%).
    pub spacing: f32,
    /// Tip geometry / texture style.
    pub tip_shape: BrushTipShape,
    /// Minor/major axis ratio (`0.05..=1.0`).
    pub roundness: f32,
    /// Tip rotation angle in degrees (`-180.0..=180.0`).
    pub angle_deg: f32,
    /// Deterministic positional scatter orthogonal/radial (`0.0..=1.0`).
    pub scatter: f32,
    /// Surface grain modulation for Chalk/Charcoal/Spatter (`0.0..=1.0`).
    pub texture_strength: f32,
    /// How far the hairs of a Bristle tip bow as the stroke travels (`0.0` = dead straight).
    #[serde(default = "default_curl")]
    pub curl: f32,
    /// How many hairs a Bristle tip splits into across its width.
    #[serde(default = "default_hair_count")]
    pub hair_count: u32,
    /// Multiplier on how far each hair runs before it breaks.
    #[serde(default = "default_strand_length")]
    pub strand_length: f32,
    /// Multiplier on how long the Bristle tip takes to reach full width at the start of a stroke,
    /// and to fade out past its end. `1.0` is the stock fade, `0.0` starts and stops square.
    #[serde(default = "default_taper")]
    pub taper: f32,
    /// How much of its cell across the tip each hair fills, as a fraction: `0.7` leaves a gap
    /// between neighbours, `1.0` closes it, above that the hairs overlap into a solid band.
    #[serde(default = "default_hair_coverage")]
    pub hair_coverage: f32,
    /// Direction the hairs run, in degrees, or `None` to follow the stroke. A fixed angle is
    /// anchored to the page, so fur grain stays put however the stroke wanders.
    #[serde(default)]
    pub hair_angle_deg: Option<f32>,
    /// Cursor position exponential smoothing (`0.0..=1.0`).
    pub smoothing: f32,
    /// Active painting blend mode (`Normal`, `Multiply`, `Screen`, etc.).
    pub blend_mode: BlendMode,
    /// How much colour the brush picks up from the canvas as it travels and carries into the
    /// paint (`0.0` = pure brush colour, `1.0` = the paint is mostly what it just crossed).
    #[serde(default)]
    pub wet_mix: f32,
}

impl BrushSettings {
    pub const DEFAULT_INIT: Self = Self {
        diameter: 24.0,
        hardness: 0.8,
        opacity: 1.0,
        flow: 1.0,
        spacing: 0.15,
        tip_shape: BrushTipShape::Round,
        roundness: 1.0,
        angle_deg: 0.0,
        scatter: 0.0,
        texture_strength: 0.0,
        smoothing: 0.0,
        blend_mode: BlendMode::Normal,
        wet_mix: 0.0,
        curl: 1.0,
        hair_count: 7,
        strand_length: 1.0,
        taper: 1.0,
        hair_coverage: 0.7,
        hair_angle_deg: None,
    };

    /// The values the stroke engine can safely use, whatever the caller supplied: the options bar,
    /// a preset, a shortcut, or a hand-built settings struct.
    pub fn sanitized(self) -> Self {
        Self {
            diameter: clamp_finite(self.diameter, 1.0, 5000.0, Self::DEFAULT_INIT.diameter),
            hardness: clamp_finite(self.hardness, 0.0, 1.0, Self::DEFAULT_INIT.hardness),
            opacity: clamp_finite(self.opacity, 0.0, 1.0, 1.0),
            flow: clamp_finite(self.flow, 0.0, 1.0, 1.0),
            spacing: clamp_finite(self.spacing, 0.01, 4.0, Self::DEFAULT_INIT.spacing),
            roundness: clamp_finite(self.roundness, 0.05, 1.0, 1.0),
            angle_deg: if self.angle_deg.is_finite() {
                self.angle_deg
            } else {
                0.0
            },
            scatter: clamp_finite(self.scatter, 0.0, 1.0, 0.0),
            texture_strength: clamp_finite(self.texture_strength, 0.0, 1.0, 0.0),
            smoothing: clamp_finite(self.smoothing, 0.0, 0.92, 0.0),
            wet_mix: clamp_finite(self.wet_mix, 0.0, 1.0, 0.0),
            curl: clamp_finite(self.curl, 0.0, 1.0, 1.0),
            hair_count: self.hair_count.clamp(1, 64),
            strand_length: clamp_finite(self.strand_length, 0.1, 4.0, 1.0),
            taper: clamp_finite(self.taper, 0.0, 3.0, 1.0),
            hair_coverage: clamp_finite(self.hair_coverage, 0.05, 1.5, 0.7),
            hair_angle_deg: self
                .hair_angle_deg
                .filter(|a| a.is_finite())
                .map(|a| a.rem_euclid(180.0)),
            ..self
        }
    }
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self::DEFAULT_INIT
    }
}

/// Named brush preset with category and full brush settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushPreset {
    pub name: &'static str,
    pub category: &'static str,
    pub settings: BrushSettings,
}

/// Built-in named brush presets.
pub const BUILTIN_BRUSH_PRESETS: &[BrushPreset] = &[
    BrushPreset {
        name: "Hard Round",
        category: "General",
        settings: BrushSettings {
            diameter: 24.0,
            hardness: 1.0,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Soft Round",
        category: "General",
        settings: BrushSettings {
            diameter: 36.0,
            hardness: 0.0,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Soft Round Pressure",
        category: "General",
        settings: BrushSettings {
            diameter: 28.0,
            hardness: 0.25,
            flow: 0.45,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Airbrush Soft",
        category: "General",
        settings: BrushSettings {
            diameter: 64.0,
            hardness: 0.0,
            opacity: 0.75,
            flow: 0.20,
            spacing: 0.08,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Hard Mechanical",
        category: "General",
        settings: BrushSettings {
            diameter: 12.0,
            hardness: 1.0,
            spacing: 0.10,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Flat Calligraphic 45°",
        category: "Calligraphy",
        settings: BrushSettings {
            diameter: 28.0,
            hardness: 0.95,
            roundness: 0.28,
            angle_deg: 45.0,
            spacing: 0.08,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Chisel Marker",
        category: "Calligraphy",
        settings: BrushSettings {
            diameter: 32.0,
            hardness: 0.90,
            opacity: 0.85,
            roundness: 0.35,
            angle_deg: -30.0,
            spacing: 0.10,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Chalk Dry Texture",
        category: "Dry Media",
        settings: BrushSettings {
            diameter: 34.0,
            hardness: 0.75,
            tip_shape: BrushTipShape::Chalk,
            texture_strength: 0.70,
            spacing: 0.18,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Charcoal Grain",
        category: "Dry Media",
        settings: BrushSettings {
            diameter: 40.0,
            hardness: 0.65,
            tip_shape: BrushTipShape::Charcoal,
            roundness: 0.75,
            angle_deg: 20.0,
            texture_strength: 0.85,
            spacing: 0.20,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Spatter Stipple",
        category: "Special",
        settings: BrushSettings {
            diameter: 38.0,
            hardness: 0.85,
            tip_shape: BrushTipShape::Spatter,
            scatter: 0.65,
            spacing: 0.35,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Watercolor Wet Edge",
        category: "Wet Media",
        settings: BrushSettings {
            diameter: 44.0,
            hardness: 0.40,
            opacity: 0.60,
            flow: 0.45,
            tip_shape: BrushTipShape::WetEdge,
            spacing: 0.14,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Wet Blend",
        category: "Wet Media",
        settings: BrushSettings {
            diameter: 42.0,
            hardness: 0.35,
            opacity: 0.85,
            flow: 0.55,
            spacing: 0.10,
            wet_mix: 0.6,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Pixel Square (1px)",
        category: "Pixel",
        settings: BrushSettings {
            diameter: 1.0,
            hardness: 1.0,
            tip_shape: BrushTipShape::Square,
            spacing: 0.05,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Fine Fur",
        category: "Fur & Scales",
        settings: BrushSettings {
            diameter: 22.0,
            hardness: 0.85,
            opacity: 0.47,
            flow: 0.47,
            spacing: 0.03,
            tip_shape: BrushTipShape::Bristle,
            roundness: 0.85,
            scatter: 0.05,
            texture_strength: 0.15,
            curl: 0.50,
            hair_count: 11,
            strand_length: 1.10,
            taper: 0.60,
            smoothing: 0.15,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Long Fur",
        category: "Fur & Scales",
        settings: BrushSettings {
            diameter: 76.0,
            hardness: 0.55,
            opacity: 0.45,
            flow: 0.32,
            spacing: 0.03,
            tip_shape: BrushTipShape::Bristle,
            roundness: 0.60,
            scatter: 0.30,
            texture_strength: 0.40,
            curl: 1.0,
            hair_count: 7,
            strand_length: 1.35,
            taper: 0.85,
            smoothing: 0.55,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Fluff",
        category: "Fur & Scales",
        settings: BrushSettings {
            diameter: 64.0,
            hardness: 0.50,
            opacity: 0.53,
            flow: 0.36,
            spacing: 0.06,
            tip_shape: BrushTipShape::Bristle,
            roundness: 0.90,
            scatter: 0.50,
            texture_strength: 0.35,
            curl: 1.0,
            hair_count: 9,
            strand_length: 1.20,
            smoothing: 0.30,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Inking Pen",
        category: "Manga",
        settings: BrushSettings {
            diameter: 6.0,
            hardness: 1.0,
            spacing: 0.02,
            smoothing: 0.25,
            blend_mode: BlendMode::Multiply,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Screentone",
        category: "Manga",
        settings: BrushSettings {
            diameter: 30.0,
            hardness: 0.50,
            opacity: 0.85,
            flow: 0.90,
            spacing: 0.35,
            tip_shape: BrushTipShape::Halftone,
            smoothing: 0.20,
            blend_mode: BlendMode::Multiply,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Speed Lines",
        category: "Manga",
        settings: BrushSettings {
            diameter: 10.0,
            hardness: 1.0,
            spacing: 0.01,
            tip_shape: BrushTipShape::Square,
            roundness: 0.35,
            smoothing: 0.60,
            blend_mode: BlendMode::Multiply,
            ..BrushSettings::DEFAULT_INIT
        },
    },
    BrushPreset {
        name: "Cross Hatch",
        category: "Manga",
        settings: BrushSettings {
            diameter: 8.0,
            hardness: 0.95,
            opacity: 0.34,
            flow: 0.33,
            spacing: 0.03,
            tip_shape: BrushTipShape::Bristle,
            roundness: 0.40,
            angle_deg: 40.0,
            texture_strength: 0.30,
            curl: 0.0,
            strand_length: 1.6,
            taper: 0.2,
            hair_coverage: 1.0,
            blend_mode: BlendMode::Multiply,
            ..BrushSettings::DEFAULT_INIT
        },
    },
];

/// Eraser dab shape / behavior mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EraserMode {
    Brush,
    Block,
}

/// Parameters controlling the Eraser tool.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EraserSettings {
    pub mode: EraserMode,
    pub diameter: f32,
    pub hardness: f32,
    pub opacity: f32,
    pub flow: f32,
    pub spacing: f32,
}

impl Default for EraserSettings {
    fn default() -> Self {
        Self {
            mode: EraserMode::Brush,
            diameter: 28.0,
            hardness: 0.85,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.15,
        }
    }
}

/// Parameters controlling the Pencil tool. The pencil uses hard, aliased dabs.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PencilSettings {
    pub diameter: f32,
    pub opacity: f32,
    pub flow: f32,
    pub spacing: f32,
}

impl PencilSettings {
    /// Converts the pencil controls into the shared stroke engine settings.
    pub fn as_brush(self) -> BrushSettings {
        BrushSettings {
            diameter: self.diameter,
            hardness: 1.0,
            opacity: self.opacity,
            flow: self.flow,
            spacing: self.spacing,
            tip_shape: BrushTipShape::Square,
            ..BrushSettings::DEFAULT_INIT
        }
    }
}

impl Default for PencilSettings {
    fn default() -> Self {
        Self {
            diameter: 4.0,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.10,
        }
    }
}

/// How the Background Eraser chooses the color it removes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BackgroundEraserSampling {
    Continuous,
    Once,
    BackgroundSwatch,
}

impl BackgroundEraserSampling {
    pub const ALL: [Self; 3] = [Self::Continuous, Self::Once, Self::BackgroundSwatch];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Continuous => "Continuous",
            Self::Once => "Once",
            Self::BackgroundSwatch => "Background Swatch",
        }
    }
}

/// Which matching pixels the Background Eraser may remove.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BackgroundEraserLimits {
    Contiguous,
    Discontiguous,
    FindEdges,
}

impl BackgroundEraserLimits {
    pub const ALL: [Self; 3] = [Self::Contiguous, Self::Discontiguous, Self::FindEdges];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Contiguous => "Contiguous",
            Self::Discontiguous => "Discontiguous",
            Self::FindEdges => "Find Edges",
        }
    }
}

/// Parameters controlling the Background Eraser tool.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BackgroundEraserSettings {
    pub diameter: f32,
    pub hardness: f32,
    pub tolerance: u8,
    pub sampling: BackgroundEraserSampling,
    pub limits: BackgroundEraserLimits,
    pub opacity: f32,
    pub flow: f32,
    pub spacing: f32,
}

impl BackgroundEraserSettings {
    pub fn as_brush(self) -> BrushSettings {
        BrushSettings {
            diameter: self.diameter,
            hardness: self.hardness,
            opacity: self.opacity,
            flow: self.flow,
            spacing: self.spacing,
            ..BrushSettings::DEFAULT_INIT
        }
    }
}

impl Default for BackgroundEraserSettings {
    fn default() -> Self {
        Self {
            diameter: 30.0,
            hardness: 0.85,
            tolerance: 32,
            sampling: BackgroundEraserSampling::Continuous,
            limits: BackgroundEraserLimits::Contiguous,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.15,
        }
    }
}

/// Which stroke properties respond to stylus pressure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PressureSettings {
    pub size: bool,
    pub opacity: bool,
}

impl PressureSettings {
    pub const DISABLED: Self = Self {
        size: false,
        opacity: false,
    };
}

impl Default for PressureSettings {
    fn default() -> Self {
        Self {
            size: true,
            opacity: false,
        }
    }
}

/// Active stroke tool mode (raster layer content or layer mask).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StrokeMode {
    Brush(ColorRgba8),
    Pencil(ColorRgba8),
    Eraser(EraserMode),
    BackgroundEraser(BackgroundEraserSettings),
    MaskBrush(u8),
    MaskPencil(u8),
    MaskEraser {
        mode: EraserMode,
        target_val: u8,
    },
    /// Quick Mask paint: writes brush coverage into the document selection. `erase` removes
    /// selection coverage instead of adding it.
    QuickMask {
        erase: bool,
    },
}

impl StrokeMode {
    #[inline]
    fn is_mask_mode(self) -> bool {
        matches!(
            self,
            Self::MaskBrush(_) | Self::MaskPencil(_) | Self::MaskEraser { .. }
        )
    }

    #[inline]
    fn is_block(self) -> bool {
        matches!(
            self,
            Self::Eraser(EraserMode::Block)
                | Self::MaskEraser {
                    mode: EraserMode::Block,
                    ..
                }
        )
    }

    #[inline]
    fn is_pencil(self) -> bool {
        matches!(self, Self::Pencil(_) | Self::MaskPencil(_))
    }

    #[inline]
    fn is_quick_mask(self) -> bool {
        matches!(self, Self::QuickMask { .. })
    }
}

/// Computes analytic smoothstep circular falloff at distance `dist` from center
/// for a brush of `radius` and `hardness` (`0.0..=1.0`).
#[inline]
pub fn dab_falloff(dist: f32, radius: f32, hardness: f32) -> f32 {
    if dist >= radius || radius <= 0.0 {
        return 0.0;
    }
    if radius <= 0.55 {
        return 1.0;
    }
    let h = hardness.clamp(0.0, 1.0);
    let inner = h * (radius - 0.5).max(0.0);
    if dist <= inner {
        return 1.0;
    }
    let span = (radius - inner).max(1e-4);
    let u = ((radius - dist) / span).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

fn color_matches_background(a: ColorRgba8, b: ColorRgba8, tolerance: u8) -> bool {
    let tol = tolerance as i32;
    (a.r as i32 - b.r as i32).abs() <= tol
        && (a.g as i32 - b.g as i32).abs() <= tol
        && (a.b as i32 - b.b as i32).abs() <= tol
}

/// Builds the per-dab mask used by the Background Eraser from the composited image, so layer
/// effects and colors above the active layer are included in the sampled colors.
fn background_erase_mask(
    doc: &CanvasDoc,
    dab: PixelRect,
    center: (f32, f32),
    target: ColorRgba8,
    tolerance: u8,
    limits: BackgroundEraserLimits,
) -> Vec<bool> {
    let w = dab.w as usize;
    let h = dab.h as usize;
    let composite = composite_doc_rect(doc, dab);
    if composite.len() < w * h * 4 {
        return vec![false; w * h];
    }
    let mut matches = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let color = ColorRgba8::from_rgba(
                composite[idx],
                composite[idx + 1],
                composite[idx + 2],
                composite[idx + 3],
            );
            if color_matches_background(color, target, tolerance) {
                matches[y * w + x] = true;
            }
        }
    }

    let mut out = vec![false; w * h];
    match limits {
        BackgroundEraserLimits::Discontiguous => out = matches,
        BackgroundEraserLimits::Contiguous => {
            let sx = (center.0.floor() as i32).clamp(dab.x, dab.right() - 1);
            let sy = (center.1.floor() as i32).clamp(dab.y, dab.bottom() - 1);
            let start = (sy - dab.y) as usize * w + (sx - dab.x) as usize;
            if matches[start] {
                let mut visited = vec![false; w * h];
                let mut queue = VecDeque::new();
                visited[start] = true;
                queue.push_back((sx - dab.x, sy - dab.y));
                while let Some((x, y)) = queue.pop_front() {
                    let idx = y as usize * w + x as usize;
                    out[idx] = true;
                    for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                        if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                            let nidx = ny as usize * w + nx as usize;
                            if !visited[nidx] && matches[nidx] {
                                visited[nidx] = true;
                                queue.push_back((nx, ny));
                            }
                        }
                    }
                }
            }
        }
        BackgroundEraserLimits::FindEdges => {
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let idx = y as usize * w + x as usize;
                    if !matches[idx] {
                        continue;
                    }
                    let is_edge = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                        .into_iter()
                        .any(|(nx, ny)| {
                            nx < 0
                                || ny < 0
                                || nx >= w as i32
                                || ny >= h as i32
                                || !matches[ny as usize * w + nx as usize]
                        });
                    out[idx] = !is_edge;
                }
            }
        }
    }
    out
}

/// Interactive single-stroke session capturing CoW before-tiles, per-pixel stroke
/// coverage, and committing one undoable `LayerTileDiff` or `LayerMaskDiff`.
pub struct StrokeSession {
    layer_id: LayerId,
    mode: StrokeMode,
    diameter: f32,
    hardness: f32,
    opacity: f32,
    flow: f32,
    spacing: f32,
    tip_shape: BrushTipShape,
    roundness: f32,
    angle_deg: f32,
    scatter: f32,
    texture_strength: f32,
    curl: f32,
    hair_count: u32,
    strand_length: f32,
    taper: f32,
    hair_coverage: f32,
    hair_axis: Option<(f32, f32)>,
    smoothing: f32,
    blend_mode: BlendMode,
    wet_mix: f32,
    wet_paint: ColorF32,
    pressure: f32,
    pressure_settings: PressureSettings,
    background_target: ColorRgba8,
    dab_index: u32,
    last_pos: (f32, f32),
    /// Unit direction of the stroke's last segment, so a bristle's hairs can run along it.
    travel_dir: (f32, f32),
    /// Distance painted so far, so a bristle can taper out of its first dab.
    stroke_length: f32,
    /// Dab size multiplier, below `1.0` only while a bristle stroke tapers off at its end.
    radius_scale: f32,
    /// Alpha multiplier for that same run of shrinking dabs.
    tail_fade: f32,
    distance_remainder: f32,
    before_tiles: HashMap<TileCoord, Option<Arc<Tile>>>,
    before_mask_tiles: HashMap<TileCoord, Option<Arc<MaskTile>>>,
    before_selection: Option<SelectionMask>,
    quick_mask_changed: bool,
    stroke_coverage: HashMap<TileCoord, Vec<f32>>,
    dab_scratch: Vec<f32>,
    dirty_bounds: PixelRect,
}

#[inline]
fn hash_u32_unit(seed: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    (x & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[inline]
fn hash_2d_unit(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(1_274_126_177);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65535.0
}

impl StrokeSession {
    /// Starts a stroke at document coordinates `pos` on `doc.active_layer_id`.
    pub fn begin(
        doc: &mut CanvasDoc,
        pos: (f32, f32),
        mode: StrokeMode,
        settings: BrushSettings,
    ) -> Option<Self> {
        Self::begin_with_pressure(doc, pos, mode, settings, 1.0, PressureSettings::DISABLED)
    }

    /// Starts a stroke with the current stylus pressure and dynamics choices.
    pub fn begin_with_pressure(
        doc: &mut CanvasDoc,
        pos: (f32, f32),
        mode: StrokeMode,
        settings: BrushSettings,
        pressure: f32,
        pressure_settings: PressureSettings,
    ) -> Option<Self> {
        let layer_id = doc.active_layer_id;
        if !mode.is_quick_mask() {
            let layer = doc.layer(layer_id)?;
            if mode.is_mask_mode() {
                layer.mask.as_ref()?;
            } else {
                layer.as_raster()?;
            }
        }

        let settings = settings.sanitized();
        let pressure = if pressure.is_finite() {
            pressure.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let background_target = match mode {
            StrokeMode::BackgroundEraser(bg) => match bg.sampling {
                BackgroundEraserSampling::BackgroundSwatch => doc.background,
                BackgroundEraserSampling::Continuous | BackgroundEraserSampling::Once => doc
                    .sample_composite_color(pos.0.floor() as i32, pos.1.floor() as i32, 0)
                    .unwrap_or(doc.background),
            },
            _ => ColorRgba8::BLACK,
        };
        let mut session = Self {
            layer_id,
            mode,
            diameter: settings.diameter,
            hardness: settings.hardness,
            opacity: settings.opacity,
            flow: settings.flow,
            spacing: settings.spacing,
            tip_shape: settings.tip_shape,
            roundness: settings.roundness,
            angle_deg: settings.angle_deg,
            scatter: settings.scatter,
            texture_strength: settings.texture_strength,
            curl: settings.curl,
            hair_count: settings.hair_count,
            strand_length: settings.strand_length,
            taper: settings.taper,
            hair_coverage: settings.hair_coverage,
            hair_axis: settings.hair_angle_deg.map(|deg| {
                let radians = deg.to_radians();
                (radians.cos(), radians.sin())
            }),
            smoothing: settings.smoothing,
            blend_mode: settings.blend_mode,
            wet_mix: settings.wet_mix,
            wet_paint: ColorF32::TRANSPARENT,
            pressure,
            pressure_settings,
            background_target,
            dab_index: 0,
            last_pos: pos,
            travel_dir: (0.0, 0.0),
            stroke_length: 0.0,
            radius_scale: 1.0,
            tail_fade: 1.0,
            distance_remainder: 0.0,
            before_tiles: HashMap::new(),
            before_mask_tiles: HashMap::new(),
            before_selection: mode.is_quick_mask().then(|| doc.selection.clone()),
            quick_mask_changed: false,
            stroke_coverage: HashMap::new(),
            dab_scratch: Vec::new(),
            dirty_bounds: PixelRect::EMPTY,
        };
        session.dab_at(doc, pos.0, pos.1);
        Some(session)
    }

    /// Updates the pressure used by subsequent dabs without ending the stroke.
    pub fn set_pressure(&mut self, pressure: f32) {
        self.pressure = if pressure.is_finite() {
            pressure.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    fn effective_diameter(&self) -> f32 {
        let scale = if self.pressure_settings.size {
            0.05 + 0.95 * self.pressure
        } else {
            1.0
        };
        (self.diameter * scale * self.radius_scale).max(0.5)
    }

    fn pressure_alpha(&self) -> f32 {
        let pressure = if self.pressure_settings.opacity {
            self.pressure
        } else {
            1.0
        };
        pressure * self.tail_fade
    }

    /// Runs the stroke on past its last dab with shrinking, fading dabs, so a bristle stroke
    /// finishes in a point the way a fur brush does when the hand lifts. The pixels already
    /// painted keep their coverage, so only the new tail is added.
    fn taper_tail(&mut self, doc: &mut CanvasDoc) {
        if self.tip_shape != BrushTipShape::Bristle || self.travel_dir == (0.0, 0.0) {
            return;
        }
        if self.taper <= 0.0 {
            return;
        }
        let (travel_x, travel_y) = self.travel_dir;
        let tail = (self.diameter * 2.0 * self.taper).max(6.0);
        let step = (self.diameter * self.spacing).max(0.5);
        let mut traveled = step;
        let (mut x, mut y) = self.last_pos;
        while traveled <= tail {
            let reach = 1.0 - traveled / tail;
            self.radius_scale = reach.clamp(0.08, 1.0);
            self.tail_fade = reach.clamp(0.1, 1.0);
            self.stroke_length += step;
            x += travel_x * step;
            y += travel_y * step;
            self.dab_at(doc, x, y);
            traveled += step;
        }
        self.radius_scale = 1.0;
        self.tail_fade = 1.0;
    }

    /// Continues the stroke smoothly from the previous point to `pos`.
    pub fn continue_to(&mut self, doc: &mut CanvasDoc, pos: (f32, f32)) {
        let target = if self.smoothing > 0.0 {
            let alpha = 1.0 - self.smoothing.clamp(0.0, 0.92);
            (
                self.last_pos.0 + (pos.0 - self.last_pos.0) * alpha,
                self.last_pos.1 + (pos.1 - self.last_pos.1) * alpha,
            )
        } else {
            pos
        };
        let dx = target.0 - self.last_pos.0;
        let dy = target.1 - self.last_pos.1;
        let seg_len = (dx * dx + dy * dy).sqrt();
        if seg_len <= 1e-4 {
            return;
        }

        let step = (self.effective_diameter() * self.spacing).max(0.5);
        let dir_x = dx / seg_len;
        let dir_y = dy / seg_len;
        self.travel_dir = (dir_x, dir_y);

        let mut traveled = step - self.distance_remainder;
        while traveled <= seg_len {
            let mut px = self.last_pos.0 + dir_x * traveled;
            let mut py = self.last_pos.1 + dir_y * traveled;
            if self.scatter > 0.0 {
                let radius = (self.effective_diameter() * 0.5).max(0.5);
                let ang = hash_u32_unit(self.dab_index.wrapping_mul(2).wrapping_add(1))
                    * std::f32::consts::TAU;
                let mag = hash_u32_unit(self.dab_index.wrapping_mul(2).wrapping_add(2))
                    * self.scatter
                    * radius;
                px += ang.cos() * mag;
                py += ang.sin() * mag;
            }
            self.stroke_length += step;
            self.dab_at(doc, px, py);
            traveled += step;
        }
        self.distance_remainder = (seg_len + self.distance_remainder) % step;
        self.last_pos = target;
    }

    /// Stamps one dab centered at document coordinates `(cx, cy)`.
    pub fn dab_at(&mut self, doc: &mut CanvasDoc, cx: f32, cy: f32) {
        self.dab_index = self.dab_index.wrapping_add(1);
        if self.opacity <= 0.0 || self.flow <= 0.0 {
            return;
        }
        let doc_bounds = PixelRect::new(0, 0, doc.width, doc.height);
        let linear_blending = doc.linear_blending;

        let layer = doc.layer(self.layer_id);
        if !self.mode.is_quick_mask() && layer.is_none() {
            return;
        }
        let lock_alpha = layer.is_some_and(|l| l.lock_alpha);
        let (offset_x, offset_y) = layer
            .and_then(|l| l.as_raster())
            .map_or((0, 0), |r| (r.offset_x, r.offset_y));

        if let StrokeMode::BackgroundEraser(bg) = self.mode
            && bg.sampling == BackgroundEraserSampling::Continuous
            && let Some(sampled) =
                doc.sample_composite_color(cx.floor() as i32, cy.floor() as i32, 0)
        {
            self.background_target = sampled;
        }

        let radius = (self.effective_diameter() * 0.5).max(0.5);
        let x0 = (cx - radius - 1.0).floor() as i32;
        let y0 = (cy - radius - 1.0).floor() as i32;
        let x1 = (cx + radius + 1.0).ceil() as i32;
        let y1 = (cy + radius + 1.0).ceil() as i32;

        let dab_doc = PixelRect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
            .intersect(doc_bounds);
        if dab_doc.is_empty() {
            return;
        }

        let dab_w = dab_doc.w as usize;
        let dab_h = dab_doc.h as usize;
        self.dab_scratch.resize(dab_w * dab_h, 0.0);

        let is_block = self.mode.is_block();
        let angle_rad = self.angle_deg.to_radians();
        let (sin_a, cos_a) = angle_rad.sin_cos();
        let inv_roundness = 1.0 / self.roundness.max(0.05);

        for row in 0..dab_h {
            let py = dab_doc.y + row as i32;
            let dy = (py as f32 + 0.5) - cy;
            for col in 0..dab_w {
                let px = dab_doc.x + col as i32;
                let dx = (px as f32 + 0.5) - cx;
                let rx = dx * cos_a + dy * sin_a;
                let ry = (-dx * sin_a + dy * cos_a) * inv_roundness;
                let dist = (rx * rx + ry * ry).sqrt();

                let alpha = if is_block || self.tip_shape == BrushTipShape::Square {
                    let sq_dist = rx.abs().max(ry.abs());
                    if is_block {
                        if sq_dist <= radius { 1.0 } else { 0.0 }
                    } else {
                        dab_falloff(sq_dist, radius, self.hardness)
                    }
                } else {
                    let base = dab_falloff(dist, radius, self.hardness);
                    match self.tip_shape {
                        BrushTipShape::Round | BrushTipShape::Square => base,
                        BrushTipShape::WetEdge => {
                            if base <= 0.0 {
                                0.0
                            } else {
                                let t = (dist / radius).clamp(0.0, 1.0);
                                base * (0.55 + 0.45 * t * t)
                            }
                        }
                        BrushTipShape::Chalk | BrushTipShape::Charcoal => {
                            if base <= 0.0 {
                                0.0
                            } else {
                                let g1 = hash_2d_unit(px, py, 17);
                                let g2 = hash_2d_unit(px.div_euclid(2), py.div_euclid(2), 53);
                                let grain = if self.tip_shape == BrushTipShape::Chalk {
                                    g1 * 0.6 + g2 * 0.4
                                } else {
                                    (g1 * g2 * 1.4).min(1.0)
                                };
                                let thresh = if grain > 0.25 { grain } else { 0.08 };
                                base * ((1.0 - self.texture_strength)
                                    + self.texture_strength * thresh)
                            }
                        }
                        BrushTipShape::Spatter => {
                            if base <= 0.0 {
                                0.0
                            } else {
                                let g = hash_2d_unit(px, py, self.dab_index.wrapping_add(97));
                                let droplet_keep = if g > 0.58 - self.texture_strength * 0.15 {
                                    1.0
                                } else {
                                    0.0
                                };
                                base * droplet_keep
                            }
                        }
                        BrushTipShape::Bristle => {
                            // The radial falloff is the dab's mask, and the hair pattern multiplies
                            // into it. It used to be shadowed by the across coordinate below, which
                            // left hardness with no effect and cut away every pixel on the far side
                            // of the hair axis, because a negative coordinate made the alpha negative
                            // and the clamp at the end turned it into nothing.
                            let falloff = base;
                            if falloff <= 0.0 {
                                0.0
                            } else {
                                // Hairs run along the stroke, and each one is a dash of its own
                                // length rather than a stripe from end to end: that is what makes a
                                // drag read as a tuft of fur instead of a ribbed ribbon. The whole
                                // stroke also fades up out of its first dab, so a flick starts as a
                                // point.
                                let (travel_x, travel_y) = if self.travel_dir == (0.0, 0.0) {
                                    (cos_a, sin_a)
                                } else {
                                    self.travel_dir
                                };
                                let hairs = self.hair_count.clamp(1, 64) as f32;
                                // Hairs run along the stroke unless the brush fixes their angle.
                                // A fixed angle is measured from the page rather than from the dab,
                                // so fur grain stays where it is however the stroke wanders; the
                                // strands, their dashes and their tips then sit still instead of
                                // travelling with the hand.
                                let (along, across_unit) = match self.hair_axis {
                                    Some((axis_x, axis_y)) => {
                                        let x = px as f32 + 0.5;
                                        let y = py as f32 + 0.5;
                                        (
                                            x * axis_x + y * axis_y,
                                            (x * axis_y - y * axis_x) / radius,
                                        )
                                    }
                                    None => (
                                        self.stroke_length,
                                        (dy * travel_x - dx * travel_y) / radius,
                                    ),
                                };
                                // Every hair bows on its own phase, so neighbours hook apart
                                // instead of swaying as one slab: that is the tufted silhouette
                                // and the hooked end of each strand. The phase is keyed to the
                                // hair index across the tip, not to the normalised position,
                                // which only crosses two or three integers near the centre and
                                // so made whole groups of hairs bow in step at any hair count.
                                let hair_index = (across_unit * hairs).floor() as i32;
                                let bow = if self.curl > 0.0 {
                                    let phase =
                                        hash_2d_unit(hair_index, 3, 149) * std::f32::consts::TAU;
                                    ((along / (radius * 2.0) + phase).sin() * 0.08
                                        + (along / (radius * 5.5) + phase * 0.6).sin() * 0.05)
                                        * self.curl
                                } else {
                                    0.0
                                };
                                let wobble = hash_2d_unit(px.div_euclid(3), py.div_euclid(3), 71);
                                let across = (across_unit + bow + (wobble - 0.5) * 0.06) * hairs;
                                let cell = across.floor();
                                let offset = (across - cell - 0.5).abs() * 2.0;
                                let hair = hash_2d_unit(cell as i32, 0, 131);
                                let hair_len =
                                    (radius * (0.6 + 1.4 * hair) * self.strand_length).max(1.0);
                                let dash = hash_2d_unit(
                                    cell as i32,
                                    (along / hair_len).floor() as i32,
                                    197,
                                );
                                let dash_keep = if dash > 0.32 { 1.0 } else { 0.0 };
                                // Each strand thins and fades over the last third of its own
                                // length, so it ends as a painted hair rather than a blunt cut,
                                // and the hooked tip reads as the point of a brush hair.
                                let tip = ((1.0 - (along / hair_len).rem_euclid(1.0)) / 0.35)
                                    .clamp(0.0, 1.0);
                                let fade = 0.25 + 0.75 * tip;
                                let band =
                                    (1.0 - offset / (self.hair_coverage * fade)).clamp(0.0, 1.0);
                                let clump = hash_2d_unit(
                                    px.div_euclid(2),
                                    py.div_euclid(2),
                                    self.dab_index.wrapping_add(233),
                                );
                                let head = if self.taper <= 0.0 {
                                    1.0
                                } else {
                                    (self.stroke_length
                                        / (self.effective_diameter() * 1.2 * self.taper))
                                        .clamp(0.2, 1.0)
                                };
                                falloff
                                    * band
                                    * dash_keep
                                    * fade
                                    * (0.65 + 0.35 * clump)
                                    * head
                                    * (1.0 - self.texture_strength * (1.0 - hair))
                            }
                        }
                        BrushTipShape::Halftone => {
                            if base <= 0.0 {
                                0.0
                            } else {
                                // A dot screen in document space, so dabs that overlap put their
                                // dots on the same grid instead of smearing it.
                                let pitch = (radius * 0.55).clamp(2.5, 9.0);
                                let dot_x = px as f32 + 0.5;
                                let dot_y = py as f32 + 0.5;
                                let dx_dot = dot_x - (dot_x / pitch + 0.5).floor() * pitch;
                                let dy_dot = dot_y - (dot_y / pitch + 0.5).floor() * pitch;
                                let dot_radius = pitch * (0.18 + 0.32 * self.hardness);
                                let d = (dx_dot * dx_dot + dy_dot * dy_dot).sqrt();
                                base * (1.0 - (d / dot_radius).clamp(0.0, 1.0))
                            }
                        }
                    }
                };
                self.dab_scratch[row * dab_w + col] = if self.mode.is_pencil() && alpha > 0.0 {
                    1.0
                } else {
                    alpha
                };
            }
        }

        if let StrokeMode::QuickMask { erase } = self.mode {
            let opacity = self.opacity * self.flow * self.pressure_alpha();
            let mut points = Vec::new();
            for row in 0..dab_h {
                let py = dab_doc.y + row as i32;
                for col in 0..dab_w {
                    let a = (self.dab_scratch[row * dab_w + col] * opacity * 255.0)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    if a > 0 {
                        points.push((dab_doc.x + col as i32, py, a));
                    }
                }
            }
            if doc
                .selection
                .paint_dab(&points, erase, doc.width, doc.height)
            {
                self.quick_mask_changed = true;
            }
            self.dirty_bounds = self.dirty_bounds.union(dab_doc);
            return;
        }

        if !doc.selection.is_empty() {
            for row in 0..dab_h {
                let py = dab_doc.y + row as i32;
                for col in 0..dab_w {
                    let px = dab_doc.x + col as i32;
                    let sel_a = doc.selection.sample(px, py) as f32 / 255.0;
                    self.dab_scratch[row * dab_w + col] *= sel_a;
                }
            }
        }

        let background_mask = match self.mode {
            StrokeMode::BackgroundEraser(bg) => Some(background_erase_mask(
                doc,
                dab_doc,
                (cx, cy),
                self.background_target,
                bg.tolerance,
                bg.limits,
            )),
            _ => None,
        };
        let pressure_alpha = self.pressure_alpha();
        // A wet brush carries the colour it crosses: each dab picks up what lies under it and
        // lays down a mix of that and the brush colour, so a stroke blends as it travels.
        let wet_paint = self.wet_dab_color(doc, cx, cy);

        let layer_rect = PixelRect::new(
            dab_doc.x - offset_x,
            dab_doc.y - offset_y,
            dab_doc.w,
            dab_doc.h,
        );

        let Some(layer_mut) = doc.layer_mut(self.layer_id) else {
            return;
        };

        if self.mode.is_mask_mode() {
            let target_val = match self.mode {
                StrokeMode::MaskBrush(v)
                | StrokeMode::MaskPencil(v)
                | StrokeMode::MaskEraser { target_val: v, .. } => v,
                _ => unreachable!(),
            };
            let Some(mask_mut) = layer_mut.mask.as_mut() else {
                return;
            };
            let default_val = mask_mut.default_value;

            for coord in layer_rect.covered_tiles() {
                let overlap = layer_rect.intersect(coord.pixel_rect());
                if overlap.is_empty() {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(e) =
                    self.before_mask_tiles.entry(coord)
                {
                    e.insert(mask_mut.get_tile(coord).cloned());
                }

                let cov_buf = self
                    .stroke_coverage
                    .entry(coord)
                    .or_insert_with(|| vec![0.0_f32; TILE_PIXELS]);
                let before_tile = self.before_mask_tiles.get(&coord).and_then(|t| t.as_ref());
                let tile_mut = mask_mut.get_tile_mut(coord);
                let (lox, loy) = coord.pixel_origin();

                for ly_layer in overlap.y..overlap.bottom() {
                    let doc_y = ly_layer + offset_y;
                    let dab_row = (doc_y - dab_doc.y) as usize;
                    let tile_y = (ly_layer - loy) as u32;

                    for lx_layer in overlap.x..overlap.right() {
                        let doc_x = lx_layer + offset_x;
                        let dab_col = (doc_x - dab_doc.x) as usize;
                        let dab_a = self.dab_scratch[dab_row * dab_w + dab_col];
                        if dab_a <= 0.0 {
                            continue;
                        }
                        let tile_x = (lx_layer - lox) as u32;
                        let cidx = (tile_y * TILE_SIZE + tile_x) as usize;

                        let prev_cov = cov_buf[cidx];
                        let delta = (dab_a * self.flow).clamp(0.0, 1.0);
                        let next_cov = (prev_cov + (1.0 - prev_cov) * delta).clamp(0.0, 1.0);
                        if (next_cov - prev_cov).abs() <= 1e-6 {
                            continue;
                        }
                        cov_buf[cidx] = next_cov;

                        let orig_val =
                            before_tile.map_or(default_val, |t| t.get(tile_x, tile_y)) as f32;
                        let effective = (next_cov * self.opacity * pressure_alpha).clamp(0.0, 1.0);
                        let blended = orig_val + (target_val as f32 - orig_val) * effective;
                        tile_mut.set(tile_x, tile_y, blended.round().clamp(0.0, 255.0) as u8);
                    }
                }
            }
        } else {
            let Some(raster_mut) = layer_mut.as_raster_mut() else {
                return;
            };

            for coord in layer_rect.covered_tiles() {
                let overlap = layer_rect.intersect(coord.pixel_rect());
                if overlap.is_empty() {
                    continue;
                }

                if let std::collections::hash_map::Entry::Vacant(e) = self.before_tiles.entry(coord)
                {
                    let snap = raster_mut.tiles.get_tile(coord).cloned();
                    e.insert(snap);
                }

                let cov_buf = self
                    .stroke_coverage
                    .entry(coord)
                    .or_insert_with(|| vec![0.0_f32; TILE_PIXELS]);
                let before_tile = self.before_tiles.get(&coord).and_then(|t| t.as_ref());
                let tile_mut = raster_mut.tiles.get_tile_mut(coord);
                let (lox, loy) = coord.pixel_origin();

                for ly_layer in overlap.y..overlap.bottom() {
                    let doc_y = ly_layer + offset_y;
                    let dab_row = (doc_y - dab_doc.y) as usize;
                    let tile_y = (ly_layer - loy) as u32;

                    for lx_layer in overlap.x..overlap.right() {
                        let doc_x = lx_layer + offset_x;
                        let dab_col = (doc_x - dab_doc.x) as usize;
                        let dab_a = self.dab_scratch[dab_row * dab_w + dab_col];
                        if dab_a <= 0.0 {
                            continue;
                        }

                        let tile_x = (lx_layer - lox) as u32;
                        let cidx = (tile_y * TILE_SIZE + tile_x) as usize;

                        let prev_cov = cov_buf[cidx];
                        let delta = (dab_a * self.flow).clamp(0.0, 1.0);
                        let next_cov = (prev_cov + (1.0 - prev_cov) * delta).clamp(0.0, 1.0);
                        if (next_cov - prev_cov).abs() <= 1e-6 {
                            continue;
                        }
                        cov_buf[cidx] = next_cov;

                        let orig = match before_tile {
                            Some(t) => t.get_pixel(tile_x, tile_y).to_f32(),
                            None => ColorF32::TRANSPARENT,
                        };

                        let effective = (next_cov * self.opacity * pressure_alpha).clamp(0.0, 1.0);
                        let out = match self.mode {
                            StrokeMode::Brush(color) | StrokeMode::Pencil(color) => {
                                if lock_alpha && orig.a <= 0.0 {
                                    continue;
                                }
                                let cf = wet_paint.unwrap_or_else(|| color.to_f32());
                                let src = ColorF32::new(cf.r, cf.g, cf.b, effective * cf.a);
                                let mut blended = blend_pixel_at(
                                    orig,
                                    src,
                                    self.blend_mode,
                                    linear_blending,
                                    doc_x,
                                    doc_y,
                                );
                                if lock_alpha {
                                    blended.a = orig.a;
                                }
                                blended
                            }
                            StrokeMode::Eraser(_) => {
                                if lock_alpha || orig.a <= 0.0 {
                                    continue;
                                }
                                ColorF32::new(orig.r, orig.g, orig.b, orig.a * (1.0 - effective))
                            }
                            StrokeMode::BackgroundEraser(_) => {
                                if lock_alpha || orig.a <= 0.0 {
                                    continue;
                                }
                                let erase = background_mask
                                    .as_ref()
                                    .is_some_and(|mask| mask[dab_row * dab_w + dab_col]);
                                if !erase {
                                    continue;
                                }
                                ColorF32::new(orig.r, orig.g, orig.b, orig.a * (1.0 - effective))
                            }
                            StrokeMode::MaskBrush(_)
                            | StrokeMode::MaskPencil(_)
                            | StrokeMode::MaskEraser { .. }
                            | StrokeMode::QuickMask { .. } => {
                                unreachable!()
                            }
                        };

                        tile_mut.set_pixel(tile_x, tile_y, out.to_rgba8());
                    }
                }
            }
        }

        doc.dirty.mark_rect(dab_doc);
        self.dirty_bounds = self.dirty_bounds.union(dab_doc);
    }

    /// The colour this dab lays down once wet-blend pickup is applied. Modes that are not
    /// painting return `None`, and so does a dry brush, which then paints exactly as before.
    fn wet_dab_color(&mut self, doc: &CanvasDoc, cx: f32, cy: f32) -> Option<ColorF32> {
        let StrokeMode::Brush(color) = self.mode else {
            return None;
        };
        if self.wet_mix <= 0.0 {
            return None;
        }

        let mut paint = color.to_f32();
        if self.wet_paint.a <= 0.0 {
            self.wet_paint = paint;
        }

        if let Some(picked) = self.paint_under(doc, cx, cy).filter(|p| p.a > 0.0) {
            // Pick up the canvas colour, so the carried paint drifts toward what the stroke
            // crosses while still keeping some of where it has been.
            let k = (self.wet_mix * picked.a * 0.5).clamp(0.0, 1.0);
            self.wet_paint.r += (picked.r - self.wet_paint.r) * k;
            self.wet_paint.g += (picked.g - self.wet_paint.g) * k;
            self.wet_paint.b += (picked.b - self.wet_paint.b) * k;
        }

        let mix = self.wet_mix;
        paint.r += (self.wet_paint.r - paint.r) * mix;
        paint.g += (self.wet_paint.g - paint.g) * mix;
        paint.b += (self.wet_paint.b - paint.b) * mix;
        Some(paint)
    }

    /// The layer colour at the dab centre, or `None` where the dab lies off the canvas. It reads
    /// the pre-stroke snapshot where one exists, so a stroke carries what it crossed instead of
    /// picking its own paint back up and drying out.
    fn paint_under(&self, doc: &CanvasDoc, cx: f32, cy: f32) -> Option<ColorF32> {
        if cx < 0.0 || cy < 0.0 || cx >= doc.width as f32 || cy >= doc.height as f32 {
            return None;
        }
        let raster = doc.layer(self.layer_id)?.as_raster()?;
        let lx = cx.floor() as i32 - raster.offset_x;
        let ly = cy.floor() as i32 - raster.offset_y;
        let color = match self.before_tiles.get(&TileCoord::from_pixel(lx, ly)) {
            Some(tile) => tile.as_ref().map_or(ColorRgba8::TRANSPARENT, |t| {
                t.get_pixel(
                    lx.rem_euclid(TILE_SIZE as i32) as u32,
                    ly.rem_euclid(TILE_SIZE as i32) as u32,
                )
            }),
            None => raster.tiles.get_pixel(lx, ly),
        };
        Some(color.to_f32())
    }

    /// Finalizes the stroke, prunes empty/default tiles, and pushes an undoable diff.
    pub fn finish(mut self, doc: &mut CanvasDoc) {
        self.taper_tail(doc);
        if self.mode.is_quick_mask() {
            if self.quick_mask_changed
                && let Some(before) = self.before_selection
            {
                doc.history.push(HistoryEntry {
                    label: "Quick Mask Stroke".to_string(),
                    action: HistoryAction::SelectionChange {
                        before,
                        after: doc.selection.clone(),
                    },
                    dirty_rect: PixelRect::EMPTY,
                });
            }
            return;
        }

        if self.mode.is_mask_mode() {
            if self.before_mask_tiles.is_empty() {
                return;
            }
            let mut after_mask_tiles = HashMap::with_capacity(self.before_mask_tiles.len());
            if let Some(layer) = doc.layer_mut(self.layer_id)
                && let Some(mask) = layer.mask.as_mut()
            {
                for &coord in self.before_mask_tiles.keys() {
                    mask.prune_default_tile(coord);
                    after_mask_tiles.insert(coord, mask.get_tile(coord).cloned());
                }
            }

            let label = match self.mode {
                StrokeMode::MaskBrush(_) => "Mask Brush Stroke".to_string(),
                StrokeMode::MaskPencil(_) => "Pencil Mask Stroke".to_string(),
                StrokeMode::MaskEraser { .. } => "Mask Eraser Stroke".to_string(),
                _ => unreachable!(),
            };

            doc.history.push(HistoryEntry {
                label,
                action: HistoryAction::MaskEdit(LayerMaskDiff {
                    layer_id: self.layer_id,
                    before: self.before_mask_tiles,
                    after: after_mask_tiles,
                }),
                dirty_rect: self.dirty_bounds,
            });
            return;
        }

        if self.before_tiles.is_empty() {
            return;
        }
        let mut after_tiles = HashMap::with_capacity(self.before_tiles.len());
        if let Some(layer) = doc.layer_mut(self.layer_id)
            && let Some(raster) = layer.as_raster_mut()
        {
            for &coord in self.before_tiles.keys() {
                raster.tiles.prune_empty_tile(coord);
                after_tiles.insert(coord, raster.tiles.get_tile(coord).cloned());
            }
        }

        let label = match self.mode {
            StrokeMode::Brush(_) => "Brush Stroke".to_string(),
            StrokeMode::Pencil(_) => "Pencil Stroke".to_string(),
            StrokeMode::Eraser(_) => "Eraser Stroke".to_string(),
            StrokeMode::BackgroundEraser(_) => "Background Eraser Stroke".to_string(),
            _ => unreachable!(),
        };

        doc.history.push(HistoryEntry {
            label,
            action: HistoryAction::TileEdit(LayerTileDiff {
                layer_id: self.layer_id,
                before: self.before_tiles,
                after: after_tiles,
            }),
            dirty_rect: self.dirty_bounds,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dab_falloff_center_and_edge() {
        assert_eq!(dab_falloff(0.0, 10.0, 0.0), 1.0);
        assert_eq!(dab_falloff(0.0, 10.0, 1.0), 1.0);
        assert_eq!(dab_falloff(10.0, 10.0, 0.5), 0.0);
        assert_eq!(dab_falloff(12.0, 10.0, 1.0), 0.0);
        let mid_soft = dab_falloff(5.0, 10.0, 0.0);
        let mid_hard = dab_falloff(5.0, 10.0, 0.9);
        assert!(mid_hard > mid_soft);
    }

    /// Blue paint on the left, empty canvas on the right; strokes run left to right.
    fn half_blue_doc() -> (CanvasDoc, LayerId) {
        let mut doc = CanvasDoc::new_blank("WetBlend", 96, 32, None);
        let layer_id = doc.active_layer_id;
        {
            let raster = doc.layer_mut(layer_id).unwrap().as_raster_mut().unwrap();
            for y in 0..32 {
                for x in 0..40 {
                    raster
                        .tiles
                        .set_pixel(x, y, ColorRgba8::from_rgba(0, 0, 255, 255));
                }
            }
        }
        (doc, layer_id)
    }

    fn stroke_red_across(doc: &mut CanvasDoc, wet_mix: f32) {
        let settings = BrushSettings {
            diameter: 16.0,
            hardness: 1.0,
            spacing: 0.10,
            wet_mix,
            ..BrushSettings::DEFAULT_INIT
        };
        let mut session = StrokeSession::begin(
            doc,
            (8.0, 16.0),
            StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
            settings,
        )
        .unwrap();
        for x in (10..=80).step_by(2) {
            session.continue_to(doc, (x as f32, 16.0));
        }
        session.finish(doc);
    }

    #[test]
    fn a_dry_brush_lays_down_only_the_brush_colour() {
        let (mut doc, layer_id) = half_blue_doc();
        stroke_red_across(&mut doc, 0.0);

        let raster = doc.layer(layer_id).unwrap().as_raster().unwrap();
        assert_eq!(
            raster.tiles.get_pixel(76, 16),
            ColorRgba8::from_rgba(255, 0, 0, 255),
            "a brush with no wet mix paints its own colour"
        );
    }

    #[test]
    fn a_wet_brush_carries_colour_it_paints_over() {
        let (mut doc, layer_id) = half_blue_doc();
        stroke_red_across(&mut doc, 0.7);

        let raster = doc.layer(layer_id).unwrap().as_raster().unwrap();
        let start = raster.tiles.get_pixel(14, 16);
        let far = raster.tiles.get_pixel(76, 16);
        assert_eq!(
            far.a, 255,
            "the wet brush still deposits paint, got {far:?}"
        );
        assert!(
            far.b > 30,
            "blue should be carried past the blue area, got {far:?}"
        );
        assert!(
            start.r > far.r + 40,
            "the stroke should start red and end carrying blue: start {start:?}, far {far:?}"
        );
    }

    #[test]
    fn a_wet_brush_on_empty_canvas_keeps_the_brush_colour() {
        let mut doc = CanvasDoc::new_blank("WetEmpty", 64, 32, None);
        let layer_id = doc.active_layer_id;
        stroke_red_across(&mut doc, 1.0);

        let raster = doc.layer(layer_id).unwrap().as_raster().unwrap();
        assert_eq!(
            raster.tiles.get_pixel(50, 16),
            ColorRgba8::from_rgba(255, 0, 0, 255),
            "there is no colour to pick up on an empty layer"
        );
    }

    #[test]
    fn opacity_caps_repeated_dabs_at_low_flow() {
        let mut doc = CanvasDoc::new_blank("StrokeTest", 128, 128, None);
        let layer_id = doc.active_layer_id;
        let settings = BrushSettings {
            diameter: 20.0,
            hardness: 1.0,
            opacity: 0.5,
            flow: 0.25,
            spacing: 0.25,
            ..BrushSettings::DEFAULT_INIT
        };

        let mut session = StrokeSession::begin(
            &mut doc,
            (64.0, 64.0),
            StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
            settings,
        )
        .unwrap();

        for _ in 0..30 {
            session.dab_at(&mut doc, 64.0, 64.0);
        }
        session.finish(&mut doc);

        let px = doc
            .layer(layer_id)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(64, 64);
        assert!(
            px.a >= 126 && px.a <= 129,
            "repeated dabs at 50% opacity should cap near 128, got {}",
            px.a
        );
    }

    #[test]
    fn lock_alpha_protects_transparent_and_recolors_opaque() {
        let mut doc = CanvasDoc::new_blank("LockAlpha", 64, 64, None);
        let layer_id = doc.active_layer_id;
        {
            let layer = doc.layer_mut(layer_id).unwrap();
            layer.as_raster_mut().unwrap().tiles.set_pixel(
                32,
                32,
                ColorRgba8::from_rgba(0, 0, 255, 255),
            );
            layer.lock_alpha = true;
        }

        let session = StrokeSession::begin(
            &mut doc,
            (32.5, 32.5),
            StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
            BrushSettings {
                diameter: 12.0,
                hardness: 1.0,
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        session.finish(&mut doc);

        let tiles = &doc.layer(layer_id).unwrap().as_raster().unwrap().tiles;
        assert_eq!(
            tiles.get_pixel(32, 32),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
        assert_eq!(tiles.get_pixel(33, 32), ColorRgba8::TRANSPARENT);
    }

    #[test]
    fn eraser_brush_and_block_modes() {
        let mut doc = CanvasDoc::new_blank("Eraser", 64, 64, Some(ColorRgba8::WHITE));
        let layer_id = doc.active_layer_id;

        let s1 = StrokeSession::begin(
            &mut doc,
            (16.5, 16.5),
            StrokeMode::Eraser(EraserMode::Block),
            BrushSettings {
                diameter: 10.0,
                hardness: 1.0,
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        s1.finish(&mut doc);

        let tiles = &doc.layer(layer_id).unwrap().as_raster().unwrap().tiles;
        assert_eq!(tiles.get_pixel(16, 16).a, 0);
        assert_eq!(tiles.get_pixel(12, 12).a, 0);
        assert_eq!(tiles.get_pixel(30, 30), ColorRgba8::WHITE);
    }

    #[test]
    fn brush_clipped_to_selection_and_delete_selected_pixels() {
        use crate::selection::{MarqueeMode, SelectionOp};

        let mut doc = CanvasDoc::new_blank("SelClip", 64, 64, Some(ColorRgba8::WHITE));
        let layer_id = doc.active_layer_id;
        doc.apply_marquee(
            MarqueeMode::Rectangular,
            PixelRect::new(20, 20, 10, 10),
            SelectionOp::Replace,
        );

        let s = StrokeSession::begin(
            &mut doc,
            (20.0, 25.0),
            StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
            BrushSettings {
                diameter: 16.0,
                hardness: 1.0,
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        s.finish(&mut doc);

        let tiles = &doc.layer(layer_id).unwrap().as_raster().unwrap().tiles;
        // Inside selection: painted red. Outside selection (x=19): stayed white.
        assert_eq!(
            tiles.get_pixel(21, 25),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
        assert_eq!(tiles.get_pixel(19, 25), ColorRgba8::WHITE);

        assert!(doc.delete_selected_pixels());
        assert_eq!(
            doc.layer(layer_id)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(21, 25)
                .a,
            0
        );
        assert!(doc.undo());
        assert_eq!(
            doc.layer(layer_id)
                .unwrap()
                .as_raster()
                .unwrap()
                .tiles
                .get_pixel(21, 25),
            ColorRgba8::from_rgba(255, 0, 0, 255)
        );
    }

    #[test]
    fn bristle_settings_clamp_and_default_to_the_preset_look() {
        let defaults = BrushSettings::DEFAULT_INIT.sanitized();
        assert_eq!(defaults.curl, 1.0);
        assert_eq!(defaults.hair_count, 7);
        assert_eq!(defaults.strand_length, 1.0);
        assert_eq!(defaults.taper, 1.0);
        assert_eq!(defaults.hair_coverage, 0.7);
        assert_eq!(defaults.hair_angle_deg, None);

        let wild = BrushSettings {
            curl: 9.0,
            hair_count: 0,
            strand_length: 0.0,
            taper: 9.0,
            hair_coverage: 0.0,
            hair_angle_deg: Some(-30.0),
            ..BrushSettings::DEFAULT_INIT
        }
        .sanitized();
        assert_eq!(wild.curl, 1.0);
        assert_eq!(wild.hair_count, 1);
        assert_eq!(wild.strand_length, 0.1);
        assert_eq!(wild.taper, 3.0);
        assert_eq!(wild.hair_coverage, 0.05);
        assert_eq!(wild.hair_angle_deg, Some(150.0));

        let not_a_number = BrushSettings {
            hair_angle_deg: Some(f32::NAN),
            ..BrushSettings::DEFAULT_INIT
        }
        .sanitized();
        assert_eq!(not_a_number.hair_angle_deg, None);

        let square = BrushSettings {
            taper: -1.0,
            ..BrushSettings::DEFAULT_INIT
        }
        .sanitized();
        assert_eq!(square.taper, 0.0);
    }

    #[test]
    fn calligraphic_angle_and_chalk_presets_shape_dab() {
        assert_eq!(BUILTIN_BRUSH_PRESETS.len(), 20);
        let mut doc = CanvasDoc::new_blank("PresetTest", 64, 64, None);
        let layer_id = doc.active_layer_id;

        // Horizontal flat ellipse rotated 0 deg (wide along X, thin along Y)
        let s = StrokeSession::begin(
            &mut doc,
            (32.5, 32.5),
            StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
            BrushSettings {
                diameter: 20.0,
                hardness: 1.0,
                roundness: 0.25,
                angle_deg: 0.0,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        s.finish(&mut doc);

        let tiles = &doc.layer(layer_id).unwrap().as_raster().unwrap().tiles;
        assert!(tiles.get_pixel(40, 32).a > 128);
        assert_eq!(tiles.get_pixel(32, 40).a, 0);
    }

    #[test]
    fn brush_blend_mode_multiply_darkens_existing_color() {
        let mut doc = CanvasDoc::new_blank(
            "MultiplyBrush",
            32,
            32,
            Some(ColorRgba8::from_rgba(200, 200, 200, 255)),
        );
        let lid = doc.active_layer_id;
        let s = StrokeSession::begin(
            &mut doc,
            (16.0, 16.0),
            StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
            BrushSettings {
                diameter: 8.0,
                hardness: 1.0,
                blend_mode: BlendMode::Multiply,
                ..BrushSettings::DEFAULT_INIT
            },
        )
        .unwrap();
        s.finish(&mut doc);

        let px = doc
            .layer(lid)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(16, 16);
        assert_eq!(px, ColorRgba8::from_rgba(200, 0, 0, 255));
    }

    #[test]
    fn degenerate_settings_are_clamped_and_still_stroke() {
        let sanitized = BrushSettings {
            diameter: 0.0,
            spacing: 0.0,
            hardness: f32::NAN,
            ..BrushSettings::DEFAULT_INIT
        }
        .sanitized();
        assert_eq!(sanitized.diameter, 1.0);
        assert_eq!(sanitized.spacing, 0.01);
        assert_eq!(sanitized.hardness, BrushSettings::DEFAULT_INIT.hardness);

        let mut doc = CanvasDoc::new_blank("Degenerate", 48, 48, None);
        for settings in [
            BrushSettings {
                diameter: 0.0,
                spacing: 0.0,
                ..BrushSettings::DEFAULT_INIT
            },
            BrushSettings {
                diameter: -12.0,
                spacing: -3.0,
                ..BrushSettings::DEFAULT_INIT
            },
            BrushSettings {
                diameter: f32::NAN,
                spacing: f32::NAN,
                hardness: f32::NAN,
                roundness: 0.0,
                scatter: f32::NAN,
                ..BrushSettings::DEFAULT_INIT
            },
        ] {
            let session = StrokeSession::begin(
                &mut doc,
                (8.0, 8.0),
                StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
                settings,
            )
            .expect("a degenerate brush still starts a session");
            let mut session = session;
            session.continue_to(&mut doc, (40.0, 40.0));
            session.finish(&mut doc);
        }
    }

    #[test]
    fn pencil_stroke_has_hard_aliased_coverage() {
        let mut doc = CanvasDoc::new_blank("Pencil", 32, 32, None);
        let layer_id = doc.active_layer_id;
        let settings = BrushSettings {
            diameter: 9.0,
            hardness: 1.0,
            spacing: 0.1,
            ..BrushSettings::DEFAULT_INIT
        };
        let session = StrokeSession::begin(
            &mut doc,
            (16.5, 16.5),
            StrokeMode::Pencil(ColorRgba8::from_rgba(255, 0, 0, 255)),
            settings,
        )
        .unwrap();
        session.finish(&mut doc);

        let tiles = &doc.layer(layer_id).unwrap().as_raster().unwrap().tiles;
        assert_eq!(tiles.get_pixel(16, 16).a, 255);
        for y in 10..24 {
            for x in 10..24 {
                let a = tiles.get_pixel(x, y).a;
                assert!(
                    a == 0 || a == 255,
                    "pencil coverage must stay aliased at ({x}, {y}), got {a}"
                );
            }
        }
    }

    #[test]
    fn pressure_scales_stroke_size() {
        let settings = BrushSettings {
            diameter: 20.0,
            hardness: 1.0,
            spacing: 0.1,
            ..BrushSettings::DEFAULT_INIT
        };
        let pressure = PressureSettings {
            size: true,
            opacity: false,
        };
        let mut full = CanvasDoc::new_blank("FullPressure", 48, 48, None);
        let full_id = full.active_layer_id;
        let s = StrokeSession::begin_with_pressure(
            &mut full,
            (24.5, 24.5),
            StrokeMode::Pencil(ColorRgba8::from_rgba(255, 0, 0, 255)),
            settings,
            1.0,
            pressure,
        )
        .unwrap();
        s.finish(&mut full);

        let mut light = CanvasDoc::new_blank("LightPressure", 48, 48, None);
        let light_id = light.active_layer_id;
        let s = StrokeSession::begin_with_pressure(
            &mut light,
            (24.5, 24.5),
            StrokeMode::Pencil(ColorRgba8::from_rgba(255, 0, 0, 255)),
            settings,
            0.25,
            pressure,
        )
        .unwrap();
        s.finish(&mut light);

        let full_tiles = &full.layer(full_id).unwrap().as_raster().unwrap().tiles;
        let light_tiles = &light.layer(light_id).unwrap().as_raster().unwrap().tiles;
        assert!(full_tiles.get_pixel(31, 24).a > 0);
        assert_eq!(light_tiles.get_pixel(31, 24).a, 0);
        assert_eq!(light_tiles.get_pixel(24, 24).a, 255);
    }

    #[test]
    fn pressure_scales_stroke_opacity_when_enabled() {
        let settings = BrushSettings {
            diameter: 16.0,
            hardness: 1.0,
            opacity: 1.0,
            flow: 1.0,
            ..BrushSettings::DEFAULT_INIT
        };
        let mut doc = CanvasDoc::new_blank("PressureOpacity", 48, 48, None);
        let layer_id = doc.active_layer_id;
        let session = StrokeSession::begin_with_pressure(
            &mut doc,
            (24.5, 24.5),
            StrokeMode::Brush(ColorRgba8::from_rgba(255, 0, 0, 255)),
            settings,
            0.5,
            PressureSettings {
                size: false,
                opacity: true,
            },
        )
        .unwrap();
        session.finish(&mut doc);

        let px = doc
            .layer(layer_id)
            .unwrap()
            .as_raster()
            .unwrap()
            .tiles
            .get_pixel(24, 24);
        assert!(
            px.a >= 126 && px.a <= 129,
            "50% pressure should halve opacity, got {}",
            px.a
        );
    }

    #[test]
    fn background_eraser_removes_sampled_color_and_keeps_other_colors() {
        use crate::tile::PixelRect;

        let mut doc = CanvasDoc::new_blank("BackgroundEraser", 64, 64, None);
        let layer_id = doc.active_layer_id;
        if let Some(raster) = doc.layer_mut(layer_id).and_then(|l| l.as_raster_mut()) {
            raster.tiles.fill_rect(
                PixelRect::new(8, 8, 20, 20),
                ColorRgba8::from_rgba(220, 40, 40, 255),
            );
            raster.tiles.fill_rect(
                PixelRect::new(32, 8, 8, 20),
                ColorRgba8::from_rgba(20, 40, 220, 255),
            );
        }
        let settings = BackgroundEraserSettings {
            diameter: 14.0,
            hardness: 1.0,
            tolerance: 4,
            sampling: BackgroundEraserSampling::Once,
            limits: BackgroundEraserLimits::Discontiguous,
            ..BackgroundEraserSettings::default()
        };
        let session = StrokeSession::begin(
            &mut doc,
            (16.5, 16.5),
            StrokeMode::BackgroundEraser(settings),
            settings.as_brush(),
        )
        .unwrap();
        session.finish(&mut doc);

        let tiles = &doc.layer(layer_id).unwrap().as_raster().unwrap().tiles;
        assert_eq!(tiles.get_pixel(16, 16).a, 0, "sampled red is erased");
        assert_eq!(
            tiles.get_pixel(35, 16),
            ColorRgba8::from_rgba(20, 40, 220, 255),
            "nearby blue is outside the dab and untouched"
        );
    }
}
