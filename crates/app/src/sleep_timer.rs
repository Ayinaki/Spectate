//! Sleep timer: a deadline that pauses playback once.
//!
//! The player bar sets one duration. The deadline check in the background poll
//! clears the timer when it fires, so a timer can fire only once. A manual
//! pause is not a cancel, and only a cancel, a channel switch, or the fire
//! itself removes the deadline.

use std::time::{Duration, Instant};

/// The durations the player bar offers, in minutes, in cycle order.
pub(super) const CHOICES: [u64; 4] = [15, 30, 60, 90];

/// The sleep pause does not hold the proxy window, so the bar says the window
/// can pass instead of promising that the stream stays connected.
pub(super) const WINDOW_NOTE: &str = "The paused DVR window can pass.";

/// One deadline and the length the viewer picked, which the cycle uses to
/// choose the next duration.
#[derive(Debug, Default)]
pub(super) struct SleepTimer {
    deadline: Option<(Instant, Duration)>,
}

impl SleepTimer {
    /// True while a deadline is set.
    pub(super) fn running(&self) -> bool {
        self.deadline.is_some()
    }

    /// Start a timer of `minutes`, replacing any running one.
    pub(super) fn set(&mut self, now: Instant, minutes: u64) {
        let length = Duration::from_secs(minutes * 60);
        self.deadline = Some((now + length, length));
    }

    /// Step to the next choice: Off, 15, 30, 60, 90, then Off again.
    pub(super) fn cycle(&mut self, now: Instant) {
        let next = match self.deadline {
            None => Some(CHOICES[0]),
            Some((_, length)) => CHOICES
                .iter()
                .copied()
                .find(|choice| *choice > length.as_secs() / 60),
        };
        match next {
            Some(minutes) => self.set(now, minutes),
            None => self.cancel(),
        }
    }

    /// Turn the timer off.
    pub(super) fn cancel(&mut self) {
        self.deadline = None;
    }

    /// A channel switch starts a fresh session, so the old deadline must not
    /// pause the new channel.
    pub(super) fn channel_switched(&mut self) {
        self.cancel();
    }

    /// Whole minutes left, rounded up. A running timer always shows at least
    /// one minute, so the label never reads 0m just before the fire.
    pub(super) fn minutes_left(&self, now: Instant) -> Option<u64> {
        let (deadline, _) = self.deadline?;
        let left = deadline.saturating_duration_since(now).as_secs();
        Some(left.div_ceil(60).max(1))
    }

    /// The bar's countdown text, for example `14m`.
    pub(super) fn label(&self, now: Instant) -> Option<String> {
        self.minutes_left(now).map(|minutes| format!("{minutes}m"))
    }

    /// True once when the deadline has passed. The timer clears on that call.
    pub(super) fn take_due(&mut self, now: Instant) -> bool {
        let Some((deadline, _)) = self.deadline else {
            return false;
        };
        if now < deadline {
            return false;
        }
        self.deadline = None;
        true
    }
}

/// The poll's deadline check. `None` means no fire. On a fire the timer is
/// already cleared, and the value says whether the caller still has to pause:
/// false means playback was paused by hand, which never cancels the timer.
pub(super) fn pause_due(timer: &mut SleepTimer, now: Instant, paused: bool) -> Option<bool> {
    if !timer.take_due(now) {
        return None;
    }
    Some(!paused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn later(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn the_deadline_fires_once() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(start, 15);

        assert!(!timer.take_due(later(start, 899)));
        assert!(timer.take_due(later(start, 900)));
        assert!(!timer.take_due(later(start, 901)));
        assert!(!timer.running());
    }

    #[test]
    fn cancel_clears_the_timer() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(start, 30);
        timer.cancel();

        assert!(!timer.running());
        assert_eq!(timer.label(later(start, 60)), None);
        assert!(!timer.take_due(later(start, 1800)));
    }

    #[test]
    fn a_channel_switch_resets_the_timer() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(start, 60);
        timer.channel_switched();

        assert!(!timer.running());
        assert!(!timer.take_due(later(start, 3600)));

        // The next click starts a fresh 15 minutes, not the old deadline.
        timer.cycle(later(start, 3600));
        assert_eq!(timer.minutes_left(later(start, 3600)), Some(15));
    }

    #[test]
    fn the_sleep_pause_says_the_window_can_pass() {
        assert!(WINDOW_NOTE.contains("DVR window can pass"));
        assert!(!WINDOW_NOTE.contains("stays connected"));
    }

    #[test]
    fn a_pause_does_not_clear_the_timer() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(start, 15);

        // Paused by hand before the deadline: the timer survives the check.
        assert_eq!(pause_due(&mut timer, later(start, 600), true), None);
        assert!(timer.running());

        // At the deadline it still clears, and the caller is told not to pause
        // a player that is already paused.
        assert_eq!(pause_due(&mut timer, later(start, 900), true), Some(false));
        assert!(!timer.running());
        assert_eq!(pause_due(&mut timer, later(start, 901), true), None);

        let mut playing = SleepTimer::default();
        playing.set(start, 15);
        assert_eq!(
            pause_due(&mut playing, later(start, 900), false),
            Some(true)
        );
    }

    #[test]
    fn the_cycle_walks_every_choice_and_then_turns_off() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();

        for minutes in CHOICES {
            timer.cycle(start);
            assert_eq!(timer.minutes_left(start), Some(minutes));
        }

        timer.cycle(start);
        assert!(!timer.running());
    }

    #[test]
    fn the_label_rounds_up_and_never_reads_zero() {
        let start = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(start, 2);

        assert_eq!(timer.label(start), Some("2m".to_string()));
        assert_eq!(timer.minutes_left(later(start, 61)), Some(1));
        assert_eq!(timer.minutes_left(later(start, 120)), Some(1));
    }
}
