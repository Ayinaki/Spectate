//! Debug-only inputs for the mention tint and the live toast.
//!
//! `SPECTATE_FAKE_MENTION` adds one chat row from the named login that
//! mentions the signed-in viewer, and `SPECTATE_FAKE_TOAST` pushes one live
//! card for each comma separated login, all at once. `SPECTATE_FAKE_LOGIN_TOKEN` opens the Session
//! token panel with a fake value, then its confirmation, for the warning check.
//! Each variable is read when its path runs, so an unset variable leaves the
//! normal path untouched. A release build does not compile this module.

/// The login for the one fake mention row, when the override is set.
pub fn mention_login() -> Option<String> {
    login("SPECTATE_FAKE_MENTION")
}

/// The logins for the fake live cards, when the override is set. Several
/// logins arrive together, the way channels going live in one refresh do.
pub fn toast_logins() -> Vec<String> {
    login("SPECTATE_FAKE_TOAST").map_or_else(Vec::new, |raw| {
        raw.split(',')
            .map(|login| login.trim().trim_start_matches('#').to_string())
            .filter(|login| !login.is_empty())
            .collect()
    })
}

/// The login that the debug-only Windows toast hook treats as newly live.
pub fn live_toast_login() -> Option<String> {
    login("SPECTATE_FAKE_LIVE_TOAST")
}

/// The chat filter demo. The app adds a command, a bot, a listed login, a mod,
/// a plain viewer, and an own row, then turns the command and bot filters off
/// and adds them again, so one run shows both sides of the switch.
pub fn chat_filter_demo() -> bool {
    std::env::var("SPECTATE_FAKE_CHAT_FILTERS").is_ok_and(|value| value == "1")
}

/// The person card demo. The app adds a plain, a moderator, a mention, and a
/// broadcaster row, then opens the card and runs each action on a timer, so
/// one run shows the card, the reply, the hidden count, and the settings undo.
pub fn person_card_demo() -> bool {
    std::env::var("SPECTATE_FAKE_PERSON_CARD").is_ok_and(|value| value == "1")
}

/// The card keyboard run: thirty filler rows, a moderator row, a mention row,
/// and a login with no profile, so one capture run can drive the card from the
/// real keyboard and show the initial when the profile lookup fails.
pub fn card_keys_demo() -> bool {
    std::env::var("SPECTATE_FAKE_CARD_KEYS").is_ok_and(|value| value == "1")
}

/// A fake session token for the login warning check. The value is never a real
/// token and is never logged.
pub fn login_token() -> Option<String> {
    std::env::var("SPECTATE_FAKE_LOGIN_TOKEN")
        .ok()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

/// One login from the named variable. A leading `#` is dropped, as the channel
/// field does, and an empty value warns instead of adding a nameless row.
fn login(variable: &str) -> Option<String> {
    let raw = std::env::var(variable).ok()?;
    let raw = raw.trim().trim_start_matches('#');

    if raw.is_empty() {
        tracing::warn!(variable, "the fake input names no login");
        return None;
    }

    Some(raw.to_string())
}
