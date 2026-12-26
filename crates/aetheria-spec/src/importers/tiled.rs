use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use serde_json::Value;

use super::common::{
    finalize_bundle, is_solid_tag, normalize_entity_tag, property_value_to_string,
    sanitize_finite_f32, validate_grid_bounds, validate_import_path,
};
use super::types::{
    ImportError, ImportOptions, ImportSourceFormat, ImportedEntitySpawn, ImportedLevelBundle,
    ImportedParallaxLayer, MAX_TILED_GROUP_DEPTH,
};

/// Mask clearing Tiled's horizontal/vertical/diagonal flip bits from a raw GID.
const TILED_GID_FLAG_MASK: u32 = 0x1FFF_FFFF;

/// Imports a Tiled JSON map (`.tmj`) into an Aetheria [`ImportedLevelBundle`].
pub fn import_tiled_tmj(
    json_src: &str,
    level_id: &str,
    options: &ImportOptions,
) -> Result<ImportedLevelBundle, ImportError> {
    if level_id.trim().is_empty() {
        return Err(ImportError::Validation(
            "level_id must not be empty".to_string(),
        ));
    }
    let root: Value =
        serde_json::from_str(json_src).map_err(|e| ImportError::Parse(e.to_string()))?;

    let width = root
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse("Tiled map missing integer `width`".to_string()))?;
    let height = root
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse("Tiled map missing integer `height`".to_string()))?;
    let tile_w = root
        .get("tilewidth")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse("Tiled map missing integer `tilewidth`".to_string()))?;
    let tile_h = root
        .get("tileheight")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(tile_w);

    if tile_w != tile_h {
        return Err(ImportError::Bounds(format!(
            "Tiled non-square tiles ({tile_w}x{tile_h}) are not supported"
        )));
    }
    validate_grid_bounds(width, height, tile_w)?;

    // Validate all tileset paths against ERR_PATH_ESCAPE.
    if let Some(tilesets) = root.get("tilesets").and_then(Value::as_array) {
        for ts in tilesets {
            if let Some(src) = ts.get("source").and_then(Value::as_str) {
                validate_import_path(src, "tiled.tilesets[].source")?;
            }
            if let Some(img) = ts.get("image").and_then(Value::as_str) {
                validate_import_path(img, "tiled.tilesets[].image")?;
            }
        }
    }

    let layers = root
        .get("layers")
        .and_then(Value::as_array)
        .ok_or_else(|| ImportError::Parse("Tiled map missing `layers` array".to_string()))?;

    let cell_count = (width as usize) * (height as usize);
    let mut tiles = vec![options.default_empty_tag.clone(); cell_count];
    let mut collision_mask = vec![false; cell_count];
    let mut spawns = Vec::new();
    let mut parallax_layers = Vec::new();

    process_tiled_layers(
        layers,
        width,
        height,
        tile_w,
        options,
        (1.0, 1.0, 0.0, 0.0, 1.0),
        0,
        &mut tiles,
        &mut collision_mask,
        &mut spawns,
        &mut parallax_layers,
    )?;

    finalize_bundle(
        ImportSourceFormat::Tiled,
        level_id.to_string(),
        tile_w,
        width,
        height,
        tiles,
        collision_mask,
        spawns,
        parallax_layers,
        options,
    )
}

fn read_tiled_properties(node: &Value) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(props) = node.get("properties").and_then(Value::as_array) {
        for p in props {
            if let Some(name) = p.get("name").and_then(Value::as_str) {
                let val = p.get("value").unwrap_or(&Value::Null);
                map.insert(name.to_string(), property_value_to_string(val));
            }
        }
    }
    map
}

#[allow(clippy::too_many_arguments)]
fn process_tiled_layers(
    layers: &[Value],
    width: u32,
    height: u32,
    tile_size: u32,
    options: &ImportOptions,
    parent_xform: (f32, f32, f32, f32, f32),
    depth: usize,
    tiles: &mut [String],
    collision_mask: &mut [bool],
    spawns: &mut Vec<ImportedEntitySpawn>,
    parallax_layers: &mut Vec<ImportedParallaxLayer>,
) -> Result<(), ImportError> {
    if depth > MAX_TILED_GROUP_DEPTH {
        return Err(ImportError::Bounds(format!(
            "Tiled group layer nesting exceeds max depth {MAX_TILED_GROUP_DEPTH}"
        )));
    }
    let cell_count = (width as usize) * (height as usize);
    let px_wid = (width as f32) * (tile_size as f32);
    let px_hei = (height as f32) * (tile_size as f32);

    for layer in layers {
        let visible = layer
            .get("visible")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let name = layer
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("layer")
            .to_string();
        let ltype = layer.get("type").and_then(Value::as_str).unwrap_or("");
        let px = sanitize_finite_f32(
            layer
                .get("parallaxx")
                .and_then(Value::as_f64)
                .unwrap_or(1.0),
            "tiled.layer.parallaxx",
        )?;
        let py = sanitize_finite_f32(
            layer
                .get("parallaxy")
                .and_then(Value::as_f64)
                .unwrap_or(1.0),
            "tiled.layer.parallaxy",
        )?;
        let ox = sanitize_finite_f32(
            layer.get("offsetx").and_then(Value::as_f64).unwrap_or(0.0),
            "tiled.layer.offsetx",
        )?;
        let oy = sanitize_finite_f32(
            layer.get("offsety").and_then(Value::as_f64).unwrap_or(0.0),
            "tiled.layer.offsety",
        )?;
        let opacity = sanitize_finite_f32(
            layer.get("opacity").and_then(Value::as_f64).unwrap_or(1.0),
            "tiled.layer.opacity",
        )?
        .clamp(0.0, 1.0);

        let cur_px = canonicalize_f32(parent_xform.0 * px);
        let cur_py = canonicalize_f32(parent_xform.1 * py);
        let cur_ox = canonicalize_f32(parent_xform.2 + ox);
        let cur_oy = canonicalize_f32(parent_xform.3 + oy);
        let cur_op = canonicalize_f32(parent_xform.4 * opacity);

        if ltype == "group" {
            if let Some(sub) = layer.get("layers").and_then(Value::as_array) {
                process_tiled_layers(
                    sub,
                    width,
                    height,
                    tile_size,
                    options,
                    (cur_px, cur_py, cur_ox, cur_oy, cur_op),
                    depth + 1,
                    tiles,
                    collision_mask,
                    spawns,
                    parallax_layers,
                )?;
            }
            continue;
        }

        if ltype == "imagelayer" {
            let image_path = match layer.get("image").and_then(Value::as_str) {
                Some(img) => Some(validate_import_path(img, "tiled.imagelayer.image")?),
                None => None,
            };
            if visible {
                parallax_layers.push(ImportedParallaxLayer {
                    name,
                    parallax_x: cur_px,
                    parallax_y: cur_py,
                    offset_x: cur_ox,
                    offset_y: cur_oy,
                    opacity: cur_op,
                    image_path,
                    repeat_x: layer
                        .get("repeatx")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    repeat_y: layer
                        .get("repeaty")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                });
            }
            continue;
        }

        if !visible {
            continue;
        }

        match ltype {
            "tilelayer" => {
                let props = read_tiled_properties(layer);
                let lower_name = name.to_ascii_lowercase();
                let lower_class = layer
                    .get("class")
                    .or_else(|| layer.get("type_class"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let is_collision = matches!(
                    lower_name.as_str(),
                    "collision" | "solid" | "solids" | "walls" | "terrain"
                ) || matches!(lower_class.as_str(), "collision" | "solid")
                    || props.get("collision").map(String::as_str) == Some("true")
                    || props.get("solid").map(String::as_str) == Some("true");

                let lw = layer
                    .get("width")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(width);
                let lh = layer
                    .get("height")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(height);
                if lw != width || lh != height {
                    return Err(ImportError::Bounds(format!(
                        "Tiled tilelayer `{name}` dimensions {lw}x{lh} do not match map {width}x{height}"
                    )));
                }

                if cur_px != 1.0 || cur_py != 1.0 {
                    parallax_layers.push(ImportedParallaxLayer {
                        name: name.clone(),
                        parallax_x: cur_px,
                        parallax_y: cur_py,
                        offset_x: cur_ox,
                        offset_y: cur_oy,
                        opacity: cur_op,
                        image_path: None,
                        repeat_x: false,
                        repeat_y: false,
                    });
                }

                let data = layer.get("data").and_then(Value::as_array).ok_or_else(|| {
                    ImportError::Parse(format!(
                        "Tiled tilelayer `{name}` must contain JSON array `data`"
                    ))
                })?;
                if data.len() != cell_count {
                    return Err(ImportError::Bounds(format!(
                        "Tiled tilelayer `{name}` has {} cells, expected {cell_count}",
                        data.len()
                    )));
                }
                for (idx, val) in data.iter().enumerate() {
                    let raw_gid = val.as_u64().ok_or_else(|| {
                        ImportError::Parse(format!(
                            "Tiled tilelayer `{name}` cell {idx} must be non-negative integer"
                        ))
                    })?;
                    let gid = (raw_gid as u32) & TILED_GID_FLAG_MASK;
                    if gid == 0 {
                        continue;
                    }
                    if let Some(mapped) = options.tiled_gid_tag_map.get(&gid) {
                        if is_solid_tag(mapped) || is_collision {
                            collision_mask[idx] = true;
                        }
                        tiles[idx] = mapped.clone();
                    } else if is_collision {
                        collision_mask[idx] = true;
                        tiles[idx] = options.default_solid_tag.clone();
                    }
                }
            }
            "objectgroup" => {
                let Some(objects) = layer.get("objects").and_then(Value::as_array) else {
                    continue;
                };
                for obj in objects {
                    let obj_id = obj
                        .get("id")
                        .map(property_value_to_string)
                        .unwrap_or_else(|| "0".to_string());
                    let raw_kind = obj
                        .get("class")
                        .or_else(|| obj.get("type"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| {
                            obj.get("name")
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                        })
                        .ok_or_else(|| {
                            ImportError::Parse(format!(
                                "Tiled object `{obj_id}` in `{name}` missing `class`/`type`/`name`"
                            ))
                        })?;

                    let wx = sanitize_finite_f32(
                        obj.get("x").and_then(Value::as_f64).ok_or_else(|| {
                            ImportError::Parse(format!("Tiled object `{obj_id}` missing `x`"))
                        })?,
                        "tiled.object.x",
                    )?;
                    let wy = sanitize_finite_f32(
                        obj.get("y").and_then(Value::as_f64).ok_or_else(|| {
                            ImportError::Parse(format!("Tiled object `{obj_id}` missing `y`"))
                        })?,
                        "tiled.object.y",
                    )?;
                    if wx < 0.0 || wy < 0.0 || wx >= px_wid || wy >= px_hei {
                        return Err(ImportError::Bounds(format!(
                            "Tiled object `{raw_kind}` (id={obj_id}) at ({wx},{wy}) is outside {px_wid}x{px_hei}"
                        )));
                    }
                    let col = (wx / (tile_size as f32)).floor() as u32;
                    let row = (wy / (tile_size as f32)).floor() as u32;
                    let kind = normalize_entity_tag(raw_kind);
                    let idx = (row as usize) * (width as usize) + (col as usize);
                    tiles[idx] = kind.clone();
                    spawns.push(ImportedEntitySpawn {
                        id: obj_id,
                        kind,
                        col,
                        row,
                        world_x: wx,
                        world_y: wy,
                        properties: read_tiled_properties(obj),
                    });
                }
            }
            _ => {}
        }
    }

    Ok(())
}
