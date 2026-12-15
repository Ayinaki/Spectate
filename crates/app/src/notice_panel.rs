//! The one notice panel for a playback failure or a chat connection fault.
//!
//! One shape, one place: a short cause line and up to two actions. The player
//! failure wins when both a player and the chat have something to say, since
//! the player is what the viewer came to watch. Plain words only: no
//! exclamation marks. The shell decides where the panel sits; this module only
//! decides what it says and which actions it offers.

use crate::chat_notice;
use crate::failure;

/// The actions the panel can offer. Retry is the same word for a player retry
/// and a chat retry; the shell runs the one that matches the cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelAction {
    RetryPlayer,
    OpenOnTwitch,
    OpenVods,
    DirectPath,
    SignIn,
    RetryChat,
}

impl PanelAction {
    pub fn label(self) -> &'static str {
        match self {
            PanelAction::RetryPlayer | PanelAction::RetryChat => "Retry",
            PanelAction::OpenOnTwitch => "Open on Twitch",
            PanelAction::OpenVods => "Open VODs",
            PanelAction::DirectPath => "Use the direct path",
            PanelAction::SignIn => "Sign in again",
        }
    }
}

impl From<failure::Action> for PanelAction {
    fn from(action: failure::Action) -> Self {
        match action {
            failure::Action::Retry => PanelAction::RetryPlayer,
            failure::Action::OpenInBrowser => PanelAction::OpenOnTwitch,
            failure::Action::OpenVods => PanelAction::OpenVods,
            failure::Action::DirectPath => PanelAction::DirectPath,
            failure::Action::SignIn => PanelAction::SignIn,
        }
    }
}

/// The panel's content: one short cause line and at most two actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    line: String,
    actions: Vec<PanelAction>,
}

impl Panel {
    #[cfg(test)]
    pub fn line(&self) -> &str {
        &self.line
    }

    pub fn actions(&self) -> &[PanelAction] {
        &self.actions
    }

    /// The cause line word-wrapped to `chars` per line (one or two lines).
    pub fn lines(&self, chars: usize) -> Vec<String> {
        chat_notice::lines(&self.line, chars)
    }
}

/// Build the panel for the current player failure and the chat status, if
/// there is a cause worth showing. A player failure takes the panel over a
/// chat fault; an ordinary chat status never opens it.
pub fn panel(failure: Option<&failure::Notice>, chat_fault: Option<&str>) -> Option<Panel> {
    let (line, actions) = match failure {
        Some(notice) => (
            notice.display(),
            notice
                .actions()
                .into_iter()
                .map(PanelAction::from)
                .collect(),
        ),
        None => {
            let status = chat_fault.filter(|status| chat_notice::is_fault(status))?;
            (status.to_string(), vec![PanelAction::RetryChat])
        }
    };
    Some(Panel {
        line: plain(&line),
        actions: actions.into_iter().take(2).collect(),
    })
}

/// Plain words only: an exclamation mark becomes a full stop, never a second
/// one.
fn plain(text: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::{PanelAction, panel};
    use crate::chat_notice;
    use crate::failure;

    #[test]
    fn a_player_failure_takes_the_panel_over_a_chat_fault() {
        let player = failure::not_live("tarik");
        let chat = chat_notice::connect_failed(5);
        let panel = panel(Some(&player), Some(&chat)).expect("a panel");

        assert_eq!(panel.line(), player.display());
        assert_eq!(
            panel.actions(),
            [PanelAction::RetryPlayer, PanelAction::OpenOnTwitch]
        );
    }

    #[test]
    fn a_chat_fault_alone_gets_one_retry() {
        let chat = chat_notice::connect_failed(5);
        let panel = panel(None, Some(&chat)).expect("a panel");

        assert_eq!(panel.line(), chat);
        assert_eq!(panel.actions(), [PanelAction::RetryChat]);
        assert_eq!(panel.actions()[0].label(), "Retry");
    }

    #[test]
    fn a_plain_chat_status_or_no_cause_opens_nothing() {
        assert_eq!(panel(None, Some(chat_notice::CONNECTED)), None);
        assert_eq!(panel(None, Some(chat_notice::OFFLINE)), None);
        assert_eq!(panel(None, None), None);
    }

    #[test]
    fn a_player_failure_without_actions_still_reads_as_a_panel() {
        let notice = failure::trying("tarik");
        let panel = panel(Some(&notice), None).expect("a panel");

        assert_eq!(panel.line(), "Trying tarik again...");
        assert!(panel.actions().is_empty());
    }

    #[test]
    fn stream_ended_offers_retry_and_vods() {
        let notice = failure::stream_ended("tarik");
        let panel = panel(Some(&notice), None).expect("a panel");

        assert_eq!(
            panel.actions(),
            [PanelAction::RetryPlayer, PanelAction::OpenVods]
        );
        assert_eq!(PanelAction::OpenVods.label(), "Open VODs");
    }

    #[test]
    fn every_chat_fault_gets_the_same_panel_with_retry() {
        for status in [
            chat_notice::connect_failed(5),
            chat_notice::DISCONNECTED.to_string(),
            chat_notice::dropped_send(1),
            chat_notice::dropped_send(3),
            chat_notice::SEND_OFFLINE.to_string(),
            chat_notice::twitch_refusal("Login authentication failed"),
        ] {
            let panel = panel(None, Some(&status)).expect("a panel");
            assert_eq!(panel.line(), status);
            assert_eq!(panel.actions().len(), 1);
            assert_eq!(panel.actions()[0].label(), "Retry");
        }
    }

    #[test]
    fn the_panel_has_at_most_two_actions_and_never_an_exclamation_mark() {
        let loud_chat = chat_notice::twitch_refusal("Slow down! Try again later!");
        let notices = [
            failure::offline(),
            failure::not_live("tarik"),
            failure::no_other_live("tarik"),
            failure::age_gate(),
            failure::twitch_error("service unavailable!"),
            failure::stream_ended("tarik"),
            failure::proxy_stopped(true),
            failure::login_refused(),
            failure::player_stopped(),
        ];
        for notice in &notices {
            let panel = panel(Some(notice), Some(&loud_chat)).expect("a panel");
            assert!(panel.actions().len() <= 2, "{}", panel.line());
            assert!(!panel.line().contains('!'), "{}", panel.line());
            for action in panel.actions() {
                assert!(!action.label().contains('!'), "{}", action.label());
            }
        }
        let chat_panel = panel(None, Some(&loud_chat)).expect("a panel");
        assert!(!chat_panel.line().contains('!'), "{}", chat_panel.line());
        assert!(chat_panel.line().ends_with('.'), "{}", chat_panel.line());
    }

    #[test]
    fn every_action_label_is_plain_and_short() {
        for action in [
            PanelAction::RetryPlayer,
            PanelAction::OpenOnTwitch,
            PanelAction::OpenVods,
            PanelAction::DirectPath,
            PanelAction::SignIn,
            PanelAction::RetryChat,
        ] {
            let label = action.label();
            assert!(!label.is_empty());
            assert!(!label.contains('!'));
            assert!(label.chars().count() <= 24, "{label}");
        }
        assert_eq!(
            PanelAction::RetryPlayer.label(),
            PanelAction::RetryChat.label()
        );
    }

    #[test]
    fn a_long_cause_takes_at_most_two_lines() {
        let status = chat_notice::twitch_refusal(
            "You are sending messages too quickly. Take a break, then try again in a few seconds.",
        );
        let panel = panel(None, Some(&status)).expect("a panel");
        let wrapped = panel.lines(40);

        assert_eq!(wrapped.len(), 2);
        assert!(wrapped.iter().all(|line| line.chars().count() <= 40));
    }
}
