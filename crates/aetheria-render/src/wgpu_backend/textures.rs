//! Offscreen render target set and RGBA texture upload helpers for the `wgpu` backend.

use wgpu::util::DeviceExt;

use crate::scene::SpriteAtlas;

pub(super) struct TargetSet {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) hdr_scene: wgpu::TextureView,
    pub(super) emissive: wgpu::TextureView,
    pub(super) normal_2d: wgpu::TextureView,
    pub(super) hdr_lit: wgpu::TextureView,
    pub(super) bloom_half_a: wgpu::TextureView,
    pub(super) bloom_quarter: wgpu::TextureView,
    pub(super) bloom_eighth: wgpu::TextureView,
    pub(super) bloom_half_b: wgpu::TextureView,
    pub(super) bloom_size_half: (u32, u32),
    pub(super) bloom_size_quarter: (u32, u32),
    pub(super) bloom_size_eighth: (u32, u32),
    pub(super) ldr_tex: wgpu::Texture,
    pub(super) ldr_view: wgpu::TextureView,
    pub(super) black_bloom: wgpu::TextureView,
}

fn make_tex(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    extra_usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | extra_usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

impl TargetSet {
    pub(super) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let bw1 = (w / 2).max(1);
        let bh1 = (h / 2).max(1);
        let bw2 = (w / 4).max(1);
        let bh2 = (h / 4).max(1);
        let bw3 = (w / 8).max(1);
        let bh3 = (h / 8).max(1);

        let (_, hdr_scene) = make_tex(
            device,
            "HdrScene",
            w,
            h,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, emissive) = make_tex(
            device,
            "EmissiveMask",
            w,
            h,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, normal_2d) = make_tex(
            device,
            "Normal2D",
            w,
            h,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::empty(),
        );
        let (_, hdr_lit) = make_tex(
            device,
            "HdrLit",
            w,
            h,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, bloom_half_a) = make_tex(
            device,
            "BloomHalfA",
            bw1,
            bh1,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, bloom_quarter) = make_tex(
            device,
            "BloomQuarter",
            bw2,
            bh2,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, bloom_eighth) = make_tex(
            device,
            "BloomEighth",
            bw3,
            bh3,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, bloom_half_b) = make_tex(
            device,
            "BloomHalfB",
            bw1,
            bh1,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (ldr_tex, ldr_view) = make_tex(
            device,
            "LdrDisplay",
            w,
            h,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::COPY_SRC,
        );
        let (_, black_bloom) = make_tex(
            device,
            "BlackBloomFallback",
            1,
            1,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );

        Self {
            width: w,
            height: h,
            hdr_scene,
            emissive,
            normal_2d,
            hdr_lit,
            bloom_half_a,
            bloom_quarter,
            bloom_eighth,
            bloom_half_b,
            bloom_size_half: (bw1, bh1),
            bloom_size_quarter: (bw2, bh2),
            bloom_size_eighth: (bw3, bh3),
            ldr_tex,
            ldr_view,
            black_bloom,
        }
    }
}

pub(super) fn upload_rgba_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    atlas: &SpriteAtlas,
) -> wgpu::TextureView {
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: atlas.width.max(1),
                height: atlas.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &atlas.rgba,
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

pub(super) fn upload_1x1_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    rgba: [u8; 4],
) -> wgpu::TextureView {
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &rgba,
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}
