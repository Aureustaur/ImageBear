# Changelog

All notable changes to **PhotoBear** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.1] - 2026-12-03

### Added

- Mode switching for Blur, Sharpen, and Smudge in the right-click brush popup, with the popup title following the active mode.
- Mode switching for Dodge, Burn, Sponge Saturate, and Sponge Desaturate in the right-click brush popup.
- Flow and Spacing sliders for the Brush in the right-click brush popup.
- A live tip preview in the brush popup that follows size, hardness, spacing, strength, and the active mode, including a hard square tip for the Block eraser.

### Fixed

- Clicks inside the brush popup and other floating menus over the canvas no longer paint, sample, pan, or zoom the image behind them.
- An ultra-fast click that presses and releases in the same frame now paints its dab, samples the eyedropper, and finalizes move, text, selection, crop, gradient, shape, and path gestures in that frame instead of dropping the press or leaving drag state behind.

## [1.0.0] - 2026-12-03

### Added

- Initial public release of PhotoBear: a local-first, CS6-style raster and vector editor in pure Rust.
- Sparse 256 x 256 copy-on-write raster tiles, tile-diff undo and redo, layer masks, clipping masks, groups, smart objects, and 27 blend modes.
- CS6 Essentials shell with a menu bar, tool strip, options bar, tabbed document docks, Layers, Channels, Paths, History, and Animation panels.
- Brush, pencil, eraser, background eraser, clone stamp, healing and spot healing, patch, blur, sharpen, smudge, dodge, burn, and sponge tools.
- Photoshop-style right-click brush popup for brush-based tools, with preset brush tips and size, hardness, opacity, strength, or exposure controls.
- Marquee, lasso, magnetic lasso, magic wand, color range, quick mask, feather, refine edge, saved selections, and alpha channels.
- Adjustment layers and direct adjustments for curves, levels, exposure, color balance, hue and saturation, black and white, gradient map, and related operations.
- Filter layers and direct filters for blur, sharpen, noise, pixelate, emboss, edge detection, solarize, vignette, distortion, and clouds.
- Editable layer styles: drop shadow, inner shadow, outer glow, inner glow, bevel and emboss, stroke, color overlay, and gradient overlay.
- Bezier paths, vector shapes, path-to-selection, editable text, vector SVG import, and vector SVG export.
- Free transform with scale, rotate, skew, distort, perspective, flip, crop, and selection transforms.
- Frame animation timeline with onion skin, frame delays, looping, reverse, frames from layers, and animated GIF and WebP export.
- Layered PSD and RPSD import and export, plus PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, SVG, and PDF export.
- ICC profile preservation, PNG ICC profile embedding, and a per-document linear-light blending toggle.
- Atomic saves, background saves, crash-recovery snapshots, recent files, last-session restore, and configurable history memory limits.
- Headless `photobear-cli` with `convert` and `info` commands, format conversion, resizing, filter selection, and quality control.
- Cross-platform release packaging for Linux x86_64, Windows x86_64, and macOS Apple Silicon.

### Changed

- Screen-centered dialogs now open near the center of the active window, remain movable, and can be repositioned away from the canvas.
- Layer styles and blending options commit in one step and can be copied, pasted, and cleared from the Layer menu.
- The Paint Bucket is the default fill tool and icon, with legacy settings migrated once.
- Brush preset changes are reflected in the options bar, and manual size, hardness, or opacity changes select the Custom preset.

### Security

- Local-only by design: no generative AI, cloud APIs, accounts, telemetry, or network client.
- File parsers, RPSD archive extraction, recovery snapshots, and atomic save paths are the primary security surfaces. See [SECURITY.md](SECURITY.md).

[Unreleased]: https://github.com/morganlowe/PhotoBear/compare/v1.0.1...HEAD
[1.0.1]: https://github.com/morganlowe/PhotoBear/releases/tag/v1.0.1
[1.0.0]: https://github.com/morganlowe/PhotoBear/releases/tag/v1.0.0
