use super::*;
use crate::playback::{ToneMap, VideoSettings};
use std::ffi::CString;

fn ramp(image: &Bitmap) -> [u8; 16] {
    assert_eq!(image.dimensions(), [640, 360]);
    std::array::from_fn(|i| {
        let offset = (640 * 180 + i * 40 + 20) * 4;
        let p = &image.pixels()[offset..][..4];
        assert!(
            p[0].abs_diff(p[1]) <= 3 && p[1].abs_diff(p[2]) <= 3 && p[3] == 255,
            "{p:?}"
        );
        p[0]
    })
}

#[test]
#[ignore = "tools/test-hdr.sh generates Main 10 HEVC ramps"]
fn hdr_ramps() {
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_HDR").unwrap());
    for (transfer, hdr) in [
        ("smpte2084", Some("PQ")),
        ("arib-std-b67", Some("HLG")),
        ("bt709", None),
    ] {
        let path = CString::new(
            root.join(format!("{transfer}.mp4"))
                .as_os_str()
                .as_encoded_bytes(),
        )
        .unwrap();
        let tracks = crate::ffmpeg::Input::open(&path).unwrap().tracks();
        assert_eq!(tracks.video().and_then(|v| v.hdr), hdr);
        let mut video = Video::open(&path).unwrap();
        let frame = video.next().unwrap().unwrap();
        let curves = [
            ToneMap::Auto,
            ToneMap::Bt2390,
            ToneMap::Reinhard,
            ToneMap::Hable,
            ToneMap::Auto,
        ];
        let samples = curves.map(|tone_map| {
            let settings = VideoSettings {
                tone_map,
                ..Default::default()
            };
            let values = ramp(&video.render(&frame, settings).unwrap());
            eprintln!("{transfer} {}: {values:?}", tone_map as u8);
            assert!(values[0] <= 5 && values[15] >= 220);
            // Preserve distinct highlights rather than clipping to one white level.
            assert!(values[15] > values[14] && values[14] > values[13]);
            assert!(values.windows(2).all(|p| p[1].saturating_add(2) >= p[0]));
            values
        });
        assert_eq!(samples[0], samples[4]);
        if hdr.is_some() {
            for i in 1..4 {
                assert!(
                    samples[i][6..12]
                        .iter()
                        .zip(&samples[0][6..12])
                        .any(|(a, b)| a.abs_diff(*b) > 3)
                );
            }
        } else {
            assert!(samples.iter().all(|row| *row == samples[0]));
        }
        #[cfg(target_os = "linux")]
        if std::env::var_os("PLICO_TEST_GPU").is_some() {
            crate::gpu::tests::verify_hdr(hdr.is_some(), &path, |render| {
                for (tone_map, expected) in curves.into_iter().zip(samples) {
                    let mapped = ramp(&render(VideoSettings {
                        tone_map,
                        ..Default::default()
                    }));
                    assert!(
                        mapped.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 4),
                        "{transfer}: {mapped:?} vs {expected:?}"
                    );
                }
            });
        }
    }
}
