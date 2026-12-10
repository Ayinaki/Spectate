#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransportAction {
    TogglePause,
    Seek(f64),
    Volume(f32),
    ToggleMute,
}

/// Map a key press to a playback action. Modifier chords belong to the
/// channel field, not the player, so callers only pass the Shift modifier.
pub fn transport_action(key: &str, shift: bool) -> Option<TransportAction> {
    let seek = if shift { 60.0 } else { 10.0 };
    if key == " " || key.eq_ignore_ascii_case("space") || key.eq_ignore_ascii_case("k") {
        Some(TransportAction::TogglePause)
    } else if key.eq_ignore_ascii_case("left") || key.eq_ignore_ascii_case("arrowleft") {
        Some(TransportAction::Seek(-seek))
    } else if key.eq_ignore_ascii_case("right") || key.eq_ignore_ascii_case("arrowright") {
        Some(TransportAction::Seek(seek))
    } else if key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("arrowup") {
        Some(TransportAction::Volume(5.0))
    } else if key.eq_ignore_ascii_case("down") || key.eq_ignore_ascii_case("arrowdown") {
        Some(TransportAction::Volume(-5.0))
    } else if key.eq_ignore_ascii_case("m") {
        Some(TransportAction::ToggleMute)
    } else {
        None
    }
}

/// A text field takes every printable key, so the transport keys are only for
/// the player. The channel field and the chat composer both report themselves
/// as focused here.
pub fn transport_action_for(
    key: &str,
    shift: bool,
    text_field_focused: bool,
) -> Option<TransportAction> {
    if text_field_focused {
        None
    } else {
        transport_action(key, shift)
    }
}

/// The pause state a toggle asks mpv for. Every pause entry point goes through
/// this, so the key and the button cannot drift apart.
pub fn toggled_pause(paused: bool) -> bool {
    !paused
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PanelAction {
    Chat,
    Fill,
    Stats,
    Split,
}

/// Map a bare key press to the panel its button toggles. The shell checks
/// that no text field has focus before it runs one, and no letter is shared
/// with the transport keys.
pub fn panel_action(key: &str) -> Option<PanelAction> {
    if key.eq_ignore_ascii_case("c") {
        Some(PanelAction::Chat)
    } else if key.eq_ignore_ascii_case("f") {
        Some(PanelAction::Fill)
    } else if key.eq_ignore_ascii_case("s") {
        Some(PanelAction::Stats)
    } else if key.eq_ignore_ascii_case("p") {
        Some(PanelAction::Split)
    } else {
        None
    }
}

/// The two followed-list keys: `[` is Previous and `]` is Next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChannelStep {
    Previous,
    Next,
}

/// The step a key asks for, or None for every other key. GPUI reports these
/// keys by character, so the name is the bracket itself.
pub fn channel_step(key: &str) -> Option<ChannelStep> {
    if key == "[" {
        Some(ChannelStep::Previous)
    } else if key == "]" {
        Some(ChannelStep::Next)
    } else {
        None
    }
}

/// The next or previous login that is live, in the order the list is in.
/// `live` is the live logins in sidebar order. A viewer on a channel that is
/// not in the list steps in from the end the key points at. Both ends wrap,
/// and one live channel is not a move.
pub fn live_neighbour<'a>(
    live: &'a [String],
    current: Option<&str>,
    step: ChannelStep,
) -> Option<&'a str> {
    if live.is_empty() {
        return None;
    }
    let len = live.len();
    let index = current.and_then(|current| live.iter().position(|login| login == current));
    let target = match index {
        Some(index) => match step {
            ChannelStep::Previous => &live[(index + len - 1) % len],
            ChannelStep::Next => &live[(index + 1) % len],
        },
        None => match step {
            ChannelStep::Previous => &live[len - 1],
            ChannelStep::Next => &live[0],
        },
    };
    (Some(target.as_str()) != current).then_some(target.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_keys_map_to_playback_actions() {
        assert_eq!(
            transport_action("space", false),
            Some(TransportAction::TogglePause)
        );
        assert_eq!(
            transport_action("K", false),
            Some(TransportAction::TogglePause)
        );
        assert_eq!(
            transport_action("left", false),
            Some(TransportAction::Seek(-10.0))
        );
        assert_eq!(
            transport_action("right", true),
            Some(TransportAction::Seek(60.0))
        );
        assert_eq!(
            transport_action("up", false),
            Some(TransportAction::Volume(5.0))
        );
        assert_eq!(
            transport_action("down", false),
            Some(TransportAction::Volume(-5.0))
        );
        assert_eq!(
            transport_action("m", false),
            Some(TransportAction::ToggleMute)
        );
    }

    #[test]
    fn unrelated_keys_do_not_move_playback() {
        assert_eq!(transport_action("f11", false), None);
        assert_eq!(transport_action("j", false), None);
        assert_eq!(transport_action("a", false), None);
        assert_eq!(transport_action("enter", false), None);
    }

    #[test]
    fn panel_keys_toggle_their_panel() {
        assert_eq!(panel_action("c"), Some(PanelAction::Chat));
        assert_eq!(panel_action("C"), Some(PanelAction::Chat));
        assert_eq!(panel_action("f"), Some(PanelAction::Fill));
        assert_eq!(panel_action("s"), Some(PanelAction::Stats));
        assert_eq!(panel_action("p"), Some(PanelAction::Split));
        assert_eq!(panel_action("P"), Some(PanelAction::Split));
    }

    #[test]
    fn panel_and_transport_keys_never_share_a_letter() {
        for key in ["c", "f", "s", "p"] {
            assert_eq!(transport_action(key, false), None);
        }
        for key in [
            "space", "k", "up", "down", "left", "right", "m", "f11", "f12",
        ] {
            assert_eq!(panel_action(key), None);
        }
    }

    #[test]
    fn space_reaches_playback_when_no_field_has_focus() {
        for key in [" ", "space", "K"] {
            assert_eq!(
                transport_action_for(key, false, false),
                Some(TransportAction::TogglePause)
            );
        }
    }

    #[test]
    fn space_never_reaches_playback_while_a_field_has_focus() {
        for (key, shift) in [
            (" ", false),
            ("space", false),
            ("k", false),
            ("left", false),
            ("right", false),
            ("up", false),
            ("down", false),
            ("m", false),
            ("right", true),
        ] {
            assert_eq!(transport_action_for(key, shift, true), None);
        }
    }

    #[test]
    fn a_space_toggle_asks_for_the_state_the_pause_button_asks_for() {
        // The player bar button, the video click and the space key all call
        // toggle_pause, which asks mpv for toggled_pause of the state it sees.
        for paused in [false, true] {
            assert_eq!(
                transport_action_for(" ", false, false),
                Some(TransportAction::TogglePause)
            );
            assert_eq!(toggled_pause(paused), !paused);
            assert_eq!(toggled_pause(toggled_pause(paused)), paused);
        }
    }

    fn live(logins: &[&str]) -> Vec<String> {
        logins.iter().map(|login| login.to_string()).collect()
    }

    #[test]
    fn live_neighbour_steps_in_the_list_order() {
        let list = live(&["zulu", "alpha", "mike"]);
        assert_eq!(
            live_neighbour(&list, Some("zulu"), ChannelStep::Next),
            Some("alpha")
        );
        assert_eq!(
            live_neighbour(&list, Some("alpha"), ChannelStep::Next),
            Some("mike")
        );
        assert_eq!(
            live_neighbour(&list, Some("alpha"), ChannelStep::Previous),
            Some("zulu")
        );
        assert_eq!(
            live_neighbour(&list, Some("mike"), ChannelStep::Previous),
            Some("alpha")
        );
    }

    #[test]
    fn live_neighbour_wraps_at_both_ends() {
        let list = live(&["alpha", "bravo", "charlie"]);
        assert_eq!(
            live_neighbour(&list, Some("charlie"), ChannelStep::Next),
            Some("alpha")
        );
        assert_eq!(
            live_neighbour(&list, Some("alpha"), ChannelStep::Previous),
            Some("charlie")
        );
    }

    #[test]
    fn a_current_channel_outside_the_live_list_enters_at_the_near_end() {
        let list = live(&["alpha", "bravo", "charlie"]);
        assert_eq!(
            live_neighbour(&list, Some("offline"), ChannelStep::Next),
            Some("alpha")
        );
        assert_eq!(
            live_neighbour(&list, Some("offline"), ChannelStep::Previous),
            Some("charlie")
        );
        assert_eq!(
            live_neighbour(&list, None, ChannelStep::Next),
            Some("alpha")
        );
        assert_eq!(
            live_neighbour(&list, None, ChannelStep::Previous),
            Some("charlie")
        );
    }

    #[test]
    fn an_empty_live_list_has_no_neighbour() {
        let list = live(&[]);
        assert_eq!(
            live_neighbour(&list, Some("alpha"), ChannelStep::Next),
            None
        );
        assert_eq!(
            live_neighbour(&list, Some("alpha"), ChannelStep::Previous),
            None
        );
        assert_eq!(live_neighbour(&list, None, ChannelStep::Next), None);
    }

    #[test]
    fn one_live_channel_that_is_playing_is_not_a_move() {
        let list = live(&["alpha"]);
        assert_eq!(
            live_neighbour(&list, Some("alpha"), ChannelStep::Next),
            None
        );
        assert_eq!(
            live_neighbour(&list, Some("alpha"), ChannelStep::Previous),
            None
        );
    }

    #[test]
    fn one_live_channel_takes_you_there_from_another_channel() {
        let list = live(&["alpha"]);
        assert_eq!(
            live_neighbour(&list, Some("bravo"), ChannelStep::Next),
            Some("alpha")
        );
        assert_eq!(
            live_neighbour(&list, Some("bravo"), ChannelStep::Previous),
            Some("alpha")
        );
    }

    #[test]
    fn bracket_keys_ask_for_previous_and_next() {
        assert_eq!(channel_step("["), Some(ChannelStep::Previous));
        assert_eq!(channel_step("]"), Some(ChannelStep::Next));
        for key in [
            "{", "}", ",", ".", "p", "n", "space", "f11", "left", "enter",
        ] {
            assert_eq!(channel_step(key), None);
        }
    }

    #[test]
    fn the_channel_keys_never_steal_a_playback_or_panel_key() {
        for key in ["[", "]"] {
            assert_eq!(transport_action(key, false), None);
            assert_eq!(transport_action(key, true), None);
            assert_eq!(panel_action(key), None);
        }
        for key in ["c", "f", "s", "space", "k", "m", "f11", "f12"] {
            assert_eq!(channel_step(key), None);
        }
    }
}
