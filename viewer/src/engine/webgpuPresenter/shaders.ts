/** Legacy RGBA8 textured quad shader (preserved for `presentRgba` compatibility). */
export const WEBGPU_PRESENTER_WGSL = /* wgsl */ `
struct Uniforms {
  exposure: f32,
  _pad0: f32,
  _pad1: f32,
  _pad2: f32,
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var positions = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(positions[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var frame_tex: texture_2d<f32>;
@group(0) @binding(1) var frame_sampler: sampler;
@group(0) @binding(2) var<uniform> uniforms: Uniforms;

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let sample = textureSample(frame_tex, frame_sampler, in.uv);
  let scaled = clamp(sample.rgb * uniforms.exposure, vec3<f32>(0.0), vec3<f32>(1.0));
  return vec4<f32>(scaled, sample.a);
}
`;

/** Pass 1: Instanced 2D SDF primitives + hit-flash, outline, noise dissolve, and emissive HDR output. */
export const WEBGPU_SCENE_INSTANCED_WGSL = /* wgsl */ `
struct CameraUniforms {
  cam_pos_zoom_time: vec4<f32>,
  viewport_screen: vec4<f32>,
};

struct SceneInstance {
  rect: vec4<f32>,
  color: vec4<f32>,
  outline_color: vec4<f32>,
  params0: vec4<f32>, // shape, emissive, corner_radius, stroke_width
  params1: vec4<f32>, // hit_flash, outline_px, dissolve, blend_mode
  params2: vec4<f32>, // z, pad, pad, pad
};

@group(0) @binding(0) var<uniform> cam: CameraUniforms;
@group(0) @binding(1) var<storage, read> instances: array<SceneInstance>;

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) local_uv: vec2<f32>,
  @location(1) world_pos: vec2<f32>,
  @location(2) @interpolate(flat) instance_idx: u32,
};

fn world_to_ndc(wp: vec2<f32>) -> vec2<f32> {
  let rel = (wp - cam.cam_pos_zoom_time.xy) * cam.cam_pos_zoom_time.z;
  let half_vp = max(cam.viewport_screen.xy * 0.5, vec2<f32>(1.0));
  return vec2<f32>(rel.x / half_vp.x, -rel.y / half_vp.y);
}

@vertex
fn vs_main(
  @builtin(vertex_index) vid: u32,
  @builtin(instance_index) iid: u32,
) -> VertexOut {
  let inst = instances[iid];
  let shape = i32(round(inst.params0.x));
  let pad = max(inst.params1.y + inst.params0.w, 1.5);

  var min_p: vec2<f32>;
  var max_p: vec2<f32>;
  if (shape == 4) {
    min_p = min(inst.rect.xy, inst.rect.zw) - vec2<f32>(pad);
    max_p = max(inst.rect.xy, inst.rect.zw) + vec2<f32>(pad);
  } else {
    min_p = inst.rect.xy - vec2<f32>(pad);
    max_p = inst.rect.xy + inst.rect.zw + vec2<f32>(pad);
  }

  var corners = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
  );
  let uv = corners[vid];
  let wp = mix(min_p, max_p, uv);
  let ndc = world_to_ndc(wp);

  var out: VertexOut;
  out.position = vec4<f32>(ndc, 0.0, 1.0);
  out.local_uv = uv;
  out.world_pos = wp;
  out.instance_idx = iid;
  return out;
}

fn sd_round_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
  let q = abs(p) - b + vec2<f32>(r);
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
  let pa = p - a;
  let ba = b - a;
  let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-5), 0.0, 1.0);
  return length(pa - ba * h);
}

fn hash21(p: vec2<f32>) -> f32 {
  let h = dot(p, vec2<f32>(127.1, 311.7));
  return fract(sin(h) * 43758.5453123);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let inst = instances[in.instance_idx];
  let shape = i32(round(inst.params0.x));
  let emissive = max(inst.params0.y, 0.0);
  let corner_r = max(inst.params0.z, 0.0);
  let stroke_w = max(inst.params0.w, 0.5);
  let hit_flash = clamp(inst.params1.x, 0.0, 1.0);
  let outline_px = max(inst.params1.y, 0.0);
  let dissolve = clamp(inst.params1.z, 0.0, 1.0);

  var dist: f32 = 1e6;
  if (shape == 0) {
    let center = inst.rect.xy + inst.rect.zw * 0.5;
    let half_s = max(inst.rect.zw * 0.5, vec2<f32>(0.5));
    dist = sd_round_box(in.world_pos - center, half_s, min(corner_r, min(half_s.x, half_s.y)));
  } else if (shape == 1) {
    let center = inst.rect.xy + inst.rect.zw * 0.5;
    let half_s = max(inst.rect.zw * 0.5, vec2<f32>(0.5));
    dist = abs(sd_round_box(in.world_pos - center, half_s, corner_r)) - stroke_w * 0.5;
  } else if (shape == 2) {
    let center = inst.rect.xy + inst.rect.zw * 0.5;
    let radius = max(min(inst.rect.z, inst.rect.w) * 0.5, 0.5);
    dist = length(in.world_pos - center) - radius;
  } else if (shape == 3) {
    let center = inst.rect.xy + inst.rect.zw * 0.5;
    let radius = max(min(inst.rect.z, inst.rect.w) * 0.5, 0.5);
    dist = abs(length(in.world_pos - center) - radius) - stroke_w * 0.5;
  } else {
    dist = sd_segment(in.world_pos, inst.rect.xy, inst.rect.zw) - stroke_w * 0.5;
  }

  let aa = max(fwidth(dist), 0.75);
  let fill_alpha = 1.0 - smoothstep(-aa, aa, dist);
  let outline_alpha = select(
    0.0,
    (1.0 - smoothstep(-aa, aa, dist - outline_px)) * (1.0 - fill_alpha),
    outline_px > 0.0,
  );

  // Noise dissolve material effect with glowing ember edge.
  var dissolve_edge: f32 = 0.0;
  var dissolve_mask: f32 = 1.0;
  if (dissolve > 0.0) {
    let n = hash21(floor(in.world_pos * 1.5));
    if (n < dissolve) {
      dissolve_mask = 0.0;
    } else if (n < dissolve + 0.08) {
      dissolve_edge = 1.0;
    }
  }

  var rgb = inst.color.rgb * (1.0 + emissive);
  // Hit-flash effect blends toward crisp HDR white.
  rgb = mix(rgb, vec3<f32>(2.4, 2.2, 2.0), hit_flash);
  // Dissolve ember rim.
  rgb = mix(rgb, vec3<f32>(2.6, 0.9, 0.25), dissolve_edge);

  let base_a = inst.color.a * fill_alpha * dissolve_mask;
  let out_a = inst.outline_color.a * outline_alpha * dissolve_mask;
  let total_a = base_a + out_a;
  if (total_a <= 0.002) {
    discard;
  }

  let combined_rgb = (rgb * base_a + inst.outline_color.rgb * out_a) / max(total_a, 1e-4);
  return vec4<f32>(combined_rgb, clamp(total_a, 0.0, 1.0));
}
`;

/** Pass 2: 2D dynamic point lighting accumulation (flat + Normal2D diffuse/specular) in HDR linear space. */
export const WEBGPU_LIGHTING_WGSL = /* wgsl */ `
struct PointLight {
  pos_radius_intensity: vec4<f32>, // x, y, radius, intensity
  color_height: vec4<f32>,         // r, g, b, height
  spec_mode_pad: vec4<f32>,        // specular_strength, use_normal_2d, pad, pad
};

struct LightingUniforms {
  ambient: vec4<f32>,     // r, g, b, ambient_intensity
  camera_info: vec4<f32>, // cam_x, cam_y, view_w, view_h
  light_meta: vec4<f32>,  // light_count, zoom, shininess, pad
  lights: array<PointLight, 32>,
};

struct NormalLightTerm {
  diffuse: vec3<f32>,
  specular: vec3<f32>,
};

fn eval_normal_point_light_2d(
  world_pos: vec2<f32>,
  normal_in: vec3<f32>,
  light_pos: vec2<f32>,
  height_in: f32,
  color_in: vec3<f32>,
  intensity_in: f32,
  radius_in: f32,
  specular_strength_in: f32,
  shininess_in: f32,
) -> NormalLightTerm {
  let to_l = light_pos - world_pos;
  let dist = length(to_l);
  let radius = max(radius_in, 1.0);
  let intensity = max(intensity_in, 0.0);
  if (dist >= radius || intensity <= 0.0) {
    return NormalLightTerm(vec3<f32>(0.0), vec3<f32>(0.0));
  }
  let lin = clamp(1.0 - dist / radius, 0.0, 1.0);
  let atten = lin * lin;
  let n_len = length(normal_in);
  let n = select(vec3<f32>(0.0, 0.0, 1.0), normal_in / n_len, n_len > 1e-4);
  let height = max(height_in, 1.0);
  let l_dir = normalize(vec3<f32>(to_l.x, -to_l.y, height));
  let ndotl = max(dot(n, l_dir), 0.0);
  let half_dir = normalize(l_dir + vec3<f32>(0.0, 0.0, 1.0));
  let shininess = max(shininess_in, 1.0);
  let spec = pow(max(dot(n, half_dir), 0.0), shininess) * max(specular_strength_in, 0.0);
  let col = max(color_in, vec3<f32>(0.0));
  return NormalLightTerm(
    col * (intensity * atten * ndotl),
    col * (intensity * atten * spec),
  );
}

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(pos[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var<uniform> lighting: LightingUniforms;

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let base = textureSample(scene_tex, scene_sampler, in.uv);
  let half_vp = lighting.camera_info.zw * 0.5;
  let zoom = max(lighting.light_meta.y, 0.01);
  let shininess = max(lighting.light_meta.z, 1.0);
  let world_pos = lighting.camera_info.xy + ((in.uv * 2.0 - vec2<f32>(1.0)) * half_vp) / zoom;

  var light_accum = lighting.ambient.rgb * lighting.ambient.a;
  var spec_accum = vec3<f32>(0.0);
  let count = u32(clamp(lighting.light_meta.x, 0.0, 32.0));
  for (var i: u32 = 0u; i < count; i = i + 1u) {
    let l = lighting.lights[i];
    if (l.spec_mode_pad.y > 0.5) {
      let term = eval_normal_point_light_2d(
        world_pos,
        vec3<f32>(0.0, 0.0, 1.0),
        l.pos_radius_intensity.xy,
        l.color_height.w,
        l.color_height.rgb,
        l.pos_radius_intensity.w,
        l.pos_radius_intensity.z,
        l.spec_mode_pad.x,
        shininess,
      );
      light_accum += term.diffuse;
      spec_accum += term.specular;
    } else {
      let radius = max(l.pos_radius_intensity.z, 1.0);
      let dist = length(world_pos - l.pos_radius_intensity.xy);
      let atten = clamp(1.0 - dist / radius, 0.0, 1.0);
      light_accum += l.color_height.rgb * (atten * atten * l.pos_radius_intensity.w);
    }
  }

  // Preserve bright emissive highlights above 1.0 while modulating diffuse surfaces cleanly.
  let emissive_boost = max(base.rgb - vec3<f32>(0.85), vec3<f32>(0.0));
  let lit = base.rgb * max(light_accum, vec3<f32>(0.22)) + spec_accum + emissive_boost * 0.65;
  return vec4<f32>(lit, base.a);
}
`;

/** Pass 3: Bloom bright-pass threshold extraction. */
export const WEBGPU_BLOOM_EXTRACT_WGSL = /* wgsl */ `
struct PostFxUniforms {
  post0: vec4<f32>,            // exposure, bloom_threshold, bloom_intensity, bloom_radius
  post1: vec4<f32>,            // vignette, hitstop_active, texel_w, texel_h
  grade0: vec4<f32>,           // exposure_ev, contrast, saturation, vignette_strength
  grade1: vec4<f32>,           // tint_r, tint_g, tint_b, chromatic_aberration
  transition0: vec4<f32>,      // kind, progress, pad0, pad1
  transition_color: vec4<f32>, // r, g, b, a
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(pos[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> postfx: PostFxUniforms;

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let c = textureSample(src_tex, src_sampler, in.uv).rgb;
  let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
  let thresh = postfx.post0.y;
  let soft = max(0.0, luma - thresh);
  let factor = select(0.0, soft / max(luma, 1e-4), luma > thresh);
  return vec4<f32>(c * factor, 1.0);
}
`;

/** Pass 4 & 5: Separable 5-tap Gaussian blur for bloom ping-pong. */
export const WEBGPU_BLOOM_BLUR_WGSL = /* wgsl */ `
struct BlurUniforms {
  dir_radius: vec4<f32>, // dx, dy, radius, pad
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(pos[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> blur: BlurUniforms;

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let step_uv = blur.dir_radius.xy * blur.dir_radius.z;
  let w0 = 0.227027;
  let w1 = 0.1945946;
  let w2 = 0.1216216;
  let w3 = 0.054054;
  let w4 = 0.016216;

  var sum = textureSample(src_tex, src_sampler, in.uv).rgb * w0;
  sum += textureSample(src_tex, src_sampler, in.uv + step_uv * 1.0).rgb * w1;
  sum += textureSample(src_tex, src_sampler, in.uv - step_uv * 1.0).rgb * w1;
  sum += textureSample(src_tex, src_sampler, in.uv + step_uv * 2.0).rgb * w2;
  sum += textureSample(src_tex, src_sampler, in.uv - step_uv * 2.0).rgb * w2;
  sum += textureSample(src_tex, src_sampler, in.uv + step_uv * 3.0).rgb * w3;
  sum += textureSample(src_tex, src_sampler, in.uv - step_uv * 3.0).rgb * w3;
  sum += textureSample(src_tex, src_sampler, in.uv + step_uv * 4.0).rgb * w4;
  sum += textureSample(src_tex, src_sampler, in.uv - step_uv * 4.0).rgb * w4;
  return vec4<f32>(sum, 1.0);
}
`;

/** Pass 6: Final composite + bloom add + vignette + AgX tonemapping + sRGB output. */
export const WEBGPU_COMPOSITE_AGX_WGSL = /* wgsl */ `
struct PostFxUniforms {
  post0: vec4<f32>,            // exposure, bloom_threshold, bloom_intensity, bloom_radius
  post1: vec4<f32>,            // vignette, hitstop_active, texel_w, texel_h
  grade0: vec4<f32>,           // exposure_ev, contrast, saturation, vignette_strength
  grade1: vec4<f32>,           // tint_r, tint_g, tint_b, chromatic_aberration
  transition0: vec4<f32>,      // kind, progress, pad0, pad1
  transition_color: vec4<f32>, // r, g, b, a
};

struct VertexOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var uvs = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 1.0),
    vec2<f32>(2.0, 1.0),
    vec2<f32>(0.0, -1.0),
  );
  var out: VertexOut;
  out.position = vec4<f32>(pos[idx], 0.0, 1.0);
  out.uv = uvs[idx];
  return out;
}

@group(0) @binding(0) var lit_tex: texture_2d<f32>;
@group(0) @binding(1) var bloom_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var<uniform> postfx: PostFxUniforms;

fn agx_contrast_approx(x: vec3<f32>) -> vec3<f32> {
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
  let agx_in = mat3x3<f32>(
    vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
    vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
    vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
  );
  let agx_out = mat3x3<f32>(
    vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
    vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
    vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
  );
  var val = agx_in * max(color_in, vec3<f32>(0.0));
  let min_ev = -12.47393;
  let max_ev = 4.026069;
  val = clamp(log2(max(val, vec3<f32>(1e-6))), vec3<f32>(min_ev), vec3<f32>(max_ev));
  val = (val - min_ev) / (max_ev - min_ev);
  val = agx_contrast_approx(val);
  return clamp(agx_out * val, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
  return pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
}

fn apply_color_grading(rgb_in: vec3<f32>) -> vec3<f32> {
  let exposure_scale = exp2(clamp(postfx.grade0.x, -8.0, 8.0));
  let contrast = clamp(postfx.grade0.y, 0.0, 4.0);
  let saturation = clamp(postfx.grade0.z, 0.0, 4.0);
  let tint = clamp(postfx.grade1.xyz, vec3<f32>(0.0), vec3<f32>(4.0));

  var c = max(rgb_in, vec3<f32>(0.0)) * exposure_scale * tint;
  c = (c - vec3<f32>(0.5)) * contrast + vec3<f32>(0.5);
  let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
  c = vec3<f32>(luma) + (c - vec3<f32>(luma)) * saturation;
  return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn eval_transition_alpha(uv: vec2<f32>) -> f32 {
  let p = clamp(postfx.transition0.y, 0.0, 1.0);
  let base_alpha = clamp(postfx.transition_color.a, 0.0, 1.0);
  if (p <= 0.0 || base_alpha <= 0.0) {
    return 0.0;
  }
  if (p >= 1.0) {
    return base_alpha;
  }
  let cu = clamp(uv.x, 0.0, 1.0);
  let cv = clamp(uv.y, 0.0, 1.0);
  let kind = i32(round(postfx.transition0.x));
  let softness = 0.04;
  var coverage: f32 = p;
  if (kind == 1) {
    let edge = p * (1.0 + softness);
    coverage = 1.0 - smoothstep(edge - softness, edge, cu);
  } else if (kind == 2) {
    let edge = p * (1.0 + softness);
    coverage = 1.0 - smoothstep(edge - softness, edge, 1.0 - cu);
  } else if (kind == 3) {
    let dist = length(vec2<f32>(cu - 0.5, cv - 0.5));
    let radius = (1.0 - p) * 0.70710678;
    coverage = smoothstep(radius - softness, radius + softness, dist);
  }
  return clamp(coverage * base_alpha, 0.0, 1.0);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
  let centered = in.uv - vec2<f32>(0.5);
  let ca = clamp(postfx.grade1.w, 0.0, 0.1);
  let ca_off = centered * ca;
  var lit = vec3<f32>(0.0);
  if (ca > 0.0001) {
    lit.r = textureSampleLevel(lit_tex, linear_sampler, clamp(in.uv + ca_off, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
    lit.g = textureSampleLevel(lit_tex, linear_sampler, in.uv, 0.0).g;
    lit.b = textureSampleLevel(lit_tex, linear_sampler, clamp(in.uv - ca_off, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).b;
  } else {
    lit = textureSampleLevel(lit_tex, linear_sampler, in.uv, 0.0).rgb;
  }
  let bloom = textureSampleLevel(bloom_tex, linear_sampler, in.uv, 0.0).rgb;
  var hdr = (lit + bloom * postfx.post0.z) * max(postfx.post0.x, 0.0);

  // Vignette darkening around viewport borders.
  let vig = 1.0 - dot(centered, centered) * postfx.post1.x * 1.4;
  hdr *= clamp(vig, 0.25, 1.0);

  // Subtle desaturation pulse when hitstop is active.
  let luma_hs = dot(hdr, vec3<f32>(0.2126, 0.7152, 0.0722));
  hdr = mix(hdr, vec3<f32>(luma_hs) * 1.15, postfx.post1.y * 0.35);

  let mapped = tonemap_agx(hdr);
  var graded = apply_color_grading(mapped);
  let vig_grade = clamp(postfx.grade0.w, 0.0, 1.0);
  if (vig_grade > 0.001) {
    graded *= clamp(1.0 - dot(centered, centered) * 2.2 * vig_grade, 0.25, 1.0);
  }
  let srgb = linear_to_srgb(graded);
  let trans_alpha = eval_transition_alpha(in.uv);
  let out_rgb = mix(srgb, clamp(postfx.transition_color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), trans_alpha);
  return vec4<f32>(out_rgb, 1.0);
}
`;
