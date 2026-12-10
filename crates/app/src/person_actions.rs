//! What the four controls on a chat person card mean, without the card. The
//! label, the reply text, and the hidden-login list are all plain values, so
//! the card can be tested without a window or a network.

/// One control on the person card, in keyboard order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    OpenChannel,
    CopyName,
    Reply,
    Hide,
}

impl Action {
    pub(super) const ALL: [Action; 4] = [
        Action::OpenChannel,
        Action::CopyName,
        Action::Reply,
        Action::Hide,
    ];

    /// The control's text. Hide names the login, because a viewer may have
    /// several cards open in a session and the last one is the one in view.
    pub(super) fn label(self, login: &str) -> String {
        match self {
            Action::OpenChannel => "Open channel".to_string(),
            Action::CopyName => "Copy name".to_string(),
            Action::Reply => "Reply".to_string(),
            Action::Hide => {
                let login = normalize_login(login);
                if login.is_empty() {
                    "Hide this login".to_string()
                } else {
                    format!("Hide @{login}")
                }
            }
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Action::OpenChannel => "open-channel",
            Action::CopyName => "copy-name",
            Action::Reply => "reply",
            Action::Hide => "hide-login",
        }
    }
}

/// The composer text a Reply action inserts. A mention is the login with an
/// `@`, never the display name, because Twitch links only the login.
pub(super) fn reply_text(login: &str) -> String {
    let login = normalize_login(login);
    if login.is_empty() {
        String::new()
    } else {
        format!("@{login} ")
    }
}

/// The hidden-login list with `login` added, or `None` when it is already
/// listed or would pass the cap. The result keeps the list's own leading
/// entries and joins with a comma and a space, which the settings field reads
/// back as one list.
pub(super) fn hidden_list_with(list: &str, login: &str, cap: usize) -> Option<String> {
    let login = normalize_login(login);
    if login.is_empty() || hidden_list_has(list, &login) {
        return None;
    }
    let base = list.trim().trim_end_matches(',').trim_end();
    let next = if base.is_empty() {
        login
    } else {
        format!("{base}, {login}")
    };
    (next.chars().count() <= cap).then_some(next)
}

/// Whether the viewer's list already holds this login. The list accepts
/// commas, spaces, and a leading `@`, so the check tolerates the same.
pub(super) fn hidden_list_has(list: &str, login: &str) -> bool {
    let login = normalize_login(login);
    if login.is_empty() {
        return false;
    }
    list.split(|ch: char| ch == ',' || ch.is_whitespace())
        .map(|entry| entry.trim().trim_start_matches('@'))
        .any(|entry| entry.eq_ignore_ascii_case(&login))
}

fn normalize_login(login: &str) -> String {
    login
        .trim()
        .trim_start_matches('@')
        .trim()
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::{Action, hidden_list_has, hidden_list_with, reply_text};

    #[test]
    fn every_action_has_a_label_naming_the_target() {
        assert_eq!(Action::OpenChannel.label("viewer"), "Open channel");
        assert_eq!(Action::CopyName.label("viewer"), "Copy name");
        assert_eq!(Action::Reply.label("viewer"), "Reply");
        assert_eq!(Action::Hide.label("Viewer"), "Hide @viewer");

        assert_eq!(Action::ALL[0].id(), "open-channel");
        assert_eq!(Action::ALL[1].id(), "copy-name");
        assert_eq!(Action::ALL[2].id(), "reply");
        assert_eq!(Action::ALL[3].id(), "hide-login");
    }

    #[test]
    fn a_reply_mentions_the_login_and_leaves_a_space() {
        assert_eq!(reply_text("Viewer"), "@viewer ");
        assert_eq!(reply_text(" @viewer "), "@viewer ");
        assert_eq!(reply_text(""), "");
        assert_eq!(reply_text("@"), "");
    }

    #[test]
    fn hiding_adds_the_login_after_the_existing_list() {
        assert_eq!(
            hidden_list_with("", "viewer", 512).as_deref(),
            Some("viewer")
        );
        assert_eq!(
            hidden_list_with("one, two", "viewer", 512).as_deref(),
            Some("one, two, viewer")
        );
        assert_eq!(
            hidden_list_with("one, two,", "viewer", 512).as_deref(),
            Some("one, two, viewer")
        );
        assert_eq!(
            hidden_list_with("  one   two  ", "viewer", 512).as_deref(),
            Some("one   two, viewer")
        );
    }

    #[test]
    fn hiding_an_already_listed_or_empty_login_changes_nothing() {
        assert_eq!(hidden_list_with("one, viewer", "VIEWER", 512), None);
        assert_eq!(hidden_list_with("one, @viewer", "viewer", 512), None);
        assert_eq!(hidden_list_with("one", "", 512), None);
        assert_eq!(hidden_list_with("one", " @ ", 512), None);
        assert!(hidden_list_has("one, @Viewer", "viewer"));
        assert!(!hidden_list_has("one, viewer_two", "viewer"));
        assert!(!hidden_list_has("one, viewer_two", ""));
    }

    #[test]
    fn hiding_respects_the_character_cap() {
        assert_eq!(
            hidden_list_with("one, two", "viewer", 16).as_deref(),
            Some("one, two, viewer")
        );
        assert_eq!(hidden_list_with("one, two", "viewer", 15), None);
        assert_eq!(hidden_list_with("", "viewer", 5), None);
        assert_eq!(hidden_list_with("", "viewer", 6).as_deref(), Some("viewer"));
    }

    #[test]
    fn the_reply_and_hide_labels_use_the_same_normalized_login() {
        assert_eq!(Action::Hide.label(" @VIEWER "), "Hide @viewer");
        assert_eq!(reply_text(" @VIEWER "), "@viewer ");
    }
}
