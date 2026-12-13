use plico::Bitmap;
use plico_renderer::ExternalSurface;
use plico_wgpu::{ExternalGpuContext, ExternalTexture};

/// Freeze the displayed texture before the save dialog opens. The producer
/// expects shader-read layout again when it reclaims the image.
pub(crate) fn capture(gpu: &ExternalGpuContext, frame: &ExternalSurface) -> Result<Bitmap, String> {
    let texture = frame
        .downcast_ref::<ExternalTexture>()
        .ok_or("No video texture")?
        .texture();
    let [width, height] = frame.dimensions();
    let row = width * 4;
    let pitch = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Frame snapshot"),
        size: u64::from(pitch) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    commands.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    commands.transition_resources(
        std::iter::empty(),
        std::iter::once(wgpu::TextureTransition {
            texture,
            selector: None,
            state: wgpu::TextureUses::RESOURCE,
        }),
    );
    gpu.queue.submit([commands.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    rx.recv()
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
    let mut pixels = Vec::with_capacity((row * height) as usize);
    for scanline in data.chunks_exact(pitch as usize) {
        pixels.extend_from_slice(&scanline[..row as usize]);
    }
    drop(data);
    buffer.unmap();
    Bitmap::from_rgba(width, height, pixels).map_err(|e| e.to_string())
}
