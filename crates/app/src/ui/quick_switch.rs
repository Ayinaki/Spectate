//! The quick switcher: one overlay over the lists the app already holds.
//!
//! Every row comes from memory: the followed channels, the saved channel, the
//! channel's archives when their list is open, and the watch history. Nothing
//! here touches the network. The scan is a substring test over at most a few
//! hundred names, so it runs on the UI thread well inside one frame; a worker
//! thread would cost more than the scan saves.

use std::collections::HashSet;

use spectate_store::VodHistoryEntry;
use spectate_twitch::{ChannelHit, FollowedChannel, Vod};

/// The most rows the overlay paints at once. A query that still matches more
/// is narrowed by typing; the list does not scroll.
pub(super) const MAX_ROWS: usize = 10;

/// The most rows one Twitch search adds. The request asks for this many, and
/// the overlay keeps the live ones first.
pub(super) const REMOTE_ROWS: usize = 8;

/// What Enter does with a row.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    Channel(String),
    Vod(Vod),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub label: String,
    pub context: String,
    /// Live channels rank above every other row for the same match.
    pub live: bool,
    pub target: Target,
}

/// The rows a query matches, best first.
///
/// The match is a plain case-insensitive substring of the row's own text, so
/// the list only hides what the query plainly does not name. Order inside each
/// rank is the source order: the saved channel, the followed channels as the
/// sidebar shows them, the archives newest first, then the history newest
/// first. An id that already has a row is not listed twice.
pub(super) fn rows(
    query: &str,
    followed: &[FollowedChannel],
    saved_channel: &str,
    vods: &[Vod],
    vod_channel: &str,
    history: &[VodHistoryEntry],
) -> Vec<Row> {
    let needle = query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut seen_channels: HashSet<String> = HashSet::new();
    let mut seen_vods: HashSet<String> = HashSet::new();

    let saved = saved_channel
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase();
    let followed_logins: HashSet<String> = followed
        .iter()
        .map(|channel| channel.login.to_ascii_lowercase())
        .collect();
    // A followed channel already carries its live state, so the saved row is
    // only for a channel the sidebar does not also list.
    if !saved.is_empty() && !followed_logins.contains(&saved) && seen_channels.insert(saved.clone())
    {
        rows.push(Row {
            label: saved.clone(),
            context: "Saved channel".to_string(),
            live: false,
            target: Target::Channel(saved),
        });
    }

    for channel in followed {
        let login = channel.login.to_ascii_lowercase();
        if !seen_channels.insert(login.clone()) {
            continue;
        }
        let label = if channel.name.trim().is_empty() {
            login.clone()
        } else {
            channel.name.clone()
        };
        let mut context = if channel.live {
            "Live".to_string()
        } else {
            "Offline".to_string()
        };
        if channel.live
            && let Some(game) = channel
                .game
                .as_deref()
                .filter(|game| !game.trim().is_empty())
        {
            context.push_str(" \u{b7} ");
            context.push_str(game);
        }
        rows.push(Row {
            label,
            context,
            live: channel.live,
            target: Target::Channel(login),
        });
    }

    let vod_context = if vod_channel.trim().is_empty() {
        "VOD".to_string()
    } else {
        format!("VOD \u{b7} {}", vod_channel.trim())
    };
    for vod in vods {
        if !seen_vods.insert(vod.id.clone()) {
            continue;
        }
        rows.push(Row {
            label: vod.title.clone(),
            context: vod_context.clone(),
            live: false,
            target: Target::Vod(vod.clone()),
        });
    }

    for entry in history {
        if !seen_vods.insert(entry.id.clone()) {
            continue;
        }
        rows.push(Row {
            label: entry.title.clone(),
            context: format!("History \u{b7} {}", entry.channel),
            live: false,
            target: Target::Vod(vod_from_history(entry)),
        });
    }

    rows.retain(|row| matches_row(row, &needle));
    // Stable, so live rows rise without disturbing the order inside a rank.
    rows.sort_by_key(|row| !row.live);
    rows.truncate(MAX_ROWS);
    rows
}

/// Rows for a Twitch search answer, used when nothing local matched.
///
/// The name is the display name, with the login standing in when Twitch sends
/// none. A hit the viewer follows says so on its context line instead of
/// appearing as a second row for a channel the sidebar already lists. Live
/// hits rank above offline ones; order inside a rank is Twitch's own.
pub(super) fn remote_rows(hits: &[ChannelHit], followed: &[FollowedChannel]) -> Vec<Row> {
    let followed_logins: HashSet<String> = followed
        .iter()
        .map(|channel| channel.login.to_ascii_lowercase())
        .collect();
    let mut rows = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for hit in hits {
        let login = hit.login.to_ascii_lowercase();
        if login.is_empty() || !seen.insert(login.clone()) {
            continue;
        }
        let mut context = if hit.live { "Live" } else { "Offline" }.to_string();
        if hit.live
            && let Some(game) = hit.game.as_deref().filter(|game| !game.trim().is_empty())
        {
            context.push_str(" \u{b7} ");
            context.push_str(game);
        }
        if followed_logins.contains(&login) {
            context.push_str(" \u{b7} Followed");
        }
        let label = if hit.display_name.trim().is_empty() {
            hit.login.clone()
        } else {
            hit.display_name.clone()
        };
        rows.push(Row {
            label,
            context,
            live: hit.live,
            target: Target::Channel(login),
        });
    }

    // Stable, so live rows rise without disturbing Twitch's order.
    rows.sort_by_key(|row| !row.live);
    rows.truncate(REMOTE_ROWS);
    rows
}

fn matches_row(row: &Row, needle: &str) -> bool {
    needle.is_empty()
        || row.label.to_lowercase().contains(needle)
        || row.context.to_lowercase().contains(needle)
}

fn vod_from_history(entry: &VodHistoryEntry) -> Vod {
    Vod {
        id: entry.id.clone(),
        title: entry.title.clone(),
        length_seconds: entry.length_seconds,
        published_at: entry.published_at.clone(),
        thumbnail_url: entry.thumbnail_url.clone(),
        game: entry.game.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn followed(login: &str, live: bool, game: Option<&str>) -> FollowedChannel {
        FollowedChannel {
            id: format!("id-{login}"),
            login: login.to_string(),
            name: login.to_string(),
            avatar_url: String::new(),
            live,
            title: None,
            game: game.map(str::to_string),
            viewers: 0,
            thumbnail_url: None,
        }
    }

    fn vod(id: &str, title: &str) -> Vod {
        Vod {
            id: id.to_string(),
            title: title.to_string(),
            length_seconds: 3600,
            published_at: String::new(),
            thumbnail_url: String::new(),
            game: None,
        }
    }

    fn history(id: &str, title: &str, channel: &str) -> VodHistoryEntry {
        VodHistoryEntry {
            id: id.to_string(),
            channel: channel.to_string(),
            title: title.to_string(),
            length_seconds: 3600,
            published_at: String::new(),
            thumbnail_url: String::new(),
            game: None,
        }
    }

    #[test]
    fn live_channels_rank_above_offline_ones_for_the_same_match() {
        let channels = vec![
            followed("tarik_offline", false, None),
            followed("tarik_live", true, Some("Just Chatting")),
        ];

        let rows = rows("tarik", &channels, "", &[], "", &[]);

        assert_eq!(rows.len(), 2);
        assert!(rows[0].live);
        assert_eq!(rows[0].label, "tarik_live");
        assert_eq!(rows[0].context, "Live \u{b7} Just Chatting");
        assert!(!rows[1].live);
        assert_eq!(rows[1].context, "Offline");
    }

    #[test]
    fn the_match_is_a_plain_case_insensitive_substring() {
        let channels = vec![followed("Tarik", true, None)];

        assert_eq!(rows("ARIK", &channels, "", &[], "", &[]).len(), 1);
        // Not fuzzy: a subsequence is not a substring.
        assert!(rows("trk", &channels, "", &[], "", &[]).is_empty());
        assert!(rows("z", &channels, "", &[], "", &[]).is_empty());
    }

    #[test]
    fn the_saved_channel_is_not_listed_twice() {
        let channels = vec![followed("tarik", true, None)];

        let rows = rows("", &channels, " Tarik ", &[], "", &[]);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "tarik");
        assert!(rows[0].live);
        assert_eq!(rows[0].context, "Live");
    }

    #[test]
    fn a_saved_channel_outside_the_followed_list_has_its_own_row() {
        let rows = rows("", &[], "shroud", &[], "", &[]);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "shroud");
        assert_eq!(rows[0].context, "Saved channel");
    }

    #[test]
    fn archives_come_before_history_and_do_not_repeat_an_id() {
        let archives = vec![vod("v1", "Late night raid")];
        let history = vec![
            history("v1", "Late night raid", "shroud"),
            history("v2", "Morning show", "pgl"),
        ];

        let rows = rows("", &[], "", &archives, "shroud", &history);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Late night raid");
        assert_eq!(rows[0].context, "VOD \u{b7} shroud");
        assert_eq!(rows[1].label, "Morning show");
        assert_eq!(rows[1].context, "History \u{b7} pgl");
        assert!(matches!(rows[1].target, Target::Vod(ref vod) if vod.id == "v2"));
    }

    #[test]
    fn the_query_also_matches_the_context_line() {
        let channels = vec![followed("someone", true, Some("Escape from Tarkov"))];

        let rows = rows("tarkov", &channels, "", &[], "", &[]);

        assert_eq!(rows.len(), 1);
    }

    fn hit(login: &str, live: bool, game: Option<&str>) -> ChannelHit {
        ChannelHit {
            login: login.to_string(),
            display_name: login.to_string(),
            game: game.map(str::to_string),
            viewers: None,
            live,
            avatar_url: None,
        }
    }

    #[test]
    fn remote_live_rows_rank_above_offline_ones() {
        let hits = vec![
            hit("offline_show", false, None),
            hit("live_show", true, Some("Chess")),
        ];

        let rows = remote_rows(&hits, &[]);

        assert_eq!(rows.len(), 2);
        assert!(rows[0].live);
        assert_eq!(rows[0].context, "Live \u{b7} Chess");
        assert_eq!(rows[1].context, "Offline");
    }

    #[test]
    fn a_remote_row_says_when_the_viewer_already_follows_it() {
        let hits = vec![hit("Tarik", true, None)];
        let followed = vec![followed("tarik", true, None)];

        let rows = remote_rows(&hits, &followed);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].context, "Live \u{b7} Followed");
        assert!(matches!(rows[0].target, Target::Channel(ref login) if login == "tarik"));
    }

    #[test]
    fn a_remote_row_shows_the_display_name_and_keeps_one_row_per_login() {
        let mut duplicated = hit("shroud", false, None);
        duplicated.display_name = "shroud".to_string();
        let mut first = hit("shroud", false, None);
        first.display_name = "SHROUD".to_string();
        let hits = vec![first, duplicated];

        let rows = remote_rows(&hits, &[]);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "SHROUD");
    }

    #[test]
    fn a_remote_answer_keeps_at_most_the_cap_live_first() {
        let hits: Vec<ChannelHit> = (0..REMOTE_ROWS + 4)
            .map(|index| hit(&format!("remote{index:02}"), index < 3, None))
            .collect();

        let rows = remote_rows(&hits, &[]);

        assert_eq!(rows.len(), REMOTE_ROWS);
        assert!(rows.iter().take(3).all(|row| row.live));
        assert!(rows.iter().skip(3).all(|row| !row.live));
    }

    #[test]
    fn an_empty_query_lists_at_most_the_cap_live_first() {
        let channels: Vec<FollowedChannel> = (0..MAX_ROWS + 8)
            .map(|index| followed(&format!("chan{index:02}"), index < 6, None))
            .collect();

        let rows = rows("", &channels, "", &[], "", &[]);

        assert_eq!(rows.len(), MAX_ROWS);
        assert!(rows.iter().take(6).all(|row| row.live));
        assert!(rows.iter().skip(6).all(|row| !row.live));
    }
}
