<div align="center">
  <a id="readme-top"></a>
  <h1>
    <img src="assets/imagebear-logo.svg" alt="ImageBear" width="440" />
  </h1>

  **Completely local raster and vector image editing in Rust. No account, no AI, no nonsense.**

  [![Version: v2.0.9](https://img.shields.io/badge/Version-v2.0.9-success.svg)](https://github.com/morganlowe/ImageBear/releases)
  [![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)
  [![Platform: Linux | Windows | macOS](https://img.shields.io/badge/Platform-Linux_%7C_Windows_%7C_macOS-orange.svg)](#install)
  [![Stack: Rust | egui](https://img.shields.io/badge/Stack-Rust_%7C_egui-red.svg)](#architecture)
  [![Local: No AI | No Telemetry](https://img.shields.io/badge/Local-No_AI_%7C_No_Telemetry-success.svg)](#why-imagebear)

  [**Releases**](https://github.com/morganlowe/ImageBear/releases) - [**Report Bug**](https://github.com/morganlowe/ImageBear/issues) - [**Request Feature**](https://github.com/morganlowe/ImageBear/issues) - [**Security**](SECURITY.md)

  ---

  [Why ImageBear](#why-imagebear) - [Features](#features) - [Formats](#supported-formats) - [Bit depth](#bit-depth) - [Install](#install) - [Build](#build-from-source) - [CLI](#command-line) - [Actions](#actions-and-batch-processing) - [Architecture](#architecture) - [Related Projects](#related-projects) - [Compatibility](COMPATIBILITY.md) - [Shortcuts](#keyboard-shortcuts) - [License](#license)
</div>

---

ImageBear is a fast, lightweight desktop image editor written in pure Rust. It combines a
sparse-tile raster engine with vector paths, editable text, layer styles, animation, and a
layer-based desktop interface. The document engine is fully separated from the UI and has no GUI
dependencies.

ImageBear is completely local: no account, no AI, no cloud APIs, no upload step, and no
telemetry. The one network request it can make is an optional update check you trigger
yourself; nothing about your documents leaves the machine.

## Which App Do I Need?

| Goal | Application |
| :--- | :--- |
| Edit images, composites, vectors, text, and animation | **ImageBear** |
| Paint and illustrate with a SAI or Clip Studio Paint style workspace | **[InkBear](https://github.com/morganlowe/InkBear)** |
| Paint a piece, then finish it with image editing | Install both; save an RPSD in InkBear, then open it in ImageBear |
| Cut vinyl, make signs, or send jobs to a plotter | **CutBear** |
| Edit a design and then cut it | Install both; save an RPSD or PSD in ImageBear, then open it in CutBear |

ImageBear, InkBear, and CutBear are separate downloads with separate release notes.
InkBear is the painting-focused app at
[github.com/morganlowe/InkBear](https://github.com/morganlowe/InkBear).
CutBear is the completely local cutter application and CLI at
[github.com/morganlowe/CutBear](https://github.com/morganlowe/CutBear).

<!-- legacy names:start -->
## Upgrading from PhotoBear

ImageBear is the new name for PhotoBear. Releases through 1.2.2 were published as PhotoBear.
Existing RPSD and PSD projects open unchanged. Preferences, recent files, and autosave recovery
snapshots migrate automatically on first launch; `PHOTOBEAR_CONFIG` and `PHOTOBEAR_BACKEND`
remain accepted as legacy aliases. The 1.x `application/x-photobear` MIME type also stays
registered as a legacy alias, so desktop file associations created before 2.0 keep working.

PhotoBear 1.1.0 bundled the cutter workspace. Starting with 1.2.0, image editing and vinyl
cutting are separate downloads. Install CutBear from its
[releases page](https://github.com/morganlowe/CutBear/releases) if you need cutter features.

On Windows, an upgrade keeps the existing install folder name; delete the old folder after
installing if you want a clean directory. The Linux package replaces the old `photobear`
package through its package conflicts.
<!-- legacy names:end -->

## Why ImageBear?

Most modern image editors assume an account, a subscription, or a remote service. ImageBear takes
the opposite approach:

- **Local and deterministic.** All raster, vector, compositing, and retouching work runs on your
  hardware. Files are never uploaded, and the only network request the editor can make is an
  update check you ask for or turn on in Preferences, off by default.
- **Small and focused.** The application is a native `egui`/`eframe` shell over a reusable Rust
  document core, without a browser runtime or an Electron layer.
- **Familiar editing model.** Menus, tools, options, docks, layers, history, paths, channels, and
  the timeline follow a classic desktop workflow instead of hiding it behind a simplified wizard.
- **Files stay portable.** Layered PSD and RPSD files remain the source of truth. PNG, JPEG,
  WebP, GIF, TIFF, SVG, and other formats are available when a flattened deliverable is needed.

## Features

| Area | What is included |
| :--- | :--- |
| **Layers** | Sparse 256 x 256 copy-on-write tiles, groups, masks, clipping masks, embedded objects, lock alpha, 27 blend modes, and tile-diff undo. |
| **Bit depth** | 8-bit and 16-bit per-channel tiles. A 16-bit PSD or RPSD keeps its full samples when saved and reopened, but compositing and every flattened export are 8-bit; see [Bit depth](#bit-depth). |
| **Selections** | Rectangular and elliptical marquee, freehand and magnetic lasso, magic wand, color range, quick mask, feather, expand/contract, border, smooth, refine selection, and saved alpha channels. |
| **Painting and retouching** | Brush, pencil, eraser, background eraser, clone stamp, spot healing, healing brush, patch tool, blur, sharpen, smudge, dodge, burn, and sponge. Right-click any brush-based tool on the canvas for a compact brush popup with preset tips, mode switching, a live tip preview, and the relevant size, hardness, opacity, flow, spacing, strength, or exposure controls. |
| **Adjustments** | Brightness/contrast, levels, curves, exposure, vibrance, hue/saturation, color balance, black and white, invert, posterize, threshold, photo filter, gradient map, shadows/highlights, and channel mixer. Adjustments can be applied directly or kept as live adjustment layers. |
| **Filters** | Gaussian blur, box blur, motion blur, radial blur, unsharp mask, high pass, sharpen, sharpen edges, add noise, median, reduce noise, pixelate, emboss, find edges, solarize, vignette, pinch, twirl, spherize, clouds, and difference clouds. |
| **Styles** | Drop shadow, inner shadow, outer glow, inner glow, bevel and emboss, stroke, color overlay, and gradient overlay. Layer styles can be copied, pasted, cleared, and edited non-destructively. |
| **Vector and type** | Bezier paths, pen tool, path selection, vector shapes, path-to-selection, vector SVG import/export, and editable text layers. |
| **Transform** | Free transform with scale, rotate, skew, distort, perspective, flip, crop, rotation, and selection transforms. |
| **Animation** | Frame timeline, onion skin, frame delays, looping, reverse, frames from layers, and animated GIF/WebP export. |
| **Workflow** | Multi-document tabs, a three-pane Essentials dock, movable dialogs, history memory limits, background saves, recent files, and crash-recovery snapshots. |
| **Actions and batch** | Record deterministic edit recipes to a plain JSON file, replay them on one document or a whole folder, and run them headless with `imagebear-cli batch`. |
| **Automation** | A headless `imagebear-cli` for conversion, inspection, resizing, and Actions replay. |

## Related Projects

ImageBear focuses on raster and vector editing. Painting and sign-vinyl cutting are separate
projects with their own releases: [InkBear](https://github.com/morganlowe/InkBear) for painting
and [CutBear](https://github.com/morganlowe/CutBear) for cutting.

## Supported Formats

| Capability | Formats |
| :--- | :--- |
| **Open** | PSD, RPSD, SVG, PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO |
| **Save layered** | PSD, RPSD. 8-bit and 16-bit samples are kept |
| **Export** | PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG, PSD, RPSD, PDF. Flattened formats are 8-bit per channel |
| **Animation** | Animated GIF and animated WebP export; GIF and WebP frame import |
| **Color** | sRGB working space, per-document linear-light blending toggle, PNG ICC profile embedding, ICC profile parsing, and PNG ICC import conversion |

PSD support covers layered import and export for the features ImageBear implements. It is not a
complete implementation of every PSD feature. RPSD is ImageBear's native lossless
layered format and preserves the full document model.

## Bit depth

Documents are 8-bit or 16-bit per channel. A 16-bit document comes from opening a 16-bit PSD
or RPSD, and the tab title reports `RGB/16`. There is no mode switch in the interface yet.

What keeps full depth:

- Raster tiles opened from a 16-bit PSD or RPSD keep 16-bit samples.
- Saving back to PSD or RPSD writes 16-bit channels. The layered formats are the only
  full-depth outputs.

What is 8-bit:

- Compositing narrows 16-bit tiles to 8 bits before blending, so the canvas and every preview
  show 8-bit pixels.
- Adjustments, filters, painting, and retouching read and write 8-bit samples. An edited
  16-bit tile keeps its 16-bit storage, but its values are back to 8-bit precision.
- Every flattened export is 8-bit per channel: PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG,
  and PDF, including Save for Web.

So a 16-bit project is a full-depth archive only up to its first edit. Keep the original file
when 16-bit precision must survive an edit and a flattened export.

## Metadata

ImageBear preserves ICC color profiles for PNG, PSD, and RPSD outputs. Supported PNG
profiles are converted to the sRGB working space on import, and JPEG and TIFF EXIF
orientation is applied on import. XMP, EXIF tags, and IPTC metadata are not copied into
exported images; exports contain the rendered pixels and, where supported, the document
ICC profile. Keep the source file or the native RPSD project when those fields matter.
See [docs/METADATA.md](docs/METADATA.md) for the full policy and the decision about
standard XMP identifiers.

## Install

### Prebuilt Releases

Download the latest build from the [Releases page](https://github.com/morganlowe/ImageBear/releases).

| Platform | Asset | Run |
| :--- | :--- | :--- |
| Linux x86_64 | `imagebear-linux-amd64.deb` | `sudo apt install ./imagebear-linux-amd64.deb` |
| Linux x86_64 | `imagebear-linux-x86_64.AppImage` | `chmod +x imagebear-linux-x86_64.AppImage` then run it |
| Linux x86_64 | `imagebear-linux-x86_64.tar.gz` | Extract, then run `./imagebear/imagebear` |
| Windows x86_64 | `imagebear-windows-x86_64-setup.exe` | Run the installer |
| Windows x86_64 | `imagebear-windows-x86_64.zip` | Extract, then run `imagebear.exe` |
| macOS Apple Silicon | `imagebear-macos-aarch64.zip` | Extract `ImageBear.app` and drag it to Applications |

These archives are ImageBear builds. The painting-focused app is InkBear, with its own
downloads at the [InkBear releases page](https://github.com/morganlowe/InkBear/releases).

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

<!-- legacy names:start -->
On Wayland, file drag and drop is not delivered by the upstream `winit` backend. Set
`IMAGEBEAR_BACKEND=x11` to run through XWayland when dropping files onto the window matters more
than native Wayland rendering. The legacy `PHOTOBEAR_BACKEND` variable is still accepted.
<!-- legacy names:end -->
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
suite. The project is tested offline and uses permissively licensed crates. The opt-in update
check links the platform TLS library through `native-tls`, the one dependency that is not pure
Rust. Release steps are documented in [docs/RELEASING.md](docs/RELEASING.md).

Brand artwork and regeneration steps are documented in [docs/BRANDING.md](docs/BRANDING.md).

Brush presets are covered by golden images in `crates/editor-core/tests/goldens/brushes`: the test
paints one fixed stroke per brush and compares it pixel for pixel, so a change to the stroke engine
or a preset fails the gate. Regenerate them deliberately with
`UPDATE_GOLDENS=1 cargo test -p imagebear-editor-core --test brush_goldens`. What each fur preset is
for, the flow and opacity it ships with, and the document-scale ink a retune has to match are in
[docs/BRUSHES.md](docs/BRUSHES.md).

Stroke latency is measured by `make bench`, an ignored release-mode test on a 2480x3508 page with
a scatter-and-texture brush. How to run it, what it times and the recorded baseline are in
[docs/PERFORMANCE.md](docs/PERFORMANCE.md).

## Command Line

The CLI uses the same document core as the desktop application.

```bash
cargo run -p imagebear-cli -- convert input.psd output.webp --resize 2048x2048 --quality 82
cargo run -p imagebear-cli -- info artwork.rpsd
cargo run -p imagebear-cli -- batch ./photos --recipe actions.json --output ./edited
```

`--resize WxH` resizes to exactly WxH. `--filter` accepts `lanczos3`, `bicubic`, `bilinear`, or
`nearest`. The output format is inferred from the output extension. Run `imagebear-cli --help`
for the complete usage text.

## Actions and Batch Processing

Actions record document edits into a plain JSON recipe and replay them on one document or a
whole folder. Recipes are deterministic: they hold no selections, layer ids, paths, timestamps,
or random seeds, so the same recipe on the same input renders the same pixels.

Record a sequence from **File > Start Recording Actions**. These edits are recorded:

| Edit | Recipe step |
| :--- | :--- |
| Image > Image Size | `resize_image` |
| Image > Image Rotation (rotate or flip) | `rotate_canvas`, `flip_canvas` |
| A destructive adjustment (dialog **OK**) | `adjustment` |
| A destructive filter (dialog **OK**) | `filter` |

Non-destructive adjustment and filter layers, crop, and free transform are not recorded,
because they depend on layer ids or on an interactive rectangle. Stop and save the recipe from
**File > Stop Recording Actions**. The saved file is regular JSON:

```json
{
  "format": "imagebear-actions",
  "version": 1,
  "steps": [
    {"step": "fit_image", "max_width": 2048, "max_height": 2048, "filter": "Lanczos3"},
    {"step": "adjustment", "op": {"BrightnessContrast": {"brightness": 0.04, "contrast": 0.1}}},
    {"step": "filter", "op": {"UnsharpMask": {"amount": 0.6, "radius": 1.2, "threshold": 4}}}
  ]
}
```

Replay a recipe on a folder with `imagebear-cli batch`:

```bash
imagebear-cli batch ./photos --recipe actions.json --output ./edited --format png
```

The batch verb opens every supported image in the folder in sorted order, applies every step,
and writes the results under `--output` in the same relative layout. Source files are never
modified, `--recursive` includes subfolders, and anything inside the output folder is skipped so
a repeated run cannot feed on itself. A failing file is reported and the rest of the batch still
runs; the command exits with status 1 when any file failed. `--dry-run` lists the planned
outputs without writing. `--format` defaults to `png`, and `--quality` sets JPEG and WebP
quality. To fit mixed source sizes into one box, use `fit_image`; to force one exact size, use
`resize_image`.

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

<!-- legacy names:start -->
Set `IMAGEBEAR_CONFIG` to a file path for a portable install. The legacy `PHOTOBEAR_CONFIG`
variable is still accepted.
<!-- legacy names:end -->
On first launch, a 1.x configuration directory is copied to the new location. Recovery
snapshots, recent files, and the last-session list are stored beside the settings file.
Recovery snapshots are never written over your saved documents.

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

ImageBear has no account system, telemetry, or AI, and no cloud service. Files are parsed and
written locally. Its only network request is the opt-in update check, which asks GitHub for the
latest release tag and sends nothing about the document. The highest-risk surfaces are the PSD, RPSD, SVG, image, and PDF parsers, plus
the recovery snapshot and atomic save paths.

Report a suspected vulnerability privately through [GitHub Security Advisories](https://github.com/morganlowe/ImageBear/security/advisories/new).
See [SECURITY.md](SECURITY.md) for supported versions and scope.

## License

ImageBear is released under the [Apache License 2.0](LICENSE).

ImageBear is an independent project and is not affiliated with, endorsed by, or sponsored by
any other image editor vendor.

<div align="right"><a href="#readme-top">Back to top</a></div>
