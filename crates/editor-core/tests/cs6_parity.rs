//! Integration tests for the CS6-parity additions: canvas rotation/flip,
//! selection modify/grow, layer grouping, new adjustments and new filters.

use editor_core::{
    AdjustmentOp, CanvasDoc, ColorRgba8, FilterOp, MarqueeMode, SelectionOp,
    apply_adjustment_commit, apply_filter_commit,
};

const RED: ColorRgba8 = ColorRgba8::from_rgba(255, 0, 0, 255);
const BLUE: ColorRgba8 = ColorRgba8::from_rgba(0, 0, 255, 255);

fn two_pixel_doc() -> CanvasDoc {
    let px = [255, 0, 0, 255, 0, 0, 255, 255];
    CanvasDoc::from_rgba_image("rot", 2, 1, &px).expect("image")
}

fn pixel(doc: &CanvasDoc, x: i32, y: i32) -> ColorRgba8 {
    doc.layer(doc.active_layer_id)
        .and_then(|l| l.as_raster())
        .expect("raster")
        .tiles
        .get_pixel(x, y)
}

#[test]
fn rotate_canvas_quarter_turns_and_undo() {
    let mut doc = two_pixel_doc();

    assert!(doc.rotate_canvas(1));
    assert_eq!((doc.width, doc.height), (1, 2));
    assert_eq!(pixel(&doc, 0, 0), RED);
    assert_eq!(pixel(&doc, 0, 1), BLUE);

    assert!(doc.undo());
    assert_eq!((doc.width, doc.height), (2, 1));
    assert_eq!(pixel(&doc, 0, 0), RED);
    assert_eq!(pixel(&doc, 1, 0), BLUE);

    assert!(doc.rotate_canvas(3));
    assert_eq!((doc.width, doc.height), (1, 2));
    assert_eq!(pixel(&doc, 0, 0), BLUE);
    assert_eq!(pixel(&doc, 0, 1), RED);

    assert!(doc.undo());
    assert!(doc.rotate_canvas(2));
    assert_eq!((doc.width, doc.height), (2, 1));
    assert_eq!(pixel(&doc, 0, 0), BLUE);
    assert_eq!(pixel(&doc, 1, 0), RED);
}

#[test]
fn flip_canvas_mirrors_and_undoes() {
    let mut doc = two_pixel_doc();
    assert!(doc.flip_canvas(true));
    assert_eq!(pixel(&doc, 0, 0), BLUE);
    assert_eq!(pixel(&doc, 1, 0), RED);
    assert!(doc.undo());
    assert_eq!(pixel(&doc, 0, 0), RED);

    let mut doc = two_pixel_doc();
    assert!(doc.flip_canvas(false));
    assert_eq!(pixel(&doc, 0, 0), RED);
}

#[test]
fn border_and_smooth_selection_keep_geometry_sane() {
    let mut doc = CanvasDoc::new_blank("sel", 40, 40, Some(ColorRgba8::WHITE));
    doc.apply_marquee(
        MarqueeMode::Rectangular,
        editor_core::PixelRect::new(10, 10, 20, 20),
        SelectionOp::Replace,
    );
    let full = doc.selection.bounds();
    assert_eq!(full, editor_core::PixelRect::new(10, 10, 20, 20));

    assert!(doc.border_selection(2));
    // A border band keeps the original outer bounds but is hollow inside.
    assert_eq!(doc.selection.bounds(), full);
    assert_eq!(doc.selection.sample(20, 20), 0);
    assert!(doc.selection.sample(10, 20) > 0);

    assert!(doc.undo());
    assert_eq!(doc.selection.bounds(), full);

    assert!(doc.smooth_selection(2));
    assert!(!doc.selection.is_empty());
    assert!(doc.selection.sample(20, 20) > 0);
}

#[test]
fn grow_and_similar_expand_flat_region() {
    let mut doc = CanvasDoc::new_blank("grow", 32, 32, Some(ColorRgba8::WHITE));
    doc.apply_marquee(
        MarqueeMode::Rectangular,
        editor_core::PixelRect::new(10, 10, 4, 1),
        SelectionOp::Replace,
    );
    let before = doc.selection.bounds();
    assert!(doc.grow_selection(16));
    let grown = doc.selection.bounds();
    assert!(grown.w > before.w && grown.h > before.h);
    assert!(doc.selection.sample(9, 10) > 0);

    // Similar spreads across the whole flat canvas. Only a small white
    // square near the corner was selected, so the rest is fair game.
    assert!(doc.similar_selection(16));
    assert!(doc.selection.bounds().w >= 32);
}

#[test]
fn layer_group_and_ungroup_round_trip() {
    let mut doc = CanvasDoc::new_blank("group", 8, 8, Some(ColorRgba8::WHITE));
    let base = doc.active_layer_id;
    let group = doc.group_active_layer("Group 1").expect("group");
    assert!(doc.layer(group).expect("layer").is_group());
    let children = doc
        .layer(group)
        .and_then(|l| l.as_group())
        .expect("group")
        .children
        .len();
    assert_eq!(children, 1);
    assert_eq!(
        doc.layer(group).unwrap().as_group().unwrap().children[0].id,
        base
    );

    assert!(doc.ungroup_layer(group));
    assert!(doc.layer(base).is_some());
    assert!(doc.layer(group).is_none());

    assert!(doc.undo());
    assert!(doc.layer(group).is_some());
}

#[test]
fn arrange_moves_layer_to_front_and_back() {
    let mut doc = CanvasDoc::new_blank("arrange", 8, 8, Some(ColorRgba8::WHITE));
    let bottom = doc.active_layer_id;
    let top = doc.add_raster_layer("Top");
    assert_ne!(bottom, top);
    assert_eq!(doc.layers.last().unwrap().id, top);
    assert!(doc.send_layer_to_back(top));
    assert_eq!(doc.layers.first().unwrap().id, top);
    assert!(doc.bring_layer_to_front(top));
    assert_eq!(doc.layers.last().unwrap().id, top);
}

#[test]
fn new_adjustments_produce_expected_pixels() {
    let mut doc =
        CanvasDoc::new_blank("adj", 8, 8, Some(ColorRgba8::from_rgba(128, 128, 128, 255)));
    let lid = doc.active_layer_id;

    assert!(apply_adjustment_commit(
        &mut doc,
        lid,
        &AdjustmentOp::PhotoFilter {
            color: [255, 0, 0],
            density: 1.0,
            preserve_luminosity: false,
        }
    ));
    let px = pixel(&doc, 3, 3);
    assert_eq!((px.r, px.g, px.b), (255, 0, 0));

    assert!(doc.undo());
    assert!(apply_adjustment_commit(
        &mut doc,
        lid,
        &AdjustmentOp::GradientMap {
            shadow: [0, 0, 0],
            mid: [128, 128, 128],
            highlight: [255, 255, 255],
            mid_pos: 0.5,
        }
    ));
    let px = pixel(&doc, 3, 3);
    assert!(px.r.abs_diff(128) <= 2 && px.g.abs_diff(128) <= 2 && px.b.abs_diff(128) <= 2);

    // Shadows/Highlights is a tonal operation: a dark pixel must lift.
    let mut dark = CanvasDoc::new_blank("dark", 8, 8, Some(ColorRgba8::from_rgba(60, 60, 60, 255)));
    let did = dark.active_layer_id;
    assert!(apply_adjustment_commit(
        &mut dark,
        did,
        &AdjustmentOp::ShadowsHighlights {
            shadows: 0.5,
            highlights: -0.5,
            tonal_width: 1.0,
        }
    ));
    assert!(pixel(&dark, 3, 3).r > 60);

    assert!(doc.undo());
    assert!(apply_adjustment_commit(
        &mut doc,
        lid,
        &AdjustmentOp::ChannelMixer {
            rr: 0.0,
            rg: 1.0,
            rb: 0.0,
            gr: 0.0,
            gg: 1.0,
            gb: 0.0,
            br: 0.0,
            bg: 0.0,
            bb: 1.0,
            monochrome: true,
        }
    ));
    let px = pixel(&doc, 3, 3);
    assert_eq!(px.r, px.g);
    assert_eq!(px.g, px.b);
}

#[test]
fn new_filters_run_and_stay_deterministic() {
    let mut doc = CanvasDoc::new_blank("filt", 16, 16, Some(ColorRgba8::WHITE));
    let lid = doc.active_layer_id;

    assert!(apply_filter_commit(&mut doc, lid, FilterOp::FindEdges));
    let px = pixel(&doc, 8, 8);
    assert!(px.r > 250);

    assert!(doc.undo());
    assert!(apply_filter_commit(
        &mut doc,
        lid,
        FilterOp::Solarize { threshold: 0 }
    ));
    assert_eq!(pixel(&doc, 8, 8), ColorRgba8::BLACK);

    assert!(doc.undo());
    assert!(apply_filter_commit(
        &mut doc,
        lid,
        FilterOp::Clouds { seed: 7 }
    ));
    let a = pixel(&doc, 4, 4);
    let b = pixel(&doc, 12, 12);
    assert_ne!(a, b);
    assert!(apply_filter_commit(
        &mut doc,
        lid,
        FilterOp::DifferenceClouds { seed: 7 }
    ));
    assert!(pixel(&doc, 0, 0).r != a.r);

    assert!(doc.undo());
    assert!(apply_filter_commit(
        &mut doc,
        lid,
        FilterOp::Pinch { amount: 0.5 }
    ));
    assert!(apply_filter_commit(
        &mut doc,
        lid,
        FilterOp::Twirl { angle_deg: 45.0 }
    ));
    assert!(apply_filter_commit(
        &mut doc,
        lid,
        FilterOp::Spherize { amount: 0.5 }
    ));
    assert!(apply_filter_commit(
        &mut doc,
        lid,
        FilterOp::Sharpen { amount: 1.0 }
    ));
    assert!(apply_filter_commit(&mut doc, lid, FilterOp::SharpenEdges));
    assert!(apply_filter_commit(
        &mut doc,
        lid,
        FilterOp::ReduceNoise { strength: 0.5 }
    ));
}

#[test]
fn dropped_image_places_as_scaled_centred_layer_and_undoes() {
    use editor_core::{place_image_layer_from_file, save_png_file};

    let src_pixels = [255u8, 0, 0, 255].repeat(200 * 100);
    let src = CanvasDoc::from_rgba_image("src", 200, 100, &src_pixels).expect("source image");
    let path = std::env::temp_dir().join("imagebear_place_drop_test.png");
    save_png_file(&src, &path).expect("write png");

    let mut doc = CanvasDoc::new_blank("target", 100, 100, Some(ColorRgba8::WHITE));
    let layers_before = doc.layers.len();

    let id = place_image_layer_from_file(&mut doc, &path).expect("place image");
    let layer = doc.layer(id).expect("placed layer");
    assert_eq!(layer.name, "imagebear_place_drop_test");
    let raster = layer.as_raster().expect("raster layer");
    // 200x100 is scaled down to 100x50 and centred vertically in a 100x100 canvas.
    assert_eq!(raster.tiles.get_pixel(50, 50), RED);
    assert_eq!(raster.tiles.get_pixel(50, 10).a, 0);
    assert_eq!(raster.tiles.get_pixel(50, 90).a, 0);
    assert_eq!(doc.layers.len(), layers_before + 1);

    assert!(doc.undo());
    assert_eq!(doc.layers.len(), layers_before);

    let _ = std::fs::remove_file(&path);
}
