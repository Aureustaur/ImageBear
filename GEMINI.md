# PhotoBear Engineering Charter (`GEMINI.md`)

PhotoBear is a fast, lightweight, free, cross-platform desktop raster & vector photo editor in Rust (2024 edition) modeled after Adobe Photoshop CS6.

## Non-Negotiable Constraints

1. **Strict No-AI Rule:** Zero generative AI, neural networks, ML inference crates, cloud APIs, telemetry, or online accounts. All raster, vector, and retouching math must be 100% local and deterministic.
2. **Pure Rust & Permissive Licenses Only:** Use only pure-Rust crates (zero C/C++ build dependencies) licensed under MIT, Apache-2.0, BSD, or Zlib.
3. **Strict Core / UI Separation:**
   - `crates/editor-core`: document graph, sparse tile storage, blending, compositing, tools, I/O, and history. Must have **zero** `egui` / `eframe` / `rfd` dependencies.
   - `crates/editor-app`: `eframe`/`egui` CS6 dark shell, shortcuts, tool options bar, panels, and tiled GPU dirty-tile/rect texture uploader.
4. **256×256 Sparse CoW Tile Architecture:**
   - Raster layers and layer masks use sparse 256×256 tiles (`Arc<Tile>` / `Arc<MaskTile>`) for Copy-on-Write tile-diff undo/redo and fast pruning of fully transparent tiles.
   - Hot loops (brush dabs, compositing) reuse pre-allocated scratch buffers and operate strictly on viewport-visible dirty tiles / dirty sub-rects (`TextureHandle::set_partial`).
5. **Color & Blending:**
   - Working space is sRGB with normalized `f32` (`0.0..=1.0`) sRGB internal blending by default for CS6/`.psd` parity, plus a per-document `linear_blending: bool` toggle.
6. **Testing:** Every milestone must ship with passing unit tests in `editor-core` covering tile/CoW invariants, color math, compositor behavior, tool math, and undo/redo integrity.
