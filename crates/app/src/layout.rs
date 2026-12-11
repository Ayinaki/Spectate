//! Pure breakpoints for the shell. The app applies user overrides on top of
//! these defaults, but the layout math itself stays testable without GPUI.

pub const TOP_BAR_HEIGHT: f32 = 56.0;
pub const SIDEBAR_WIDTH: f32 = 220.0;
pub const SIDEBAR_COLLAPSED_WIDTH: f32 = 60.0;
/// The default chat column width. The viewer's saved width overrides it.
pub const CHAT_WIDTH: f32 = spectate_store::DEFAULT_CHAT_WIDTH;
pub const CHAT_COMPACT_WIDTH: f32 = 260.0;
pub const CHANNEL_BAR_HEIGHT: f32 = 100.0;
pub const CHANNEL_BAR_COMPACT_HEIGHT: f32 = 88.0;
pub const TAGS_HEIGHT: f32 = 30.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShellLayout {
    /// Default width before the user's sidebar preference is applied.
    pub sidebar_width: f32,
    pub chat_visible: bool,
    pub chat_width: f32,
    pub compact_top_bar: bool,
    pub channel_bar_height: f32,
    pub tags_height: f32,
}

/// Responsive defaults for a signed-in shell. Signed-out windows drop the
/// sidebar entirely below 1100px because there is no follow list to show.
pub fn shell_layout(width: f32, height: f32, signed_in: bool) -> ShellLayout {
    let sidebar_width = if width < 1100.0 {
        if signed_in {
            SIDEBAR_COLLAPSED_WIDTH
        } else {
            0.0
        }
    } else {
        SIDEBAR_WIDTH
    };

    ShellLayout {
        sidebar_width,
        chat_visible: width >= 900.0,
        chat_width: if width < 900.0 {
            CHAT_COMPACT_WIDTH
        } else {
            CHAT_WIDTH
        },
        compact_top_bar: width < 760.0,
        channel_bar_height: if height < 560.0 {
            CHANNEL_BAR_COMPACT_HEIGHT
        } else {
            CHANNEL_BAR_HEIGHT
        },
        tags_height: if height < 560.0 { 0.0 } else { TAGS_HEIGHT },
    }
}

/// Where the open Stats panel draws. The chat column keeps it above the
/// messages, the archive column takes it when that column replaces chat, and
/// with no drawn right column it floats over the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatsPlacement {
    Chat,
    RightColumn,
    Video,
}

impl StatsPlacement {
    /// The chat column's header already carries the Stats toggle. The other
    /// homes draw that same toggle on the panel, so the panel closes itself.
    pub fn needs_header(self) -> bool {
        self != Self::Chat
    }
}

pub fn stats_placement(chat_column: bool, right_column_width: f32) -> StatsPlacement {
    if chat_column {
        StatsPlacement::Chat
    } else if right_column_width > 0.5 {
        StatsPlacement::RightColumn
    } else {
        StatsPlacement::Video
    }
}

/// Insets for the two panes of a split video area, as (left, right) measured
/// from the window's client edges. The halves are equal and one `gap` wide
/// divider sits between them, so no pane takes the larger share of the surface.
pub fn split_insets(left: f32, right: f32, client_width: f32, gap: f32) -> [(f32, f32); 2] {
    let area = (client_width - left - right).max(0.0);
    let half = ((area - gap) / 2.0).max(0.0);
    [
        (left, client_width - left - half),
        (left + half + gap, right),
    ]
}

/// Whether a point lands in the second pane. An area with no split is always
/// the primary pane.
pub fn pane_at_point(x: f32, area_left: f32, area_width: f32, split: bool) -> bool {
    split && x - area_left >= area_width / 2.0
}

#[cfg(test)]
mod tests {
    use super::{
        CHANNEL_BAR_COMPACT_HEIGHT, CHANNEL_BAR_HEIGHT, CHAT_COMPACT_WIDTH, CHAT_WIDTH,
        SIDEBAR_COLLAPSED_WIDTH, SIDEBAR_WIDTH, StatsPlacement, pane_at_point, shell_layout,
        split_insets, stats_placement,
    };

    #[test]
    fn the_split_gives_both_panes_the_same_width() {
        let [(first_left, first_right), (second_left, second_right)] =
            split_insets(220.0, 300.0, 1600.0, 2.0);

        assert_eq!(1600.0 - first_left - first_right, 539.0);
        assert_eq!(1600.0 - second_left - second_right, 539.0);
        assert_eq!(first_left, 220.0);
        assert_eq!(first_right, 841.0);
        assert_eq!(second_left, 761.0);
        assert_eq!(second_right, 300.0);
    }

    #[test]
    fn a_window_too_narrow_for_two_panes_gives_both_zero_width() {
        let [(first_left, first_right), (second_left, second_right)] =
            split_insets(220.0, 300.0, 400.0, 2.0);

        assert!(first_left + first_right >= 400.0);
        assert!(second_left + second_right >= 400.0);
    }

    #[test]
    fn a_click_lands_in_the_half_it_is_over() {
        assert!(!pane_at_point(300.0, 220.0, 800.0, false));
        assert!(!pane_at_point(300.0, 220.0, 800.0, true));
        assert!(!pane_at_point(619.0, 220.0, 800.0, true));
        assert!(pane_at_point(620.0, 220.0, 800.0, true));
    }

    #[test]
    fn an_open_stats_panel_follows_the_right_column_or_the_video() {
        assert_eq!(stats_placement(true, 320.0), StatsPlacement::Chat);
        assert_eq!(stats_placement(false, 320.0), StatsPlacement::RightColumn);
        // A 640px window draws no chat column, and windowed fill clips the right
        // column to zero, so the panel floats over the video.
        let narrow = shell_layout(640.0, 480.0, true);
        assert!(!narrow.chat_visible);
        assert_eq!(
            stats_placement(narrow.chat_visible, 0.0),
            StatsPlacement::Video
        );
    }

    #[test]
    fn only_the_stats_homes_outside_chat_add_their_own_toggle() {
        assert!(!StatsPlacement::Chat.needs_header());
        assert!(StatsPlacement::RightColumn.needs_header());
        assert!(StatsPlacement::Video.needs_header());
    }

    #[test]
    fn compact_window_uses_a_rail_and_hides_chat_and_tags() {
        let layout = shell_layout(640.0, 480.0, true);

        assert_eq!(layout.sidebar_width, SIDEBAR_COLLAPSED_WIDTH);
        assert!(!layout.chat_visible);
        assert_eq!(layout.chat_width, CHAT_COMPACT_WIDTH);
        assert!(layout.compact_top_bar);
        assert_eq!(layout.channel_bar_height, CHANNEL_BAR_COMPACT_HEIGHT);
        assert_eq!(layout.tags_height, 0.0);
    }

    #[test]
    fn medium_window_keeps_chat_and_tags_but_uses_a_rail() {
        let layout = shell_layout(900.0, 600.0, true);

        assert_eq!(layout.sidebar_width, SIDEBAR_COLLAPSED_WIDTH);
        assert!(layout.chat_visible);
        assert_eq!(layout.chat_width, CHAT_WIDTH);
        assert!(!layout.compact_top_bar);
        assert_eq!(layout.channel_bar_height, CHANNEL_BAR_HEIGHT);
        assert_eq!(layout.tags_height, 30.0);
    }

    #[test]
    fn large_window_restores_the_full_shell() {
        let layout = shell_layout(1280.0, 720.0, true);

        assert_eq!(layout.sidebar_width, SIDEBAR_WIDTH);
        assert!(layout.chat_visible);
        assert_eq!(layout.chat_width, CHAT_WIDTH);
        assert!(!layout.compact_top_bar);
        assert_eq!(layout.channel_bar_height, CHANNEL_BAR_HEIGHT);
        assert_eq!(layout.tags_height, 30.0);
    }

    #[test]
    fn signed_out_small_window_drops_the_sidebar() {
        let layout = shell_layout(640.0, 480.0, false);
        assert_eq!(layout.sidebar_width, 0.0);
    }
}
