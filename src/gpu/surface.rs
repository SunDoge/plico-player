use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use ash::vk;
use plico_renderer::ExternalSurface;
use plico_wgpu::{ExternalGpuContext, ExternalTexture};
use wgpu::hal::api::Vulkan;

use crate::native::{ERROR_CAPACITY, Video, VideoFrame, error_text};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[repr(C)]
struct Params {
    instance: vk::Instance,
    physical: vk::PhysicalDevice,
    device: vk::Device,
    extensions: *const *const c_char,
    extension_count: c_int,
    instance_extensions: *const *const c_char,
    instance_extension_count: c_int,
    graphics: u32,
    decode: u32,
}

unsafe extern "C" {
    fn video_vulkan_open(
        path: *const c_char,
        params: *const Params,
        ready: *mut vk::Semaphore,
        consumed: *mut vk::Semaphore,
        error: *mut c_char,
    ) -> *mut c_void;
    fn video_vulkan_close(video: *mut c_void);
    fn video_vulkan_target(video: *mut c_void, image: vk::Image, width: u32, height: u32) -> c_int;
    fn video_vulkan_render(video: *mut c_void, revision: u64) -> c_int;
}

pub(super) struct SharedVideo {
    native: NonNull<c_void>,
    ready: vk::Semaphore,
    consumed: vk::Semaphore,
    _extensions: Vec<*const c_char>,
    _instance_extensions: Vec<*const c_char>,
    gpu: ExternalGpuContext,
    frame: Option<VideoFrame>,
    target: Option<Arc<ExternalTexture>>,
    first_surface: Option<ExternalSurface>,
    id: u64,
    revision: u64,
}

impl SharedVideo {
    pub(super) fn open(gpu: ExternalGpuContext, path: &CStr) -> Result<Self, String> {
        let mut ready = vk::Semaphore::null();
        let mut consumed = vk::Semaphore::null();
        let mut error = [0; ERROR_CAPACITY];
        // SAFETY: The renderer owns these Vulkan handles. The bridge retains the device
        // and extension arrays. Neither decoder nor libplacebo submits off this thread.
        let (native, extensions, instance_extensions) = unsafe {
            let hal = gpu
                .device
                .as_hal::<Vulkan>()
                .ok_or("window GPU is not Vulkan")?;
            let instance = hal.shared_instance().raw_instance();
            let physical = hal.raw_physical_device();
            let decode =
                super::device::decode_family(instance, physical).ok_or("no video queue")?;
            let extensions: Vec<_> = hal
                .enabled_device_extensions()
                .iter()
                .map(|e| e.as_ptr())
                .collect();
            let instance_extensions: Vec<_> = hal
                .shared_instance()
                .extensions()
                .iter()
                .map(|e| e.as_ptr())
                .collect();
            let native = video_vulkan_open(
                path.as_ptr(),
                &Params {
                    instance: instance.handle(),
                    physical,
                    device: hal.raw_device().handle(),
                    extensions: extensions.as_ptr(),
                    extension_count: extensions.len() as c_int,
                    instance_extensions: instance_extensions.as_ptr(),
                    instance_extension_count: instance_extensions.len() as c_int,
                    graphics: hal.queue_family_index(),
                    decode,
                },
                &mut ready,
                &mut consumed,
                error.as_mut_ptr(),
            );
            (native, extensions, instance_extensions)
        };
        let mut video = Self {
            native: NonNull::new(native).ok_or_else(|| error_text(&error))?,
            ready,
            consumed,
            _extensions: extensions,
            _instance_extensions: instance_extensions,
            gpu,
            frame: None,
            target: None,
            first_surface: None,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            revision: 0,
        };
        // Force FFmpeg to negotiate the hardware profile before enabling playback.
        video.frame = Some(
            video
                .use_decoder(Video::next)?
                .ok_or("video contains no frames")?,
        );
        // Verify that the actual decoded format and shared image work before
        // advertising hardware playback. Keep the first frame for the worker.
        video.first_surface = Some(video.render_size(video.frame.as_ref().unwrap().output_size())?);
        eprintln!("Plico Player: FFmpeg Vulkan decode → libplacebo → wgpu shared texture");
        Ok(video)
    }

    fn use_decoder<T>(&mut self, f: impl FnOnce(&mut Video) -> T) -> T {
        // SAFETY: The opaque hardware decoder embeds a player_video as its first member.
        unsafe { Video::with_borrowed(self.native, f) }
    }

    pub(super) fn info(&mut self) -> (Option<Duration>, bool) {
        self.use_decoder(|video| (video.duration(), video.seekable()))
    }

    pub(super) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        match self.frame.take() {
            Some(frame) => Ok(Some(frame)),
            None => {
                self.first_surface = None;
                self.use_decoder(Video::next)
            }
        }
    }

    pub(super) fn seek(&mut self, at: Duration) -> Result<(), String> {
        self.use_decoder(|video| video.seek(at))?;
        self.frame = None;
        self.first_surface = None;
        Ok(())
    }

    pub(super) fn render(&mut self, size: [u32; 2]) -> Result<ExternalSurface, String> {
        match self.first_surface.take() {
            Some(surface) => Ok(surface),
            None => self.render_size(size),
        }
    }

    fn render_size(&mut self, size: [u32; 2]) -> Result<ExternalSurface, String> {
        if self
            .target
            .as_ref()
            .is_none_or(|target| target.size() != size)
        {
            self.replace_target(size)?;
        }

        self.revision += 1;
        let queue = &self.gpu.queue;
        // Order every window submission that can read the previous revision before
        // libplacebo writes this texture again. Both marker submissions use the
        // ordinary wgpu queue so its internal relay semaphores remain coherent.
        // SAFETY: These semaphores belong to the same VkDevice and this is its window thread.
        unsafe { queue.as_hal::<Vulkan>() }
            .unwrap()
            .add_signal_semaphore(self.consumed, Some(self.revision));
        queue.submit([]);
        if unsafe { video_vulkan_render(self.native.as_ptr(), self.revision) } == 0 {
            return Err("FFmpeg Vulkan frame could not be rendered to the shared image".into());
        }
        unsafe { queue.as_hal::<Vulkan>() }
            .unwrap()
            .add_wait_semaphore(
                self.ready,
                Some(self.revision),
                vk::PipelineStageFlags::ALL_COMMANDS,
            );
        queue.submit([]);
        let target = self.target.as_ref().unwrap().clone();
        Ok(ExternalSurface::new(
            self.id,
            self.revision,
            size,
            "wgpu",
            target,
        ))
    }

    fn replace_target(&mut self, [width, height]: [u32; 2]) -> Result<(), String> {
        let device = &self.gpu.device;
        if self.target.is_some() {
            // Dimension changes are infrequent. Finish any use of the previous VkImage
            // before releasing its native wrapper.
            device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|error| error.to_string())?;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("libplacebo / Plico video"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            texture_binding_view_dimension: None,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture: &texture,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            }),
        );
        self.gpu.queue.submit([encoder.finish()]);
        // SAFETY: wgpu owns the image for the entire lifetime of the native wrapper.
        // Its initial clear/transition are queued before the consumed marker.
        let valid = unsafe {
            let hal = texture.as_hal::<Vulkan>().unwrap();
            video_vulkan_target(self.native.as_ptr(), hal.raw_handle(), width, height) != 0
        };
        if !valid {
            // Keep even the failed target alive until the native wrapper is closed.
            self.target = Some(Arc::new(ExternalTexture::new(texture, [width, height])));
            return Err("libplacebo could not wrap the wgpu video texture".into());
        }
        self.target = Some(Arc::new(ExternalTexture::new(texture, [width, height])));
        Ok(())
    }
}

impl Drop for SharedVideo {
    fn drop(&mut self) {
        // SAFETY: The native bridge drains both queues before freeing its Vulkan
        // wrappers and semaphores. Device and texture clones live past this call.
        unsafe { video_vulkan_close(self.native.as_ptr()) }
    }
}
