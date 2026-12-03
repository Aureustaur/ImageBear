use std::error::Error;
use std::fmt;

/// Errors produced while preparing or sending a cut job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlotterError {
    /// The job contains no polylines.
    EmptyJob,
    /// A polyline has fewer than two points.
    DegeneratePolyline,
    /// A coordinate is NaN or infinite.
    NonFiniteCoordinate,
    /// A coordinate cannot be represented in plotter units.
    CoordinateOverflow,
    /// The requested force is outside the profile's range.
    ForceOutOfRange {
        /// Requested force in grams-force.
        force_gf: u16,
        /// Minimum supported force.
        min: u16,
        /// Maximum supported force.
        max: u16,
    },
    /// The requested speed is outside the profile's range.
    SpeedOutOfRange {
        /// Requested speed in millimetres per second.
        speed_mm_s: u16,
        /// Minimum supported speed.
        min: u16,
        /// Maximum supported speed.
        max: u16,
    },
    /// The speed cannot be represented as a whole number of centimetres per second.
    SpeedNotWholeCm {
        /// Requested speed in millimetres per second.
        speed_mm_s: u16,
    },
    /// A transport write or flush failed.
    Transport(String),
}

impl fmt::Display for PlotterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyJob => write!(f, "cut job has no polylines"),
            Self::DegeneratePolyline => write!(f, "polyline has fewer than two points"),
            Self::NonFiniteCoordinate => write!(f, "cut coordinate is not finite"),
            Self::CoordinateOverflow => {
                write!(f, "cut coordinate is outside the plotter's integer range")
            }
            Self::ForceOutOfRange { force_gf, min, max } => write!(
                f,
                "force {force_gf} gf is outside the supported range {min}..={max} gf"
            ),
            Self::SpeedOutOfRange {
                speed_mm_s,
                min,
                max,
            } => write!(
                f,
                "speed {speed_mm_s} mm/s is outside the supported range {min}..={max} mm/s"
            ),
            Self::SpeedNotWholeCm { speed_mm_s } => write!(
                f,
                "speed {speed_mm_s} mm/s is not a whole number of centimetres per second"
            ),
            Self::Transport(message) => write!(f, "transport error: {message}"),
        }
    }
}

impl Error for PlotterError {}
