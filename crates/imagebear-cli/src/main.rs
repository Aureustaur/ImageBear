//! Headless command-line frontend for ImageBear's `editor-core`.
//!
//! This binary never touches `editor-app`: it opens documents through the same core loaders the
//! desktop shell uses, applies an optional resize or a recorded actions recipe, and exports
//! through `export_document_to_file`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use editor_core::{
    CanvasDoc, ColorRgba8, ExportFormat, ExportOptions, Recipe, ResampleFilter, apply_recipe,
    export_document_to_file, load_image_file, load_psd_file, load_rpsd_file, open_svg_file,
};

const USAGE: &str = "\
Usage:
  imagebear-cli convert <input> <output> [--resize WxH] [--filter lanczos3|bicubic|bilinear|nearest] [--quality 1-100]
  imagebear-cli info <input>
  imagebear-cli batch <input-dir> --recipe <file> --output <dir> [--format png|jpeg|webp|gif|tiff|bmp|tga|ico|svg|psd|rpsd] [--quality 1-100] [--recursive] [--dry-run]
  imagebear-cli --help

Input formats:  PSD, RPSD, SVG, PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO
Output formats: PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG, PSD, RPSD
The output format is inferred from the output file extension.

batch replays one actions recipe on every supported image in a folder, in sorted order.
Source files are never modified; outputs are written under --output in the same relative
layout. A file that fails is reported and the rest of the batch still runs; the exit status
is 1 when any file failed.
";

fn main() {
    if let Err(message) = run(std::env::args().skip(1)) {
        eprintln!("imagebear-cli: {message}");
        std::process::exit(1);
    }
}

fn run<I>(args: I) -> Result<(), String>
where
    I: IntoIterator<Item = String>,
{
    let args: Vec<String> = args.into_iter().collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{USAGE}");
        return Ok(());
    }
    let Some((command, rest)) = args.split_first() else {
        return Err(format!("missing command\n\n{USAGE}"));
    };
    match command.as_str() {
        "convert" => convert(rest),
        "info" => info(rest),
        "batch" => batch(rest),
        other => Err(format!("unknown command '{other}'\n\n{USAGE}")),
    }
}

fn convert(args: &[String]) -> Result<(), String> {
    let args = parse_convert(args)?;
    let format = output_format(&args.output)?;
    let mut doc = load_document(&args.input)?;
    if let Some((width, height)) = args.resize {
        doc.resize_image(width, height, args.filter);
    }
    let opts = ExportOptions {
        format,
        jpeg_quality: args.quality,
        jpeg_matte: ColorRgba8::WHITE,
    };
    export_document_to_file(&doc, &args.output, opts)?;
    println!(
        "Wrote {} ({} x {} px, {})",
        args.output.display(),
        doc.width,
        doc.height,
        format.extension().to_ascii_uppercase()
    );
    Ok(())
}

fn info(args: &[String]) -> Result<(), String> {
    let [input] = args else {
        return Err(format!("info expects exactly one input path\n\n{USAGE}"));
    };
    let doc = load_document(Path::new(input))?;
    println!("Name: {}", doc.name);
    println!("Size: {} x {} px", doc.width, doc.height);
    println!("Resolution: {:.0} dpi", doc.dpi);
    println!("Layers: {}", doc.layers.len());
    for (index, layer) in doc.layers.iter().enumerate() {
        let hidden = if layer.visible { "" } else { " (hidden)" };
        println!("  {}. {}{}", index + 1, layer.name, hidden);
    }
    Ok(())
}

struct BatchArgs {
    input: PathBuf,
    recipe: PathBuf,
    output: PathBuf,
    format: ExportFormat,
    quality: u8,
    recursive: bool,
    dry_run: bool,
}

fn batch(args: &[String]) -> Result<(), String> {
    let args = parse_batch(args)?;
    let recipe = Recipe::load(&args.recipe)?;
    if !args.input.is_dir() {
        return Err(format!(
            "batch input '{}' is not a directory",
            args.input.display()
        ));
    }
    let files = collect_inputs(&args.input, args.recursive, &args.output)?;
    if files.is_empty() {
        return Err(format!(
            "no supported images found in '{}'",
            args.input.display()
        ));
    }
    if !args.dry_run {
        fs::create_dir_all(&args.output).map_err(|error| {
            format!(
                "could not create output directory '{}': {error}",
                args.output.display()
            )
        })?;
    }

    let mut used = HashSet::new();
    let mut failures = Vec::new();
    let mut written = 0_usize;
    for input in &files {
        let output = batch_output_path(&args.input, input, &args.output, args.format, &mut used);
        if args.dry_run {
            println!(
                "{} -> {} ({} actions)",
                input.display(),
                output.display(),
                recipe.len()
            );
            continue;
        }
        match render_with_recipe(input, &recipe, &output, args.format, args.quality) {
            Ok((width, height)) => {
                written += 1;
                println!(
                    "{} -> {} ({} x {} px)",
                    input.display(),
                    output.display(),
                    width,
                    height
                );
            }
            Err(error) => failures.push(format!("{}: {error}", input.display())),
        }
    }

    if args.dry_run {
        println!(
            "Dry run: {} file(s), {} action(s) per file, nothing written",
            files.len(),
            recipe.len()
        );
        return Ok(());
    }
    if !failures.is_empty() {
        for failure in &failures {
            eprintln!("imagebear-cli: {failure}");
        }
        return Err(format!(
            "{} of {} file(s) failed",
            failures.len(),
            files.len()
        ));
    }
    println!(
        "Applied {} action(s) to {} file(s) in {}",
        recipe.len(),
        written,
        args.output.display()
    );
    Ok(())
}

fn parse_batch(args: &[String]) -> Result<BatchArgs, String> {
    let mut positionals: Vec<&str> = Vec::new();
    let mut recipe = None;
    let mut output = None;
    let mut format = ExportFormat::Png;
    let mut quality = 90_u8;
    let mut recursive = false;
    let mut dry_run = false;
    let mut index = 0;

    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--recipe" => {
                recipe = Some(PathBuf::from(option_value(args, index, "--recipe")?));
                index += 2;
            }
            "--output" => {
                output = Some(PathBuf::from(option_value(args, index, "--output")?));
                index += 2;
            }
            "--format" => {
                format = parse_format(option_value(args, index, "--format")?)?;
                index += 2;
            }
            "--quality" => {
                quality = parse_quality(option_value(args, index, "--quality")?)?;
                index += 2;
            }
            "--recursive" => {
                recursive = true;
                index += 1;
            }
            "--dry-run" => {
                dry_run = true;
                index += 1;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown option '{arg}'\n\n{USAGE}"));
            }
            _ => {
                positionals.push(arg);
                index += 1;
            }
        }
    }

    let [input] = positionals.as_slice() else {
        return Err(format!(
            "batch expects exactly one input directory\n\n{USAGE}"
        ));
    };
    let recipe = recipe.ok_or_else(|| format!("batch needs --recipe <file>\n\n{USAGE}"))?;
    let output = output.ok_or_else(|| format!("batch needs --output <dir>\n\n{USAGE}"))?;
    Ok(BatchArgs {
        input: PathBuf::from(input),
        recipe,
        output,
        format,
        quality,
        recursive,
        dry_run,
    })
}

fn option_value<'a>(args: &'a [String], index: usize, name: &str) -> Result<&'a str, String> {
    args.get(index + 1)
        .map(String::as_str)
        .ok_or_else(|| format!("{name} needs a value"))
}

/// Renders one batch input through the recipe and writes it under `output`.
fn render_with_recipe(
    input: &Path,
    recipe: &Recipe,
    output: &Path,
    format: ExportFormat,
    quality: u8,
) -> Result<(u32, u32), String> {
    let mut doc = load_document(input)?;
    apply_recipe(&mut doc, recipe)?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create '{}': {error}", parent.display()))?;
    }
    let opts = ExportOptions {
        format,
        jpeg_quality: quality,
        jpeg_matte: ColorRgba8::WHITE,
    };
    export_document_to_file(&doc, output, opts)?;
    Ok((doc.width, doc.height))
}

/// Lists every supported image below `root`, sorted by path, skipping the output directory.
///
/// The output directory is skipped so running the same batch twice over a folder that contains
/// it cannot feed its own exports back into the next run.
fn collect_inputs(root: &Path, recursive: bool, output: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory)
            .map_err(|error| format!("could not read '{}': {error}", directory.display()))?;
        for entry in entries {
            let entry = entry
                .map_err(|error| format!("could not read '{}': {error}", directory.display()))?;
            let path = entry.path();
            let file_type = entry
                .file_type()
                .map_err(|error| format!("could not inspect '{}': {error}", path.display()))?;
            if under(&path, output) {
                continue;
            }
            if file_type.is_dir() {
                if recursive {
                    pending.push(path);
                }
            } else if supported_input_extension(&path).is_some() {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn batch_output_path(
    root: &Path,
    input: &Path,
    output_root: &Path,
    format: ExportFormat,
    used: &mut HashSet<PathBuf>,
) -> PathBuf {
    let relative = input.strip_prefix(root).unwrap_or(input);
    let stem = relative
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".to_string());
    let mut directory = output_root.to_path_buf();
    if let Some(parent) = relative.parent()
        && !parent.as_os_str().is_empty()
    {
        directory = directory.join(parent);
    }
    let extension = format.extension();
    let mut target = directory.join(format!("{stem}.{extension}"));
    let mut suffix = 2_u32;
    while used.contains(&target) {
        target = directory.join(format!("{stem}-{suffix}.{extension}"));
        suffix += 1;
    }
    used.insert(target.clone());
    target
}

fn under(path: &Path, root: &Path) -> bool {
    if path.starts_with(root) {
        return true;
    }
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(path), Ok(root)) => path.starts_with(root),
        _ => false,
    }
}

fn supported_input_extension(path: &Path) -> Option<String> {
    let extension = extension(path)?;
    matches!(
        extension.as_str(),
        "psd"
            | "rpsd"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "tif"
            | "tiff"
            | "bmp"
            | "tga"
            | "ico"
    )
    .then_some(extension)
}

fn parse_format(text: &str) -> Result<ExportFormat, String> {
    match text.to_ascii_lowercase().as_str() {
        "png" => Ok(ExportFormat::Png),
        "jpg" | "jpeg" => Ok(ExportFormat::Jpeg),
        "webp" => Ok(ExportFormat::WebP),
        "gif" => Ok(ExportFormat::Gif),
        "tif" | "tiff" => Ok(ExportFormat::Tiff),
        "bmp" => Ok(ExportFormat::Bmp),
        "tga" => Ok(ExportFormat::Tga),
        "ico" => Ok(ExportFormat::Ico),
        "svg" => Ok(ExportFormat::Svg),
        "psd" => Ok(ExportFormat::Psd),
        "rpsd" => Ok(ExportFormat::Rpsd),
        _ => Err(format!(
            "unknown --format '{text}'; expected png, jpeg, webp, gif, tiff, bmp, tga, ico, svg, psd, or rpsd"
        )),
    }
}

struct ConvertArgs {
    input: PathBuf,
    output: PathBuf,
    resize: Option<(u32, u32)>,
    filter: ResampleFilter,
    quality: u8,
}

fn parse_convert(args: &[String]) -> Result<ConvertArgs, String> {
    let mut positionals: Vec<&str> = Vec::new();
    let mut resize = None;
    let mut filter = ResampleFilter::Lanczos3;
    let mut quality = 90_u8;
    let mut index = 0;

    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--resize" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--resize needs a WxH value".to_string())?;
                resize = Some(parse_size(value)?);
                index += 2;
            }
            "--filter" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--filter needs a value".to_string())?;
                filter = parse_filter(value)?;
                index += 2;
            }
            "--quality" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--quality needs a value from 1 to 100".to_string())?;
                quality = parse_quality(value)?;
                index += 2;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown option '{arg}'\n\n{USAGE}"));
            }
            _ => {
                positionals.push(arg);
                index += 1;
            }
        }
    }

    let [input, output] = positionals.as_slice() else {
        return Err(format!(
            "convert expects an input and an output path\n\n{USAGE}"
        ));
    };
    Ok(ConvertArgs {
        input: PathBuf::from(input),
        output: PathBuf::from(output),
        resize,
        filter,
        quality,
    })
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (width, height) = text
        .split_once('x')
        .or_else(|| text.split_once('X'))
        .ok_or_else(|| format!("invalid --resize '{text}'; expected WxH, for example 1920x1080"))?;
    let width: u32 = width
        .parse()
        .map_err(|_| format!("invalid --resize width in '{text}'"))?;
    let height: u32 = height
        .parse()
        .map_err(|_| format!("invalid --resize height in '{text}'"))?;
    if width == 0 || height == 0 {
        return Err(format!(
            "invalid --resize '{text}'; dimensions must be at least 1"
        ));
    }
    if width > 16_384 || height > 16_384 {
        return Err(format!(
            "invalid --resize '{text}'; dimensions must be at most 16384"
        ));
    }
    Ok((width, height))
}

fn parse_filter(text: &str) -> Result<ResampleFilter, String> {
    match text.to_ascii_lowercase().as_str() {
        "lanczos3" => Ok(ResampleFilter::Lanczos3),
        "bicubic" => Ok(ResampleFilter::Bicubic),
        "bilinear" => Ok(ResampleFilter::Bilinear),
        "nearest" => Ok(ResampleFilter::Nearest),
        _ => Err(format!(
            "unknown --filter '{text}'; expected lanczos3, bicubic, bilinear, or nearest"
        )),
    }
}

fn parse_quality(text: &str) -> Result<u8, String> {
    let quality: u16 = text
        .parse()
        .map_err(|_| format!("invalid --quality '{text}'; expected 1 to 100"))?;
    if !(1..=100).contains(&quality) {
        return Err(format!("invalid --quality '{text}'; expected 1 to 100"));
    }
    Ok(quality as u8)
}

fn load_document(path: &Path) -> Result<CanvasDoc, String> {
    let extension = extension(path)
        .ok_or_else(|| format!("input '{}' has no file extension", path.display()))?;
    let loaded = match extension.as_str() {
        "psd" => load_psd_file(path),
        "rpsd" => load_rpsd_file(path),
        "svg" => open_svg_file(path),
        _ => load_image_file(path),
    };
    loaded.map_err(|error| format!("failed to open '{}': {error}", path.display()))
}

fn output_format(path: &Path) -> Result<ExportFormat, String> {
    let extension = extension(path)
        .ok_or_else(|| format!("output '{}' has no file extension", path.display()))?;
    let format = match extension.as_str() {
        "png" => ExportFormat::Png,
        "jpg" | "jpeg" => ExportFormat::Jpeg,
        "webp" => ExportFormat::WebP,
        "gif" => ExportFormat::Gif,
        "tif" | "tiff" => ExportFormat::Tiff,
        "bmp" => ExportFormat::Bmp,
        "tga" => ExportFormat::Tga,
        "ico" => ExportFormat::Ico,
        "svg" => ExportFormat::Svg,
        "psd" => ExportFormat::Psd,
        "rpsd" => ExportFormat::Rpsd,
        _ => {
            return Err(format!(
                "unsupported output extension '.{extension}'; supported: png, jpg, jpeg, webp, gif, tif, tiff, bmp, tga, ico, svg, psd, rpsd"
            ));
        }
    };
    Ok(format)
}

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
}
