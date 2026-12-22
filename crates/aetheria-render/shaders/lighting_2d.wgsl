// Analytical 2D SDF soft-shadow lighting pass over HDR scene + EmissiveMask.

struct CameraUniform {
    bounds: vec4<f32>,
    viewport_px: vec4<f32>,
    shake_zoom_time: vec4<f32>,
};

struct LightingUniform {
    ambient: vec4<f32>,     // (r, g, b, ambient_intensity)
    counts: vec4<u32>,      // (light_count, occluder_count, shadow_steps, normal_enabled)
    params: vec4<f32>,      // (shadow_softness, gi_bounce, 0, 0)
};

struct GpuLight2D {
    pos_radius: vec4<f32>,  // (x, y, radius, falloff)
    color_int: vec4<f32>,   // (r, g, b, intensity)
    dir_cone: vec4<f32>,    // (dir_x, dir_y, cos_half_angle, casts_shadows_flag)
};

struct GpuOccluder2D {
    aabb: vec4<f32>,        // (min_x, min_y, max_x, max_y)
};

@group(0) @binding(0) var<uniform> u_cam: CameraUniform;
@group(0) @binding(1) var<uniform> u_light_cfg: LightingUniform;
@group(0) @binding(2) var u_scene_tex: texture_2d<f32>;
@group(0) @binding(3) var u_emissive_tex: texture_2d<f32>;
@group(0) @binding(4) var u_samp: sampler;
@group(0) @binding(5) var<storage, read> b_lights: array<GpuLight2D>;
@group(0) @binding(6) var<storage, read> b_occluders: array<GpuOccluder2D>;
@group(0) @binding(7) var u_normal_tex: texture_2d<f32>;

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

fn sd_box_aabb(p: vec2<f32>, aabb: vec4<f32>) -> f32 {
    let center = (aabb.xy + aabb.zw) * 0.5;
    let half_ext = (aabb.zw - aabb.xy) * 0.5;
    let q = abs(p - center) - half_ext;
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0);
}

fn scene_sdf(p: vec2<f32>, occluder_count: u32) -> f32 {
    var d = 1e5;
    for (var i = 0u; i < occluder_count; i = i + 1u) {
        d = min(d, sd_box_aabb(p, b_occluders[i].aabb));
    }
    return d;
}

fn soft_shadow(ro: vec2<f32>, rd: vec2<f32>, max_dist: f32, k: f32, occ_count: u32, steps: u32) -> f32 {
    if (occ_count == 0u || max_dist <= 1.0) {
        return 1.0;
    }
    var res = 1.0;
    var t = 2.0;
    for (var i = 0u; i < steps; i = i + 1u) {
        if (t >= max_dist) {
            break;
        }
        let h = scene_sdf(ro + rd * t, occ_count);
        if (h < 0.001) {
            return 0.08;
        }
        res = min(res, k * h / t);
        t = t + clamp(h, 2.0, 18.0);
    }
    return clamp(res, 0.08, 1.0);
}

@fragment
fn fs_main(v_in: VsOut) -> @location(0) vec4<f32> {
    let albedo = textureSampleLevel(u_scene_tex, u_samp, v_in.uv, 0.0);
    let emissive = textureSampleLevel(u_emissive_tex, u_samp, v_in.uv, 0.0);
    let normal_enc = textureSampleLevel(u_normal_tex, u_samp, v_in.uv, 0.0).rgb;
    var normal = normal_enc * 2.0 - vec3<f32>(1.0, 1.0, 1.0);
    let n_len = length(normal);
    if (n_len < 1e-4) {
        normal = vec3<f32>(0.0, 0.0, 1.0);
    } else {
        normal = normal / n_len;
    }
    let use_normals = u_light_cfg.counts.w != 0u;
    let world = mix(u_cam.bounds.xy, u_cam.bounds.zw, v_in.uv);

    var light_accum = u_light_cfg.ambient.rgb * u_light_cfg.ambient.a;
    var spec_accum = vec3<f32>(0.0, 0.0, 0.0);
    let light_count = u_light_cfg.counts.x;
    let occ_count = u_light_cfg.counts.y;
    let steps = max(u_light_cfg.counts.z, 8u);
    let k = max(u_light_cfg.params.x, 2.0);
    let gi_bounce = u_light_cfg.params.y;
    let view_dir = vec3<f32>(0.0, 0.0, 1.0);

    for (var i = 0u; i < light_count; i = i + 1u) {
        let l = b_lights[i];
        let to_l = l.pos_radius.xy - world;
        let dist = length(to_l);
        let radius = max(l.pos_radius.z, 1.0);
        if (dist >= radius) {
            continue;
        }
        let norm = 1.0 - dist / radius;
        var atten = pow(max(norm, 0.0), max(l.pos_radius.w, 1.0));

        // Optional spot cone attenuation when cos_half_angle > -0.99.
        if (l.dir_cone.z > -0.99 && dist > 1e-3) {
            let l_dir = -to_l / dist;
            let cone = dot(l_dir, normalize(l.dir_cone.xy));
            atten = atten * smoothstep(l.dir_cone.z, min(l.dir_cone.z + 0.18, 1.0), cone);
        }

        var vis = 1.0;
        if (l.dir_cone.w > 0.5 && dist > 1.0 && occ_count > 0u) {
            vis = soft_shadow(world, to_l / dist, dist - 2.0, k, occ_count, steps);
        }

        // Subtle indirect bounce lifts shadowed recesses slightly.
        let bounce = gi_bounce * atten * (1.0 - vis) * 0.25;
        if (use_normals) {
            // Tangent-space 2D normal-mapped diffuse + Blinn-Phong specular (+Y up normal).
            let l_dir3 = normalize(vec3<f32>(to_l.x, -to_l.y, 48.0));
            let ndotl = max(dot(normal, l_dir3), 0.0);
            let half_dir = normalize(l_dir3 + view_dir);
            let spec = pow(max(dot(normal, half_dir), 0.0), 24.0) * 0.28;
            light_accum = light_accum + l.color_int.rgb * (l.color_int.a * (atten * vis * ndotl + bounce));
            spec_accum = spec_accum + l.color_int.rgb * (l.color_int.a * atten * vis * spec);
        } else {
            // Exact legacy SDF-only lighting path (zero regression when normal maps are absent).
            light_accum = light_accum + l.color_int.rgb * (l.color_int.a * (atten * vis + bounce));
        }
    }

    let lit = albedo.rgb * light_accum + spec_accum + emissive.rgb;
    return vec4<f32>(lit, albedo.a);
}
