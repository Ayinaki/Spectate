//! Whether a paused live stream still owns its proxy window.
//!
//! The proxy holds its window while a live playback is paused, so the segment
//! under the playhead stays in the playlist. The hold lasts one window; a
//! pause that reaches it has to resume from the live edge.

use std::time::{Duration, Instant};

/// The window the hold assumes before the proxy reports one. It matches the
/// proxy's default DVR window.
pub const FALLBACK_WINDOW: Duration = Duration::from_secs(180);

/// What a paused stream may still do with its window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HoldOutcome {
    /// The pause is inside the window, so the held playlist still holds the
    /// segment under the playhead.
    Keep,
    /// The window has passed, so playback has to go back to the live edge.
    ResumeAtEdge,
}

/// One paused live stream: when it started and the window it had then.
#[derive(Clone, Copy, Debug)]
pub struct LivePause {
    started: Instant,
    window: Duration,
}

impl LivePause {
    /// A pause that starts now, holding a window of `window`.
    pub fn start(now: Instant, window: Duration) -> Self {
        Self {
            started: now,
            window,
        }
    }

    /// Whether the held window still covers this pause.
    pub fn outcome(self, now: Instant) -> HoldOutcome {
        hold_outcome(now.saturating_duration_since(self.started), self.window)
    }

    /// Whether the pause reached the window it holds. The poll releases the
    /// hold there, so a pause left alone cannot keep the window open for the
    /// whole session.
    pub fn expired(self, now: Instant) -> bool {
        self.outcome(now) == HoldOutcome::ResumeAtEdge
    }
}

/// A pause shorter than the window keeps it; one that reached the window has
/// to resume from the edge.
pub fn hold_outcome(paused_for: Duration, window: Duration) -> HoldOutcome {
    if paused_for < window {
        HoldOutcome::Keep
    } else {
        HoldOutcome::ResumeAtEdge
    }
}

/// The window to hold, from a length the app already knows: the configured DVR
/// setting, or the window the proxy reported. A nonsense value falls back to
/// the default window.
pub fn window_from_seconds(seconds: f64) -> Duration {
    if seconds.is_finite() && seconds > 0.0 {
        Duration::from_secs_f64(seconds)
    } else {
        FALLBACK_WINDOW
    }
}

#[cfg(test)]
mod tests {
    use super::{FALLBACK_WINDOW, HoldOutcome, LivePause, hold_outcome, window_from_seconds};
    use std::time::{Duration, Instant};

    const WINDOW: Duration = Duration::from_secs(180);

    #[test]
    fn a_pause_inside_the_window_keeps_it() {
        assert_eq!(
            hold_outcome(Duration::from_secs(60), WINDOW),
            HoldOutcome::Keep
        );
        assert_eq!(hold_outcome(Duration::ZERO, WINDOW), HoldOutcome::Keep);
    }

    #[test]
    fn a_pause_that_reached_the_window_resumes_at_the_edge() {
        assert_eq!(hold_outcome(WINDOW, WINDOW), HoldOutcome::ResumeAtEdge);
        assert_eq!(
            hold_outcome(Duration::from_secs(400), WINDOW),
            HoldOutcome::ResumeAtEdge
        );
    }

    #[test]
    fn a_pause_counts_from_its_start() {
        let started = Instant::now();
        let pause = LivePause::start(started, WINDOW);

        assert_eq!(
            pause.outcome(started + Duration::from_secs(100)),
            HoldOutcome::Keep
        );
        assert_eq!(pause.outcome(started + WINDOW), HoldOutcome::ResumeAtEdge);
    }

    #[test]
    fn a_pause_is_expired_once_it_reaches_the_window() {
        let started = Instant::now();
        let pause = LivePause::start(started, WINDOW);

        assert!(!pause.expired(started));
        assert!(!pause.expired(started + Duration::from_secs(60)));
        assert!(!pause.expired(started + WINDOW - Duration::from_secs(1)));
        assert!(pause.expired(started + WINDOW));
        assert!(pause.expired(started + WINDOW + Duration::from_secs(3600)));
    }

    #[test]
    fn a_window_falls_back_when_the_proxy_has_not_reported_one() {
        assert_eq!(window_from_seconds(180.0), Duration::from_secs(180));
        assert_eq!(window_from_seconds(0.0), FALLBACK_WINDOW);
        assert_eq!(window_from_seconds(-5.0), FALLBACK_WINDOW);
        assert_eq!(window_from_seconds(f64::NAN), FALLBACK_WINDOW);
    }

    /// The hold takes its length from the configured setting, so a Short
    /// window holds for 60 s even before the proxy reports its own window.
    #[test]
    fn a_configured_dvr_window_sizes_the_hold() {
        assert_eq!(
            window_from_seconds(f64::from(60u32)),
            Duration::from_secs(60)
        );
        assert_eq!(
            window_from_seconds(f64::from(300u32)),
            Duration::from_secs(300)
        );
    }
}
