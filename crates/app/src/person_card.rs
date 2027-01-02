//! The person card's data and placement, kept apart from the GPUI paint so the
//! rules can be tested without a window.
//!
//! The card is built from the row that opened it, not from a fresh profile
//! lookup: the badges and the name are what the viewer just saw, and a card
//! that waited on the network would open empty on a slow connection.

use spectate_chat::{Badge, ChatMessage};

pub(super) const CARD_WIDTH: f32 = 250.0;
pub(super) const CARD_HEIGHT: f32 = 236.0;

/// The card sits a little right and below the click, so the name that opened it
/// stays readable.
const CARD_GAP_X: f32 = 12.0;
const CARD_GAP_Y: f32 = 8.0;
/// The smallest margin between the card and the window or column edge.
const EDGE: f32 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PersonCard {
    pub message_id: String,
    pub login: String,
    pub name: String,
    /// Badge sets and versions in row order, deduplicated case-insensitively, with
    /// empty names dropped.
    pub badges: Vec<Badge>,
    pub broadcaster: bool,
    pub moderator: bool,
    /// The row is a mention of the signed-in viewer, so opening the card must
    /// not touch the mention state.
    pub mention: bool,
    /// Window-space anchor point where the click landed.
    pub x: f32,
    pub y: f32,
    /// Logical scroll-top item index of the chat list when the card opened.
    pub scroll_ix: usize,
}

pub(super) fn from_message(
    message: &ChatMessage,
    message_id: &str,
    mention: bool,
    x: f32,
    y: f32,
    scroll_ix: usize,
) -> PersonCard {
    let login = message.author.login.trim().to_ascii_lowercase();
    let name = if message.author.name.trim().is_empty() {
        login.clone()
    } else {
        message.author.name.clone()
    };

    let mut badges: Vec<Badge> = Vec::new();
    for badge in &message.author.badges {
        let badge_name = badge.name.trim();
        if badge_name.is_empty() {
            continue;
        }
        if badges
            .iter()
            .any(|seen| seen.name.eq_ignore_ascii_case(badge_name))
        {
            continue;
        }
        badges.push(Badge {
            name: badge_name.to_string(),
            version: badge.version.clone(),
        });
    }

    let broadcaster = badges
        .iter()
        .any(|badge| badge.name.eq_ignore_ascii_case("broadcaster"));
    // The room owner's lines carry the same authority as a mod's, so the card
    // says moderator for both.
    let moderator = broadcaster
        || badges
            .iter()
            .any(|badge| badge.name.eq_ignore_ascii_case("moderator"));

    PersonCard {
        message_id: message_id.to_string(),
        login,
        name,
        badges,
        broadcaster,
        moderator,
        mention,
        x,
        y,
        scroll_ix,
    }
}

/// Clamp the card's left/top so the whole card stays inside the chat column,
/// which runs from `chat_left` to `chat_right` in window space, and inside the
/// window. A column narrower than the card pins the card to its left edge
/// instead of pushing it off screen.
pub(super) fn position(
    x: f32,
    y: f32,
    window_width: f32,
    window_height: f32,
    chat_left: f32,
    chat_right: f32,
) -> (f32, f32) {
    let right = chat_right.min(window_width - EDGE);
    let min_left = chat_left + EDGE;
    let max_left = (right - CARD_WIDTH - EDGE).max(min_left);
    let left = (x + CARD_GAP_X).clamp(min_left, max_left);

    let min_top = EDGE;
    let max_top = (window_height - CARD_HEIGHT - EDGE).max(min_top);
    let top = (y + CARD_GAP_Y).clamp(min_top, max_top);

    (left, top)
}

/// Move a selected action index by one, wrapping at both ends.
pub(super) fn step(selected: usize, back: bool, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let selected = selected % len;
    if back {
        (selected + len - 1) % len
    } else {
        (selected + 1) % len
    }
}

/// Whether the card's row lies outside the list viewport. All four values are
/// window-space pixels: the row's top and bottom, then the viewport's top and
/// bottom. A row that only touches an edge counts as gone, so a card never
/// floats over a row the viewer can no longer see. A row that was trimmed has
/// no bounds, which the caller treats as gone.
pub(super) fn row_scrolled_away(
    row_top: f32,
    row_bottom: f32,
    view_top: f32,
    view_bottom: f32,
) -> bool {
    row_bottom <= view_top || row_top >= view_bottom
}

#[cfg(test)]
mod tests {
    use super::{CARD_HEIGHT, CARD_WIDTH, from_message, position, row_scrolled_away, step};
    use spectate_chat::{Author, Badge, ChatMessage};

    fn message(login: &str, name: &str, badges: &[&str]) -> ChatMessage {
        ChatMessage {
            id: format!("{login}:row"),
            author: Author {
                name: name.to_string(),
                login: login.to_string(),
                color: None,
                badges: badges
                    .iter()
                    .map(|badge| Badge {
                        name: badge.to_string(),
                        version: "1".to_string(),
                    })
                    .collect(),
            },
            text: "hello chat".to_string(),
            emotes: Vec::new(),
            sent_at: None,
            reply: None,
        }
    }

    #[test]
    fn badges_keep_row_order_and_drop_duplicates() {
        let row = message(
            "viewer",
            "Viewer",
            &["subscriber", "Moderator", "subscriber", ""],
        );
        let card = from_message(&row, "row-1", false, 10.0, 20.0, 3);

        assert_eq!(card.badges, row.author.badges[..2]);
        assert_eq!(card.message_id, "row-1");
        assert_eq!(card.scroll_ix, 3);
    }

    #[test]
    fn a_broadcaster_also_counts_as_a_moderator() {
        let row = message("owner", "Owner", &["broadcaster"]);
        let card = from_message(&row, "row-1", false, 0.0, 0.0, 0);

        assert!(card.broadcaster);
        assert!(card.moderator);
    }

    #[test]
    fn a_moderator_badge_does_not_make_a_broadcaster() {
        let row = message("mod", "Mod", &["moderator"]);
        let card = from_message(&row, "row-1", false, 0.0, 0.0, 0);

        assert!(!card.broadcaster);
        assert!(card.moderator);
    }

    #[test]
    fn an_empty_display_name_falls_back_to_the_login() {
        let row = message("  SomeViewer  ", "   ", &[]);
        let card = from_message(&row, "row-1", false, 0.0, 0.0, 0);

        assert_eq!(card.login, "someviewer");
        assert_eq!(card.name, "someviewer");
    }

    #[test]
    fn the_mention_flag_survives_the_card() {
        let row = message("other", "Other", &[]);
        let card = from_message(&row, "row-1", true, 0.0, 0.0, 0);

        assert!(card.mention);
    }

    #[test]
    fn the_card_opens_beside_the_click() {
        let (left, top) = position(900.0, 100.0, 1200.0, 900.0, 800.0, 1200.0);

        assert_eq!(left, 912.0);
        assert_eq!(top, 108.0);
    }

    #[test]
    fn the_card_stays_inside_the_column_at_both_edges() {
        let (left, _) = position(0.0, 100.0, 1200.0, 900.0, 800.0, 1200.0);
        assert_eq!(left, 804.0);

        let (left, _) = position(1190.0, 100.0, 1200.0, 900.0, 800.0, 1200.0);
        assert_eq!(left, 1200.0 - CARD_WIDTH - 8.0);
    }

    #[test]
    fn the_card_stays_inside_the_window_at_both_edges() {
        let (_, top) = position(900.0, 0.0, 1200.0, 900.0, 800.0, 1200.0);
        assert_eq!(top, 8.0);

        let (_, top) = position(900.0, 890.0, 1200.0, 900.0, 800.0, 1200.0);
        assert_eq!(top, 900.0 - CARD_HEIGHT - 4.0);
    }

    #[test]
    fn a_narrow_column_pins_the_card_to_its_left_edge() {
        let (left, top) = position(50.0, 50.0, 200.0, 120.0, 100.0, 150.0);

        assert_eq!(left, 104.0);
        assert_eq!(top, 4.0);
    }

    #[test]
    fn a_zero_sized_window_does_not_panic() {
        let (left, top) = position(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);

        assert_eq!(left, 4.0);
        assert_eq!(top, 4.0);
    }

    #[test]
    fn step_wraps_both_ways() {
        assert_eq!(step(0, false, 4), 1);
        assert_eq!(step(3, false, 4), 0);
        assert_eq!(step(0, true, 4), 3);
        assert_eq!(step(3, true, 4), 2);
    }

    #[test]
    fn step_handles_empty_and_single_action_lists() {
        assert_eq!(step(0, false, 0), 0);
        assert_eq!(step(0, true, 0), 0);
        assert_eq!(step(0, false, 1), 0);
        assert_eq!(step(0, true, 1), 0);
    }

    #[test]
    fn a_row_above_the_viewport_has_scrolled_away() {
        assert!(row_scrolled_away(10.0, 20.0, 30.0, 100.0));
    }

    #[test]
    fn a_row_below_the_viewport_has_scrolled_away() {
        assert!(row_scrolled_away(110.0, 120.0, 30.0, 100.0));
        // Touching the bottom edge counts as gone.
        assert!(row_scrolled_away(100.0, 120.0, 30.0, 100.0));
    }

    #[test]
    fn a_row_inside_the_viewport_stays() {
        assert!(!row_scrolled_away(40.0, 60.0, 30.0, 100.0));
        assert!(!row_scrolled_away(30.0, 40.0, 30.0, 100.0));
    }

    #[test]
    fn a_row_that_touches_the_top_edge_counts_as_gone() {
        assert!(row_scrolled_away(10.0, 30.0, 30.0, 100.0));
    }
}
