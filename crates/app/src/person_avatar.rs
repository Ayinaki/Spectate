//! The small avatar at the top of a chat person card, kept as a state rather
//! than a promise. A slow or missing fetch keeps the name's first letter; a
//! failed one shows the shared image retry line and Retry action.

/// What the card has for an avatar right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AvatarState {
    /// The viewer's profile is not known yet, the card has not asked, or the
    /// session is signed out. The card shows the initial.
    Missing,
    /// A profile request is in flight. The card shows the initial.
    Loading,
    /// The image cache holds the avatar for this URL.
    Ready(String),
    /// The fetch or the decode failed. The card shows the shared image retry
    /// line, and Retry asks for the profile again for this login.
    Failed,
}

/// The image cache key for one viewer's card avatar.
pub(super) fn avatar_key(login: &str) -> String {
    format!(
        "person-avatar:{}",
        login.trim().trim_start_matches('@').to_ascii_lowercase()
    )
}

/// The card draws a small avatar. Twitch URLs end in `-300x300`; the small
/// variant is a smaller download for the same face. Any other shape passes
/// through unchanged.
pub(super) fn avatar_url(profile_url: &str) -> String {
    profile_url.replace("-300x300", "-70x70")
}

/// The first alphanumeric character of the display name, uppercased. A name
/// with no such character uses a question mark, so the circle is never blank.
pub(super) fn initial(name: &str) -> String {
    name.chars()
        .find(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

/// The URL the image cache should hold, or `None` while the card draws the
/// initial.
pub(super) fn cache_url(state: &AvatarState) -> Option<&str> {
    match state {
        AvatarState::Ready(url) => Some(url),
        AvatarState::Missing | AvatarState::Loading | AvatarState::Failed => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{AvatarState, avatar_key, avatar_url, cache_url, initial};

    #[test]
    fn the_avatar_key_is_one_entry_per_login() {
        assert_eq!(avatar_key("Viewer"), "person-avatar:viewer");
        assert_eq!(avatar_key(" @viewer "), "person-avatar:viewer");
        assert_eq!(avatar_key(""), "person-avatar:");
    }

    #[test]
    fn the_avatar_url_uses_the_small_variant() {
        assert_eq!(
            avatar_url("https://example.test/a-300x300.png"),
            "https://example.test/a-70x70.png"
        );
        assert_eq!(
            avatar_url("https://example.test/a.png"),
            "https://example.test/a.png"
        );
        assert_eq!(avatar_url(""), "");
    }

    #[test]
    fn the_initial_is_the_first_readable_character() {
        assert_eq!(initial("viewer"), "V");
        assert_eq!(initial("  @viewer"), "V");
        assert_eq!(initial("émile"), "É");
        assert_eq!(initial("42"), "4");
        assert_eq!(initial(""), "?");
        assert_eq!(initial("  ...  "), "?");
    }

    #[test]
    fn only_a_ready_state_has_a_cached_url() {
        assert_eq!(
            cache_url(&AvatarState::Ready(
                "https://example.test/a.png".to_string()
            )),
            Some("https://example.test/a.png")
        );
        assert_eq!(cache_url(&AvatarState::Missing), None);
        assert_eq!(cache_url(&AvatarState::Loading), None);
        assert_eq!(cache_url(&AvatarState::Failed), None);
    }
}
