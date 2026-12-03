//! Headless command-line frontend for PhotoBear's `editor-core`.
//!
//! This binary never touches `editor-app`: it opens documents through the same core loaders the
//! desktop shell uses, applies an optional resize, and exports through `export_document_to_file`.

use std::path::{Path, PathBuf};

use editor_core::{
    CanvasDoc, ColorRgba8, ExportFormat, ExportOptions, ResampleFilter, export_document_to_file,
    load_image_file, load_psd_file, load_rpsd_file, open_svg_file,
};

const USAGE: &str = "\
Usage:
  photobear-cli convert <input> <output> [--resize WxH] [--filter lanczos3|bicubic|bilinear|nearest] [--quality 1-100]
  photobear-cli info <input>
  photobear-cli --help

Input formats:  PSD, RPSD, SVG, PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO
Output formats: PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG, PSD, RPSD
The output format is inferred from the output file extension.
";

fn main() {
    if let Err(message) = run(std::env::args().skip(1)) {
        eprintln!("photobear-cli: {message}");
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
