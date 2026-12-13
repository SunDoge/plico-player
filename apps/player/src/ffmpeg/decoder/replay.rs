//! Resolve ReplayGain once per audio decoder, before entering the CPAL callback.
use super::*;

#[derive(Default, Clone, Copy)]
pub(crate) struct ReplayLevels {
    pub track: Option<f32>,
    pub album: Option<f32>,
}

fn level(db: f32, peak: Option<f32>) -> Option<f32> {
    if !db.is_finite() || !(-100. ..=100.).contains(&db) {
        return None;
    }
    let gain = 10_f32.powf(db.min(12.) / 20.);
    let limit = peak
        .filter(|p| p.is_finite() && *p > 0.)
        .map_or(f32::INFINITY, f32::recip);
    Some(gain.min(limit))
}

fn parse(raw: &str) -> Option<f32> {
    if let Some((value, unit)) = raw.split_at_checked(raw.len().saturating_sub(2))
        && unit.eq_ignore_ascii_case("db")
    {
        value.trim_end().parse().ok()
    } else {
        raw.parse().ok()
    }
}

impl Decoder {
    pub(crate) fn replay_levels(&self) -> ReplayLevels {
        // SAFETY: decode_with validated this stream index. The demuxer owns
        // both dictionaries and codec parameters throughout this borrow.
        unsafe {
            let input = &*self.input;
            let stream = &**input.streams.add(self.index as usize);
            let params = &*stream.codecpar;
            let side = av_packet_side_data_get(
                params.coded_side_data,
                params.nb_coded_side_data,
                AV_PKT_DATA_REPLAYGAIN,
            );
            let replay = side
                .as_ref()
                .filter(|s| !s.data.is_null() && s.size >= size_of::<AVReplayGain>())
                .map(|s| s.data.cast::<AVReplayGain>().read_unaligned());
            let tag = |name: &CStr| {
                tracks::tag(stream.metadata, name)
                    .or_else(|| tracks::tag(input.metadata, name))
                    .and_then(|value| parse(&value))
            };
            let read = |pair: Option<(i32, u32)>, gain, peak| {
                // FFmpeg uses 100000 units per dB and per full-scale peak.
                let db = pair
                    .filter(|(g, _)| *g != i32::MIN)
                    .map(|(g, _)| g as f32 / 100_000.)
                    .or_else(|| tag(gain))?;
                let peak = pair
                    .filter(|(_, p)| *p != 0)
                    .map(|(_, p)| p as f32 / 100_000.)
                    .or_else(|| tag(peak));
                level(db, peak)
            };
            ReplayLevels {
                track: read(
                    replay.as_ref().map(|r| (r.track_gain, r.track_peak)),
                    c"REPLAYGAIN_TRACK_GAIN",
                    c"REPLAYGAIN_TRACK_PEAK",
                ),
                album: read(
                    replay.as_ref().map(|r| (r.album_gain, r.album_peak)),
                    c"REPLAYGAIN_ALBUM_GAIN",
                    c"REPLAYGAIN_ALBUM_PEAK",
                ),
            }
        }
    }
}

#[test]
fn metadata_is_bounded_and_accepts_common_units() {
    assert_eq!(parse("-2.50 dB"), Some(-2.5));
    assert_eq!(parse("+1.0DB"), Some(1.));
    assert_eq!(parse("0.42"), Some(0.42));
    assert_eq!(parse("坏"), None);
    assert_eq!(level(f32::NAN, None), None);
    assert_eq!(level(f32::INFINITY, None), None);
    assert_eq!(level(50., None), level(12., None));
    assert_eq!(level(10., Some(0.8)), Some(1.25));
}
