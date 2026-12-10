//! What a pasted Twitch session token gives away, and the one-time check that
//! runs before it is saved.

use spectate_twitch::AccessToken;

/// The first line above the token field. It carries the fact the rest of the
/// panel used to leave out.
pub const FIELD_HEADLINE: &str = "This is the whole Twitch session, not a Spectate login.";

/// The detail under the headline, one short line each.
pub const FIELD_LINES: [&str; 4] = [
    "Anyone who holds it can act as your account, in Spectate or in a browser.",
    "You can end it from any device: change your Twitch password, or sign out of the browser you copied it from.",
    "The followed channel list usually stops working, because the token often lacks the permission it needs. Chat may work until it expires.",
    "Use the pairing code unless you need 2K. It keeps the followed list and chat, and refreshes itself. It stops at 1080p.",
];

/// True of this app only: the token is sealed with DPAPI and the only host it
/// reaches is Twitch.
pub const FIELD_FOOTNOTE: &str = "Spectate seals the token on this PC and sends it only to Twitch.";

/// The warning under the account row when the active login is a pasted token.
pub const ACCOUNT_HEADLINE: &str = "This login is the whole Twitch session.";

/// The detail under the account warning. It names what stops working and the
/// safer login, because the account row is where the choice is looked at again.
pub const ACCOUNT_LINE: &str = "It works outside Spectate, anyone who holds it can act as your account, and the followed list does not load with it. Switch account to use the pairing code, which keeps the followed list and chat and stops at 1080p.";

pub const CONFIRM_TITLE: &str = "Use the whole Twitch session?";

pub const CONFIRM_BODY: &str = "This is the whole signed-in session for your Twitch account, not a Spectate login. Anyone who holds it can act as you in any browser. The followed list usually stops working. Use the pairing code instead unless you need 2K; it keeps the followed list and chat, and stops at 1080p. Sign out of the browser you copied it from, or change your password, to end it.";

/// A pasted value that is plainly a token, not the 30-character client id of a
/// Twitch app. A bare token and a client id have the same shape, so this only
/// catches the prefixed and overlong values; the two fields never appear
/// together, and each paste button names its target.
pub fn looks_like_auth_token(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.to_ascii_lowercase().starts_with("oauth:") || trimmed.chars().count() > 40
}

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
        ACCOUNT_HEADLINE, ACCOUNT_LINE, CONFIRM_BODY, FIELD_FOOTNOTE, FIELD_HEADLINE, FIELD_LINES,
        TokenConsent, looks_like_auth_token,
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
    fn the_warning_names_the_session_the_holder_and_the_way_out() {
        let text = format!("{FIELD_HEADLINE} {CONFIRM_BODY} {}", FIELD_LINES.join(" "));
        assert!(text.contains("whole Twitch session"));
        assert!(text.contains("not a Spectate login"));
        assert!(text.contains("act as your account"));
        assert!(text.contains("end it from any device"));
        assert!(text.contains("followed channel list usually stops working"));
        assert!(text.contains("pairing code"));
    }

    #[test]
    fn the_account_note_names_the_cost_and_the_other_login() {
        let text = format!("{ACCOUNT_HEADLINE} {ACCOUNT_LINE}");
        assert!(text.contains("whole Twitch session"));
        assert!(text.contains("works outside Spectate"));
        assert!(text.contains("followed list does not load"));
        assert!(text.contains("pairing code"));
    }

    #[test]
    fn a_prefixed_or_overlong_value_is_a_token() {
        assert!(looks_like_auth_token("oauth:abc123"));
        assert!(looks_like_auth_token("  OAuth:abc123  "));
        assert!(looks_like_auth_token(&"a".repeat(41)));
        assert!(!looks_like_auth_token("abcdefghijklmnopqrstuvwxyz1234"));
        assert!(!looks_like_auth_token(""));
    }

    #[test]
    fn every_line_stays_short_and_plain() {
        for line in [FIELD_HEADLINE, FIELD_FOOTNOTE, ACCOUNT_HEADLINE]
            .into_iter()
            .chain(FIELD_LINES)
        {
            assert!(!line.contains('\u{2014}'), "no em dash: {line}");
            assert!(!line.contains('!'), "no exclamation mark: {line}");
        }
        assert!(!CONFIRM_BODY.contains('\u{2014}'), "no em dash");
        assert!(!CONFIRM_BODY.contains('!'), "no exclamation mark");
        // The field lines sit in a narrow box; each must stay one short line.
        for line in [FIELD_HEADLINE, FIELD_FOOTNOTE, ACCOUNT_HEADLINE]
            .into_iter()
            .chain(FIELD_LINES)
        {
            assert!(line.chars().count() <= 140, "too long: {line}");
        }
        assert!(
            CONFIRM_BODY.chars().count() <= 380,
            "too long: {CONFIRM_BODY}"
        );
    }
}
