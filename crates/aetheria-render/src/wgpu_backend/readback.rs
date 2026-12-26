//! Staging buffer CPU readback and RGBA8 PNG encoding helpers.

use std::io::Cursor;
use std::sync::mpsc;

use png::{BitDepth, ColorType, Encoder};

use crate::types::RenderError;

pub(super) fn readback_ldr_to_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut encoder: wgpu::CommandEncoder,
    ldr_tex: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, RenderError> {
    // Readback staging buffer aligned to COPY_BYTES_PER_ROW_ALIGNMENT (256 bytes).
    let unpadded_bpr = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bpr = unpadded_bpr.div_ceil(align) * align;
    let staging_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback_staging"),
        size: u64::from(padded_bpr) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: ldr_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging_buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bpr),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );

    queue.submit(Some(encoder.finish()));

    let slice = staging_buf.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|err| RenderError::Backend(format!("device poll failed: {err}")))?;
    rx.recv()
        .map_err(|_| RenderError::Backend("readback channel dropped".to_string()))?
        .map_err(|err| RenderError::Backend(format!("buffer map failed: {err}")))?;

    let mapped = slice
        .get_mapped_range()
        .map_err(|err| RenderError::Backend(format!("get_mapped_range failed: {err}")))?;
    let mut rgba = Vec::with_capacity((unpadded_bpr * height) as usize);
    for row in 0..height as usize {
        let start = row * padded_bpr as usize;
        let end = start + unpadded_bpr as usize;
        rgba.extend_from_slice(&mapped[start..end]);
    }
    drop(mapped);
    staging_buf.unmap();
    Ok(rgba)
}

pub(super) fn encode_rgba_png(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(Cursor::new(&mut out), width, height);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| RenderError::Backend(format!("png header failed: {err}")))?;
        writer
            .write_image_data(rgba)
            .map_err(|err| RenderError::Backend(format!("png write failed: {err}")))?;
    }
    Ok(out)
}
