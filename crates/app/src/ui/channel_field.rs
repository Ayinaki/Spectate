//! Key routing for the channel field.
//!
//! The field is not a gpui text input: it draws its own caret and does its own
//! editing in the shell's key handler. That handler ends by swallowing the key,
//! which used to swallow Tab as well, so focus could not leave the field
//! without a mouse. The field still owns every printable key, including Space,
//! and Tab is the one key it hands back to the shell.

/// What the field's key handler does with one press.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum FieldRoute {
    /// The shell moves focus. True means backward (Shift+Tab).
    Leave { back: bool },
    /// The field handles it: editing, caret motion, Enter to watch, Escape.
    Consume,
}

/// Route one press by the field. Tab and Shift+Tab leave the field for the
/// shell's focus order; every other key belongs to the field.
pub(super) fn route(key: &str, shift: bool) -> FieldRoute {
    if key.eq_ignore_ascii_case("tab") {
        FieldRoute::Leave { back: shift }
    } else {
        FieldRoute::Consume
    }
}

/// The text the field accepts from one press: printable characters only.
pub(super) fn accepts_text(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_leaves_the_field_in_the_pressed_direction() {
        assert_eq!(route("tab", false), FieldRoute::Leave { back: false });
        assert_eq!(route("Tab", true), FieldRoute::Leave { back: true });
    }

    #[test]
    fn the_field_keeps_space_and_every_printable_key() {
        assert_eq!(route("space", false), FieldRoute::Consume);
        assert_eq!(route("a", false), FieldRoute::Consume);
        assert_eq!(route("enter", false), FieldRoute::Consume);
        assert_eq!(route("escape", false), FieldRoute::Consume);
        assert_eq!(route("down", false), FieldRoute::Consume);
    }

    #[test]
    fn only_printable_text_reaches_the_field() {
        assert!(accepts_text("some_login"));
        assert!(accepts_text("a b"));
        assert!(!accepts_text(""));
        assert!(!accepts_text("\u{7}"));
        assert!(!accepts_text("ab\ncd"));
    }
}
