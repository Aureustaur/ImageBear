//! Native `.rpsd` lossless ZIP archive preserving non-destructive Raster, Vector/SVG,
//! Text, Group, Mask, and Guide data via `zip` (pure-Rust `deflate-flate2`) + `serde_json`.

use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::sync::Arc;

use super::write_file_atomic;

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::adjustments::AdjustmentOp;
use crate::animation::{AnimationFrame, AnimationLoop};
use crate::blend::BlendMode;
use crate::color::ColorRgba8;
use crate::document::{CanvasDoc, GuideAxis};
use crate::filters::FilterOp;
use crate::icc::IccProfile;
use crate::layer::{GroupLayer, Layer, LayerId, LayerKind, RasterLayer, SmartObjectLayer};
use crate::styles::LayerStyles;
use crate::text::{TextAlign, TextLayer, TextWarp};
use crate::tile::{MaskTile, MaskTileGrid, PixelRect, Tile, TileCoord, TileGrid};
use crate::transform::FreeTransformQuad;
use crate::vector::{
    Affine2D, AnchorPoint, StrokeCap, StrokeJoin, VectorContent, VectorFill, VectorLayer,
    VectorPath, VectorStroke, VectorSubpath,
};

#[derive(Serialize, Deserialize)]
struct RpsdManifest {
    version: u32,
    name: String,
    width: u32,
    height: u32,
    #[serde(default)]
    depth: crate::color::BitDepth,
    dpi: f32,
    linear_blending: bool,
    foreground: [u8; 4],
    background: [u8; 4],
    guides: Vec<RpsdGuide>,
    layers: Vec<RpsdLayer>,
    #[serde(default)]
    timeline_frames: Vec<AnimationFrame>,
    #[serde(default)]
    timeline_loop: AnimationLoop,
}

#[derive(Serialize, Deserialize)]
struct RpsdGuide {
    axis: String,
    position: f32,
}

fn default_one() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize)]
struct RpsdLayer {
    id: u64,
    name: String,
    visible: bool,
    opacity: f32,
    #[serde(default = "default_one")]
    fill_opacity: f32,
    blend_mode: usize,
    lock_alpha: bool,
    #[serde(default)]
    clipping_mask: bool,
    mask: Option<RpsdMask>,
    mask_enabled: bool,
    #[serde(default)]
    styles: LayerStyles,
    kind: RpsdLayerKind,
}

#[derive(Serialize, Deserialize)]
struct RpsdMask {
    default_value: u8,
    tiles: Vec<[i32; 2]>,
}

#[derive(Serialize, Deserialize)]
enum RpsdLayerKind {
    Raster {
        offset_x: i32,
        offset_y: i32,
        tiles: Vec<[i32; 2]>,
    },
    Vector {
        transform: [f32; 6],
        content: RpsdVectorContent,
    },
    Text {
        text: String,
        font_family: String,
        font_size: f32,
        line_height: f32,
        tracking: f32,
        bold: bool,
        italic: bool,
        align: u8,
        color: [u8; 4],
        pos: [f32; 2],
        box_width: Option<f32>,
        warp_bend: Option<f32>,
    },
    Group {
        expanded: bool,
        pass_through: bool,
        children: Vec<RpsdLayer>,
    },
    Adjustment {
        op: AdjustmentOp,
    },
    Filter {
        op: FilterOp,
    },
    SmartObject {
        offset_x: i32,
        offset_y: i32,
        source_bounds: [i32; 4],
        quad: [[f32; 2]; 4],
        tiles: Vec<[i32; 2]>,
    },
}

#[derive(Serialize, Deserialize)]
enum RpsdVectorContent {
    Path {
        subpaths: Vec<RpsdSubpath>,
        fill: RpsdFill,
        stroke: Option<RpsdStroke>,
    },
    Svg {
        raw_svg: String,
        intrinsic_size: [f32; 2],
    },
}

#[derive(Serialize, Deserialize)]
struct RpsdSubpath {
    points: Vec<[f32; 6]>,
    closed: bool,
}

#[derive(Serialize, Deserialize)]
enum RpsdFill {
    None,
    Solid([u8; 4]),
    LinearGradient {
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<(f32, [u8; 4])>,
    },
    RadialGradient {
        center: [f32; 2],
        radius: f32,
        stops: Vec<(f32, [u8; 4])>,
    },
}

#[derive(Serialize, Deserialize)]
struct RpsdStroke {
    color: [u8; 4],
    width: f32,
    cap: u8,
    join: u8,
    dash: Vec<f32>,
}

fn wide_tile_bytes(samples: &[u16]) -> Vec<u8> {
    samples.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn serialize_layers(
    layers: &[Layer],
    tile_blobs: &mut Vec<(String, Vec<u8>)>,
    wide: bool,
) -> Vec<RpsdLayer> {
    let mut out = Vec::with_capacity(layers.len());
    for l in layers {
        let blend_mode = BlendMode::ALL
            .iter()
            .position(|&m| m == l.blend_mode)
            .unwrap_or(0);

        let mask = l.mask.as_ref().map(|m| {
            let mut coords = Vec::with_capacity(m.tiles.len());
            for (&c, tile) in &m.tiles {
                coords.push([c.tx, c.ty]);
                tile_blobs.push((
                    format!("masks/l{}_{}_{}.raw", l.id.0, c.tx, c.ty),
                    tile.data.to_vec(),
                ));
            }
            RpsdMask {
                default_value: m.default_value,
                tiles: coords,
            }
        });

        let kind = match &l.kind {
            LayerKind::Raster(r) => {
                let mut coords = Vec::with_capacity(r.tiles.len());
                for (&c, tile) in &r.tiles.tiles {
                    coords.push([c.tx, c.ty]);
                    tile_blobs.push((
                        format!("tiles/l{}_{}_{}.raw", l.id.0, c.tx, c.ty),
                        tile.to_rgba8_bytes(),
                    ));
                    if wide {
                        tile_blobs.push((
                            format!("wide/tiles/l{}_{}_{}.raw", l.id.0, c.tx, c.ty),
                            wide_tile_bytes(&tile.to_rgba16_vec()),
                        ));
                    }
                }
                RpsdLayerKind::Raster {
                    offset_x: r.offset_x,
                    offset_y: r.offset_y,
                    tiles: coords,
                }
            }
            LayerKind::Vector(v) => RpsdLayerKind::Vector {
                transform: [
                    v.transform.sx,
                    v.transform.ky,
                    v.transform.kx,
                    v.transform.sy,
                    v.transform.tx,
                    v.transform.ty,
                ],
                content: match &v.content {
                    VectorContent::Path { path, fill, stroke } => RpsdVectorContent::Path {
                        subpaths: path
                            .subpaths
                            .iter()
                            .map(|sp| RpsdSubpath {
                                points: sp
                                    .points
                                    .iter()
                                    .map(|p| {
                                        [
                                            p.pos[0],
                                            p.pos[1],
                                            p.handle_in[0],
                                            p.handle_in[1],
                                            p.handle_out[0],
                                            p.handle_out[1],
                                        ]
                                    })
                                    .collect(),
                                closed: sp.closed,
                            })
                            .collect(),
                        fill: match fill {
                            VectorFill::None => RpsdFill::None,
                            VectorFill::Solid(c) => RpsdFill::Solid(c.to_array()),
                            VectorFill::LinearGradient { start, end, stops } => {
                                RpsdFill::LinearGradient {
                                    start: *start,
                                    end: *end,
                                    stops: stops.iter().map(|&(p, c)| (p, c.to_array())).collect(),
                                }
                            }
                            VectorFill::RadialGradient {
                                center,
                                radius,
                                stops,
                            } => RpsdFill::RadialGradient {
                                center: *center,
                                radius: *radius,
                                stops: stops.iter().map(|&(p, c)| (p, c.to_array())).collect(),
                            },
                        },
                        stroke: stroke.as_ref().map(|s| RpsdStroke {
                            color: s.color.to_array(),
                            width: s.width,
                            cap: match s.cap {
                                StrokeCap::Butt => 0,
                                StrokeCap::Round => 1,
                                StrokeCap::Square => 2,
                            },
                            join: match s.join {
                                StrokeJoin::Miter => 0,
                                StrokeJoin::Round => 1,
                                StrokeJoin::Bevel => 2,
                            },
                            dash: s.dash.clone(),
                        }),
                    },
                    VectorContent::Svg {
                        raw_svg,
                        intrinsic_size,
                    } => RpsdVectorContent::Svg {
                        raw_svg: raw_svg.clone(),
                        intrinsic_size: *intrinsic_size,
                    },
                },
            },
            LayerKind::Text(t) => RpsdLayerKind::Text {
                text: t.text.clone(),
                font_family: t.font_family.clone(),
                font_size: t.font_size,
                line_height: t.line_height,
                tracking: t.tracking,
                bold: t.bold,
                italic: t.italic,
                align: match t.align {
                    TextAlign::Left => 0,
                    TextAlign::Center => 1,
                    TextAlign::Right => 2,
                },
                color: t.color.to_array(),
                pos: t.pos,
                box_width: t.box_width,
                warp_bend: match t.warp {
                    TextWarp::None => None,
                    TextWarp::Arc { bend } => Some(bend),
                },
            },
            LayerKind::Group(g) => RpsdLayerKind::Group {
                expanded: g.expanded,
                pass_through: g.pass_through,
                children: serialize_layers(&g.children, tile_blobs, wide),
            },
            LayerKind::Adjustment(op) => RpsdLayerKind::Adjustment { op: op.clone() },
            LayerKind::Filter(op) => RpsdLayerKind::Filter { op: *op },
            LayerKind::SmartObject(s) => {
                let mut coords = Vec::with_capacity(s.source.tiles.len());
                for (&c, tile) in &s.source.tiles.tiles {
                    coords.push([c.tx, c.ty]);
                    tile_blobs.push((
                        format!("smart/l{}_{}_{}.raw", l.id.0, c.tx, c.ty),
                        tile.to_rgba8_bytes(),
                    ));
                    if wide {
                        tile_blobs.push((
                            format!("wide/smart/l{}_{}_{}.raw", l.id.0, c.tx, c.ty),
                            wide_tile_bytes(&tile.to_rgba16_vec()),
                        ));
                    }
                }
                RpsdLayerKind::SmartObject {
                    offset_x: s.source.offset_x,
                    offset_y: s.source.offset_y,
                    source_bounds: [
                        s.source_bounds.x,
                        s.source_bounds.y,
                        s.source_bounds.w as i32,
                        s.source_bounds.h as i32,
                    ],
                    quad: s.quad.corners,
                    tiles: coords,
                }
            }
        };

        out.push(RpsdLayer {
            id: l.id.0,
            name: l.name.clone(),
            visible: l.visible,
            opacity: l.opacity,
            fill_opacity: l.fill_opacity,
            blend_mode,
            lock_alpha: l.lock_alpha,
            clipping_mask: l.clipping_mask,
            mask,
            mask_enabled: l.mask_enabled,
            styles: l.styles,
            kind,
        });
    }
    out
}

fn read_wide_tile(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    path: &str,
) -> Result<Option<Box<[u16; crate::tile::TILE_PIXELS * 4]>>, String> {
    let mut file = match archive.by_name(path) {
        Ok(file) => file,
        Err(_) => return Ok(None),
    };
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)
        .map_err(|e| format!("wide tile read error: {e}"))?;
    let samples: Vec<u16> = buf
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_be_bytes(*b))
        .collect();
    let data = samples
        .into_boxed_slice()
        .try_into()
        .map_err(|_| format!("corrupt wide tile length in {path}"))?;
    Ok(Some(data))
}

fn deserialize_layers(
    r_layers: Vec<RpsdLayer>,
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    doc_w: u32,
    doc_h: u32,
    depth: crate::color::BitDepth,
    max_id: &mut u64,
) -> Result<Vec<Layer>, String> {
    let mut out = Vec::with_capacity(r_layers.len());
    for rl in r_layers {
        let next_id = rl
            .id
            .checked_add(1)
            .ok_or_else(|| format!("layer id {} is out of range", rl.id))?;
        *max_id = (*max_id).max(next_id);
        let id = LayerId(rl.id);
        let blend_mode = BlendMode::ALL
            .get(rl.blend_mode)
            .copied()
            .unwrap_or(BlendMode::Normal);

        let mask = match rl.mask {
            Some(rm) => {
                let mut grid = MaskTileGrid::new(rm.default_value);
                for [tx, ty] in rm.tiles {
                    let path = format!("masks/l{}_{}_{}.raw", rl.id, tx, ty);
                    let mut f = archive
                        .by_name(&path)
                        .map_err(|e| format!("missing mask entry {path}: {e}"))?;
                    let mut buf = Vec::new();
                    f.read_to_end(&mut buf)
                        .map_err(|e| format!("mask read error: {e}"))?;
                    let data: Box<[u8; crate::tile::TILE_PIXELS]> = buf
                        .into_boxed_slice()
                        .try_into()
                        .map_err(|_| "corrupt mask tile length".to_string())?;
                    grid.set_tile(TileCoord::new(tx, ty), Some(Arc::new(MaskTile { data })));
                }
                Some(grid)
            }
            None => None,
        };

        let kind = match rl.kind {
            RpsdLayerKind::Raster {
                offset_x,
                offset_y,
                tiles,
            } => {
                let mut grid = TileGrid::new_with_depth(depth);
                for [tx, ty] in tiles {
                    if depth == crate::color::BitDepth::Sixteen {
                        let wide_path = format!("wide/tiles/l{}_{}_{}.raw", rl.id, tx, ty);
                        let data = read_wide_tile(archive, &wide_path)?
                            .ok_or_else(|| format!("missing 16-bit tile entry {wide_path}"))?;
                        grid.set_tile(
                            TileCoord::new(tx, ty),
                            Some(Arc::new(Tile::from_rgba16(data))),
                        );
                        continue;
                    }
                    let path = format!("tiles/l{}_{}_{}.raw", rl.id, tx, ty);
                    let mut f = archive
                        .by_name(&path)
                        .map_err(|e| format!("missing tile entry {path}: {e}"))?;
                    let mut buf = Vec::new();
                    f.read_to_end(&mut buf)
                        .map_err(|e| format!("tile read error: {e}"))?;
                    let data: Box<[u8; crate::tile::TILE_PIXELS * 4]> = buf
                        .into_boxed_slice()
                        .try_into()
                        .map_err(|_| "corrupt tile byte length".to_string())?;
                    grid.set_tile(
                        TileCoord::new(tx, ty),
                        Some(Arc::new(Tile::from_rgba8_bytes(data))),
                    );
                }
                LayerKind::Raster(RasterLayer {
                    tiles: grid,
                    offset_x,
                    offset_y,
                })
            }
            RpsdLayerKind::Vector { transform, content } => {
                let tf = Affine2D {
                    sx: transform[0],
                    ky: transform[1],
                    kx: transform[2],
                    sy: transform[3],
                    tx: transform[4],
                    ty: transform[5],
                };
                let vc = match content {
                    RpsdVectorContent::Path {
                        subpaths,
                        fill,
                        stroke,
                    } => VectorContent::Path {
                        path: VectorPath {
                            subpaths: subpaths
                                .into_iter()
                                .map(|sp| VectorSubpath {
                                    points: sp
                                        .points
                                        .into_iter()
                                        .map(|a| {
                                            AnchorPoint::smooth(
                                                [a[0], a[1]],
                                                [a[2], a[3]],
                                                [a[4], a[5]],
                                            )
                                        })
                                        .collect(),
                                    closed: sp.closed,
                                })
                                .collect(),
                        },
                        fill: match fill {
                            RpsdFill::None => VectorFill::None,
                            RpsdFill::Solid(c) => VectorFill::Solid(ColorRgba8::from_array(c)),
                            RpsdFill::LinearGradient { start, end, stops } => {
                                VectorFill::LinearGradient {
                                    start,
                                    end,
                                    stops: stops
                                        .into_iter()
                                        .map(|(p, c)| (p, ColorRgba8::from_array(c)))
                                        .collect(),
                                }
                            }
                            RpsdFill::RadialGradient {
                                center,
                                radius,
                                stops,
                            } => VectorFill::RadialGradient {
                                center,
                                radius,
                                stops: stops
                                    .into_iter()
                                    .map(|(p, c)| (p, ColorRgba8::from_array(c)))
                                    .collect(),
                            },
                        },
                        stroke: stroke.map(|s| VectorStroke {
                            color: ColorRgba8::from_array(s.color),
                            width: s.width,
                            cap: match s.cap {
                                0 => StrokeCap::Butt,
                                1 => StrokeCap::Round,
                                _ => StrokeCap::Square,
                            },
                            join: match s.join {
                                0 => StrokeJoin::Miter,
                                1 => StrokeJoin::Round,
                                _ => StrokeJoin::Bevel,
                            },
                            dash: s.dash,
                        }),
                    },
                    RpsdVectorContent::Svg {
                        raw_svg,
                        intrinsic_size,
                    } => VectorContent::Svg {
                        raw_svg,
                        intrinsic_size,
                    },
                };
                LayerKind::Vector(VectorLayer::new(vc, tf, doc_w, doc_h))
            }
            RpsdLayerKind::Text {
                text,
                font_family,
                font_size,
                line_height,
                tracking,
                bold,
                italic,
                align,
                color,
                pos,
                box_width,
                warp_bend,
            } => {
                let mut tl = TextLayer {
                    text,
                    font_family,
                    font_size,
                    line_height,
                    tracking,
                    bold,
                    italic,
                    align: match align {
                        1 => TextAlign::Center,
                        2 => TextAlign::Right,
                        _ => TextAlign::Left,
                    },
                    color: ColorRgba8::from_array(color),
                    pos,
                    box_width,
                    box_height: None,
                    warp: match warp_bend {
                        Some(bend) => TextWarp::Arc { bend },
                        None => TextWarp::None,
                    },
                    rotation: 0.0,
                    bounds: [pos[0], pos[1], 0.0, 0.0],
                    cached_tiles: TileGrid::new(),
                };
                tl.rasterize(doc_w, doc_h);
                LayerKind::Text(tl)
            }
            RpsdLayerKind::Group {
                expanded,
                pass_through,
                children,
            } => LayerKind::Group(GroupLayer {
                children: deserialize_layers(children, archive, doc_w, doc_h, depth, max_id)?,
                expanded,
                pass_through,
            }),
            RpsdLayerKind::Adjustment { op } => LayerKind::Adjustment(op),
            RpsdLayerKind::Filter { op } => LayerKind::Filter(op),
            RpsdLayerKind::SmartObject {
                offset_x,
                offset_y,
                source_bounds,
                quad,
                tiles,
            } => {
                let mut grid = TileGrid::new_with_depth(depth);
                for [tx, ty] in tiles {
                    let wide_path = format!("wide/smart/l{}_{}_{}.raw", rl.id, tx, ty);
                    if depth == crate::color::BitDepth::Sixteen
                        && let Some(data) = read_wide_tile(archive, &wide_path)?
                    {
                        grid.set_tile(
                            TileCoord::new(tx, ty),
                            Some(Arc::new(Tile::from_rgba16(data))),
                        );
                        continue;
                    }
                    let path = format!("smart/l{}_{}_{}.raw", rl.id, tx, ty);
                    let mut f = archive
                        .by_name(&path)
                        .map_err(|e| format!("missing smart object entry {path}: {e}"))?;
                    let mut buf = Vec::new();
                    f.read_to_end(&mut buf)
                        .map_err(|e| format!("smart object read error: {e}"))?;
                    let data: Box<[u8; crate::tile::TILE_PIXELS * 4]> = buf
                        .into_boxed_slice()
                        .try_into()
                        .map_err(|_| "corrupt smart object tile length".to_string())?;
                    grid.set_tile(
                        TileCoord::new(tx, ty),
                        Some(Arc::new(Tile::from_rgba8_bytes(data))),
                    );
                }
                let mut smart = SmartObjectLayer {
                    source: RasterLayer {
                        tiles: grid,
                        offset_x,
                        offset_y,
                    },
                    source_bounds: PixelRect::new(
                        source_bounds[0],
                        source_bounds[1],
                        source_bounds[2].max(1) as u32,
                        source_bounds[3].max(1) as u32,
                    ),
                    quad: FreeTransformQuad { corners: quad },
                    cached_tiles: TileGrid::new(),
                };
                smart.rerender();
                LayerKind::SmartObject(smart)
            }
        };

        out.push(Layer {
            id,
            name: rl.name,
            visible: rl.visible,
            opacity: rl.opacity,
            fill_opacity: rl.fill_opacity.clamp(0.0, 1.0),
            blend_mode,
            lock_alpha: rl.lock_alpha,
            clipping_mask: rl.clipping_mask,
            mask,
            mask_enabled: rl.mask_enabled,
            styles: rl.styles,
            kind,
        });
    }
    Ok(out)
}

/// Serializes `doc` to a lossless `.rpsd` ZIP archive byte buffer.
pub fn write_rpsd_bytes(doc: &CanvasDoc) -> Result<Vec<u8>, String> {
    let mut tile_blobs = Vec::new();
    let layers = serialize_layers(
        &doc.layers,
        &mut tile_blobs,
        doc.bit_depth == crate::color::BitDepth::Sixteen,
    );

    let manifest = RpsdManifest {
        version: 3,
        name: doc.name.clone(),
        width: doc.width,
        height: doc.height,
        depth: doc.bit_depth,
        dpi: doc.dpi,
        linear_blending: doc.linear_blending,
        foreground: doc.foreground.to_array(),
        background: doc.background.to_array(),
        guides: doc
            .guides
            .iter()
            .map(|g| RpsdGuide {
                axis: match g.axis {
                    GuideAxis::Horizontal => "H".to_string(),
                    GuideAxis::Vertical => "V".to_string(),
                },
                position: g.position,
            })
            .collect(),
        layers,
        timeline_frames: doc.timeline.frames.clone(),
        timeline_loop: doc.timeline.loop_mode,
    };

    let manifest_json =
        serde_json::to_vec_pretty(&manifest).map_err(|e| format!("manifest encode error: {e}"))?;

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("manifest.json", opts)
            .map_err(|e| format!("zip write error: {e}"))?;
        zip.write_all(&manifest_json)
            .map_err(|e| format!("zip write error: {e}"))?;

        if let Some(profile) = doc.icc_profile() {
            zip.start_file("icc/profile.icc", opts)
                .map_err(|e| format!("zip write error: {e}"))?;
            zip.write_all(profile.raw())
                .map_err(|e| format!("zip write error: {e}"))?;
        }

        for (path, bytes) in tile_blobs {
            zip.start_file(path, opts)
                .map_err(|e| format!("zip write error: {e}"))?;
            zip.write_all(&bytes)
                .map_err(|e| format!("zip write error: {e}"))?;
        }

        zip.finish().map_err(|e| format!("zip finish error: {e}"))?;
    }
    Ok(buf.into_inner())
}

/// Reads a native `.rpsd` ZIP archive back into a lossless `CanvasDoc`.
pub fn read_rpsd_bytes(bytes: &[u8]) -> Result<CanvasDoc, String> {
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("invalid RPSD archive: {e}"))?;

    let manifest: RpsdManifest = {
        let mut mf = archive
            .by_name("manifest.json")
            .map_err(|e| format!("missing manifest.json: {e}"))?;
        let mut json_buf = Vec::new();
        mf.read_to_end(&mut json_buf)
            .map_err(|e| format!("manifest read error: {e}"))?;
        serde_json::from_slice(&json_buf).map_err(|e| format!("manifest parse error: {e}"))?
    };

    if manifest.version > 3 {
        return Err(format!(
            "unsupported RPSD version {} (this build reads up to version 3)",
            manifest.version
        ));
    }

    let icc_profile = match archive.by_name("icc/profile.icc") {
        Ok(mut file) => {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .ok()
                .and_then(|_| IccProfile::from_bytes(&bytes).ok())
        }
        Err(_) => None,
    };

    let mut max_id = 1_u64;
    let layers = deserialize_layers(
        manifest.layers,
        &mut archive,
        manifest.width,
        manifest.height,
        manifest.depth,
        &mut max_id,
    )?;

    let mut doc = CanvasDoc::from_parsed_parts(
        manifest.name,
        manifest.width,
        manifest.height,
        manifest.dpi,
        manifest.linear_blending,
        layers,
        max_id,
    );
    doc.foreground = ColorRgba8::from_array(manifest.foreground);
    doc.background = ColorRgba8::from_array(manifest.background);
    doc.set_icc_profile(icc_profile);
    doc.set_bit_depth(manifest.depth);
    for g in manifest.guides {
        let axis = if g.axis == "H" {
            GuideAxis::Horizontal
        } else {
            GuideAxis::Vertical
        };
        doc.add_guide(axis, g.position);
    }
    if !manifest.timeline_frames.is_empty() {
        doc.timeline.frames = manifest.timeline_frames;
        doc.timeline.loop_mode = manifest.timeline_loop;
        doc.timeline.reset_next_id_from_frames();
        doc.select_animation_frame(0);
    }
    Ok(doc)
}

pub fn save_rpsd_file(doc: &CanvasDoc, path: &Path) -> Result<(), String> {
    let bytes = write_rpsd_bytes(doc)?;
    write_file_atomic(path, &bytes).map_err(|e| format!("failed to save RPSD: {e}"))
}

pub fn load_rpsd_file(path: &Path) -> Result<CanvasDoc, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("failed to read RPSD: {e}"))?;
    read_rpsd_bytes(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpsd_preserves_raster_vector_text_groups_masks_and_guides() {
        let mut doc = CanvasDoc::new_blank("Project", 160, 120, Some(ColorRgba8::WHITE));
        doc.add_guide(GuideAxis::Horizontal, 42.5);
        let gid = doc.add_group_layer("Folder");
        let vid = doc.add_vector_layer(
            "Circle",
            VectorContent::Path {
                path: VectorPath::ellipse(60.0, 60.0, 25.0, 25.0),
                fill: VectorFill::Solid(ColorRgba8::from_rgba(0, 180, 255, 255)),
                stroke: None,
            },
            Affine2D::IDENTITY,
        );
        doc.add_text_layer(
            "Label",
            TextLayer::new("PhotoBear", [10.0, 20.0], ColorRgba8::BLACK, 160, 120),
        );
        doc.add_layer_mask(vid, false);
        let mask = doc.layer_mut(vid).unwrap().mask.as_mut().unwrap();
        for y in 40..70 {
            for x in 40..70 {
                mask.set_pixel(x, y, 0);
            }
        }

        let bytes = write_rpsd_bytes(&doc).unwrap();
        let loaded = read_rpsd_bytes(&bytes).unwrap();

        assert_eq!(loaded.name, "Project");
        assert_eq!(loaded.width, 160);
        assert_eq!(loaded.height, 120);
        assert_eq!(loaded.guides.len(), 1);
        assert!((loaded.guides[0].position - 42.5).abs() < 1e-4);

        let folder = loaded.layer(gid).unwrap().as_group().unwrap();
        assert_eq!(folder.children.len(), 2);
        assert!(folder.children[0].is_vector());
        assert!(folder.children[1].is_text());
        assert!(folder.children[0].mask.is_some());
    }

    #[test]
    fn rpsd_preserves_embedded_icc_profile() {
        let profile_bytes = crate::icc::tests::synthetic_profile("RPSD ICC");
        let profile = IccProfile::from_bytes(&profile_bytes).unwrap();
        let mut doc = CanvasDoc::new_blank("Colored", 8, 8, Some(ColorRgba8::WHITE));
        doc.set_icc_profile(Some(profile));
        let bytes = write_rpsd_bytes(&doc).unwrap();
        let loaded = read_rpsd_bytes(&bytes).unwrap();
        let loaded_profile = loaded.icc_profile().expect("ICC profile survives RPSD");
        assert_eq!(loaded_profile.raw(), profile_bytes.as_slice());
        assert_eq!(loaded_profile.description(), "RPSD ICC");
    }

    #[test]
    fn rpsd_preserves_sixteen_bit_tiles() {
        let mut doc = CanvasDoc::new_blank("Wide", 8, 8, Some(ColorRgba8::WHITE));
        doc.set_bit_depth(crate::color::BitDepth::Sixteen);
        let color = crate::color::ColorRgba16::from_rgba(1000, 23456, 54321, 65000);
        doc.layers[0]
            .as_raster_mut()
            .unwrap()
            .tiles
            .set_pixel16(4, 5, color);
        let bytes = write_rpsd_bytes(&doc).unwrap();
        let loaded = read_rpsd_bytes(&bytes).unwrap();
        assert_eq!(loaded.bit_depth, crate::color::BitDepth::Sixteen);
        let raster = loaded.layers[0].as_raster().unwrap();
        assert!(
            raster
                .tiles
                .get_tile(TileCoord::new(0, 0))
                .unwrap()
                .is_16bit()
        );
        assert_eq!(raster.tiles.get_pixel16(4, 5), color);
        assert_eq!(
            raster.tiles.get_pixel16(7, 7),
            crate::color::ColorRgba16::WHITE
        );
    }

    #[test]
    fn rpsd_preserves_smart_object_source_and_transform() {
        let mut doc = CanvasDoc::new_blank("Smart", 64, 64, None);
        let id = doc.add_raster_layer("Source");
        doc.layer_mut(id)
            .unwrap()
            .as_raster_mut()
            .unwrap()
            .tiles
            .fill_rect(
                PixelRect::new(10, 12, 20, 16),
                ColorRgba8::from_rgba(230, 30, 40, 255),
            );
        assert!(doc.convert_to_smart_object(id));
        let bounds = doc.layer_bounds(id);
        let mut quad = FreeTransformQuad::from_rect(bounds);
        quad.translate(8.0, -4.0);
        quad.corners[1][0] += 6.0;
        quad.corners[2][0] += 6.0;
        assert!(doc.apply_free_transform(
            id,
            bounds,
            quad,
            crate::transform::ResampleFilter::Bicubic
        ));

        let source_bounds = doc
            .layer(id)
            .unwrap()
            .as_smart_object()
            .unwrap()
            .source_bounds;
        let expected_quad = doc.layer(id).unwrap().as_smart_object().unwrap().quad;
        let before_pixels = doc.export_flattened_rgba8();

        let bytes = write_rpsd_bytes(&doc).unwrap();
        let loaded = read_rpsd_bytes(&bytes).unwrap();
        assert_eq!(loaded.export_flattened_rgba8(), before_pixels);

        let smart = loaded.layer(id).unwrap().as_smart_object().unwrap();
        assert_eq!(smart.source_bounds, source_bounds);
        assert_eq!(smart.quad, expected_quad);
        assert_eq!(
            smart.source.tiles.get_pixel(12, 12),
            ColorRgba8::from_rgba(230, 30, 40, 255)
        );
    }

    #[test]
    fn rpsd_preserves_adjustment_and_filter_layers_and_masks() {
        let mut doc = CanvasDoc::new_blank("Effects", 32, 32, Some(ColorRgba8::WHITE));
        let adj = doc.add_adjustment_layer(AdjustmentOp::Curves {
            points: vec![[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]],
        });
        let filter = doc.add_filter_layer(FilterOp::GaussianBlur { radius: 2.5 });
        doc.add_layer_mask(adj, false);
        doc.layer_mut(adj)
            .unwrap()
            .mask
            .as_mut()
            .unwrap()
            .set_pixel(3, 4, 255);

        let before_pixels = doc.export_flattened_rgba8();
        let bytes = write_rpsd_bytes(&doc).unwrap();
        let loaded = read_rpsd_bytes(&bytes).unwrap();
        assert_eq!(
            loaded.export_flattened_rgba8(),
            before_pixels,
            "live effect layers must recompose to identical pixels after save/reopen"
        );

        let loaded_adj = loaded.layer(adj).unwrap();
        assert_eq!(
            loaded_adj.as_adjustment(),
            Some(&AdjustmentOp::Curves {
                points: vec![[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]],
            })
        );
        assert_eq!(loaded_adj.mask.as_ref().unwrap().sample(3, 4), 255);
        assert_eq!(loaded_adj.mask.as_ref().unwrap().sample(5, 5), 0);
        assert_eq!(
            loaded.layer(filter).unwrap().as_filter(),
            Some(&FilterOp::GaussianBlur { radius: 2.5 })
        );
    }
}
