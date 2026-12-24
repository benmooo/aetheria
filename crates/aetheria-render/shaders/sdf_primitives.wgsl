// Unified instanced Uber-SDF shader (MRT: HDR color + EmissiveMask + optional Normal2D).
// Supports 8 analytical/atlas primitives with uniform-control-flow `fwidth` AA,
// 5x7 bitmap glyph atlas sampling, and median-of-3 MSDF reconstruction.

struct CameraUniform {
    bounds: vec4<f32>,          // (min_x, min_y, max_x, max_y)
    viewport_px: vec4<f32>,     // (width, height, 1/width, 1/height)
    shake_zoom_time: vec4<f32>, // (shake_x, shake_y, zoom, frame_index)
};

@group(0) @binding(0) var<uniform> u_cam: CameraUniform;
@group(0) @binding(1) var u_atlas_tex: texture_2d<f32>;
@group(0) @binding(2) var u_atlas_samp: sampler;
@group(0) @binding(3) var u_normal_tex: texture_2d<f32>;
@group(0) @binding(4) var u_msdf_tex: texture_2d<f32>;
@group(0) @binding(5) var u_msdf_samp: sampler;

struct InstanceIn {
    @location(0) center_half: vec4<f32>,
    @location(1) geom: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) emissive: vec4<f32>,
    @location(4) uv_rect: vec4<f32>,
    @location(5) params: vec4<f32>,
    @location(6) kind_meta: vec4<u32>,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec2<f32>,
    @location(1) local_pos: vec2<f32>,
    @location(2) half_size: vec2<f32>,
    @location(3) geom: vec4<f32>,
    @location(4) color: vec4<f32>,
    @location(5) emissive: vec4<f32>,
    @location(6) uv: vec2<f32>,
    @location(7) params: vec4<f32>,
    @location(8) @interpolate(flat) kind: u32,
    @location(9) @interpolate(flat) flags: u32,
    @location(10) @interpolate(flat) fx_params: u32,
    @location(11) @interpolate(flat) uv_rect: vec4<f32>,
};

struct EffectResult {
    rgb: vec3<f32>,
    alpha: f32,
    emissive: vec3<f32>,
};

const FX_HIT_FLASH: u32 = 1u;
const FX_PIXEL_OUTLINE: u32 = 2u;
const FX_NOISE_DISSOLVE: u32 = 4u;
const FX_WATER_RIPPLE: u32 = 8u;
const FX_RIM_LIGHT: u32 = 16u;
const BLEND_MODE_SHIFT: u32 = 8u;
const BLEND_MODE_MASK: u32 = 3u;
const BLEND_MULTIPLY: u32 = 2u;
const OUTLINE_PX_SHIFT: u32 = 16u;
const OUTLINE_PX_MASK: u32 = 255u;

struct FragMrtOut {
    @location(0) color: vec4<f32>,
    @location(1) emissive: vec4<f32>,
};

struct FragMrtNormalOut {
    @location(0) color: vec4<f32>,
    @location(1) emissive: vec4<f32>,
    @location(2) normal: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: InstanceIn) -> VertexOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let corner = corners[vid];
    let has_outline = (inst.kind_meta.z & FX_PIXEL_OUTLINE) != 0u;
    let raw_outline = (inst.kind_meta.z >> OUTLINE_PX_SHIFT) & OUTLINE_PX_MASK;
    let outline_pad = select(0.0, select(1.0, f32(raw_outline), raw_outline > 0u), has_outline);
    let pad = max(inst.params.x, 1.5) + outline_pad;
    let half_ext = inst.center_half.zw + vec2<f32>(pad, pad);
    let world = inst.center_half.xy + corner * half_ext;

    let min_b = u_cam.bounds.xy;
    let size_b = max(u_cam.bounds.zw - min_b, vec2<f32>(1e-4, 1e-4));
    let nx = ((world.x - min_b.x) / size_b.x) * 2.0 - 1.0;
    let ny = 1.0 - ((world.y - min_b.y) / size_b.y) * 2.0;

    let uv01 = corner * 0.5 + vec2<f32>(0.5, 0.5);
    let uv = mix(inst.uv_rect.xy, inst.uv_rect.zw, uv01);

    var out: VertexOut;
    out.clip_pos = vec4<f32>(nx, ny, 0.0, 1.0);
    out.world_pos = world;
    out.local_pos = corner * half_ext;
    out.half_size = inst.center_half.zw;
    out.geom = inst.geom;
    out.color = inst.color;
    out.emissive = inst.emissive;
    out.uv = uv;
    out.params = inst.params;
    out.kind = inst.kind_meta.x;
    out.flags = inst.kind_meta.z;
    out.fx_params = inst.kind_meta.w;
    out.uv_rect = inst.uv_rect;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let denom = max(dot(ba, ba), 1e-5);
    let h = clamp(dot(pa, ba) / denom, 0.0, 1.0);
    return length(pa - ba * h);
}

fn median3(r: f32, g: f32, b: f32) -> f32 {
    return max(min(r, g), min(max(r, g), b));
}

fn eval_coverage(v_in: VertexOut) -> f32 {
    let stroke_w = max(v_in.params.x, 0.5);
    let radius = v_in.params.y;
    let is_stroked = v_in.params.z > 0.5;
    let texel = textureSampleLevel(u_atlas_tex, u_atlas_samp, v_in.uv, 0.0);
    let msdf_texel = textureSampleLevel(u_msdf_tex, u_msdf_samp, v_in.uv, 0.0);
    // Compute derivatives unconditionally in uniform control flow for Naga/WGSL validity.
    let aa_x = abs(dpdx(v_in.world_pos.x)) + abs(dpdy(v_in.world_pos.x));
    let aa_y = abs(dpdx(v_in.world_pos.y)) + abs(dpdy(v_in.world_pos.y));
    let aa = max(max(aa_x, aa_y) * 0.75, 0.35);
    let uv_deriv = max(fwidth(v_in.uv), vec2<f32>(1e-5, 1e-5));

    if (v_in.kind == 0u || v_in.kind == 1u) {
        let r = select(0.0, radius, v_in.kind == 1u);
        let d = sd_rounded_box(v_in.local_pos, v_in.half_size, r);
        if (is_stroked) {
            return 1.0 - smoothstep(-aa, aa, abs(d) - stroke_w * 0.5);
        }
        return 1.0 - smoothstep(-aa, aa, d);
    }

    if (v_in.kind == 2u) {
        let d = length(v_in.local_pos) - max(v_in.geom.z, 0.25);
        if (is_stroked) {
            return 1.0 - smoothstep(-aa, aa, abs(d) - stroke_w * 0.5);
        }
        return 1.0 - smoothstep(-aa, aa, d);
    }

    if (v_in.kind == 3u) {
        let d = sd_segment(v_in.world_pos, v_in.geom.xy, v_in.geom.zw) - stroke_w * 0.5;
        return 1.0 - smoothstep(-aa, aa, d);
    }

    if (v_in.kind == 4u) {
        let a = v_in.geom.xy;
        let b = v_in.geom.zw;
        let d_shaft = sd_segment(v_in.world_pos, a, b) - stroke_w * 0.5;
        let dir = b - a;
        let len = length(dir);
        var d = d_shaft;
        if (len > 1e-3) {
            let n = dir / len;
            let perp = vec2<f32>(-n.y, n.x);
            let head = min(len * 0.45, max(stroke_w * 3.0, 3.0));
            let wing1 = b - n * head + perp * (head * 0.55);
            let wing2 = b - n * head - perp * (head * 0.55);
            let d1 = sd_segment(v_in.world_pos, b, wing1) - stroke_w * 0.5;
            let d2 = sd_segment(v_in.world_pos, b, wing2) - stroke_w * 0.5;
            d = min(d, min(d1, d2));
        }
        return 1.0 - smoothstep(-aa, aa, d);
    }

    if (v_in.kind == 5u || v_in.kind == 6u) {
        return texel.a;
    }

    if (v_in.kind == 7u) {
        // Multi-channel SDF median-of-3 reconstruction with screenPxRange anti-aliasing.
        let sd = median3(msdf_texel.r, msdf_texel.g, msdf_texel.b);
        let px_range = max(v_in.params.w, 1.0);
        let tex_size = max(vec2<f32>(textureDimensions(u_msdf_tex, 0)), vec2<f32>(1.0, 1.0));
        let unit_range = vec2<f32>(px_range, px_range) / tex_size;
        let screen_tex_size = vec2<f32>(1.0, 1.0) / uv_deriv;
        let screen_px_range = max(0.5 * dot(unit_range, screen_tex_size), 1.0);
        let screen_px_dist = screen_px_range * (sd - 0.5);
        return clamp(screen_px_dist + 0.5, 0.0, 1.0);
    }

    return 0.0;
}

fn unpack_fx_byte(packed: u32, shift: u32) -> f32 {
    return f32((packed >> shift) & 0xFFu) / 255.0;
}

fn hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let r = q + dot(q, q + vec2<f32>(45.32, 45.32));
    return fract(r.x * r.y);
}

fn value_noise_2d(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn apply_material_effects(
    v_in: VertexOut,
    rgb_in: vec3<f32>,
    alpha_in: f32,
    emissive_in: vec3<f32>,
) -> EffectResult {
    var res: EffectResult;
    res.rgb = rgb_in;
    res.alpha = alpha_in;
    res.emissive = emissive_in;

    // Zero-overhead fast path: exact default visuals when no flags/params are set.
    if (v_in.flags == 0u && v_in.fx_params == 0u) {
        return res;
    }

    let do_flash = (v_in.flags & FX_HIT_FLASH) != 0u;
    let do_outline = (v_in.flags & FX_PIXEL_OUTLINE) != 0u;
    let do_dissolve = (v_in.flags & FX_NOISE_DISSOLVE) != 0u;
    let do_ripple = (v_in.flags & FX_WATER_RIPPLE) != 0u;
    let do_rim = (v_in.flags & FX_RIM_LIGHT) != 0u;
    let blend_mode = (v_in.flags >> BLEND_MODE_SHIFT) & BLEND_MODE_MASK;
    let raw_outline_px = (v_in.flags >> OUTLINE_PX_SHIFT) & OUTLINE_PX_MASK;
    let outline_px = select(1.0, f32(raw_outline_px), raw_outline_px > 0u);

    // 1. Water ripple / refraction wave (UV distortion for sprites + subtle caustic sheen).
    if (do_ripple) {
        let ripple_amp = unpack_fx_byte(v_in.fx_params, 16u);
        let t = u_cam.shake_zoom_time.w * 0.08;
        if (v_in.kind == 5u) {
            let uv_size = max(v_in.uv_rect.zw - v_in.uv_rect.xy, vec2<f32>(1e-4, 1e-4));
            let wave = vec2<f32>(
                sin(v_in.uv.y * 28.0 + t * 2.1) * 0.025 * ripple_amp,
                cos(v_in.uv.x * 22.0 + t * 1.7) * 0.018 * ripple_amp,
            ) * uv_size;
            let dist_uv = clamp(v_in.uv + wave, v_in.uv_rect.xy, v_in.uv_rect.zw);
            let rtex = textureSampleLevel(u_atlas_tex, u_atlas_samp, dist_uv, 0.0);
            res.rgb = rtex.rgb * v_in.color.rgb;
            res.alpha = rtex.a * v_in.color.a;
        }
        let caustic = (0.5 + 0.5 * sin(v_in.world_pos.x * 0.35 + t) * cos(v_in.world_pos.y * 0.25 - t * 0.8)) * 0.25 * ripple_amp;
        res.rgb = res.rgb + vec3<f32>(0.45, 0.85, 1.0) * caustic;
    }

    // 2. Pixel outline around transparent sprite edges or analytical SDF borders.
    if (do_outline && res.alpha < 0.08) {
        if (v_in.kind == 5u) {
            let tex_dims = max(vec2<f32>(textureDimensions(u_atlas_tex, 0)), vec2<f32>(1.0, 1.0));
            let step_uv = vec2<f32>(outline_px, outline_px) / tex_dims;
            let a_l = textureSampleLevel(u_atlas_tex, u_atlas_samp, clamp(v_in.uv + vec2<f32>(-step_uv.x, 0.0), v_in.uv_rect.xy, v_in.uv_rect.zw), 0.0).a;
            let a_r = textureSampleLevel(u_atlas_tex, u_atlas_samp, clamp(v_in.uv + vec2<f32>( step_uv.x, 0.0), v_in.uv_rect.xy, v_in.uv_rect.zw), 0.0).a;
            let a_u = textureSampleLevel(u_atlas_tex, u_atlas_samp, clamp(v_in.uv + vec2<f32>(0.0, -step_uv.y), v_in.uv_rect.xy, v_in.uv_rect.zw), 0.0).a;
            let a_d = textureSampleLevel(u_atlas_tex, u_atlas_samp, clamp(v_in.uv + vec2<f32>(0.0,  step_uv.y), v_in.uv_rect.xy, v_in.uv_rect.zw), 0.0).a;
            let max_n = max(max(a_l, a_r), max(a_u, a_d));
            if (max_n > 0.25) {
                res.rgb = vec3<f32>(0.08, 0.06, 0.12);
                res.alpha = v_in.color.a;
            }
        } else if (v_in.kind == 0u || v_in.kind == 1u) {
            let r = select(0.0, v_in.params.y, v_in.kind == 1u);
            let d = sd_rounded_box(v_in.local_pos, v_in.half_size, r);
            if (d > 0.0 && d <= outline_px) {
                res.rgb = vec3<f32>(0.08, 0.06, 0.12);
                res.alpha = v_in.color.a;
            }
        } else if (v_in.kind == 2u) {
            let d = length(v_in.local_pos) - max(v_in.geom.z, 0.25);
            if (d > 0.0 && d <= outline_px) {
                res.rgb = vec3<f32>(0.08, 0.06, 0.12);
                res.alpha = v_in.color.a;
            }
        }
    }

    // 3. Procedural value-noise dissolve with glowing burn edge.
    if (do_dissolve && res.alpha > 0.002) {
        let threshold = unpack_fx_byte(v_in.fx_params, 8u);
        let n = value_noise_2d(v_in.local_pos * 0.35 + v_in.geom.xy * 0.05);
        if (n < threshold) {
            res.alpha = 0.0;
            res.emissive = vec3<f32>(0.0, 0.0, 0.0);
            return res;
        }
        let edge_w = 0.12;
        if (n < threshold + edge_w) {
            let edge_t = smoothstep(threshold, threshold + edge_w, n);
            let burn_col = vec3<f32>(1.0, 0.55, 0.12) * 1.8;
            res.rgb = mix(burn_col, res.rgb, edge_t);
            res.emissive = res.emissive + burn_col * (1.0 - edge_t);
        }
    }

    // 4. Directional / edge rim lighting.
    if (do_rim && res.alpha > 0.002) {
        let rim_int = unpack_fx_byte(v_in.fx_params, 24u);
        let norm_p = abs(v_in.local_pos) / max(v_in.half_size, vec2<f32>(1e-4, 1e-4));
        let edge_dist = max(norm_p.x, norm_p.y);
        let rim = smoothstep(0.55, 1.0, edge_dist) * rim_int;
        let rim_col = vec3<f32>(0.75, 0.90, 1.0) * rim * 0.85;
        res.rgb = res.rgb + rim_col;
        res.emissive = res.emissive + rim_col * 0.5;
    }

    // 5. Hit flash (blend toward pure white + emissive boost).
    if (do_flash && res.alpha > 0.002) {
        let flash = unpack_fx_byte(v_in.fx_params, 0u);
        res.rgb = mix(res.rgb, vec3<f32>(1.0, 1.0, 1.0), flash);
        res.emissive = res.emissive + vec3<f32>(1.0, 1.0, 1.0) * (flash * 0.75);
    }

    // 6. Straight-alpha Multiply blend preparation (`dst * mix(1, src, alpha)`).
    if (blend_mode == BLEND_MULTIPLY) {
        res.rgb = mix(vec3<f32>(1.0, 1.0, 1.0), res.rgb, res.alpha);
    }

    return res;
}

@fragment
fn fs_scene_mrt(v_in: VertexOut) -> FragMrtOut {
    let cov = eval_coverage(v_in);
    let base_alpha = cov * v_in.color.a;
    let texel = textureSampleLevel(u_atlas_tex, u_atlas_samp, v_in.uv, 0.0);
    var rgb = v_in.color.rgb;
    if (v_in.kind == 5u) {
        rgb = texel.rgb * v_in.color.rgb;
    }
    let fx = apply_material_effects(v_in, rgb, base_alpha, v_in.emissive.rgb * v_in.emissive.a);
    if (fx.alpha <= 0.002) {
        discard;
    }
    var out: FragMrtOut;
    out.color = vec4<f32>(fx.rgb, fx.alpha);
    out.emissive = vec4<f32>(fx.emissive * fx.alpha, fx.alpha);
    return out;
}

@fragment
fn fs_scene_mrt_normal(v_in: VertexOut) -> FragMrtNormalOut {
    let cov = eval_coverage(v_in);
    let base_alpha = cov * v_in.color.a;
    let texel = textureSampleLevel(u_atlas_tex, u_atlas_samp, v_in.uv, 0.0);
    let norm_texel = textureSampleLevel(u_normal_tex, u_atlas_samp, v_in.uv, 0.0);
    var rgb = v_in.color.rgb;
    var normal_enc = vec3<f32>(0.5019608, 0.5019608, 1.0);
    if (v_in.kind == 5u) {
        rgb = texel.rgb * v_in.color.rgb;
        normal_enc = norm_texel.rgb;
    }
    let fx = apply_material_effects(v_in, rgb, base_alpha, v_in.emissive.rgb * v_in.emissive.a);
    if (fx.alpha <= 0.002) {
        discard;
    }
    var out: FragMrtNormalOut;
    out.color = vec4<f32>(fx.rgb, fx.alpha);
    out.emissive = vec4<f32>(fx.emissive * fx.alpha, fx.alpha);
    out.normal = vec4<f32>(normal_enc, fx.alpha);
    return out;
}

@fragment
fn fs_overlay(v_in: VertexOut) -> @location(0) vec4<f32> {
    let cov = eval_coverage(v_in);
    let base_alpha = cov * v_in.color.a;
    let fx = apply_material_effects(v_in, v_in.color.rgb, base_alpha, vec3<f32>(0.0, 0.0, 0.0));
    if (fx.alpha <= 0.002) {
        discard;
    }
    return vec4<f32>(fx.rgb, fx.alpha);
}
