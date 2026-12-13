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
    q.gain = 0.;
    q.output(&mut data, 2, now);
    assert_eq!(data, [0., 0.]);
    assert_eq!(q.cursor, 1);
    q.gain = 0.5;
    q.output(&mut data, 2, now);
    assert_eq!(data, [0.35, 0.15]);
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
    let input = crate::ffmpeg::Input::open(&path).unwrap();
    let tracks = input.tracks();
    assert!(!tracks.has_video && tracks.cover.is_none());
    assert_eq!(input.info(), (Some(Duration::from_millis(100)), true));
    let mut decoder = input.audio_track(tracks.default_audio.unwrap()).unwrap();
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
        audio.set_gain(if muted { 0. } else { 1. });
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
    audio
        .retime(Duration::from_secs(2), Speed::NORMAL, 0, None)
        .unwrap();
    assert!(audio.queue.lock().unwrap().samples.is_empty());
    assert!(play(&mut audio, true, 750) > Duration::from_millis(2300));
    assert!(play(&mut audio, false, 750) > Duration::from_millis(3000));
}

#[test]
#[ignore = "requires CPAL and PLICO_TEST_AUDIO with at least six seconds of audio"]
fn cpal_speed_clock_after_seek() {
    let path = CString::new(std::env::var("PLICO_TEST_AUDIO").unwrap()).unwrap();
    let mut audio = Audio::open(&path).unwrap().unwrap();
    audio.set_gain(0.);
    for speed in [
        Speed::DOUBLE,
        Speed::HALF,
        Speed::NORMAL,
        Speed::MIN,
        Speed::from_factor(1.37).unwrap(),
        Speed::MAX,
    ] {
        audio.play(false);
        audio.retime(Duration::ZERO, speed, 0, None).unwrap();
        let start = Duration::from_millis(600);
        audio.retime(start, speed, 0, None).unwrap();
        assert_eq!(audio.tick().unwrap(), Some(start));
        audio.play(true);
        let wall = Instant::now();
        let mut first = None;
        while wall.elapsed() < Duration::from_millis(1100) {
            let media = audio.tick().unwrap().unwrap();
            if wall.elapsed() >= Duration::from_millis(300) {
                first.get_or_insert((Instant::now(), media));
            }
            thread::sleep(Duration::from_millis(5));
        }
        let (instant, from) = first.unwrap();
        let delta = audio.tick().unwrap().unwrap() - from;
        let observed = delta.as_secs_f64() / instant.elapsed().as_secs_f64();
        eprintln!("{} observed {observed:.3}x", speed.label());
        assert!((observed - speed.factor()).abs() < 0.15, "{observed}");
    }
}

#[test]
#[ignore = "run tools/test-music.sh with a private audio sink"]
fn audio_delay_moves_samples_without_moving_the_clock() {
    let file =
        std::path::PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap()).join("sync.wav");
    let path = CString::new(file.as_os_str().as_encoded_bytes()).unwrap();
    let mut audio = Audio::open(&path).unwrap().unwrap();
    // CPAL remains paused. Inspect exactly what the next callback would consume.
    // The fixture starts with a 100 ms tone, then a second tone starts at 1 s.
    for (position, delay, speed, expected) in [
        (0, 50, Speed::NORMAL, 50),
        (950, 50, Speed::NORMAL, 100),
        (950, -50, Speed::NORMAL, 0),
        (950, 0, Speed::NORMAL, 50),
        (900, 100, Speed::DOUBLE, 100),
        (990, 40, Speed::HALF, 100),
    ] {
        let at = Duration::from_millis(position);
        audio.retime(at, speed, delay, None).unwrap();
        assert_eq!(audio.tick().unwrap(), Some(at));
        let queue = audio.queue.lock().unwrap();
        let onset = queue
            .samples
            .iter()
            .position(|[l, _]| l.abs() > 0.01)
            .unwrap();
        let ms = (1000 * onset as u64) / u64::from(queue.rate);
        eprintln!(
            "{position}ms {} delay {delay:+}ms, onset {ms}ms (expected {expected}ms)",
            speed.label()
        );
        assert!(ms.abs_diff(expected) <= 1);
        assert_eq!(queue.cursor, 0);
    }
}

#[test]
fn equalizer_centers_and_stereo_isolation() {
    for rate in [44100, 48000, 96000] {
        for (i, hz) in FREQUENCIES.into_iter().enumerate() {
            let mut eq = equalizer::Processor::new(rate);
            let mut settings = Equalizer {
                enabled: true,
                preamp: -3,
                ..Default::default()
            };
            settings.bands[i] = if i % 2 == 0 { 6 } else { -6 };
            eq.set(settings);
            eq.reset();
            let mut tone: Vec<_> = (0..rate / 2)
                .map(|n| {
                    let phase =
                        std::f64::consts::TAU * f64::from(hz) * f64::from(n) / f64::from(rate);
                    [phase.sin() as f32 * 0.1, 0.]
                })
                .collect();
            let energy = |data: &[Stereo]| {
                data[data.len() / 2..]
                    .iter()
                    .map(|s| f64::from(s[0]).powi(2))
                    .sum::<f64>()
            };
            let dry = energy(&tone);
            for block in tone.chunks_mut(257) {
                eq.process(block);
            }
            let gain = 10. * (energy(&tone) / dry).log10();
            assert!(
                (gain - f64::from(settings.preamp + settings.bands[i])).abs() < 0.02,
                "{rate} {hz} {gain}"
            );
            assert!(tone.iter().all(|s| s[1] == 0.));
            eq.reset();
            let mut silence = [[0.; 2]; 100];
            eq.process(&mut silence);
            assert_eq!(silence, [[0.; 2]; 100]);
        }
    }
}

#[test]
fn equalizer_changes_fade_and_bypass_is_exact() {
    let mut processor = equalizer::Processor::new(32000);
    let mut settings = Equalizer {
        enabled: true,
        preamp: -6,
        ..Default::default()
    };
    settings.bands[9] = 12; // exactly Nyquist; never instantiate this filter
    processor.set(settings);
    let mut samples = [[0.5, -0.5]; 640];
    processor.process(&mut samples);
    assert!((samples[0][0] - 0.5).abs() < 0.001);
    assert!((samples[319][0] - 0.25059).abs() < 0.0001);
    assert!(samples.windows(2).all(|w| w[0][0] >= w[1][0]));
    settings.enabled = false;
    processor.set(settings);
    let mut bypass = [[0.5, -0.5]; 640];
    processor.process(&mut bypass);
    assert_eq!(&bypass[320..], &[[0.5, -0.5]; 320]);
    let mut q = Queue::new(48000);
    q.playing = true;
    q.samples.extend([[4., -3.], [0.5, -0.5]]);
    let mut output = [0_f32; 4];
    q.output(&mut output, 2, Instant::now());
    assert_eq!(output, [1., -1., 0.5, -0.5]);
    assert_eq!(q.cursor, 2);
}

#[test]
#[ignore = "run tools/test-music.sh with its private sound device"]
fn equalizer_after_retime() {
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let path = CString::new(root.join("song.mp3").as_os_str().as_encoded_bytes()).unwrap();
    let mut audio = Audio::open(&path).unwrap().unwrap();
    for speed in [Speed::NORMAL, Speed::FASTER, Speed::HALF] {
        let mut measure = |enabled| {
            let mut config = Equalizer {
                enabled,
                ..Default::default()
            };
            config.bands[4] = -6;
            audio.set_equalizer(config);
            let start = Duration::from_millis(500);
            audio.retime(start, speed, 0, None).unwrap();
            assert_eq!(audio.tick().unwrap(), Some(start));
            let q = audio.queue.lock().unwrap();
            assert_eq!(q.cursor, 0);
            let n = q.samples.len();
            assert!(n > 1000);
            (
                n,
                q.samples
                    .iter()
                    .skip(n / 2)
                    .map(|f| f64::from(f[0]).powi(2))
                    .sum::<f64>(),
            )
        };
        let (n, dry) = measure(false);
        let (m, wet) = measure(true);
        assert_eq!(m, n);
        let db = 10. * (wet / dry).log10();
        assert!((-6.0..-4.5).contains(&db), "{} {db}", speed.label());
    }
}

#[test]
#[ignore = "run tools/test-music.sh with a private audio sink"]
fn switch_output_device_after_callback_failure() {
    let file =
        std::path::PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap()).join("sync.wav");
    let path = CString::new(file.as_os_str().as_encoded_bytes()).unwrap();
    let mut audio = Audio::open(&path).unwrap().unwrap();
    audio.set_gain(0.3);
    audio.set_mix(Mix {
        channels: Channels::Right,
        balance: -50,
        ..Mix::default()
    });
    audio
        .retime(Duration::from_secs(1), Speed::DOUBLE, 50, None)
        .unwrap();
    audio.tick().unwrap();
    let buffered = audio.queue.lock().unwrap().samples.len();
    assert!(buffered > 0);
    let error = || cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable);
    audio.recover(error()).unwrap();
    assert_eq!(audio.queue.lock().unwrap().samples.len(), buffered);
    assert!(audio.recover(error()).is_err());
    assert!(audio.disconnected());
    let rate = if audio.queue.lock().unwrap().rate == 48_000 {
        44_100
    } else {
        48_000
    };
    let queue = Arc::new(Mutex::new(Queue::new(rate)));
    let position = Duration::from_secs(1);
    audio
        .change_rate(queue, Equalizer::default(), position, 50)
        .unwrap();
    let mut q = audio.queue.lock().unwrap();
    assert_eq!(q.mixer.apply([0., 1.]), [1., 0.5]);
    assert_eq!(q.rate, rate);
    assert!(q.samples.is_empty());
    assert_eq!(q.gain, 0.3);
    assert_eq!(audio.origin, position);
    assert!(audio.speed == Speed::DOUBLE);
    assert_eq!(
        audio.source_cursor,
        (f64::from(q.rate) * 0.95).round() as i64
    );
    drop(q);
    audio.tick().unwrap();
    assert!(!audio.queue.lock().unwrap().samples.is_empty());
    audio
        .switch_output(None, Equalizer::default(), position, 50, || Ok(()))
        .unwrap();
    assert!(!audio.disconnected());
}

#[test]
fn channel_routes_process_buffered_pcm_before_device_conversion() {
    let mut q = Queue::new(48_000);
    q.playing = true;
    q.gain = 0.5;
    for (channels, balance, expected) in [
        (Channels::Stereo, 0, [0.25, -0.125]),
        (Channels::Mono, 0, [0.0625; 2]),
        (Channels::Left, 0, [0.25; 2]),
        (Channels::Right, 0, [-0.125; 2]),
        (Channels::Swap, 0, [-0.125, 0.25]),
        (Channels::Swap, -50, [-0.125, 0.125]),
        (Channels::Left, 100, [0., 0.25]),
        (Channels::Right, -128, [-0.125, 0.]),
    ] {
        q.samples.extend([[0.5, -0.25]; 2]);
        q.mixer.set(
            Mix {
                channels,
                balance,
                ..Mix::default()
            },
            0,
        );
        let mut frame = [0f32; 2];
        q.output(&mut frame, 2, Instant::now());
        assert_eq!(frame, expected);
        q.output(&mut frame[..1], 1, Instant::now());
        assert_eq!(frame[0], (expected[0] + expected[1]) * 0.5);
    }
    assert_eq!(q.cursor, 16);
}

#[test]
fn routing_crossfade_retargets_mid_block_without_jumps() {
    let mut mixer = mix::Mixer::default();
    mixer.set(
        Mix {
            channels: Channels::Swap,
            balance: 0,
            ..Mix::default()
        },
        4,
    );
    assert_eq!(mixer.apply([1., 0.]), [0.75, 0.25]);
    mixer.set(Mix::default(), 2);
    assert_eq!(mixer.apply([1., 0.]), [0.875, 0.125]);
    assert_eq!(mixer.apply([1., 0.]), [1., 0.]);
}

#[test]
#[ignore = "run tools/test-music.sh with its private sound device"]
fn surround_center_reaches_both_speakers() {
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let path = CString::new(root.join("center.wav").as_os_str().as_encoded_bytes()).unwrap();
    let mut audio = Audio::open(&path).unwrap().unwrap();
    audio.tick().unwrap();
    let mut q = audio.queue.lock().unwrap();
    assert!(q.samples.len() >= 1024);
    q.playing = true;
    let mut frames = [0f32; 2048];
    q.output(&mut frames, 2, Instant::now());
    assert!(frames.iter().any(|v| v.abs() > 0.05));
    assert!(
        frames
            .as_chunks::<2>()
            .0
            .iter()
            .all(|s| (s[0] - s[1]).abs() < 1e-5)
    );
}

#[test]
#[ignore = "tools/test-replaygain.sh supplies tagged FLAC and Matroska audio"]
fn replaygain_pcm() {
    use ReplayGain::*;
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_REPLAYGAIN").unwrap());
    let decoder = |name: &str, index| {
        let path = CString::new(root.join(name).as_os_str().as_encoded_bytes()).unwrap();
        crate::ffmpeg::Input::open(&path)
            .unwrap()
            .audio_track(index)
            .unwrap()
    };
    // Consume real decoded samples through the output callback without opening a device.
    let mut audio = Audio::new(decoder("tagged.flac", 0), None, None);
    audio.set_gain(0.5);
    let peak = |audio: &mut Audio| {
        audio.tick().unwrap();
        let mut q = audio.queue.lock().unwrap();
        let mut output = [0f32; 960];
        q.playing = true;
        q.output(&mut output, 2, Instant::now());
        q.playing = false;
        output.into_iter().map(f32::abs).fold(0., f32::max)
    };
    let dry = peak(&mut audio);
    assert!(dry > 0.01);
    let check = |audio: &mut Audio, expected: f32| {
        let ratio = peak(audio) / dry;
        eprintln!("ReplayGain PCM ratio {ratio:.4} expected {expected}");
        assert!((ratio - expected).abs() < 0.002);
    };
    // The reference above was measured at 50% volume.
    audio.set_gain(2.);
    check(&mut audio, 4.);
    audio.set_gain(0.5);
    for (mode, expected) in [(Track, 0.5), (Album, 0.25), (Off, 1.), (Album, 0.25)] {
        audio.set_mix(Mix {
            replay: mode,
            ..Default::default()
        });
        check(&mut audio, expected);
    }
    for (name, index, expected) in [
        ("dual.mka", 0, 1.25),
        ("dual.mka", 1, 0.5),
        ("plain.flac", 0, 1.),
    ] {
        audio
            .retime(Duration::ZERO, Speed::NORMAL, 0, Some(decoder(name, index)))
            .unwrap();
        check(&mut audio, expected);
    }
}

#[test]
fn future_callbacks_do_not_move_the_clock_across_a_device_gap() {
    let mut q = Queue::new(48_000);
    q.playing = true;
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut output = [0_f32; 960];
    // Only 5 ms of the first 10 ms block contain media. Two more blocks
    // are submitted ahead of playback after a gap in the source queue.
    q.samples.extend([[0.25; 2]; 240]);
    q.output(&mut output, 2, start);
    q.samples.extend([[0.5; 2]; 960]);
    q.output(&mut output, 2, at(30));
    q.output(&mut output, 2, at(40));
    for (ms, expected) in [
        (2, 96),
        (5, 240),
        (22, 240),
        (30, 240),
        (35, 480),
        (45, 960),
        (60, 1200),
    ] {
        assert_eq!(q.position(at(ms)), expected, "at {ms} ms");
    }
}

#[test]
fn callback_history_is_bounded_and_delayed_resume_preserves_cursor() {
    let mut q = Queue::new(48_000);
    q.playing = true;
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let capacity = q.anchors.capacity();
    let mut output = [0_f32; 96];
    for ms in 0..200 {
        q.samples.extend([[0.1; 2]; 48]);
        q.output(&mut output, 2, at(ms));
    }
    assert_eq!(q.anchors.capacity(), capacity);
    assert_eq!(q.position(at(200)), 9600);
    q.playing = false;
    q.samples.extend([[0.1; 2]; 48]);
    q.output(&mut output, 2, at(300));
    assert_eq!(q.position(at(400)), 9600);
    q.playing = true;
    q.output(&mut output, 2, at(550));
    assert_eq!(q.position(at(510)), 9600);
    assert_eq!(q.position(at(551)), 9648);
}

#[test]
fn limiter_follows_output_gain_across_callback_boundaries_without_changing_clock() {
    let mut q = Queue::new(48000);
    q.playing = true;
    q.gain = 2.;
    q.samples
        .extend([[1., -0.25], [0.5, -0.25], [1., -0.25], [1., -0.5]]);
    q.mixer.set(
        Mix {
            limiter: true,
            ..Default::default()
        },
        0,
    );
    let now = Instant::now();
    let mut frame = [0f32; 2];
    q.output(&mut frame, 2, now);
    assert_eq!(frame, [1., -0.25]);
    q.output(&mut frame, 2, now);
    assert_eq!(frame, [0.5, -0.25]);
    q.mixer.set(Mix::default(), 0);
    q.output(&mut frame, 2, now);
    assert_eq!(frame, [1., -0.5]);
    let mut mono = Queue::new(48000);
    mono.playing = true;
    mono.gain = 2.;
    mono.mixer.set(
        Mix {
            limiter: true,
            ..Default::default()
        },
        0,
    );
    mono.samples.push_back(q.samples.pop_front().unwrap());
    mono.output(&mut frame[..1], 1, now);
    assert_eq!(frame[0], 0.5);
    assert_eq!(q.cursor, 3);
    assert_eq!(mono.cursor, 1);
}

#[test]
#[ignore = "tools/test-replaygain.sh creates a stereo 20 Hz test signal"]
fn replaygain_pcm_linked_limiter_preserves_stereo_and_low_frequencies() {
    let path = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_REPLAYGAIN").unwrap())
        .join("peak.flac");
    let path = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let decoder = crate::ffmpeg::Input::open(&path)
        .unwrap()
        .audio_track(0)
        .unwrap();
    let mut audio = Audio::new(decoder, None, None);
    audio.set_gain(2.);
    audio.set_mix(Mix {
        limiter: true,
        ..Default::default()
    });
    audio.tick().unwrap();
    audio.play(true);
    // Deliberately avoid aligning callback edges to waveform peaks.
    let mut data = [0f32; 9600];
    for block in data.chunks_mut(514) {
        audio.queue.lock().unwrap().output(block, 2, Instant::now());
    }
    let mut max_error = 0f32;
    for (i, frame) in data.as_chunks::<2>().0.iter().enumerate() {
        let expected = (std::f32::consts::TAU * i as f32 / 2400.).cos();
        max_error = max_error.max((frame[0] - expected).abs());
        assert!((frame[0] + 4. * frame[1]).abs() < 0.0001);
    }
    eprintln!("20 Hz limited waveform maximum error {max_error}");
    assert!(max_error < 0.001);
    assert_eq!(audio.queue.lock().unwrap().cursor, 4800);
    audio.set_mix(Mix::default());
    audio
        .retime(Duration::ZERO, Speed::NORMAL, 0, None)
        .unwrap();
    audio.tick().unwrap();
    audio
        .queue
        .lock()
        .unwrap()
        .output(&mut data[..2], 2, Instant::now());
    assert_eq!(data[0], 1.);
    assert!((data[1] + 0.4).abs() < 0.0001);
}
