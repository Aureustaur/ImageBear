//! Crash-safe file replacement for document saves and exports.
//!
//! A save writes a sibling temporary file, flushes and syncs it, preserves the previous
//! destination as one `.bak` file, then atomically renames the temporary file into place. A
//! failure before the final rename leaves the destination untouched; a failure after the backup
//! is made leaves both the original destination and its backup available.

#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to `path` through a sibling temporary file.
///
/// The temporary file is synced before it replaces the destination with an atomic rename. If the
/// destination already exists, its previous contents are kept at `<path>.bak`.
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    write_file_atomic_with(&RealFs, path, bytes)
}

fn write_file_atomic_with(
    fs_impl: &dyn AtomicWriteFs,
    path: &Path,
    bytes: &[u8],
) -> Result<(), String> {
    let display = path.display();
    let mut temp = sibling_temp_path(path);

    // A crashed save can leave a temp file behind. Never overwrite one that another save owns.
    let mut retries = 0_u32;
    loop {
        match fs_impl.write_temp(&temp, bytes) {
            Ok(()) => break,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists && retries < 7 => {
                retries += 1;
                temp = sibling_temp_path(path);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                // The colliding file belongs to another save; never remove it.
                return Err(format!(
                    "could not create a unique temporary file for {display}: {err}"
                ));
            }
            Err(err) => {
                fs_impl.remove_if_exists(&temp);
                return Err(format!(
                    "could not write temporary file for {display}: {err}"
                ));
            }
        }
    }

    if fs_impl.exists(path) {
        let backup = backup_path(path);
        if let Err(err) = fs_impl.backup(path, &backup) {
            fs_impl.remove_if_exists(&temp);
            return Err(format!("could not back up {display}: {err}"));
        }
    }

    if let Err(err) = fs_impl.rename(&temp, path) {
        fs_impl.remove_if_exists(&temp);
        return Err(format!("could not replace {display}: {err}"));
    }

    // The rename is the commit point. Syncing the parent directory makes that rename durable
    // where the platform supports opening a directory, and is best-effort elsewhere.
    fs_impl.sync_parent(path);
    Ok(())
}

/// The file operations used by [`write_file_atomic_with`], isolated so failure paths can be
/// exercised without relying on real disk errors.
trait AtomicWriteFs {
    fn write_temp(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    fn exists(&self, path: &Path) -> bool;
    fn backup(&self, source: &Path, backup: &Path) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove_if_exists(&self, path: &Path);
    fn sync_parent(&self, path: &Path);
}

struct RealFs;

impl AtomicWriteFs for RealFs {
    fn write_temp(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn backup(&self, source: &Path, backup: &Path) -> io::Result<()> {
        match fs::remove_file(backup) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }

        // A hard link keeps the previous version without copying a potentially large document.
        // Filesystems that do not support links (or Windows shares) fall back to a copy.
        if fs::hard_link(source, backup).is_ok() {
            return Ok(());
        }

        if let Err(err) = fs::copy(source, backup) {
            let _ = fs::remove_file(backup);
            return Err(err);
        }
        // Best-effort durability for the copy fallback; some platforms refuse fsync on a
        // read-only handle, and the destination is still intact at this point.
        let _ = OpenOptions::new()
            .read(true)
            .write(true)
            .open(backup)
            .and_then(|file| file.sync_all());
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn remove_if_exists(&self, path: &Path) {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(_) => {}
        }
    }

    fn sync_parent(&self, path: &Path) {
        #[cfg(unix)]
        {
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let _ = File::open(parent).and_then(|dir| dir.sync_all());
        }
        #[cfg(not(unix))]
        {
            let _ = path;
        }
    }
}

/// Builds a hidden temporary path in the destination's directory so the final rename stays on one
/// filesystem and is atomic.
fn sibling_temp_path(path: &Path) -> PathBuf {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(".imagebear-{}-{sequence}.tmp", std::process::id()))
}

fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".bak");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let sequence = TEST_DIR_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "imagebear-atomic-{label}-{}-{sequence}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create test directory");
            Self(dir)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn assert_no_temp_files(dir: &Path) {
        for entry in fs::read_dir(dir).expect("read test directory") {
            let name = entry.expect("directory entry").file_name();
            assert!(
                !name.to_string_lossy().starts_with(".imagebear-"),
                "temporary file left behind: {}",
                name.to_string_lossy()
            );
        }
    }

    #[derive(Default)]
    struct FailingFs {
        fail_write: bool,
        fail_backup: bool,
        fail_rename: bool,
    }

    impl AtomicWriteFs for FailingFs {
        fn write_temp(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            if self.fail_write {
                fs::write(path, b"partial")?;
                return Err(io::Error::other("injected temp write failure"));
            }
            RealFs.write_temp(path, bytes)
        }

        fn exists(&self, path: &Path) -> bool {
            RealFs.exists(path)
        }

        fn backup(&self, source: &Path, backup: &Path) -> io::Result<()> {
            if self.fail_backup {
                return Err(io::Error::other("injected backup failure"));
            }
            RealFs.backup(source, backup)
        }

        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            if self.fail_rename {
                return Err(io::Error::other("injected rename failure"));
            }
            RealFs.rename(from, to)
        }

        fn remove_if_exists(&self, path: &Path) {
            RealFs.remove_if_exists(path);
        }

        fn sync_parent(&self, path: &Path) {
            RealFs.sync_parent(path);
        }
    }

    #[test]
    fn replaces_destination_and_keeps_one_backup() {
        let dir = TestDir::new("success");
        let path = dir.file("project.psd");
        fs::write(&path, b"version one").expect("seed destination");

        write_file_atomic(&path, b"version two").expect("first atomic save");
        assert_eq!(fs::read(&path).unwrap(), b"version two");
        assert_eq!(fs::read(backup_path(&path)).unwrap(), b"version one");

        write_file_atomic(&path, b"version three").expect("second atomic save");
        assert_eq!(fs::read(&path).unwrap(), b"version three");
        assert_eq!(fs::read(backup_path(&path)).unwrap(), b"version two");
        assert!(!backup_path(&backup_path(&path)).exists());
        assert_no_temp_files(&dir.0);
    }

    #[test]
    fn first_save_does_not_create_a_backup() {
        let dir = TestDir::new("new-file");
        let path = dir.file("new.rpsd");

        write_file_atomic(&path, b"first").expect("atomic save");
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert!(!backup_path(&path).exists());
        assert_no_temp_files(&dir.0);
    }

    #[test]
    fn temp_write_failure_leaves_destination_untouched() {
        let dir = TestDir::new("write-failure");
        let path = dir.file("project.rpsd");
        fs::write(&path, b"original").expect("seed destination");

        let err = write_file_atomic_with(
            &FailingFs {
                fail_write: true,
                ..Default::default()
            },
            &path,
            b"replacement",
        )
        .expect_err("temp write should fail");

        assert!(err.contains("temporary file"), "{err}");
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert!(!backup_path(&path).exists());
        assert_no_temp_files(&dir.0);
    }

    #[test]
    fn backup_failure_leaves_destination_untouched() {
        let dir = TestDir::new("backup-failure");
        let path = dir.file("project.psd");
        fs::write(&path, b"original").expect("seed destination");

        let err = write_file_atomic_with(
            &FailingFs {
                fail_backup: true,
                ..Default::default()
            },
            &path,
            b"replacement",
        )
        .expect_err("backup should fail");

        assert!(err.contains("back up"), "{err}");
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert!(!backup_path(&path).exists());
        assert_no_temp_files(&dir.0);
    }

    #[test]
    fn rename_failure_keeps_original_and_its_backup() {
        let dir = TestDir::new("rename-failure");
        let path = dir.file("project.psd");
        fs::write(&path, b"original").expect("seed destination");

        let err = write_file_atomic_with(
            &FailingFs {
                fail_rename: true,
                ..Default::default()
            },
            &path,
            b"replacement",
        )
        .expect_err("rename should fail");

        assert!(err.contains("replace"), "{err}");
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read(backup_path(&path)).unwrap(), b"original");
        assert_no_temp_files(&dir.0);
    }
}
