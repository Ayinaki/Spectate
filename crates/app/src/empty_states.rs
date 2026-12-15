//! Plain copy for the app's empty and broken states: one short line that says
//! what happened, and one action that helps.
//!
//! Pure: the shell passes the channel name and paints the line and button.
//! Every line is a single sentence without jokes or exclamation marks.

/// One empty or broken state the shell can show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State<'a> {
    NothingFollowed,
    NoSavedChannel,
    ChannelOffline { channel: &'a str },
    StreamEnded { channel: &'a str },
    ChatOffline,
    NoVods { channel: &'a str },
    ImageFailed,
}

/// The one action a state offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    FindChannels,
    OpenOnTwitch,
    OpenVods,
    ReconnectChat,
    RetryImage,
}

impl<'a> State<'a> {
    pub(crate) fn line(&self) -> String {
        match self {
            State::NothingFollowed => "You do not follow any channels yet.".to_string(),
            State::NoSavedChannel => "No channel is saved yet.".to_string(),
            State::ChannelOffline { channel } => format!("{channel} is offline."),
            State::StreamEnded { channel } => format!("{channel} ended the stream."),
            State::ChatOffline => "Chat is not connected.".to_string(),
            State::NoVods { channel } => format!("Twitch has no VODs for {channel}."),
            State::ImageFailed => "The image did not load.".to_string(),
        }
    }

    pub(crate) fn action(&self) -> Action {
        match self {
            State::NothingFollowed | State::NoSavedChannel => Action::FindChannels,
            State::ChannelOffline { .. } | State::NoVods { .. } => Action::OpenOnTwitch,
            State::StreamEnded { .. } => Action::OpenVods,
            State::ChatOffline => Action::ReconnectChat,
            State::ImageFailed => Action::RetryImage,
        }
    }
}

impl Action {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Action::FindChannels => "Find channels",
            Action::OpenOnTwitch => "Open on Twitch",
            Action::OpenVods => "Open VODs",
            Action::ReconnectChat => "Reconnect",
            Action::RetryImage => "Retry",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Vec<State<'static>> {
        vec![
            State::NothingFollowed,
            State::NoSavedChannel,
            State::ChannelOffline { channel: "tarik" },
            State::StreamEnded { channel: "tarik" },
            State::ChatOffline,
            State::NoVods { channel: "tarik" },
            State::ImageFailed,
        ]
    }

    #[test]
    fn every_state_is_one_plain_sentence_with_one_action() {
        for state in samples() {
            let line = state.line();
            assert!(!line.is_empty());
            assert!(!line.contains('!'), "exclamation in {line}");
            assert!(!line.contains('\u{2014}'), "em dash in {line}");
            assert_eq!(
                line.matches('.').count(),
                1,
                "more than one sentence: {line}"
            );
            assert!(!state.action().label().is_empty());
        }
    }

    #[test]
    fn lines_name_the_channel_when_it_matters() {
        assert_eq!(
            State::ChannelOffline { channel: "tarik" }.line(),
            "tarik is offline."
        );
        assert_eq!(
            State::StreamEnded { channel: "tarik" }.line(),
            "tarik ended the stream."
        );
        assert_eq!(
            State::NoVods { channel: "tarik" }.line(),
            "Twitch has no VODs for tarik."
        );
    }

    #[test]
    fn actions_map_to_the_expected_controls() {
        assert_eq!(State::NothingFollowed.action(), Action::FindChannels);
        assert_eq!(State::NoSavedChannel.action(), Action::FindChannels);
        assert_eq!(
            State::ChannelOffline { channel: "x" }.action(),
            Action::OpenOnTwitch
        );
        assert_eq!(
            State::StreamEnded { channel: "x" }.action(),
            Action::OpenVods
        );
        assert_eq!(State::ChatOffline.action(), Action::ReconnectChat);
        assert_eq!(
            State::NoVods { channel: "x" }.action(),
            Action::OpenOnTwitch
        );
        assert_eq!(State::ImageFailed.action(), Action::RetryImage);
    }
}
