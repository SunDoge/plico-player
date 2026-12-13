//! Expand line-synchronized lyrics before handing off to the normal subtitle
//! decoder. Playback, seeks and transcript indexing then share the same cues.
use std::fmt::Write;

fn timestamp(tag: &str) -> Option<i64> {
    let (min, rest) = tag.split_once(':')?;
    let (sec, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    if ![min, sec, fraction]
        .iter()
        .all(|s| s.bytes().all(|b| b.is_ascii_digit()))
        || fraction.len() > 3
    {
        return None;
    }
    let min = min.parse::<u16>().ok()?;
    let sec = sec.parse::<u8>().ok()?;
    if min >= 6000 || sec >= 60 {
        return None;
    }
    let ms = fraction.parse::<i64>().unwrap_or(0) * 10_i64.pow(3 - fraction.len() as u32);
    Some(i64::from(min) * 60000 + i64::from(sec) * 1000 + ms)
}

fn clock(ms: i64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub(super) fn subrip(input: &str) -> Result<String, String> {
    let mut rows = Vec::new();
    let mut offset = 0_i64;
    for line in input.trim_start_matches('\u{feff}').lines() {
        let mut text = line.trim();
        let first = rows.len();
        while let Some((tag, rest)) = text.strip_prefix('[').and_then(|s| s.split_once(']')) {
            if let Some(ms) = timestamp(tag) {
                if rows.len() >= 100_000 {
                    return Err("Too many lyric timestamps".into());
                }
                rows.push((ms, ""));
            } else {
                if first == rows.len()
                    && let Some((name, value)) = tag.split_once(':')
                    && name.eq_ignore_ascii_case("offset")
                    && let Ok(ms) = value.trim().parse::<i32>()
                {
                    offset = i64::from(ms);
                }
                break;
            }
            text = rest.trim_start();
        }
        for row in &mut rows[first..] {
            row.1 = text;
        }
    }
    rows.sort_by_key(|row| row.0);
    let mut out = String::new();
    let mut number = 0;
    let mut groups = rows.chunk_by(|a, b| a.0 == b.0).peekable();
    while let Some(group) = groups.next() {
        let time = group[0].0;
        // A positive LRC offset advances lyrics. Keep blank timestamps as
        // boundaries for instrumental breaks, even though they have no cue.
        let start = (time - offset).max(0);
        let end = groups.peek().map_or(time + 10000, |next| next[0].0) - offset;
        if end <= start || group.iter().all(|row| row.1.is_empty()) {
            continue;
        }
        number += 1;
        writeln!(out, "{number}\n{} --> {}", clock(start), clock(end)).unwrap();
        for (_, line) in group {
            if !line.is_empty() {
                if out.len() + line.len() + 2 > super::MAX_BYTES as usize {
                    return Err("Expanded lyrics exceed 16 MiB".into());
                }
                writeln!(out, "{line}").unwrap();
            }
        }
        out.push('\n');
    }
    if out.is_empty() {
        return Err("No timed lyrics found".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::{Captions, Source};
    use std::{ffi::CString, time::Duration};

    #[test]
    fn lyrics_repeat_translate_clear_and_seek() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.LRC");
        let lyrics = "\u{feff}[ar:Artist]\n[00:00.25][00:04]你好\n[00:00.250]Hello\n[00:02.1]\n[offset:+100]";
        std::fs::write(&path, lyrics).unwrap();
        let file = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        let cues = Captions::index(&file, -1, None, &Default::default()).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start, Duration::from_millis(150));
        assert_eq!(cues[0].end, Duration::from_secs(2));
        assert_eq!(cues[1].start, Duration::from_millis(3900));
        let mut playback =
            Captions::open(Source::local(&file), -1, None, Duration::ZERO, None).unwrap();
        for (ms, expected) in [
            (5000, Some("你好")),
            (3000, None),
            (500, Some("你好\nHello")),
            (0, None),
        ] {
            let at = Duration::from_millis(ms);
            playback.seek(at).unwrap();
            while playback.needs_data(at) {
                playback.at(at).unwrap();
            }
            assert_eq!(playback.at(at).unwrap().as_deref(), expected);
        }
    }

    #[test]
    fn lyrics_ignore_invalid_times_and_limit_repetition() {
        assert!(super::subrip("[00:60]invalid\n[ar:name]").is_err());
        let repeated = "[00:01]".repeat(2000) + &"a".repeat(10000);
        assert!(super::subrip(&repeated).is_err());
        assert!(
            super::subrip("[offset:-500]\n[00:00]first")
                .unwrap()
                .contains("00:00:00,500")
        );
    }
}
