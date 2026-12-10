//! A debug-only followed list for the auto-next check.
//!
//! `SPECTATE_FAKE_FOLLOWED` is a comma separated list of `login:live` or
//! `login:offline` entries. When it is set, every follow refresh answers from
//! it instead of Twitch, so a run can reach "wrap up and move to the next live
//! channel" without a real account or a real followed list. A release build
//! does not compile this module.

use spectate_twitch::FollowedChannel;

/// The followed rows the variable names, or None when it is unset.
pub fn list() -> Option<Vec<FollowedChannel>> {
    let raw = std::env::var("SPECTATE_FAKE_FOLLOWED").ok()?;
    let entries: Vec<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .collect();
    if entries.is_empty() {
        return None;
    }

    let rows = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let (login, live) = entry
                .split_once(':')
                .map_or((*entry, false), |(login, state)| {
                    (login, state.trim().eq_ignore_ascii_case("live"))
                });
            let login = login.trim().trim_start_matches('#').to_ascii_lowercase();
            FollowedChannel {
                id: format!("fake-{index}"),
                name: login.clone(),
                login,
                avatar_url: String::new(),
                live,
                title: None,
                game: None,
                viewers: 0,
                thumbnail_url: None,
            }
        })
        .collect();
    Some(rows)
}
