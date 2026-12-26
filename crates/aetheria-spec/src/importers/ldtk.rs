use std::collections::BTreeMap;

use serde_json::Value;

use super::common::{
    finalize_bundle, is_solid_tag, normalize_entity_tag, property_value_to_string,
    sanitize_finite_f32, validate_grid_bounds, validate_import_path,
};
use super::types::{
    ImportError, ImportOptions, ImportSourceFormat, ImportedEntitySpawn, ImportedLevelBundle,
    ImportedParallaxLayer,
};

/// Imports a single named level (or the first level when `level_identifier` is `None`)
/// from an LDtk JSON project document.
pub fn import_ldtk_level(
    json_src: &str,
    level_identifier: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedLevelBundle, ImportError> {
    let root: Value =
        serde_json::from_str(json_src).map_err(|e| ImportError::Parse(e.to_string()))?;

    // Validate global tileset paths up front so path traversal fails closed.
    if let Some(tilesets) = root
        .get("defs")
        .and_then(|d| d.get("tilesets"))
        .and_then(Value::as_array)
    {
        for ts in tilesets {
            if let Some(rel) = ts.get("relPath").and_then(Value::as_str) {
                validate_import_path(rel, "ldtk.defs.tilesets[].relPath")?;
            }
        }
    }

    let levels = root
        .get("levels")
        .and_then(Value::as_array)
        .ok_or_else(|| ImportError::Parse("LDtk root missing `levels` array".to_string()))?;
    if levels.is_empty() {
        return Err(ImportError::Parse(
            "LDtk `levels` array is empty".to_string(),
        ));
    }

    let level = match level_identifier {
        Some(target) => levels
            .iter()
            .find(|lv| lv.get("identifier").and_then(Value::as_str) == Some(target))
            .ok_or_else(|| ImportError::MissingLevel(target.to_string()))?,
        None => &levels[0],
    };

    let default_grid_size = root
        .get("defaultGridSize")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(16);

    parse_single_ldtk_level(level, default_grid_size, options)
}

/// Imports every embedded level in an LDtk JSON project document in deterministic order.
pub fn import_ldtk_project(
    json_src: &str,
    options: &ImportOptions,
) -> Result<Vec<ImportedLevelBundle>, ImportError> {
    let root: Value =
        serde_json::from_str(json_src).map_err(|e| ImportError::Parse(e.to_string()))?;
    if let Some(tilesets) = root
        .get("defs")
        .and_then(|d| d.get("tilesets"))
        .and_then(Value::as_array)
    {
        for ts in tilesets {
            if let Some(rel) = ts.get("relPath").and_then(Value::as_str) {
                validate_import_path(rel, "ldtk.defs.tilesets[].relPath")?;
            }
        }
    }
    let levels = root
        .get("levels")
        .and_then(Value::as_array)
        .ok_or_else(|| ImportError::Parse("LDtk root missing `levels` array".to_string()))?;
    let default_grid_size = root
        .get("defaultGridSize")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(16);

    let mut bundles = Vec::with_capacity(levels.len());
    for lv in levels {
        bundles.push(parse_single_ldtk_level(lv, default_grid_size, options)?);
    }
    bundles.sort_by(|a, b| a.compiled.id.cmp(&b.compiled.id));
    Ok(bundles)
}

fn parse_single_ldtk_level(
    level: &Value,
    default_grid_size: u32,
    options: &ImportOptions,
) -> Result<ImportedLevelBundle, ImportError> {
    let level_id = level
        .get("identifier")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ImportError::Parse("LDtk level missing `identifier`".to_string()))?
        .to_string();

    if let Some(ext_rel) = level.get("externalRelPath").and_then(Value::as_str) {
        validate_import_path(ext_rel, "ldtk.level.externalRelPath")?;
        return Err(ImportError::Parse(format!(
            "LDtk level `{level_id}` references external file `{ext_rel}` (inline layerInstances required)"
        )));
    }

    let mut parallax_layers = Vec::new();
    if let Some(bg_rel) = level.get("bgRelPath").and_then(Value::as_str) {
        let safe_bg = validate_import_path(bg_rel, "ldtk.level.bgRelPath")?;
        parallax_layers.push(ImportedParallaxLayer {
            name: format!("{level_id}_bg"),
            parallax_x: 0.0,
            parallax_y: 0.0,
            offset_x: 0.0,
            offset_y: 0.0,
            opacity: 1.0,
            image_path: Some(safe_bg),
            repeat_x: false,
            repeat_y: false,
        });
    }

    let px_wid = level
        .get("pxWid")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse(format!("LDtk level `{level_id}` missing `pxWid`")))?;
    let px_hei = level
        .get("pxHei")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse(format!("LDtk level `{level_id}` missing `pxHei`")))?;

    let layers = level
        .get("layerInstances")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ImportError::Parse(format!("LDtk level `{level_id}` missing `layerInstances`"))
        })?;

    // Determine primary grid size from the first valid IntGrid/Tiles/AutoLayer, else project default.
    let tile_size = layers
        .iter()
        .find_map(|l| {
            let ty = l.get("__type").and_then(Value::as_str)?;
            if matches!(ty, "IntGrid" | "Tiles" | "AutoLayer") {
                l.get("__gridSize")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
            } else {
                None
            }
        })
        .unwrap_or(default_grid_size);

    if tile_size == 0 {
        return Err(ImportError::Bounds(
            "LDtk __gridSize must be > 0".to_string(),
        ));
    }
    if px_wid % tile_size != 0 || px_hei % tile_size != 0 {
        return Err(ImportError::Bounds(format!(
            "LDtk level `{level_id}` pixel size {px_wid}x{px_hei} is not divisible by tile_size {tile_size}"
        )));
    }
    let width = px_wid / tile_size;
    let height = px_hei / tile_size;
    validate_grid_bounds(width, height, tile_size)?;

    let cell_count = (width as usize) * (height as usize);
    let mut tiles = vec![options.default_empty_tag.clone(); cell_count];
    let mut collision_mask = vec![false; cell_count];
    let mut spawns = Vec::new();

    // LDtk stores layerInstances top-to-bottom visually; iterate reversed for back-to-front order.
    for layer in layers.iter().rev() {
        let layer_name = layer
            .get("__identifier")
            .and_then(Value::as_str)
            .unwrap_or("layer")
            .to_string();
        let layer_type = layer.get("__type").and_then(Value::as_str).unwrap_or("");
        let layer_opacity = sanitize_finite_f32(
            layer
                .get("__opacity")
                .and_then(Value::as_f64)
                .unwrap_or(1.0),
            "__opacity",
        )?
        .clamp(0.0, 1.0);
        let px_off_x = sanitize_finite_f32(
            layer
                .get("__pxTotalOffsetX")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            "__pxTotalOffsetX",
        )?;
        let px_off_y = sanitize_finite_f32(
            layer
                .get("__pxTotalOffsetY")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            "__pxTotalOffsetY",
        )?;
        let parallax_x = sanitize_finite_f32(
            layer
                .get("parallaxFactorX")
                .and_then(Value::as_f64)
                .unwrap_or(1.0),
            "parallaxFactorX",
        )?;
        let parallax_y = sanitize_finite_f32(
            layer
                .get("parallaxFactorY")
                .and_then(Value::as_f64)
                .unwrap_or(1.0),
            "parallaxFactorY",
        )?;

        let image_path = match layer.get("__tilesetRelPath").and_then(Value::as_str) {
            Some(rel) => Some(validate_import_path(rel, "ldtk.layer.__tilesetRelPath")?),
            None => None,
        };

        if parallax_x != 1.0 || parallax_y != 1.0 || image_path.is_some() {
            parallax_layers.push(ImportedParallaxLayer {
                name: layer_name.clone(),
                parallax_x,
                parallax_y,
                offset_x: px_off_x,
                offset_y: px_off_y,
                opacity: layer_opacity,
                image_path,
                repeat_x: false,
                repeat_y: false,
            });
        }

        match layer_type {
            "IntGrid" => {
                let lw = layer
                    .get("__cWid")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(width);
                let lh = layer
                    .get("__cHei")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(height);
                if lw != width || lh != height {
                    return Err(ImportError::Bounds(format!(
                        "LDtk IntGrid layer `{layer_name}` dimensions {lw}x{lh} do not match level {width}x{height}"
                    )));
                }
                if let Some(csv) = layer.get("intGridCsv").and_then(Value::as_array) {
                    if csv.len() != cell_count {
                        return Err(ImportError::Bounds(format!(
                            "LDtk IntGrid layer `{layer_name}` has {} cells, expected {cell_count}",
                            csv.len()
                        )));
                    }
                    for (idx, val) in csv.iter().enumerate() {
                        let code = val.as_i64().ok_or_else(|| {
                            ImportError::Parse(format!(
                                "LDtk IntGrid `{layer_name}` cell {idx} is not an integer"
                            ))
                        })?;
                        if code == 0 {
                            continue;
                        }
                        let tag = options
                            .intgrid_tag_map
                            .get(&code)
                            .cloned()
                            .unwrap_or_else(|| options.default_solid_tag.clone());
                        if is_solid_tag(&tag) || code == 1 {
                            collision_mask[idx] = true;
                        }
                        tiles[idx] = tag;
                    }
                }
            }
            "Tiles" | "AutoLayer" => {
                let is_collision_layer = matches!(
                    layer_name.to_ascii_lowercase().as_str(),
                    "collision" | "solid" | "walls" | "solids"
                );
                let tile_arr = layer
                    .get("gridTiles")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty())
                    .or_else(|| layer.get("autoLayerTiles").and_then(Value::as_array));
                if let Some(entries) = tile_arr {
                    for entry in entries {
                        let Some(px) = entry.get("px").and_then(Value::as_array) else {
                            continue;
                        };
                        if px.len() != 2 {
                            continue;
                        }
                        let x = px[0].as_i64().ok_or_else(|| {
                            ImportError::Parse("LDtk tile px[0] must be integer".to_string())
                        })?;
                        let y = px[1].as_i64().ok_or_else(|| {
                            ImportError::Parse("LDtk tile px[1] must be integer".to_string())
                        })?;
                        if x < 0 || y < 0 || x >= i64::from(px_wid) || y >= i64::from(px_hei) {
                            return Err(ImportError::Bounds(format!(
                                "LDtk tile in `{layer_name}` at ({x},{y}) is outside {px_wid}x{px_hei}"
                            )));
                        }
                        let col = (x as u32) / tile_size;
                        let row = (y as u32) / tile_size;
                        let idx = (row as usize) * (width as usize) + (col as usize);
                        if is_collision_layer {
                            collision_mask[idx] = true;
                            tiles[idx] = options.default_solid_tag.clone();
                        }
                    }
                }
            }
            "Entities" => {
                let Some(entities) = layer.get("entityInstances").and_then(Value::as_array) else {
                    continue;
                };
                for ent in entities {
                    let ent_id =
                        ent.get("__identifier")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                ImportError::Parse(format!(
                                    "LDtk entity in `{layer_name}` missing `__identifier`"
                                ))
                            })?;
                    let iid = ent
                        .get("iid")
                        .and_then(Value::as_str)
                        .unwrap_or(ent_id)
                        .to_string();

                    let (col, row, wx, wy) = if let Some(grid) =
                        ent.get("__grid").and_then(Value::as_array)
                        && grid.len() == 2
                    {
                        let gx = grid[0].as_i64().ok_or_else(|| {
                            ImportError::Parse(format!("LDtk entity `{ent_id}` __grid[0] invalid"))
                        })?;
                        let gy = grid[1].as_i64().ok_or_else(|| {
                            ImportError::Parse(format!("LDtk entity `{ent_id}` __grid[1] invalid"))
                        })?;
                        if gx < 0 || gy < 0 || gx >= i64::from(width) || gy >= i64::from(height) {
                            return Err(ImportError::Bounds(format!(
                                "LDtk entity `{ent_id}` grid ({gx},{gy}) is outside {width}x{height}"
                            )));
                        }
                        let px = ent.get("px").and_then(Value::as_array);
                        let wx = px
                            .and_then(|a| a.first().and_then(Value::as_f64))
                            .unwrap_or((gx as f64) * f64::from(tile_size));
                        let wy = px
                            .and_then(|a| a.get(1).and_then(Value::as_f64))
                            .unwrap_or((gy as f64) * f64::from(tile_size));
                        (
                            gx as u32,
                            gy as u32,
                            sanitize_finite_f32(wx, "entity.px[0]")?,
                            sanitize_finite_f32(wy, "entity.px[1]")?,
                        )
                    } else if let Some(px) = ent.get("px").and_then(Value::as_array)
                        && px.len() == 2
                    {
                        let raw_x = px[0].as_f64().ok_or_else(|| {
                            ImportError::Parse(format!("LDtk entity `{ent_id}` px[0] invalid"))
                        })?;
                        let raw_y = px[1].as_f64().ok_or_else(|| {
                            ImportError::Parse(format!("LDtk entity `{ent_id}` px[1] invalid"))
                        })?;
                        let wx = sanitize_finite_f32(raw_x, "entity.px[0]")?;
                        let wy = sanitize_finite_f32(raw_y, "entity.px[1]")?;
                        if wx < 0.0 || wy < 0.0 || wx >= px_wid as f32 || wy >= px_hei as f32 {
                            return Err(ImportError::Bounds(format!(
                                "LDtk entity `{ent_id}` px ({wx},{wy}) is outside {px_wid}x{px_hei}"
                            )));
                        }
                        let col = (wx / (tile_size as f32)).floor() as u32;
                        let row = (wy / (tile_size as f32)).floor() as u32;
                        (col, row, wx, wy)
                    } else {
                        return Err(ImportError::Parse(format!(
                            "LDtk entity `{ent_id}` missing `__grid` and `px`"
                        )));
                    };

                    let mut props = BTreeMap::new();
                    if let Some(fields) = ent.get("fieldInstances").and_then(Value::as_array) {
                        for f in fields {
                            if let Some(k) = f.get("__identifier").and_then(Value::as_str) {
                                let v = f.get("__value").unwrap_or(&Value::Null);
                                props.insert(k.to_string(), property_value_to_string(v));
                            }
                        }
                    }

                    let kind = normalize_entity_tag(ent_id);
                    let idx = (row as usize) * (width as usize) + (col as usize);
                    tiles[idx] = kind.clone();
                    spawns.push(ImportedEntitySpawn {
                        id: iid,
                        kind,
                        col,
                        row,
                        world_x: wx,
                        world_y: wy,
                        properties: props,
                    });
                }
            }
            _ => {}
        }
    }

    finalize_bundle(
        ImportSourceFormat::Ldtk,
        level_id,
        tile_size,
        width,
        height,
        tiles,
        collision_mask,
        spawns,
        parallax_layers,
        options,
    )
}
