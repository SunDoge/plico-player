use super::*;
use crate::language::Language;
use std::ffi::CString;

#[derive(Clone, Default)]
pub(crate) struct Tracks {
    pub has_video: bool,
    pub container: Option<String>,
    pub bitrate: i64,
    pub videos: Vec<VideoTrack>,
    pub video_index: Option<i32>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub cover: Option<plico::Bitmap>,
    pub audio: Vec<Track>,
    pub subtitles: Vec<Track>,
    pub chapters: Vec<Chapter>,
    pub default_audio: Option<i32>,
}

#[derive(Clone)]
pub(crate) struct VideoTrack {
    pub index: i32,
    pub label: String,
    pub description: String,
    pub hdr: Option<&'static str>,
}

impl Tracks {
    pub fn video(&self) -> Option<&VideoTrack> {
        let index = self.video_index?;
        self.videos.iter().find(|v| v.index == index)
    }
}

#[derive(Clone)]
pub(crate) struct Track {
    /// Session identifier. External audio uses negative IDs to avoid collisions.
    pub index: i32,
    pub stream: i32,
    pub label: String,
    pub language: Option<Language>,
    pub(super) disposition: u32,
    pub charset: crate::subtitles::Charset,
    pub external: Option<CString>,
    pub audio_format: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Chapter {
    pub start: Duration,
    pub title: String,
}

// SAFETY: Callers supply an FFmpeg metadata dictionary owned by the open input.
unsafe fn tag(dict: *mut AVDictionary, name: &CStr) -> Option<String> {
    unsafe {
        let entry = av_dict_get(dict, name.as_ptr(), null(), 0).as_ref()?;
        let value = CStr::from_ptr(entry.value).to_string_lossy();
        let value = value.trim();
        (!value.is_empty() && value != "und").then(|| value.to_owned())
    }
}

impl Decoder {
    pub(crate) fn tracks(&self) -> Tracks {
        let mut tracks = Tracks::default();
        // SAFETY: Only copy values from the open format context. No borrowed
        // strings or FFmpeg pointers escape onto the UI thread.
        unsafe {
            let input = &*self.input;
            if let Some(format) = input.iformat.as_ref()
                && !format.long_name.is_null()
            {
                tracks.container = Some(
                    CStr::from_ptr(format.long_name)
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            tracks.bitrate = input.bit_rate;
            let mut decoder = null();
            let video =
                av_find_best_stream(self.input, AVMEDIA_TYPE_VIDEO, -1, -1, &mut decoder, 0);
            tracks.title = tag(input.metadata, c"title");
            tracks.artist =
                tag(input.metadata, c"artist").or_else(|| tag(input.metadata, c"album_artist"));
            tracks.album = tag(input.metadata, c"album");
            let best = av_find_best_stream(self.input, AVMEDIA_TYPE_AUDIO, -1, -1, null_mut(), 0);
            tracks.default_audio = (best >= 0).then_some(best);
            for i in 0..input.nb_streams {
                let stream = &**input.streams.add(i as usize);
                let params = &*stream.codecpar;
                let list = match params.codec_type {
                    AVMEDIA_TYPE_VIDEO => {
                        if stream.disposition & AV_DISPOSITION_ATTACHED_PIC as i32 == 0 {
                            tracks.has_video = true;
                            if tracks.video_index.is_none() || stream.index == video {
                                tracks.video_index = Some(stream.index);
                            }
                            let codec =
                                CStr::from_ptr(avcodec_get_name(params.codec_id)).to_string_lossy();
                            let mut description =
                                format!("{codec} · {} × {}", params.width, params.height);
                            let rate = stream.avg_frame_rate;
                            if rate.den > 0 && rate.num > 0 {
                                description.push_str(&format!(
                                    " · {:.3} fps",
                                    f64::from(rate.num) / f64::from(rate.den)
                                ));
                            }
                            let hdr = match params.color_trc {
                                AVCOL_TRC_SMPTE2084 => Some("PQ"),
                                AVCOL_TRC_ARIB_STD_B67 => Some("HLG"),
                                _ => None,
                            };
                            if params.color_primaries == AVCOL_PRI_BT2020 {
                                description.push_str(" · BT.2020");
                            }
                            let name = tag(stream.metadata, c"title")
                                .or_else(|| tag(stream.metadata, c"language"))
                                .unwrap_or_else(|| format!("Video {}", tracks.videos.len() + 1));
                            tracks.videos.push(VideoTrack {
                                index: stream.index,
                                label: format!("{name} · {} × {}", params.width, params.height),
                                description,
                                hdr,
                            });
                        } else if tracks.cover.is_none() && !tracks.has_video {
                            let packet = &stream.attached_pic;
                            if !packet.data.is_null() && packet.size > 0 {
                                let bytes =
                                    std::slice::from_raw_parts(packet.data, packet.size as usize);
                                tracks.cover =
                                    plico_renderer::image::decode_bitmap_scaled_with_limits(
                                        bytes,
                                        Default::default(),
                                        768,
                                    )
                                    .ok();
                            }
                        }
                        continue;
                    }
                    AVMEDIA_TYPE_AUDIO => &mut tracks.audio,
                    AVMEDIA_TYPE_SUBTITLE
                        if matches!(
                            params.codec_id,
                            AV_CODEC_ID_SUBRIP
                                | AV_CODEC_ID_HDMV_PGS_SUBTITLE
                                | AV_CODEC_ID_ASS
                                | AV_CODEC_ID_SSA
                                | AV_CODEC_ID_WEBVTT
                                | AV_CODEC_ID_MOV_TEXT
                                | AV_CODEC_ID_TEXT
                        ) =>
                    {
                        &mut tracks.subtitles
                    }
                    _ => continue,
                };
                let codec = CStr::from_ptr(avcodec_get_name(params.codec_id)).to_string_lossy();
                let tag_language = tag(stream.metadata, c"language");
                let language = tag_language.as_deref().and_then(Language::parse);
                let name = [tag(stream.metadata, c"title"), tag_language]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                let mut label = if name.is_empty() {
                    format!("{} · {codec}", list.len() + 1)
                } else {
                    format!("{name} · {codec}")
                };
                let disposition = stream.disposition as u32;
                if disposition & AV_DISPOSITION_FORCED != 0 {
                    label.push_str(" · Forced");
                }
                if disposition & AV_DISPOSITION_COMMENT != 0 {
                    label.push_str(" · Commentary");
                }
                list.push(Track {
                    disposition,
                    index: stream.index,
                    stream: stream.index,
                    label,
                    language,
                    charset: None,
                    external: None,
                    audio_format: (params.codec_type == AVMEDIA_TYPE_AUDIO).then(|| {
                        format!(
                            "{} Hz · {} ch",
                            params.sample_rate, params.ch_layout.nb_channels
                        )
                    }),
                });
            }
            let origin = if input.start_time == i64::MIN {
                0
            } else {
                input.start_time
            };
            for i in 0..input.nb_chapters {
                let chapter = &**input.chapters.add(i as usize);
                let us =
                    av_rescale_q(chapter.start, chapter.time_base, MICROS).saturating_sub(origin);
                tracks.chapters.push(Chapter {
                    start: Duration::from_micros(us.max(0) as u64),
                    title: tag(chapter.metadata, c"title")
                        .unwrap_or_else(|| format!("Chapter {}", i + 1)),
                });
            }
        }
        tracks.chapters.sort_by_key(|c| c.start);
        tracks.chapters.dedup_by_key(|c| c.start);
        tracks
    }
}

impl Tracks {
    pub(crate) fn preferred_audio(&self, language: Language) -> Option<i32> {
        self.audio
            .iter()
            .filter_map(|t| {
                let rank = language.rank(t.language)?;
                Some((
                    rank,
                    t.disposition & AV_DISPOSITION_COMMENT != 0,
                    Some(t.index) != self.default_audio,
                    t.index,
                ))
            })
            .min()
            .map(|(_, _, _, i)| i)
            .or(self.default_audio)
    }

    pub(crate) fn subtitle_candidates(&self, language: Language, external: bool) -> Vec<usize> {
        let mut choices = Vec::new();
        for (index, track) in self.subtitles.iter().enumerate() {
            let sidecar = track.external.is_some();
            if sidecar && !external {
                continue;
            }
            if language == Language::Automatic {
                // Preserve exact-name and format order without a preferred language.
                if sidecar {
                    choices.push((0, false, false, false, index));
                }
            } else if let Some(rank) = language.rank(track.language) {
                let partial =
                    track.disposition & (AV_DISPOSITION_FORCED | AV_DISPOSITION_COMMENT) != 0;
                let default = track.disposition & AV_DISPOSITION_DEFAULT != 0;
                choices.push((rank, partial, !sidecar, !default, index));
            }
        }
        choices.sort_unstable();
        choices
            .into_iter()
            .map(|(_, _, _, _, index)| index)
            .collect()
    }

    pub(crate) fn chapter_at(&self, at: Duration) -> Option<usize> {
        self.chapters
            .partition_point(|c| c.start <= at)
            .checked_sub(1)
    }

    pub(crate) fn chapter_target(&self, at: Duration, forward: bool) -> Option<usize> {
        let next = self.chapters.partition_point(|c| c.start <= at);
        if forward {
            (next < self.chapters.len()).then_some(next)
        } else {
            // At chapter one, Previous can restart it but never opens another file.
            let current = next.checked_sub(1)?;
            (current > 0 || at > self.chapters[0].start).then_some(current.saturating_sub(1))
        }
    }

    pub(crate) fn attach(&mut self, file: &std::path::Path) -> Result<usize, String> {
        let source =
            CString::new(file.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        if let Some(existing) = self
            .subtitles
            .iter()
            .position(|t| t.external.as_ref() == Some(&source))
        {
            return Ok(existing);
        }
        self.subtitles.push(Track {
            index: -1,
            stream: -1,
            disposition: 0,
            language: None,
            label: file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            charset: None,
            external: Some(source),
            audio_format: None,
        });
        Ok(self.subtitles.len() - 1)
    }
}

#[test]
fn chapter_navigation_handles_lead_in_boundaries_and_end() {
    let at = Duration::from_secs;
    let mut tracks = Tracks::default();
    assert_eq!(tracks.chapter_target(at(0), true), None);
    tracks.chapters = [2, 5, 11]
        .map(|n| Chapter {
            title: "Same title".into(),
            start: at(n),
        })
        .to_vec();
    assert_eq!(tracks.chapter_at(at(1)), None);
    assert_eq!(tracks.chapter_target(at(1), true), Some(0));
    assert_eq!(tracks.chapter_target(at(1), false), None);
    assert_eq!(tracks.chapter_target(at(2), false), None);
    assert_eq!(tracks.chapter_target(at(3), false), Some(0));
    assert_eq!(tracks.chapter_at(at(5)), Some(1));
    assert_eq!(tracks.chapter_target(at(5), false), Some(0));
    assert_eq!(tracks.chapter_target(at(5), true), Some(2));
    assert_eq!(tracks.chapter_target(at(12), true), None);
    assert_eq!(tracks.chapter_target(at(12), false), Some(1));
}
