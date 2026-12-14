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

/// Most emotes the grid draws. Beyond this the picker's cost stops being
/// bounded, so a very large channel set is cut at the cap.
pub const PICKER_GRID_MAX: usize = 512;

/// One picker cell's width. The image is 28 px with 5 px of padding each side,
/// so a cell is a whole number of cells across the composer's width.
pub const PICKER_CELL: f32 = 38.0;

/// The heading of the recent group. The app paints it like any other section
/// heading and does not translate it.
pub const PICKER_RECENT_LABEL: &str = "Recent";

/// One labelled group of picker results. The app draws each section as its own
/// wrapping grid, in the order it receives them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmoteSection<'a> {
    pub label: &'static str,
    pub emotes: Vec<&'a Emote>,
}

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

/// The picker's groups in draw order: recent first, then each set in the order
/// the caller gives, which is the channel set, the viewer's own channel emotes,
/// then the sub emotes. A name appears once, in the first group that holds it.
/// Matching and sorting inside a group follow `emote_ranked`: prefix matches
/// before substring matches, each in case-insensitive name order. `budget` caps
/// the whole list: the picker passes `PICKER_GRID_MAX`, and the image warm list
/// passes a size that keeps every emote, because it has a cap of its own. The
/// budget is shared across the groups, so a large channel set cannot use all
/// the cells and hide the Twitch and sub sets.
pub fn emote_sections<'a>(
    query: &str,
    recent: &[String],
    groups: &[(&'static str, &'a EmoteSet)],
    budget: usize,
) -> Vec<EmoteSection<'a>> {
    // A recent name resolves through the same sets the grid lists, so it can
    // never offer an emote this channel does not have. A name that is not in
    // any group is dropped.
    let recent_emotes: Vec<&'a Emote> = recent
        .iter()
        .filter_map(|name| groups.iter().find_map(|(_, set)| set.get(name)))
        .collect();

    // Count the matching names in draw order before picking any, so the grid
    // budget can be shared. The provisional seen set predicts the first-wins
    // dedupe; the final pass dedupes against the emotes it actually keeps.
    let mut counted: HashSet<&'a str> = HashSet::new();
    let mut wanted = Vec::with_capacity(groups.len() + 1);
    wanted.push(count_matches(
        query,
        recent_emotes.iter().copied(),
        &mut counted,
    ));
    for (_, set) in groups {
        wanted.push(count_matches(query, set.iter(), &mut counted));
    }
    let caps = allocate_budget(&wanted, budget);

    let mut seen: HashSet<&'a str> = HashSet::new();
    let mut sections = Vec::new();
    if let Some(section) = make_section(
        PICKER_RECENT_LABEL,
        query,
        recent_emotes.into_iter(),
        &mut seen,
        caps[0],
    ) {
        sections.push(section);
    }

    for ((label, set), cap) in groups.iter().zip(caps.iter().skip(1)) {
        if *cap == 0 {
            continue;
        }
        if let Some(section) = make_section(label, query, set.iter(), &mut seen, *cap) {
            sections.push(section);
        }
    }

    sections
}

/// Count the matching names in one group, marking each as seen so the next
/// group does not count a duplicate.
fn count_matches<'a>(
    query: &str,
    emotes: impl Iterator<Item = &'a Emote>,
    seen: &mut HashSet<&'a str>,
) -> usize {
    let mut count = 0;
    for emote in emotes {
        if seen.contains(emote.name.as_str()) {
            continue;
        }
        if query.is_empty()
            || starts_with_name(&emote.name, query)
            || contains_name(&emote.name, query)
        {
            seen.insert(emote.name.as_str());
            count += 1;
        }
    }
    count
}

/// Share a grid budget across groups in draw order. Each group with matches
/// gets a fair share, and budget a smaller group does not need goes to the
/// groups that can still use it. A zero budget stays zero.
fn allocate_budget(wanted: &[usize], budget: usize) -> Vec<usize> {
    let mut caps = vec![0usize; wanted.len()];
    let mut remaining = budget;
    loop {
        let open: Vec<usize> = (0..wanted.len())
            .filter(|&index| caps[index] < wanted[index])
            .collect();
        if remaining == 0 || open.is_empty() {
            break;
        }
        let share = (remaining / open.len()).max(1);
        for index in open {
            if remaining == 0 {
                break;
            }
            let take = share.min(wanted[index] - caps[index]).min(remaining);
            caps[index] += take;
            remaining -= take;
        }
    }
    caps
}

/// Filter, rank, and dedupe one group, stopping at `budget` emotes. Returns
/// None when nothing in the group matches or every name is already taken.
fn make_section<'a>(
    label: &'static str,
    query: &str,
    emotes: impl Iterator<Item = &'a Emote>,
    seen: &mut HashSet<&'a str>,
    budget: usize,
) -> Option<EmoteSection<'a>> {
    if budget == 0 {
        return None;
    }

    let mut prefix = Vec::new();
    let mut inside = Vec::new();
    for emote in emotes {
        if seen.contains(emote.name.as_str()) {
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

    let mut picked = Vec::new();
    for emote in prefix.into_iter().chain(inside) {
        if picked.len() == budget {
            break;
        }
        if seen.insert(emote.name.as_str()) {
            picked.push(emote);
        }
    }

    (!picked.is_empty()).then_some(EmoteSection {
        label,
        emotes: picked,
    })
}

/// Cells in one row of the grid. A width too small for one cell keeps one
/// column so the grid never divides by zero.
pub fn grid_columns(width: f32) -> usize {
    ((width / PICKER_CELL).floor() as usize).max(1)
}

/// Whether a cell whose top edge sits at `cell_top` in the scroll content is
/// inside the visible panel, with `overdraw` pixels above and below it.
pub fn grid_cell_visible(cell_top: f32, view_top: f32, view_height: f32, overdraw: f32) -> bool {
    cell_top + PICKER_CELL > view_top - overdraw && cell_top < view_top + view_height + overdraw
}

/// One arrow key press in the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridKey {
    Left,
    Right,
    Up,
    Down,
}

/// The cell an arrow key moves to. The selection stays inside `0..count`.
/// Left and Right step to the neighbouring cell and wrap at a row edge, but a
/// press at the very first or last cell stays put. Up and Down move one row
/// and stay put when there is no row left to move to. `columns` is clamped to
/// one so the row arithmetic cannot divide by zero.
pub fn grid_move(index: usize, key: GridKey, count: usize, columns: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let index = index.min(count - 1);

    match key {
        GridKey::Left => index.saturating_sub(1),
        GridKey::Right => (index + 1).min(count - 1),
        GridKey::Up => {
            if index >= columns {
                index - columns
            } else {
                index
            }
        }
        GridKey::Down => {
            let next = index + columns;
            if next < count { next } else { index }
        }
    }
}

/// The first visible row that keeps `selected` inside a window of `rows`. It
/// moves the window by the least it can, and never past the selected row, so a
/// list shorter than one page stays at its first row.
pub fn grid_first_row(selected: usize, first_row: usize, rows: usize, columns: usize) -> usize {
    let columns = columns.max(1);
    let rows = rows.max(1);
    let selected_row = selected / columns;

    let first = if selected_row < first_row {
        selected_row
    } else if selected_row >= first_row.saturating_add(rows) {
        selected_row + 1 - rows
    } else {
        first_row
    };

    first.min(selected_row)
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
    use super::{
        GridKey, MAX_EMOTE_RESULTS, PICKER_GRID_MAX, PICKER_RECENT_LABEL, emote_fragment,
        emote_ranked, emote_sections, grid_columns, grid_first_row, grid_move,
    };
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
    fn a_pick_uses_the_selected_cell_not_the_first() {
        // The grid's Enter takes the cell the arrow keys are on. This pins the
        // splice it makes when that cell is not the first one.
        let channel = set(&[("1", "Kappa"), ("2", "Keepo")]);
        let sections =
            super::emote_sections("", &[], &[("Channel", &channel)], super::PICKER_GRID_MAX);
        let second = sections[0].emotes[1].clone();
        assert_eq!(second.name, "Keepo");

        let draft = "hi :k";
        let caret = draft.chars().count();
        let fragment = emote_fragment(draft, caret).expect("a fragment");
        let mut composer = Composer::default();
        composer.input(draft);
        assert!(composer.insert_emote(fragment.start, caret - fragment.start, &second.name));
        assert_eq!(composer.text(), "hi Keepo ");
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

    fn labels(sections: &[super::EmoteSection<'_>]) -> Vec<&'static str> {
        sections.iter().map(|section| section.label).collect()
    }

    #[test]
    fn sections_keep_the_callers_order_with_recent_first() {
        let channel = set(&[("1", "Kappa"), ("2", "Pog")]);
        let own = set(&[("3", "MyOwn")]);
        let subs = set(&[("4", "SubWave"), ("5", "SubKeep")]);
        let empty = EmoteSet::default();
        let groups = [
            ("Channel", &channel),
            ("Your channel", &own),
            ("Sub emotes", &subs),
            ("Global", &empty),
        ];
        let recent = vec!["SubWave".to_string()];

        let sections = emote_sections("", &recent, &groups, PICKER_GRID_MAX);

        assert_eq!(
            labels(&sections),
            vec![PICKER_RECENT_LABEL, "Channel", "Your channel", "Sub emotes"]
        );
        // The recent name is not repeated in its own section.
        assert_eq!(sections[0].emotes.len(), 1);
        assert_eq!(sections[3].emotes.len(), 1);
        assert_eq!(sections[3].emotes[0].name, "SubKeep");
        // An empty set adds no heading.
        assert!(!labels(&sections).contains(&"Global"));
    }

    #[test]
    fn a_recent_name_shows_once_in_recent() {
        let channel = set(&[("channel-wave", "Wave")]);
        let own = set(&[("own-wave", "Wave"), ("own-other", "Other")]);
        let groups = [("Channel", &channel), ("Your channel", &own)];
        let recent = vec![
            "Wave".to_string(),
            "Missing".to_string(),
            "Wave".to_string(),
        ];

        let sections = emote_sections("", &recent, &groups, PICKER_GRID_MAX);

        // The channel section is now empty and is dropped, so the next heading
        // is the viewer's own set. The unknown recent name adds no cell.
        assert_eq!(labels(&sections), vec![PICKER_RECENT_LABEL, "Your channel"]);
        assert_eq!(sections[0].emotes.len(), 1);
        assert_eq!(sections[0].emotes[0].id, "channel-wave");
        assert_eq!(sections[1].emotes.len(), 1);
        assert_eq!(sections[1].emotes[0].name, "Other");
    }

    #[test]
    fn a_query_filters_and_ranks_inside_every_section() {
        let channel = set(&[("1", "PogKappa"), ("2", "Kappa"), ("3", "Keepo")]);
        let own = set(&[("4", "MyKappa"), ("5", "Other")]);
        let groups = [("Channel", &channel), ("Your channel", &own)];

        let sections = emote_sections("kap", &[], &groups, PICKER_GRID_MAX);

        let channel_names: Vec<&str> = sections[0]
            .emotes
            .iter()
            .map(|emote| emote.name.as_str())
            .collect();
        assert_eq!(channel_names, vec!["Kappa", "PogKappa"]);
        let own_names: Vec<&str> = sections[1]
            .emotes
            .iter()
            .map(|emote| emote.name.as_str())
            .collect();
        assert_eq!(own_names, vec!["MyKappa"]);
    }

    #[test]
    fn the_grid_cap_holds_across_three_sets() {
        let mut channel = EmoteSet::default();
        let mut own = EmoteSet::default();
        let mut subs = EmoteSet::default();
        for index in 0..250 {
            channel.insert(Emote::twitch(
                &format!("c{index}"),
                &format!("Channel{index:03}"),
            ));
            own.insert(Emote::twitch(
                &format!("o{index}"),
                &format!("Own{index:03}"),
            ));
            subs.insert(Emote::twitch(
                &format!("s{index}"),
                &format!("Sub{index:03}"),
            ));
        }
        let groups = [
            ("Channel", &channel),
            ("Your channel", &own),
            ("Sub emotes", &subs),
        ];

        let sections = emote_sections("", &[], &groups, PICKER_GRID_MAX);
        let total: usize = sections.iter().map(|section| section.emotes.len()).sum();

        assert_eq!(total, PICKER_GRID_MAX);
        assert_eq!(
            labels(&sections),
            vec!["Channel", "Your channel", "Sub emotes"]
        );
    }

    #[test]
    fn a_huge_channel_set_leaves_room_for_sub_emotes() {
        let mut channel = EmoteSet::default();
        for index in 0..600 {
            channel.insert(Emote::twitch(
                &format!("c{index}"),
                &format!("Channel{index:03}"),
            ));
        }
        let mut subs = EmoteSet::default();
        for index in 0..20 {
            subs.insert(Emote::twitch(
                &format!("s{index}"),
                &format!("Sub{index:03}"),
            ));
        }
        let groups = [("Channel", &channel), ("Sub emotes", &subs)];

        let sections = emote_sections("", &[], &groups, PICKER_GRID_MAX);
        let total: usize = sections.iter().map(|section| section.emotes.len()).sum();

        assert_eq!(labels(&sections), vec!["Channel", "Sub emotes"]);
        assert_eq!(total, PICKER_GRID_MAX);
        assert_eq!(sections[1].emotes.len(), 20);
        assert_eq!(sections[0].emotes.len(), PICKER_GRID_MAX - 20);
    }

    #[test]
    fn the_visible_window_keeps_the_cells_around_it() {
        assert!(super::grid_cell_visible(0.0, 0.0, 228.0, 38.0));
        assert!(!super::grid_cell_visible(400.0, 0.0, 228.0, 38.0));
        assert!(super::grid_cell_visible(400.0, 200.0, 228.0, 38.0));
        assert!(!super::grid_cell_visible(0.0, 200.0, 228.0, 38.0));
    }

    #[test]
    fn arrow_keys_step_and_wrap_at_a_row_edge() {
        // Six cells in rows of three: 0 1 2 / 3 4 5.
        assert_eq!(grid_move(1, GridKey::Right, 6, 3), 2);
        assert_eq!(grid_move(2, GridKey::Right, 6, 3), 3);
        assert_eq!(grid_move(3, GridKey::Left, 6, 3), 2);
        assert_eq!(grid_move(3, GridKey::Up, 6, 3), 0);
        assert_eq!(grid_move(1, GridKey::Down, 6, 3), 4);
        assert_eq!(grid_move(4, GridKey::Down, 9, 3), 7);
    }

    #[test]
    fn arrow_keys_stay_at_the_ends() {
        assert_eq!(grid_move(0, GridKey::Left, 5, 3), 0);
        assert_eq!(grid_move(4, GridKey::Right, 5, 3), 4);
        assert_eq!(grid_move(1, GridKey::Up, 5, 3), 1);
        assert_eq!(grid_move(3, GridKey::Down, 5, 3), 3);
        // A one-column grid moves one cell per arrow press.
        assert_eq!(grid_move(2, GridKey::Down, 5, 1), 3);
        assert_eq!(grid_move(2, GridKey::Up, 5, 1), 1);
    }

    #[test]
    fn an_empty_grid_has_no_selection() {
        assert_eq!(grid_move(7, GridKey::Down, 0, 4), 0);
        assert_eq!(grid_move(7, GridKey::Left, 0, 4), 0);
    }

    #[test]
    fn the_window_follows_the_selection() {
        // Rows of four, three rows visible.
        assert_eq!(grid_first_row(0, 0, 3, 4), 0);
        assert_eq!(grid_first_row(5, 0, 3, 4), 0);
        assert_eq!(grid_first_row(8, 0, 3, 4), 0);
        assert_eq!(grid_first_row(11, 0, 3, 4), 0);
        assert_eq!(grid_first_row(12, 0, 3, 4), 1);
        assert_eq!(grid_first_row(16, 0, 3, 4), 2);
        // Moving back up brings the window back with it.
        assert_eq!(grid_first_row(4, 2, 3, 4), 1);
        assert_eq!(grid_first_row(0, 2, 3, 4), 0);
    }

    #[test]
    fn a_short_list_never_scrolls() {
        assert_eq!(grid_first_row(0, 0, 3, 4), 0);
        assert_eq!(grid_first_row(3, 0, 3, 4), 0);
    }

    #[test]
    fn grid_columns_fits_the_width() {
        assert_eq!(grid_columns(320.0), 8);
        assert_eq!(grid_columns(38.0), 1);
        assert_eq!(grid_columns(1.0), 1);
        assert_eq!(grid_columns(0.0), 1);
    }

    #[test]
    fn grid_build_costs_at_two_hundred_emotes() {
        let mut channel = EmoteSet::default();
        let mut own = EmoteSet::default();
        let mut subs = EmoteSet::default();
        for index in 0..250 {
            channel.insert(Emote::twitch(
                &format!("c{index}"),
                &format!("Channel{index:03}"),
            ));
            own.insert(Emote::twitch(
                &format!("o{index}"),
                &format!("Own{index:03}"),
            ));
            subs.insert(Emote::twitch(
                &format!("s{index}"),
                &format!("Sub{index:03}"),
            ));
        }
        let groups = [
            ("Channel", &channel),
            ("Your channel", &own),
            ("Sub emotes", &subs),
        ];
        let recent: Vec<String> = (0..8).map(|index| format!("Channel{index:03}")).collect();
        let columns = grid_columns(320.0);
        let rows = 6;

        let start = std::time::Instant::now();
        let mut total = 0;
        for _ in 0..200 {
            let sections = emote_sections("", &recent, &groups, PICKER_GRID_MAX);
            total = sections.iter().map(|section| section.emotes.len()).sum();
            let mut selected = 0;
            for key in [GridKey::Right, GridKey::Down, GridKey::Left, GridKey::Up] {
                selected = grid_move(selected, key, total, columns);
            }
            let _ = grid_first_row(selected, 0, rows, columns);
        }
        let elapsed = start.elapsed();
        let per_run = elapsed / 200;

        eprintln!(
            "picker grid: {total} cells, {columns} columns, {} us per build over 200 runs ({} us total)",
            per_run.as_nanos() as f64 / 1000.0,
            elapsed.as_micros()
        );

        // Correctness only: a time limit would flake on a slow machine.
        assert_eq!(total, PICKER_GRID_MAX);
        assert_eq!(columns, 8);
    }
}
