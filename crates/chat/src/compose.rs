const MAX_MESSAGE_CHARS: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Composer {
    text: String,
}

impl Composer {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Append sanitized input, collapsing whitespace and stopping at 500
    /// characters. Returns whether the buffer changed.
    pub fn input(&mut self, input: &str) -> bool {
        let mut count = self.text.chars().count();
        if count >= MAX_MESSAGE_CHARS {
            return false;
        }

        let mut changed = false;
        let mut last_was_space = self
            .text
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace);

        for ch in input.chars() {
            let ch = if ch.is_whitespace() {
                ' '
            } else if ch.is_control() {
                continue;
            } else {
                ch
            };

            if ch == ' ' && (last_was_space || self.text.is_empty()) {
                continue;
            }

            if count >= MAX_MESSAGE_CHARS {
                break;
            }

            self.text.push(ch);
            count += 1;
            changed = true;
            last_was_space = ch == ' ';
        }

        changed
    }

    /// Replace `remove` characters at `at` with `name` and one space, so a
    /// picked emote name lands where its `:fragment` was and the text after it
    /// stays. No second space when the character after the removed text is
    /// already whitespace. `at` and `remove` clamp to the text, and the 500
    /// character cap still applies. Returns whether the buffer changed.
    pub fn insert_emote(&mut self, at: usize, remove: usize, name: &str) -> bool {
        let chars: Vec<char> = self.text.chars().collect();
        let at = at.min(chars.len());
        let end = at.saturating_add(remove).min(chars.len());
        let tail = &chars[end..];
        let space = !tail.first().is_some_and(|ch| ch.is_whitespace());

        let mut next: Vec<char> = chars[..at].to_vec();
        next.extend(name.chars());
        if space {
            next.push(' ');
        }
        next.extend_from_slice(tail);
        next.truncate(MAX_MESSAGE_CHARS);

        let next: String = next.into_iter().collect();
        if next == self.text {
            return false;
        }
        self.text = next;
        true
    }

    pub fn backspace(&mut self) -> bool {
        self.text.pop().is_some()
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }

    pub fn take(&mut self) -> Option<String> {
        let text = self.text.trim().to_owned();
        self.text.clear();
        if text.is_empty() { None } else { Some(text) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_plain_text_and_collapses_whitespace() {
        let mut composer = Composer::default();

        assert!(composer.input("  hello \n\t  world  "));
        assert_eq!(composer.text(), "hello world ");
        assert!(composer.input("next"));
        assert_eq!(composer.text(), "hello world next");
    }

    #[test]
    fn drops_control_characters_but_keeps_word_spacing() {
        let mut composer = Composer::default();

        assert!(composer.input("one\r\ntwo\tthree\u{0}four"));
        assert_eq!(composer.text(), "one two threefour");
    }

    #[test]
    fn only_control_input_changes_nothing() {
        let mut composer = Composer::default();

        assert!(!composer.input("\u{0}\u{7}\r\n\t"));
        assert_eq!(composer.text(), "");
    }

    #[test]
    fn caps_at_five_hundred_characters() {
        let mut composer = Composer::default();
        let full = "a".repeat(MAX_MESSAGE_CHARS);

        assert!(composer.input(&full));
        assert_eq!(composer.text().chars().count(), MAX_MESSAGE_CHARS);
        assert!(!composer.input("b"));
        assert_eq!(composer.text(), full);
    }

    #[test]
    fn caps_a_partial_append_at_the_remaining_space() {
        let mut composer = Composer::default();

        assert!(composer.input(&"a".repeat(MAX_MESSAGE_CHARS - 1)));
        assert!(composer.input("bc"));
        assert_eq!(composer.text().chars().count(), MAX_MESSAGE_CHARS);
        assert_eq!(composer.text().chars().next_back(), Some('b'));
        assert!(!composer.input("c"));
    }

    #[test]
    fn a_picked_emote_replaces_its_fragment_and_keeps_a_space() {
        let mut composer = Composer::default();

        assert!(composer.input("hi :kap"));
        assert!(composer.insert_emote(3, 4, "Kappa"));
        assert_eq!(composer.text(), "hi Kappa ");
    }

    #[test]
    fn a_pick_keeps_the_text_after_the_fragment() {
        let mut composer = Composer::default();

        assert!(composer.input("hi :kap friend"));
        assert!(composer.insert_emote(3, 4, "Kappa"));
        assert_eq!(composer.text(), "hi Kappa friend");
    }

    #[test]
    fn a_pick_replaces_a_lone_colon() {
        let mut composer = Composer::default();

        assert!(composer.input(":"));
        assert!(composer.insert_emote(0, 1, "Kappa"));
        assert_eq!(composer.text(), "Kappa ");

        composer.clear();
        assert!(composer.input("hi :"));
        assert!(composer.insert_emote(3, 1, "Kappa"));
        assert_eq!(composer.text(), "hi Kappa ");
    }

    #[test]
    fn a_pick_clamps_past_the_end_of_the_text() {
        let mut composer = Composer::default();

        assert!(composer.input("hi :kap"));
        assert!(composer.insert_emote(3, 99, "Kappa"));
        assert_eq!(composer.text(), "hi Kappa ");
    }

    #[test]
    fn a_pick_that_the_cap_cuts_changes_nothing_on_a_full_field() {
        let mut composer = Composer::default();

        assert!(composer.input(&"a".repeat(MAX_MESSAGE_CHARS)));
        assert!(!composer.insert_emote(MAX_MESSAGE_CHARS, 0, "Kappa"));
        assert_eq!(composer.text().chars().count(), MAX_MESSAGE_CHARS);
    }

    #[test]
    fn backspace_removes_one_character_and_clear_empties() {
        let mut composer = Composer::default();

        assert!(!composer.backspace());
        assert!(composer.input("hello"));
        assert!(composer.backspace());
        assert_eq!(composer.text(), "hell");
        composer.clear();
        assert!(composer.is_empty());
        assert_eq!(composer.text(), "");
    }

    #[test]
    fn take_trims_and_clears_only_a_real_message() {
        let mut composer = Composer::default();

        assert!(composer.input("  hi there  "));
        assert_eq!(composer.take().as_deref(), Some("hi there"));
        assert!(composer.is_empty());
        assert_eq!(composer.take(), None);

        assert!(!composer.input("   "));
        assert_eq!(composer.take(), None);
    }
}
