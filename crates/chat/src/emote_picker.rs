//! The composer's emote picker: the `:fragment` a viewer is naming, and the
//! emotes that fragment offers. Both parts are pure, so the picking row holds
//! no state of its own.

use std::collections::HashSet;

use crate::{Emote, EmoteSet};

/// The longest query the picker filters on. A longer one is not an emote name.
const MAX_QUERY_CHARS: usize = 32;

/// Most results the picker shows. The row scrolls, so the cap keeps the filter
/// cheap on a channel set of hundreds.
pub const MAX_EMOTE_RESULTS: usize = 40;

/// A typed emote name: where its `:` sits in the draft, and the text after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmoteFragment<'a> {
    /// Character index of the `:` in the draft.
    pub start: usize,
    /// The text typed after the `:`, up to the caret.
    pub query: &'a str,
}

/// The `:fragment` being typed at `caret`, or None for a plain message. A
/// fragment starts at a `:` that opens the draft or follows whitespace, holds
/// no whitespace, and ends at the caret. The caret clamps to the text.
pub fn emote_fragment(text: &str, caret: usize) -> Option<EmoteFragment<'_>> {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());

    let mut after_colon = caret;
    while after_colon > 0 {
        let ch = chars[after_colon - 1];
        if ch == ':' {
            break;
        }
        if ch.is_whitespace() {
            return None;
        }
        after_colon -= 1;
    }
    if after_colon == 0 {
        return None;
    }

    // `after_colon - 1` is the `:`. It has to open the draft or follow a
    // space, so a URL and a colon inside a word stay plain text.
    let colon = after_colon - 1;
    if colon > 0 && !chars[colon - 1].is_whitespace() {
        return None;
    }
    if caret - after_colon > MAX_QUERY_CHARS {
        return None;
    }

    let query_start = chars[..after_colon].iter().map(|ch| ch.len_utf8()).sum();
    let query_end = chars[..caret].iter().map(|ch| ch.len_utf8()).sum();
    Some(EmoteFragment {
        start: colon,
        query: &text[query_start..query_end],
    })
}

/// Matching emotes for `query`, name-prefix matches first, then other
/// name-substring matches, each group in case-insensitive name order. Sets are
/// searched in order, so the channel set wins a name the global set repeats.
/// An empty query offers names in order. Matching ignores ASCII case.
pub fn emote_ranked<'a>(sets: &[&'a EmoteSet], query: &str) -> Vec<&'a Emote> {
    let mut seen = HashSet::new();
    let mut prefix = Vec::new();
    let mut inside = Vec::new();

    for emote in sets.iter().flat_map(|set| set.iter()) {
        if !seen.insert(emote.name.as_str()) {
            continue;
        }
        if query.is_empty() || starts_with_name(&emote.name, query) {
            prefix.push(emote);
        } else if contains_name(&emote.name, query) {
            inside.push(emote);
        }
    }

    prefix.sort_by(|left, right| name_order(left, right));
    inside.sort_by(|left, right| name_order(left, right));
    prefix
        .into_iter()
        .chain(inside)
        .take(MAX_EMOTE_RESULTS)
        .collect()
}

/// `name` starts with `query`, ignoring ASCII case. The query is a typed word,
/// so a non-ASCII byte in it still matches itself.
fn starts_with_name(name: &str, query: &str) -> bool {
    name.as_bytes()
        .get(..query.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(query.as_bytes()))
}

/// `name` holds `query` anywhere, ignoring ASCII case.
fn contains_name(name: &str, query: &str) -> bool {
    let query = query.as_bytes();
    if query.is_empty() {
        return true;
    }
    name.as_bytes()
        .windows(query.len())
        .any(|window| window.eq_ignore_ascii_case(query))
}

/// The picker's order inside one group. Folding one character at a time keeps
/// the sort allocation free, and a set is filtered on every key.
fn name_order(left: &Emote, right: &Emote) -> std::cmp::Ordering {
    fn key(name: &str) -> impl Iterator<Item = char> + '_ {
        name.chars().flat_map(char::to_lowercase)
    }
    key(&left.name).cmp(key(&right.name))
}

#[cfg(test)]
mod tests {
    use super::{MAX_EMOTE_RESULTS, emote_fragment, emote_ranked};
    use crate::{Composer, Emote, EmoteSet};

    fn set(emotes: &[(&str, &str)]) -> EmoteSet {
        let mut set = EmoteSet::default();
        for (id, name) in emotes {
            let mut emote = Emote::twitch(id, name);
            emote.url = format!("https://cdn.example/{id}.webp");
            set.insert(emote);
        }
        set
    }

    #[test]
    fn a_fragment_runs_from_its_colon_to_the_caret() {
        let found = emote_fragment("hi :kap", 7).expect("a fragment");
        assert_eq!(found.start, 3);
        assert_eq!(found.query, "kap");
    }

    #[test]
    fn a_caret_inside_the_fragment_shortens_the_query() {
        let found = emote_fragment("hi :kap", 6).expect("a fragment");
        assert_eq!((found.start, found.query), (3, "ka"));

        let found = emote_fragment("hi :kap", 5).expect("a fragment");
        assert_eq!((found.start, found.query), (3, "k"));
    }

    #[test]
    fn a_lone_colon_opens_the_whole_set() {
        let found = emote_fragment(":", 1).expect("a fragment");
        assert_eq!(found.start, 0);
        assert_eq!(found.query, "");
    }

    #[test]
    fn a_colon_after_a_space_starts_a_fragment() {
        let found = emote_fragment("hi :", 4).expect("a fragment");
        assert_eq!(found.start, 3);
        assert_eq!(found.query, "");
    }

    #[test]
    fn plain_words_have_no_fragment() {
        assert!(emote_fragment("hi there", 8).is_none());
        assert!(emote_fragment("hi there", 3).is_none());
        assert!(emote_fragment("", 0).is_none());
    }

    #[test]
    fn a_colon_inside_a_word_is_not_a_fragment() {
        assert!(emote_fragment("http://x", 8).is_none());
        assert!(emote_fragment("a:b", 3).is_none());
        assert!(emote_fragment("::", 2).is_none());
    }

    #[test]
    fn a_space_ends_the_fragment() {
        assert!(emote_fragment("hi :ka p", 8).is_none());
    }

    #[test]
    fn a_query_past_the_limit_is_not_a_fragment() {
        let long = format!("hi :{}", "a".repeat(33));
        assert!(emote_fragment(&long, long.len()).is_none());

        let longest = format!("hi :{}", "a".repeat(32));
        let found = emote_fragment(&longest, longest.len()).expect("a fragment");
        assert_eq!(found.query.chars().count(), 32);
    }

    #[test]
    fn a_caret_past_the_text_clamps_to_its_end() {
        let found = emote_fragment("hi :kap", 999).expect("a fragment");
        assert_eq!((found.start, found.query), (3, "kap"));
    }

    #[test]
    fn prefix_matches_come_before_substring_matches() {
        let channel = set(&[("1", "PogKappa"), ("2", "Kappa"), ("3", "Keepo")]);
        let found = emote_ranked(&[&channel], "kap");
        let names: Vec<&str> = found.iter().map(|emote| emote.name.as_str()).collect();
        assert_eq!(names, vec!["Kappa", "PogKappa"]);
    }

    #[test]
    fn the_channel_name_wins_over_the_global_one() {
        let channel = set(&[("a", "Wave")]);
        let global = set(&[("b", "Wave"), ("c", "Waves")]);
        let found = emote_ranked(&[&channel, &global], "wav");
        let names: Vec<&str> = found.iter().map(|emote| emote.name.as_str()).collect();
        assert_eq!(names, vec!["Wave", "Waves"]);
        assert_eq!(found[0].id, "a");
    }

    #[test]
    fn matches_ignore_ascii_case() {
        let channel = set(&[("1", "Kappa")]);
        assert_eq!(emote_ranked(&[&channel], "KAP").len(), 1);
        assert_eq!(emote_ranked(&[&channel], "A").len(), 1);
    }

    #[test]
    fn an_empty_query_offers_names_in_order() {
        let channel = set(&[("1", "Zebra"), ("2", "apple"), ("3", "Mango")]);
        let found = emote_ranked(&[&channel], "");
        let names: Vec<&str> = found.iter().map(|emote| emote.name.as_str()).collect();
        assert_eq!(names, vec!["apple", "Mango", "Zebra"]);
    }

    #[test]
    fn a_query_with_no_name_offers_nothing() {
        let channel = set(&[("1", "Kappa")]);
        assert!(emote_ranked(&[&channel], "zzz").is_empty());
    }

    #[test]
    fn the_first_result_replaces_the_typed_fragment() {
        // What Enter does: take the first result for the fragment and put its
        // name where the fragment was.
        let channel = set(&[("1", "PogKappa"), ("2", "Kappa")]);
        let draft = "hi :kap";
        let caret = draft.chars().count();
        let fragment = emote_fragment(draft, caret).expect("a fragment");
        let first = emote_ranked(&[&channel], fragment.query)
            .into_iter()
            .next()
            .cloned()
            .expect("a result");
        assert_eq!(first.name, "Kappa");

        let mut composer = Composer::default();
        composer.input(draft);
        assert!(composer.insert_emote(fragment.start, caret - fragment.start, &first.name));
        assert_eq!(composer.text(), "hi Kappa ");
    }

    #[test]
    fn a_pick_keeps_the_text_after_it() {
        // The app's caret sits at the end. A caret with text on both sides
        // still splices, which the composer's own tests cover; this pins the
        // fragment offsets a pick uses.
        let mut composer = Composer::default();
        composer.input("hi :kap friend");
        let fragment = emote_fragment("hi :kap friend", 7).expect("a fragment");
        assert_eq!(fragment.start, 3);
        assert!(composer.insert_emote(fragment.start, 4, "Kappa"));
        assert_eq!(composer.text(), "hi Kappa friend");
    }

    #[test]
    fn results_stop_at_the_cap() {
        let mut channel = EmoteSet::default();
        for index in 0..MAX_EMOTE_RESULTS + 10 {
            let name = format!("Emote{index:03}");
            channel.insert(Emote::twitch(&index.to_string(), &name));
        }
        assert_eq!(emote_ranked(&[&channel], "Emote").len(), MAX_EMOTE_RESULTS);
    }
}
