//! Background file writes so encoding a large layered document never blocks the UI thread.
//!
//! Each job owns a cheap `CanvasDoc` snapshot (`Arc`-shared tiles make the clone mostly pointer
//! bumps), encodes it on a worker, and reports back through a channel polled once per frame.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use editor_core::{
    CanvasDoc, ExportFormat, ExportOptions, export_document_to_file, save_pdf_file, save_png_file,
    save_psd_file, save_rpsd_file, save_svg_file,
};

/// Why a background write was started. Only a real save clears the document's dirty marker;
/// exports and recovery snapshots leave the editing state alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteKind {
    Save,
    Export,
    Pdf,
}

/// Writes `doc` in `format`, preferring the native writers for layered documents.
pub(crate) fn save_document_to_path(
    doc: &CanvasDoc,
    path: &Path,
    format: ExportFormat,
) -> Result<(), String> {
    match format {
        ExportFormat::Psd => save_psd_file(doc, path),
        ExportFormat::Rpsd => save_rpsd_file(doc, path),
        ExportFormat::Svg => save_svg_file(doc, path),
        ExportFormat::Png => save_png_file(doc, path),
        _ => export_document_to_file(
            doc,
            path,
            ExportOptions {
                format,
                ..Default::default()
            },
        ),
    }
}

/// A save or export encoding on a worker thread.
pub(crate) struct WriteJob {
    pub kind: WriteKind,
    pub tab_id: u64,
    /// History revision captured when the snapshot was taken.
    pub revision: u64,
    pub path: PathBuf,
    pub format: ExportFormat,
    rx: Receiver<Result<(), String>>,
}

impl WriteJob {
    pub(crate) fn spawn(
        kind: WriteKind,
        tab_id: u64,
        revision: u64,
        doc: CanvasDoc,
        path: PathBuf,
        format: ExportFormat,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let worker_path = path.clone();
        thread::Builder::new()
            .name("imagebear-write".to_string())
            .spawn(move || {
                let result = if kind == WriteKind::Pdf {
                    save_pdf_file(&doc, &worker_path, doc.dpi)
                } else {
                    save_document_to_path(&doc, &worker_path, format)
                };
                let _ = tx.send(result);
            })
            .map_err(|err| format!("could not start save worker: {err}"))?;
        Ok(Self {
            kind,
            tab_id,
            revision,
            path,
            format,
            rx,
        })
    }

    /// Returns the write result once the worker has finished.
    pub(crate) fn poll(&self) -> Option<Result<(), String>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err("the save worker stopped unexpectedly".to_string()))
            }
        }
    }
}

/// A recovery snapshot encoding on a worker thread.
pub(crate) struct RecoveryJob {
    pub tab_id: u64,
    pub revision: u64,
    pub path: PathBuf,
    rx: Receiver<Result<(), String>>,
}

impl RecoveryJob {
    pub(crate) fn spawn(
        tab_id: u64,
        revision: u64,
        path: PathBuf,
        doc: CanvasDoc,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let worker_path = path.clone();
        thread::Builder::new()
            .name("imagebear-recovery".to_string())
            .spawn(move || {
                let _ = tx.send(save_rpsd_file(&doc, &worker_path));
            })
            .map_err(|err| format!("could not start recovery worker: {err}"))?;
        Ok(Self {
            tab_id,
            revision,
            path,
            rx,
        })
    }

    pub(crate) fn poll(&self) -> Option<Result<(), String>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err("the recovery worker stopped unexpectedly".to_string()))
            }
        }
    }
}
