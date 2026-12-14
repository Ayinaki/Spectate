//! One log line when playback waits on the demuxer's end.
//!
//! A live load keeps runway behind the edge since the Live delay change, so a
//! wait is news: the picture stopped with nothing left to read. The line
//! records how long the wait lasted and how far behind live the playhead was,
//! which is what tells a stall at the edge from a slow seek or a pause.
//!
//! The app samples the player every 250 ms, so a wait reads rounded down by up
//! to a quarter second, and a stop shorter than that is not a wait.

use std::time::{Duration, Instant};

/// Shorter than this is the demuxer's own reload, not a wait worth a line.
pub const MIN_WAIT: Duration = Duration::from_millis(400);
/// A position that fell back this far was a seek, not a stall.
const SEEK_BACK: f64 = 0.5;

/// The three player numbers one sample reads.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sample {
    pub time_pos: Option<f64>,
    pub paused: Option<bool>,
    /// The end of the range mpv can seek inside, which is behind live by the
    /// demuxer's own delay.
    pub range_end: Option<f64>,
}

/// A wait that ended, with the numbers the log line records.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Waited {
    pub seconds: f64,
    pub behind_live: Option<f64>,
}

impl Waited {
    /// The line a person reads in `spectate.log`.
    pub fn line(&self) -> String {
        match self.behind_live {
            Some(behind) => format!(
                "playback waited on the demuxer end for {:.1} s, {:.1} s behind live",
                self.seconds, behind
            ),
            None => format!(
                "playback waited on the demuxer end for {:.1} s",
                self.seconds
            ),
        }
    }
}

/// Watches the playhead for a stop that a pause or a seek does not explain.
#[derive(Debug, Default)]
pub struct Waits {
    last: Option<f64>,
    since: Option<Instant>,
    behind: Option<f64>,
}

impl Waits {
    /// Take one sample. A wait comes back once, on the sample where the
    /// playhead moves again, so a long stop leaves one line and not one a
    /// second.
    pub fn observe(&mut self, now: Instant, sample: Sample) -> Option<Waited> {
        let Some(time) = sample.time_pos.filter(|time| time.is_finite()) else {
            self.clear();
            return None;
        };
        if sample.paused == Some(true) {
            self.clear();
            return None;
        }
        let previous = self.last;
        self.last = Some(time);
        if previous.is_some_and(|previous| time < previous - SEEK_BACK) {
            // A seek back is the viewer moving, not the stream stopping.
            self.since = None;
            self.behind = None;
            return None;
        }
        if previous.is_none_or(|previous| time > previous + 0.01) {
            return self.finish(now);
        }
        self.since.get_or_insert(now);
        self.behind = sample
            .range_end
            .map(|end| (end - time).max(0.0))
            .or(self.behind);
        None
    }

    fn finish(&mut self, now: Instant) -> Option<Waited> {
        let since = self.since.take()?;
        let behind = self.behind.take();
        let seconds = now.saturating_duration_since(since);
        if seconds < MIN_WAIT {
            return None;
        }
        Some(Waited {
            seconds: seconds.as_secs_f64(),
            behind_live: behind,
        })
    }

    fn clear(&mut self) {
        self.last = None;
        self.since = None;
        self.behind = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(time: f64, end: f64) -> Sample {
        Sample {
            time_pos: Some(time),
            paused: Some(false),
            range_end: Some(end),
        }
    }

    /// A playhead that keeps moving is not a wait, however close to the end it
    /// sits.
    #[test]
    fn a_clean_playhead_never_reports_a_wait() {
        let mut waits = Waits::default();
        let start = Instant::now();
        for step in 0..30 {
            let now = start + Duration::from_millis(100 * step);
            assert_eq!(
                waits.observe(now, sample(10.0 + step as f64 * 0.1, 14.0)),
                None
            );
        }
    }

    /// A stop long enough for a viewer to see leaves one line with the wait
    /// and the distance from live.
    #[test]
    fn a_stop_leaves_one_line_with_both_numbers() {
        let mut waits = Waits::default();
        let start = Instant::now();
        let mut reported = Vec::new();

        for step in 0..10 {
            let now = start + Duration::from_millis(100 * step);
            if let Some(waited) = waits.observe(now, sample(10.0, 14.2)) {
                reported.push(waited);
            }
        }
        for step in 10..14 {
            let now = start + Duration::from_millis(100 * step);
            if let Some(waited) = waits.observe(now, sample(10.1, 14.2)) {
                reported.push(waited);
            }
        }

        assert_eq!(reported.len(), 1, "{reported:?}");
        let waited = reported[0];
        // The first sample sets the baseline, so the wait runs from 100 ms.
        assert!((waited.seconds - 0.9).abs() < 0.05, "{waited:?}");
        assert!(
            (waited.behind_live.unwrap() - 4.2).abs() < 0.05,
            "{waited:?}"
        );
    }

    /// A pause holds the playhead still on purpose.
    #[test]
    fn a_pause_is_not_a_wait() {
        let mut waits = Waits::default();
        let start = Instant::now();
        let paused = Sample {
            time_pos: Some(20.0),
            paused: Some(true),
            range_end: Some(24.0),
        };

        for step in 0..20 {
            let now = start + Duration::from_millis(100 * step);
            assert_eq!(waits.observe(now, paused), None);
        }
    }

    /// The demuxer's own reload is shorter than a person can see, so it does
    /// not fill the log.
    #[test]
    fn a_stop_shorter_than_the_threshold_is_not_reported() {
        let mut waits = Waits::default();
        let start = Instant::now();

        waits.observe(start, sample(10.0, 14.0));
        let reported = waits.observe(start + Duration::from_millis(200), sample(10.1, 14.0));

        assert_eq!(reported, None);
    }

    /// A seek back moves the playhead without any wait behind it.
    #[test]
    fn a_seek_back_is_not_a_wait() {
        let mut waits = Waits::default();
        let start = Instant::now();

        waits.observe(start, sample(60.0, 64.0));
        let reported = waits.observe(start + Duration::from_millis(800), sample(20.0, 64.0));

        assert_eq!(reported, None);
    }

    /// The line reads as one sentence with the numbers a person can check.
    #[test]
    fn the_line_names_the_wait_and_the_distance_from_live() {
        let waited = Waited {
            seconds: 2.074,
            behind_live: Some(4.21),
        };
        assert_eq!(
            waited.line(),
            "playback waited on the demuxer end for 2.1 s, 4.2 s behind live"
        );

        let no_range = Waited {
            seconds: 1.04,
            behind_live: None,
        };
        assert_eq!(
            no_range.line(),
            "playback waited on the demuxer end for 1.0 s"
        );
    }
}
