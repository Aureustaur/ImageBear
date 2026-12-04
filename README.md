<div align="center">
  <a id="readme-top"></a>
  <img src="assets/photobear-icon.svg" alt="PhotoBear logo" width="96" height="96" />

  # PhotoBear

  **A local-first, CS6-style raster and vector photo editor built in Rust**

  [![Version: v1.1.0](https://img.shields.io/badge/Version-v1.1.0-success.svg)](https://github.com/morganlowe/PhotoBear/releases)
  [![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)
  [![Platform: Linux | Windows | macOS](https://img.shields.io/badge/Platform-Linux_%7C_Windows_%7C_macOS-orange.svg)](#install)
  [![Stack: Rust | egui](https://img.shields.io/badge/Stack-Rust_%7C_egui-red.svg)](#architecture)
  [![Local: No AI | No Cloud | No Telemetry](https://img.shields.io/badge/Local-No_AI_%7C_No_Cloud_%7C_No_Telemetry-success.svg)](#why-photobear)

  [**Releases**](https://github.com/morganlowe/PhotoBear/releases) - [**Report Bug**](https://github.com/morganlowe/PhotoBear/issues) - [**Request Feature**](https://github.com/morganlowe/PhotoBear/issues) - [**Security**](SECURITY.md)

  ---

  [Why PhotoBear](#why-photobear) - [Features](#features) - [Formats](#supported-formats) - [Install](#install) - [Build](#build-from-source) - [CLI](#command-line) - [Architecture](#architecture) - [Shortcuts](#keyboard-shortcuts) - [License](#license)
</div>

---

PhotoBear is a fast, lightweight desktop photo editor written in pure Rust. It combines a
sparse-tile raster engine with vector paths, editable text, layer styles, animation, and a
CS6-inspired interface. The document engine is fully separated from the UI and has no GUI
dependencies.

PhotoBear is designed for local ownership: no generative AI, no cloud APIs, no accounts, no
upload step, and no telemetry. Open a file, edit it, save it, and keep it on your machine.

## Why PhotoBear?

Most modern image editors assume an account, a subscription, or a remote service. PhotoBear takes
the opposite approach:

- **Local and deterministic.** All raster, vector, compositing, and retouching work runs on your
  hardware. The editor ships with no network features.
- **Small and focused.** The application is a native `egui`/`eframe` shell over a reusable Rust
  document core, without a browser runtime or an Electron layer.
- **Familiar editing model.** Menus, tools, options, docks, layers, history, paths, channels, and
  the timeline follow the CS6 workflow instead of hiding it behind a simplified wizard.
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
| **Automation** | A headless `photobear-cli` for conversion, inspection, and resizing, plus a `cutbear-cli` for cutter inspection, preflight, protocol export, and TCP/CUPS sending. |
| **Cutting** | CutBear cutter workspace with standalone project creation, Add Artwork import, vector path, SVG, PDF, and DXF sources plus selection and raster tracing; production cleanup, blade offset and overcut, material presets, preflight, inside-out ordering, weeding boxes and split lines, copies, tiled oversized artwork, an operator-confirmed sheet batch queue, and HP-GL/GP-GL/DMPL output. |

## Supported Formats

| Capability | Formats |
| :--- | :--- |
| **Open** | PSD, RPSD, SVG, PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO |
| **Save layered** | PSD, RPSD |
| **Export** | PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG, PSD, RPSD, PDF |
| **Animation** | Animated GIF and animated WebP export; GIF and WebP frame import |
| **Color** | sRGB working space, per-document linear-light blending toggle, PNG ICC profile embedding, and ICC profile parsing |

PSD support covers layered import and export for the features PhotoBear implements. It is not a
complete implementation of every Adobe-specific PSD feature. RPSD is PhotoBear's native lossless
layered format and preserves the full document model.

CutBear additionally imports PDF and DXF vector files. PDF import extracts path operators and
warns about text, images, forms, clipping, and unsupported filters; DXF import supports LINE,
LWPOLYLINE, POLYLINE, CIRCLE, ARC, ELLIPSE, and SPLINE entities and converts declared drawing
units to millimetres.

## Install

### Prebuilt Releases

Download the latest build from the [Releases page](https://github.com/morganlowe/PhotoBear/releases).

| Platform | Asset | Run |
| :--- | :--- | :--- |
| Linux x86_64 | `photobear-linux-x86_64.tar.gz` | Extract, then run `./photobear/photobear` |
| Windows x86_64 | `photobear-windows-x86_64.zip` | Extract, then run `photobear.exe` |
| macOS Apple Silicon | `photobear-macos-aarch64.zip` | Extract, then run `photobear` |

The release archives contain the desktop application. Build from source to get the headless CLI.

### CutBear Standalone

Tagged releases also publish the standalone CutBear cutting workspace and its headless CLI:

| Platform | Asset | Run |
| :--- | :--- | :--- |
| Linux x86_64 | `cutbear-linux-x86_64.tar.gz` | Extract, then run `./cutbear/cutbear` |
| Windows x86_64 | `cutbear-windows-x86_64.zip` | Extract, then run `cutbear.exe` |
| macOS Apple Silicon | `cutbear-macos-aarch64.zip` | Extract, then run `cutbear` |

The CutBear archives contain `cutbear`, `cutbear-cli`, the CutBear README, and the project
license. See [CutBear/README.md](CutBear/README.md) for project creation, import, and sending.

### Linux Desktop Integration

```bash
git clone https://github.com/morganlowe/PhotoBear.git
cd PhotoBear
sudo make install
```

`make install` places the binary in `/usr/local/bin`, installs the desktop entry, registers the
RPSD MIME type, and adds the application icons. Override the install location with `PREFIX` or
`DESTDIR` when packaging.

On Wayland, file drag and drop is not delivered by the upstream `winit` backend. Set
`PHOTOBEAR_BACKEND=x11` to run through XWayland when dropping files onto the window matters more
than native Wayland rendering. File > Open works in both backends.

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
git clone https://github.com/morganlowe/PhotoBear.git
cd PhotoBear
cargo run -p editor-app --release
```

The desktop binary is written to `target/release/photobear`. It also accepts files from the
command line:

```bash
cargo run -p editor-app -- photo.jpg artwork.psd
```

### Quality Gate

```bash
make gate
cargo fmt --all -- --check
```

`make gate` runs Clippy with warnings denied and the full offline test suite. The project is
tested offline and uses pure-Rust, permissively licensed crates.

## Command Line

The CLI uses the same document core as the desktop application.

```bash
cargo run -p photobear-cli -- convert input.psd output.webp --resize 2048x2048 --quality 82
cargo run -p photobear-cli -- info artwork.rpsd
```

CutBear has its own headless commands:

```bash
cargo run -p cutbear-cli -- inspect artwork.rpsd
cargo run -p cutbear-cli -- preflight artwork.svg
cargo run -p cutbear-cli -- encode artwork.svg cut.plt --protocol hpgl --material cast-vinyl
cargo run -p cutbear-cli -- send artwork.svg --tcp 192.168.1.50:9100
```

See [CutBear/README.md](CutBear/README.md) for the production pipeline and
the current standalone scope.

`--resize WxH` fits the image inside the box while preserving aspect ratio. `--filter` accepts
`lanczos3`, `bicubic`, `bilinear`, or `nearest`. The output format is inferred from the output
extension. Run `photobear-cli --help` for the complete usage text.

## Architecture

```text
crates/editor-core   document graph, tiles, compositing, tools, history, I/O
crates/editor-app    eframe/egui desktop shell, panels, viewport, preferences
crates/photobear-cli headless conversion and inspection
CutBear/cutbear-core pure-Rust cutter geometry, preflight, protocols, transports
CutBear/cutbear-ui   shared PhotoBear and standalone cutter panel
CutBear/cutbear-app  standalone CutBear desktop shell
CutBear/cutbear-cli  headless cutter inspection and sending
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
| Linux | `~/.config/photobear/settings.conf` |
| macOS | `~/Library/Application Support/photobear/settings.conf` |
| Windows | `%APPDATA%\photobear\settings.conf` |

Set `PHOTOBEAR_CONFIG` to a file path for a portable install. Recovery snapshots, recent files,
and the last-session list are stored beside the settings file. Recovery snapshots are never
written over your saved documents.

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

PhotoBear has no network client, account system, telemetry, or generative AI. Files are parsed and
written locally. The highest-risk surfaces are the PSD, RPSD, SVG, image, and PDF parsers, plus
the recovery snapshot and atomic save paths.

Report a suspected vulnerability privately through [GitHub Security Advisories](https://github.com/morganlowe/PhotoBear/security/advisories/new).
See [SECURITY.md](SECURITY.md) for supported versions and scope.

## License

PhotoBear is released under the [Apache License 2.0](LICENSE).

PhotoBear is an independent project and is not affiliated with, endorsed by, or sponsored by
Adobe. Photoshop and PSD are trademarks of Adobe Inc.

<div align="right"><a href="#readme-top">Back to top</a></div>
