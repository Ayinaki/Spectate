//! The quick switcher: one overlay over the lists the app already holds.
//!
//! Every row comes from memory: the followed channels, the saved channel, the
//! channel's archives when their list is open, and the watch history. Nothing
//! here touches the network. The scan is a substring test over at most a few
//! hundred names, so it runs on the UI thread well inside one frame; a worker
//! thread would cost more than the scan saves.

use std::collections::HashSet;

use spectate_store::VodHistoryEntry;
use spectate_twitch::{FollowedChannel, Vod};

/// The most rows the overlay paints at once. A query that still matches more
/// is narrowed by typing; the list does not scroll.
pub(super) const MAX_ROWS: usize = 10;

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
