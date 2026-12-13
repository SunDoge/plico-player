pub(crate) const AUDIO_EXTENSIONS: &[&str] = &[
    "aac", "ac3", "aif", "aiff", "alac", "ape", "caf", "dts", "eac3", "flac", "m4a", "m4b", "mka",
    "mp3", "oga", "ogg", "opus", "wav", "wma",
];

pub(crate) const SUBTITLE_EXTENSIONS: [&str; 7] = ["srt", "vtt", "ass", "ssa", "sup", "lrc", "idx"];

fn vobsub_pair(path: &std::path::Path) -> bool {
    let regular = |p: &std::path::Path| p.symlink_metadata().is_ok_and(|m| m.is_file());
    regular(path) && regular(&path.with_extension("sub"))
}

pub(crate) fn subtitle_format(path: &std::path::Path) -> Option<usize> {
    let ext = path.extension()?.to_str()?;
    SUBTITLE_EXTENSIONS
        .iter()
        .position(|known| ext.eq_ignore_ascii_case(known))
}

mod decoder;
#[cfg(test)]
pub(crate) use decoder::Chapter;
#[cfg(test)]
pub(crate) use decoder::test_http::serve_once;
mod resample;
mod tempo;
pub(crate) use tempo::Tempo;
#[cfg(target_os = "linux")]
mod vulkan;

#[allow(dead_code, non_camel_case_types, non_upper_case_globals, non_snake_case, clippy::all)]
#[rustfmt::skip]
mod sys;

// AVERROR(EAGAIN) follows the target OS, not the machine generating the bindings.
const PLAYER_AGAIN: i32 = -libc::EAGAIN;

pub(crate) use decoder::{
    AssScript, Captions, Cue, Decoder, Indexed, Input, RenderFrames, ReplayLevels, SharedInput,
    Source, StreamIo, Track, Tracks, download_subtitle, subtitle_suffix,
};
pub(crate) use resample::Resampler;

fn check(code: i32) -> Result<i32, String> {
    if code >= 0 {
        return Ok(code);
    }
    let mut text = [0; 128];
    // SAFETY: av_strerror receives the full writable buffer size.
    unsafe {
        if sys::av_strerror(code, text.as_mut_ptr(), text.len()) < 0 {
            return Err(format!("FFmpeg error {code}"));
        }
        Err(std::ffi::CStr::from_ptr(text.as_ptr())
            .to_string_lossy()
            .into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::CString, time::Duration};

    #[test]
    fn empty_decoder_requests_input_with_target_errno() {
        use super::sys::*;
        use std::ptr::null_mut;
        // SAFETY: the open decoder and fresh frame are exclusively owned here.
        // No packet has been submitted, so receive must request more input.
        let result = unsafe {
            let codec = avcodec_find_decoder_by_name(c"h264".as_ptr());
            assert!(!codec.is_null());
            let mut ctx = avcodec_alloc_context3(codec);
            assert!(!ctx.is_null());
            let mut frame = av_frame_alloc();
            assert!(!frame.is_null());
            let opened = avcodec_open2(ctx, codec, null_mut());
            let result = (opened >= 0).then(|| avcodec_receive_frame(ctx, frame));
            av_frame_free(&mut frame);
            avcodec_free_context(&mut ctx);
            check(opened).unwrap();
            result.unwrap()
        };
        assert_eq!(result, PLAYER_AGAIN);
    }

    #[test]
    #[ignore = "run tools/test-tracks.sh with the FFmpeg CLI"]
    fn media_tracks_decode_distinct_audio_and_synchronized_captions() {
        let file = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
        let path = CString::new(file.as_os_str().as_encoded_bytes()).unwrap();
        let tracks = Input::open(&path).unwrap().tracks();
        assert_eq!(tracks.audio.len(), 2);
        assert_eq!(
            tracks.video().map(|v| v.description.as_str()),
            Some("h264 · 320 × 180 · 24.000 fps")
        );
        assert!(tracks.container.as_deref().unwrap().contains("Matroska"));
        assert!(tracks.bitrate > 0);
        assert_eq!(
            tracks.audio[0].audio_format.as_deref(),
            Some("44100 Hz · 1 ch")
        );
        assert_eq!(tracks.chapters[1].title, "Main");
        assert_eq!(tracks.chapters[1].start, Duration::from_secs(5));
        assert!(tracks.audio[1].label.contains("jpn"));
        use crate::language::Language;
        assert_eq!(
            tracks.preferred_audio(Language::Japanese),
            Some(tracks.audio[1].index)
        );
        assert_eq!(
            tracks.preferred_audio(Language::English),
            Some(tracks.audio[0].index)
        );
        assert_eq!(
            tracks.preferred_audio(Language::French),
            tracks.default_audio
        );

        for (track, hz) in tracks.audio.iter().zip([440, 880]) {
            let mut decoder = Input::open(&path)
                .unwrap()
                .audio_track(track.index)
                .unwrap();
            decoder.seek(Duration::from_secs(5)).unwrap();
            let mut pcm = Resampler::default();
            let mut samples = Vec::new();
            while samples.len() < 24000 {
                assert!(pcm.fill(&mut decoder, 48000).unwrap());
                samples.extend(pcm.samples.iter().map(|s| s[0]));
            }
            let crossings = samples[..24000]
                .windows(2)
                .filter(|pair| pair[0] < 0. && pair[1] >= 0.)
                .count();
            assert!(
                crossings.abs_diff(hz / 2) <= 1,
                "{crossings} crossings for {hz} Hz"
            );
        }

        let sidecar = CString::new(
            file.with_file_name("cues.srt")
                .as_os_str()
                .as_encoded_bytes(),
        )
        .unwrap();
        for (source, index) in [(&path, tracks.subtitles[0].index), (&sidecar, -1)] {
            let mut captions =
                Captions::open(Source::local(source), index, None, Duration::ZERO, None).unwrap();
            assert!(captions.at(Duration::from_millis(300)).unwrap().is_none());
            for (sec, expected) in [
                (2, "First line, test\n字幕测试"),
                (6, "Second chapter"),
                (1, "First line, test\n字幕测试"),
            ] {
                let at = Duration::from_secs(sec);
                captions
                    .seek(at)
                    .unwrap_or_else(|e| panic!("{index} at {sec}: {e}"));
                while captions.needs_data(at) {
                    captions.at(at).unwrap();
                }
                assert_eq!(captions.at(at).unwrap().as_deref(), Some(expected));
            }
            for sec in [11, 0, 6] {
                let at = Duration::from_secs(sec);
                captions.seek(at).unwrap();
                while captions.needs_data(at) {
                    captions.at(at).unwrap();
                }
                assert_eq!(
                    captions.at(at).unwrap().as_deref(),
                    (sec == 6).then_some("Second chapter")
                );
            }
        }
    }
}
