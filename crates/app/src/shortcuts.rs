/// What a bound playback key asks the player for. The keys themselves come
/// from `ui::keymap`; the seek keys are fixed and stay beside them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransportAction {
    TogglePause,
    Seek(f64),
    Volume(f32),
    ToggleMute,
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

/// The two followed-list steps: one key is Previous and one is Next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChannelStep {
    Previous,
    Next,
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
    fn a_pause_toggle_is_its_own_inverse() {
        for paused in [false, true] {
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
}
