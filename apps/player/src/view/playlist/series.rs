//! Optional, non-recursive sibling discovery. The selected file starts
//! immediately. A stale scan cannot replace a later user-edited playlist.
use super::*;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

#[derive(Debug, PartialEq)]
struct Episode<'a> {
    title: &'a str,
    season: Option<u16>,
    number: u16,
}

fn separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '.' | '-' | '_' | '[' | ']' | '(' | ')' | '【' | '】')
}

fn digits(s: &str) -> Option<(u16, &str)> {
    let end = s
        .as_bytes()
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if !(1..=4).contains(&end) {
        return None;
    }
    Some((s[..end].parse().ok()?, &s[end..]))
}

fn marker(s: &str) -> Option<(Option<u16>, u16, &str)> {
    if let Some(tail) = s.strip_prefix(['S', 's']) {
        let (season, tail) = digits(tail)?;
        let tail = tail
            .trim_start_matches(separator)
            .strip_prefix(['e', 'E'])?;
        let (n, rest) = digits(tail)?;
        return Some((Some(season), n, rest));
    }
    if let Some(tail) = s.strip_prefix('第') {
        let (n, tail) = digits(tail.trim_start())?;
        return Some((None, n, tail.trim_start().strip_prefix(['集', '話', '话'])?));
    }
    let tail = s.strip_prefix(['e', 'E'])?;
    let tail = tail.strip_prefix(['p', 'P']).unwrap_or(tail);
    let (n, rest) = digits(tail.trim_start_matches(separator))?;
    Some((None, n, rest))
}

fn episode(path: &Path) -> Option<Episode<'_>> {
    if !files::is_video(path) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    if stem.starts_with('.')
        || stem.split(separator).any(|part| {
            [
                "sample",
                "trailer",
                "teaser",
                "preview",
                "extras",
                "花絮",
                "预告",
                "预告片",
                "特典",
            ]
            .iter()
            .any(|tag| part.eq_ignore_ascii_case(tag))
        })
    {
        return None;
    }
    for (at, c) in stem.char_indices() {
        let prefix = &stem[..at];
        if c != '第' && !prefix.is_empty() && !prefix.ends_with(separator) {
            continue;
        }
        let title = prefix.trim_end_matches(separator);
        if let Some((season, number, rest)) = marker(&stem[at..])
            && !title.is_empty()
            && number > 0
            && (rest.is_empty() || rest.starts_with(separator))
        {
            return Some(Episode {
                title,
                season,
                number,
            });
        }
    }
    // For unmarked numbers accept only a final 1–3 digit field. Years,
    // resolutions, arbitrary IDs and numbers inside a title are not episodes.
    let mut end = stem.trim_end();
    while let Some(tail) = end.strip_suffix(']') {
        let (before, tag) = tail.rsplit_once('[')?;
        if tag.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        end = before.trim_end();
    }
    let end = end.trim_end_matches([']', '】']);
    let base = end.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = &end[base.len()..];
    if !base.ends_with(separator) || number.len() > 3 || matches!(number, "480" | "720") {
        return None;
    }
    let title = base.trim_end_matches(separator);
    let number = number.parse().ok()?;
    (!title.is_empty() && number > 0).then_some(Episode {
        title,
        season: None,
        number,
    })
}

struct Queue {
    files: Vec<PathBuf>,
    current: usize,
}

fn siblings(path: &Path, cancel: &AtomicBool) -> Option<Queue> {
    let selected = episode(path)?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut found = BTreeMap::<u16, PathBuf>::new();
    for (i, entry) in dir.read_dir().ok()?.enumerate() {
        if i >= files::MAX_ENTRIES || cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(entry) = entry else { continue };
        let file = path.with_file_name(entry.file_name());
        let Some(candidate) = episode(&file) else {
            continue;
        };
        if candidate.number == selected.number
            || candidate.season != selected.season
            || !candidate.title.eq_ignore_ascii_case(selected.title)
            || !entry.file_type().is_ok_and(|t| t.is_file())
        {
            continue;
        }
        // Duplicate encodes are one episode. Prefer the selected container,
        // then a deterministic filename rather than filesystem order.
        let key = |p: &Path| p.extension() != path.extension();
        found
            .entry(candidate.number)
            .and_modify(|old| {
                if (key(&file), &file) < (key(old), old) {
                    old.clone_from(&file);
                }
            })
            .or_insert(file);
    }
    if found.is_empty() {
        return None;
    }
    let current = found.range(..selected.number).count();
    found.insert(selected.number, path.to_owned());
    Some(Queue {
        files: found.into_values().collect(),
        current,
    })
}

pub(in crate::view) struct Scan {
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Option<Queue>>,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl PlayerView {
    pub(in crate::view) fn discover_series(&mut self) {
        let [file] = self.list.files.as_slice() else {
            return;
        };
        if !self.settings.auto_series || crate::media::is_url(file) || episode(file).is_none() {
            return;
        }
        let file = file.clone();
        let wake = self.wake.clone();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        if std::thread::Builder::new()
            .name("episode-scan".into())
            .spawn(move || {
                if tx.send(siblings(&file, &stop)).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            })
            .is_ok()
        {
            self.series_scan = Some(Scan { cancel, rx });
        }
    }

    pub(in crate::view) fn poll_series(&mut self) -> bool {
        let Some(scan) = &self.series_scan else {
            return false;
        };
        let result = match scan.rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            result => result.ok().flatten(),
        };
        self.series_scan = None;
        let Some(queue) = result else { return false };
        if !self.settings.auto_series
            || self.list.files.as_slice() != &queue.files[queue.current..=queue.current]
        {
            return false;
        }
        // The sole original occurrence moves into the discovered series.
        // Remap all of its overrides together, just as for a manual move.
        self.list.files = queue.files;
        self.list.filter.clear();
        self.list
            .remap_entries(|i| (i == 0).then_some(queue.current));
        self.list.choose(queue.current);
        true
    }
}

#[cfg(test)]
mod tests;
