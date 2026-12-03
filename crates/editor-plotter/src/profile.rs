//! Cutter profiles and per-job tool settings.

/// A cutter's command and physical limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutterProfile {
    /// Stable identifier used when settings are persisted.
    pub id: &'static str,
    /// Human-readable profile name.
    pub display_name: &'static str,
    /// Plotter units per millimetre.
    pub units_per_mm: u32,
    /// Maximum supported media width.
    pub max_media_width_mm: f32,
    /// Maximum supported media length.
    pub max_media_length_mm: f32,
    /// Minimum cutting force in grams-force.
    pub min_force_gf: u16,
    /// Maximum cutting force in grams-force.
    pub max_force_gf: u16,
    /// Maximum cutting speed in millimetres per second.
    pub max_speed_mm_s: u16,
    /// Conservative initial force for a new job.
    pub default_force_gf: u16,
    /// Conservative initial speed for a new job.
    pub default_speed_mm_s: u16,
}

impl CutterProfile {
    /// Returns the default tool settings for this profile.
    pub fn default_settings(self) -> CutterSettings {
        CutterSettings {
            force_gf: self.default_force_gf,
            speed_mm_s: self.default_speed_mm_s,
        }
    }
}

/// Settings that apply to one job, separate from the job's geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CutterSettings {
    /// Cutting force in grams-force.
    pub force_gf: u16,
    /// Cutting speed in millimetres per second.
    pub speed_mm_s: u16,
}

impl CutterSettings {
    /// Creates a force and speed pair. Limits are checked when encoding.
    pub const fn new(force_gf: u16, speed_mm_s: u16) -> Self {
        Self {
            force_gf,
            speed_mm_s,
        }
    }
}

/// Roland CAMM-1 CM-24 profile.
pub const CAMM1_CM24: CutterProfile = CutterProfile {
    id: "roland-camm1-cm24",
    display_name: "Roland CAMM-1 CM-24",
    units_per_mm: 40,
    max_media_width_mm: 584.0,
    max_media_length_mm: 24_998.0,
    min_force_gf: 30,
    max_force_gf: 200,
    max_speed_mm_s: 400,
    default_force_gf: 80,
    default_speed_mm_s: 100,
};
