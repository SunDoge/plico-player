//! Normalize local text before demuxing. ASS headers and dialogue must use
//! the same encoding, so converting just the decoded packets is too late.
mod lyrics;
use super::*;
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8};
use std::{
    ffi::CString,
    fs::File,
    io::{Read, Write},
    path::Path,
};

const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn decode(bytes: &[u8], charset: Charset) -> Result<Option<String>, String> {
    let (encoding, skip) = if let Some(bom) = Encoding::for_bom(bytes) {
        if charset.is_some_and(|manual| manual != bom.0) {
            return Err(format!(
                "The subtitle byte order mark specifies {}",
                bom.0.name()
            ));
        }
        bom
    } else if let Some(encoding) = charset {
        (encoding, 0)
    } else if std::str::from_utf8(bytes).is_ok() {
        return Ok(None);
    } else {
        if bytes.contains(&0) {
            return Err("Expected a text subtitle file".into());
        }
        let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
        // Avoid scanning a whole film with every candidate decoder.
        let start = bytes.iter().position(|b| !b.is_ascii()).unwrap_or(0);
        let end = (start + 64 * 1024).min(bytes.len());
        detector.feed(&bytes[..end], end == bytes.len());
        (detector.guess(None, Utf8Detection::Deny), 0)
    };
    if encoding == UTF_8 {
        return Ok(None);
    }
    encoding
        .decode_without_bom_handling_and_without_replacement(&bytes[skip..])
        .map(|text| Some(text.into_owned()))
        .ok_or_else(|| {
            format!(
                "Invalid {} subtitles. Save the file as UTF-8.",
                encoding.name()
            )
        })
}

pub(super) fn input(source: Source<'_>, index: i32, charset: Charset) -> Result<Decoder, String> {
    if index != -1 || source.io.is_some() {
        return Decoder::from_source(source);
    }
    #[cfg(unix)]
    let path = Path::new(
        <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(source.path.to_bytes()),
    );
    #[cfg(not(unix))]
    let path = Path::new(source.path.to_str().map_err(|e| e.to_string())?);
    let Some(ext) =
        crate::ffmpeg::subtitle_format(path).map(|i| crate::ffmpeg::SUBTITLE_EXTENSIONS[i])
    else {
        return Decoder::from_source(source);
    };
    if ext == "sup" {
        return Decoder::from_source(source);
    }
    let meta = path.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        if ext == "lrc" {
            return Err("Lyrics require a local file up to 16 MiB".into());
        }
        if charset.is_some() {
            return Err("Encoding override requires a local file up to 16 MiB".into());
        }
        return Decoder::from_source(source);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Subtitle file grew beyond 16 MiB while opening".into());
    }
    let decoded = decode(&bytes, charset)?;
    let (text, ext) = if ext == "lrc" {
        let lyrics = match decoded.as_deref() {
            Some(text) => text,
            None => std::str::from_utf8(&bytes).map_err(|e| e.to_string())?,
        };
        (lyrics::subrip(lyrics)?, "srt")
    } else if let Some(text) = decoded {
        (text, ext)
    } else {
        return Decoder::from_source(source);
    };
    // FFmpeg keeps its own open descriptor. Drop the private temporary name
    // immediately after opening and keep the original path in track metadata.
    let mut file = tempfile::Builder::new()
        .suffix(&format!(".{ext}"))
        .tempfile()
        .map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let name =
        CString::new(file.path().as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    Decoder::from_source(Source::local(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_marks_are_authoritative_and_invalid_input_is_not_replaced() {
        assert!(decode(b"\xef\xbb\xbftext", Some(encoding_rs::GBK)).is_err());
        assert!(decode(b"\xff\xfeA", None).is_err());
        assert!(decode(b"\x81", Some(encoding_rs::GB18030)).is_err());
        assert!(decode(b"plain text", None).unwrap().is_none());
    }

    #[test]
    fn sidecar_encodings_play_seek_and_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("字幕.srt");
        let source = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        for (encoding, line) in [
            (
                encoding_rs::GBK,
                "你好，欢迎来到这个世界。今天的天气怎么样？我们一起去看电影吧。",
            ),
            (
                encoding_rs::BIG5,
                "歡迎來到這個世界，這是繁體中文字幕。今天我們一起去看電影吧！",
            ),
            (
                encoding_rs::SHIFT_JIS,
                "こんにちは、今日はとてもいい天気ですね。一緒に映画を見に行きましょう。",
            ),
            (
                encoding_rs::WINDOWS_1252,
                "C’était déjà l’été à Paris, où êtes-vous allés après le déjeuner ?",
            ),
            (UTF_8, "Привет, мир!"),
            (encoding_rs::UTF_16LE, "简体中文"),
            (encoding_rs::UTF_16BE, "繁體中文"),
        ] {
            let srt = format!(
                "1\n00:00:00,000 --> 00:00:02,000\n{line}\n\n2\n00:00:03,000 --> 00:00:05,000\n{line}\n"
            );
            let bytes = match encoding {
                e if e == encoding_rs::UTF_16LE => "\u{feff}"
                    .encode_utf16()
                    .chain(srt.encode_utf16())
                    .flat_map(u16::to_le_bytes)
                    .collect(),
                e if e == encoding_rs::UTF_16BE => "\u{feff}"
                    .encode_utf16()
                    .chain(srt.encode_utf16())
                    .flat_map(u16::to_be_bytes)
                    .collect(),
                _ => {
                    let (data, _, errors) = encoding.encode(&srt);
                    assert!(!errors);
                    data.into_owned()
                }
            };
            std::fs::write(&path, &bytes).unwrap();
            let cues = Captions::index(&source, -1, None, &Default::default()).unwrap();
            assert_eq!(cues.len(), 2);
            assert_eq!(&*cues[0].text, line, "{}", encoding.name());
            let mut playback =
                Captions::open(Source::local(&source), -1, None, Duration::ZERO).unwrap();
            for sec in [4, 1] {
                let at = Duration::from_secs(sec);
                playback.seek(at).unwrap();
                while playback.needs_data(at) {
                    playback.at(at).unwrap();
                }
                assert_eq!(playback.at(at).unwrap().as_deref(), Some(line));
            }
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }
}
