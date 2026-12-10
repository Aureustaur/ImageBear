<div align="center">
  <a id="readme-top"></a>
  <h1>
    <img src="assets/imagebear-logo.svg" alt="ImageBear" width="440" />
  </h1>

  **Completely local raster and vector image editing in Rust. No account, no AI, no nonsense.**

  [![Version: v2.0.9](https://img.shields.io/badge/Version-v2.0.9-success.svg)](https://github.com/Aureustaur/ImageBear/releases)
  [![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)
  [![Platform: Linux | Windows | macOS](https://img.shields.io/badge/Platform-Linux_%7C_Windows_%7C_macOS-orange.svg)](#install)
  [![Stack: Rust | egui](https://img.shields.io/badge/Stack-Rust_%7C_egui-red.svg)](#architecture)
  [![Local: No AI | No Telemetry](https://img.shields.io/badge/Local-No_AI_%7C_No_Telemetry-success.svg)](#why-imagebear)

  [**Releases**](https://github.com/Aureustaur/ImageBear/releases) · [**Report Bug**](https://github.com/Aureustaur/ImageBear/issues) · [**Request Feature**](https://github.com/Aureustaur/ImageBear/issues) · [**Security**](SECURITY.md)

  ---

  [Why ImageBear](#why-imagebear) · [Bear Family](#which-app-do-i-need) · [Features](#features) · [Formats](#supported-formats) · [Install](#install) · [Build](#build-from-source) · [CLI & Actions](#command-line) · [Architecture](#architecture) · [Shortcuts](#keyboard-shortcuts) · [FAQ](#faq) · [Security](#security-and-privacy) · [License](#license--acknowledgements)
</div>

---

![ImageBear Desktop Interface](assets/screenshots/imagebear-editor.png)

---

ImageBear is a fast, lightweight desktop image editor written in pure Rust. It combines a sparse-tile raster engine with vector paths, editable text, layer styles, animation, and a classic layer-based interface. The document engine (`editor-core`) is fully separated from the UI and has zero GUI dependencies.

ImageBear is completely local: no account, no AI, no cloud APIs, no upload step, and no telemetry. The single network request it can make is an optional update check you trigger yourself; nothing about your documents leaves the machine.

## Which App Do I Need?

ImageBear, [InkBear](https://github.com/Aureustaur/InkBear), and [CutBear](https://github.com/Aureustaur/CutBear) form the Bear family of local-first creative tools, sharing ImageBear's `editor-core` document engine with separate downloads and release notes:

| Goal | Application |
| :--- | :--- |
| Edit images, composites, vectors, text, and animation | **ImageBear** |
| Paint and illustrate with a SAI or Clip Studio Paint style workspace | **[InkBear](https://github.com/Aureustaur/InkBear)** |
| Paint a piece, then finish it with image editing | Install both; save an RPSD in InkBear, then open it in ImageBear |
| Cut vinyl, make signs, or send jobs to a plotter | **[CutBear](https://github.com/Aureustaur/CutBear)** |
| Edit a design and then cut it | Install both; save an RPSD or PSD in ImageBear, then open it in CutBear |

<!-- legacy names:start -->
<details>
<summary><strong>Upgrading from PhotoBear (1.x Legacy Notes)</strong></summary>
<br />

ImageBear is the new name for PhotoBear. Releases through 1.2.2 were published as PhotoBear.
Existing RPSD and PSD projects open unchanged. Preferences, recent files, and autosave recovery
snapshots migrate automatically on first launch; `PHOTOBEAR_CONFIG` and `PHOTOBEAR_BACKEND`
remain accepted as legacy aliases. The 1.x `application/x-photobear` MIME type also stays
registered as a legacy alias, so desktop file associations created before 2.0 keep working.

PhotoBear 1.1.0 bundled the cutter workspace. Starting with 1.2.0, image editing and vinyl
cutting are separate downloads. Install CutBear from its
[releases page](https://github.com/Aureustaur/CutBear/releases) if you need cutter features.

On Windows, an upgrade keeps the existing install folder name; delete the old folder after
installing if you want a clean directory. The Linux package replaces the old `photobear`
package through its package conflicts.

</details>
<!-- legacy names:end -->

---

## Why ImageBear?

Most modern image editors assume an account, a subscription, or a remote service. ImageBear takes the opposite approach:

> **Core Philosophy:** Deterministic local raster and vector math + sparse 256 x 256 copy-on-write tiles + clean core/UI separation.

* **Local and deterministic:** All raster, vector, compositing, and retouching work runs on your hardware. Files are never uploaded, and the only network request the editor can make is an update check you ask for or turn on in Preferences (off by default).
* **Small and focused:** The application is a native `egui`/`eframe` shell over a reusable Rust document core, without a browser runtime or an Electron layer.
* **Familiar editing model:** Menus, tools, options, docks, layers, history, paths, channels, and the timeline follow a classic desktop workflow instead of hiding it behind a simplified wizard.
* **Files stay portable:** Layered PSD and RPSD files remain the source of truth. PNG, JPEG, WebP, GIF, TIFF, SVG, and other formats are available when a flattened deliverable is needed.

---

## Architecture

ImageBear strictly separates document state and pixel math from desktop rendering so the GUI and CLI run identical operations:

```mermaid
flowchart TD
    UI["editor-app<br/>(eframe/egui Desktop Shell, Panels & Shortcuts)"] --> Core["editor-core<br/>(Zero GUI Deps: Document Graph & History)"]
    CLI["imagebear-cli<br/>(Headless Convert, Inspect & Actions Batch)"] --> Core

    subgraph CoreEngine["Document & Tile Engine"]
        Core --> Tiles["Sparse 256x256 CoW Tiles<br/>(Arc&lt;Tile&gt; &amp; Arc&lt;MaskTile&gt; + Tile-Diff Undo)"]
        Tiles --> Comp["Compositor &amp; Blending<br/>(27 Blend Modes, sRGB / Linear Toggle)"]
        Comp --> Ops["Tools, Filters, Styles, Vector &amp; Text"]
    end

    Comp --> GPU["Dirty-Tile Partial Texture Uploader<br/>(Viewport-Visible Rects Only)"]
    Ops --> IO["Format I/O<br/>(RPSD, PSD, SVG, PNG, JPEG, WebP, GIF, TIFF, PDF)"]
```

```text
crates/editor-core    document graph, sparse tiles, compositing, tools, history, I/O
crates/editor-app     eframe/egui desktop shell, panels, viewport, preferences
crates/imagebear-cli  headless conversion, inspection, and Actions batch replay
```

`editor-core` has no `egui`, `eframe`, or `rfd` dependency. Raster layers and masks are stored as sparse 256 x 256 copy-on-write tiles (`Arc<Tile>` / `Arc<MaskTile>`). Undo records tile diffs rather than whole images, and the compositor only uploads visible dirty tiles to the GPU — keeping memory predictable and painting responsive on large canvases.

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Features

| Area | What is included |
| :--- | :--- |
| **Layers** | Sparse 256 x 256 copy-on-write tiles, groups, masks, clipping masks, embedded objects, lock alpha, 27 blend modes, and tile-diff undo. |
| **Bit depth** | 8-bit and 16-bit per-channel tiles. A 16-bit PSD or RPSD keeps its full samples when saved and reopened, while compositing and flattened exports are 8-bit; see [Bit depth & Metadata](#bit-depth--metadata). |
| **Selections** | Rectangular and elliptical marquee, freehand and magnetic lasso, magic wand, color range, quick mask, feather, expand/contract, border, smooth, refine selection, and saved alpha channels. |
| **Painting and retouching** | Brush, pencil, eraser, background eraser, clone stamp, spot healing, healing brush, patch tool, blur, sharpen, smudge, dodge, burn, and sponge. Right-click any brush-based tool on the canvas for a compact brush popup with preset tips, mode switching, a live tip preview, and the relevant size, hardness, opacity, flow, spacing, strength, or exposure controls. |
| **Adjustments** | Brightness/contrast, levels, curves, exposure, vibrance, hue/saturation, color balance, black and white, invert, posterize, threshold, photo filter, gradient map, shadows/highlights, and channel mixer (destructive or live adjustment layers). |
| **Filters** | Gaussian blur, box blur, motion blur, radial blur, unsharp mask, high pass, sharpen, sharpen edges, add noise, median, reduce noise, pixelate, emboss, find edges, solarize, vignette, pinch, twirl, spherize, clouds, and difference clouds. |
| **Styles** | Drop shadow, inner shadow, outer glow, inner glow, bevel and emboss, stroke, color overlay, and gradient overlay — copyable, pasteable, and non-destructive. |
| **Vector and type** | Bezier paths, pen tool, path selection, vector shapes, path-to-selection, vector SVG import/export, and editable text layers. |
| **Transform & Animation** | Free transform (scale, rotate, skew, distort, perspective, flip, crop, rotation, selection transforms), frame timeline, onion skin, frame delays, looping, reverse, frames from layers, and animated GIF/WebP export. |
| **Workflow & Automation** | Multi-document tabs, three-pane Essentials dock, movable dialogs, history memory limits, background saves, recent files, crash-recovery snapshots, deterministic JSON Actions, and `imagebear-cli`. |

---

## Supported Formats

| Capability | Formats |
| :--- | :--- |
| **Open** | PSD, RPSD, SVG, PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO |
| **Save layered** | PSD, RPSD (8-bit and 16-bit samples preserved) |
| **Export** | PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG, PSD, RPSD, PDF (flattened exports are 8-bit per channel) |
| **Animation** | Animated GIF and animated WebP export; GIF and WebP frame import |
| **Color** | sRGB working space, per-document linear-light blending toggle, PNG ICC profile embedding, ICC profile parsing, and PNG ICC import conversion |

PSD support covers layered import and export for the features ImageBear implements. It is not a complete implementation of every PSD feature. RPSD is ImageBear's native lossless layered format and preserves the full document model.

### Bit Depth & Metadata

<details>
<summary><strong>16-Bit Precision Scope &amp; Color/Metadata Handling (Click to expand)</strong></summary>
<br />

#### 16-Bit Document Behavior
Documents are 8-bit or 16-bit per channel. A 16-bit document comes from opening a 16-bit PSD or RPSD, and the tab title reports `RGB/16` (there is no mode switch in the interface yet).

* **What keeps full depth:** Unedited raster tiles opened from a 16-bit PSD or RPSD keep 16-bit samples, and saving back to PSD or RPSD writes 16-bit channels.
* **What is 8-bit:** Compositing narrows 16-bit tiles to 8 bits before blending; adjustments, filters, painting, and retouching read and write 8-bit samples (edited 16-bit tiles retain 16-bit storage at 8-bit precision); and every flattened export (PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG, PDF, including Save for Web) is 8-bit per channel.

Keep the original file when 16-bit precision must survive an edit and a flattened export.

#### Metadata Policy
ImageBear preserves ICC color profiles for PNG, PSD, and RPSD outputs. Supported PNG profiles are converted to the sRGB working space on import, and JPEG and TIFF EXIF orientation is applied on import. XMP, EXIF tags, and IPTC metadata are not copied into exported images; keep the source file or native RPSD project when those fields matter. See [docs/METADATA.md](docs/METADATA.md) for the full policy and [docs/decisions/0001-xmp-identifiers.md](docs/decisions/0001-xmp-identifiers.md).

</details>

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Install

### Prebuilt Releases

Download ready-to-run builds from the [**GitHub Releases**](https://github.com/Aureustaur/ImageBear/releases) page:

| Platform | Asset | Run |
| :--- | :--- | :--- |
| Linux x86_64 (`.deb`) | `imagebear-linux-amd64.deb` | `sudo apt install ./imagebear-linux-amd64.deb` |
| Linux x86_64 (AppImage) | `imagebear-linux-x86_64.AppImage` | `chmod +x imagebear-linux-x86_64.AppImage && ./imagebear-linux-x86_64.AppImage` |
| Linux x86_64 (Tarball) | `imagebear-linux-x86_64.tar.gz` | Extract, then run `./imagebear/imagebear` |
| Windows x86_64 (Installer) | `imagebear-windows-x86_64-setup.exe` | Run the installer |
| Windows x86_64 (Portable) | `imagebear-windows-x86_64.zip` | Extract, then run `imagebear.exe` |
| macOS Apple Silicon | `imagebear-macos-aarch64.zip` | Extract `ImageBear.app` and drag it to Applications |

These archives are ImageBear builds. The painting-focused app is InkBear, with its own downloads at the [InkBear releases page](https://github.com/Aureustaur/InkBear/releases). The release archives contain the desktop application; build from source to get the headless CLI.

<details>
<summary><strong>Linux Desktop Integration, Wayland Drag-and-Drop &amp; macOS First Launch (Click to expand)</strong></summary>
<br />

#### Linux Desktop Integration (`make install`)
```bash
git clone https://github.com/Aureustaur/ImageBear.git
cd ImageBear
sudo make install
```

`make install` places the binary in `/usr/local/bin`, installs the desktop entry, registers the RPSD MIME type, and adds the application icons. Override the install location with `PREFIX` or `DESTDIR` when packaging.

#### AppImage Install Without Root
```bash
./packaging/install-appimage.sh
```

The script downloads the latest AppImage release, checks it against the published SHA-256, and installs it under `~/Applications/ImageBear` with a desktop entry and icon in your home directory. Run it again to update, or pass a tag such as `v2.0.9` to install a specific release.

#### Wayland File Drag-and-Drop
<!-- legacy names:start -->
On Wayland, file drag and drop is not delivered by the upstream `winit` backend. Set
`IMAGEBEAR_BACKEND=x11` to run through XWayland when dropping files onto the window matters more
than native Wayland rendering. The legacy `PHOTOBEAR_BACKEND` variable is still accepted.
<!-- legacy names:end -->
`File > Open` works in both backends.

#### macOS Unsigned App Launch
The macOS build is unsigned, so on first launch you may need to right-click `ImageBear.app` and choose **Open** (or clear quarantine with `xattr -dr com.apple.quarantine /Applications/ImageBear.app`).

</details>

---

## Build from Source

### Prerequisites

* **Rust** `1.85` or newer with Cargo (edition 2024)
* **Linux:** X11 and Wayland development headers
  ```bash
  sudo apt-get install -y \
    libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
    libxrandr-dev libxi-dev libgl1-mesa-dev
  ```
* **Windows:** MSVC build tools
* **macOS:** Xcode command line tools

### Build and Run

```bash
git clone https://github.com/Aureustaur/ImageBear.git
cd ImageBear
cargo run -p editor-app --release
```

The desktop binary is written to `target/release/imagebear` and accepts files on the command line:

```bash
cargo run -p editor-app -- photo.jpg artwork.psd
```

### Quality Gate & Verification

```bash
make gate
cargo fmt --all -- --check
```

<details>
<summary><strong>Quality Gate Details, Golden Brushes &amp; Benchmarks (Click to expand)</strong></summary>
<br />

* `make gate` runs the branding check, packaging icon contract, Clippy with warnings denied, and the full offline test suite.
* The project is tested offline and uses permissively licensed pure-Rust crates; the sole exception is `native-tls` for the opt-in update check, which links the platform TLS library.
* **Brush goldens:** Presets are verified pixel-for-pixel in `crates/editor-core/tests/goldens/brushes`. Regenerate deliberately with `UPDATE_GOLDENS=1 cargo test -p imagebear-editor-core --test brush_goldens` (see [docs/BRUSHES.md](docs/BRUSHES.md)).
* **Performance benchmark:** `make bench` runs an ignored release-mode stroke latency test on a 2480 x 3508 page (see [docs/PERFORMANCE.md](docs/PERFORMANCE.md)).
* **Branding & releasing:** See [docs/BRANDING.md](docs/BRANDING.md) and [docs/RELEASING.md](docs/RELEASING.md).

</details>

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## Command Line

`imagebear-cli` uses the same `editor-core` document engine as the desktop application:

```bash
cargo run -p imagebear-cli -- convert input.psd output.webp --resize 2048x2048 --quality 82
cargo run -p imagebear-cli -- info artwork.rpsd
cargo run -p imagebear-cli -- batch ./photos --recipe actions.json --output ./edited
```

`--resize WxH` resizes to exact dimensions (`--filter` accepts `lanczos3`, `bicubic`, `bilinear`, or `nearest`). Output format is inferred from the extension. Run `imagebear-cli --help` for full usage.

## Actions and Batch Processing

Actions record deterministic edit recipes to plain JSON (no selections, layer IDs, paths, timestamps, or random seeds) and replay them on a single document or an entire folder via `imagebear-cli batch`.

<details>
<summary><strong>Recordable Actions, Example JSON Recipe &amp; Batch Options (Click to expand)</strong></summary>
<br />

Record from **File > Start Recording Actions** and finish with **File > Stop Recording Actions**:

| Edit | Recipe step |
| :--- | :--- |
| Image > Image Size | `resize_image` |
| Image > Image Rotation (rotate or flip) | `rotate_canvas`, `flip_canvas` |
| A destructive adjustment (dialog **OK**) | `adjustment` |
| A destructive filter (dialog **OK**) | `filter` |

Non-destructive adjustment/filter layers, crop, and free transform are not recorded because they depend on layer IDs or an interactive rectangle.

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

Replay on a folder:

```bash
imagebear-cli batch ./photos --recipe actions.json --output ./edited --format png
```

Source files are never modified; `--recursive` includes subfolders; files inside `--output` are skipped; `--dry-run` previews planned outputs; `--format` defaults to `png`; and `--quality` sets JPEG/WebP quality. Use `fit_image` to fit mixed source sizes into one box, or `resize_image` for a fixed size.

</details>

---

## Configuration

Settings, recovery snapshots, recent files, and the last-session list are stored in the platform configuration directory (recovery snapshots never overwrite saved documents):

| Platform | Path |
| :--- | :--- |
| Linux | `~/.config/imagebear/settings.conf` |
| macOS | `~/Library/Application Support/imagebear/settings.conf` |
| Windows | `%APPDATA%\imagebear\settings.conf` |

<!-- legacy names:start -->
Set `IMAGEBEAR_CONFIG` to a file path for a portable install. The legacy `PHOTOBEAR_CONFIG`
variable is still accepted.
<!-- legacy names:end -->
On first launch, a 1.x configuration directory is copied to the new location.

---

## Keyboard Shortcuts

Command shortcuts can be rebound in Preferences (`Ctrl+K`). Tool keys are intentionally fixed.

<details>
<summary><strong>Full Keyboard Shortcut Reference (Click to expand)</strong></summary>
<br />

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

</details>

<div align="right"><a href="#readme-top">↑ Back to top</a></div>

---

## FAQ

<details>
<summary><strong>Does ImageBear use AI, telemetry, or cloud storage?</strong></summary>
<br />

No. ImageBear has zero generative AI, zero ML inference crates, zero telemetry, and no account system. Every edit and export runs locally on your machine. The sole optional network call is the GitHub release check (disabled by default, or triggered manually), which sends nothing about your documents.

</details>

<details>
<summary><strong>How does ImageBear work together with InkBear and CutBear?</strong></summary>
<br />

All three apps share ImageBear's `editor-core` engine and native RPSD layered format. Paint an illustration in [InkBear](https://github.com/Aureustaur/InkBear), save as `.rpsd`, and open it directly in ImageBear for adjustments, filters, layer styles, or text — then save `.rpsd` or `.psd` and open it in [CutBear](https://github.com/Aureustaur/CutBear) to send vector/text layers to a vinyl cutter. See [COMPATIBILITY.md](COMPATIBILITY.md) for the engine version contract.

</details>

<details>
<summary><strong>Why does an edited 16-bit file export as 8-bit?</strong></summary>
<br />

Unedited tiles in a 16-bit PSD or RPSD keep their 16-bit samples when saved back to PSD or RPSD, while compositing, brush/filter edits, and flattened exports currently operate at 8 bits per channel. Keep your original file when 16-bit precision must survive editing and flattened export.

</details>

<details>
<summary><strong>Why won't drag-and-drop onto the window work on Wayland, or why does macOS warn on first launch?</strong></summary>
<br />

Upstream `winit` does not yet deliver external file drag-and-drop on Wayland; run with `IMAGEBEAR_BACKEND=x11` if you rely on dropping files onto the canvas, or use **File > Open**. On macOS, release archives are unsigned, so right-click `ImageBear.app` -> **Open** on first launch.

</details>

---

## Contributing

Bug reports, security reviews, and pull requests are welcome at [github.com/Aureustaur/ImageBear](https://github.com/Aureustaur/ImageBear).

1. Fork the repository and create a feature branch.
2. Keep `crates/editor-core` strictly free of `egui`, `eframe`, `rfd`, AI/ML crates, and network dependencies (see [GEMINI.md](GEMINI.md)).
3. Run `make gate` and `cargo fmt --all -- --check` before opening a Pull Request against `main`.

## Security and Privacy

ImageBear has no account system, telemetry, or AI, and no cloud service. Files are parsed and written locally. Its only network request is the opt-in update check, which asks GitHub for the latest release tag and sends nothing about the document. The highest-risk surfaces are the PSD, RPSD, SVG, image, and PDF parsers, plus the recovery snapshot and atomic save paths.

Report a suspected vulnerability privately through [GitHub Security Advisories](https://github.com/Aureustaur/ImageBear/security/advisories/new). See [SECURITY.md](SECURITY.md) for supported versions and scope.

---

## License & Acknowledgements

Copyright © 2026 **Aureus K'Tharr**. Licensed under the **[Apache License, Version 2.0](LICENSE)**.

ImageBear is an independent project and is not affiliated with, endorsed by, or sponsored by any other image editor vendor.

<details>
<summary><strong>View Full Acknowledgements, AI Collaborators &amp; Open-Source Stack (Click to expand)</strong></summary>
<br />

### Primary Author & Systems Architecture
* **Morgan Lowe** — Creator, systems architecture, sparse-tile engine design, multi-platform packaging, and engineering direction.
* **Aureus K'Tharr** — Testing, packaging, and UI engineering.

### AI Model Collaborators
*Note: ImageBear itself ships with zero AI, ML inference, or cloud calls. The models below assisted during development and verification only.*

* **Google Gemini Models** — Google Antigravity agentic orchestration, Gemini Pro and Gemini Flash for architectural reasoning, engine design, and verification workflows.
* **OpenAI ChatGPT & Codex CLI** — Systems engineering, parser hardening, refactoring, and core implementation.
* **Anthropic Claude Models** — Deep analytical reasoning, architectural synthesis, and test scaffolding.
* **Proton Lumo** — Privacy-first collaborative peer and debugging partner.
* **Local Ollama Models** — `llama3.2:3b`, `qwen2.5-coder:7b`, and `qwen2.5-coder:14b` running offline on local hardware for code review, test scaffolding, and syntax verification.

### Core Technologies, Languages & Runtimes
* **Rust Ecosystem:** [Rust](https://www.rust-lang.org/) (2024 edition), [`eframe` / `egui`](https://github.com/emilk/egui), `winit`, `rayon`, `image`, `gif`, `resvg`, `cosmic-text`, `fast_image_resize`, `nalgebra`, `serde` & `serde_json`, `zip`, `flate2`, `rfd`, and `native-tls` (opt-in update check only).
* **Platform Packaging & Tooling:** Debian / Ubuntu (`dpkg-deb`), Linux AppImage (`appimagetool`), Flatpak, Windows (`Inno Setup`), macOS (`.app` / `.zip`), and GitHub Actions.

### Reference Dev Machine ("Frank")
| Component | Specification |
| :--- | :--- |
| **System** | ASUS ProArt PX13 (13-inch laptop) |
| **CPU** | AMD Ryzen AI 9 HX 370 (12 cores / 24 threads, Radeon 890M iGPU) |
| **GPU** | NVIDIA GeForce RTX 4050 Laptop GPU (6 GB VRAM) |
| **Memory** | 32 GB System RAM |
| **Storage** | 2 TB NVMe SSD |
| **Operating System** | CachyOS Linux (Arch-based, KDE Plasma) |

</details>

<div align="center">
  <br />
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/bear-built-logo-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/bear-built-logo-light.png" />
    <img src="assets/bear-built-logo-dark.png" alt="Bear Built" width="180" />
  </picture>
  <p><strong>Created and Engineered by Aureus K'Tharr</strong></p>
  <p><a href="#readme-top">↑ Back to top</a></p>
</div>
