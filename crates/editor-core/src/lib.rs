//! Core document model, sparse 256x256 tile engine, blending, compositing,
//! selections, vector/SVG & text layers, deterministic brush/retouch/fill tools,
//! history, and raster/SVG I/O for ImageBear.

pub mod adjustments;
pub mod animation;
pub mod blend;
pub mod clipboard;
pub mod color;
pub mod compositor;
pub mod document;
pub mod filters;
pub mod history;
pub mod icc;
pub mod io;
pub mod layer;
pub mod recipe;
pub mod selection;
pub mod styles;
pub mod text;
pub mod tile;
pub mod tools;
pub mod transform;
pub mod vector;

pub use adjustments::{
    AdjustmentOp, apply_adjustment_commit, apply_adjustment_pixel, apply_adjustment_preview,
    build_curve_lut, compute_layer_histogram,
};
pub use animation::{AnimationFrame, AnimationLoop, AnimationTimeline};
pub use blend::{BlendMode, blend_pixel, blend_pixel_at};
pub use clipboard::{ImageClipboard, PasteMode};
pub use color::{BitDepth, ColorF32, ColorRgba8, ColorRgba16, linear_to_srgb, srgb_to_linear};
pub use compositor::{
    CompositorScratch, FilterLayerCache, FilterPreviewQuality, composite_tile_subrect,
    composite_tile_subrect_with_cache, composite_tiles_parallel,
    composite_tiles_parallel_with_cache, composite_tiles_parallel_with_quality,
};
pub use document::{
    CanvasDoc, CanvasTransform, FillOutcome, FillRefusal, Guide, GuideAxis, SavedPath,
    SavedSelection, decode_image_bytes_rgba, encode_png_rgba8, export_document_svg,
    import_svg_layer_from_file, load_image_file, open_svg_file, place_image_layer_from_file,
    save_png_file, save_svg_file,
};
pub use filters::{FilterOp, apply_filter_commit, apply_filter_preview};
pub use history::{
    DEFAULT_HISTORY_LIMIT, HistoryAction, HistoryEntry, HistoryStack, LayerMaskDiff, LayerTileDiff,
};
pub use icc::{IccProfile, attach_png_icc, png_icc_profile};
pub use io::{
    ExportFormat, ExportOptions, SaveForWebFormat, SaveForWebOptions, SaveForWebPreset,
    SaveForWebResult, decode_gif_frames, decode_webp_frames, encode_animated_webp,
    encode_export_bytes, encode_gif_frames, encode_save_for_web, encode_save_for_web_animation,
    encode_save_for_web_from_rgba, export_document_to_file, export_pdf_bytes, load_psd_file,
    load_rpsd_file, read_psd_bytes, read_rpsd_bytes, save_pdf_file, save_psd_file, save_rpsd_file,
    write_file_atomic, write_psd_bytes, write_rpsd_bytes,
};
pub use layer::{GroupLayer, Layer, LayerId, LayerKind, PaintTarget, RasterLayer};
pub use recipe::{
    MAX_RECIPE_BYTES, MAX_RECIPE_DIMENSION, MAX_RECIPE_STEPS, RECIPE_FORMAT, RECIPE_VERSION,
    Recipe, RecipeStep, apply_recipe, fit_dimensions,
};
pub use selection::{
    LassoMode, LassoSettings, MagicWandSettings, MarqueeMode, MarqueeSettings, SelectionMask,
    SelectionOp, magnetic_snap_point,
};
pub use styles::{
    BevelDirection, BevelEmbossStyle, BlendIfSettings, ColorOverlayStyle, DropShadowStyle,
    GradientOverlayStyle, InnerGlowStyle, InnerShadowStyle, LayerStyles, OuterGlowStyle,
    StrokePosition, StrokeStyle,
};
pub use text::{TextAlign, TextLayer, TextWarp, list_system_font_families};
pub use tile::{
    DirtyRegion, MaskTile, MaskTileGrid, PixelRect, TILE_PIXELS, TILE_SIZE, Tile, TileCoord,
    TileGrid,
};
pub use tools::{
    BUILTIN_BRUSH_PRESETS, BackgroundEraserLimits, BackgroundEraserSampling,
    BackgroundEraserSettings, BrushPreset, BrushSettings, BrushTipShape, CloneSession,
    CloneStampSettings, CropAspect, CropSettings, DodgeBurnSession, DodgeBurnSettings, EraserMode,
    EraserSettings, ExposureMode, EyedropperSampleSize, EyedropperSettings, FillToolMode,
    FilterBrushMode, FilterBrushSession, FilterBrushSettings, GradientSettings, GradientType,
    HealingMode, HealingSession, HealingSettings, PathSelectMode, PathSelectSettings, PenSettings,
    PencilSettings, PressureSettings, StrokeMode, StrokeSession, ToneRange, ToolId,
    TypeToolSettings, VectorShapeKind, VectorShapeSettings, apply_gradient, apply_paint_bucket,
    apply_patch_tool, apply_smart_fill, poisson_blend_patch,
};
pub use transform::{
    Anchor9, FreeTransformQuad, ResampleFilter, layer_content_bounds, raster_non_empty_bounds,
    resize_rgba8, solve_homography, transform_raster_layer, translate_layer_tree,
};
pub use vector::{
    Affine2D, AnchorPoint, StrokeCap, StrokeJoin, VectorContent, VectorFill, VectorLayer,
    VectorPath, VectorStroke, VectorSubpath, path_to_selection_mask, sample_vector_path_points,
};
