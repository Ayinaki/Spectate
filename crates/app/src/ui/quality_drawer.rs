//! Keyboard state for the quality drawer.
//!
//! The drawer is a row of rendition chips. The player's current rendition is
//! drawn with its own marker, and the keyboard cursor is a second thing that
//! moves with the arrow keys. Keeping them separate means a viewer can read
//! what is on without losing where the keyboard is.

/// The drawer's first row: the app picks the rendition itself. No Twitch
/// rendition id can collide with it.
pub(super) const BEST_AVAILABLE: &str = "best-available";
/// What that row reads as.
pub(super) const BEST_AVAILABLE_LABEL: &str = "Best available";

/// What one press means to the open drawer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DrawerKey {
    Previous,
    Next,
    Choose,
    Close,
    Ignore,
}

/// The drawer's cursor when it opens: the current rendition's row, or the first
/// row when the current one is not in the list.
pub(super) fn opening_cursor(ids: &[String], selected: Option<&str>) -> usize {
    selected
        .and_then(|selected| ids.iter().position(|id| id == selected))
        .unwrap_or(0)
}

/// Up and Left move toward the start, Down and Right toward the end. Enter
/// chooses, Escape closes, and every other key is left to the shell.
pub(super) fn key(key: &str) -> DrawerKey {
    match key.to_ascii_lowercase().as_str() {
        "up" | "left" => DrawerKey::Previous,
        "down" | "right" => DrawerKey::Next,
        "enter" => DrawerKey::Choose,
        "escape" => DrawerKey::Close,
        _ => DrawerKey::Ignore,
    }
}

/// The row a Previous or Next press lands on. Both ends wrap, so the cursor is
/// never lost off the row. An index past the end starts from the near end.
pub(super) fn step(len: usize, current: usize, back: bool) -> usize {
    if len == 0 {
        return 0;
    }
    let current = current.min(len - 1);
    if back {
        (current + len - 1) % len
    } else {
        (current + 1) % len
    }
}

/// True for the rendition the player is on, so the drawer's marker and the
/// keyboard cursor stay apart.
pub(super) fn is_current(id: &str, selected: Option<&str>) -> bool {
    selected == Some(id)
}

/// Enter and Space open the drawer from the focused quality button.
pub(super) fn opens(key: &str) -> bool {
    key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("space")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> Vec<String> {
        ["chunked", "720p60", "480p"]
            .iter()
            .map(|id| id.to_string())
            .collect()
    }

    #[test]
    fn the_drawer_opens_on_the_current_rendition() {
        assert_eq!(opening_cursor(&ids(), Some("720p60")), 1);
    }

    #[test]
    fn a_missing_current_rendition_opens_on_the_first_row() {
        assert_eq!(opening_cursor(&ids(), Some("audio_only")), 0);
        assert_eq!(opening_cursor(&ids(), None), 0);
    }

    #[test]
    fn an_empty_drawer_has_one_cursor_position() {
        assert_eq!(opening_cursor(&[], Some("720p60")), 0);
        assert_eq!(step(0, 0, false), 0);
        assert_eq!(step(0, 3, true), 0);
    }

    #[test]
    fn the_cursor_wraps_at_both_ends() {
        assert_eq!(step(3, 2, false), 0);
        assert_eq!(step(3, 0, true), 2);
    }

    #[test]
    fn a_stale_cursor_index_clamps_before_it_moves() {
        assert_eq!(step(3, 9, false), 0);
        assert_eq!(step(3, 9, true), 1);
    }

    #[test]
    fn arrows_move_the_cursor_and_enter_and_escape_do_their_own_job() {
        assert_eq!(key("up"), DrawerKey::Previous);
        assert_eq!(key("Left"), DrawerKey::Previous);
        assert_eq!(key("down"), DrawerKey::Next);
        assert_eq!(key("Right"), DrawerKey::Next);
        assert_eq!(key("enter"), DrawerKey::Choose);
        assert_eq!(key("escape"), DrawerKey::Close);
        assert_eq!(key("k"), DrawerKey::Ignore);
    }

    #[test]
    fn the_marker_names_only_the_playing_rendition() {
        assert!(is_current("720p60", Some("720p60")));
        assert!(!is_current("480p", Some("720p60")));
        assert!(!is_current("480p", None));
    }

    #[test]
    fn only_enter_and_space_open_the_drawer() {
        assert!(opens("enter"));
        assert!(opens("Space"));
        assert!(!opens("tab"));
        assert!(!opens("q"));
    }
}
