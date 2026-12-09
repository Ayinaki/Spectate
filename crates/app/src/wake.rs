//! Recovery after a system resume or a network return.
//!
//! A stream that was playing can outlive its connection: the machine sleeps,
//! or the network drops and comes back. The app can see both causes, so it
//! retries the stopped stream once by itself instead of waiting for the viewer
//! to press Watch. This module holds the parts that decide that, so a test can
//! drive them with a fake clock and injected events.

use std::time::{Duration, Instant};

use spectate_twitch::Error;

/// How often the network probe may run while a stopped stream waits.
pub(crate) const PROBE_INTERVAL: Duration = Duration::from_secs(3);

/// The connect timeout for one probe. A host that does not answer this fast is
/// not serving a live stream.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// A reason to try the stopped stream again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wake {
    /// Windows reported a wake from sleep.
    Resume,
    /// The probe found the stream host again after it did not answer.
    NetworkBack,
}

/// What a wake does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WakeStep {
    Retry,
    Idle,
}

/// Whether the stream counts as playing when a wake arrives. A picture that
/// is up and paused is the viewer's pause. With no picture, a paused player is
/// mpv holding its last frame after an end of file, which is a stopped stream
/// that still wants the retry.
pub(crate) fn was_playing(live: bool, channel_known: bool, picture: bool, paused: bool) -> bool {
    live && channel_known && !(picture && paused)
}

/// Retry only when a live stream was playing and no attempt is already
/// running. The busy flag covers a resolve in flight, a player still starting,
/// and a load that has not finished, so retries never stack.
pub(crate) fn wake_step(playing: bool, busy: bool) -> WakeStep {
    if playing && !busy {
        WakeStep::Retry
    } else {
        WakeStep::Idle
    }
}

/// Why a wake retry failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WakeFailure {
    /// Twitch rejected the login. Another resolve cannot fix that.
    Expired,
    /// Anything else: a host that will not answer, a stream that went offline.
    Other,
}

/// A dead login is the one resolve failure a second attempt cannot fix.
pub(crate) fn wake_failure(err: &Error) -> WakeFailure {
    if matches!(err, Error::Unauthorized) {
        WakeFailure::Expired
    } else {
        WakeFailure::Other
    }
}

impl WakeFailure {
    /// The plain line shown when the one wake retry failed. Both say what
    /// happened and leave the Watch button as the way back.
    pub(crate) fn status(self, err: &Error) -> String {
        match self {
            Self::Expired => {
                "The Twitch login expired while the stream was stopped. Log in again, then press Watch."
                    .to_string()
            }
            Self::Other => format!("Could not reconnect: {err}. Press Watch to try again."),
        }
    }
}

/// The network side of a wake: one probe at a time, and only a down to up
/// change counts as the network coming back.
pub(crate) struct Watch {
    online: bool,
    probing: bool,
    next_probe: Option<Instant>,
}

impl Watch {
    pub(crate) fn new() -> Self {
        Self {
            online: true,
            probing: false,
            next_probe: None,
        }
    }

    /// Whether the app should start one probe now. `wanted` is true only while
    /// a stopped live stream waits to recover. A true answer marks a probe in
    /// flight, and only `probed` clears that mark, so a probe that is still
    /// running cannot be joined by a second one.
    pub(crate) fn probe_due(&mut self, now: Instant, wanted: bool) -> bool {
        if !wanted || self.probing {
            return false;
        }
        if self.next_probe.is_some_and(|at| now < at) {
            return false;
        }
        self.probing = true;
        self.next_probe = Some(now + PROBE_INTERVAL);
        true
    }

    /// Record a probe result. True only on a down to up change, so a network
    /// that never went away cannot count as a return.
    pub(crate) fn probed(&mut self, up: bool) -> bool {
        self.probing = false;
        let back = up && !self.online;
        self.online = up;
        back
    }

    /// Whether the last probe found the network up. Starts true.
    pub(crate) fn online(&self) -> bool {
        self.online
    }
}

/// Whether the stream host answers a TCP connection within the timeout. It
/// runs on the background pool, never on the shell.
pub(crate) fn reachable(host: &str, port: u16) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};

    let Ok(addresses) = (host, port).to_socket_addrs() else {
        return false;
    };
    addresses
        .into_iter()
        .any(|address| TcpStream::connect_timeout(&address, PROBE_TIMEOUT).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64) -> Instant {
        Instant::now() + Duration::from_secs(seconds)
    }

    #[test]
    fn a_resume_retries_a_stream_that_was_playing() {
        assert_eq!(wake_step(true, false), WakeStep::Retry);
    }

    #[test]
    fn a_resume_leaves_a_stopped_stream_alone() {
        assert_eq!(wake_step(false, false), WakeStep::Idle);
    }

    #[test]
    fn a_viewer_pause_leaves_the_stream_alone() {
        assert!(!was_playing(true, true, true, true));
        assert!(was_playing(true, true, true, false));
    }

    #[test]
    fn mpv_holding_its_last_frame_still_retries_after_a_wake() {
        // keep-open-pause leaves the player paused with no picture up. That is
        // a dropped stream, not a pause the viewer asked for.
        assert!(was_playing(true, true, false, true));
        assert!(!was_playing(false, true, false, true));
        assert!(!was_playing(true, false, false, true));
    }

    #[test]
    fn the_network_coming_back_retries_once() {
        let mut watch = Watch::new();
        assert!(watch.online());

        assert!(!watch.probed(false), "going down is not a return");
        assert!(!watch.online());
        assert!(watch.probed(true), "coming back is a return");
        assert!(
            !watch.probed(true),
            "a network that stayed up does not return again"
        );
        assert_eq!(wake_step(true, false), WakeStep::Retry);
    }

    #[test]
    fn one_retry_runs_at_a_time_and_the_probe_waits_its_turn() {
        // An attempt already running refuses a second retry.
        assert_eq!(wake_step(true, true), WakeStep::Idle);
        assert_eq!(wake_step(false, true), WakeStep::Idle);

        let mut watch = Watch::new();
        let now = at(0);
        assert!(watch.probe_due(now, true));
        assert!(!watch.probe_due(now, true), "one probe at a time");
        watch.probed(false);
        assert!(
            !watch.probe_due(now + Duration::from_secs(1), true),
            "the interval has not passed"
        );
        assert!(watch.probe_due(now + PROBE_INTERVAL, true));
        assert!(
            !watch.probe_due(now + PROBE_INTERVAL, false),
            "a playing stream wants no probe"
        );
        assert!(
            !watch.probe_due(now + PROBE_INTERVAL, true),
            "the probe in flight keeps its place"
        );
        watch.probed(true);
        assert!(!watch.probe_due(now + Duration::from_secs(4), true));
        assert!(watch.probe_due(now + PROBE_INTERVAL + PROBE_INTERVAL, true));
    }

    #[test]
    fn an_expired_login_is_reported_not_retried() {
        let error = Error::Unauthorized;
        let failure = wake_failure(&error);
        assert_eq!(failure, WakeFailure::Expired);

        let line = failure.status(&error);
        assert!(line.contains("login expired"));
        assert!(line.contains("Watch"));
        assert!(!line.contains("Retrying"));
    }

    #[test]
    fn any_other_wake_failure_names_the_error() {
        let error = Error::Http("connection reset".to_string());
        assert_eq!(wake_failure(&error), WakeFailure::Other);

        let line = wake_failure(&error).status(&error);
        assert!(line.contains("connection reset"));
        assert!(line.contains("Press Watch"));
    }

    #[test]
    fn a_closed_port_is_not_reachable() {
        assert!(!reachable("127.0.0.1", 1));
    }
}
