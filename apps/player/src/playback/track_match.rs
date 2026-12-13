//! Stream numbers are local to one input. A remux can change the order.
//! Share the tie-break rule across retries, subtitle and audio restoration.
use crate::ffmpeg::Track;

pub(super) fn resolve(
    tracks: &[Track],
    stream: i32,
    matches: &dyn Fn(&Track) -> bool,
) -> Option<usize> {
    resolve_stream(tracks.len(), stream, &|i| {
        matches(&tracks[i]).then_some(tracks[i].stream)
    })
}

fn resolve_stream(
    count: usize,
    stream: i32,
    candidate: &dyn Fn(usize) -> Option<i32>,
) -> Option<usize> {
    let mut found = None;
    let mut ambiguous = false;
    for i in 0..count {
        let Some(id) = candidate(i) else { continue };
        if id == stream {
            return Some(i);
        }
        ambiguous |= found.replace(i).is_some();
    }
    if ambiguous { None } else { found }
}

pub(super) fn embedded_track(tracks: &[Track], index: i32, label: Option<&str>) -> Option<usize> {
    resolve(tracks, index, &|t| {
        t.external.is_none() && label.map_or(t.index == index, |name| t.label == name)
    })
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct VideoChoice {
    index: i32,
    label: String,
}

impl VideoChoice {
    pub fn capture(tracks: &crate::ffmpeg::Tracks) -> Option<Self> {
        let v = tracks.video()?;
        let choice = Self {
            index: v.index,
            label: v.label.clone(),
        };
        choice.valid().then_some(choice)
    }

    pub fn valid(&self) -> bool {
        self.index >= 0 && !self.label.is_empty() && self.label.len() <= 4096
    }

    pub(super) fn resolve(&self, tracks: &crate::ffmpeg::Tracks) -> Option<i32> {
        let videos = &tracks.videos;
        resolve_stream(videos.len(), self.index, &|i| {
            (videos[i].label == self.label).then_some(videos[i].index)
        })
        .map(|i| videos[i].index)
    }
}

#[test]
fn stream_choice_survives_reordering_but_not_ambiguity() {
    let candidates = [Some(5), None, Some(7)];
    let resolve = |count, stream| resolve_stream(count, stream, &|i| candidates[i]);
    assert_eq!(resolve(2, 1), Some(0));
    assert_eq!(resolve(3, 1), None);
    assert_eq!(resolve(3, 7), Some(2));
    assert_eq!(resolve(0, 7), None);
}
