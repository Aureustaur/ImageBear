//! Autosave snapshots kept outside the user's saved documents.
//!
//! A session writes a marker when it starts and removes it on a confirmed clean exit. If the
//! marker survives a crash, the next session loads the native `.rpsd` snapshots from the recovery
//! folder and offers to restore or discard them. Snapshot writes never use a document's saved path.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use editor_core::{CanvasDoc, load_rpsd_file};

const MARKER_NAME: &str = "session.in-progress";
const LOCK_NAME: &str = "session.lock";
const SNAPSHOT_PREFIX: &str = "snapshot-";
const TEMP_PREFIX: &str = ".imagebear-";
static SESSION_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A document loaded from a recovery snapshot.
pub(crate) struct RecoveredDoc {
    pub path: PathBuf,
    pub doc: CanvasDoc,
}

/// Snapshots found after an unclean exit, waiting for the startup Restore/Discard choice.
pub(crate) struct PendingRecovery {
    pub docs: Vec<RecoveredDoc>,
}

/// The recovery folder and the snapshots written into it by this session.
pub(crate) struct RecoveryStore {
    root: Option<PathBuf>,
    /// Held for the whole session so a second instance cannot delete this one's snapshots.
    lock: Option<File>,
    /// Distinguishes this session's snapshot names from the previous session's files.
    token: u64,
}

impl RecoveryStore {
    /// Loads a previous session's snapshots and starts this session's marker.
    ///
    /// Snapshots are only kept when the previous marker still exists. A normal start discards
    /// stale files from an interrupted cleanup instead of offering them as recovery.
    pub(crate) fn begin_session(root: Option<PathBuf>) -> (Self, Option<PendingRecovery>) {
        let token = recovery_token();
        let Some(root) = root else {
            return (
                Self {
                    root: None,
                    lock: None,
                    token,
                },
                None,
            );
        };

        // Take the session lock before reading snapshots. A second ImageBear instance must not
        // mistake a live session's marker for a crash, delete its snapshots, or offer its live
        // documents as recovery. With no lock, leave recovery disabled rather than corrupt it.
        let lock = fs::create_dir_all(&root).ok().and_then(|_| {
            let file = OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .truncate(false)
                .open(root.join(LOCK_NAME))
                .ok()?;
            file.try_lock().ok()?;
            Some(file)
        });
        let Some(lock) = lock else {
            return (
                Self {
                    root: None,
                    lock: None,
                    token,
                },
                None,
            );
        };

        let marker = root.join(MARKER_NAME);
        let unclean = marker.exists();
        let docs = if unclean {
            load_snapshots(&root)
        } else {
            clear_snapshot_files(&root);
            Vec::new()
        };

        let session_ready = fs::write(
            &marker,
            format!("ImageBear autosave session {}\n", std::process::id()),
        )
        .is_ok();
        if session_ready {
            // A crash can leave a broken, half-written snapshot. If no usable document came
            // back, clear the leftovers before the new marker makes the folder authoritative.
            if unclean && docs.is_empty() {
                clear_snapshot_files(&root);
            }
        }

        let pending = (!docs.is_empty()).then_some(PendingRecovery { docs });
        (
            Self {
                root: session_ready.then_some(root),
                lock: session_ready.then_some(lock),
                token,
            },
            pending,
        )
    }

    /// Whether this instance owns the recovery folder.
    pub(crate) fn enabled(&self) -> bool {
        self.root.is_some()
    }

    /// The snapshot path owned by `tab_id`, or `None` when the config folder is unavailable.
    pub(crate) fn snapshot_path(&self, tab_id: u64) -> Option<PathBuf> {
        self.root.as_ref().map(|root| {
            root.join(format!(
                "{SNAPSHOT_PREFIX}{:016x}-{tab_id:016x}.rpsd",
                self.token
            ))
        })
    }

    /// Removes one tab's snapshot and the atomic writer's backup, if present.
    pub(crate) fn remove_snapshot(&self, tab_id: u64) {
        let Some(path) = self.snapshot_path(tab_id) else {
            return;
        };
        remove_snapshot_file(&path);
    }

    /// Removes a snapshot path from a previous session after it has been re-snapshotted.
    pub(crate) fn remove_snapshot_path(&self, path: &Path) {
        remove_snapshot_file(path);
    }

    /// Deletes every snapshot in this session's folder but keeps its marker.
    pub(crate) fn clear_snapshots(&self) {
        let Some(root) = &self.root else {
            return;
        };
        clear_snapshot_files(root);
    }

    /// Removes the marker first, then the snapshots after a confirmed clean exit.
    /// Removing the marker first means an interrupted cleanup cannot look like a crash.
    pub(crate) fn end_session_clean(&mut self) {
        let Some(root) = self.root.take() else {
            return;
        };
        let _ = fs::remove_file(root.join(MARKER_NAME));
        clear_snapshot_files(&root);
        // Remove while the lock is still held. If a platform refuses because the lock file is
        // open, the empty folder is harmless and the next clean start discards it.
        let _ = fs::remove_dir_all(&root);
        self.lock.take();
    }
}

fn load_snapshots(root: &Path) -> Vec<RecoveredDoc> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut docs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_snapshot = name.starts_with(SNAPSHOT_PREFIX)
            && path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("rpsd"));
        if !is_snapshot {
            continue;
        }
        match load_rpsd_file(&path) {
            Ok(doc) => docs.push(RecoveredDoc { path, doc }),
            Err(_) => remove_snapshot_file(&path),
        }
    }
    docs.sort_by(|a, b| a.doc.name.cmp(&b.doc.name));
    docs
}

/// A token that keeps old snapshot names from colliding with the restored tabs' new names.
fn recovery_token() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let sequence = SESSION_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    nanos ^ ((std::process::id() as u64) << 32) ^ sequence
}

fn clear_snapshot_files(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(SNAPSHOT_PREFIX) && !name.starts_with(TEMP_PREFIX) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

fn remove_snapshot_file(path: &Path) {
    let _ = fs::remove_file(path);
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".bak");
    let _ = fs::remove_file(PathBuf::from(backup));
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::{ColorRgba8, save_rpsd_file};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let sequence = TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "imagebear-recovery-{label}-{}-{sequence}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create test directory");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn root(&self) -> PathBuf {
            self.0.join("recovery")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn document(name: &str) -> CanvasDoc {
        let mut doc = CanvasDoc::new_blank(name, 8, 8, Some(ColorRgba8::WHITE));
        doc.add_raster_layer("Edit");
        doc
    }

    #[test]
    fn snapshots_survive_a_crash_without_touching_the_saved_file() {
        let dir = TestDir::new("crash");
        let root = dir.root();
        let saved = dir.path().join("project.psd");
        fs::write(&saved, b"saved bytes").expect("seed saved file");

        let (store, pending) = RecoveryStore::begin_session(Some(root.clone()));
        assert!(pending.is_none());
        let snapshot = store.snapshot_path(7).unwrap();
        save_rpsd_file(&document("Project"), &snapshot).expect("write snapshot");
        assert_eq!(fs::read(&saved).unwrap(), b"saved bytes");
        assert!(snapshot.exists());
        drop(store);

        let (mut store, pending) = RecoveryStore::begin_session(Some(root.clone()));
        let pending = pending.expect("snapshots after a crash must prompt");
        assert_eq!(pending.docs.len(), 1);
        assert_eq!(pending.docs[0].doc.name, "Project");
        assert_eq!(pending.docs[0].path, snapshot);
        assert!(pending.docs[0].doc.history.is_modified());
        assert!(root.join(MARKER_NAME).exists());

        store.clear_snapshots();
        assert!(!snapshot.exists());
        assert!(root.join(MARKER_NAME).exists());
        store.end_session_clean();
        assert!(!root.exists());
        assert_eq!(fs::read(&saved).unwrap(), b"saved bytes");
    }

    #[test]
    fn a_second_instance_cannot_claim_a_live_recovery_folder() {
        let dir = TestDir::new("second-instance");
        let root = dir.root();
        let (first, _) = RecoveryStore::begin_session(Some(root.clone()));
        let snapshot = first.snapshot_path(1).unwrap();
        save_rpsd_file(&document("Live"), &snapshot).expect("write live snapshot");

        let (mut second, pending) = RecoveryStore::begin_session(Some(root.clone()));
        assert!(
            pending.is_none(),
            "live work must not be offered as recovery"
        );
        assert!(!second.enabled());
        second.clear_snapshots();
        assert!(
            snapshot.exists(),
            "second instance must not delete live work"
        );
        second.end_session_clean();
        assert!(snapshot.exists());
        drop(first);
    }

    #[test]
    fn a_clean_start_discards_stale_snapshots() {
        let dir = TestDir::new("clean");
        let root = dir.root();
        let (store, _) = RecoveryStore::begin_session(Some(root.clone()));
        let stale = store.snapshot_path(1).unwrap();
        save_rpsd_file(&document("Stale"), &stale).expect("write stale snapshot");
        assert!(stale.exists());
        fs::remove_file(root.join(MARKER_NAME)).expect("simulate marker removal");
        drop(store);

        let (mut store, pending) = RecoveryStore::begin_session(Some(root.clone()));
        assert!(pending.is_none());
        assert!(!stale.exists());
        store.end_session_clean();
    }

    #[test]
    fn corrupt_snapshots_are_ignored_and_removed() {
        let dir = TestDir::new("corrupt");
        let root = dir.root();
        let (store, _) = RecoveryStore::begin_session(Some(root.clone()));
        let corrupt = store.snapshot_path(1).unwrap();
        fs::write(&corrupt, b"not an rpsd").expect("seed corrupt snapshot");
        drop(store);

        let (mut store, pending) = RecoveryStore::begin_session(Some(root.clone()));
        assert!(pending.is_none());
        assert!(!corrupt.exists());
        store.end_session_clean();
    }

    #[test]
    fn removing_a_snapshot_clears_its_backup() {
        let dir = TestDir::new("backup");
        let root = dir.root();
        let (mut store, _) = RecoveryStore::begin_session(Some(root.clone()));
        let mut doc = document("Backup");
        let path = store.snapshot_path(3).unwrap();
        save_rpsd_file(&doc, &path).expect("first snapshot");
        doc.add_raster_layer("Second");
        save_rpsd_file(&doc, &path).expect("second snapshot");

        let mut backup = path.as_os_str().to_os_string();
        backup.push(".bak");
        assert!(Path::new(&backup).exists(), "atomic save keeps one backup");

        store.remove_snapshot(3);
        assert!(!path.exists());
        assert!(!Path::new(&backup).exists());
        store.end_session_clean();
    }
}
