use std::{ffi::CString, time::Duration};

use plico_renderer::Scene;
use plico_wgpu::Renderer;

use super::{device, surface::SharedVideo};

#[test]
#[ignore = "needs Vulkan H.264 hardware and the alternating H.264 fixture from the Vulkan probe"]
fn libplacebo_maps_hardware_frames_into_the_actual_plico_scene() {
    let path = std::env::var_os("PLICO_TEST_VIDEO")
        .expect("set PLICO_TEST_VIDEO to the alternating fixture");
    let path = CString::new(path.as_encoded_bytes()).unwrap();
    let mut instance = wgpu::InstanceDescriptor::new_without_display_handle();
    instance.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(instance);
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    let name = std::env::var("PLICO_TEST_GPU").unwrap_or_default();
    let (adapter, device, queue) = adapters
        .into_iter()
        .filter(|adapter| adapter.get_info().name.contains(&name))
        .find_map(|adapter| {
            device::open(&adapter)
                .ok()
                .map(|(device, queue)| (adapter, device, queue))
        })
        .expect("no adapter supports H.264 Vulkan Video");
    eprintln!("Testing {}", adapter.get_info().name);

    let mut renderer = pollster::block_on(Renderer::from_device(adapter, device, queue)).unwrap();
    let mut video = SharedVideo::open(renderer.external_gpu_context(), &path).unwrap();
    let uploads = renderer.image_cache_stats().2;
    let mut count = 0;
    while let Some(frame) = video.next().unwrap() {
        assert_color(&mut renderer, &mut video, frame.output_size(), count % 2);
        count += 1;
    }
    assert_eq!(count, 30);
    video.seek(Duration::ZERO).unwrap();
    let frame = video.next().unwrap().unwrap();
    assert_color(&mut renderer, &mut video, frame.output_size(), 0);
    assert_eq!(renderer.image_cache_stats().2, uploads);
}

fn assert_color(renderer: &mut Renderer, video: &mut SharedVideo, size: [u32; 2], channel: usize) {
    let mut scene = Scene::new();
    scene.draw_external_surface(video.render(size).unwrap(), Default::default(), 1.);
    let pixels = renderer
        .render_scene(&scene, size, [0., 0., 0., 1.], false)
        .unwrap();
    let offset = ((size[1] / 2 * size[0] + size[0] / 2) * 4) as usize;
    let pixel = &pixels[offset..offset + 4];
    assert!(
        pixel[channel] >= 200 && pixel[1 - channel] <= 50 && pixel[2] <= 50 && pixel[3] == 255,
        "unexpected decoded pixel {pixel:?}",
    );
}
