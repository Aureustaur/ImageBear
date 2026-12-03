//! Pure-Rust file I/O: custom layered `.psd`, native `.rpsd` ZIP, and multi-format export.

pub mod animation_io;
mod atomic;
pub mod export;
pub mod pdf;
pub mod psd;
pub mod rpsd;
pub mod save_for_web;

pub use animation_io::{
    decode_gif_frames, decode_webp_frames, encode_animated_webp, encode_gif_frames,
};
pub use atomic::write_file_atomic;
pub use export::{ExportFormat, ExportOptions, encode_export_bytes, export_document_to_file};
pub use pdf::{export_pdf_bytes, save_pdf_file};
pub use psd::{load_psd_file, read_psd_bytes, save_psd_file, write_psd_bytes};
pub use rpsd::{load_rpsd_file, read_rpsd_bytes, save_rpsd_file, write_rpsd_bytes};
pub use save_for_web::{
    SaveForWebFormat, SaveForWebOptions, SaveForWebPreset, SaveForWebResult, encode_save_for_web,
    encode_save_for_web_animation, encode_save_for_web_from_rgba,
};
