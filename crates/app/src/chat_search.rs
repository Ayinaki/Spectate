//! Find a word in the chat the app already holds, without touching the room.
//!
//! The search only reads the retained rows. A row that has been trimmed from
//! the buffer is gone to the search as well, so a query can never scan more
//! than the caller passes in. Nothing here changes a filter, a mention mark,
//! or the unread count.

/// One row as the search sees it: the login and the message text.
#[derive(Clone, Copy)]
pub(super) struct SearchRow<'a> {
    pub login: &'a str,
    pub text: &'a str,
}

/// The query is capped so a paste cannot make the field unbounded.
pub(super) const MAX_QUERY_CHARS: usize = 64;

/// Case-insensitive substring match on the login or the message text. Leading
/// and trailing spaces do not hide a hit, but spaces inside the query count.
pub(super) fn matches(login: &str, text: &str, query: &str) -> bool {
    let needle = query.trim();
    if needle.is_empty() {
        return false;
    }
    let needle = needle.to_lowercase();
    login.to_lowercase().contains(&needle) || text.to_lowercase().contains(&needle)
}

/// Row indices that match, in the order they were given. An empty or
/// whitespace-only query matches nothing. The caller passes the bounded chat
/// buffer, so this never scans more than it was given.
pub(super) fn find(rows: &[SearchRow<'_>], query: &str) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| matches(row.login, row.text, query))
        .map(|(index, _)| index)
        .collect()
}

/// The line under the field. An empty query leaves it empty, so the field
/// opens without a message about a search nobody started.
pub(super) fn status(count: usize, scanned: usize, query: &str) -> String {
    if query.trim().is_empty() {
        return String::new();
    }
    match count {
        0 => format!("not in the last {scanned} messages"),
        1 => "1 match".to_string(),
        count => format!("{count} matches"),
    }
}

/// Drop control characters from a paste or a key, keep every space, and stop
/// at the cap. The result is what the field stores.
pub(super) fn sanitize_query(input: &str) -> String {
    input
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_QUERY_CHARS)
        .collect()
}

/// One line of a matching row, cut to `width` characters with three dots when
/// the text did not fit. The dots are plain ASCII, so the width stays exact.
pub(super) fn excerpt(text: &str, width: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() || width == 0 {
        return String::new();
    }
    if trimmed.chars().count() <= width {
        return trimmed.to_string();
    }
    if width <= 3 {
        return ".".repeat(width);
    }
    let kept: String = trimmed.chars().take(width - 3).collect();
    format!("{kept}...")
}

#[cfg(test)]
mod tests {
    use super::{MAX_QUERY_CHARS, SearchRow, excerpt, find, matches, sanitize_query, status};

    fn rows() -> [SearchRow<'static>; 4] {
        [
            SearchRow {
                login: "alice",
                text: "hello chat",
            },
            SearchRow {
                login: "bob",
                text: "catJAM looks good",
            },
            SearchRow {
                login: "carol",
                text: "@fixture hello you",
            },
            SearchRow {
                login: "dave",
                text: "docs at https://example.com",
            },
        ]
    }

    #[test]
    fn a_word_matches_in_the_text() {
        assert!(matches("alice", "hello chat", "chat"));
        assert!(matches("alice", "hello chat", "CHAT"));
        assert!(!matches("alice", "hello chat", "goodbye"));
    }

    #[test]
    fn a_word_matches_in_the_login() {
        assert!(matches("Carol", "hello", "carol"));
        assert!(matches("carol", "hello", "ARO"));
        assert!(!matches("carol", "hello", "bob"));
    }

    #[test]
    fn an_empty_or_space_only_query_matches_nothing() {
        for query in ["", " ", "   ", "\t"] {
            assert!(!matches("alice", "hello chat", query));
        }
        assert!(find(&rows(), " ").is_empty());
        assert!(find(&rows(), "").is_empty());
    }

    #[test]
    fn find_keeps_the_given_order_and_can_repeat_a_text() {
        let found = find(&rows(), "hello");
        assert_eq!(found, vec![0, 2]);

        let repeated = [
            SearchRow {
                login: "one",
                text: "same",
            },
            SearchRow {
                login: "two",
                text: "same",
            },
        ];
        assert_eq!(find(&repeated, "same"), vec![0, 1]);
    }

    #[test]
    fn find_reports_no_hits() {
        assert!(find(&rows(), "nothing here").is_empty());
    }

    #[test]
    fn the_status_counts_or_names_the_buffer() {
        assert_eq!(status(0, 200, ""), "");
        assert_eq!(status(0, 200, "  "), "");
        assert_eq!(status(0, 200, "missing"), "not in the last 200 messages");
        assert_eq!(status(0, 12, "missing"), "not in the last 12 messages");
        assert_eq!(status(1, 200, "alice"), "1 match");
        assert_eq!(status(2, 200, "hello"), "2 matches");
    }

    #[test]
    fn the_query_is_capped_and_loses_control_characters() {
        let long = "a".repeat(MAX_QUERY_CHARS + 20);
        assert_eq!(sanitize_query(&long).chars().count(), MAX_QUERY_CHARS);

        assert_eq!(sanitize_query("hello\tworld\n"), "helloworld");
        assert_eq!(sanitize_query("two  spaces "), "two  spaces ");
        assert_eq!(sanitize_query("a\u{0}b\u{7}c"), "abc");
        assert_eq!(sanitize_query(""), "");
    }

    #[test]
    fn a_short_excerpt_keeps_its_whitespace_trimmed() {
        assert_eq!(excerpt("  hello  ", 20), "hello");
        assert_eq!(excerpt("hello", 5), "hello");
        assert_eq!(excerpt("   ", 20), "");
        assert_eq!(excerpt("", 20), "");
    }

    #[test]
    fn a_long_excerpt_fits_the_width_with_three_dots() {
        assert_eq!(excerpt("hello chat how are you", 10), "hello c...");
        assert_eq!(excerpt("hello", 4), "h...");
        assert_eq!(excerpt("hello", 3), "...");
        assert_eq!(excerpt("hello", 2), "..");
        assert_eq!(excerpt("hello", 0), "");
    }

    #[test]
    fn a_unicode_excerpt_counts_characters_not_bytes() {
        assert_eq!(excerpt("ééééé", 4), "é...");
    }
}
