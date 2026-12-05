<div align="center">
  <a id="readme-top"></a>
  <img src="assets/imagebear-icon.svg" alt="ImageBear logo" width="96" height="96" />

  # ImageBear

  **A local-first raster and vector image editor built in Rust**

  [![Version: v2.0.1](https://img.shields.io/badge/Version-v2.0.1-success.svg)](https://github.com/morganlowe/ImageBear/releases)
  [![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)
  [![Platform: Linux | Windows | macOS](https://img.shields.io/badge/Platform-Linux_%7C_Windows_%7C_macOS-orange.svg)](#install)
  [![Stack: Rust | egui](https://img.shields.io/badge/Stack-Rust_%7C_egui-red.svg)](#architecture)
  [![Local: No AI | No Cloud | No Telemetry](https://img.shields.io/badge/Local-No_AI_%7C_No_Cloud_%7C_No_Telemetry-success.svg)](#why-imagebear)

  [**Releases**](https://github.com/morganlowe/ImageBear/releases) - [**Report Bug**](https://github.com/morganlowe/ImageBear/issues) - [**Request Feature**](https://github.com/morganlowe/ImageBear/issues) - [**Security**](SECURITY.md)

  ---

  [Why ImageBear](#why-imagebear) - [Features](#features) - [Formats](#supported-formats) - [Install](#install) - [Build](#build-from-source) - [CLI](#command-line) - [Architecture](#architecture) - [Compatibility](COMPATIBILITY.md) - [Shortcuts](#keyboard-shortcuts) - [License](#license)
</div>

---

ImageBear is a fast, lightweight desktop image editor written in pure Rust. It combines a
sparse-tile raster engine with vector paths, editable text, layer styles, animation, and a
layer-based desktop interface. The document engine is fully separated from the UI and has no GUI
dependencies.

ImageBear is designed for local ownership: no generative AI, no cloud APIs, no accounts, no
upload step, and no telemetry. Open a file, edit it, save it, and keep it on your machine.

## Which App Do I Need?

| Goal | Application |
| :--- | :--- |
| Edit images, composites, vectors, text, and animation | **ImageBear** |
| Cut vinyl, make signs, or send jobs to a plotter | **CutBear** |
| Edit a design and then cut it | Install both; save an RPSD or PSD in ImageBear, then open it in CutBear |

ImageBear and CutBear are separate downloads with separate release notes. CutBear is the
local-first cutter application and CLI at [github.com/morganlowe/CutBear](https://github.com/morganlowe/CutBear).

## Upgrading from PhotoBear

ImageBear is the new name for PhotoBear. Releases through 1.2.2 were published as PhotoBear.
Existing RPSD and PSD projects open unchanged. Preferences, recent files, and autosave recovery
snapshots migrate automatically on first launch; `PHOTOBEAR_CONFIG` and `PHOTOBEAR_BACKEND`
remain accepted as legacy aliases.

PhotoBear 1.1.0 bundled the cutter workspace. Starting with 1.2.0, image editing and vinyl
cutting are separate downloads. Install CutBear from its
[releases page](https://github.com/morganlowe/CutBear/releases) if you need cutter features.

On Windows, an upgrade keeps the existing install folder name; delete the old folder after
installing if you want a clean directory. The Linux package replaces the old `photobear`
package through its package conflicts.

## Why ImageBear?

Most modern image editors assume an account, a subscription, or a remote service. ImageBear takes
the opposite approach:

- **Local and deterministic.** All raster, vector, compositing, and retouching work runs on your
  hardware. The editor ships with no network features.
- **Small and focused.** The application is a native `egui`/`eframe` shell over a reusable Rust
  document core, without a browser runtime or an Electron layer.
- **Familiar editing model.** Menus, tools, options, docks, layers, history, paths, channels, and
  the timeline follow a classic desktop workflow instead of hiding it behind a simplified wizard.
- **Files stay portable.** Layered PSD and RPSD files remain the source of truth. PNG, JPEG,
  WebP, GIF, TIFF, SVG, and other formats are available when a flattened deliverable is needed.

## Features

| Area | What is included |
| :--- | :--- |
| **Layers** | Sparse 256 x 256 copy-on-write tiles, groups, masks, clipping masks, smart objects, lock alpha, 27 blend modes, and tile-diff undo. |
| **Selections** | Rectangular and elliptical marquee, freehand and magnetic lasso, magic wand, color range, quick mask, feather, expand/contract, border, smooth, refine edge, and saved alpha channels. |
| **Painting and retouching** | Brush, pencil, eraser, background eraser, clone stamp, spot healing, healing brush, patch tool, blur, sharpen, smudge, dodge, burn, and sponge. Right-click any brush-based tool on the canvas for a compact brush popup with preset tips, mode switching, a live tip preview, and the relevant size, hardness, opacity, flow, spacing, strength, or exposure controls. |
| **Adjustments** | Brightness/contrast, levels, curves, exposure, vibrance, hue/saturation, color balance, black and white, invert, posterize, threshold, photo filter, gradient map, shadows/highlights, and channel mixer. Adjustments can be applied directly or kept as live adjustment layers. |
| **Filters** | Gaussian blur, box blur, motion blur, radial blur, unsharp mask, high pass, sharpen, sharpen edges, add noise, median, reduce noise, pixelate, emboss, find edges, solarize, vignette, pinch, twirl, spherize, clouds, and difference clouds. |
| **Styles** | Drop shadow, inner shadow, outer glow, inner glow, bevel and emboss, stroke, color overlay, and gradient overlay. Layer styles can be copied, pasted, cleared, and edited non-destructively. |
| **Vector and type** | Bezier paths, pen tool, path selection, vector shapes, path-to-selection, vector SVG import/export, and editable text layers. |
| **Transform** | Free transform with scale, rotate, skew, distort, perspective, flip, crop, rotation, and selection transforms. |
| **Animation** | Frame timeline, onion skin, frame delays, looping, reverse, frames from layers, and animated GIF/WebP export. |
| **Workflow** | Multi-document tabs, a three-pane Essentials dock, movable dialogs, history memory limits, background saves, recent files, and crash-recovery snapshots. |
| **Automation** | A headless `imagebear-cli` for conversion, inspection, and resizing. |

## Related Projects

ImageBear focuses on raster and vector editing. Sign-vinyl cutting is a separate project with its own releases: [CutBear](https://github.com/morganlowe/CutBear).

## Supported Formats

| Capability | Formats |
| :--- | :--- |
| **Open** | PSD, RPSD, SVG, PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO |
| **Save layered** | PSD, RPSD |
| **Export** | PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG, PSD, RPSD, PDF |
| **Animation** | Animated GIF and animated WebP export; GIF and WebP frame import |
| **Color** | sRGB working space, per-document linear-light blending toggle, PNG ICC profile embedding, and ICC profile parsing |

PSD support covers layered import and export for the features ImageBear implements. It is not a
complete implementation of every PSD feature. RPSD is ImageBear's native lossless
layered format and preserves the full document model.

## Metadata

ImageBear preserves ICC color profiles for PNG, PSD, and RPSD outputs. It does not copy
XMP, EXIF, or IPTC metadata into exported images; exports contain the rendered pixels and,
where supported, the document ICC profile. Keep the source file or the native RPSD project
when those fields matter. See [docs/METADATA.md](docs/METADATA.md) for the full policy and
the decision about standard XMP identifiers.

## Install

### Prebuilt Releases

Download the latest build from the [Releases page](https://github.com/morganlowe/ImageBear/releases).

| Platform | Asset | Run |
| :--- | :--- | :--- |
| Linux x86_64 | `imagebear-linux-amd64.deb` | `sudo apt install ./imagebear-linux-amd64.deb` |
| Linux x86_64 | `imagebear-linux-x86_64.tar.gz` | Extract, then run `./imagebear/imagebear` |
| Windows x86_64 | `imagebear-windows-x86_64-setup.exe` | Run the installer |
| Windows x86_64 | `imagebear-windows-x86_64.zip` | Extract, then run `imagebear.exe` |
| macOS Apple Silicon | `imagebear-macos-aarch64.zip` | Extract `ImageBear.app` and drag it to Applications |

The macOS build is unsigned, so the first launch may require right-clicking the app and choosing
Open. The release archives contain the desktop application. Build from source to get the headless CLI.

### Linux Desktop Integration

```bash
git clone https://github.com/morganlowe/ImageBear.git
cd ImageBear
sudo make install
```

`make install` places the binary in `/usr/local/bin`, installs the desktop entry, registers the
RPSD MIME type, and adds the application icons. Override the install location with `PREFIX` or
`DESTDIR` when packaging.

On Wayland, file drag and drop is not delivered by the upstream `winit` backend. Set
`IMAGEBEAR_BACKEND=x11` to run through XWayland when dropping files onto the window matters more
than native Wayland rendering. The legacy `PHOTOBEAR_BACKEND` variable is still accepted.
File > Open works in both backends.

## Build from Source

### Prerequisites

- Rust 1.85 or newer with Cargo (edition 2024)
- Linux: X11 and Wayland development headers
- Windows: MSVC build tools
- macOS: Xcode command line tools

On Debian or Ubuntu, install the Linux windowing dependencies with:

```bash
sudo apt-get install -y \
  libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
  libxrandr-dev libxi-dev libgl1-mesa-dev
```

### Build and Run

```bash
git clone https://github.com/morganlowe/ImageBear.git
cd ImageBear
cargo run -p editor-app --release
```

The desktop binary is written to `target/release/imagebear`. It also accepts files from the
command line:

```bash
cargo run -p editor-app -- photo.jpg artwork.psd
```

### Quality Gate

```bash
make gate
cargo fmt --all -- --check
```

`make gate` runs the branding check, Clippy with warnings denied, and the full offline test
suite. The project is tested offline and uses pure-Rust, permissively licensed crates. Release steps are documented in
[docs/RELEASING.md](docs/RELEASING.md).

## Command Line

The CLI uses the same document core as the desktop application.

```bash
cargo run -p imagebear-cli -- convert input.psd output.webp --resize 2048x2048 --quality 82
cargo run -p imagebear-cli -- info artwork.rpsd
```

`--resize WxH` fits the image inside the box while preserving aspect ratio. `--filter` accepts
`lanczos3`, `bicubic`, `bilinear`, or `nearest`. The output format is inferred from the output
extension. Run `imagebear-cli --help` for the complete usage text.

## Architecture

```text
crates/editor-core   document graph, tiles, compositing, tools, history, I/O
crates/editor-app    eframe/egui desktop shell, panels, viewport, preferences
crates/imagebear-cli headless conversion and inspection
```

`editor-core` has no `egui`, `eframe`, or `rfd` dependency. The UI is a thin action-dispatch layer
over the same document operations the CLI uses.

Raster layers and masks are stored as sparse 256 x 256 copy-on-write tiles. Undo records tile
diffs rather than whole images, and the compositor only uploads visible dirty tiles to the GPU.
The result is predictable memory use and fast painting even on large canvases.

## Configuration

Settings are stored in the platform configuration directory:

| Platform | Path |
| :--- | :--- |
| Linux | `~/.config/imagebear/settings.conf` |
| macOS | `~/Library/Application Support/imagebear/settings.conf` |
| Windows | `%APPDATA%\imagebear\settings.conf` |

Set `IMAGEBEAR_CONFIG` to a file path for a portable install. The legacy `PHOTOBEAR_CONFIG`
variable is still accepted. On first launch, a 1.x configuration directory is copied to the new
location. Recovery snapshots, recent files, and the last-session list are stored beside the
settings file. Recovery snapshots are never written over your saved documents.

## Keyboard Shortcuts

| Action | Shortcut |
| :--- | :--- |
| Brush / Pencil | `B` / `Shift+B` |
| Eraser / Background Eraser | `E` / `Shift+E` |
| Paint Bucket / Gradient | `G` |
| Marquee / Lasso / Magic Wand | `M` / `L` / `W` |
| Healing / Clone Stamp | `J` / `S` |
| Blur, Sharpen, Smudge / Dodge, Burn, Sponge | `R` / `O` |
| Pen / Type / Path Selection / Vector Shape | `P` / `T` / `A` / `U` |
| Hand / Zoom | `H` or `Space` / `Z` |
| New / Open / Save / Save As | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| Save for Web | `Ctrl+Alt+Shift+S` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Cut / Copy / Paste | `Ctrl+X` / `Ctrl+C` / `Ctrl+V` |
| Select All / Deselect | `Ctrl+A` / `Ctrl+D` |
| Free Transform | `Ctrl+T` |
| Fit on Screen / 100% | `Ctrl+0` / `Ctrl+1` |
| Rulers / Guides / Grid | `Ctrl+R` / `Ctrl+;` / `Ctrl+'` |
| Quick Mask | `Q` |
| Preferences | `Ctrl+K` |

Command shortcuts can be rebound in Preferences. Tool keys are intentionally fixed.

## Security and Privacy

ImageBear has no network client, account system, telemetry, or generative AI. Files are parsed and
written locally. The highest-risk surfaces are the PSD, RPSD, SVG, image, and PDF parsers, plus
the recovery snapshot and atomic save paths.

Report a suspected vulnerability privately through [GitHub Security Advisories](https://github.com/morganlowe/ImageBear/security/advisories/new).
See [SECURITY.md](SECURITY.md) for supported versions and scope.

## License

ImageBear is released under the [Apache License 2.0](LICENSE).

ImageBear is an independent project and is not affiliated with, endorsed by, or sponsored by
any other image editor vendor.

<div align="right"><a href="#readme-top">Back to top</a></div>
