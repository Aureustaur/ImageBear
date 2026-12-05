//! End-to-end tests for the `imagebear-cli` binary, using a PNG generated at runtime.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use editor_core::{CanvasDoc, ColorRgba8, load_image_file, save_png_file};

/// Path to the CLI binary under test.
///
/// `CARGO_BIN_EXE_imagebear-cli` is absolute and baked in when the tests are compiled, so it
/// dangles whenever the checkout has moved or been renamed since; the binary Cargo linked beside
/// the test binary is the same file.
fn bin() -> PathBuf {
    let reported = PathBuf::from(env!("CARGO_BIN_EXE_imagebear-cli"));
    if reported.is_file() {
        return reported;
    }
    let name = format!("imagebear-cli{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().expect("path to the test binary");
    exe.ancestors()
        .skip(1)
        .map(|dir| dir.join(&name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("no imagebear-cli binary at {}", reported.display()))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "imagebear-cli-{label}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn source_image(dir: &TempDir, width: u32, height: u32) -> PathBuf {
    let path = dir.path().join("source.png");
    let doc = CanvasDoc::new_blank("source.png", width, height, Some(ColorRgba8::WHITE));
    save_png_file(&doc, &path).expect("write source PNG");
    path
}

fn named_image(directory: &Path, name: &str, width: u32, height: u32) -> PathBuf {
    let path = directory.join(name);
    let doc = CanvasDoc::new_blank(name, width, height, Some(ColorRgba8::WHITE));
    save_png_file(&doc, &path).expect("write PNG");
    path
}

fn write_recipe(dir: &TempDir, json: &str) -> PathBuf {
    let path = dir.path().join("actions.json");
    fs::write(&path, json).expect("write actions file");
    path
}

fn run(args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .output()
        .expect("run imagebear-cli")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn convert_writes_a_jpeg_and_reports_success() {
    let dir = TempDir::new("convert");
    let input = source_image(&dir, 8, 4);
    let output = dir.path().join("out.jpg");

    let result = run(&[
        "convert",
        input.to_str().unwrap(),
        output.to_str().unwrap(),
        "--quality",
        "80",
    ]);

    assert!(result.status.success(), "stderr: {}", text(&result.stderr));
    let bytes = fs::read(&output).expect("read JPEG output");
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "output should be a JPEG");
    assert_eq!(load_image_file(&output).expect("reload JPEG").width, 8);
}

#[test]
fn convert_resizes_using_the_requested_filter() {
    let dir = TempDir::new("resize");
    let input = source_image(&dir, 8, 4);
    let output = dir.path().join("resized.png");

    let result = run(&[
        "convert",
        input.to_str().unwrap(),
        output.to_str().unwrap(),
        "--resize",
        "4x2",
        "--filter",
        "bilinear",
    ]);

    assert!(result.status.success(), "stderr: {}", text(&result.stderr));
    let resized = load_image_file(&output).expect("reload resized PNG");
    assert_eq!((resized.width, resized.height), (4, 2));
}

#[test]
fn info_reports_dimensions_and_layers() {
    let dir = TempDir::new("info");
    let input = source_image(&dir, 7, 3);

    let result = run(&["info", input.to_str().unwrap()]);

    assert!(result.status.success(), "stderr: {}", text(&result.stderr));
    let stdout = text(&result.stdout);
    assert!(stdout.contains("Size: 7 x 3 px"), "stdout: {stdout}");
    assert!(stdout.contains("Layers: 1"), "stdout: {stdout}");
}

#[test]
fn convert_rejects_an_unknown_output_extension() {
    let dir = TempDir::new("unknown");
    let input = source_image(&dir, 4, 4);
    let output = dir.path().join("out.xyz");

    let result = run(&["convert", input.to_str().unwrap(), output.to_str().unwrap()]);

    assert!(!result.status.success());
    let stderr = text(&result.stderr);
    assert!(
        stderr.contains("unsupported output extension '.xyz'"),
        "stderr: {stderr}"
    );
    assert!(!output.exists());
}

#[test]
fn batch_replays_a_recipe_on_every_image_in_a_folder() {
    let dir = TempDir::new("batch");
    let input = dir.path().join("in");
    fs::create_dir_all(&input).expect("create input dir");
    named_image(&input, "a.png", 8, 4);
    named_image(&input, "b.png", 4, 8);
    fs::write(input.join("notes.txt"), "not an image").expect("write stray file");
    let recipe = write_recipe(
        &dir,
        r#"{
  "format": "imagebear-actions",
  "version": 1,
  "steps": [
    {"step": "resize_image", "width": 4, "height": 2, "filter": "Nearest"},
    {"step": "adjustment", "op": "Invert"}
  ]
}
"#,
    );
    let output = dir.path().join("out");

    let result = run(&[
        "batch",
        input.to_str().unwrap(),
        "--recipe",
        recipe.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ]);

    assert!(result.status.success(), "stderr: {}", text(&result.stderr));
    for name in ["a.png", "b.png"] {
        let path = output.join(name);
        assert!(path.exists(), "missing output {name}");
        let doc = load_image_file(&path).expect("reload batch output");
        assert_eq!((doc.width, doc.height), (4, 2), "{name} dimensions");
        let layer = doc.layer(doc.active_layer_id).unwrap().as_raster().unwrap();
        assert_eq!(
            layer.tiles.get_pixel(0, 0),
            ColorRgba8::BLACK,
            "{name} should be inverted"
        );
    }
    let stdout = text(&result.stdout);
    assert!(
        stdout.contains("Applied 2 action(s) to 2 file(s)"),
        "stdout: {stdout}"
    );
}

#[test]
fn batch_rejects_an_unsupported_recipe_version() {
    let dir = TempDir::new("batchversion");
    let input = dir.path().join("in");
    fs::create_dir_all(&input).expect("create input dir");
    named_image(&input, "a.png", 4, 4);
    let recipe = write_recipe(
        &dir,
        r#"{"format": "imagebear-actions", "version": 2, "steps": []}"#,
    );
    let output = dir.path().join("out");

    let result = run(&[
        "batch",
        input.to_str().unwrap(),
        "--recipe",
        recipe.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ]);

    assert!(!result.status.success());
    assert!(
        text(&result.stderr).contains("unsupported actions version 2"),
        "stderr: {}",
        text(&result.stderr)
    );
    assert!(!output.join("a.png").exists());
}

#[test]
fn batch_dry_run_lists_files_without_writing() {
    let dir = TempDir::new("batchdry");
    let input = dir.path().join("in");
    fs::create_dir_all(&input).expect("create input dir");
    named_image(&input, "a.png", 4, 4);
    let recipe = write_recipe(
        &dir,
        r#"{"format": "imagebear-actions", "version": 1, "steps": []}"#,
    );
    let output = dir.path().join("out");

    let result = run(&[
        "batch",
        input.to_str().unwrap(),
        "--recipe",
        recipe.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
        "--dry-run",
    ]);

    assert!(result.status.success(), "stderr: {}", text(&result.stderr));
    assert!(
        !output.exists(),
        "dry run must not create the output folder"
    );
    assert!(
        text(&result.stdout).contains("Dry run: 1 file(s)"),
        "stdout: {}",
        text(&result.stdout)
    );
}

#[test]
fn batch_requires_a_recipe_and_an_output_folder() {
    let dir = TempDir::new("batchargs");
    let input = dir.path().join("in");
    fs::create_dir_all(&input).expect("create input dir");

    let result = run(&["batch", input.to_str().unwrap()]);

    assert!(!result.status.success());
    let stderr = text(&result.stderr);
    assert!(stderr.contains("batch needs --recipe"), "stderr: {stderr}");
}

#[test]
fn convert_rejects_invalid_resize_values() {
    let dir = TempDir::new("badresize");
    let input = source_image(&dir, 4, 4);
    let output = dir.path().join("out.png");

    let result = run(&[
        "convert",
        input.to_str().unwrap(),
        output.to_str().unwrap(),
        "--resize",
        "0x4",
    ]);

    assert!(!result.status.success());
    assert!(text(&result.stderr).contains("dimensions must be at least 1"));
}
