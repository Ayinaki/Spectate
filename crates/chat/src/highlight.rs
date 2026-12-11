use crate::ChatMessage;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalHighlight {
    user: Option<String>,
}

impl LocalHighlight {
    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    pub fn is_empty(&self) -> bool {
        self.user.is_none()
    }

    pub fn toggle_user(&mut self, author: &str) {
        let author = author.trim();
        let active = self
            .user
            .as_deref()
            .is_some_and(|user| user.eq_ignore_ascii_case(author));
        if author.is_empty() || active {
            self.user = None;
        } else {
            self.user = Some(author.to_string());
        }
    }

    pub fn clear(&mut self) {
        self.user = None;
    }

    pub fn matches(&self, message: &ChatMessage) -> bool {
        self.user
            .as_deref()
            .is_some_and(|user| message.author.name.eq_ignore_ascii_case(user))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Author, ChatMessage};

    fn message(author: &str) -> ChatMessage {
        ChatMessage {
            id: "message".to_string(),
            author: Author {
                name: author.to_string(),
                login: author.to_string(),
                color: None,
                badges: Vec::new(),
            },
            text: "hello".to_string(),
            emotes: Vec::new(),
            sent_at: None,
            reply: None,
        }
    }

    #[test]
    fn toggles_one_author_on_and_off() {
        let mut highlight = LocalHighlight::default();

        highlight.toggle_user("tarik");
        assert_eq!(highlight.user(), Some("tarik"));
        assert!(!highlight.is_empty());

        highlight.toggle_user("tarik");
        assert_eq!(highlight.user(), None);
        assert!(highlight.is_empty());
    }

    #[test]
    fn trims_the_author() {
        let mut highlight = LocalHighlight::default();

        highlight.toggle_user("  tarik  ");
        assert_eq!(highlight.user(), Some("tarik"));

        highlight.toggle_user("   ");
        assert!(highlight.is_empty());
    }

    #[test]
    fn toggling_replaces_a_different_author() {
        let mut highlight = LocalHighlight::default();

        highlight.toggle_user("tarik");
        highlight.toggle_user("shroud");
        assert_eq!(highlight.user(), Some("shroud"));
    }

    #[test]
    fn matching_is_case_insensitive() {
        let mut highlight = LocalHighlight::default();
        highlight.toggle_user("Tarik");

        assert!(highlight.matches(&message("tarik")));
        assert!(highlight.matches(&message("TARIK")));
    }

    #[test]
    fn other_authors_do_not_match() {
        let mut highlight = LocalHighlight::default();
        highlight.toggle_user("tarik");

        assert!(!highlight.matches(&message("shroud")));
    }

    #[test]
    fn empty_highlight_matches_nothing() {
        let highlight = LocalHighlight::default();

        assert!(!highlight.matches(&message("tarik")));
    }

    #[test]
    fn clear_removes_the_highlight() {
        let mut highlight = LocalHighlight::default();
        highlight.toggle_user("tarik");

        highlight.clear();
        assert!(highlight.is_empty());
        assert!(!highlight.matches(&message("tarik")));
    }
}
