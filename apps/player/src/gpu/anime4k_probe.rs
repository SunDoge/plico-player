//! Shared-texture comparison against libplacebo, using the same decoded frame.
//! Force the reference GLSL path, then measure the normal playback path.
use super::{capture, surface::SharedVideo, tests::renderer};
use crate::playback::{Anime4k, VideoSettings};
use plico_wgpu::ExternalGpuContext;
use std::{ffi::CString, time::Instant};
use wgpu::PollType;

fn time(gpu: &ExternalGpuContext, mut draw: impl FnMut()) -> f64 {
    let finish = || gpu.device.poll(PollType::wait_indefinitely()).unwrap();
    for _ in 0..4 {
        draw();
    }
    finish();
    let mut runs = [0.; 5];
    for run in &mut runs {
        let start = Instant::now();
        for _ in 0..32 {
            draw();
        }
        finish();
        *run = start.elapsed().as_secs_f64() * 1000. / 32.;
    }
    runs.sort_by(f64::total_cmp);
    runs[2]
}

#[test]
#[ignore = "run tools/test-anime4k.sh with a Vulkan Video adapter"]
fn compare_anime4k_wgsl() {
    let path = CString::new(
        std::env::var_os("PLICO_TEST_VIDEO")
            .unwrap()
            .as_encoded_bytes(),
    )
    .unwrap();
    let renderer = renderer();
    let gpu = renderer.external_gpu_context();
    let mut video = SharedVideo::open(gpu.clone(), &path, Default::default()).unwrap();
    let frame = video.next().unwrap().unwrap();
    for anime4k in [Anime4k::Light, Anime4k::Balanced, Anime4k::Quality] {
        let settings = VideoSettings {
            anime4k,
            ..Default::default()
        };
        let reference = video
            .render_glsl(frame.transform(settings), settings)
            .unwrap();
        let glsl = time(&gpu, || {
            video
                .render_glsl(frame.transform(settings), settings)
                .unwrap();
        });
        let reference = capture(&gpu, &reference).unwrap();
        let output = video.render(frame.transform(settings), settings).unwrap();
        assert!(video.using_wgsl());
        let wgsl = time(&gpu, || {
            video.render(frame.transform(settings), settings).unwrap();
        });
        let result = capture(&gpu, &output).unwrap();
        assert_eq!(result.dimensions(), reference.dimensions());
        let mut histogram = [0usize; 256];
        for (lhs, rhs) in result
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reference.pixels().as_chunks::<4>().0)
        {
            for i in 0..3 {
                histogram[usize::from(lhs[i].abs_diff(rhs[i]))] += 1;
            }
        }
        let n = histogram.iter().sum::<usize>();
        let mae = histogram
            .iter()
            .enumerate()
            .map(|(i, c)| i * c)
            .sum::<usize>() as f64
            / n as f64;
        let mut seen = 0;
        let p99 = histogram
            .iter()
            .position(|c| {
                seen += c;
                seen * 100 >= 99 * n
            })
            .unwrap();
        eprintln!(
            "Model {} {:?} GLSL {glsl:.3} ms, WGSL {wgsl:.3} ms, RGB MAE {mae:.3}, P99 {p99}",
            anime4k as u8,
            result.dimensions()
        );
        assert!(mae < 2.0 && p99 <= 8);
    }
}
