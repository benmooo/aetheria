//! Normal-mapped 2D point-light diffuse/specular evaluation with CPU/WGSL parity.

use aetheria_math::{canonicalize_f32, hypot_f32, powf_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::scene::SceneLight2D;

/// Default Blinn-Phong specular exponent matching `lighting_2d.wgsl`.
pub const DEFAULT_NORMAL2D_SHININESS: f32 = 24.0;
/// Maximum lights supported in [`NORMAL2D_PARITY_WGSL`] uniform arrays.
pub const MAX_NORMAL2D_LIGHTS: usize = 32;

/// 2D point light with explicit Z height and specular strength for Normal2D shading.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NormalPointLight2D {
    /// World-space 2D coordinates `[x, y]` (Y-down).
    pub position: [f32; 2],
    /// Light Z height above the 2D sprite plane (`>= 1.0`).
    pub height: f32,
    /// Linear RGB light color.
    pub color: [f32; 3],
    /// Radiant intensity multiplier (`>= 0.0`).
    pub intensity: f32,
    /// Maximum attenuation radius in world units (`>= 1.0`).
    pub radius: f32,
    /// Blinn-Phong specular highlight multiplier (`>= 0.0`).
    pub specular_strength: f32,
}

impl Default for NormalPointLight2D {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0],
            height: 48.0,
            color: [1.0, 1.0, 1.0],
            intensity: 1.0,
            radius: 160.0,
            specular_strength: 0.28,
        }
    }
}

impl NormalPointLight2D {
    /// Creates a new [`NormalPointLight2D`] with finite, canonicalized parameters.
    #[must_use]
    pub fn new(
        position: [f32; 2],
        height: f32,
        color: [f32; 3],
        intensity: f32,
        radius: f32,
        specular_strength: f32,
    ) -> Self {
        Self {
            position: [
                sanitize_finite(position[0], 0.0),
                sanitize_finite(position[1], 0.0),
            ],
            height: sanitize_finite(height, 48.0).max(1.0),
            color: [
                sanitize_finite(color[0], 0.0).max(0.0),
                sanitize_finite(color[1], 0.0).max(0.0),
                sanitize_finite(color[2], 0.0).max(0.0),
            ],
            intensity: sanitize_finite(intensity, 0.0).max(0.0),
            radius: sanitize_finite(radius, 1.0).max(1.0),
            specular_strength: sanitize_finite(specular_strength, 0.0).max(0.0),
        }
    }

    /// Converts to GPU-aligned [`GpuNormalPointLight2D`] (48 bytes).
    #[must_use]
    pub fn to_gpu(&self) -> GpuNormalPointLight2D {
        let s = Self::new(
            self.position,
            self.height,
            self.color,
            self.intensity,
            self.radius,
            self.specular_strength,
        );
        GpuNormalPointLight2D {
            pos_height_radius: [s.position[0], s.position[1], s.height, s.radius],
            color_intensity: [s.color[0], s.color[1], s.color[2], s.intensity],
            spec_pad: [s.specular_strength, 0.0, 0.0, 0.0],
        }
    }

    /// Converts to an omnidirectional [`SceneLight2D`] for the main scene light list.
    #[must_use]
    pub fn to_scene_light(&self, casts_shadows: bool) -> SceneLight2D {
        SceneLight2D::point(
            self.position[0],
            self.position[1],
            self.radius.max(1.0),
            self.color,
            self.intensity.max(0.0),
            casts_shadows,
        )
    }
}

/// 16-byte aligned GPU representation of [`NormalPointLight2D`] (48 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct GpuNormalPointLight2D {
    /// `(pos_x, pos_y, height, radius)`.
    pub pos_height_radius: [f32; 4],
    /// `(r, g, b, intensity)`.
    pub color_intensity: [f32; 4],
    /// `(specular_strength, 0, 0, 0)`.
    pub spec_pad: [f32; 4],
}

/// Diffuse and specular terms produced by evaluating a [`NormalPointLight2D`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NormalLightEval {
    /// Diffuse irradiance contribution `[r, g, b]`.
    pub diffuse: [f32; 3],
    /// Blinn-Phong specular highlight contribution `[r, g, b]`.
    pub specular: [f32; 3],
    /// Smooth quadratic radial attenuation in `[0.0, 1.0]`.
    pub attenuation: f32,
    /// Clamped `max(dot(N, L), 0.0)` factor.
    pub ndotl: f32,
}

/// Normalizes a 3D vector, falling back to `+Z` `(0, 0, 1)` when near zero or non-finite.
#[must_use]
pub fn normalize_normal3(n: [f32; 3]) -> [f32; 3] {
    if !n[0].is_finite() || !n[1].is_finite() || !n[2].is_finite() {
        return [0.0, 0.0, 1.0];
    }
    let len_sq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
    if len_sq < 1e-8 {
        return [0.0, 0.0, 1.0];
    }
    let inv = 1.0 / len_sq.sqrt();
    [
        canonicalize_f32(n[0] * inv),
        canonicalize_f32(n[1] * inv),
        canonicalize_f32(n[2] * inv),
    ]
}

/// Encodes a tangent-space normal `[-1, 1]^3` into `Rgba8Unorm` `[r, g, b, 255]`.
#[must_use]
pub fn encode_normal_rgba8(normal: [f32; 3]) -> [u8; 4] {
    let n = normalize_normal3(normal);
    let q = |v: f32| -> u8 { ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8 };
    [q(n[0]), q(n[1]), q(n[2]), 255]
}

/// Decodes an `Rgba8Unorm` tangent-space normal texel into a normalized `[f32; 3]`.
#[must_use]
pub fn decode_normal_rgba8(rgba: [u8; 4]) -> [f32; 3] {
    let nx = (rgba[0] as f32 / 255.0) * 2.0 - 1.0;
    let ny = (rgba[1] as f32 / 255.0) * 2.0 - 1.0;
    let nz = (rgba[2] as f32 / 255.0) * 2.0 - 1.0;
    normalize_normal3([nx, ny, nz])
}

/// Evaluates diffuse + Blinn-Phong specular lighting for one [`NormalPointLight2D`]
/// at Y-down `world_pos` with tangent-space `+Y`-up `normal`.
#[must_use]
pub fn evaluate_normal_point_light(
    light: &NormalPointLight2D,
    world_pos: [f32; 2],
    normal: [f32; 3],
    shininess: f32,
) -> NormalLightEval {
    if !world_pos[0].is_finite() || !world_pos[1].is_finite() {
        return NormalLightEval::default();
    }
    let lx = sanitize_finite(light.position[0], 0.0);
    let ly = sanitize_finite(light.position[1], 0.0);
    let height = sanitize_finite(light.height, 48.0).max(1.0);
    let radius = sanitize_finite(light.radius, 1.0).max(1.0);
    let intensity = sanitize_pos(light.intensity);
    let spec_strength = sanitize_pos(light.specular_strength);
    let exp = sanitize_finite(shininess, DEFAULT_NORMAL2D_SHININESS).max(1.0);
    let (dx, dy) = (lx - world_pos[0], ly - world_pos[1]);
    let dist = hypot_f32(dx, dy);
    if !dist.is_finite() || dist >= radius || intensity <= 0.0 {
        return NormalLightEval::default();
    }
    let atten = {
        let l = (1.0 - dist / radius).clamp(0.0, 1.0);
        l * l
    };
    let n = normalize_normal3(normal);
    let l_dir = normalize_normal3([dx, -dy, height]);
    let ndotl = (n[0] * l_dir[0] + n[1] * l_dir[1] + n[2] * l_dir[2]).max(0.0);
    let half_dir = normalize_normal3([l_dir[0], l_dir[1], l_dir[2] + 1.0]);
    let ndoth = (n[0] * half_dir[0] + n[1] * half_dir[1] + n[2] * half_dir[2]).max(0.0);
    let spec = powf_f32(ndoth, exp) * spec_strength;
    let (diff_scale, spec_scale) = (intensity * atten * ndotl, intensity * atten * spec);
    let (lr, lg, lb) = (
        sanitize_pos(light.color[0]),
        sanitize_pos(light.color[1]),
        sanitize_pos(light.color[2]),
    );

    NormalLightEval {
        diffuse: [
            canonicalize_f32(lr * diff_scale),
            canonicalize_f32(lg * diff_scale),
            canonicalize_f32(lb * diff_scale),
        ],
        specular: [
            canonicalize_f32(lr * spec_scale),
            canonicalize_f32(lg * spec_scale),
            canonicalize_f32(lb * spec_scale),
        ],
        attenuation: canonicalize_f32(atten),
        ndotl: canonicalize_f32(ndotl),
    }
}

/// Evaluates combined ambient + diffuse + specular Normal2D shading for a surface texel.
#[must_use]
pub fn evaluate_normal_lighting(
    lights: &[NormalPointLight2D],
    world_pos: [f32; 2],
    normal: [f32; 3],
    albedo: [f32; 3],
    ambient: [f32; 3],
    shininess: f32,
) -> [f32; 3] {
    let mut diff = [
        sanitize_pos(ambient[0]),
        sanitize_pos(ambient[1]),
        sanitize_pos(ambient[2]),
    ];
    let mut spec = [0.0f32; 3];
    for light in lights {
        let ev = evaluate_normal_point_light(light, world_pos, normal, shininess);
        for i in 0..3 {
            diff[i] += ev.diffuse[i];
            spec[i] += ev.specular[i];
        }
    }
    [
        canonicalize_f32(sanitize_pos(albedo[0]) * diff[0] + spec[0]),
        canonicalize_f32(sanitize_pos(albedo[1]) * diff[1] + spec[1]),
        canonicalize_f32(sanitize_pos(albedo[2]) * diff[2] + spec[2]),
    ]
}

/// Evaluates an entire `width * height` RGBA8 albedo + normal buffer into clamped RGBA8 output
/// for deterministic software/GPU parity comparison against [`NORMAL2D_PARITY_WGSL`].
#[must_use]
pub fn evaluate_normal_lighting_rgba8(
    width: u32,
    height: u32,
    albedo_rgba8: &[u8],
    normals_rgba8: &[u8],
    lights: &[NormalPointLight2D],
    ambient: [f32; 3],
    shininess: f32,
) -> Vec<u8> {
    let mut out = vec![0u8; (width as usize).saturating_mul(height as usize) * 4];
    for (p, chunk) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let i = p * 4;
        if i + 3 >= albedo_rgba8.len() || i + 3 >= normals_rgba8.len() {
            continue;
        }
        let wp = [
            (p as u32 % width.max(1)) as f32 + 0.5,
            (p as u32 / width.max(1)) as f32 + 0.5,
        ];
        let a = &albedo_rgba8[i..i + 4];
        let n = &normals_rgba8[i..i + 4];
        let lit = evaluate_normal_lighting(
            lights,
            wp,
            decode_normal_rgba8([n[0], n[1], n[2], n[3]]),
            [
                a[0] as f32 / 255.0,
                a[1] as f32 / 255.0,
                a[2] as f32 / 255.0,
            ],
            ambient,
            shininess,
        );
        for c in 0..3 {
            chunk[c] = (lit[c].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        chunk[3] = 255;
    }
    out
}

/// WGSL shader implementing exact parity with [`evaluate_normal_point_light`].
pub const NORMAL2D_PARITY_WGSL: &str = concat!(
    "struct NormalLightUniform { ambient_shininess: vec4<f32>, viewport_count: vec4<f32> };\n",
    "struct GpuNormalPointLight2D { pos_height_radius: vec4<f32>, color_intensity: vec4<f32>, spec_pad: vec4<f32> };\n",
    "@group(0) @binding(0) var<uniform> u_cfg: NormalLightUniform;\n",
    "@group(0) @binding(1) var u_albedo_tex: texture_2d<f32>;\n",
    "@group(0) @binding(2) var u_normal_tex: texture_2d<f32>;\n",
    "@group(0) @binding(3) var<storage, read> b_lights: array<GpuNormalPointLight2D>;\n",
    "struct VsOut { @builtin(position) clip_pos: vec4<f32>, @location(0) uv: vec2<f32> };\n",
    "@vertex fn vs_fullscreen(@builtin(vertex_index) vid: u32) -> VsOut {\n",
    "    var pos = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));\n",
    "    let p = pos[vid]; return VsOut(vec4<f32>(p, 0.0, 1.0), vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5));\n",
    "}\n@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n",
    "    let dims = max(u_cfg.viewport_count.xy, vec2<f32>(1.0));\n",
    "    let coord = clamp(vec2<i32>(floor(in.uv * dims)), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));\n",
    "    let albedo = textureLoad(u_albedo_tex, coord, 0).rgb;\n",
    "    var normal = textureLoad(u_normal_tex, coord, 0).rgb * 2.0 - vec3<f32>(1.0);\n",
    "    let n_len = length(normal); normal = select(vec3<f32>(0.0, 0.0, 1.0), normal / n_len, n_len >= 1e-4);\n",
    "    let world_pos = vec2<f32>(f32(coord.x) + 0.5, f32(coord.y) + 0.5);\n",
    "    let shininess = max(u_cfg.ambient_shininess.w, 1.0); let light_count = u32(max(u_cfg.viewport_count.z, 0.0));\n",
    "    var diff_accum = max(u_cfg.ambient_shininess.rgb, vec3<f32>(0.0)); var spec_accum = vec3<f32>(0.0);\n",
    "    for (var i: u32 = 0u; i < light_count; i = i + 1u) {\n",
    "        let l = b_lights[i]; let to_l = l.pos_height_radius.xy - world_pos; let dist = length(to_l);\n",
    "        let radius = max(l.pos_height_radius.w, 1.0); let intensity = max(l.color_intensity.w, 0.0);\n",
    "        if (dist >= radius || intensity <= 0.0) { continue; }\n",
    "        let lin = clamp(1.0 - dist / radius, 0.0, 1.0); let atten = lin * lin;\n",
    "        let l_dir = normalize(vec3<f32>(to_l.x, -to_l.y, max(l.pos_height_radius.z, 1.0)));\n",
    "        let ndotl = max(dot(normal, l_dir), 0.0); let half_dir = normalize(l_dir + vec3<f32>(0.0, 0.0, 1.0));\n",
    "        let spec = pow(max(dot(normal, half_dir), 0.0), shininess) * max(l.spec_pad.x, 0.0);\n",
    "        let col = max(l.color_intensity.rgb, vec3<f32>(0.0));\n",
    "        diff_accum = diff_accum + col * (intensity * atten * ndotl); spec_accum = spec_accum + col * (intensity * atten * spec);\n",
    "    }\n    return vec4<f32>(clamp(albedo * diff_accum + spec_accum, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);\n}\n",
);

#[inline]
fn sanitize_finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        canonicalize_f32(v)
    } else {
        fallback
    }
}

#[inline]
fn sanitize_pos(v: f32) -> f32 {
    sanitize_finite(v, 0.0).max(0.0)
}
