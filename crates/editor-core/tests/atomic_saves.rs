//! Public save entry points must all replace atomically and retain the previous version.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use editor_core::{
    CanvasDoc, ColorRgba8, ExportFormat, ExportOptions, export_document_to_file, save_png_file,
    save_psd_file, save_rpsd_file, save_svg_file,
};

fn backup_path(path: &Path) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_os_string();
    name.push(".bak");
    PathBuf::from(name)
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

fn save_twice(dir: &Path, name: &str, save: impl Fn(&Path)) {
    let path = dir.join(name);
    save(&path);
    let first = fs::read(&path).expect("read first save");
    assert!(!first.is_empty(), "{name} produced an empty file");

    save(&path);
    assert_eq!(
        fs::read(backup_path(&path)).expect("read backup"),
        first,
        "{name} should keep the previous file as its backup"
    );
    assert_no_temp_files(dir);
}

#[test]
fn every_public_save_path_keeps_one_backup() {
    let dir = std::env::temp_dir().join(format!("imagebear-atomic-public-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");

    let doc = CanvasDoc::new_blank(
        "AtomicSave",
        8,
        8,
        Some(ColorRgba8::from_rgba(40, 120, 220, 255)),
    );

    save_twice(&dir, "project.psd", |path| {
        save_psd_file(&doc, path).expect("save PSD")
    });
    save_twice(&dir, "project.rpsd", |path| {
        save_rpsd_file(&doc, path).expect("save RPSD")
    });
    save_twice(&dir, "artwork.svg", |path| {
        save_svg_file(&doc, path).expect("save SVG")
    });
    save_twice(&dir, "flattened.png", |path| {
        save_png_file(&doc, path).expect("save PNG")
    });
    save_twice(&dir, "export.jpg", |path| {
        export_document_to_file(
            &doc,
            path,
            ExportOptions {
                format: ExportFormat::Jpeg,
                ..Default::default()
            },
        )
        .expect("export JPEG")
    });

    let _ = fs::remove_dir_all(&dir);
}
