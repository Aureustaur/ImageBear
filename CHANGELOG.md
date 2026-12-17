# Changelog

All notable changes to **ImageBear** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.1.1] - 2026-12-17

### Fixed

- The Crop size fields no longer break the panel layout. Pressing Tab while a field or another
  UI control has focus now moves focus instead of hiding the side panels, and stays that way
  until the canvas is clicked again.
- A bare click on the canvas outside an existing crop box leaves the box unchanged instead of
  creating a 1x1 crop.
- The Crop Aspect menu stays available while a pixel size is typed. Choosing an aspect clears
  the typed size and reshapes the crop box; Clear removes the size limit and resets the box to
  the largest shape for the selected aspect. Tiny crop boxes grow to a valid shape on an aspect
  change.
- A typed crop pixel size lasts only for one crop session and is cleared on commit, cancel,
  tool switch, or tab close. It no longer persists in the settings file.

## [2.1.0] - 2026-12-10

### Added

- The Export As dialog keeps a file size estimate up to date and writes the file on a worker
  thread, so the window stays responsive while a large export runs.
- A box fill tool (Fill > Box) paints a draggable rectangle.
- `packaging/install-appimage.sh` installs the latest release AppImage, desktop entry, and icon
  into the home directory, so a fresh machine needs no root access and no manual copying.

### Changed

- Fills now say why they painted nothing. Every fill mode, Edit > Fill, the Fill dialog and mask
  fills share one refusal path, so a zero opacity, a locked-alpha pixel, a click without a drag or
  a box outside the selection is reported in the status bar instead of doing nothing. A fill that
  changes no pixel no longer adds an undo step.
- The desktop shell takes its viewport, theme, icons, canvas cache, shortcuts, docks, options bar
  and dialogs from the shared `imagebear-editor-ui` crate, the same UI crate CutBear uses.

## [2.0.9] - 2026-12-06

### Added

- The About dialog now identifies the exact build: version, debug or release, platform, the git
  commit with a link when one is known, when the build was made, the Apache-2.0 licence with a
  link, and links to the source, releases, and issue tracker.
- `imagebear --version` prints the same commit and build time, so a build can be identified from
  the command line as well as the dialog.

### Changed

- A build made from a source archive without git metadata, such as the Flatpak tarball, says so
  instead of guessing a commit; a packager can stamp one through `IMAGEBEAR_GIT_COMMIT`.

## [2.0.8] - 2026-12-06

### Changed

- The startup update check runs at most once a day. The last attempt is stored in the settings
  file, so opening the editor repeatedly no longer means a GitHub request on every launch.
- A failed startup check also waits out the day instead of retrying on each launch, and a clock
  that moves backwards holds the check back rather than repeating it.
- Help > Check for Updates is unchanged and still checks whenever the item is used.

## [2.0.7] - 2026-12-06

### Added

- An optional update check. Help > Check for Updates asks the GitHub API for the latest release
  tag, then reports whether a newer version exists and links to its release page. A new
  "Check for new releases on startup" setting in Preferences runs the same check once per
  session; both paths are opt-in, and the startup check stays silent unless a newer release
  exists.
- The request is a single HTTPS GET carrying the running version in its User-Agent and nothing
  about the document. A failed check reports the releases page instead of retrying.

### Changed

- The Flatpak manifest grants `--share=network`, so the check works inside the sandbox.
- `native-tls` joins the dependency set as the one crate that is not pure Rust, linking the
  platform TLS library rather than building C code; the licence allowlist is unchanged.
- The privacy wording in the README, `SECURITY.md`, and the AppStream metadata now names the
  update check instead of claiming the editor has no network client.

## [2.0.6] - 2026-12-05

### Fixed

- Bristle tips no longer discard the dab's radial falloff. The hair pattern shadowed it with the
  across-hair coordinate, which made `hardness` do nothing on a fur brush and left every pixel on
  one side of the hair axis unpainted, so each dab was a half disc. Hairs now multiply into the
  falloff, which grades the stroke's edge instead of cutting it.

### Changed

- Fluff and Long Fur ship wider, 64 px and 76 px instead of 34 px and 40 px. At their old diameters
  they were a wisp on a 1600 px page.
- Fine Fur, Long Fur, Fluff and Cross Hatch drop their flow and opacity to take back the ink the
  falloff fix added: that fix stopped culling half of every dab, so the presets laid down about
  twice what they were tuned for. Both dials scale together, keeping each brush's buildup-to-
  ceiling balance, and the document-scale ink returns to within one percent of what it was.
- Long Fur and Fluff raise their hardness, to 0.55 and 0.50, now that hardness shapes a Bristle tip
  instead of being ignored: at 0.40 and 0.35 the outer third of the tip carried almost no ink and the
  stroke's silhouette came from scatter and hair gaps rather than the brush.
- Cross Hatch stops inheriting the fur defaults and sets its own: no curl, hairs closed into a solid
  band, strand length 1.6 and taper 0.2, so a hatch line stays a line. Half of its tip was empty
  before; it is now closer to a quarter.
- Flow and opacity came down again on Long Fur, Fluff and Cross Hatch to hold their document-scale
  ink at the recorded weight: the three land within 0.3, 0.1 and 1.3 percent of where they were.
- `docs/PERFORMANCE.md` records fresh Bristle latency numbers beside the old ones: a pointer sample
  now costs 1.2 to 1.5 ms instead of 0.9 to 1.4 ms, because the second half of every dab reaches the
  blend and the accumulation instead of being clamped away.
- The determinism test no longer re-renders every brush at document size, taking the gate's copy of
  it from 13.6 s to 0.5 s, and a new guard fails when a preset outgrows the scaled golden page.

### Added

- Bristle behaviour tests: one dab must ink its whole tip, hardness must fill the outer rings of
  the tip monotonically, and both sides of the hair axis must carry ink. The goldens can only say a
  brush has not changed, which is how a half-painted dab stayed current for as long as it did.
- A fur weight test: every fur preset is painted on the 1600 x 1200 document page and must stay
  within 3 percent of its recorded ink sum, with no golden-update escape, and a guard fails if a
  Bristle preset ships without a weight.
- `docs/BRUSHES.md`: what each of the twenty presets is for, its diameter, flow and opacity, and the
  document-scale ink a fur retune has to match.

## [2.0.5] - 2026-12-05

### Added

- Bristle tip settings: `BrushSettings::curl`, `hair_count` and `strand_length` replace the fixed
  fur values, with defaults that paint exactly what the presets painted before.
- `BrushSettings::taper` scales the Bristle tip's fade in and out (0 is a square start and stop);
  the fur presets use it to sharpen Fine Fur and draw Long Fur out.
- `BrushSettings::hair_coverage` sets how much of its gap each hair fills (0.7 leaves daylight
  between hairs, 1.0 closes it) instead of the fixed 0.7 band.
- `BrushSettings::hair_angle_deg` holds the bristle hairs at one angle, measured from the page,
  instead of running them along the stroke, so fur grain stays put when the stroke changes
  direction. `None`, the default, is the old behaviour.

### Changed

- Bristle hairs thin and fade over the last third of their own length instead of stopping at a
  blunt cut, so a fur strand ends as a painted hair and a hooked tip reads as a point.
- Documented InkBear across the app guide, install notes, related projects, compatibility
  notes, and engine release notes. The app chart now links InkBear and shows the paint-then-edit
  workflow.
- Release pages now include a Related projects section linking InkBear and CutBear.

## [2.0.4] - 2026-12-05

### Fixed

- The branding gate now recognizes legacy-name marker blocks in packaged README files
  checked out with CRLF line endings. Windows archives are accepted, while a legacy
  alias outside the documented block still fails.
- The packaging icon contract now finds the icon inside the Linux portable archive's
  application directory as well as at the archive root. The portable tar, Debian
  package, AppImage, Windows archives, and macOS bundle all pass the same check.

## [2.0.2] - 2026-12-05

### Added

- Wet blend brush: `BrushSettings::wet_mix` lets a stroke pick colour up from the canvas as it
  travels and carry it into the paint, reading the pre-stroke snapshot so the brush does not
  dry out on its own marks. A dry brush paints exactly as before, and a Wet Blend preset joins
  the Wet Media category.
- Actions: record deterministic document edits (Image Size, canvas rotation and flips,
  destructive adjustments, and destructive filters) into a plain JSON recipe, and replay a
  recipe on a folder with the new headless `imagebear-cli batch` verb. Source files are never
  modified; a failing file is reported and the batch continues.
- Documented the 16-bit limit plainly: 16-bit PSD and RPSD documents round-trip with full
  samples through save and reopen, while compositing, edits, and every flattened export are
  8-bit per channel. There is no bit-depth mode switch yet.
- The branding gate now rejects the 1.x legacy product name unless an allowlisted alias
  covers the file and literal. The desktop entry's legacy MIME type is registered as a real
  alias, and the stale tag example in `AGENTS.md` is fixed.
- Documented the metadata policy: ICC profiles are preserved where supported, while XMP, EXIF, and IPTC metadata are not copied into exports.
- Added release-page download, requirements, upgrade, verification, known-issues, metadata, license, privacy, and support sections.
- Added a machine-readable release manifest, a CycloneDX SBOM, a published-release page contract, and a draft-first release flow.
- Added the maintainer release checklist and pull-request release-readiness template.
- Extended the branding gate to inspect packaged tar, zip, and Debian archives, with archive regression cases for all three formats.
- Added a packaging icon contract that checks the source artwork, desktop entry, ICO frames, portable archives, Debian packages, AppImages, macOS bundles, and Windows archives, and added AppImage packages to the release workflow.
- Added an AppStream screenshot and AppStream validation to CI and the release workflow.

### Changed

- Replaced the inherited app icon and README lockup with the new ImageBear icon and logo SVG artwork, the regenerated PNG sizes, and the Windows ICO frames.
- Tightened the branding gate so legacy-name prose is accepted only inside documented marker blocks, while packaging aliases use exact-line allowances.
- Wrapped the README logo in an accessible H1 so the document keeps a top-level heading.

### Fixed

- PNG imports now apply supported embedded ICC profiles to the pixels and convert them to the sRGB working space; unsupported profiles are kept for PSD and RPSD round-trips.
- JPEG and TIFF imports now honor EXIF orientation before the document is built.

## [2.0.1] - 2026-12-05

### Changed

- Replaced inherited third-party editor branding with neutral ImageBear terminology in the About dialog, documentation, desktop integration, and source identifiers.
- Updated the Linux desktop entry to drop the external PSD MIME association; PSD import and export remain available through File > Open.
- Renamed internal theme identifiers and the editor parity test to neutral names. No editing behavior changed.

<!-- legacy names:start -->
## [2.0.0] - 2026-12-05

### Changed

- Renamed PhotoBear to ImageBear. Releases through 1.2.2 were published under
  the PhotoBear name; the application, CLI, engine crate, repository,
  installers, desktop entry, bundle identifier, and release assets now use
  ImageBear.
- Existing preferences, recent files, and autosave recovery snapshots migrate
  from the PhotoBear configuration directory on first launch. `PHOTOBEAR_CONFIG`
  and `PHOTOBEAR_BACKEND` remain accepted as legacy aliases.
- Renamed the engine crate to `imagebear-editor-core`. The library name remains
  `editor_core`, and the published `editor-core-v1.2.2` tag remains available
  for CutBear until its next engine update.
- The Debian package replaces `photobear`, and the Windows installer keeps the
  same application identity so 1.x installs upgrade in place.
<!-- legacy names:end -->

### Removed

- Cutter-only APIs from `editor-core`: SVG direct-cut extraction
  (`svg_cut_geometry`, `SvgCutGeometry`, and `SvgCutFeature`) and text-layer
  glyph outlines. ImageBear stays an editor; CutBear owns its cutting geometry.

## [1.2.2] - 2026-12-05

### Fixed

- Fixed the Windows installer build by using Inno Setup's `AppSupportURL` directive instead of the unsupported `SupportURL` name.
- Rebuilt the 1.2.1 release as 1.2.2 because the 1.2.1 desktop archives were never published.

## [1.2.1] - 2026-12-04

### Changed

- Formalized `editor-core` as a versioned engine contract with dedicated `editor-core-v*` tags and a published compatibility matrix.
- Added mirrored SVG, PDF, DXF, PSD, and RPSD compatibility fixtures shared with CutBear.
- Added an upgrade note for users moving from the combined ImageBear 1.1.0 release to the separated applications.
- Hardened CI with dependency, license, and vulnerability checks; added Dependabot updates and release provenance.

## [1.2.0] - 2026-12-04

### Changed

- CutBear is now a separate project with its own repository and releases.
- CutBear moved to [github.com/Aureustaur/CutBear](https://github.com/Aureustaur/CutBear) so the editor and cutter can be discovered, downloaded, and versioned independently.
- ImageBear releases now contain only the ImageBear desktop application. CutBear archives are no longer attached to ImageBear releases.
- ImageBear's document engine remains in `editor-core`; CutBear consumes the tagged `v1.1.0` release instead of sharing ImageBear's workspace.

### Removed

- The embedded CutBear cutter workspace and its right-dock panel.
- File > Open in CutBear and the temporary RPSD handoff path.
- The `editor-plotter` crate and the `cutbear-cli` commands from the ImageBear workspace.

## [1.1.0] - 2026-12-04

### Added

- A pure-Rust `cutbear-core` production layer shared by ImageBear, the standalone CutBear app, and the new headless `cutbear-cli`. It owns path cleanup, blade offset and overcut, inside-out ordering, weeding boxes and easy-weed split lines, material presets, preflight, multi-pass output, and HP-GL/GP-GL/DMPL encoders without depending on egui.
- A standalone `cutbear-app` shell split from the shared `cutbear-ui` panel, with the same production and preflight controls as ImageBear and an HP-GL export action.
- Standalone CutBear project creation with a name, physical width and height, and millimetre or inch units, plus Add Artwork import that fits SVG, PDF, DXF, and image files into the current project.
- Standalone CutBear archives for Linux, Windows, and macOS, built and published alongside ImageBear with the desktop app, CLI, README, license, and SHA-256 checksum files.
- A `cutbear-cli` with `inspect`, `preflight`, `encode`, `send`, `materials`, and `protocols` commands. `send` supports serial ports, TCP/IP plotters, and local CUPS raw queues, and both `encode` and `send` refuse jobs with blocking preflight errors.
- CutBear preflight reports duplicate paths, tiny features, zero-length paths, open contours, self-intersections, and geometry outside the selected media before sending.
- CutBear production controls for material presets, pass count, blade offset, overcut, cleanup, inside-out ordering, and weeding boxes or split lines. Blocking preflight errors disable Send.
- Material starting points for cast vinyl, calendered vinyl, heat-transfer vinyl, reflective sheeting, and mask film.
- CutBear PDF and DXF import. PDF paths are flattened from page content streams, including Flate-compressed streams, with warnings for text, images, forms, clipping, rotation, and unsupported filters. DXF reads LINE, LWPOLYLINE, POLYLINE, CIRCLE, ARC, ELLIPSE, and SPLINE entities, converts declared units to millimetres, and reports unsupported entities instead of dropping them.
- Automatic CutBear tiling for artwork larger than the cutter media, with overlapping sheet panels, registration crosses, numbered sheet navigation, and a direct send action for the selected sheet.
- An operator-confirmed batch queue for tiled sheets, with per-sheet status, retry for a failed sheet, and a cancel that stops the rest of the queue.
- Direct cutting of imported SVG layers, preserving curves, holes, multiple subpaths, and layer and group transforms. Unsupported SVG features such as text, clip paths, masks, filters, and embedded images are reported as warnings instead of being dropped silently.
- CutBear cuts click-selected artwork across all visible layers by default, so Shift-clicking pieces on different layers no longer requires switching Cut Source to Selection outline.
- A CutBear machine menu with built-in Roland CAMM-1 CM-12, CM-24, and GX-24 profiles. Selecting a model applies its force and speed defaults, media limits, and serial settings, and the choice is remembered between sessions.
- A Custom cutter option for machines that accept the current CAMM-GL output, with editable cut area, units per millimetre, force and speed limits and defaults, and serial settings. The configuration and selected machine are saved in preferences.

### Changed

- The cutter job and profile model now lives in `cutbear-core`. `editor-plotter` consumes it and re-exports the existing types, so ImageBear keeps its current APIs while CutBear no longer depends on ImageBear's plotter crate.
- The release workflow now runs the formatting and quality gates before packaging and publishes structured notes with a short summary, categorized changes, verification, a SHA-256 asset table, and a compare link.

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

- Initial public release of ImageBear: a local-first raster and vector editor in pure Rust.
- Sparse 256 x 256 copy-on-write raster tiles, tile-diff undo and redo, layer masks, clipping masks, groups, smart objects, and 27 blend modes.
- Classic desktop shell with a menu bar, tool strip, options bar, tabbed document docks, Layers, Channels, Paths, History, and Animation panels.
- Brush, pencil, eraser, background eraser, clone stamp, healing and spot healing, patch, blur, sharpen, smudge, dodge, burn, and sponge tools.
- Right-click brush popup for brush-based tools, with preset brush tips and size, hardness, opacity, strength, or exposure controls.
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
- Headless `imagebear-cli` with `convert` and `info` commands, format conversion, resizing, filter selection, and quality control.
- Cross-platform release packaging for Linux x86_64, Windows x86_64, and macOS Apple Silicon.

### Changed

- Screen-centered dialogs now open near the center of the active window, remain movable, and can be repositioned away from the canvas.
- Layer styles and blending options commit in one step and can be copied, pasted, and cleared from the Layer menu.
- The Paint Bucket is the default fill tool and icon, with legacy settings migrated once.
- Brush preset changes are reflected in the options bar, and manual size, hardness, or opacity changes select the Custom preset.

### Security

- Local-only by design: no generative AI, cloud APIs, accounts, telemetry, or network client.
- File parsers, RPSD archive extraction, recovery snapshots, and atomic save paths are the primary security surfaces. See [SECURITY.md](SECURITY.md).

[1.2.2]: https://github.com/Aureustaur/ImageBear/releases/tag/v1.2.2
[1.2.1]: https://github.com/Aureustaur/ImageBear/releases/tag/v1.2.1
[1.2.0]: https://github.com/Aureustaur/ImageBear/releases/tag/v1.2.0
[1.1.0]: https://github.com/Aureustaur/ImageBear/releases/tag/v1.1.0
[1.0.1]: https://github.com/Aureustaur/ImageBear/releases/tag/v1.0.1
[1.0.0]: https://github.com/Aureustaur/ImageBear/releases/tag/v1.0.0
