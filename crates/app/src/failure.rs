//! What the viewer is told when playback cannot start, and the actions that
//! help.
//!
//! The old lines said only that the stream did not start. A viewer could not
//! tell a dead network from a refused login, an offline channel, or a player
//! that would not launch, and no case offered a way out. This module names the
//! cause in plain words and picks up to two actions, so the shell only paints
//! them.
//!
//! The rules the tests hold:
//! - Every failure ends in a message, so nothing spins without a word.
//! - A Twitch problem is not blamed on the viewer.
//! - A message names what happened, not just that something went wrong.
//!
//! Pure: the app passes the error and the channel in, and paints the answer.

use spectate_twitch::Error;

/// A control a failure offers. A failure that no action can fix offers none,
/// so the panel cannot show a button that does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Retry,
    OpenInBrowser,
    OpenVods,
    DirectPath,
    SignIn,
}

impl Action {
    #[cfg(test)]
    pub fn label(self) -> &'static str {
        match self {
            Action::Retry => "Retry",
            Action::OpenInBrowser => "Open on Twitch",
            Action::OpenVods => "Open VODs",
            Action::DirectPath => "Use the direct path",
            Action::SignIn => "Sign in again",
        }
    }
}

/// A failure line and its actions, kept until the next attempt or a success.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    text: String,
    actions: Vec<Action>,
    /// Seconds until the recovery ladder tries again, when one is waiting.
    retry_in: Option<u64>,
    /// The channel is offline rather than failed some other way. The top bar
    /// reads this so it says Offline only for an offline channel.
    offline: bool,
}

impl Notice {
    fn new(text: impl Into<String>, actions: impl IntoIterator<Item = Action>) -> Self {
        Self {
            text: plain(text.into()),
            actions: actions.into_iter().take(2).collect(),
            retry_in: None,
            offline: false,
        }
    }

    fn offline_notice(text: impl Into<String>, actions: impl IntoIterator<Item = Action>) -> Self {
        Self {
            offline: true,
            ..Self::new(text, actions)
        }
    }

    /// Whether this failure is an offline channel or the network that keeps
    /// the app from asking Twitch.
    pub fn is_offline(&self) -> bool {
        self.offline
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Every action this failure offers, in display order. At most two.
    pub fn actions(&self) -> Vec<Action> {
        self.actions.clone()
    }

    /// The first action, for callers that still paint one control.
    #[cfg(test)]
    pub fn action(&self) -> Option<Action> {
        self.actions.first().copied()
    }

    /// The line as painted: the cause, then the wait when one is running.
    pub fn display(&self) -> String {
        match self.retry_in {
            Some(seconds) => format!("{} Retrying in {seconds}s.", self.text),
            None => self.text.clone(),
        }
    }

    pub fn set_retry_in(&mut self, seconds: u64) {
        self.retry_in = Some(seconds);
    }

    pub fn clear_retry(&mut self) {
        self.retry_in = None;
    }
}

/// The wait is part of the retry, not the cause, so a second ladder step only
/// moves it. A notice is rebuilt from the error on each failed attempt.
pub fn with_retry(notice: Notice, seconds: u64) -> Notice {
    let mut notice = notice;
    notice.set_retry_in(seconds);
    notice
}

/// A fresh attempt is running.
pub fn trying(channel: &str) -> Notice {
    Notice::new(format!("Trying {channel} again..."), [])
}

/// The one wake retry failed. Its line comes from `wake`, which already says
/// what happened and why another attempt cannot be the same attempt.
pub fn wake_failed(expired: bool, line: String) -> Notice {
    Notice::new(
        line,
        [if expired {
            Action::SignIn
        } else {
            Action::Retry
        }],
    )
}

/// Twitch could not be asked: no network, no DNS, a reset, or a timeout.
pub fn offline() -> Notice {
    Notice::offline_notice(
        "The network could not reach Twitch. Retry when the connection is back.",
        [Action::Retry],
    )
}

/// The saved login was refused, so no retry can fix it on its own.
pub fn login_refused() -> Notice {
    Notice::new(
        "Twitch refused the saved login. Sign in again, then retry.",
        [Action::SignIn],
    )
}

/// The channel exists but has no stream up. The viewer can retry or open the
/// channel on Twitch to watch there.
pub fn not_live(channel: &str) -> Notice {
    Notice::offline_notice(
        crate::empty_states::State::ChannelOffline { channel }.line(),
        [Action::Retry, Action::OpenInBrowser],
    )
}

/// The watched channel ended and moved nowhere: no other followed channel is
/// live. The ended channel can still be opened on Twitch.
pub fn no_other_live(channel: &str) -> Notice {
    Notice::offline_notice(
        format!("{channel} is offline. No other followed channel is live."),
        [Action::Retry, Action::OpenInBrowser],
    )
}

/// No Twitch account has this login. The fix is in the channel field, so the
/// line names the field and offers no button.
pub fn no_such_channel(channel: &str) -> Notice {
    Notice::new(
        format!("There is no Twitch channel called {channel}. Check the name in the field."),
        [],
    )
}

/// Twitch blocks the stream behind the age gate, and the app cannot pass it.
pub fn age_gate() -> Notice {
    Notice::new(
        "Twitch marks this stream as mature. Open it on Twitch to watch.",
        [Action::Retry, Action::OpenInBrowser],
    )
}

/// Twitch answered with an error of its own.
pub fn twitch_error(message: &str) -> Notice {
    let message = message.trim().trim_end_matches(['.', '!', '?']);
    Notice::new(
        format!("Twitch could not open this stream: {message}."),
        [Action::Retry],
    )
}

/// Twitch answered with a status the app does not expect.
pub fn twitch_status(status: u16) -> Notice {
    Notice::new(
        format!("Twitch answered with HTTP {status} for this stream."),
        [Action::Retry],
    )
}

/// Twitch sent a stream the app cannot read.
pub fn unreadable_stream() -> Notice {
    Notice::new(
        "Twitch sent a stream Spectate could not read. Retry in a moment.",
        [Action::Retry],
    )
}

/// The stream was asked for again before it opened.
pub fn cancelled() -> Notice {
    Notice::new("The stream request was cancelled.", [])
}

/// The channel name itself is wrong, so the fix is in the field.
pub fn invalid_channel() -> Notice {
    Notice::new(
        "That channel name is not valid. Check the name in the field.",
        [],
    )
}

/// mpv did not start, or it exited before the first frame.
pub fn player_stopped() -> Notice {
    Notice::new(
        "The video player did not start. Retry the stream.",
        [Action::Retry],
    )
}

/// The player exited at once and the stream never came up.
pub fn stream_did_not_start() -> Notice {
    Notice::new(
        "The stream did not start after several tries. Retry the stream.",
        [Action::Retry],
    )
}

/// The local proxy stopped while playback used it. The direct stream is the
/// way back, so the action is offered whenever the app still has that URL.
pub fn proxy_stopped(direct_available: bool) -> Notice {
    let actions: &[Action] = if direct_available {
        &[Action::DirectPath]
    } else {
        &[]
    };
    Notice::new(
        if direct_available {
            "The ad-free path stopped. Use the direct stream to keep watching."
        } else {
            "The ad-free path stopped and there is no direct stream to fall back to."
        },
        actions.iter().copied(),
    )
}

/// Read a failed resolve. The channel name goes into the lines that name it,
/// so an offline channel reads as its own answer.
pub fn from_twitch(err: &Error, channel: &str) -> Notice {
    match err {
        Error::Http(_) => offline(),
        Error::Unauthorized | Error::RefreshRejected => login_refused(),
        Error::Twitch(message) => {
            if is_offline(message) {
                not_live(channel)
            } else if is_age_gate(message) {
                age_gate()
            } else {
                twitch_error(message)
            }
        }
        Error::Status(status, message) => {
            if is_offline(message) {
                not_live(channel)
            } else if is_age_gate(message) || *status == 403 {
                age_gate()
            } else {
                twitch_status(*status)
            }
        }
        Error::Offline => not_live(channel),
        Error::NotFound => no_such_channel(channel),
        Error::Cancelled => cancelled(),
        Error::InvalidChannel => invalid_channel(),
        Error::InvalidSearch | Error::InvalidVideo | Error::Url(_) => invalid_channel(),
        Error::Json(_) | Error::Playlist(_) | Error::NoVariants => unreadable_stream(),
    }
}

fn is_offline(message: &str) -> bool {
    message.to_ascii_lowercase().contains("offline")
}

/// The live stream ended and did not come back. Its VODs are the next stop,
/// and a retry is offered in case the channel is live again.
pub fn stream_ended(channel: &str) -> Notice {
    Notice::new(
        crate::empty_states::State::StreamEnded { channel }.line(),
        [Action::Retry, Action::OpenVods],
    )
}

/// The stream did not end, it kept failing to load. The line says so instead
/// of claiming the channel ended the stream.
pub fn load_failed(channel: &str) -> Notice {
    Notice::new(
        format!("{channel} kept failing to load. Retry the stream."),
        [Action::Retry],
    )
}

/// What the viewer sees when the live reconnect attempts are spent. The mpv
/// end reason tells a real end of stream from a failure to load it.
pub fn live_end_notice(channel: &str, reason: &str) -> Notice {
    if reason == "eof" {
        stream_ended(channel)
    } else {
        load_failed(channel)
    }
}

/// Plain words only: an exclamation mark becomes a full stop, never a second
/// one.
fn plain(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '!' {
            if !out.ends_with('.') {
                out.push('.');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Twitch says a mature stream is restricted in the query error, and its
/// playlist answers 403. Both carry one of these words, and no other failure
/// the app reads uses them.
fn is_age_gate(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("restricted") || message.contains("mature") || message.contains("age gate")
}

#[cfg(test)]
mod tests {
    use super::{
        Action, from_twitch, not_live, offline, player_stopped, proxy_stopped, twitch_error,
        unreadable_stream, with_retry,
    };
    use spectate_twitch::Error;

    fn has_no_blame(notice: &super::Notice) -> bool {
        let text = notice.text().to_ascii_lowercase();
        !text.contains("you ") && !text.contains("your ")
    }

    #[test]
    fn a_dead_network_offers_a_retry_and_does_not_blame_the_viewer() {
        let notice = from_twitch(&Error::Http("dns error".to_string()), "tarik");

        assert_eq!(notice.action(), Some(Action::Retry));
        assert!(notice.display().contains("network"));
        assert!(has_no_blame(&notice));
        assert!(!notice.display().contains("—"));
    }

    #[test]
    fn a_refused_login_asks_for_a_sign_in() {
        let notice = from_twitch(&Error::Unauthorized, "tarik");

        assert_eq!(notice.action(), Some(Action::SignIn));
        assert!(notice.display().contains("login"));
    }

    #[test]
    fn an_expired_refresh_is_the_same_refusal() {
        let notice = from_twitch(&Error::RefreshRejected, "tarik");

        assert_eq!(notice.action(), Some(Action::SignIn));
    }

    #[test]
    fn a_missing_channel_is_not_the_same_answer_as_an_offline_one() {
        let offline = from_twitch(&Error::Offline, "xqc");
        let missing = from_twitch(&Error::NotFound, "nosuchlogin4zz");

        assert_eq!(offline.actions(), [Action::Retry, Action::OpenInBrowser]);
        assert!(offline.display().contains("xqc is offline"));
        assert!(offline.is_offline());

        assert!(missing.actions().is_empty());
        assert!(
            missing
                .display()
                .contains("no Twitch channel called nosuchlogin4zz")
        );
        assert!(!missing.display().contains("not live"));
        assert_ne!(offline.display(), missing.display());
    }

    #[test]
    fn a_stay_put_says_no_other_followed_channel_is_live() {
        let notice = super::no_other_live("fixture");

        assert_eq!(notice.actions(), [Action::Retry, Action::OpenInBrowser]);
        assert!(notice.display().contains("fixture is offline"));
        assert!(notice.is_offline());
        assert!(
            notice
                .display()
                .contains("No other followed channel is live.")
        );
    }

    #[test]
    fn an_offline_channel_names_the_channel_and_opens_it() {
        let notice = from_twitch(&Error::Twitch("channel is offline".to_string()), "tarik");

        assert_eq!(notice.actions(), [Action::Retry, Action::OpenInBrowser]);
        assert!(notice.display().contains("tarik"));
        assert!(notice.display().contains("offline"));
        assert!(notice.is_offline());
    }

    #[test]
    fn the_age_gate_says_it_is_twitch_that_blocks_it() {
        let notice = from_twitch(
            &Error::Twitch("this stream is restricted".to_string()),
            "tarik",
        );

        assert_eq!(notice.actions(), [Action::Retry, Action::OpenInBrowser]);
        assert!(notice.display().contains("Twitch"));
        assert!(has_no_blame(&notice));
    }

    #[test]
    fn a_bare_403_is_read_as_the_age_gate() {
        let notice = from_twitch(&Error::Status(403, String::new()), "tarik");

        assert_eq!(notice.actions(), [Action::Retry, Action::OpenInBrowser]);
    }

    #[test]
    fn a_server_status_is_named_and_offers_a_retry() {
        let notice = from_twitch(&Error::Status(503, String::new()), "tarik");

        assert_eq!(notice.action(), Some(Action::Retry));
        assert!(notice.display().contains("503"));
    }

    #[test]
    fn a_server_error_keeps_twitchs_own_words() {
        let notice = from_twitch(&Error::Twitch("service unavailable".to_string()), "tarik");

        assert_eq!(notice.action(), Some(Action::Retry));
        assert!(notice.display().contains("service unavailable"));
    }

    #[test]
    fn an_unreadable_stream_says_so_instead_of_naming_the_crash() {
        let notice = from_twitch(&Error::NoVariants, "tarik");

        assert!(notice.display().contains("could not read"));
        assert_eq!(notice.action(), Some(Action::Retry));
    }

    #[test]
    fn a_cancelled_request_offers_nothing_to_press() {
        let notice = from_twitch(&Error::Cancelled, "tarik");

        assert!(notice.actions().is_empty());
    }

    #[test]
    fn every_failure_ends_with_a_full_stop() {
        for notice in [
            offline(),
            not_live("tarik"),
            twitch_error("service unavailable"),
            unreadable_stream(),
            player_stopped(),
        ] {
            assert!(notice.display().ends_with('.'), "{}", notice.display());
        }
    }

    #[test]
    fn the_retry_wait_is_kept_apart_from_the_cause() {
        let notice = with_retry(offline(), 5);
        assert!(notice.display().starts_with(offline().text()));
        assert!(notice.display().ends_with("Retrying in 5s."));

        let mut notice = notice;
        notice.set_retry_in(10);
        assert!(!notice.display().contains("Retrying in 5s."));
        notice.clear_retry();
        assert_eq!(notice.display(), offline().text());
    }

    #[test]
    fn only_offline_notices_report_as_offline() {
        assert!(offline().is_offline());
        assert!(not_live("tarik").is_offline());
        assert!(super::no_other_live("tarik").is_offline());
        assert!(!twitch_error("service unavailable").is_offline());
        assert!(!player_stopped().is_offline());
    }

    #[test]
    fn a_live_end_after_a_load_failure_does_not_claim_the_stream_ended() {
        let ended = super::live_end_notice("tarik", "eof");
        let failed = super::live_end_notice("tarik", "error");

        assert_eq!(ended.display(), super::stream_ended("tarik").display());
        assert_eq!(ended.actions(), [Action::Retry, Action::OpenVods]);
        assert!(failed.display().contains("tarik"));
        assert!(failed.display().contains("failing to load"));
        assert!(!failed.display().contains("ended"));
        assert_eq!(failed.actions(), [Action::Retry]);
        assert!(!failed.is_offline());
    }

    #[test]
    fn the_open_action_names_twitch() {
        assert_eq!(Action::OpenInBrowser.label(), "Open on Twitch");
    }

    #[test]
    fn the_proxy_failure_offers_the_direct_path_only_when_there_is_one() {
        let with_direct = proxy_stopped(true);
        assert_eq!(with_direct.actions(), [Action::DirectPath]);
        assert_eq!(with_direct.action().unwrap().label(), "Use the direct path");

        let without_direct = proxy_stopped(false);
        assert!(without_direct.actions().is_empty());
        assert!(without_direct.display().contains("no direct stream"));
    }

    /// Every notice the shell can paint, built the way the shell builds it.
    fn every_notice() -> Vec<super::Notice> {
        let mut all = vec![
            super::trying("tarik"),
            offline(),
            super::login_refused(),
            not_live("tarik"),
            super::no_other_live("tarik"),
            super::no_such_channel("nosuchlogin4zz"),
            super::age_gate(),
            twitch_error("service unavailable"),
            super::twitch_status(503),
            unreadable_stream(),
            super::cancelled(),
            super::invalid_channel(),
            player_stopped(),
            super::stream_did_not_start(),
            proxy_stopped(true),
            proxy_stopped(false),
            super::stream_ended("tarik"),
            super::load_failed("tarik"),
            super::live_end_notice("tarik", "eof"),
            super::live_end_notice("tarik", "error"),
            super::wake_failed(true, "Twitch refused the saved login.".to_string()),
            super::wake_failed(
                false,
                "The stream stopped after the computer woke up.".to_string(),
            ),
        ];
        for error in [
            Error::Http("dns error".to_string()),
            Error::Unauthorized,
            Error::RefreshRejected,
            Error::Twitch("channel is offline".to_string()),
            Error::Twitch("this stream is restricted".to_string()),
            Error::Twitch("service unavailable".to_string()),
            Error::Status(403, String::new()),
            Error::Status(503, String::new()),
            Error::Offline,
            Error::NotFound,
            Error::Cancelled,
            Error::InvalidChannel,
            Error::NoVariants,
        ] {
            all.push(from_twitch(&error, "tarik"));
        }
        all
    }

    #[test]
    fn a_failure_offers_at_most_two_actions_without_repeats() {
        for notice in every_notice() {
            let actions = notice.actions();
            assert!(actions.len() <= 2, "{} -> {actions:?}", notice.display());
            let mut unique = actions.clone();
            unique.sort_by_key(|action| format!("{action:?}"));
            unique.dedup();
            assert_eq!(
                unique.len(),
                actions.len(),
                "{} repeats an action",
                notice.display()
            );
        }
    }

    #[test]
    fn a_playback_failure_offers_retry_and_a_way_out_where_it_makes_sense() {
        assert_eq!(
            not_live("tarik").actions(),
            [Action::Retry, Action::OpenInBrowser]
        );
        assert_eq!(
            super::no_other_live("tarik").actions(),
            [Action::Retry, Action::OpenInBrowser]
        );
        assert_eq!(
            super::age_gate().actions(),
            [Action::Retry, Action::OpenInBrowser]
        );
        assert_eq!(
            super::stream_ended("tarik").actions(),
            [Action::Retry, Action::OpenVods]
        );
        assert_eq!(offline().actions(), [Action::Retry]);
        assert_eq!(player_stopped().actions(), [Action::Retry]);
        assert_eq!(super::login_refused().actions(), [Action::SignIn]);
    }

    #[test]
    fn no_notice_or_action_label_uses_an_exclamation_mark() {
        for notice in every_notice() {
            assert!(!notice.display().contains('!'), "{}", notice.display());
            for action in notice.actions() {
                assert!(!action.label().contains('!'), "{}", action.label());
            }
        }
        let loud = twitch_error("service unavailable! try later!");
        assert!(!loud.display().contains('!'), "{}", loud.display());
        assert!(loud.display().ends_with('.'), "{}", loud.display());
    }
}
