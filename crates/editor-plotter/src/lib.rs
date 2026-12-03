//! Plotter profiles, path flattening, and HP-GL command encoding for PhotoBear.
//!
//! The crate is transport-agnostic. A caller builds a [`CutJob`] from flattened
//! polylines in millimetres, encodes it with [`encode_job`], and either sends it
//! through a [`Transport`] or writes the encoded text to a file. The initial
//! profile is the Roland CAMM-1 CM-24 at 40 plotter units per millimetre.

#![forbid(unsafe_code)]

pub mod encode;
mod error;
pub mod flatten;
pub mod profile;
pub mod transport;

pub use encode::{CutJob, encode_job, send_job};
pub use error::PlotterError;
pub use flatten::{Point, Polyline, flatten_path};
pub use profile::{CAMM1_CM24, CutterProfile, CutterSettings};
pub use transport::{MockTransport, MockTransportError, Transport};
