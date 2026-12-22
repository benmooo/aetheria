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
};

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
    let pad = max(inst.params.x, 1.5);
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

@fragment
fn fs_scene_mrt(v_in: VertexOut) -> FragMrtOut {
    let cov = eval_coverage(v_in);
    let alpha = cov * v_in.color.a;
    if (alpha <= 0.002) {
        discard;
    }
    let texel = textureSampleLevel(u_atlas_tex, u_atlas_samp, v_in.uv, 0.0);
    var rgb = v_in.color.rgb;
    if (v_in.kind == 5u) {
        rgb = texel.rgb * v_in.color.rgb;
    }
    var out: FragMrtOut;
    out.color = vec4<f32>(rgb, alpha);
    out.emissive = vec4<f32>(v_in.emissive.rgb * v_in.emissive.a * alpha, alpha);
    return out;
}

@fragment
fn fs_scene_mrt_normal(v_in: VertexOut) -> FragMrtNormalOut {
    let cov = eval_coverage(v_in);
    let alpha = cov * v_in.color.a;
    if (alpha <= 0.002) {
        discard;
    }
    let texel = textureSampleLevel(u_atlas_tex, u_atlas_samp, v_in.uv, 0.0);
    let norm_texel = textureSampleLevel(u_normal_tex, u_atlas_samp, v_in.uv, 0.0);
    var rgb = v_in.color.rgb;
    var normal_enc = vec3<f32>(0.5019608, 0.5019608, 1.0);
    if (v_in.kind == 5u) {
        rgb = texel.rgb * v_in.color.rgb;
        normal_enc = norm_texel.rgb;
    }
    var out: FragMrtNormalOut;
    out.color = vec4<f32>(rgb, alpha);
    out.emissive = vec4<f32>(v_in.emissive.rgb * v_in.emissive.a * alpha, alpha);
    out.normal = vec4<f32>(normal_enc, alpha);
    return out;
}

@fragment
fn fs_overlay(v_in: VertexOut) -> @location(0) vec4<f32> {
    let cov = eval_coverage(v_in);
    let alpha = cov * v_in.color.a;
    if (alpha <= 0.002) {
        discard;
    }
    return vec4<f32>(v_in.color.rgb, alpha);
}
