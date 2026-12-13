use super::*;
use crate::ffmpeg::Resampler;
use std::sync::Arc;

#[test]
fn bounded_window_never_discards_unread_packets() {
    let mut window = Window::default();
    window.cursors.push(Cursor { stream: 1, next: 0 });
    // Empty packets exercise the packet-count limit independent of bytes.
    let scratch = Packet(unsafe { av_packet_alloc() });
    assert!(!scratch.0.is_null());
    for _ in 0..MAX_PACKETS {
        unsafe {
            (*scratch.0).stream_index = 1;
        }
        window.append(scratch.0).unwrap();
    }
    assert!(window.append(scratch.0).is_err());
    window.cursors[0].next = 1;
    window.append(scratch.0).unwrap();
    assert_eq!(window.packets.len(), MAX_PACKETS);
    assert_eq!(window.cursors[0].next, 0);
    assert_eq!(window.packets[0].get().stream_index, 1);
}

#[test]
#[ignore = "run tools/test-tracks.sh with FFmpeg"]
fn media_tracks_single_http_read_replays_both_audio_streams() {
    let file = std::env::var_os("PLICO_TEST_TRACKS").unwrap();
    let data = std::fs::read(file).unwrap();
    assert!(data.len() < HISTORY_BYTES);
    let (url, server) = test_http::serve_once("tracks.mkv", data);
    let cancel = Arc::new(StreamIo::new(|_| {}));
    let input = Input::from_source(Source {
        path: &url,
        io: Some(&cancel),
    })
    .unwrap();
    let tracks = input.tracks();
    let shared = SharedInput::new(input, &tracks);
    let mut video = shared.video().unwrap();
    let mut audio = shared.audio(tracks.audio[0].index).unwrap();
    assert!(shared.audio(tracks.audio[0].index).is_err());
    // Read ahead in both directions. The audio cursor must not skip the
    // beginning when the video decoder has already requested later packets.
    for _ in 0..24 {
        video.next().unwrap().unwrap();
    }
    assert!(audio.receive().unwrap());
    assert!(audio.pts.abs() < 30000);
    while audio.receive().unwrap() {}
    let next = video.next().unwrap().unwrap();
    assert!(next.position().abs_diff(Duration::from_secs(1)) < Duration::from_millis(10));
    while video.next().unwrap().is_some() {}
    server.join().unwrap();
    drop(audio);
    for (i, hz) in [(1, 880), (0, 440), (1, 880)] {
        let mut audio = shared.audio(tracks.audio[i].index).unwrap();
        let at = Duration::from_secs(5);
        video.seek(at).unwrap();
        audio.seek(at).unwrap();
        let picture = video.next().unwrap().unwrap();
        assert!(picture.position().abs_diff(at) < Duration::from_millis(10));
        let mut pcm = Resampler::default();
        let mut samples = Vec::new();
        while samples.len() < 24000 {
            assert!(pcm.fill(&mut audio, 48000).unwrap());
            let skip = (240000_i64 - pcm.start).max(0) as usize;
            samples.extend(pcm.samples.iter().skip(skip).map(|s| s[0]));
        }
        let crossings = samples[..24000]
            .windows(2)
            .filter(|s| s[0] < 0. && s[1] >= 0.)
            .count();
        assert!(
            crossings.abs_diff(hz / 2) <= 1,
            "{crossings} crossings for {hz} Hz"
        );
    }
}
