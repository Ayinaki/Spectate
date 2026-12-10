//! Debug-only inputs for the mention tint and the live toast.
//!
//! `SPECTATE_FAKE_MENTION` adds one chat row from the named login that
//! mentions the signed-in viewer, and `SPECTATE_FAKE_TOAST` pushes one live
//! card for the named login. Each variable is read when the first live chat
//! message arrives, so an unset variable leaves the normal path untouched. A
//! release build does not compile this module.

/// The login for the one fake mention row, when the override is set.
pub fn mention_login() -> Option<String> {
    login("SPECTATE_FAKE_MENTION")
}

/// The login for the one fake live card, when the override is set.
pub fn toast_login() -> Option<String> {
    login("SPECTATE_FAKE_TOAST")
}

/// The login that the debug-only Windows toast hook treats as newly live.
pub fn live_toast_login() -> Option<String> {
    login("SPECTATE_FAKE_LIVE_TOAST")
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
