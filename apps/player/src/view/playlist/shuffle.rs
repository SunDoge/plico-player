//! Playback order is independent of the visible playlist. Indices distinguish
//! duplicate paths. Navigating backwards puts the displaced song back first.
use std::collections::VecDeque;

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Shuffle {
    past: VecDeque<usize>,
    upcoming: VecDeque<usize>,
}

impl Shuffle {
    pub(super) fn new(len: usize, current: usize) -> Self {
        let mut entries = (0..len).collect::<Vec<_>>();
        entries.swap_remove(current);
        fastrand::shuffle(&mut entries);
        Self {
            upcoming: entries.into(),
            ..Default::default()
        }
    }

    pub(super) fn append(&mut self, range: std::ops::Range<usize>) {
        let mut batch = range.collect::<Vec<_>>();
        fastrand::shuffle(&mut batch);
        self.upcoming.extend(batch);
    }

    pub(super) fn valid_for(&self, len: usize) -> bool {
        len > 1 && self.past.iter().chain(&self.upcoming).all(|&i| i < len)
    }

    pub(super) fn upcoming(&self) -> impl Iterator<Item = usize> + '_ {
        self.upcoming.iter().copied()
    }

    pub(super) fn next(&self) -> Option<usize> {
        self.upcoming.front().copied()
    }

    pub(super) fn can_step(&self, forward: bool, repeat_all: bool) -> bool {
        if forward {
            repeat_all || !self.upcoming.is_empty()
        } else {
            !self.past.is_empty()
        }
    }

    pub(super) fn step(&mut self, forward: bool, current: usize, len: usize) -> usize {
        if !forward {
            self.upcoming.push_front(current);
            return self.past.pop_back().unwrap();
        }
        if self.upcoming.is_empty() {
            // Repeat all starts a fresh round without playing the last item twice.
            let mut round = (0..len).collect::<Vec<_>>();
            fastrand::shuffle(&mut round);
            if round[0] == current {
                round.swap(0, fastrand::usize(1..len));
            }
            self.upcoming = round.into();
        }
        self.past.push_back(current);
        if self.past.len() > len {
            self.past.pop_front();
        }
        self.upcoming.pop_front().unwrap()
    }

    pub(super) fn queue_selected(&mut self, selected: &std::collections::BTreeSet<usize>) {
        self.upcoming.retain(|i| !selected.contains(i));
        for &index in selected.iter().rev() {
            self.upcoming.push_front(index);
        }
    }

    pub(super) fn queue_next(&mut self, index: usize) {
        if let Some(i) = self.upcoming.iter().position(|&entry| entry == index) {
            self.upcoming.remove(i);
        }
        self.upcoming.push_front(index);
    }

    pub(super) fn remap(&mut self, map: impl Fn(usize) -> Option<usize>) {
        for queue in [&mut self.past, &mut self.upcoming] {
            queue.retain_mut(|entry| {
                if let Some(new) = map(*entry) {
                    *entry = new;
                    true
                } else {
                    false
                }
            });
        }
    }

    pub(super) fn replacement(&mut self) -> Option<usize> {
        self.upcoming.pop_front().or_else(|| self.past.pop_back())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn every_occurrence_plays_once_and_backtracks_across_rounds() {
        for n in 2..20 {
            let mut list = Playlist {
                files: vec!["same.mp4".into(); n],
                current: n / 2,
                ..Default::default()
            };
            assert!(list.toggle_shuffle());
            assert_eq!(list.step(false), None);
            let start = list.current;
            let mut played = vec![start];
            while let Some(i) = list.after_end() {
                assert!(!played.contains(&i));
                played.push(i);
            }
            assert_eq!(played.len(), n);
            for &index in played[..n - 1].iter().rev() {
                assert_eq!(list.step(false), Some(index));
            }
            for &index in &played[1..] {
                assert_eq!(list.step(true), Some(index));
            }
            list.repeat = Repeat::One;
            assert_eq!(list.after_end(), played.last().copied());
            assert_eq!(list.step(true), None);
            list.repeat = Repeat::All;
            for _ in 0..20 {
                let last = list.current;
                let first = list.after_end().unwrap();
                assert_ne!(first, last);
                assert_eq!(list.step(false), Some(last));
                assert_eq!(list.step(true), Some(first));
                let mut round = vec![first];
                round.extend((1..n).map(|_| list.after_end().unwrap()));
                round.sort_unstable();
                assert_eq!(round, (0..n).collect::<Vec<_>>());
                assert!(list.shuffle.as_ref().unwrap().past.len() <= n);
            }
        }
    }

    #[test]
    fn edits_preserve_queue_and_manual_choices() {
        let mut view = PlayerView::with_files(vec!["a".into(), "a".into(), "b".into(), "c".into()]);
        view.apply(Action::Shuffle);
        view.list.choose(1);
        view.edit_queue(3, Edit::Next);
        view.edit_queue(3, Edit::Up);
        view.list.append(vec!["d".into(), "e".into()]);
        assert_eq!(view.list.step(true), Some(2));
        assert_eq!(view.list.files[2], PathBuf::from("c"));
        view.edit_queue(0, Edit::Remove);
        assert_eq!(view.list.current, 1);
        assert_eq!(view.list.step(false), Some(0));
        assert_eq!(view.list.step(false), None);
        assert_eq!(view.list.step(true), Some(1));
        let mut rest = std::iter::from_fn(|| view.list.after_end()).collect::<Vec<_>>();
        rest.sort_unstable();
        assert_eq!(rest, [2, 3, 4]);
        view.list.replace(vec!["new".into(), "other".into()]);
        assert_eq!(view.list.step(false), None);
        assert_eq!(view.list.step(true), Some(1));
        assert!(!view.list.toggle_shuffle());
        assert_eq!(view.list.step(false), Some(0));
    }

    #[test]
    #[ignore = "run tools/test-shuffle.sh with Vulkan"]
    fn shuffled_video_queue() {
        let path = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
        let mut view = PlayerView::with_files(vec![path; 4]);
        view.set_gpu_context(None);
        view.apply(Action::Shuffle);
        view.edit_queue(3, Edit::Next);
        view.edit_queue(0, Edit::MoveTo(3));
        let start = std::time::Instant::now();
        let mut played = Vec::new();
        loop {
            view.poll_updates();
            let snapshot = view.playback.as_ref().unwrap().snapshot();
            assert_ne!(snapshot.state, State::Failed, "{:?}", snapshot.error);
            if snapshot.frame.is_some() && played.last() != Some(&view.list.current) {
                played.push(view.list.current);
            }
            if snapshot.state == State::Ended {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(12), "{played:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(&played[..2], &[3, 2]);
        played.sort_unstable();
        assert_eq!(played, [0, 1, 2, 3]);
        assert!(view.apply(Action::Skip(false)));
        let index = view.list.current;
        view.edit_queue(index, Edit::Remove);
        assert_eq!(view.list.files.len(), 3);
        assert!(view.list.current < 3);
    }
}
