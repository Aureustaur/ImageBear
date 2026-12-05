//! Deterministic, local edit recipes (Actions) for one document or a whole folder.
//!
//! A recipe is a plain JSON file holding an ordered list of document edits. It never stores
//! selections, layer ids, file paths, timestamps, or random seeds, so replaying the same
//! recipe on the same input renders identical pixels, and one file can run across a folder.
//! The desktop Actions recorder writes recipes and `imagebear-cli batch` replays them.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::adjustments::{AdjustmentOp, apply_adjustment_commit};
use crate::document::CanvasDoc;
use crate::filters::{FilterOp, apply_filter_commit};
use crate::io::write_file_atomic;
use crate::transform::ResampleFilter;

/// Marker written to every recipe file, so a stray JSON file fails with a clear message.
pub const RECIPE_FORMAT: &str = "imagebear-actions";
/// The only recipe schema this build reads. A newer file is refused, never guessed at.
pub const RECIPE_VERSION: u32 = 1;
/// Largest recipe file the loader will read. Recipes are text, not image payloads.
pub const MAX_RECIPE_BYTES: usize = 4 * 1024 * 1024;
/// Loading and replay both refuse longer step lists, so a malformed file cannot pin the app.
pub const MAX_RECIPE_STEPS: usize = 10_000;
/// Largest width or height a resize step may request.
pub const MAX_RECIPE_DIMENSION: u32 = 16_384;

/// An ordered list of document edits that can be replayed headlessly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// Always [`RECIPE_FORMAT`]; checked on load so unrelated JSON is rejected.
    pub format: String,
    /// Always [`RECIPE_VERSION`]; checked on load.
    pub version: u32,
    /// Edits in replay order.
    #[serde(default)]
    pub steps: Vec<RecipeStep>,
}

/// One deterministic edit in a recipe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum RecipeStep {
    /// Exact pixel dimensions, the same operation as Image > Image Size.
    ResizeImage {
        width: u32,
        height: u32,
        filter: ResampleFilter,
    },
    /// Largest size that fits inside the box, preserving the aspect ratio.
    FitImage {
        max_width: u32,
        max_height: u32,
        filter: ResampleFilter,
    },
    /// Whole-canvas rotation in 90 degree increments; a positive value turns clockwise.
    RotateCanvas { quarter_turns: i32 },
    /// Whole-canvas mirror around the horizontal or vertical axis.
    FlipCanvas { horizontal: bool },
    /// A destructive adjustment on the active raster layer.
    Adjustment { op: AdjustmentOp },
    /// A destructive filter on the active raster layer.
    Filter { op: FilterOp },
}

impl RecipeStep {
    /// An exact image resize, like the Image Size dialog's OK button.
    pub fn resize_image(width: u32, height: u32, filter: ResampleFilter) -> Self {
        Self::ResizeImage {
            width,
            height,
            filter,
        }
    }

    /// A proportional resize that fits inside `max_width` x `max_height`.
    pub fn fit_image(max_width: u32, max_height: u32, filter: ResampleFilter) -> Self {
        Self::FitImage {
            max_width,
            max_height,
            filter,
        }
    }

    /// A whole-canvas rotation in 90 degree increments; a positive value turns clockwise.
    pub fn rotate_canvas(quarter_turns: i32) -> Self {
        Self::RotateCanvas { quarter_turns }
    }

    /// A whole-canvas mirror around the horizontal or vertical axis.
    pub fn flip_canvas(horizontal: bool) -> Self {
        Self::FlipCanvas { horizontal }
    }

    /// A destructive adjustment on the active raster layer.
    pub fn adjustment(op: AdjustmentOp) -> Self {
        Self::Adjustment { op }
    }

    /// A destructive filter on the active raster layer.
    pub fn filter(op: FilterOp) -> Self {
        Self::Filter { op }
    }

    /// Human-readable name for history-style reports and status messages.
    pub fn label(&self) -> String {
        match self {
            Self::ResizeImage { width, height, .. } => {
                format!("Resize image to {width}x{height}")
            }
            Self::FitImage {
                max_width,
                max_height,
                ..
            } => format!("Fit image inside {max_width}x{max_height}"),
            Self::RotateCanvas { quarter_turns } => match quarter_turns.rem_euclid(4) {
                0 => "Rotate canvas 0 degrees".to_string(),
                1 => "Rotate canvas 90 degrees CW".to_string(),
                2 => "Rotate canvas 180 degrees".to_string(),
                _ => "Rotate canvas 90 degrees CCW".to_string(),
            },
            Self::FlipCanvas { horizontal: true } => "Flip canvas horizontally".to_string(),
            Self::FlipCanvas { horizontal: false } => "Flip canvas vertically".to_string(),
            Self::Adjustment { op } => op.label().to_string(),
            Self::Filter { op } => op.label().to_string(),
        }
    }
}

impl Recipe {
    pub fn new() -> Self {
        Self {
            format: RECIPE_FORMAT.to_string(),
            version: RECIPE_VERSION,
            steps: Vec::new(),
        }
    }

    /// Appends one recorded edit.
    pub fn push(&mut self, step: RecipeStep) {
        self.steps.push(step);
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Encodes the recipe as pretty JSON with one trailing newline, so files diff cleanly.
    pub fn to_json(&self) -> Result<String, String> {
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|error| format!("could not encode actions: {error}"))?;
        text.push('\n');
        Ok(text)
    }

    /// Parses and validates a recipe from JSON text.
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() > MAX_RECIPE_BYTES {
            return Err(format!(
                "actions text is larger than the {MAX_RECIPE_BYTES} byte limit"
            ));
        }
        let recipe: Self = serde_json::from_str(text)
            .map_err(|error| format!("could not read actions: {error}"))?;
        recipe.validate()?;
        Ok(recipe)
    }

    /// Reads and validates a recipe file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let display = path.display();
        let metadata = std::fs::metadata(path)
            .map_err(|error| format!("could not open '{display}': {error}"))?;
        if metadata.len() > MAX_RECIPE_BYTES as u64 {
            return Err(format!(
                "'{display}' is larger than the {MAX_RECIPE_BYTES} byte actions limit"
            ));
        }
        let bytes =
            std::fs::read(path).map_err(|error| format!("could not read '{display}': {error}"))?;
        if bytes.len() > MAX_RECIPE_BYTES {
            return Err(format!(
                "'{display}' is larger than the {MAX_RECIPE_BYTES} byte actions limit"
            ));
        }
        let text =
            String::from_utf8(bytes).map_err(|_| format!("'{display}' is not UTF-8 text"))?;
        Self::from_json(&text).map_err(|error| format!("{display}: {error}"))
    }

    /// Writes the recipe through the same crash-safe path as document saves.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = self.to_json()?;
        write_file_atomic(path, text.as_bytes())
            .map_err(|error| format!("failed to write actions file: {error}"))
    }

    /// Rejects files this build cannot replay before any document is touched.
    pub fn validate(&self) -> Result<(), String> {
        if self.format != RECIPE_FORMAT {
            return Err(format!(
                "not an ImageBear actions file: expected \"format\": \"{RECIPE_FORMAT}\""
            ));
        }
        if self.version != RECIPE_VERSION {
            return Err(format!(
                "unsupported actions version {}; this build reads version {RECIPE_VERSION}",
                self.version
            ));
        }
        if self.steps.len() > MAX_RECIPE_STEPS {
            return Err(format!(
                "{} actions exceed the {MAX_RECIPE_STEPS} step limit",
                self.steps.len()
            ));
        }
        for (index, step) in self.steps.iter().enumerate() {
            let position = index + 1;
            let (width, height) = match step {
                RecipeStep::ResizeImage { width, height, .. } => (*width, *height),
                RecipeStep::FitImage {
                    max_width,
                    max_height,
                    ..
                } => (*max_width, *max_height),
                _ => continue,
            };
            if width == 0 || height == 0 {
                return Err(format!(
                    "step {position} ({}): dimensions must be at least 1",
                    step.label()
                ));
            }
            if width > MAX_RECIPE_DIMENSION || height > MAX_RECIPE_DIMENSION {
                return Err(format!(
                    "step {position} ({}): dimensions must be at most {MAX_RECIPE_DIMENSION}",
                    step.label()
                ));
            }
        }
        Ok(())
    }
}

impl Default for Recipe {
    fn default() -> Self {
        Self::new()
    }
}

/// The largest `width` x `height` that fits inside `max_width` x `max_height`, aspect preserved.
///
/// The result rounds to whole pixels and is clamped to at least 1 x 1. A small input is scaled
/// up to fill the box, which is what makes a folder of mixed sizes produce uniform outputs.
pub fn fit_dimensions(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let max_w = max_width.clamp(1, MAX_RECIPE_DIMENSION);
    let max_h = max_height.clamp(1, MAX_RECIPE_DIMENSION);
    if width == 0 || height == 0 {
        return (max_w, max_h);
    }
    let scale = (max_w as f64 / width as f64).min(max_h as f64 / height as f64);
    let target_w = ((width as f64 * scale).round() as u32).clamp(1, MAX_RECIPE_DIMENSION);
    let target_h = ((height as f64 * scale).round() as u32).clamp(1, MAX_RECIPE_DIMENSION);
    (target_w, target_h)
}

/// Replays `recipe` on `doc` in order and returns one label per step that changed the document.
///
/// A resize that already matches the document size is a no-op and is left out of the report.
/// A step that cannot run, such as an adjustment with a non-raster active layer, stops replay
/// with an error naming the step, because a batch must never write half-edited outputs.
pub fn apply_recipe(doc: &mut CanvasDoc, recipe: &Recipe) -> Result<Vec<String>, String> {
    recipe.validate()?;
    let mut applied = Vec::with_capacity(recipe.steps.len());
    for (index, step) in recipe.steps.iter().enumerate() {
        let position = index + 1;
        let changed = match step {
            RecipeStep::ResizeImage {
                width,
                height,
                filter,
            } => doc.resize_image(*width, *height, *filter),
            RecipeStep::FitImage {
                max_width,
                max_height,
                filter,
            } => {
                let (width, height) =
                    fit_dimensions(doc.width, doc.height, *max_width, *max_height);
                (width, height) != (doc.width, doc.height)
                    && doc.resize_image(width, height, *filter)
            }
            RecipeStep::RotateCanvas { quarter_turns } => doc.rotate_canvas(*quarter_turns),
            RecipeStep::FlipCanvas { horizontal } => doc.flip_canvas(*horizontal),
            RecipeStep::Adjustment { op } => {
                let layer_id = doc.active_layer_id;
                if doc
                    .layer(layer_id)
                    .and_then(|layer| layer.as_raster())
                    .is_none()
                {
                    return Err(format!(
                        "step {position} ({}): the active layer is not a raster layer",
                        step.label()
                    ));
                }
                apply_adjustment_commit(doc, layer_id, op)
            }
            RecipeStep::Filter { op } => {
                let layer_id = doc.active_layer_id;
                if doc
                    .layer(layer_id)
                    .and_then(|layer| layer.as_raster())
                    .is_none()
                {
                    return Err(format!(
                        "step {position} ({}): the active layer is not a raster layer",
                        step.label()
                    ));
                }
                apply_filter_commit(doc, layer_id, *op)
            }
        };
        if changed {
            applied.push(step.label());
        }
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::color::ColorRgba8;
    use crate::document::CanvasDoc;

    static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    const ALL_STEPS: [RecipeStep; 6] = [
        RecipeStep::ResizeImage {
            width: 32,
            height: 16,
            filter: ResampleFilter::Lanczos3,
        },
        RecipeStep::FitImage {
            max_width: 64,
            max_height: 64,
            filter: ResampleFilter::Bicubic,
        },
        RecipeStep::RotateCanvas { quarter_turns: 1 },
        RecipeStep::FlipCanvas { horizontal: true },
        RecipeStep::Adjustment {
            op: AdjustmentOp::Invert,
        },
        RecipeStep::Filter {
            op: FilterOp::FindEdges,
        },
    ];

    fn temp_path(label: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "imagebear-actions-{label}-{}-{stamp}-{sequence}.json",
            std::process::id()
        ))
    }

    #[test]
    fn recipe_json_round_trips_every_step() {
        let mut recipe = Recipe::new();
        for step in ALL_STEPS {
            recipe.push(step);
        }
        let text = recipe.to_json().unwrap();
        assert!(text.ends_with("}\n"), "text should end with a newline");
        assert!(text.contains("\"format\": \"imagebear-actions\""), "{text}");
        assert!(text.contains("\"step\": \"resize_image\""), "{text}");
        assert_eq!(Recipe::from_json(&text).unwrap(), recipe);
    }

    #[test]
    fn recipe_files_round_trip_through_disk() {
        let path = temp_path("roundtrip");
        let mut recipe = Recipe::new();
        recipe.push(RecipeStep::fit_image(800, 600, ResampleFilter::Bilinear));
        recipe.push(RecipeStep::adjustment(AdjustmentOp::Posterize {
            levels: 5,
        }));
        recipe.save(&path).expect("save actions");
        let loaded = Recipe::load(&path).expect("load actions");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded, recipe);
    }

    #[test]
    fn recipe_load_rejects_wrong_format_and_version() {
        let wrong_format = r#"{"format":"something-else","version":1,"steps":[]}"#;
        let error = Recipe::from_json(wrong_format).unwrap_err();
        assert!(error.contains("not an ImageBear actions file"), "{error}");

        let wrong_version = r#"{"format":"imagebear-actions","version":2,"steps":[]}"#;
        let error = Recipe::from_json(wrong_version).unwrap_err();
        assert!(error.contains("unsupported actions version 2"), "{error}");

        let unknown_step =
            r#"{"format":"imagebear-actions","version":1,"steps":[{"step":"explode"}]}"#;
        assert!(Recipe::from_json(unknown_step).is_err());

        let no_dimensions = r#"{"format":"imagebear-actions","version":1,"steps":[{"step":"resize_image","width":0,"height":16,"filter":"Lanczos3"}]}"#;
        let error = Recipe::from_json(no_dimensions).unwrap_err();
        assert!(error.contains("dimensions must be at least 1"), "{error}");
    }

    #[test]
    fn fit_dimensions_preserves_aspect_and_fills_the_box() {
        assert_eq!(fit_dimensions(4000, 3000, 1600, 1600), (1600, 1200));
        assert_eq!(fit_dimensions(3000, 4000, 1600, 1000), (750, 1000));
        assert_eq!(fit_dimensions(800, 600, 1600, 1600), (1600, 1200));
        assert_eq!(fit_dimensions(1, 1000, 10, 10), (1, 10));
        assert_eq!(fit_dimensions(0, 0, 10, 20), (10, 20));
    }

    #[test]
    fn apply_recipe_resizes_rotates_and_inverts() {
        let mut doc = CanvasDoc::new_blank("recipe", 8, 4, Some(ColorRgba8::WHITE));
        let mut recipe = Recipe::new();
        recipe.push(RecipeStep::resize_image(4, 2, ResampleFilter::Nearest));
        recipe.push(RecipeStep::adjustment(AdjustmentOp::Invert));
        recipe.push(RecipeStep::rotate_canvas(1));
        recipe.push(RecipeStep::flip_canvas(true));

        let applied = apply_recipe(&mut doc, &recipe).expect("replay recipe");
        assert_eq!(applied.len(), 4, "{applied:?}");
        assert_eq!((doc.width, doc.height), (2, 4));
        let layer = doc.layer(doc.active_layer_id).unwrap().as_raster().unwrap();
        assert_eq!(layer.tiles.get_pixel(0, 0), ColorRgba8::BLACK);

        // Replaying an identical resize is a no-op and is left out of the report.
        let mut resize_only = Recipe::new();
        resize_only.push(RecipeStep::resize_image(2, 4, ResampleFilter::Nearest));
        assert!(apply_recipe(&mut doc, &resize_only).unwrap().is_empty());
    }

    #[test]
    fn apply_recipe_reports_a_step_that_cannot_run() {
        let mut doc = CanvasDoc::new_blank("recipe", 4, 4, Some(ColorRgba8::WHITE));
        doc.add_group_layer("Group".to_string());
        let mut recipe = Recipe::new();
        recipe.push(RecipeStep::adjustment(AdjustmentOp::Invert));
        let error = apply_recipe(&mut doc, &recipe).unwrap_err();
        assert!(error.contains("step 1"), "{error}");
        assert!(error.contains("raster layer"), "{error}");
    }
}
