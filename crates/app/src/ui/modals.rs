//! Focus order inside the app's dialogs.
//!
//! A dialog takes the keyboard when it opens and keeps Tab inside its own
//! stops, so focus can never land on the shell behind it. The shell owns the
//! focus handles; this module only decides the order, which makes the rule
//! testable without a window.

/// One Tab or Shift+Tab inside a dialog of `len` stops. The ends wrap, so Tab
/// can never reach the shell behind the dialog. `None` for an empty dialog.
pub(super) fn step(len: usize, current: Option<usize>, back: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let current = current.map(|current| current.min(len - 1));
    Some(match current {
        None if back => len - 1,
        None => 0,
        Some(current) if back => (current + len - 1) % len,
        Some(current) => (current + 1) % len,
    })
}

/// The stop that takes focus when the dialog opens: the caller's preferred
/// stop when it is in range, otherwise the first one.
pub(super) fn on_open(len: usize, preferred: Option<usize>) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(preferred.filter(|preferred| *preferred < len).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_never_leaves_a_three_stop_dialog() {
        let mut current = Some(0);
        for _ in 0..12 {
            current = step(3, current, false);
            assert!(current.unwrap() < 3);
        }
        assert_eq!(current, Some(0));
    }

    #[test]
    fn shift_tab_never_leaves_a_three_stop_dialog() {
        let mut current = Some(0);
        for _ in 0..12 {
            current = step(3, current, true);
            assert!(current.unwrap() < 3);
        }
        assert_eq!(current, Some(0));
    }

    #[test]
    fn an_empty_dialog_has_no_stop() {
        assert_eq!(step(0, None, false), None);
        assert_eq!(step(0, Some(2), true), None);
        assert_eq!(on_open(0, Some(0)), None);
    }

    #[test]
    fn a_stale_stop_starts_from_the_near_end() {
        assert_eq!(step(3, Some(9), false), Some(0));
        assert_eq!(step(3, Some(9), true), Some(1));
        assert_eq!(step(3, None, false), Some(0));
        assert_eq!(step(3, None, true), Some(2));
    }

    #[test]
    fn opening_picks_the_preferred_stop_when_it_exists() {
        assert_eq!(on_open(3, Some(2)), Some(2));
        assert_eq!(on_open(3, Some(7)), Some(0));
        assert_eq!(on_open(3, None), Some(0));
    }
}
