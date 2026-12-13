//! Optional local seek hints. Read only the segment directory and Cues, never
//! parse clusters or decode packets here. FFmpeg remains the authority on
//! track selection and actual subtitle contents.
use std::{
    ffi::CStr,
    fs::File,
    io::{Read, Seek, SeekFrom},
    time::Duration,
};

const CUES: u64 = 0x1c53bb6b;
const INFO: u64 = 0x1549a966;
const MAX_INDEX: usize = 8 << 20;

#[derive(Default)]
pub(super) struct Index(Vec<(Duration, Duration)>);

impl Index {
    pub(super) fn load(path: &CStr, origin: i64) -> Option<Self> {
        let path = super::local_path(path)?;
        if !path.extension()?.eq_ignore_ascii_case("mkv") || !path.metadata().ok()?.is_file() {
            return None;
        }
        let mut file = File::open(path).ok()?;
        let mut header = Vec::new();
        (&mut file).take(65536).read_to_end(&mut header).ok()?;
        let mut input = header.as_slice();
        if element(&mut input)?.0 != 0x1a45dfa3 || vint(&mut input, true)? != 0x18538067 {
            return None;
        }
        vint(&mut input, false)?;
        let base = (header.len() - input.len()) as u64;
        let directory = find(input, 0x114d9b74)?;
        let offset = |id| {
            let mut entries = directory;
            while !entries.is_empty() {
                let (kind, entry) = element(&mut entries)?;
                if kind == 0x4dbb && uint(find(entry, 0x53ab)?)? == id {
                    return base.checked_add(uint(find(entry, 0x53ac)?)?);
                }
            }
            None
        };
        let info = section(&mut file, offset(INFO)?, INFO, 65536)?;
        let scale = find(&info, 0x2ad7b1).map_or(Some(1_000_000), uint)?;
        let cues = section(&mut file, offset(CUES)?, CUES, MAX_INDEX)?;
        Self::parse(&cues, scale, origin)
    }

    fn parse(mut cues: &[u8], scale: u64, origin: i64) -> Option<Self> {
        let mut ranges = Vec::new();
        let time = |ticks: u64| {
            let nanos = i128::from(ticks.checked_mul(scale)?) - i128::from(origin) * 1000;
            Some(Duration::from_nanos(nanos.max(0).try_into().ok()?))
        };
        while !cues.is_empty() {
            let (id, mut point) = element(&mut cues)?;
            if id != 0xbb {
                continue;
            }
            let start = uint(find(point, 0xb3)?)?;
            // One CuePoint can carry several tracks. An unrelated track
            // can only add a seek, never inject its events into the decoder.
            let mut duration = 0;
            while !point.is_empty() {
                let (id, track) = element(&mut point)?;
                if id == 0xb7
                    && let Some(value) = find(track, 0xb2)
                {
                    duration = duration.max(uint(value)?);
                }
            }
            if duration.checked_mul(scale)? > super::PREROLL.as_nanos() as u64 {
                ranges.push((time(start)?, time(start.checked_add(duration)?)?));
                if ranges.len() > 16384 {
                    return None;
                }
            }
        }
        ranges.sort_unstable();
        Some(Self(ranges))
    }

    pub(super) fn overlaps(
        &self,
        at: Duration,
        normal: Duration,
    ) -> impl Iterator<Item = Duration> + '_ {
        self.0
            .iter()
            .take_while(move |&&(start, _)| start < normal)
            .filter_map(move |&(start, end)| (end > at).then_some(start))
    }
}

fn section(file: &mut File, offset: u64, id: u64, limit: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut header = [0; 12];
    file.read_exact(&mut header).ok()?;
    let mut input = header.as_slice();
    if vint(&mut input, true)? != id {
        return None;
    }
    let size = usize::try_from(vint(&mut input, false)?).ok()?;
    if size > limit {
        return None;
    }
    file.seek(SeekFrom::Current(-(input.len() as i64))).ok()?;
    let mut bytes = vec![0; size];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn uint(bytes: &[u8]) -> Option<u64> {
    let mut buf = [0; 8];
    buf[8usize.checked_sub(bytes.len())?..].copy_from_slice(bytes);
    Some(u64::from_be_bytes(buf))
}

fn vint(input: &mut &[u8], id: bool) -> Option<u64> {
    let width = input.first()?.leading_zeros() as usize + 1;
    let value = uint(input.split_off(..width)?)?;
    Some(if id {
        value
    } else {
        value & ((1 << (7 * width)) - 1)
    })
}

fn element<'a>(input: &mut &'a [u8]) -> Option<(u64, &'a [u8])> {
    let id = vint(input, true)?;
    let len = usize::try_from(vint(input, false)?).ok()?;
    Some((id, input.split_off(..len)?))
}

fn find(mut input: &[u8], id: u64) -> Option<&[u8]> {
    while !input.is_empty() {
        let (kind, value) = element(&mut input)?;
        if kind == id {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_seek_to_live_cues_outside_preroll() {
        // Seconds per tick. A video and a subtitle share the first CuePoint.
        let data = [
            0xbb, 0x90, 0xb3, 0x81, 2, 0xb7, 0x83, 0xf7, 0x81, 1, 0xb7, 0x86, 0xf7, 0x81, 2, 0xb2,
            0x81, 45, 0xbb, 0x88, 0xb3, 0x81, 7, 0xb7, 0x83, 0xb2, 0x81, 30, 0xbb, 0x88, 0xb3,
            0x81, 25, 0xb7, 0x83, 0xb2, 0x81, 21,
        ];
        let s = Duration::from_secs;
        let index = Index::parse(&data, 1_000_000_000, 1_000_000).unwrap();
        assert_eq!(
            index.overlaps(s(30), s(20)).collect::<Vec<_>>(),
            [s(1), s(6)]
        );
        assert_eq!(
            index.overlaps(s(36), s(26)).collect::<Vec<_>>(),
            [s(1), s(24)]
        );
        assert_eq!(index.overlaps(s(46), s(36)).count(), 0);
    }

    #[test]
    fn incomplete_or_oversized_elements_do_not_produce_hints() {
        for data in [
            &[0xbb, 0x88, 0xb3][..],
            &[0; 12],
            &[0xbb, 0xff],
            &[0xbb, 0x80],
        ] {
            assert!(Index::parse(data, 1_000_000, 0).is_none());
        }
        let no_duration = [0xbb, 0x88, 0xb3, 0x81, 2, 0xb7, 0x83, 0xf7, 0x81, 1];
        assert!(
            Index::parse(&no_duration, 1_000_000, 0)
                .unwrap()
                .0
                .is_empty()
        );
    }

    #[test]
    #[ignore = "run tools/test-ass.sh with FFmpeg"]
    fn embedded_text_seeks() {
        use crate::ffmpeg::{Captions, Source};

        let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_ASS").unwrap());
        let path =
            std::ffi::CString::new(root.join("long.mkv").as_os_str().as_encoded_bytes()).unwrap();
        let mut reader =
            Captions::open(Source::local(&path), 1, None, Duration::ZERO, None).unwrap();
        for (ms, expected) in [
            (30_200, Some("Sign\nSecond\nSpeech")),
            (46_000, None),
            (42_000, Some("Sign")),
            (11_200, Some("Sign\nSecond")),
            (200, None),
            (30_200, Some("Sign\nSecond\nSpeech")),
        ] {
            let at = Duration::from_millis(ms);
            reader.seek(at).unwrap();
            let mut text = None;
            for _ in 0..32 {
                text = reader.at(at).unwrap();
                if !reader.needs_data(at) {
                    break;
                }
            }
            assert!(!reader.needs_data(at));
            assert_eq!(text.as_deref(), expected, "at {ms}");
        }
    }
}
