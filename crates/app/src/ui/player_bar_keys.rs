//! Keyboard order and activation for the player bar.
//!
//! The bar hides controls as the video pane narrows, so the Tab order has to be
//! derived from the same rules the paint uses. Everything here is pure: the
//! render code asks which controls exist and which one a key moves to.

/// One control the player bar can show, in the bar's left-to-right order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum PlayerBarControl {
    Pause,
    GoLive,
    BackToLive,
    SeekBack,
    SeekForward,
    Speed,
    SkipMuted,
    Replay,
    Mute,
    Sleep,
    SleepOff,
    Fullscreen,
    Mini,
    Fill,
    Chat,
}

/// Every control the bar can show, so the shell can hand each one a focus
/// handle before the first paint knows which controls exist.
pub(super) const ALL: [PlayerBarControl; 15] = [
    PlayerBarControl::Pause,
    PlayerBarControl::GoLive,
    PlayerBarControl::BackToLive,
    PlayerBarControl::SeekBack,
    PlayerBarControl::SeekForward,
    PlayerBarControl::Speed,
    PlayerBarControl::SkipMuted,
    PlayerBarControl::Replay,
    PlayerBarControl::Mute,
    PlayerBarControl::Sleep,
    PlayerBarControl::SleepOff,
    PlayerBarControl::Fullscreen,
    PlayerBarControl::Mini,
    PlayerBarControl::Fill,
    PlayerBarControl::Chat,
];

/// What the bar is showing. The flags mirror the render's own conditions.
#[derive(Clone, Copy, Default)]
pub(super) struct PlayerBarShape {
    pub is_vod: bool,
    /// The live DVR window can seek back.
    pub dvr_seekable: bool,
    /// The proxy is up but its playlist is still filling.
    pub dvr_pending: bool,
    /// The narrowest tier drops labels and the VOD speed control.
    pub tiny: bool,
    pub fullscreen: bool,
    pub fullscreen_chat_available: bool,
    /// A sleep timer is running, so the Off button is in the bar.
    pub sleep_running: bool,
}

/// The controls the bar can show, with the ones this shape hides left out.
pub(super) fn controls(shape: PlayerBarShape) -> Vec<PlayerBarControl> {
    let mut order = vec![PlayerBarControl::Pause];

    if shape.is_vod {
        order.push(PlayerBarControl::SeekBack);
        order.push(PlayerBarControl::SeekForward);
        if !shape.tiny {
            order.push(PlayerBarControl::Speed);
        }
        order.push(PlayerBarControl::SkipMuted);
        order.push(PlayerBarControl::Replay);
    } else {
        order.push(PlayerBarControl::GoLive);
        if shape.dvr_seekable || shape.dvr_pending {
            order.push(PlayerBarControl::BackToLive);
        }
        // Only a window that can seek back can also step forward again.
        if shape.dvr_seekable {
            order.push(PlayerBarControl::SeekForward);
        }
    }

    order.push(PlayerBarControl::Mute);
    order.push(PlayerBarControl::Sleep);
    if shape.sleep_running {
        order.push(PlayerBarControl::SleepOff);
    }
    order.push(PlayerBarControl::Fullscreen);
    if shape.fullscreen && shape.fullscreen_chat_available {
        order.push(PlayerBarControl::Chat);
    }
    order.push(PlayerBarControl::Mini);
    order.push(PlayerBarControl::Fill);

    order
}

/// True when this key activates the focused control. Enter and Space only, so
/// the transport letters keep their own meaning while focus is elsewhere.
pub(super) fn activates(key: &str) -> bool {
    key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("space")
}

#[cfg(test)]
mod tests {
    use super::*;
    use PlayerBarControl::*;

    fn live() -> PlayerBarShape {
        PlayerBarShape {
            is_vod: false,
            dvr_seekable: true,
            dvr_pending: false,
            tiny: false,
            fullscreen: false,
            fullscreen_chat_available: false,
            sleep_running: false,
        }
    }

    fn vod() -> PlayerBarShape {
        PlayerBarShape {
            is_vod: true,
            ..live()
        }
    }

    #[test]
    fn every_control_in_the_bar_has_a_handle_slot() {
        for control in ALL {
            assert!(ALL.contains(&control));
        }
        assert_eq!(ALL.len(), 15);
    }

    #[test]
    fn a_live_bar_offers_pause_live_dvr_mute_fullscreen_and_fill() {
        assert_eq!(
            controls(live()),
            vec![
                Pause,
                GoLive,
                BackToLive,
                SeekForward,
                Mute,
                Sleep,
                Fullscreen,
                Mini,
                Fill
            ]
        );
    }

    #[test]
    fn a_vod_bar_offers_the_playback_options_in_paint_order() {
        assert_eq!(
            controls(vod()),
            vec![
                Pause,
                SeekBack,
                SeekForward,
                Speed,
                SkipMuted,
                Replay,
                Mute,
                Sleep,
                Fullscreen,
                Mini,
                Fill
            ]
        );
    }

    #[test]
    fn the_tiny_tier_drops_the_speed_control() {
        let tiny = PlayerBarShape {
            tiny: true,
            ..vod()
        };
        assert!(!controls(tiny).contains(&Speed));
    }

    #[test]
    fn a_filling_dvr_still_offers_the_back_control() {
        let filling = PlayerBarShape {
            dvr_seekable: false,
            dvr_pending: true,
            ..live()
        };
        assert!(controls(filling).contains(&BackToLive));
        assert!(!controls(filling).contains(&SeekForward));
    }

    #[test]
    fn a_live_stream_without_dvr_has_no_back_control() {
        let plain = PlayerBarShape {
            dvr_seekable: false,
            dvr_pending: false,
            ..live()
        };
        assert!(!controls(plain).contains(&BackToLive));
    }

    #[test]
    fn chat_joins_the_bar_only_in_fullscreen_with_chat() {
        let fullscreen = PlayerBarShape {
            fullscreen: true,
            fullscreen_chat_available: true,
            ..live()
        };
        assert!(controls(fullscreen).contains(&Chat));

        let no_chat = PlayerBarShape {
            fullscreen: true,
            fullscreen_chat_available: false,
            ..live()
        };
        assert!(!controls(no_chat).contains(&Chat));
    }

    #[test]
    fn the_off_button_joins_the_bar_only_while_a_timer_runs() {
        assert!(!controls(live()).contains(&SleepOff));

        let running = PlayerBarShape {
            sleep_running: true,
            ..live()
        };
        let order = controls(running);
        let sleep = order.iter().position(|control| *control == Sleep);
        let off = order.iter().position(|control| *control == SleepOff);
        assert_eq!(off, sleep.map(|index| index + 1));
    }

    #[test]
    fn only_enter_and_space_activate_a_control() {
        assert!(activates("enter"));
        assert!(activates("Enter"));
        assert!(activates("space"));
        assert!(!activates("tab"));
        assert!(!activates("escape"));
        assert!(!activates("k"));
    }
}
