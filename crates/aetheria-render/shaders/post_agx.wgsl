// Post-processing composite: HDR + Bloom -> AgX / ACES Filmic / Reinhard / Linear
// + color grading + vignette + shake-modulated CA + scanlines + grain + screen transition.

struct PostFxUniform {
    curves: vec4<f32>,           // (exposure, bloom_intensity, vignette, chromatic_aberration)
    effects: vec4<f32>,          // (scanlines, film_grain, shake_mag, height_px)
    mode_pad: vec4<u32>,         // (tonemap_op, frame_index, transition_enabled, transition_kind)
    grading_params: vec4<f32>,   // (exposure_ev, contrast, saturation, transition_progress)
    grading_tint: vec4<f32>,     // (tint_r, tint_g, tint_b, 0.0)
    transition_color: vec4<f32>, // (r, g, b, a)
};

@group(0) @binding(0) var u_hdr_tex: texture_2d<f32>;
@group(0) @binding(1) var u_bloom_tex: texture_2d<f32>;
@group(0) @binding(2) var u_samp: sampler;
@group(0) @binding(3) var<uniform> u_fx: PostFxUniform;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    let p = pos[vid];
    var out: VsOut;
    out.clip_pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

fn agx_default_contrast_approx(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - 0.00232;
}

fn tonemap_agx(color_in: vec3<f32>) -> vec3<f32> {
    let agx_mat = mat3x3<f32>(
        vec3<f32>(0.84247906, 0.04232824, 0.04237565),
        vec3<f32>(0.0784336,  0.87846864, 0.0784336),
        vec3<f32>(0.07922375, 0.07916613, 0.87914297),
    );
    let agx_mat_inv = mat3x3<f32>(
        vec3<f32>( 1.1968790, -0.05289685, -0.05297163),
        vec3<f32>(-0.09802088, 1.15190313, -0.09804345),
        vec3<f32>(-0.09902974,-0.09896118,  1.15107368),
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;

    var c = max(agx_mat * max(color_in, vec3<f32>(0.0)), vec3<f32>(1e-10));
    c = clamp(log2(c), vec3<f32>(min_ev), vec3<f32>(max_ev));
    c = (c - vec3<f32>(min_ev)) / (max_ev - min_ev);
    c = agx_default_contrast_approx(c);
    c = agx_mat_inv * c;
    return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn tonemap_reinhard(x: vec3<f32>) -> vec3<f32> {
    return x / (vec3<f32>(1.0) + x);
}

fn hash12(p: vec2<f32>) -> f32 {
    let p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    let d = dot(p3, p3.yzx + vec3<f32>(33.33));
    return fract((p3.x + p3.y) * d);
}

fn apply_color_grading(rgb_in: vec3<f32>) -> vec3<f32> {
    let exposure_scale = exp2(u_fx.grading_params.x);
    let contrast = u_fx.grading_params.y;
    let saturation = u_fx.grading_params.z;
    var c = max(rgb_in, vec3<f32>(0.0)) * exposure_scale * u_fx.grading_tint.xyz;
    c = (c - vec3<f32>(0.5)) * contrast + vec3<f32>(0.5);
    let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    c = vec3<f32>(luma) + (c - vec3<f32>(luma)) * saturation;
    return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn eval_transition_alpha(uv: vec2<f32>) -> f32 {
    if (u_fx.mode_pad.z == 0u) {
        return 0.0;
    }
    let p = clamp(u_fx.grading_params.w, 0.0, 1.0);
    let base_alpha = clamp(u_fx.transition_color.a, 0.0, 1.0);
    if (p <= 0.0 || base_alpha <= 0.0) {
        return 0.0;
    }
    if (p >= 1.0) {
        return base_alpha;
    }
    let cu = clamp(uv.x, 0.0, 1.0);
    let cv = clamp(uv.y, 0.0, 1.0);
    let kind = u_fx.mode_pad.w;
    let softness = 0.04;
    var coverage = 0.0;
    if (kind == 0u) {
        coverage = p;
    } else if (kind == 1u) {
        let edge = p * (1.0 + softness);
        coverage = 1.0 - smoothstep(edge - softness, edge, cu);
    } else if (kind == 2u) {
        let edge = p * (1.0 + softness);
        coverage = 1.0 - smoothstep(edge - softness, edge, 1.0 - cu);
    } else {
        let dist = length(vec2<f32>(cu - 0.5, cv - 0.5));
        let radius = (1.0 - p) * 0.70710678;
        coverage = smoothstep(radius - softness, radius + softness, dist);
    }
    return clamp(coverage * base_alpha, 0.0, 1.0);
}

@fragment
fn fs_main(v_in: VsOut) -> @location(0) vec4<f32> {
    let centered = v_in.uv - vec2<f32>(0.5, 0.5);
    let ca = u_fx.curves.w * (1.0 + u_fx.effects.z * 0.25);
    let ca_off = centered * ca;

    var hdr = vec3<f32>(0.0);
    if (ca > 0.0001) {
        hdr.r = textureSampleLevel(u_hdr_tex, u_samp, v_in.uv + ca_off, 0.0).r;
        hdr.g = textureSampleLevel(u_hdr_tex, u_samp, v_in.uv, 0.0).g;
        hdr.b = textureSampleLevel(u_hdr_tex, u_samp, v_in.uv - ca_off, 0.0).b;
    } else {
        hdr = textureSampleLevel(u_hdr_tex, u_samp, v_in.uv, 0.0).rgb;
    }

    let bloom = textureSampleLevel(u_bloom_tex, u_samp, v_in.uv, 0.0).rgb;
    hdr = (hdr + bloom * u_fx.curves.y) * max(u_fx.curves.x, 0.0);

    var ldr: vec3<f32>;
    let op = u_fx.mode_pad.x;
    if (op == 0u) {
        ldr = tonemap_agx(hdr);
    } else if (op == 1u) {
        ldr = tonemap_aces(hdr);
    } else if (op == 2u) {
        ldr = tonemap_reinhard(hdr);
    } else {
        ldr = clamp(hdr, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // Post-tonemap color grading (exposure EV, tint, contrast, saturation).
    ldr = apply_color_grading(ldr);

    // Vignette.
    let vig_strength = u_fx.curves.z;
    if (vig_strength > 0.001) {
        let dist_sq = dot(centered, centered) * 2.2;
        ldr = ldr * clamp(1.0 - dist_sq * vig_strength, 0.25, 1.0);
    }

    // Subtle scanlines.
    let scan = u_fx.effects.x;
    if (scan > 0.001) {
        let wave = sin(v_in.uv.y * u_fx.effects.w * 3.14159265) * 0.5 + 0.5;
        ldr = ldr * (1.0 - scan * wave);
    }

    // Deterministic pixel grain.
    let grain_amp = u_fx.effects.y;
    if (grain_amp > 0.001) {
        let seed_pt = v_in.clip_pos.xy + vec2<f32>(f32(u_fx.mode_pad.y % 64u) * 17.0, 0.0);
        let n = (hash12(seed_pt) - 0.5) * 2.0;
        ldr = clamp(ldr + vec3<f32>(n * grain_amp), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // Screen transition overlay (Fade / WipeLeft / WipeRight / Iris).
    let t_alpha = eval_transition_alpha(v_in.uv);
    if (t_alpha > 0.0) {
        let t_rgb = clamp(u_fx.transition_color.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        ldr = mix(ldr, t_rgb, t_alpha);
    }

    return vec4<f32>(ldr, 1.0);
}
