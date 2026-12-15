//! The sidebar's followed list model: search filter, the collapsible offline
//! section, keyboard steps over channel rows, and the rail tooltip.
//!
//! Pure: the shell passes the followed slice and the current query, and paints
//! the rows it returns. The slice arrives in display order, so this module
//! never re-sorts it.

use spectate_twitch::FollowedChannel;

pub(crate) const SEARCH_HINT: &str = "Search channels";

/// One visible row of the followed list. Channel variants carry the index into
/// the followed slice; the header carries how many offline channels matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Live(usize),
    OfflineHeader { count: usize },
    Offline(usize),
}

/// Plain case-insensitive substring over the display name and the login. An
/// empty or whitespace query matches every channel.
pub(crate) fn matches(channel: &FollowedChannel, query: &str) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    channel.name.to_lowercase().contains(&needle) || channel.login.to_lowercase().contains(&needle)
}

/// The rows the sidebar shows for this query. Live matches keep their source
/// order, then one offline header appears when at least one offline channel
/// matches, then the offline matches when the section is open.
pub(crate) fn rows(followed: &[FollowedChannel], query: &str, offline_open: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut offline = Vec::new();
    for (index, channel) in followed.iter().enumerate() {
        if !matches(channel, query) {
            continue;
        }
        if channel.live {
            rows.push(Row::Live(index));
        } else {
            offline.push(index);
        }
    }
    if !offline.is_empty() {
        rows.push(Row::OfflineHeader {
            count: offline.len(),
        });
        if offline_open {
            rows.extend(offline.into_iter().map(Row::Offline));
        }
    }
    rows
}

/// The followed index of the first channel row, or None when only a header is
/// visible.
pub(crate) fn first_channel(rows: &[Row]) -> Option<usize> {
    rows.iter().find_map(|row| match row {
        Row::Live(index) | Row::Offline(index) => Some(*index),
        Row::OfflineHeader { .. } => None,
    })
}

/// Where the followed list's keyboard cursor sits. Unlike a channel row, the
/// Offline header is a stop of its own so Enter can open or close the fold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FocusRow {
    Channel(usize),
    OfflineHeader,
}

/// The first keyboard stop in display order, header included.
pub(crate) fn first_focus(rows: &[Row]) -> Option<FocusRow> {
    rows.first().map(|row| match row {
        Row::Live(index) | Row::Offline(index) => FocusRow::Channel(*index),
        Row::OfflineHeader { .. } => FocusRow::OfflineHeader,
    })
}

/// Move the keyboard cursor over every visible row, the Offline header
/// included. Both ends clamp, and a hidden cursor starts from the near end.
pub(crate) fn next_focus(
    rows: &[Row],
    current: Option<FocusRow>,
    delta: isize,
) -> Option<FocusRow> {
    let stops: Vec<FocusRow> = rows
        .iter()
        .map(|row| match row {
            Row::Live(index) | Row::Offline(index) => FocusRow::Channel(*index),
            Row::OfflineHeader { .. } => FocusRow::OfflineHeader,
        })
        .collect();
    if stops.is_empty() {
        return None;
    }
    let Some(current) = current else {
        return Some(stops[0]);
    };
    let Some(position) = stops.iter().position(|stop| *stop == current) else {
        return Some(if delta >= 0 {
            stops[0]
        } else {
            stops[stops.len() - 1]
        });
    };
    let next = (position as isize + delta).clamp(0, stops.len() as isize - 1);
    Some(stops[next as usize])
}

/// Whether the offline rows show for this state. A rail has no header to fold
/// them under, and an active search opens them so no match hides behind the
/// fold.
pub(crate) fn fold_open(offline_open: bool, rail: bool, searching: bool) -> bool {
    offline_open || rail || searching
}

/// Move the keyboard cursor over channel rows only. The header row is skipped
/// and both ends clamp, matching the followed list's arrow behaviour.
#[cfg(test)]
pub(crate) fn next_channel(rows: &[Row], current: Option<usize>, delta: isize) -> Option<usize> {
    let channels: Vec<usize> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Live(index) | Row::Offline(index) => Some(*index),
            Row::OfflineHeader { .. } => None,
        })
        .collect();
    if channels.is_empty() {
        return None;
    }
    let Some(current) = current else {
        return Some(channels[0]);
    };
    let Some(position) = channels.iter().position(|index| *index == current) else {
        return Some(if delta >= 0 {
            channels[0]
        } else {
            channels[channels.len() - 1]
        });
    };
    let next = (position as isize + delta).clamp(0, channels.len() as isize - 1);
    Some(channels[next as usize])
}

/// The text a followed row paints for the channel name. The followed list
/// already carries the display name, so a row never waits on a lookup: a
/// missing name falls back to the login and never to a placeholder.
pub(crate) fn row_name(channel: &FollowedChannel) -> &str {
    if channel.name.trim().is_empty() {
        channel.login.trim()
    } else {
        channel.name.trim()
    }
}

/// Tooltip for a collapsed rail avatar: the channel name and, when live, the
/// viewer count. `viewers` is the formatted count text.
pub(crate) fn rail_tooltip(channel: &FollowedChannel, viewers: &str) -> String {
    let name = row_name(channel);
    if channel.live {
        if viewers.is_empty() {
            name.to_string()
        } else {
            format!("{name} \u{b7} {viewers} viewers")
        }
    } else {
        format!("{name} \u{b7} Offline")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(login: &str, name: &str, live: bool, viewers: u64) -> FollowedChannel {
        FollowedChannel {
            id: login.to_string(),
            login: login.to_string(),
            name: name.to_string(),
            avatar_url: String::new(),
            live,
            title: None,
            game: None,
            viewers,
            thumbnail_url: None,
        }
    }

    #[test]
    fn search_matches_name_or_login_ignoring_case() {
        let tarik = channel("tarik", "Tarik", true, 10);
        assert!(matches(&tarik, ""));
        assert!(matches(&tarik, "  "));
        assert!(matches(&tarik, "TAR"));
        assert!(matches(&tarik, "rik"));
        assert!(!matches(&tarik, "xqc"));
    }

    #[test]
    fn live_rows_keep_order_and_offline_rows_sit_under_a_header() {
        let followed = [
            channel("a", "Alpha", true, 20),
            channel("b", "Beta", true, 10),
            channel("c", "Cee", false, 0),
            channel("d", "Dee", false, 0),
        ];
        let open = rows(&followed, "", true);
        assert_eq!(
            open,
            vec![
                Row::Live(0),
                Row::Live(1),
                Row::OfflineHeader { count: 2 },
                Row::Offline(2),
                Row::Offline(3),
            ]
        );
        let closed = rows(&followed, "", false);
        assert_eq!(
            closed,
            vec![Row::Live(0), Row::Live(1), Row::OfflineHeader { count: 2 }]
        );
    }

    #[test]
    fn a_filter_with_no_offline_matches_has_no_header() {
        let followed = [
            channel("a", "Alpha", true, 20),
            channel("c", "Cee", false, 0),
        ];
        assert_eq!(rows(&followed, "alp", true), vec![Row::Live(0)]);
        assert_eq!(
            rows(&followed, "cee", false),
            vec![Row::OfflineHeader { count: 1 }]
        );
        assert_eq!(rows(&followed, "zzz", true), Vec::new());
    }

    #[test]
    fn first_channel_skips_the_header() {
        let closed = [Row::OfflineHeader { count: 1 }];
        assert_eq!(first_channel(&closed), None);
        let open = [Row::OfflineHeader { count: 1 }, Row::Offline(3)];
        assert_eq!(first_channel(&open), Some(3));
    }

    #[test]
    fn keyboard_steps_skip_headers_and_clamp() {
        let list = [
            Row::Live(0),
            Row::Live(1),
            Row::OfflineHeader { count: 1 },
            Row::Offline(2),
        ];
        assert_eq!(next_channel(&list, None, 1), Some(0));
        assert_eq!(next_channel(&list, Some(1), 1), Some(2));
        assert_eq!(next_channel(&list, Some(2), -1), Some(1));
        assert_eq!(next_channel(&list, Some(2), 1), Some(2));
        assert_eq!(next_channel(&list, Some(0), -1), Some(0));
        assert_eq!(next_channel(&[], None, 1), None);
    }

    #[test]
    fn a_hidden_cursor_starts_from_the_near_end() {
        let list = [Row::Live(0), Row::Live(1), Row::Offline(4)];
        assert_eq!(next_channel(&list, Some(3), 1), Some(0));
        assert_eq!(next_channel(&list, Some(3), -1), Some(4));
    }

    #[test]
    fn the_offline_header_is_a_keyboard_stop_between_live_and_offline_rows() {
        let list = [
            Row::Live(0),
            Row::Live(1),
            Row::OfflineHeader { count: 1 },
            Row::Offline(2),
        ];
        assert_eq!(first_focus(&list), Some(FocusRow::Channel(0)));
        assert_eq!(
            next_focus(&list, Some(FocusRow::Channel(1)), 1),
            Some(FocusRow::OfflineHeader)
        );
        assert_eq!(
            next_focus(&list, Some(FocusRow::OfflineHeader), 1),
            Some(FocusRow::Channel(2))
        );
        assert_eq!(
            next_focus(&list, Some(FocusRow::OfflineHeader), -1),
            Some(FocusRow::Channel(1))
        );
        assert_eq!(
            next_focus(&list, Some(FocusRow::Channel(2)), -1),
            Some(FocusRow::OfflineHeader)
        );
        assert_eq!(
            next_focus(&list, Some(FocusRow::Channel(2)), 1),
            Some(FocusRow::Channel(2))
        );
        assert_eq!(
            next_focus(&list, Some(FocusRow::Channel(0)), -1),
            Some(FocusRow::Channel(0))
        );
    }

    #[test]
    fn a_closed_fold_ends_the_keyboard_stops_at_its_header() {
        let list = [Row::Live(0), Row::Live(1), Row::OfflineHeader { count: 2 }];
        assert_eq!(
            next_focus(&list, Some(FocusRow::Channel(1)), 1),
            Some(FocusRow::OfflineHeader)
        );
        assert_eq!(
            next_focus(&list, Some(FocusRow::OfflineHeader), 1),
            Some(FocusRow::OfflineHeader)
        );
    }

    #[test]
    fn a_header_only_list_starts_at_the_header() {
        let closed = [Row::OfflineHeader { count: 1 }];
        assert_eq!(first_focus(&closed), Some(FocusRow::OfflineHeader));
        assert_eq!(next_focus(&closed, None, 1), Some(FocusRow::OfflineHeader));
        let open = [Row::OfflineHeader { count: 1 }, Row::Offline(3)];
        assert_eq!(first_focus(&open), Some(FocusRow::OfflineHeader));
        assert_eq!(next_focus(&[], None, 1), None);
    }

    #[test]
    fn a_hidden_focus_starts_from_the_near_end_of_all_stops() {
        let list = [Row::Live(0), Row::OfflineHeader { count: 1 }];
        assert_eq!(
            next_focus(&list, Some(FocusRow::Channel(5)), 1),
            Some(FocusRow::Channel(0))
        );
        assert_eq!(
            next_focus(&list, Some(FocusRow::Channel(5)), -1),
            Some(FocusRow::OfflineHeader)
        );
    }

    #[test]
    fn a_rail_or_a_search_unfolds_offline_rows() {
        assert!(fold_open(true, false, false));
        assert!(fold_open(false, true, false));
        assert!(fold_open(false, false, true));
        assert!(!fold_open(false, false, false));
    }

    #[test]
    fn a_row_names_the_channel_from_the_followed_list_without_a_lookup() {
        let tarik = channel("tarik", "Tarik", true, 10);
        assert_eq!(row_name(&tarik), "Tarik");
    }

    #[test]
    fn a_missing_name_falls_back_to_the_login_not_a_placeholder() {
        let unnamed = channel("tarik", "", true, 10);
        assert_eq!(row_name(&unnamed), "tarik");
        assert_ne!(row_name(&unnamed), "...");
        assert_ne!(row_name(&unnamed), "\u{2026}");
    }

    #[test]
    fn rail_tooltip_names_the_channel_and_viewers() {
        let live = channel("tarik", "Tarik", true, 1234);
        assert_eq!(rail_tooltip(&live, "1,234"), "Tarik \u{b7} 1,234 viewers");
        assert_eq!(rail_tooltip(&live, ""), "Tarik");
        let offline = channel("tarik", "Tarik", false, 0);
        assert_eq!(rail_tooltip(&offline, "0"), "Tarik \u{b7} Offline");
        let unnamed = channel("login", "", true, 1);
        assert_eq!(rail_tooltip(&unnamed, "1"), "login \u{b7} 1 viewers");
    }
}
