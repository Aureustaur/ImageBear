# **Project Specification: PhotoBear — CS6-Style Rust Raster & Vector Photo Editor**

# **1\. Mission & Hard Constraints**

Build a fast, lightweight, free, cross-platform desktop photo and graphics editor in Rust modeled after Adobe Photoshop CS6.

* **STRICT NO-AI RULE:** Zero generative AI, neural networks, ML inference crates, cloud APIs, telemetry, or online accounts. All raster, vector, and retouching math must be 100% local and deterministic.  
* **Target Architecture:**  
  * **Language:** Rust (stable, 2024 edition)  
  * **GUI:** `eframe` \+ `egui` (classic CS6 dark gray `#282828` / `#383838` / `#535353` theme, left vertical tool strip, top context-sensitive Options Bar, central tabbed/pan-zoom canvas, right dock for Navigator, Adjustments, Layers, Channels/Paths, and History)  
  * **Raster Engine:** `image`, `rayon` (parallel 256×256 sparse tile compositing), `fast_image_resize` (Lanczos3/Bicubic/Nearest transforms)  
  * **Vector & SVG Engine:** `usvg` \+ `resvg` \+ `tiny-skia` (SVG import, vector shape/path layers, non-destructive rasterization at any zoom/transform) \+ `fontdb` / `cosmic-text` (text layers)  
  * **PSD & Multi-Format I/O:** Custom pure-Rust binary PSD reader & writer (layer trees, nested group folders, blend modes, masks, PackBits RLE/raw channels, composite preview), plus `image` (including pure-Rust `image-webp`) \+ `resvg` for multi-format export, with zero C/C++ build dependencies  
  * **File Dialogs:** `rfd`

# **2\. Cargo Workspace Layout**

Strictly separate core document/rendering logic from egui UI code:

```
workspace/
├── Cargo.toml
├── GEMINI.md
└── crates/
    ├── editor-core/      # Document graph, raster/vector/text layers, blend math, tools, PSD/SVG/export I/O, history
    └── editor-app/       # eframe/egui shell, shortcuts, tool options bar, panels, tiled GPU dirty-tile/rect texture uploader
```

# **3\. Core Document & Layer Model (editor-core)**

Every document (`CanvasDoc`) has `width`, `height`, `dpi`, `color_profile` (sRGB working space; sRGB `f32` (`0.0..=1.0`) default internal blending for CS6/`.psd` parity, with an optional per-document `linear_blending: bool` toggle), `layers: Vec<Layer>`, `selection: SelectionMask`, `paths: Vec<VectorPath>`, and `history: HistoryStack` (Copy-on-Write 256×256 tile-diff undo/redo).

## **Layer Variants**

1. **Raster Layer:** Sparse 256×256 tile-backed RGBA storage (`Arc`-shared tiles for CoW tile-diff undo) with reusable `f32` tile scratch buffers, `(x, y)` offset, `opacity`, `blend_mode`, `lock_alpha`, and optional sparse 256×256 single-channel Layer Mask.  
2. **Vector / SVG Layer:** Retains resolution-independent geometry (`tiny_skia::Path` / `usvg::Tree`), fill (Solid, LinearGradient, RadialGradient), stroke (width, cap, join, dash), and affine Transform. Rasterized on-demand into a cached layer tile at current document resolution; scales/rotates without pixelation until explicitly rasterized.  
3. **Text Layer:** Editable string, font family (`fontdb`), size, weight, tracking, leading, alignment, anti-aliasing, and color; rendered via `cosmic-text` \+ `tiny-skia` and editable until rasterized.  
4. **Group / Folder Layer:** Hierarchical nesting with PassThrough or explicit BlendMode, group opacity, and group mask.

## **Blend Modes (All 27 CS6 Standard Modes)**

Implement exact per-channel formulas in normalized `f32` (`0.0..=1.0`) sRGB space by default for CS6/`.psd` parity, with optional per-document linear-light blending via sRGB↔linear transfer:

* Normal, Dissolve  
* Darken, Multiply, ColorBurn, LinearBurn, DarkerColor  
* Lighten, Screen, ColorDodge, LinearDodge (Add), LighterColor  
* Overlay, SoftLight, HardLight, VividLight, LinearLight, PinLight, HardMix  
* Difference, Exclusion, Subtract, Divide  
* Hue, Saturation, Color, Luminosity (HSL/HCL component blends)

# **4\. Complete CS6 Feature & Toolset Scope**

## **A. Navigation & Canvas Controls**

* **Zoom (Z):** Smooth scroll-wheel zoom toward cursor, Ctrl++ / Ctrl+-, Ctrl+0 (fit), Ctrl+1 (100%); nearest-neighbor pixel grid at \>=400% zoom, bilinear below.  
* **Pan (H / Space \+ Drag / Middle-Mouse):** 60fps viewport panning.  
* **Crop (C) & Canvas/Image Size:** Interactive crop box with aspect-ratio presets, straighten angle, "Delete Cropped Pixels" toggle, Image Size (Lanczos3/Bicubic/Nearest), and Canvas Size anchor grid.  
* **Rulers, Guides & Grid:** Toggleable pixel/inch/cm rulers (Ctrl+R), draggable horizontal/vertical snap guides (Ctrl+;), and checkerboard transparency grid.

## **B. Selection Tools & Marching Ants**

* **Marquee (M):** Rectangular, Elliptical, Single Row, Single Column (with Shift add, Alt subtract, Shift+Alt intersect, fixed ratio/size).  
* **Lasso (L):** Freehand Lasso, Polygonal Lasso, and Magnetic Lasso (edge-gradient snapping using Sobel magnitude—pure deterministic math).  
* **Magic Wand (W) & Color Range:** Contiguous/non-contiguous flood-fill tolerance (0..=255) and global Color Range selection dialog.  
* **Selection Operations:** Select All (Ctrl+A), Deselect (Ctrl+D), Invert (Ctrl+Shift+I), Feather (Gaussian blur on SelectionMask), Expand/Contract (morphological dilation/erosion), and animated marching-ants contour overlay.

## **C. Raster Painting & Photo Cleanup Tools**

* **Brush (B) & Pencil (N):** Diameter, hardness (analytic smoothstep falloff), opacity, flow, spacing, angle/roundness, and pressure sensitivity (winit pointer events).  
* **Eraser (E):** Brush-mode, Block-mode, and Background Eraser (color-distance sampling).  
* **Clone Stamp (S):** Alt+Click source anchor, aligned/non-aligned offset, live source-preview ghost inside cursor, opacity/flow/hardness.  
* **Spot Healing / Healing Brush (J):** Deterministic patch/neighborhood sampling that matches source texture high-pass detail onto target low-pass luminance/color (Poisson/Laplacian pyramid blend—zero AI).  
* **Patch Tool (J):** Drag selection to source area and blend boundary seamlessly.  
* **Blur / Sharpen / Smudge (R):** Local kernel convolution and pixel dragging within brush radius.  
* **Dodge / Burn / Sponge (O):** Shadows/Midtones/Highlights exposure and saturation brushes.  
* **Gradient (G) & Paint Bucket (G):** Linear, Radial, Angle, Reflected, Diamond gradients with multi-stop editor; tolerance-based flood fill.  
* **Eyedropper (I):** Sample foreground/background color (1x1, 3x3, 5x5 average).

## **D. Vector, SVG & Path Tools**

* **Pen Tool (P):** Cubic Bézier anchor placement, handle dragging, add/delete/convert anchor point, stroke path with Brush, or convert path to SelectionMask.  
* **Path Selection (A):** Direct selection (move individual anchors/handles) and Path selection (move whole subpaths).  
* **Vector Shapes (U):** Rectangle, Rounded Rectangle (editable corner radii), Ellipse, Polygon, Line, and Custom Path shapes as live Vector Layers.  
* **SVG Import & Export:** Drag-and-drop or Place `.svg` as an editable/scalable Vector Layer (`usvg`), or open `.svg` directly as a layered vector document; export vector layers or flattened artwork to clean `.svg`.  
* **Horizontal Type (T):** Live editable Text Layers with kerning, line height, warp/arc presets, and "Convert to Vector Shape" / "Rasterize Type".

## **E. Transforms & Color Adjustments**

* **Move (V) & Free Transform (Ctrl+T):** Interactive bounding box handles for Scale, Rotate, Skew, Distort, Perspective (homography matrix via `nalgebra`), and Flip H/V.  
* **Image Adjustments (Live Preview Dialogs):**  
  * Brightness/Contrast, Levels (input/output black/white/gamma \+ histogram), Curves (cubic spline RGB \+ per-channel), Exposure  
  * Hue/Saturation/Lightness (master \+ Reds/Yellows/Greens/Cyans/Blues/Magentas), Color Balance, Vibrance, Black & White channel mixer, Invert (Ctrl+I), Threshold, Posterize, Desaturate (Ctrl+Shift+U)  
* **Filters:** Gaussian Blur, Box Blur, Motion Blur, Radial Blur, Unsharp Mask, High Pass (crucial for frequency-separation skin/photo retouching), Add Noise, Median (dust/scratch removal).

# **5\. File Format Support (Open & Save/Export)**

| Format | Read | Write / Export | Implementation Notes |
| :---- | :---- | :---- | :---- |
| **.psd** (Photoshop) | Yes | Yes | Custom pure-Rust binary PSD reader & writer supporting nested group folders, layer records, channel PackBits RLE/raw data, blend modes, opacity, visibility, layer masks, and composite preview. |
| **.rpsd** (Native) | Yes | Yes | Lossless ZIP archive (`manifest.json` \+ Zstd/Deflate tile chunks \+ embedded `.svg` trees \+ font metadata \+ undo snapshots) preserving full non-destructive Vector/Text layers. |
| **.svg** | Yes | Yes | Parse via `usvg` into Vector Layers; export vector layers or traced paths back to clean `.svg`. |
| **.png** | Yes | Yes | 8-bit & 16-bit RGBA/Grayscale with transparency (`image` / `png` crate). |
| **.jpg / .jpeg** | Yes | Yes | Configurable quality (1..=100), progressive toggle, chroma subsampling, flattened background matte. |
| **.webp** | Yes | Yes | Pure-Rust lossless RGBA read & export (`image` / `image-webp`, zero C/C++ build dependencies). |
| **.tiff / .tif** | Yes | Yes | Uncompressed / Deflate / LZW lossless raster export (`tiff` crate). |
| **.bmp / .tga / .ico** | Yes | Yes | Standard legacy/icon raster formats via `image` crate. |

# **6\. Phased Execution Plan for Antigravity**

## **Phase 1: Workspace, CS6 UI Shell & Tiled Dirty-Rect Canvas**

* Scaffold `editor-core` and `editor-app` Cargo crates.  
* Build the CS6 dark theme in `egui` with left Tool Strip, top Options Bar, central Viewport, and right collapsible Docks.  
* Implement 256×256 sparse tile-backed `RasterLayer` storage (`Arc<Tile>` CoW tile-diff undo), viewport-only compositing, and a tiled GPU `egui::TextureHandle` grid with dirty-tile / dirty-rect partial uploads so brush strokes only recomposite and upload modified regions.  
* Implement Zoom, Pan, Rulers/Guides, Brush (B), and Eraser (E).

## **Phase 2: Multi-Layer Compositor, Blend Modes & History**

* Implement all 27 CS6 blend modes, layer masks, group layers, and `rayon`\-parallelized compositing.  
* Build the Layers panel (drag-reorder, blend dropdown, opacity, lock transparency, add/invert mask) and clickable History panel (Ctrl+Z / Ctrl+Shift+Z).

## **Phase 3: Selections & Photo Retouching Suite**

* Implement Marquee (M), Lasso/Polygonal/Magnetic Lasso (L), Magic Wand (W), Feather, and animated marching ants.  
* Implement Clone Stamp (S), deterministic Healing/Spot Healing (J), Patch tool, Smudge/Blur/Sharpen (R), and Dodge/Burn (O).

## **Phase 4: Vector/SVG Engine, Pen Tool & Text Layers**

* Integrate `usvg` \+ `tiny-skia` for Vector Shape tools (U), cubic Bézier Pen tool (P), Direct Selection (A), and `.svg` import/export.  
* Integrate `cosmic-text` for editable Type layers (T).

## **Phase 5: Free Transform, Adjustments, Filters & PSD/Format I/O**

* Implement Free Transform (Ctrl+T) with `fast_image_resize` and perspective homography.  
* Implement Levels, Curves, Hue/Saturation, Gaussian Blur, High Pass, and Unsharp Mask with live canvas previews.  
* Implement custom pure-Rust layered `.psd` import & export, native `.rpsd`, and multi-format export dialog (PNG, JPG, WebP, TIFF, SVG, BMP, ICO) with live file-size estimate and preview.

# **7\. Engineering & Verification Rules**

1. **Zero Full-Canvas Copies in Hot Loops:** Reuse pre-allocated 256×256 tile scratch buffers for brush dabs, use Copy-on-Write tile-diff undo, and limit compositing \+ GPU texture uploads strictly to viewport-visible dirty tiles / dirty rects.  
2. **Test Suite (`editor-core`):** Every milestone must ship with unit tests covering blend mode math, PSD layer/mask roundtrip read/write, SVG vector layer rasterization, selection mask clipping, and undo/redo state integrity.  
3. **Offline, Open-Source & Pure-Rust Only:** Only use pure-Rust crates (zero C/C++ build dependencies) with MIT, Apache-2.0, BSD, or Zlib licenses.

