//! Only explicit user seeks enter history. Decoding, looping and restoring a
//! session can seek internally without moving either stack.
use super::super::{Feedback, SeekRequest, publish_event};
use super::*;
use std::collections::VecDeque;

const LIMIT: usize = 64;

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<Duration>,
    forward: VecDeque<Duration>,
}

impl History {
    fn targets(&self) -> [Option<Duration>; 2] {
        [self.back.back().copied(), self.forward.back().copied()]
    }

    // Commit only after both the decoder and audio transport accepted the seek.
    fn record(&mut self, from: Duration, to: Duration, request: SeekRequest) {
        let stack = match request {
            SeekRequest::Forward => {
                self.forward.pop_back();
                &mut self.back
            }
            SeekRequest::Back => {
                self.back.pop_back();
                &mut self.forward
            }
            SeekRequest::To(_) if from == to => return,
            SeekRequest::To(_) => {
                self.forward.clear();
                &mut self.back
            }
        };
        if stack.back() != Some(&from) {
            if stack.len() == LIMIT {
                stack.pop_front();
            }
            stack.push_back(from);
        }
    }
}

impl Session<'_> {
    pub(super) fn user_seek(&mut self, request: SeekRequest) {
        if !self.seekable {
            return;
        }
        let Some(target) = (match request {
            SeekRequest::To(at) => Some(at),
            SeekRequest::Back => self.history.back.back().copied(),
            SeekRequest::Forward => self.history.forward.back().copied(),
        }) else {
            return;
        };
        let from = self.position;
        match self.seek(target) {
            Err(error) => self.report(error),
            Ok(()) => {
                self.history.record(from, self.position, request);
                // Otherwise playback immediately snaps back to A after jumping past B.
                if let Loop::Range(a, b) = self.region
                    && !(a..b).contains(&self.position)
                {
                    self.region = Loop::Off;
                }
                publish_event(self.updates, |events| {
                    events.snapshot.seek_targets = self.history.targets();
                    events.snapshot.region = self.region;
                    if !matches!(request, SeekRequest::To(_)) {
                        events.update.feedback = Some(Feedback::Position(self.position));
                    }
                });
            }
        }
        self.update_transport();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_history_tracks_departures_and_discards_abandoned_branches() {
        let mut history = History::default();
        let s = Duration::from_secs;
        for i in 0..100 {
            history.record(s(i), s(i + 1), SeekRequest::To(s(i + 1)));
        }
        assert_eq!(history.back.len(), LIMIT);
        assert_eq!(history.back.front(), Some(&s(36)));
        history.record(s(105), s(99), SeekRequest::Back);
        assert_eq!(history.targets(), [Some(s(98)), Some(s(105))]);
        history.record(s(99), s(99), SeekRequest::To(s(99)));
        assert_eq!(history.targets()[1], Some(s(105)));
        history.record(s(101), s(105), SeekRequest::Forward);
        assert_eq!(history.targets(), [Some(s(101)), None]);
        history.record(s(105), s(101), SeekRequest::Back);
        history.record(s(101), s(23), SeekRequest::To(s(23)));
        assert_eq!(history.targets(), [Some(s(101)), None]);
    }
}
