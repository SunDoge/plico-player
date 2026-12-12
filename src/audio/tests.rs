use super::*;
use std::{ffi::CString, thread};

#[test]
fn pause_mute_and_underrun_preserve_the_audio_clock() {
    let mut q = Queue::new(48_000);
    q.samples.extend([[0.5, -0.5], [0.7, 0.3]]);
    let now = Instant::now();
    let mut data = [0_f32; 2];
    q.output(&mut data, 2, now);
    assert_eq!(q.samples.len(), 2);
    q.playing = true;
    q.muted = true;
    q.output(&mut data, 2, now);
    assert_eq!(data, [0., 0.]);
    assert_eq!(q.cursor, 1);
    q.muted = false;
    q.output(&mut data, 2, now);
    assert_eq!(data, [0.7, 0.3]);
    assert_eq!(q.position(now), 1);
    q.output(&mut data, 2, now);
    assert_eq!(q.position(now + Duration::from_secs(1)), 2);
}

#[test]
fn resample_mono_drain_and_seek() {
    // 100 ms of mono signed PCM at 44.1 kHz.
    let mut wav = b"RIFF".to_vec();
    wav.extend(8856_u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    for value in [16_u32, 0x0001_0001, 44_100, 88_200, 0x0010_0002] {
        wav.extend(value.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend(8820_u32.to_le_bytes());
    for _ in 0..4410 {
        wav.extend(4096_i16.to_le_bytes());
    }
    let file = std::env::temp_dir().join(format!("plico-resample-{}.wav", std::process::id()));
    std::fs::write(&file, wav).unwrap();
    let path = CString::new(file.as_os_str().as_encoded_bytes()).unwrap();
    let mut decoder = Decoder::audio(&path).unwrap().unwrap();
    for _ in 0..2 {
        let mut pcm = Resampler::default();
        let mut total = 0;
        while pcm.fill(&mut decoder, 48_000).unwrap() {
            total += pcm.samples.len();
            assert!(pcm.samples.iter().all(|[l, r]| l == r && *l > 0.05));
        }
        assert_eq!(total, 4800);
        decoder.seek(Duration::ZERO).unwrap();
    }
    drop(decoder);
    std::fs::remove_file(file).unwrap();
}

#[test]
#[ignore = "requires a CPAL audio device and PLICO_TEST_AUDIO with at least 3s of sound"]
fn cpal_play_pause_seek_and_mute() {
    let path = CString::new(std::env::var("PLICO_TEST_AUDIO").unwrap()).unwrap();
    let mut audio = Audio::open(&path).unwrap().unwrap();
    let play = |audio: &mut Audio, muted, ms| {
        audio.mute(muted);
        audio.play(true);
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            audio.tick().unwrap().unwrap();
            thread::sleep(Duration::from_millis(8));
        }
        audio.tick().unwrap().unwrap()
    };
    let first = play(&mut audio, false, 1000);
    assert!(first > Duration::from_millis(400), "{first:?}");
    audio.play(false);
    let cursor = audio.queue.lock().unwrap().cursor;
    thread::sleep(Duration::from_millis(350));
    assert_eq!(audio.queue.lock().unwrap().cursor, cursor);
    audio.seek(Duration::from_secs(2)).unwrap();
    assert!(audio.queue.lock().unwrap().samples.is_empty());
    assert!(play(&mut audio, true, 750) > Duration::from_millis(2300));
    assert!(play(&mut audio, false, 750) > Duration::from_millis(3000));
}
