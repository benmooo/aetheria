//! Integration tests for the deterministic runtime `MaterialRegistry`.

use std::collections::BTreeMap;

use aetheria_render::{BlendMode, MaterialRegistry, MaterialRegistryError, blend_mode_for};
use aetheria_spec::{
    MaterialAsset, MaterialBlendMode, MaterialError, MaterialRenderFlags, ShaderUniformBlock,
    ShaderUniformValue, parse_material_toml,
};

fn material(id: &str) -> MaterialAsset {
    MaterialAsset::new(id, "shaders/sprite.wgsl")
}

fn packed_block_asset() -> MaterialAsset {
    let mut uniforms = BTreeMap::new();
    uniforms.insert("a_bool".to_string(), ShaderUniformValue::Bool(true));
    uniforms.insert("b_count".to_string(), ShaderUniformValue::Int(-7));
    uniforms.insert("c_float".to_string(), ShaderUniformValue::Float(-0.0));
    uniforms.insert("d_vec2".to_string(), ShaderUniformValue::Vec2([1.5, -2.5]));
    uniforms.insert(
        "e_vec3".to_string(),
        ShaderUniformValue::Vec3([3.0, 4.0, 5.0]),
    );
    uniforms.insert(
        "f_vec4".to_string(),
        ShaderUniformValue::Vec4([1.0, 2.0, 3.0, 4.0]),
    );
    uniforms.insert(
        "g_color".to_string(),
        ShaderUniformValue::Color([0.1, 0.2, 0.3, 1.0]),
    );
    let mut asset = MaterialAsset::new("packed.mat", "shaders/packed.wgsl");
    asset.blocks = vec![
        ShaderUniformBlock::new("FrameUniforms", 2, 5, uniforms),
        ShaderUniformBlock::new(
            "ObjectUniforms",
            0,
            1,
            BTreeMap::from([("exposure".to_string(), ShaderUniformValue::Float(0.5))]),
        ),
        ShaderUniformBlock::new("EmptyBlock", 1, 0, BTreeMap::new()),
    ];
    asset
}

#[test]
fn register_duplicate_replace_remove_and_revision_tracking() {
    let mut registry = MaterialRegistry::new();
    assert!(registry.is_empty());
    assert_eq!(registry.len(), 0);
    assert_eq!(registry.revision(), 0);
    let empty_hash = registry.content_hash();
    assert_eq!(empty_hash, MaterialRegistry::new().content_hash());

    let rev1 = registry.register(material("mat.a")).expect("register a");
    assert_eq!(rev1, 1);
    assert_eq!(registry.revision(), 1);
    assert_eq!(registry.len(), 1);
    assert!(registry.contains("mat.a"));
    let hash1 = registry.content_hash();
    let registration = registry.registration("mat.a").expect("registration");
    assert_eq!(registration.revision, 1);
    assert_eq!(
        registration.content_hash,
        registry.get("mat.a").unwrap().content_hash()
    );

    let dup = registry.register(material("mat.a"));
    assert_eq!(
        dup,
        Err(MaterialRegistryError::DuplicateMaterial(
            "mat.a".to_string()
        ))
    );
    assert_eq!(registry.revision(), 1);
    assert_eq!(registry.content_hash(), hash1);

    let mut updated = material("mat.a");
    updated.blend_mode = MaterialBlendMode::Additive;
    let rev2 = registry.replace(updated.clone()).expect("replace a");
    assert_eq!(rev2, 2);
    assert_eq!(registry.revision(), 2);
    assert_eq!(registry.get("mat.a"), Some(&updated));
    assert_ne!(registry.content_hash(), hash1);
    assert_eq!(registry.registration("mat.a").unwrap().revision, 2);
    let hash2 = registry.content_hash();

    let missing = registry.replace(material("missing.mat"));
    assert_eq!(
        missing,
        Err(MaterialRegistryError::UnknownMaterial(
            "missing.mat".to_string()
        ))
    );
    assert_eq!(registry.revision(), 2);
    assert_eq!(registry.content_hash(), hash2);

    let removed = registry.remove("mat.a").expect("remove a");
    assert_eq!(removed, updated);
    assert_eq!(registry.revision(), 3);
    assert!(registry.is_empty());
    assert_eq!(registry.content_hash(), empty_hash);

    assert_eq!(registry.remove("mat.a"), None);
    assert_eq!(registry.revision(), 3, "unknown removals are no-ops");
}

#[test]
fn listing_and_iteration_are_sorted_deterministically() {
    let mut registry = MaterialRegistry::new();
    for id in ["zeta.mat", "alpha.mat", "middle.mat"] {
        registry.register(material(id)).expect("register");
    }
    assert_eq!(registry.ids(), vec!["alpha.mat", "middle.mat", "zeta.mat"]);
    let iter_ids: Vec<&str> = registry.iter().map(|(id, _)| id).collect();
    assert_eq!(iter_ids, vec!["alpha.mat", "middle.mat", "zeta.mat"]);
    let asset_ids: Vec<&str> = registry.assets().map(|asset| asset.id.as_str()).collect();
    assert_eq!(asset_ids, vec!["alpha.mat", "middle.mat", "zeta.mat"]);
}

#[test]
fn uniform_block_packing_is_16_byte_aligned_with_exact_lanes() {
    let mut registry = MaterialRegistry::new();
    registry
        .register(packed_block_asset())
        .expect("register packed");

    let packed = registry
        .bind_block("packed.mat", "FrameUniforms")
        .expect("bind frame block");
    assert_eq!(packed.binding.material_id, "packed.mat");
    assert_eq!(packed.binding.block_name, "FrameUniforms");
    assert_eq!(packed.binding.group, 2);
    assert_eq!(packed.binding.binding, 5);
    assert_eq!(packed.binding.uniform_count, 7);
    assert_eq!(packed.binding.byte_len, 7 * 16);
    assert_eq!(packed.byte_len(), 112);
    assert_eq!(packed.data.len(), 28);
    assert_eq!(packed.to_le_bytes().len(), 112);

    let names: Vec<&str> = packed
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "a_bool", "b_count", "c_float", "d_vec2", "e_vec3", "f_vec4", "g_color"
        ]
    );
    for (index, field) in packed.fields.iter().enumerate() {
        assert_eq!(field.offset_bytes, (index as u32) * 16);
        assert_eq!(field.offset_bytes % 16, 0);
    }
    assert_eq!(packed.data.len() * 4, packed.byte_len() as usize);
    assert_eq!(packed.byte_len() % 16, 0);

    assert_eq!(packed.lanes("a_bool"), Some(&[1.0, 0.0, 0.0, 0.0]));
    assert_eq!(packed.lanes("b_count"), Some(&[-7.0, 0.0, 0.0, 0.0]));
    assert_eq!(packed.lanes("c_float"), Some(&[0.0, 0.0, 0.0, 0.0]));
    assert!(
        !packed.field("c_float").expect("float field").lanes[0].is_sign_negative(),
        "signed zero must be canonicalized"
    );
    assert_eq!(packed.lanes("d_vec2"), Some(&[1.5, -2.5, 0.0, 0.0]));
    assert_eq!(packed.lanes("e_vec3"), Some(&[3.0, 4.0, 5.0, 0.0]));
    assert_eq!(packed.lanes("f_vec4"), Some(&[1.0, 2.0, 3.0, 4.0]));
    assert_eq!(packed.lanes("g_color"), Some(&[0.1, 0.2, 0.3, 1.0]));
    assert_eq!(packed.lanes("missing"), None);
    assert_eq!(packed.field("e_vec3").expect("vec3").offset_bytes, 4 * 16);

    let expected_data: Vec<f32> = vec![
        1.0, 0.0, 0.0, 0.0, // a_bool
        -7.0, 0.0, 0.0, 0.0, // b_count
        0.0, 0.0, 0.0, 0.0, // c_float
        1.5, -2.5, 0.0, 0.0, // d_vec2
        3.0, 4.0, 5.0, 0.0, // e_vec3
        1.0, 2.0, 3.0, 4.0, // f_vec4
        0.1, 0.2, 0.3, 1.0, // g_color
    ];
    assert_eq!(packed.data, expected_data);
    let expected_bytes: Vec<u8> = expected_data
        .iter()
        .flat_map(|lane| lane.to_le_bytes())
        .collect();
    assert_eq!(packed.to_le_bytes(), expected_bytes);
}

#[test]
fn pack_material_blocks_and_total_buffer_bytes_are_canonical() {
    let mut registry = MaterialRegistry::new();
    registry
        .register(packed_block_asset())
        .expect("register packed");

    let blocks = registry
        .pack_material_blocks("packed.mat")
        .expect("pack all blocks");
    let names: Vec<&str> = blocks
        .iter()
        .map(|block| block.binding.block_name.as_str())
        .collect();
    // Canonical order sorts blocks by (group, binding, name), not source vec order.
    assert_eq!(names, vec!["ObjectUniforms", "EmptyBlock", "FrameUniforms"]);
    assert_eq!(blocks[0].binding.group, 0);
    assert_eq!(blocks[0].binding.binding, 1);
    assert_eq!(blocks[1].binding.group, 1);
    assert_eq!(blocks[1].binding.binding, 0);
    assert_eq!(blocks[1].data.len(), 0);
    assert_eq!(blocks[1].byte_len(), 0);
    assert_eq!(blocks[2].binding.group, 2);
    assert_eq!(blocks[2].binding.binding, 5);
    assert_eq!(
        registry
            .total_uniform_buffer_bytes("packed.mat")
            .expect("total bytes"),
        // ObjectUniforms (16) + EmptyBlock (0) + FrameUniforms (112)
        128
    );

    let bound = registry
        .bind_block("packed.mat", "ObjectUniforms")
        .expect("bind object block");
    assert_eq!(bound, blocks[0]);
    assert_eq!(bound.lanes("exposure"), Some(&[0.5, 0.0, 0.0, 0.0]));

    assert_eq!(
        registry.bind_block("packed.mat", "NoSuchBlock"),
        Err(MaterialRegistryError::UnknownUniformBlock {
            material: "packed.mat".to_string(),
            block: "NoSuchBlock".to_string(),
        })
    );
    assert_eq!(
        registry.bind_block("no.mat", "FrameUniforms"),
        Err(MaterialRegistryError::UnknownMaterial("no.mat".to_string()))
    );
    assert_eq!(
        registry.pack_material_blocks("no.mat"),
        Err(MaterialRegistryError::UnknownMaterial("no.mat".to_string()))
    );
    assert_eq!(
        registry.total_uniform_buffer_bytes("no.mat"),
        Err(MaterialRegistryError::UnknownMaterial("no.mat".to_string()))
    );
}

#[test]
fn blend_mode_and_material_effect_mapping() {
    assert_eq!(blend_mode_for(MaterialBlendMode::Alpha), BlendMode::Alpha);
    assert_eq!(
        blend_mode_for(MaterialBlendMode::Additive),
        BlendMode::Additive
    );
    assert_eq!(
        blend_mode_for(MaterialBlendMode::Multiply),
        BlendMode::Multiply
    );
    assert_eq!(
        BlendMode::from(MaterialBlendMode::Multiply),
        BlendMode::Multiply
    );

    let mut registry = MaterialRegistry::new();
    let alpha = material("alpha.mat");
    assert_eq!(alpha.blend_mode, MaterialBlendMode::Alpha);
    registry.register(alpha).expect("register alpha");
    assert_eq!(registry.blend_mode("alpha.mat"), Some(BlendMode::Alpha));
    let default_effect = registry
        .material_effect("alpha.mat")
        .expect("default effect");
    assert!(default_effect.is_default());
    assert_eq!(default_effect.blend_mode, BlendMode::Alpha);

    let mut fancy = material("fancy.mat");
    fancy.blend_mode = MaterialBlendMode::Multiply;
    fancy.render_flags = MaterialRenderFlags {
        hit_flash: 0.5,
        pixel_outline: true,
        outline_width_px: 3,
        dissolve: 0.25,
        water_ripple: 0.75,
        rim_light: 1.0,
        ..MaterialRenderFlags::default()
    };
    registry.register(fancy).expect("register fancy");
    assert_eq!(registry.blend_mode("fancy.mat"), Some(BlendMode::Multiply));
    let effect = registry.material_effect("fancy.mat").expect("fancy effect");
    assert_eq!(effect.blend_mode, BlendMode::Multiply);
    assert_eq!(effect.hit_flash, 0.5);
    assert!(effect.pixel_outline);
    assert_eq!(effect.outline_width_px, 3);
    assert_eq!(effect.dissolve, 0.25);
    assert_eq!(effect.water_ripple, 0.75);
    assert_eq!(effect.rim_light, 1.0);
    assert!(!effect.is_default());

    assert_eq!(
        registry.material_effect("fancy.mat").expect("repeat"),
        effect
    );
    assert_eq!(registry.blend_mode("missing.mat"), None);
    assert_eq!(registry.material_effect("missing.mat"), None);
}

#[test]
fn invalid_materials_are_rejected_without_mutating_registry() {
    let mut registry = MaterialRegistry::new();
    registry
        .register(material("valid.mat"))
        .expect("register valid");
    let hash = registry.content_hash();
    assert_eq!(registry.revision(), 1);

    let mut nan_uniform = material("bad.nan");
    nan_uniform
        .uniforms
        .insert("bad".to_string(), ShaderUniformValue::Float(f32::NAN));
    assert!(matches!(
        registry.register(nan_uniform.clone()),
        Err(MaterialRegistryError::InvalidMaterial(
            MaterialError::NonFiniteUniform(..)
        ))
    ));

    let mut dup_binding = material("bad.dup");
    dup_binding.blocks = vec![
        ShaderUniformBlock::new("A", 0, 0, BTreeMap::new()),
        ShaderUniformBlock::new("B", 0, 0, BTreeMap::new()),
    ];
    assert!(matches!(
        registry.register(dup_binding),
        Err(MaterialRegistryError::InvalidMaterial(
            MaterialError::DuplicateBlockBinding(..)
        ))
    ));

    let mut bad_texture = material("bad.tex");
    bad_texture
        .texture_slots
        .insert("albedo".to_string(), "../escape.png".to_string());
    assert!(matches!(
        registry.register(bad_texture),
        Err(MaterialRegistryError::InvalidMaterial(
            MaterialError::InvalidTexturePath(..)
        ))
    ));

    let bad_shader = MaterialAsset::new("bad.shader", "");
    assert!(matches!(
        registry.register(bad_shader),
        Err(MaterialRegistryError::InvalidMaterial(
            MaterialError::EmptyShaderRef
        ))
    ));

    let mut bad_replace = material("valid.mat");
    bad_replace.render_flags.emissive = f32::INFINITY;
    assert!(matches!(
        registry.replace(bad_replace),
        Err(MaterialRegistryError::InvalidMaterial(
            MaterialError::InvalidRenderFlag(..)
        ))
    ));

    assert_eq!(registry.ids(), vec!["valid.mat"]);
    assert_eq!(registry.revision(), 1);
    assert_eq!(registry.content_hash(), hash);
}

fn build_registry_in_order(ids: [&str; 3]) -> MaterialRegistry {
    let mut registry = MaterialRegistry::new();
    for id in ids {
        let mut asset = material(id);
        asset.blend_mode = match id {
            "c.mat" => MaterialBlendMode::Additive,
            "b.mat" => MaterialBlendMode::Multiply,
            _ => MaterialBlendMode::Alpha,
        };
        asset.uniforms.insert(
            "seed".to_string(),
            ShaderUniformValue::Vec3([1.0, 2.0, 3.0]),
        );
        registry.register(asset).expect("register deterministic");
    }
    registry
}

#[test]
fn repeated_runs_are_bit_deterministic_regardless_of_registration_order() {
    let reg_a = build_registry_in_order(["c.mat", "a.mat", "b.mat"]);
    let reg_b = build_registry_in_order(["b.mat", "c.mat", "a.mat"]);

    assert_eq!(reg_a.ids(), reg_b.ids());
    assert_eq!(reg_a.ids(), vec!["a.mat", "b.mat", "c.mat"]);
    assert_eq!(reg_a.revision(), reg_b.revision());
    assert_eq!(reg_a.revision(), 3);
    assert_eq!(reg_a.content_hash(), reg_b.content_hash());

    for (id_a, id_b) in reg_a.iter().zip(reg_b.iter()) {
        assert_eq!(id_a.0, id_b.0);
        assert_eq!(id_a.1, id_b.1);
        assert_eq!(id_a.1.content_hash(), id_b.1.content_hash());
        assert_eq!(
            id_a.1.to_canonical_toml().expect("toml a"),
            id_b.1.to_canonical_toml().expect("toml b")
        );
    }

    // A second run of the exact same sequence matches hashes and revisions.
    let rerun = build_registry_in_order(["c.mat", "a.mat", "b.mat"]);
    assert_eq!(rerun, reg_a);
    assert_eq!(rerun.content_hash(), reg_a.content_hash());
}

#[test]
fn toml_parsed_material_registers_and_packs_consistently() {
    let mut asset = packed_block_asset();
    asset.blend_mode = MaterialBlendMode::Additive;
    asset
        .texture_slots
        .insert("albedo".to_string(), "textures/packed.png".to_string());
    asset.uniforms.insert(
        "tint".to_string(),
        ShaderUniformValue::Color([0.25, 0.5, 0.75, 1.0]),
    );
    asset.render_flags = MaterialRenderFlags {
        double_sided: true,
        rim_light: 0.5,
        ..MaterialRenderFlags::default()
    };

    asset.canonicalize();
    let toml = asset.to_canonical_toml().expect("serialize asset");
    let parsed = parse_material_toml(&toml).expect("parse material toml");
    assert_eq!(parsed, asset);

    let mut registry = MaterialRegistry::new();
    registry.register(parsed.clone()).expect("register parsed");
    assert_eq!(registry.get("packed.mat"), Some(&parsed));
    assert_eq!(registry.blend_mode("packed.mat"), Some(BlendMode::Additive));
    assert_eq!(
        registry
            .material_effect("packed.mat")
            .expect("effect")
            .rim_light,
        0.5
    );

    let packed = registry
        .bind_block("packed.mat", "FrameUniforms")
        .expect("bind parsed block");
    assert_eq!(packed.binding.group, 2);
    assert_eq!(packed.binding.binding, 5);
    assert_eq!(packed.binding.byte_len, 112);
    assert_eq!(packed.lanes("e_vec3"), Some(&[3.0, 4.0, 5.0, 0.0]));
    assert_eq!(packed.lanes("g_color"), Some(&[0.1, 0.2, 0.3, 1.0]));

    // Roundtripping the canonical TOML again produces the same registry hash.
    let reparsed =
        parse_material_toml(&parsed.to_canonical_toml().expect("reserialize")).expect("reparse");
    let mut second = MaterialRegistry::new();
    second.register(reparsed).expect("register reparse");
    assert_eq!(second.content_hash(), registry.content_hash());
    assert_eq!(second.revision(), registry.revision());
}
