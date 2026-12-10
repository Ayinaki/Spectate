//! Whether a chat line names a viewer, so the row can mark it.
//!
//! The name counts with or without `@`, must stand alone, and never counts
//! inside a link.

use crate::links::{LinkRun, split_links};

/// Whether `text` names `login`, ignoring case. An empty login, which is the
/// signed-out case, matches nothing.
pub fn mentions(text: &str, login: &str) -> bool {
    let login = login.trim();
    if login.is_empty() {
        return false;
    }
    split_links(text).into_iter().any(|run| match run {
        LinkRun::Text(part) => part_mentions(part, login),
        LinkRun::Link(_) => false,
    })
}

/// A mention inside one run of plain text.
fn part_mentions(text: &str, login: &str) -> bool {
    text.char_indices().any(|(start, _)| {
        let Some(end) = name_end(text, start, login) else {
            return false;
        };
        !joins_word(text[..start].chars().next_back()) && !joins_word(text[end..].chars().next())
    })
}

fn joins_word(next: Option<char>) -> bool {
    next.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// The end of `login` at `start`, matched without case, or None when the text
/// does not spell it there.
fn name_end(text: &str, start: usize, login: &str) -> Option<usize> {
    let mut chars = text[start..].char_indices();
    let mut end = start;
    for expected in login.chars() {
        let (offset, actual) = chars.next()?;
        if !actual.eq_ignore_ascii_case(&expected) {
            return None;
        }
        end = start + offset + actual.len_utf8();
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::mentions;

    #[test]
    fn a_mention_with_the_at_sign_matches() {
        assert!(mentions("@crayon_fps hello", "crayon_fps"));
    }

    #[test]
    fn a_mention_without_the_at_sign_matches() {
        assert!(mentions("crayon_fps hello", "crayon_fps"));
    }

    #[test]
    fn matching_ignores_case() {
        assert!(mentions("@CRAYON_FPS hello", "crayon_fps"));
        assert!(mentions("Crayon_Fps, hello", "crayon_fps"));
        assert!(mentions("hello @crayon_fps", "Crayon_Fps"));
    }

    #[test]
    fn a_longer_name_is_not_a_mention() {
        assert!(!mentions("@crayon_fps2 hello", "crayon_fps"));
        assert!(!mentions("crayon_fps2 hello", "crayon_fps"));
        assert!(!mentions("its_crayon_fps hello", "crayon_fps"));
        assert!(!mentions("crayon_fpsfan hello", "crayon_fps"));
    }

    #[test]
    fn a_name_inside_a_link_is_not_a_mention() {
        assert!(!mentions("https://twitch.tv/crayon_fps", "crayon_fps"));
        assert!(!mentions("https://example.com/u/crayon_fps", "crayon_fps"));
        assert!(!mentions(
            "look at https://example.com/u/crayon_fps now",
            "crayon_fps"
        ));
    }

    #[test]
    fn an_empty_login_matches_nothing() {
        assert!(!mentions("@crayon_fps hello", ""));
        assert!(!mentions("@crayon_fps hello", "   "));
    }

    #[test]
    fn a_signed_out_viewer_matches_nothing() {
        assert!(!mentions("@crayon_fps hello", ""));
        assert!(!mentions("crayon_fps", ""));
    }

    #[test]
    fn punctuation_around_the_name_still_matches() {
        assert!(mentions("crayon_fps!", "crayon_fps"));
        assert!(mentions("(crayon_fps)", "crayon_fps"));
        assert!(mentions("hi crayon_fps, how are you", "crayon_fps"));
        assert!(mentions("crayon_fps: hello", "crayon_fps"));
    }

    #[test]
    fn a_line_without_the_name_does_not_match() {
        assert!(!mentions("hello chat", "crayon_fps"));
        assert!(!mentions("", "crayon_fps"));
        assert!(!mentions("praised crayon", "crayon_fps"));
    }
}
