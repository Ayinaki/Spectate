//! What a pasted Twitch session token gives away, and the one-time check that
//! runs before it is saved.

use spectate_twitch::AccessToken;

/// The first line above the token field. It carries the fact the rest of the
/// panel used to leave out.
pub const FIELD_HEADLINE: &str =
    "A session token gives full access to your Twitch account, not just watching.";

/// The detail under the headline, one short line each.
pub const FIELD_LINES: [&str; 4] = [
    "Anyone who holds it can act as you.",
    "Sign out of Twitch in the browser you copied it from to revoke it. Changing your Twitch password also ends it.",
    "Some account features stop working with it, like the followed list.",
    "The pairing code is safer. Most people should use it.",
];

/// True of this app only: the token is sealed with DPAPI and the only host it
/// reaches is Twitch.
pub const FIELD_FOOTNOTE: &str =
    "Spectate encrypts the token on this PC and sends it only to Twitch.";

pub const CONFIRM_TITLE: &str = "Use this session token?";

pub const CONFIRM_BODY: &str = "A session token gives full access to your Twitch account, not just watching. Anyone who holds it can act as you. Sign out of Twitch in the browser you copied it from to revoke it. The pairing code is safer. Most people should use it.";

/// The token the viewer already confirmed. A token is a unique string, so one
/// slot is enough: the same token is never asked about twice, and a new token
/// always asks. Nothing here is saved, and a login loaded at launch does not
/// pass through this check.
#[derive(Default)]
pub struct TokenConsent {
    acknowledged: Option<AccessToken>,
}

impl TokenConsent {
    pub fn needs_confirmation(&self, token: &AccessToken) -> bool {
        self.acknowledged.as_ref() != Some(token)
    }

    pub fn acknowledge(&mut self, token: &AccessToken) {
        self.acknowledged = Some(token.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CONFIRM_BODY, CONFIRM_TITLE, FIELD_FOOTNOTE, FIELD_HEADLINE, FIELD_LINES, TokenConsent,
    };
    use spectate_twitch::AccessToken;

    #[test]
    fn the_first_token_needs_a_confirmation() {
        assert!(TokenConsent::default().needs_confirmation(&AccessToken::new("abc123")));
    }

    #[test]
    fn a_confirmed_token_is_not_asked_again() {
        let mut consent = TokenConsent::default();
        consent.acknowledge(&AccessToken::new("abc123"));

        assert!(!consent.needs_confirmation(&AccessToken::new("abc123")));
        // The same value pasted with the prefix or padding is the same token.
        assert!(!consent.needs_confirmation(&AccessToken::new(" oauth:abc123 ")));
    }

    #[test]
    fn a_different_token_asks_again() {
        let mut consent = TokenConsent::default();
        consent.acknowledge(&AccessToken::new("abc123"));

        assert!(consent.needs_confirmation(&AccessToken::new("def456")));
    }

    #[test]
    fn the_warning_names_the_access_the_holder_and_the_way_out() {
        let text = format!("{FIELD_HEADLINE} {CONFIRM_BODY} {}", FIELD_LINES.join(" "));
        assert!(text.contains("full access"));
        assert!(text.contains("act as you"));
        assert!(text.contains("Sign out of Twitch"));
        assert!(text.contains("pairing code is safer"));
        assert!(text.contains("followed list"));
    }

    #[test]
    fn every_line_stays_short_and_plain() {
        for line in [FIELD_HEADLINE, FIELD_FOOTNOTE, CONFIRM_TITLE, CONFIRM_BODY]
            .into_iter()
            .chain(FIELD_LINES)
        {
            assert!(!line.contains('\u{2014}'), "no em dash: {line}");
            assert!(!line.contains('!'), "no exclamation mark: {line}");
        }
        // The field lines sit in a narrow box; each must stay one short line.
        for line in [FIELD_HEADLINE, FIELD_FOOTNOTE]
            .into_iter()
            .chain(FIELD_LINES)
        {
            assert!(line.chars().count() <= 140, "too long: {line}");
        }
        assert!(
            CONFIRM_BODY.chars().count() <= 240,
            "too long: {CONFIRM_BODY}"
        );
    }
}
