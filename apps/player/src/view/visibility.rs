use super::*;

/// A presentation preference. The decoder keeps both lanes timed and searchable.
#[derive(Clone, Copy, Default)]
pub(super) struct Visibility {
    hidden: [bool; 2],
    muted: bool,
}

impl Visibility {
    pub(super) fn shows(self, lane: Lane) -> bool {
        !self.muted && !self.hidden[lane as usize]
    }

    pub(super) fn toggle(&mut self, lane: Lane) {
        if self.muted {
            self.hidden = [true; 2];
            self.muted = false;
        }
        self.hidden[lane as usize] ^= true;
    }

    pub(super) fn toggled_all(mut self, state: &Snapshot) -> Self {
        let any_enabled = [Lane::Primary, Lane::Secondary]
            .into_iter()
            .any(|lane| state.subtitle(lane).track.is_some() && !self.hidden[lane as usize]);
        if any_enabled {
            self.muted = !self.muted;
        } else {
            self = Self::default();
        }
        self
    }

    pub(super) fn muted(self) -> bool {
        self.muted
    }

    fn apply(self, state: &mut Snapshot) {
        for (lane, sub) in [
            (Lane::Primary, &mut state.primary),
            (Lane::Secondary, &mut state.secondary),
        ] {
            if !self.shows(lane) {
                sub.caption = None;
                sub.styled = None;
            }
        }
    }
}

impl PlayerView {
    pub(super) fn visible_snapshot(&self) -> Option<Snapshot> {
        let mut state = self.playback.as_ref()?.snapshot();
        self.visibility.apply(&mut state);
        Some(state)
    }
}

#[test]
fn master_switch_remembers_translation_and_never_deselects_tracks() {
    let mut state = Snapshot::default();
    state.primary.track = Some(1);
    state.secondary.track = Some(2);
    state.secondary.timing.delay_ms = 500;
    state.primary.caption = Some("A".into());
    state.secondary.caption = Some("B".into());
    let mut visibility = Visibility::default();
    visibility.toggle(Lane::Secondary);
    visibility = visibility.toggled_all(&state);
    assert!(!visibility.shows(Lane::Primary));
    visibility = visibility.toggled_all(&state);
    visibility.apply(&mut state);
    assert_eq!(state.primary.caption.as_deref(), Some("A"));
    assert!(state.secondary.caption.is_none());
    assert_eq!(state.secondary.track, Some(2));
    assert_eq!(state.secondary.timing.delay_ms, 500);
    visibility.toggle(Lane::Primary);
    visibility = visibility.toggled_all(&state);
    assert!(visibility.shows(Lane::Secondary) && visibility.shows(Lane::Primary));
}
