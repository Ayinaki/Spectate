//! The top bar's location line, connection state, and fixed control order.
//!
//! Pure: the shell builds the location and the state signals from what is
//! actually open, and paints the label, dot, and slots this module returns.

/// Where the viewer is right now. Every page gets a short plain label, so the
/// top bar says what the rest of the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Location<'a> {
    Home,
    Live { channel: &'a str },
    Vod { channel: &'a str, title: &'a str },
    Vods { channel: &'a str },
    History,
    Settings { section: &'a str },
}

impl<'a> Location<'a> {
    pub(crate) fn label(&self) -> String {
        let join = |head: &str, tail: &str| {
            if tail.trim().is_empty() {
                head.to_string()
            } else {
                format!("{head} \u{b7} {}", tail.trim())
            }
        };
        match self {
            Location::Home => "Home".to_string(),
            Location::Live { channel } => join("Live", channel),
            Location::Vod { channel, title } => {
                if !title.trim().is_empty() {
                    join("VOD", title)
                } else {
                    join("VOD", channel)
                }
            }
            Location::Vods { channel } => join("VODs", channel),
            Location::History => "History".to_string(),
            Location::Settings { section } => join("Settings", section),
        }
    }
}

/// What the shell knows about playback and chat at paint time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Signals {
    /// A channel is open in the primary pane or the split pane.
    pub watching: bool,
    /// The primary pane plays a VOD archive.
    pub vod: bool,
    pub paused: bool,
    /// The player has a ready video frame.
    pub playing: bool,
    /// A retry ladder is running.
    pub recovering: bool,
    /// Playback failed and is not retrying.
    pub failed: bool,
    /// The failure is that the channel is offline (only read when failed).
    pub offline: bool,
}

/// What the top bar says about the connection. None means nothing is open and
/// nothing is happening, so the top bar shows no state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Connection {
    Live,
    Connecting,
    Paused,
    Reconnecting,
    Vod,
    Offline,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Live,
    Progress,
    Muted,
    Error,
}

impl Connection {
    /// The honest order: a running retry outranks the failure it replaces; a
    /// failure never reads as live or playing; an open channel without a ready
    /// frame is still connecting.
    pub(crate) fn from_signals(signals: Signals) -> Option<Connection> {
        if signals.recovering {
            return Some(Connection::Reconnecting);
        }
        if signals.failed {
            return Some(if signals.offline {
                Connection::Offline
            } else {
                Connection::Stopped
            });
        }
        if !signals.watching {
            return None;
        }
        if signals.vod {
            return Some(Connection::Vod);
        }
        if signals.paused {
            return Some(Connection::Paused);
        }
        if signals.playing {
            return Some(Connection::Live);
        }
        Some(Connection::Connecting)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Connection::Live => "Live",
            Connection::Connecting => "Connecting",
            Connection::Paused => "Paused",
            Connection::Reconnecting => "Reconnecting",
            Connection::Vod => "VOD",
            Connection::Offline => "Offline",
            Connection::Stopped => "Stopped",
        }
    }

    pub(crate) fn tone(self) -> Tone {
        match self {
            Connection::Live => Tone::Live,
            Connection::Connecting | Connection::Reconnecting => Tone::Progress,
            Connection::Vod | Connection::Paused => Tone::Muted,
            Connection::Offline | Connection::Stopped => Tone::Error,
        }
    }
}

/// The right-hand controls, in one order on every page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Update,
    Account,
    History,
    Watch,
    Window,
}

pub(crate) const CONTROL_ORDER: [Slot; 5] = [
    Slot::Update,
    Slot::Account,
    Slot::History,
    Slot::Watch,
    Slot::Window,
];

/// Fixed width for the slots whose content changes width: the update pill
/// appears later and its version text changes length, and the account slot is
/// an empty placeholder when signed in and a Log in button when signed out.
/// The width depends only on the slot and compact mode, never on a label or a
/// number, so the controls beside it stay put. 0.0 means natural width for a
/// slot whose content is already fixed.
pub(crate) fn slot_width(slot: Slot, compact: bool) -> f32 {
    match slot {
        Slot::Update => {
            if compact {
                76.0
            } else {
                150.0
            }
        }
        Slot::Account => 64.0,
        Slot::History | Slot::Watch | Slot::Window => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_location_gets_a_short_plain_label() {
        assert_eq!(Location::Home.label(), "Home");
        assert_eq!(
            Location::Live { channel: "tarik" }.label(),
            "Live \u{b7} tarik"
        );
        assert_eq!(Location::Live { channel: "" }.label(), "Live");
        assert_eq!(
            Location::Vod {
                channel: "tarik",
                title: "Ranked grind"
            }
            .label(),
            "VOD \u{b7} Ranked grind"
        );
        assert_eq!(
            Location::Vod {
                channel: "tarik",
                title: "  "
            }
            .label(),
            "VOD \u{b7} tarik"
        );
        assert_eq!(
            Location::Vods { channel: "tarik" }.label(),
            "VODs \u{b7} tarik"
        );
        assert_eq!(Location::Vods { channel: "" }.label(), "VODs");
        assert_eq!(Location::History.label(), "History");
        assert_eq!(
            Location::Settings {
                section: "Playback"
            }
            .label(),
            "Settings \u{b7} Playback"
        );
        assert_eq!(Location::Settings { section: "" }.label(), "Settings");
    }

    #[test]
    fn idle_shows_no_connection_state() {
        assert_eq!(Connection::from_signals(Signals::default()), None);
    }

    #[test]
    fn live_connecting_and_paused_are_distinct() {
        let watching = Signals {
            watching: true,
            ..Default::default()
        };
        assert_eq!(
            Connection::from_signals(watching),
            Some(Connection::Connecting)
        );
        assert_eq!(
            Connection::from_signals(Signals {
                playing: true,
                ..watching
            }),
            Some(Connection::Live)
        );
        assert_eq!(
            Connection::from_signals(Signals {
                playing: true,
                paused: true,
                ..watching
            }),
            Some(Connection::Paused)
        );
        assert_eq!(
            Connection::from_signals(Signals {
                vod: true,
                playing: true,
                ..watching
            }),
            Some(Connection::Vod)
        );
    }

    #[test]
    fn errors_never_read_as_live() {
        let broken = Signals {
            watching: true,
            playing: true,
            failed: true,
            ..Default::default()
        };
        assert_eq!(Connection::from_signals(broken), Some(Connection::Stopped));
        assert_eq!(
            Connection::from_signals(Signals {
                offline: true,
                ..broken
            }),
            Some(Connection::Offline)
        );
        assert_eq!(
            Connection::from_signals(Signals {
                recovering: true,
                ..broken
            }),
            Some(Connection::Reconnecting)
        );
    }

    #[test]
    fn tones_match_their_states() {
        assert_eq!(Connection::Live.tone(), Tone::Live);
        assert_eq!(Connection::Connecting.tone(), Tone::Progress);
        assert_eq!(Connection::Reconnecting.tone(), Tone::Progress);
        assert_eq!(Connection::Paused.tone(), Tone::Muted);
        assert_eq!(Connection::Vod.tone(), Tone::Muted);
        assert_eq!(Connection::Offline.tone(), Tone::Error);
        assert_eq!(Connection::Stopped.tone(), Tone::Error);
    }

    #[test]
    fn the_control_order_is_fixed() {
        assert_eq!(
            CONTROL_ORDER,
            [
                Slot::Update,
                Slot::Account,
                Slot::History,
                Slot::Watch,
                Slot::Window
            ]
        );
    }

    #[test]
    fn variable_slots_have_fixed_widths() {
        for compact in [false, true] {
            assert!(slot_width(Slot::Update, compact) > 0.0);
            assert!(slot_width(Slot::Account, compact) > 0.0);
            assert_eq!(slot_width(Slot::History, compact), 0.0);
            assert_eq!(slot_width(Slot::Watch, compact), 0.0);
            assert_eq!(slot_width(Slot::Window, compact), 0.0);
        }
        assert_eq!(slot_width(Slot::Update, false), 150.0);
        assert_eq!(slot_width(Slot::Update, true), 76.0);
        assert_eq!(slot_width(Slot::Account, false), 64.0);
        assert_eq!(slot_width(Slot::Account, true), 64.0);
    }
}
