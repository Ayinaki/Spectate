//! The delay behind the live edge, and the seek that closes it.
//!
//! mpv reports `duration` as the end of the seekable range on a live playlist
//! and `time-pos` as the playhead, so the gap between them is the delay to the
//! edge. Both are optional: a stream that is still tuning has neither.

/// Under this many seconds the viewer counts as at the live edge. A fresh live
/// load starts inside its newest segment, so the gap never reaches zero.
pub const EDGE_TOLERANCE_SECONDS: f64 = 3.0;

/// A jump leaves this much before the end, so playback has somewhere to go
/// instead of landing on the last frame of the playlist.
pub const EDGE_MARGIN_SECONDS: f64 = 1.0;

/// Whole seconds behind the live edge, or None when the viewer is at the edge
/// or mpv cannot report both ends.
pub fn delay(duration: Option<f64>, time_pos: Option<f64>) -> Option<u32> {
    let duration = duration.filter(|value| value.is_finite() && *value > 0.0)?;
    let time_pos = time_pos.filter(|value| value.is_finite() && *value >= 0.0)?;
    let gap = duration - time_pos;
    (gap >= EDGE_TOLERANCE_SECONDS).then_some(gap as u32)
}

/// The position a jump to the live edge seeks to, or None when the range is
/// too short to hold a margin.
pub fn target(duration: Option<f64>) -> Option<f64> {
    let duration = duration.filter(|value| value.is_finite())?;
    (duration > EDGE_MARGIN_SECONDS).then_some(duration - EDGE_MARGIN_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::{EDGE_MARGIN_SECONDS, delay, target};

    #[test]
    fn a_missing_range_has_no_delay() {
        assert_eq!(delay(None, Some(10.0)), None);
        assert_eq!(delay(Some(30.0), None), None);
        assert_eq!(delay(None, None), None);
        assert_eq!(delay(Some(0.0), Some(0.0)), None);
        assert_eq!(delay(Some(-5.0), Some(1.0)), None);
    }

    #[test]
    fn a_short_gap_reads_as_the_edge() {
        assert_eq!(delay(Some(30.0), Some(30.0)), None);
        assert_eq!(delay(Some(30.0), Some(27.1)), None);
        assert_eq!(delay(Some(30.0), Some(27.0)), Some(3));
        assert_eq!(delay(Some(30.0), Some(26.0)), Some(4));
    }

    #[test]
    fn a_fractional_gap_floors() {
        assert_eq!(delay(Some(30.0), Some(20.3)), Some(9));
        assert_eq!(delay(Some(30.0), Some(20.0)), Some(10));
    }

    #[test]
    fn a_playhead_past_the_end_reads_as_the_edge() {
        assert_eq!(delay(Some(30.0), Some(31.0)), None);
    }

    #[test]
    fn a_value_that_is_not_a_number_has_no_delay() {
        assert_eq!(delay(Some(f64::NAN), Some(1.0)), None);
        assert_eq!(delay(Some(30.0), Some(f64::NAN)), None);
        assert_eq!(delay(Some(f64::INFINITY), Some(1.0)), None);
        assert_eq!(delay(Some(30.0), Some(f64::INFINITY)), None);
    }

    #[test]
    fn a_range_without_room_has_no_target() {
        assert_eq!(target(None), None);
        assert_eq!(target(Some(EDGE_MARGIN_SECONDS)), None);
        assert_eq!(target(Some(0.5)), None);
        assert_eq!(target(Some(f64::NAN)), None);
        assert_eq!(target(Some(f64::INFINITY)), None);
    }

    #[test]
    fn the_target_sits_one_margin_before_the_end() {
        assert_eq!(target(Some(120.0)), Some(119.0));
        assert!(target(Some(120.0)).is_some_and(f64::is_finite));
    }

    #[test]
    fn a_pause_moves_a_fresh_edge_load_behind() {
        // A load lands inside the newest segment, so the gap is under the
        // tolerance and the control reads as at the edge.
        assert_eq!(delay(Some(30.0), Some(28.0)), None);
        // The same load after a 20 second pause: the playhead held still while
        // the seekable end grew.
        assert_eq!(delay(Some(30.0), Some(8.0)), Some(22));
    }
}
