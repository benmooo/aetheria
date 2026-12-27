//! Integration tests for data-driven material assets and uniform blocks.

use std::collections::BTreeMap;

use aetheria_spec::{
    MaterialAsset, MaterialBlendMode, MaterialError, MaterialFile, MaterialRenderFlags,
    ShaderUniformBlock, ShaderUniformValue, parse_material_toml, parse_materials_toml,
};

fn all_uniform_values() -> BTreeMap<String, ShaderUniformValue> {
    let mut uniforms = BTreeMap::new();
    uniforms.insert("a_float".to_string(), ShaderUniformValue::Float(1.25));
    uniforms.insert("b_vec2".to_string(), ShaderUniformValue::Vec2([1.5, -2.25]));
    uniforms.insert(
        "c_vec3".to_string(),
        ShaderUniformValue::Vec3([0.25, 0.5, 0.75]),
    );
    uniforms.insert(
        "d_vec4".to_string(),
        ShaderUniformValue::Vec4([1.0, 2.0, 3.0, 4.0]),
    );
    uniforms.insert(
        "e_color".to_string(),
        ShaderUniformValue::Color([0.1, 0.2, 0.3, -0.0]),
    );
    uniforms.insert("f_int".to_string(), ShaderUniformValue::Int(-7));
    uniforms.insert("g_bool".to_string(), ShaderUniformValue::Bool(true));
    uniforms
}

fn sample_material() -> MaterialAsset {
    let mut asset = MaterialAsset::new("sprite.default", "shaders/sprite.wgsl");
    asset.blend_mode = MaterialBlendMode::Additive;
    asset.blocks = vec![
        ShaderUniformBlock::new("FrameUniforms", 0, 1, all_uniform_values()),
        ShaderUniformBlock::new(
            "ObjectUniforms",
            1,
            2,
            BTreeMap::from([("exposure".to_string(), ShaderUniformValue::Float(0.5))]),
        ),
    ];
    asset.uniforms = BTreeMap::from([
        ("time".to_string(), ShaderUniformValue::Float(0.0)),
        (
            "resolution".to_string(),
            ShaderUniformValue::Vec2([320.0, 180.0]),
        ),
    ]);
    asset
        .texture_slots
        .insert("albedo".to_string(), "textures/hero_idle.png".to_string());
    asset.render_flags = MaterialRenderFlags {
        double_sided: true,
        emissive: 2.0,
        pixel_outline: true,
        outline_width_px: 2,
        rim_light: 0.25,
        ..MaterialRenderFlags::default()
    };
    asset
}

#[test]
fn material_toml_roundtrip_preserves_every_uniform_variant() {
    let asset = sample_material();
    let toml = asset.to_canonical_toml().expect("canonical toml");
    assert!(toml.contains("kind = \"float\""));
    assert!(toml.contains("kind = \"vec3\""));
    assert!(toml.contains("kind = \"color\""));

    let parsed = parse_material_toml(&toml).expect("parse material toml");
    let reparsed = MaterialAsset::parse_material_toml(&toml).expect("associated parse");
    assert_eq!(parsed, reparsed);
    assert_eq!(
        parsed.blocks[0].uniforms.get("a_float"),
        Some(&ShaderUniformValue::Float(1.25))
    );
    assert_eq!(
        parsed.blocks[0].uniforms.get("b_vec2"),
        Some(&ShaderUniformValue::Vec2([1.5, -2.25]))
    );
    assert_eq!(
        parsed.blocks[0].uniforms.get("c_vec3"),
        Some(&ShaderUniformValue::Vec3([0.25, 0.5, 0.75]))
    );
    assert_eq!(
        parsed.blocks[0].uniforms.get("d_vec4"),
        Some(&ShaderUniformValue::Vec4([1.0, 2.0, 3.0, 4.0]))
    );
    assert_eq!(
        parsed.blocks[0].uniforms.get("e_color"),
        Some(&ShaderUniformValue::Color([0.1, 0.2, 0.3, 0.0]))
    );
    assert_eq!(
        parsed.blocks[0].uniforms.get("f_int"),
        Some(&ShaderUniformValue::Int(-7))
    );
    assert_eq!(
        parsed.blocks[0].uniforms.get("g_bool"),
        Some(&ShaderUniformValue::Bool(true))
    );
    assert_eq!(parsed.blend_mode, MaterialBlendMode::Additive);
    assert_eq!(
        parsed.texture_slots.get("albedo").map(String::as_str),
        Some("textures/hero_idle.png")
    );
    assert!(parsed.render_flags.double_sided);
    assert_eq!(parsed.render_flags.outline_width_px, 2);

    let toml_again = parsed.to_canonical_toml().expect("re-serialize");
    assert_eq!(toml, toml_again);
}

#[test]
fn parse_authored_toml_literal() {
    let source = r#"
id = "sprite.additive"
shader = "shaders/sprite.wgsl"
blend_mode = "additive"

[texture_slots]
albedo = "textures/sprite.png"

[render_flags]
double_sided = true
emissive = 1.5

[uniforms]
exposure = { kind = "float", value = 0.75 }
tint = { kind = "color", value = [0.2, 0.4, 0.6, 1.0] }

[[blocks]]
name = "FrameUniforms"
group = 0
binding = 1

[blocks.uniforms]
enabled = { kind = "bool", value = true }
count = { kind = "int", value = 4 }
offset = { kind = "vec2", value = [1.0, -2.0] }
"#;
    let asset = parse_material_toml(source).expect("parse literal material");
    assert_eq!(asset.id, "sprite.additive");
    assert_eq!(asset.blend_mode, MaterialBlendMode::Additive);
    assert_eq!(
        asset.uniforms.get("exposure"),
        Some(&ShaderUniformValue::Float(0.75))
    );
    assert_eq!(asset.blocks.len(), 1);
    assert_eq!(asset.blocks[0].name, "FrameUniforms");
    assert_eq!(asset.blocks[0].group, 0);
    assert_eq!(asset.blocks[0].binding, 1);
    assert_eq!(
        asset.blocks[0].uniforms.get("offset"),
        Some(&ShaderUniformValue::Vec2([1.0, -2.0]))
    );
    assert_eq!(asset.render_flags.emissive, 1.5);
    assert!(asset.render_flags.cull_back_faces);
}

#[test]
fn canonical_toml_and_hash_are_deterministic_across_ordering_and_signed_zero() {
    let asset_a = sample_material();

    let mut asset_b = sample_material();
    asset_b.blocks.reverse();
    asset_b.uniforms.remove("time");
    asset_b
        .uniforms
        .insert("time".to_string(), ShaderUniformValue::Float(-0.0));
    asset_b
        .blocks
        .iter_mut()
        .find(|block| block.name == "ObjectUniforms")
        .expect("object block")
        .uniforms
        .insert("exposure".to_string(), ShaderUniformValue::Float(0.5));

    assert_eq!(asset_a.content_hash(), asset_b.content_hash());
    let toml_a = asset_a.to_canonical_toml().expect("toml a");
    let toml_b = asset_b.to_canonical_toml().expect("toml b");
    assert_eq!(toml_a, toml_b);
    assert!(!toml_a.contains("-0"));
    assert_eq!(
        asset_a.to_canonical_toml().expect("repeat"),
        toml_a,
        "repeated canonical serialization must be byte-identical"
    );

    let parsed = parse_material_toml(&toml_a).expect("parse canonical");
    assert_eq!(parsed.content_hash(), asset_a.content_hash());
    assert_eq!(parsed.to_canonical_toml().expect("reparse toml"), toml_a);

    let mut changed = asset_a.clone();
    changed.shader = "shaders/other.wgsl".to_string();
    assert_ne!(changed.content_hash(), asset_a.content_hash());

    let mut blend_changed = asset_a.clone();
    blend_changed.blend_mode = MaterialBlendMode::Multiply;
    assert_ne!(blend_changed.content_hash(), asset_a.content_hash());
}

#[test]
fn canonical_toml_normalizes_block_order() {
    let mut a = MaterialAsset::new("mat.a", "shader");
    a.blocks = vec![
        ShaderUniformBlock::new("ZLast", 1, 0, BTreeMap::new()),
        ShaderUniformBlock::new("AFirst", 0, 2, BTreeMap::new()),
        ShaderUniformBlock::new("Middle", 0, 1, BTreeMap::new()),
    ];
    let mut b = a.clone();
    b.blocks.reverse();

    let toml_a = a.to_canonical_toml().expect("toml a");
    let toml_b = b.to_canonical_toml().expect("toml b");
    assert_eq!(toml_a, toml_b);
    let parsed = parse_material_toml(&toml_a).expect("parse");
    let names: Vec<&str> = parsed
        .blocks
        .iter()
        .map(|block| block.name.as_str())
        .collect();
    assert_eq!(names, vec!["Middle", "AFirst", "ZLast"]);
}

#[test]
fn uniform_value_packs_into_four_canonical_lanes() {
    assert_eq!(
        ShaderUniformValue::Float(1.5).pack_lanes(),
        [1.5, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        ShaderUniformValue::Vec2([2.0, -3.0]).pack_lanes(),
        [2.0, -3.0, 0.0, 0.0]
    );
    assert_eq!(
        ShaderUniformValue::Vec3([4.0, 5.0, 6.0]).pack_lanes(),
        [4.0, 5.0, 6.0, 0.0]
    );
    assert_eq!(
        ShaderUniformValue::Vec4([7.0, 8.0, 9.0, 10.0]).pack_lanes(),
        [7.0, 8.0, 9.0, 10.0]
    );
    assert_eq!(
        ShaderUniformValue::Color([0.1, 0.2, 0.3, 0.4]).pack_lanes(),
        [0.1, 0.2, 0.3, 0.4]
    );
    assert_eq!(
        ShaderUniformValue::Int(-42).pack_lanes(),
        [-42.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        ShaderUniformValue::Bool(true).pack_lanes(),
        [1.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        ShaderUniformValue::Bool(false).pack_lanes(),
        [0.0, 0.0, 0.0, 0.0]
    );

    let neg_zero = ShaderUniformValue::Vec2([-0.0, -0.0]).pack_lanes();
    assert_eq!(neg_zero, [0.0, 0.0, 0.0, 0.0]);
    assert!(!neg_zero[0].is_sign_negative());
    assert!(!neg_zero[1].is_sign_negative());

    let block = ShaderUniformBlock::new("B", 0, 0, all_uniform_values());
    assert_eq!(block.packed_byte_len(), 7 * 16);
}

#[test]
fn validation_rejects_bad_identifiers_and_missing_shader() {
    let mut asset = MaterialAsset::new("", "shader");
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::EmptyMaterialId)
    ));

    asset.id = "bad id".to_string();
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidMaterialId(_))
    ));

    asset.id = "-leading".to_string();
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidMaterialId(_))
    ));

    let mut asset = MaterialAsset::new("ok.id", "");
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::EmptyShaderRef)
    ));

    asset.shader = "../escape.wgsl".to_string();
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidShaderRef(_))
    ));

    asset.shader = "/absolute.wgsl".to_string();
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidShaderRef(_))
    ));
}

#[test]
fn validation_rejects_duplicate_blocks_and_bindings() {
    let mut asset = MaterialAsset::new("dup.blocks", "shader");
    asset.blocks = vec![
        ShaderUniformBlock::new("Same", 0, 0, BTreeMap::new()),
        ShaderUniformBlock::new("Same", 0, 1, BTreeMap::new()),
    ];
    assert_eq!(
        asset.validate(),
        Err(MaterialError::DuplicateBlockName("Same".to_string()))
    );

    asset.blocks = vec![
        ShaderUniformBlock::new("First", 2, 3, BTreeMap::new()),
        ShaderUniformBlock::new("Second", 2, 3, BTreeMap::new()),
    ];
    assert_eq!(
        asset.validate(),
        Err(MaterialError::DuplicateBlockBinding(2, 3))
    );

    asset.blocks = vec![ShaderUniformBlock::new("bad block", 0, 0, BTreeMap::new())];
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidBlockName(_))
    ));
}

#[test]
fn validation_rejects_nonfinite_uniforms_and_invalid_names() {
    let mut asset = MaterialAsset::new("nan.mat", "shader");
    asset
        .uniforms
        .insert("bad".to_string(), ShaderUniformValue::Float(f32::NAN));
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::NonFiniteUniform(..))
    ));

    asset
        .uniforms
        .insert("bad".to_string(), ShaderUniformValue::Float(1.0));
    asset.uniforms.insert(
        "vec".to_string(),
        ShaderUniformValue::Vec3([0.0, f32::INFINITY, 0.0]),
    );
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::NonFiniteUniform(..))
    ));

    asset
        .uniforms
        .insert("vec".to_string(), ShaderUniformValue::Vec3([0.0, 1.0, 0.0]));
    asset
        .uniforms
        .insert("not valid".to_string(), ShaderUniformValue::Float(1.0));
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidUniformName(_))
    ));

    assert!(matches!(
        asset.to_canonical_toml(),
        Err(MaterialError::InvalidUniformName(_))
    ));
}

#[test]
fn parse_rejects_nonfinite_toml_values() {
    let source = r#"
id = "nan.mat"
shader = "shader"

[uniforms]
bad = { kind = "float", value = nan }
"#;
    assert!(matches!(
        parse_material_toml(source),
        Err(MaterialError::NonFiniteUniform(..))
    ));

    let inf_source = r#"
id = "inf.mat"
shader = "shader"

[uniforms]
bad = { kind = "vec2", value = [1.0, inf] }
"#;
    assert!(matches!(
        parse_material_toml(inf_source),
        Err(MaterialError::NonFiniteUniform(..))
    ));
}

#[test]
fn validation_rejects_unsafe_texture_paths_and_bad_flags() {
    let mut asset = MaterialAsset::new("tex.mat", "shader");
    asset
        .texture_slots
        .insert("albedo".to_string(), "../secret.png".to_string());
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidTexturePath(..))
    ));

    asset
        .texture_slots
        .insert("albedo".to_string(), "/abs/secret.png".to_string());
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidTexturePath(..))
    ));

    asset
        .texture_slots
        .insert("albedo".to_string(), "textures/ok.png".to_string());
    asset
        .texture_slots
        .insert("bad slot".to_string(), "textures/ok.png".to_string());
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidTextureSlotName(_))
    ));

    asset.texture_slots.remove("bad slot");
    asset.render_flags.emissive = -1.0;
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidRenderFlag("emissive", _))
    ));

    asset.render_flags = MaterialRenderFlags::default();
    asset.render_flags.hit_flash = 1.5;
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidRenderFlag("hit_flash", _))
    ));

    asset.render_flags.hit_flash = f32::NAN;
    assert!(matches!(
        asset.validate(),
        Err(MaterialError::InvalidRenderFlag("hit_flash", _))
    ));
}

#[test]
fn multi_material_file_roundtrip_and_duplicate_rejection() {
    let mut a = MaterialAsset::new("z.last", "shaders/z.wgsl");
    a.blend_mode = MaterialBlendMode::Multiply;
    let b = MaterialAsset::new("a.first", "shaders/a.wgsl");
    let file = MaterialFile {
        material: vec![a.clone(), b.clone()],
    };
    let toml = file.to_canonical_toml().expect("canonical material file");
    let parsed = parse_materials_toml(&toml).expect("parse material file");
    let ids: Vec<&str> = parsed
        .material
        .iter()
        .map(|asset| asset.id.as_str())
        .collect();
    assert_eq!(ids, vec!["a.first", "z.last"]);
    assert_eq!(parsed.material[1].blend_mode, MaterialBlendMode::Multiply);
    assert_eq!(parsed.to_canonical_toml().expect("repeat"), toml);
    assert_eq!(parsed.material[1], a.clone());
    assert_eq!(parsed.material[0], b);

    let duplicate = MaterialFile {
        material: vec![a.clone(), a],
    };
    assert_eq!(
        duplicate.validate(),
        Err(MaterialError::DuplicateMaterialId("z.last".to_string()))
    );
    assert!(matches!(
        duplicate.to_canonical_toml(),
        Err(MaterialError::DuplicateMaterialId(_))
    ));
}

#[test]
fn malformed_toml_is_rejected() {
    assert!(matches!(
        parse_material_toml("id = \"only\""),
        Err(MaterialError::TomlParse(_))
    ));
    let unknown = r#"
id = "ok"
shader = "shader"
mystery_field = true
"#;
    assert!(matches!(
        parse_material_toml(unknown),
        Err(MaterialError::TomlParse(_))
    ));
}
