use super::*;
use crate::playback::{Deinterlace, VideoSettings};
use std::ffi::CString;

#[test]
#[ignore = "tools/test-fields.sh generates three MPEG-2 field orders"]
fn deinterlace_fields() {
    use Deinterlace::*;
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_FIELDS").unwrap());
    for (name, expected) in [("tff", Top), ("bff", Bottom), ("progressive", Off)] {
        let path = CString::new(
            root.join(format!("{name}.mkv"))
                .as_os_str()
                .as_encoded_bytes(),
        )
        .unwrap();
        let mut video = Video::open(&path).unwrap();
        let frame = video.next().unwrap().unwrap();
        for mode in [Auto, Off, Top, Bottom, Auto] {
            let settings = VideoSettings {
                deinterlace: mode,
                ..Default::default()
            };
            let image = video.render(&frame, settings).unwrap();
            assert_eq!(image.dimensions(), [320, 240]);
            // Check adjacent rows across the frame, including block boundaries.
            for y in 2..238 {
                let light = match if mode == Auto { expected } else { mode } {
                    Top => false,
                    Bottom => true,
                    Off => y % 2 == 1,
                    Auto => unreachable!(),
                };
                let red = image.pixels()[(320 * y + 160) * 4];
                assert!(
                    if light { red > 190 } else { red < 55 },
                    "{name} mode={} y={y} red={red}",
                    mode as u8
                );
            }
        }
    }
}

#[test]
#[ignore = "tools/test-fields.sh generates static lines and a moving edge"]
fn deinterlace_fields_adaptive() {
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_FIELDS").unwrap());
    let settings = VideoSettings {
        adaptive_fields: true,
        ..Default::default()
    };
    for name in ["tff", "bff", "moving"] {
        let path = CString::new(
            root.join(format!("{name}.mkv"))
                .as_os_str()
                .as_encoded_bytes(),
        )
        .unwrap();
        let mut video = Video::open(&path).unwrap();
        for n in 0..6 {
            let frame = video.next().unwrap().unwrap().first(settings.deinterlace);
            assert_eq!(frame.position(), Duration::from_millis(40 * n));
            for (field_index, field) in [frame, frame.following().unwrap()].into_iter().enumerate()
            {
                let image = video.render(&field, settings).unwrap();
                if n == 0 && field_index == 0 {
                    video.warm_fields(field, settings);
                    let repeated = video.render(&field, settings).unwrap();
                    assert!(
                        image.pixels() == repeated.pixels(),
                        "{name} first field changed"
                    );
                }
                let red = |x: usize, y: usize| image.pixels()[(320 * y + x) * 4];
                if n == 0 || n == 5 {
                    // Clip boundaries lack a temporal neighbor and bob instead.
                    assert_eq!(red(12, 100) > 128, red(12, 101) > 128);
                } else {
                    let lines = [red(12, 100), red(12, 101)];
                    assert!(
                        lines[0] < 55 && lines[1] > 190,
                        "{name} frame {n} field {field_index}: {lines:?}"
                    );
                    if name == "moving" {
                        let x = 84 + n as usize * 16;
                        for y in 100..110 {
                            assert_eq!(
                                red(x, y) > 128,
                                field_index == 1,
                                "frame {n} field {field_index} y {y}"
                            );
                        }
                    }
                }
            }
        }
        assert!(video.next().unwrap().is_none());
        video.seek(Duration::ZERO).unwrap();
        let first = video.next().unwrap().unwrap();
        assert_eq!(first.position(), Duration::ZERO);
        video.render(&first, settings).unwrap();
        let second = video.next().unwrap().unwrap();
        video.render(&second, settings).unwrap();
        let previous = video.previous(second.position()).unwrap().unwrap();
        assert_eq!(previous.position(), first.position());
        video.render(&previous, settings).unwrap();
        assert_eq!(video.next().unwrap().unwrap().position(), second.position());
    }
}
