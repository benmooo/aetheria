// Dual-Kawase HDR Bloom (prefilter downsample + tent upsample).

struct BloomParams {
    texel_size: vec4<f32>, // (1/w, 1/h, threshold, knee)
    extra: vec4<f32>,      // (intensity, offset, is_prefilter, 0)
};

@group(0) @binding(0) var u_src_tex: texture_2d<f32>;
@group(0) @binding(1) var u_samp: sampler;
@group(0) @binding(2) var<uniform> u_bloom: BloomParams;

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

fn prefilter(rgb: vec3<f32>) -> vec3<f32> {
    let thresh = u_bloom.texel_size.z;
    let knee = max(u_bloom.texel_size.w, 1e-4);
    let lum = max(rgb.r, max(rgb.g, rgb.b));
    let soft = clamp(lum - thresh + knee, 0.0, 2.0 * knee);
    let soft_w = (soft * soft) / (4.0 * knee);
    let contrib = max(soft_w, lum - thresh) / max(lum, 1e-4);
    return rgb * max(contrib, 0.0);
}

@fragment
fn fs_downsample(v_in: VsOut) -> @location(0) vec4<f32> {
    let half_px = u_bloom.texel_size.xy * max(u_bloom.extra.y, 1.0);
    var sum = textureSampleLevel(u_src_tex, u_samp, v_in.uv, 0.0).rgb * 4.0;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>(-half_px.x, -half_px.y), 0.0).rgb;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>( half_px.x, -half_px.y), 0.0).rgb;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>(-half_px.x,  half_px.y), 0.0).rgb;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>( half_px.x,  half_px.y), 0.0).rgb;
    var rgb = sum * 0.125;
    if (u_bloom.extra.z > 0.5) {
        rgb = prefilter(rgb);
    }
    return vec4<f32>(rgb, 1.0);
}

@fragment
fn fs_upsample(v_in: VsOut) -> @location(0) vec4<f32> {
    let d = u_bloom.texel_size.xy * max(u_bloom.extra.y, 1.0);
    var sum = textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>(-d.x * 2.0, 0.0), 0.0).rgb;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>(-d.x,  d.y), 0.0).rgb * 2.0;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>(0.0,  d.y * 2.0), 0.0).rgb;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>( d.x,  d.y), 0.0).rgb * 2.0;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>( d.x * 2.0, 0.0), 0.0).rgb;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>( d.x, -d.y), 0.0).rgb * 2.0;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>(0.0, -d.y * 2.0), 0.0).rgb;
    sum = sum + textureSampleLevel(u_src_tex, u_samp, v_in.uv + vec2<f32>(-d.x, -d.y), 0.0).rgb * 2.0;
    return vec4<f32>(sum / 12.0, 1.0);
}
