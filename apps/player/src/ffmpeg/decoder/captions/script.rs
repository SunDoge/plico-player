//! Keep styled events beside the search index, never on the playback path.
use super::*;

const LIMIT: usize = 16 * 1024 * 1024;

pub(crate) struct AssScript {
    pub header: String,
    pub events: Vec<AssEvent>,
    remaining: usize,
}

pub(crate) struct AssEvent {
    pub start: Duration,
    pub end: Duration,
    pub layer: i32,
    pub fields: String,
}

impl AssScript {
    pub(super) fn new(stream: &Decoder) -> Option<Self> {
        // SAFETY: the indexer owns the open codec; no header reference escapes.
        let bytes = unsafe {
            let codec = &*stream.codec;
            let size = usize::try_from(codec.subtitle_header_size).ok()?;
            if codec.codec_id != AV_CODEC_ID_ASS || codec.subtitle_header.is_null() || size > LIMIT
            {
                return None;
            }
            std::slice::from_raw_parts(codec.subtitle_header, size)
        };
        let text = std::str::from_utf8(bytes).ok()?.trim_end_matches('\0');
        let mut header = String::new();
        let mut styles = false;
        for line in text.lines() {
            if line.trim().eq_ignore_ascii_case("[Events]") {
                break;
            }
            styles |= line.trim().eq_ignore_ascii_case("[V4+ Styles]");
            header.push_str(line);
            header.push('\n');
        }
        styles.then(|| Self {
            remaining: LIMIT.saturating_sub(header.len()),
            header,
            events: Vec::new(),
        })
    }

    // FFmpeg delivers ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text.
    // If an event cannot be preserved, disable styled export for this track
    // instead of writing a partial file or losing plain-text search.
    pub(super) fn push(&mut self, raw: &CStr, start: Duration, end: Duration) -> Option<()> {
        let event = raw.to_str().ok()?.trim_end_matches(['\r', '\n']);
        let (_, body) = event.split_once(',')?;
        let (layer, fields) = body.split_once(',')?;
        if fields.contains(['\r', '\n'])
            || fields.splitn(7, ',').nth(6).is_none()
            || self.events.len() >= 100_000
        {
            return None;
        }
        self.remaining = self.remaining.checked_sub(event.len())?;
        self.events.push(AssEvent {
            start,
            end,
            layer: layer.trim().parse().ok()?,
            fields: fields.into(),
        });
        Some(())
    }
}
