use super::*;

/// The caller handles empty results before requesting a cursor. Return an
/// explicit reveal signal so a passive redraw never cancels wheel momentum.
#[component]
pub(super) fn cursor(
    ui: &mut Ui<'_>,
    count: usize,
    changed: bool,
    navigation: Option<InputNavigation>,
) -> (usize, bool) {
    ui.local(
        || 0usize,
        |index, _| {
            let last = count - 1;
            *index = if changed { 0 } else { (*index).min(last) };
            let result = navigate(*index, count, navigation);
            *index = result.0;
            result
        },
    )
}

pub(super) fn navigate(
    index: usize,
    count: usize,
    navigation: Option<InputNavigation>,
) -> (usize, bool) {
    let last = count - 1;
    let next = match navigation {
        Some(InputNavigation::Next) => (index + 1).min(last),
        Some(InputNavigation::Previous) => index.saturating_sub(1),
        Some(InputNavigation::PageDown) => (index + 8).min(last),
        Some(InputNavigation::PageUp) => index.saturating_sub(8),
        _ => return (index, false),
    };
    (next, true)
}
