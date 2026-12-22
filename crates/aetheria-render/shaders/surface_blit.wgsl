// Fullscreen blit from offscreen LdrDisplay (Rgba8Unorm) to any wgpu::Surface format.

@group(0) @binding(0) var u_src_tex: texture_2d<f32>;
@group(0) @binding(1) var u_samp: sampler;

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

@fragment
fn fs_main(v_in: VsOut) -> @location(0) vec4<f32> {
    return textureSampleLevel(u_src_tex, u_samp, v_in.uv, 0.0);
}
