//! A text layer must Free Transform as its own type box, not as the whole document.

use editor_core::{CanvasDoc, ColorRgba8, FreeTransformQuad, ResampleFilter, TextLayer, TileCoord};

fn typed_doc() -> CanvasDoc {
    let mut doc = CanvasDoc::new_blank("type", 800, 600, Some(ColorRgba8::WHITE));
    let mut t = TextLayer::new("hello world", [120.0, 160.0], ColorRgba8::BLACK, 800, 600);
    t.font_size = 40.0;
    t.box_width = Some(320.0);
    t.box_height = Some(160.0);
    t.rasterize(800, 600);
    doc.add_text_layer("Type", t);
    doc
}

#[test]
fn text_layer_bounds_hug_the_glyphs_not_the_document() {
    let doc = typed_doc();
    let b = doc.layer_bounds(doc.active_layer_id);
    assert!(
        b.w < 320 && b.h < 160,
        "bounds hug the drawn glyphs, inside the 320x160 box: {b:?}"
    );
    assert!(
        b.x >= 120 && b.y >= 160,
        "bounds sit inside the type box that starts at (120,160): {b:?}"
    );
    assert!(
        b.w > 20 && b.h > 10,
        "bounds are the text, not empty: {b:?}"
    );
}

#[test]
fn free_transform_grows_live_text_instead_of_only_moving_it() {
    let mut doc = typed_doc();
    let id = doc.active_layer_id;
    let b = doc.layer_bounds(id);
    let mut quad = FreeTransformQuad::from_rect(b);
    // Drag the right edge outward: twice as wide, same height.
    quad.corners[1][0] += b.w as f32;
    quad.corners[2][0] += b.w as f32;
    assert!(doc.apply_free_transform(id, b, quad, ResampleFilter::Nearest));
    let t = doc
        .layer(id)
        .and_then(|l| l.as_text())
        .expect("type stays editable")
        .clone();
    assert!(
        (t.font_size - 40.0).abs() < 0.01,
        "no vertical scale, so the size holds: {}",
        t.font_size
    );
    assert_eq!(t.box_width, Some(640.0), "area box follows the handle");
    assert_eq!(t.box_height, Some(160.0));
    assert_eq!(t.text, "hello world");
}

#[test]
fn rasterized_text_transforms_as_pixels_at_its_own_size() {
    let mut doc = typed_doc();
    let id = doc.active_layer_id;
    assert!(doc.rasterize_layer(id));
    let b = doc.layer_bounds(id);
    assert!(
        b.w < 400 && b.h < 200,
        "a rasterized type layer must bound its pixels, got {b:?}"
    );
    let mut quad = FreeTransformQuad::from_rect(b);
    quad.corners[1][0] += 40.0;
    quad.corners[2][0] += 40.0;
    assert!(doc.apply_free_transform(id, b, quad, ResampleFilter::Nearest));
    assert!(doc.layer(id).is_some_and(|l| l.as_raster().is_some()));
}

#[test]
fn rasterizing_type_marks_the_canvas_for_repaint() {
    let mut doc = typed_doc();
    let id = doc.active_layer_id;
    doc.dirty.clear();
    assert!(doc.dirty.is_empty(), "start from a clean repaint state");
    assert!(doc.rasterize_layer(id));
    assert!(
        !doc.dirty.is_empty(),
        "a rasterize must repaint the canvas and record a rect for undo"
    );
}

#[test]
fn dragging_the_box_previews_the_pixels_before_commit() {
    let mut doc = typed_doc();
    let id = doc.active_layer_id;
    let base = doc.layer(id).cloned().expect("layer");
    let b = doc.layer_bounds(id);
    let steps = doc.history.entries().len();

    let mut quad = FreeTransformQuad::from_rect(b);
    for c in quad.corners.iter_mut() {
        c[1] += 80.0;
    }
    assert!(doc.preview_free_transform(id, &base, b, quad, ResampleFilter::Nearest));

    let moved = doc.layer_bounds(id);
    assert!(
        moved.y >= b.y + 78,
        "the pixels follow the box while it is still open: {b:?} -> {moved:?}"
    );
    assert_eq!(
        doc.history.entries().len(),
        steps,
        "a preview must not add an undo step"
    );

    // Cancel: putting the base layer back restores the original position exactly.
    doc.restore_layer(id, base);
    assert_eq!(doc.layer_bounds(id), b);
}

#[test]
fn committing_a_previewed_transform_is_one_undo_step() {
    let mut doc = typed_doc();
    let id = doc.active_layer_id;
    let base = doc.layer(id).cloned().expect("layer");
    let b = doc.layer_bounds(id);

    let mut quad = FreeTransformQuad::from_rect(b);
    for c in quad.corners.iter_mut() {
        c[0] += 60.0;
    }
    assert!(doc.preview_free_transform(id, &base, b, quad, ResampleFilter::Nearest));
    assert!(doc.commit_previewed_transform(id, base));
    assert!(
        doc.layer_bounds(id).x >= b.x + 58,
        "the committed layer sits where the box was dropped"
    );

    assert!(doc.undo());
    assert_eq!(
        doc.layer_bounds(id),
        b,
        "one undo reverts the whole transform, not each preview frame"
    );
}

#[test]
fn a_preview_only_repaints_the_ground_the_layer_used() {
    let mut doc = typed_doc();
    let id = doc.active_layer_id;
    let base = doc.layer(id).cloned().expect("layer");
    let b = doc.layer_bounds(id);
    let mut quad = FreeTransformQuad::from_rect(b);
    for c in quad.corners.iter_mut() {
        c[0] += 40.0;
    }

    doc.dirty.clear();
    assert!(doc.preview_free_transform(id, &base, b, quad, ResampleFilter::Nearest));

    // The doc is 800x600: tile row 2 is y 512..600, well clear of the text at y ~160.
    let far = TileCoord::new(0, 2);
    assert!(
        doc.dirty.peek_tile(far, doc.width, doc.height).is_none(),
        "a drag frame must not dirty tiles the layer never touched"
    );
    let under_text = TileCoord::new(0, 0);
    assert!(
        doc.dirty
            .peek_tile(under_text, doc.width, doc.height)
            .is_some(),
        "the tiles the layer covers do repaint"
    );
}
