//! The VOD time label and its elapsed or remaining mode.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeDisplay {
    #[default]
    Elapsed,
    Remaining,
}

impl TimeDisplay {
    pub fn toggle(self) -> Self {
        match self {
            Self::Elapsed => Self::Remaining,
            Self::Remaining => Self::Elapsed,
        }
    }

    pub fn from_remaining(remaining: bool) -> Self {
        if remaining {
            Self::Remaining
        } else {
            Self::Elapsed
        }
    }

    pub fn is_remaining(self) -> bool {
        self == Self::Remaining
    }
}

/// A VOD time label. Elapsed shows `position / duration`; remaining shows
/// the time left with a leading `-`. Negative, non-finite, and past-the-end
/// values are clamped to a usable range.
pub fn format_time_label(position: f64, duration: f64, display: TimeDisplay) -> String {
    let position = sane_seconds(position);
    let duration = sane_seconds(duration);
    let position = position.min(duration);

    match display {
        TimeDisplay::Elapsed => format!(
            "{} / {}",
            format_whole_seconds(position.floor()),
            format_duration_label(duration)
        ),
        TimeDisplay::Remaining => {
            let remaining = (duration - position).max(0.0).ceil();
            format!("-{}", format_whole_seconds(remaining))
        }
    }
}

/// A duration without a sign, for a plain length label. The value is
/// rounded to the nearest second, while elapsed playback is floored.
pub fn format_duration_label(seconds: f64) -> String {
    format_whole_seconds(sane_seconds(seconds).round())
}

fn sane_seconds(seconds: f64) -> f64 {
    if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    }
}

fn format_whole_seconds(seconds: f64) -> String {
    let seconds = sane_seconds(seconds) as u64;
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;

    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::{TimeDisplay, format_duration_label, format_time_label};

    #[test]
    fn formats_zero_and_invalid_times() {
        assert_eq!(
            format_time_label(0.0, 0.0, TimeDisplay::Elapsed),
            "0:00 / 0:00"
        );
        assert_eq!(format_time_label(0.0, 0.0, TimeDisplay::Remaining), "-0:00");
        assert_eq!(
            format_time_label(-4.0, f64::NAN, TimeDisplay::Elapsed),
            "0:00 / 0:00"
        );
        assert_eq!(
            format_time_label(f64::INFINITY, 60.0, TimeDisplay::Elapsed),
            "0:00 / 1:00"
        );
    }

    #[test]
    fn formats_minutes() {
        assert_eq!(
            format_time_label(125.0, 600.0, TimeDisplay::Elapsed),
            "2:05 / 10:00"
        );
        assert_eq!(
            format_time_label(125.0, 600.0, TimeDisplay::Remaining),
            "-7:55"
        );
    }

    #[test]
    fn formats_hours() {
        assert_eq!(
            format_time_label(3_725.0, 9_000.0, TimeDisplay::Elapsed),
            "1:02:05 / 2:30:00"
        );
        assert_eq!(
            format_time_label(3_725.0, 9_000.0, TimeDisplay::Remaining),
            "-1:27:55"
        );
    }

    #[test]
    fn clamps_a_position_past_the_end() {
        assert_eq!(
            format_time_label(90.0, 60.0, TimeDisplay::Elapsed),
            "1:00 / 1:00"
        );
        assert_eq!(
            format_time_label(90.0, 60.0, TimeDisplay::Remaining),
            "-0:00"
        );
    }

    #[test]
    fn formats_a_short_duration_without_a_sign() {
        assert_eq!(format_duration_label(0.0), "0:00");
        assert_eq!(format_duration_label(125.0), "2:05");
        assert_eq!(format_duration_label(3_600.0), "1:00:00");
    }

    #[test]
    fn toggles_between_elapsed_and_remaining() {
        assert_eq!(TimeDisplay::default(), TimeDisplay::Elapsed);
        assert_eq!(TimeDisplay::Elapsed.toggle(), TimeDisplay::Remaining);
        assert_eq!(TimeDisplay::Remaining.toggle(), TimeDisplay::Elapsed);
        assert!(TimeDisplay::from_remaining(true).is_remaining());
        assert!(!TimeDisplay::from_remaining(false).is_remaining());
    }
}
