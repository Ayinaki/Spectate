//! When the followed list shows a channel card.
//!
//! Hover opens the card by itself after a rest. The keyboard needs the same
//! card on the row it is on, so a viewer can read the row without a pointer.
//! The rule lives here so it can be tested without a window: the card belongs
//! to the focused list, to a live row only, and never while the follow menu is
//! covering it.

/// True when the row under the keyboard should wear the hover card. The list
/// must hold the keyboard, the cursor must be on a live row, and the menu must
/// be closed. An offline row has no preview, so it shows no card, exactly as a
/// hovered offline row does not.
pub(super) fn shows(focused: bool, cursor: Option<usize>, live: bool, menu_open: bool) -> bool {
    focused && cursor.is_some() && live && !menu_open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_focused_live_row_shows_the_card() {
        assert!(shows(true, Some(2), true, false));
    }

    #[test]
    fn a_list_without_the_keyboard_shows_no_card() {
        assert!(!shows(false, Some(2), true, false));
        assert!(!shows(false, None, false, false));
    }

    #[test]
    fn an_offline_row_shows_no_card() {
        assert!(!shows(true, Some(2), false, false));
    }

    #[test]
    fn an_open_menu_suppresses_the_card() {
        assert!(!shows(true, Some(2), true, true));
    }
}
