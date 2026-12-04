//! Shared document fixtures used by both PhotoBear and CutBear.

use std::path::PathBuf;

use editor_core::{load_psd_file, load_rpsd_file, open_svg_file};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../compatibility/fixtures")
}

#[test]
fn opens_the_shared_svg_fixture() {
    let doc = open_svg_file(&fixtures().join("artwork.svg")).expect("open Svg fixture");
    assert_eq!((doc.width, doc.height), (200, 120));
    assert!(doc.layers.iter().any(|layer| layer.as_vector().is_some()));
}

#[test]
fn opens_the_shared_rpsd_fixture() {
    let doc = load_rpsd_file(&fixtures().join("artwork.rpsd")).expect("open RPSD fixture");
    assert_eq!((doc.width, doc.height), (200, 120));
    assert!(doc.layers.iter().any(|layer| layer.as_vector().is_some()));
}

#[test]
fn opens_the_shared_psd_fixture() {
    let doc = load_psd_file(&fixtures().join("artwork.psd")).expect("open PSD fixture");
    assert_eq!((doc.width, doc.height), (200, 120));
    assert!(!doc.layers.is_empty());
}
