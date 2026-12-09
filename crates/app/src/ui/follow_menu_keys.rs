//! Keyboard state for a followed channel's menu.
//!
//! The menu lives in its own non-activating window, so the pointer never has to
//! share it with the keyboard. A keyboard menu opens on its first entry and
//! walks the rows the pointer can click; a mouse menu has no highlight. Enter
//! runs the entry, Escape gives the keyboard back to the followed list.

/// One action the menu offers, in paint order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Entry {
    Favorite,
    Vods,
    Reset,
}

/// The rows a channel's menu shows. Reset appears only when the channel has its
/// own quality, volume, or mute to drop.
pub(super) fn entries(overrides: bool) -> usize {
    if overrides { 3 } else { 2 }
}

/// The action on one row, or None past the last row.
pub(super) fn entry(index: usize, overrides: bool) -> Option<Entry> {
    match index {
        0 => Some(Entry::Favorite),
        1 => Some(Entry::Vods),
        2 if overrides => Some(Entry::Reset),
        _ => None,
    }
}

/// One Up or Down. A menu stops at its ends instead of wrapping, so a held
/// arrow never jumps from the last row to the first.
pub(super) fn step(len: usize, current: usize, back: bool) -> usize {
    if len == 0 {
        return 0;
    }
    let current = current.min(len - 1);
    if back {
        current.saturating_sub(1)
    } else {
        (current + 1).min(len - 1)
    }
}

/// Shift+F10 and the menu key open the menu on the row the keyboard is on.
/// Plain F10 and every other key stay with the shell.
pub(super) fn opens(key: &str, shift: bool) -> bool {
    (shift && key.eq_ignore_ascii_case("f10"))
        || matches!(
            key.to_ascii_lowercase().as_str(),
            "menu" | "apps" | "contextmenu"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_without_preferences_offers_two_entries() {
        assert_eq!(entries(false), 2);
        assert_eq!(entry(0, false), Some(Entry::Favorite));
        assert_eq!(entry(1, false), Some(Entry::Vods));
    }

    #[test]
    fn a_channel_with_preferences_adds_the_reset_entry() {
        assert_eq!(entries(true), 3);
        assert_eq!(entry(2, true), Some(Entry::Reset));
        assert_eq!(entry(2, false), None);
    }

    #[test]
    fn enter_past_the_last_entry_runs_nothing() {
        assert_eq!(entry(2, false), None);
        assert_eq!(entry(3, true), None);
        assert_eq!(entry(9, true), None);
    }

    #[test]
    fn the_arrows_walk_one_row_and_stop_at_both_ends() {
        assert_eq!(step(2, 0, false), 1);
        assert_eq!(step(2, 1, false), 1);
        assert_eq!(step(2, 1, true), 0);
        assert_eq!(step(2, 0, true), 0);
        assert_eq!(step(3, 0, false), 1);
        assert_eq!(step(3, 1, false), 2);
        assert_eq!(step(3, 2, false), 2);
    }

    #[test]
    fn a_menu_that_shrank_clamps_before_it_moves() {
        assert_eq!(step(2, 9, false), 1);
        assert_eq!(step(2, 9, true), 0);
        assert_eq!(step(0, 1, false), 0);
        assert_eq!(step(0, 1, true), 0);
    }

    #[test]
    fn shift_f10_and_the_menu_key_open_the_menu() {
        assert!(opens("f10", true));
        assert!(opens("F10", true));
        assert!(opens("menu", false));
        assert!(opens("Apps", false));
        assert!(opens("contextmenu", false));
    }

    #[test]
    fn plain_f10_and_letters_stay_with_the_list() {
        assert!(!opens("f10", false));
        assert!(!opens("enter", false));
        assert!(!opens("m", false));
        assert!(!opens("escape", true));
    }
}
