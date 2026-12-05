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

#[cfg(test)]
mod tests {
    use super::{
        CHANNEL_BAR_COMPACT_HEIGHT, CHANNEL_BAR_HEIGHT, CHAT_COMPACT_WIDTH, CHAT_WIDTH,
        SIDEBAR_COLLAPSED_WIDTH, SIDEBAR_WIDTH, shell_layout,
    };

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
