//! Persisted recent-file and last-session path lists.
//!
//! These sidecar files hold paths only. They never point at a recovery snapshot and are
//! separate from the user's saved documents.

use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const MAX_RECENT_FILES: usize = 10;

/// Most-recently-used file paths, newest first.
pub(crate) struct RecentFiles {
    path: Option<PathBuf>,
    files: Vec<PathBuf>,
}

impl RecentFiles {
    pub(crate) fn load(path: Option<PathBuf>) -> Self {
        let files = path.as_deref().map(read_paths).unwrap_or_default();
        let files = unique_paths(files)
            .into_iter()
            .take(MAX_RECENT_FILES)
            .collect();
        Self { path, files }
    }

    #[inline]
    pub(crate) fn paths(&self) -> &[PathBuf] {
        &self.files
    }

    /// Moves `path` to the front and persists the list, returning whether it changed.
    pub(crate) fn remember(&mut self, path: &Path) -> bool {
        let path = path.to_path_buf();
        if self.files.first() == Some(&path) {
            return false;
        }
        self.files.retain(|existing| existing != &path);
        self.files.insert(0, path);
        self.files.truncate(MAX_RECENT_FILES);
        self.save();
        true
    }

    /// Removes every entry for `path`, returning whether the list changed.
    pub(crate) fn forget(&mut self, path: &Path) -> bool {
        let before = self.files.len();
        self.files.retain(|existing| existing != path);
        let changed = self.files.len() != before;
        if changed {
            self.save();
        }
        changed
    }

    fn save(&self) {
        if let Some(path) = &self.path {
            write_paths(path, &self.files);
        }
    }
}

/// A short display name for menus; the full path belongs in a hover tooltip.
pub(crate) fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

pub(crate) fn load_last_session(path: Option<PathBuf>) -> Vec<PathBuf> {
    unique_paths(path.as_deref().map(read_paths).unwrap_or_default())
}

pub(crate) fn save_last_session(path: Option<&Path>, paths: &[PathBuf]) {
    if let Some(path) = path {
        write_paths(path, &unique_paths(paths.to_vec()));
    }
}

fn unique_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut unique = Vec::new();
    for path in paths {
        if unique.contains(&path) {
            continue;
        }
        unique.push(path);
    }
    unique
}

fn read_paths(path: &Path) -> Vec<PathBuf> {
    fs::read_to_string(path)
        .map(|text| {
            text.lines()
                .map(|line| line.trim_end_matches('\r'))
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

fn write_paths(path: &Path, paths: &[PathBuf]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let mut text = String::new();
    for path in paths {
        text.push_str(&path.to_string_lossy());
        text.push('\n');
    }
    let tmp = path.with_extension("tmp");
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let sequence = TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "imagebear-recent-{label}-{}-{sequence}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create test directory");
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn recent_files_stay_unique_in_mru_order_and_persist() {
        let dir = TestDir::new("mru");
        let list = dir.path("recent-files");
        let mut recent = RecentFiles::load(Some(list.clone()));
        let first = PathBuf::from("/tmp/Photo #1/art.psd");
        let second = PathBuf::from("/tmp/Photo #1/other.psd");

        assert!(recent.remember(&first));
        assert!(recent.remember(&second));
        assert_eq!(recent.paths(), &[second.clone(), first.clone()]);
        assert!(!recent.remember(&second), "already the front");
        assert_eq!(recent.paths(), &[second.clone(), first.clone()]);

        let reloaded = RecentFiles::load(Some(list.clone()));
        assert_eq!(reloaded.paths(), &[second.clone(), first.clone()]);

        assert!(!recent.forget(Path::new("/tmp/missing.psd")));
        assert!(recent.forget(&first));
        assert_eq!(recent.paths(), std::slice::from_ref(&second));
        assert_eq!(
            RecentFiles::load(Some(list)).paths(),
            std::slice::from_ref(&second)
        );
    }

    #[test]
    fn recent_files_are_capped_and_display_names_hide_the_folder() {
        let dir = TestDir::new("cap");
        let list = dir.path("recent-files");
        let mut recent = RecentFiles::load(Some(list));
        for index in 0..MAX_RECENT_FILES + 2 {
            recent.remember(&PathBuf::from(format!("/tmp/ImageBear/file-{index}.psd")));
        }

        assert_eq!(recent.paths().len(), MAX_RECENT_FILES);
        assert_eq!(
            display_name(&recent.paths()[0]),
            format!("file-{}.psd", MAX_RECENT_FILES + 1)
        );
        assert_eq!(display_name(Path::new("/")), "/");
    }

    #[test]
    fn last_session_round_trips_and_dedupes_paths() {
        let dir = TestDir::new("session");
        let list = dir.path("last-session");
        let paths = vec![
            PathBuf::from("/tmp/ImageBear/one.psd"),
            PathBuf::from("/tmp/ImageBear/two.rpsd"),
            PathBuf::from("/tmp/ImageBear/one.psd"),
        ];
        write_paths(&list, &paths);

        assert_eq!(
            load_last_session(Some(list.clone())),
            vec![
                PathBuf::from("/tmp/ImageBear/one.psd"),
                PathBuf::from("/tmp/ImageBear/two.rpsd")
            ]
        );

        save_last_session(Some(&list), &paths[..2]);
        assert_eq!(
            load_last_session(Some(list)),
            vec![
                PathBuf::from("/tmp/ImageBear/one.psd"),
                PathBuf::from("/tmp/ImageBear/two.rpsd")
            ]
        );
    }
}
