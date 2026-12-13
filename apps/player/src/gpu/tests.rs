use std::{ffi::CString, time::Duration};

use plico_renderer::Scene;
use plico_wgpu::Renderer;

use super::{device, surface::SharedVideo};

#[test]
#[ignore = "requires the Vulkan Video test device and an alternating red/green fixture"]
fn libplacebo_maps_hardware_frames_into_the_actual_plico_scene() {
    let path = std::env::var_os("PLICO_TEST_VIDEO")
        .expect("set PLICO_TEST_VIDEO to the alternating fixture");
    let path = CString::new(path.as_encoded_bytes()).unwrap();
    let mut renderer = renderer();
    let shaders = super::Cache::default();
    let mut video =
        SharedVideo::open(renderer.external_gpu_context(), &path, shaders.clone()).unwrap();
    let uploads = renderer.image_cache_stats().2;
    let mut count = 0;
    while let Some(frame) = video.next().unwrap() {
        assert_color(
            &mut renderer,
            &mut video,
            frame.transform(Default::default()),
            count % 2,
        );
        count += 1;
    }
    assert_eq!(count, 30);
    video.seek(Duration::ZERO).unwrap();
    let frame = video.next().unwrap().unwrap();
    assert_color(
        &mut renderer,
        &mut video,
        frame.transform(Default::default()),
        0,
    );
    let second = video.next().unwrap().unwrap();
    let previous = video.previous(second.position()).unwrap().unwrap();
    assert_eq!(previous.position(), frame.position());
    let rotated = crate::playback::VideoSettings {
        turns: 1,
        ..Default::default()
    };
    let surface = video.render(previous.transform(rotated), rotated).unwrap();
    let image = super::capture(&renderer.external_gpu_context(), &surface).unwrap();
    assert_eq!(image.dimensions(), [720, 1280]);
    let center = (640 * 720 + 360) * 4;
    assert!(image.pixels()[center] > 200);
    let mut mono = rotated;
    mono.color.saturation = -100;
    let surface = video.render(previous.transform(mono), mono).unwrap();
    let image = super::capture(&renderer.external_gpu_context(), &surface).unwrap();
    let rgb = &image.pixels()[center..center + 3];
    assert!(
        rgb[0] > 25 && rgb[0].abs_diff(rgb[1]) < 5 && rgb[1].abs_diff(rgb[2]) < 5,
        "{rgb:?}"
    );
    let resumed = video.next().unwrap().unwrap();
    assert_eq!(resumed.position(), second.position());
    assert_color(
        &mut renderer,
        &mut video,
        resumed.transform(Default::default()),
        1,
    );
    if let Some(path) = std::env::var_os("PLICO_TEST_PORTRAIT") {
        let path = CString::new(path.as_encoded_bytes()).unwrap();
        let mut portrait =
            SharedVideo::open(renderer.external_gpu_context(), &path, shaders).unwrap();
        let frame = portrait.next().unwrap().unwrap();
        crate::native::verify_portrait(|settings| {
            let surface = portrait
                .render(frame.transform(settings), settings)
                .unwrap();
            super::capture(&renderer.external_gpu_context(), &surface).unwrap()
        });
    }
    assert_eq!(renderer.image_cache_stats().2, uploads);
}

fn assert_color(
    renderer: &mut Renderer,
    video: &mut SharedVideo,
    transform: crate::native::Transform,
    channel: usize,
) {
    let size = transform.size;
    let mut scene = Scene::new();
    scene.draw_external_surface(
        video.render(transform, Default::default()).unwrap(),
        Default::default(),
        1.,
    );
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

pub(crate) fn renderer() -> Renderer {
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
        .expect("no matching Vulkan Video adapter");
    eprintln!("Testing {}", adapter.get_info().name);

    pollster::block_on(Renderer::from_device(adapter, device, queue)).unwrap()
}

#[test]
#[ignore = "requires a video codec unsupported on the selected Vulkan adapter"]
fn unsupported_codec_uses_software_playback() {
    use crate::playback::{Picture, Playback, Start, State};
    let path = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let renderer = renderer();
    let (mut presenter, remote) = super::Presenter::new(
        renderer.external_gpu_context(),
        std::sync::Arc::new(|| {}),
        Default::default(),
    )
    .unwrap();
    let player = Playback::open(
        &path,
        Start {
            #[cfg(target_os = "linux")]
            hardware_decode: true,
            attachments: Vec::new(),
            retry: None,
            output: None,
            render_context: Default::default(),
            mix: Default::default(),
            equalizer: Default::default(),
            languages: Default::default(),
            auto_subtitles: false,
            gain: 0.,
            speed: Default::default(),
            position: Duration::ZERO,
            paused: true,
        },
        None,
        Some(remote),
    )
    .unwrap();
    let start = std::time::Instant::now();
    loop {
        presenter.poll();
        let state = player.snapshot();
        assert_ne!(state.state, State::Failed, "{:?}", state.error);
        if let Some(picture) = state.frame {
            let Picture::Bitmap(image) = picture else {
                panic!("expected software fallback")
            };
            assert!(image.pixels()[0] > 200 && image.pixels()[1] < 50);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "fallback stalled"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(presenter);
    player.stop().join().unwrap();
}

#[test]
#[ignore = "requires PLICO_TEST_VIDEO and a Vulkan Video device"]
fn video_startup_costs() {
    use std::time::Instant;
    let path = CString::new(
        std::env::var_os("PLICO_TEST_VIDEO")
            .unwrap()
            .as_encoded_bytes(),
    )
    .unwrap();
    let renderer = renderer();
    let cache = super::Cache::default();
    let mut reference = None;
    for i in 0..7 {
        let cached = i % 2 == 0;
        let shaders = if cached {
            cache.clone()
        } else {
            Default::default()
        };
        let start = Instant::now();
        let mut video = SharedVideo::open(renderer.external_gpu_context(), &path, shaders).unwrap();
        let ready = start.elapsed();
        let frame = video.next().unwrap().unwrap();
        let surface = video
            .render(frame.transform(Default::default()), Default::default())
            .unwrap();
        let image = super::capture(&renderer.external_gpu_context(), &surface).unwrap();
        compare_frame(&mut reference, &image);
        drop(surface);
        let closing = Instant::now();
        drop(video);
        eprintln!(
            "hardware {i} cached={cached} open+decode+render={ready:?} close={:?} bytes={}",
            closing.elapsed(),
            cache.bytes()
        );
    }
}

#[test]
#[ignore = "requires PLICO_TEST_VIDEO and a Vulkan device"]
fn software_startup_costs() {
    use std::time::Instant;
    let path = CString::new(
        std::env::var_os("PLICO_TEST_VIDEO")
            .unwrap()
            .as_encoded_bytes(),
    )
    .unwrap();
    let context = crate::native::RenderContext::default();
    let mut reference = None;
    for i in 0..7 {
        let cached = i % 2 == 0;
        let context = if cached {
            context.clone()
        } else {
            Default::default()
        };
        let start = Instant::now();
        let input = crate::ffmpeg::Input::open(&path).unwrap();
        let tracks = input.tracks();
        assert!(tracks.has_video);
        let probe = start.elapsed();
        let mut video = crate::native::Video::with_context(&path, context).unwrap();
        let open = start.elapsed();
        let first = video.next().unwrap().unwrap();
        let decode = start.elapsed();
        let picture = video.render(&first, Default::default()).unwrap();
        let render = start.elapsed();
        let second = video.next().unwrap().unwrap();
        let _ = video.render(&second, Default::default()).unwrap();
        let warm = start.elapsed();
        drop(video);
        eprintln!(
            "software {i} cached={cached} ready={render:?} probe={probe:?} open={:?} decode={:?} render={:?} second={:?} close={:?}",
            open - probe,
            decode - open,
            render - decode,
            warm - render,
            start.elapsed() - warm
        );
        compare_frame(&mut reference, &picture);
        assert_eq!(
            picture.dimensions(),
            first.transform(Default::default()).size
        );
    }
}

fn compare_frame(reference: &mut Option<plico::Bitmap>, image: &plico::Bitmap) {
    let first = reference.get_or_insert_with(|| image.clone());
    assert_eq!(first.dimensions(), image.dimensions());
    // Independently initialized renderers can dither 8-bit output differently.
    let max_delta = image
        .pixels()
        .iter()
        .zip(first.pixels())
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    eprintln!("first-frame max channel delta={max_delta}");
    assert!(max_delta <= 1);
}

pub(crate) fn verify_hdr(
    path: &std::ffi::CStr,
    check: impl FnOnce(&mut dyn FnMut(crate::playback::VideoSettings) -> plico::Bitmap),
) {
    let renderer = renderer();
    let mut video =
        SharedVideo::open(renderer.external_gpu_context(), path, Default::default()).unwrap();
    let frame = video.next().unwrap().unwrap();
    check(&mut |settings| {
        let surface = video.render(frame.transform(settings), settings).unwrap();
        super::capture(&renderer.external_gpu_context(), &surface).unwrap()
    });
}
