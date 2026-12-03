//! Plotter profiles, path flattening, and HP-GL command encoding for PhotoBear.
//!
//! The crate is transport-agnostic. A caller builds a [`CutJob`] from flattened
//! polylines in millimetres, encodes it with [`encode_job`], and either sends it
//! through a [`Transport`] or writes the encoded text to a file. The initial
//! profile is the Roland CAMM-1 CM-24 at 40 plotter units per millimetre. A
//! native serial port implements the same transport, and [`spawn_job`] runs a
//! cancellable send on a worker thread.

#![forbid(unsafe_code)]

pub mod encode;
mod error;
pub mod flatten;
pub mod profile;
pub mod serial;
pub mod transport;
pub mod worker;

pub use encode::{CutJob, encode_job, encode_job_chunks, send_job};
pub use error::PlotterError;
pub use flatten::{Point, Polyline, flatten_path};
pub use profile::{CAMM1_CM24, CutterProfile, CutterSettings};
pub use serial::{
    CM24_SERIAL_CONFIG, SerialConfig, SerialFlowControl, SerialParity, SerialTransport,
    available_ports,
};
pub use transport::{MockTransport, MockTransportError, Transport};
pub use worker::{JobEvent, JobHandle, JobProgress, JobStartError, spawn_job};
