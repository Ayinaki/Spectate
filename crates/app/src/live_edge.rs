//! The window behind the live edge, and the seeks that move inside it.
//!
//! The seekable range arrives in the player's stats, which take it from mpv's
//! `demuxer-cache-state` once the playlist clock gives the demuxer a timeline.
//! The range covers the data that demuxer has cached, so its end is the live
//! edge only while playback keeps reading. A player that reports no range falls
//! back to `duration` as the end, and to the relative step the bar counted
//! before.
//!
//! The margin comes from the viewer's live delay choice. The player turns it
//! into a segment start index one segment deeper, so a load lands the margin
//! before the edge the player reports, and a jump to live lands on the same
//! margin.

use spectate_player::SeekableRange;

/// This much beyond the target margin still counts as at the edge. A load sits
/// on the margin, and one late segment must not make the control look like the
/// viewer rewound on purpose.
fn tolerance(margin: f64) -> f64 {
    margin + 1.0
}

/// One step of the live seek buttons, in seconds.
pub const STEP_SECONDS: f64 = 10.0;

#[derive(Default)]
pub struct LiveBuffer {
    previous: Option<f64>,
    low_since: Option<f64>,
    pub slowed: bool,
}

impl LiveBuffer {
    /// Measure low buffer in seconds played so a stalled clock cannot trigger a slowdown.
    pub fn sample(
        &mut self,
        position: Option<f64>,
        cache: Option<f64>,
        margin: f64,
    ) -> (bool, Option<f64>) {
        let previous = self.previous;
        self.previous = position.filter(|p| p.is_finite() && *p >= 0.0);
        let jump = previous.zip(self.previous).map(|(old, new)| old - new);
        let rewind = jump.filter(|seconds| *seconds >= 0.25);
        if jump.is_some_and(|delta| !(-2.0..0.25).contains(&delta)) {
            self.low_since = None;
        }
        let Some((pos, buffered)) = self
            .previous
            .zip(cache.filter(|c| c.is_finite() && *c >= 0.0))
        else {
            self.low_since = None;
            return (false, rewind);
        };
        // Leave room for the normal rise and fall as whole HLS segments arrive.
        let threshold = if self.slowed {
            margin * 0.75
        } else {
            margin * 0.5
        };
        if buffered >= threshold {
            self.low_since = None;
        } else {
            self.low_since.get_or_insert(pos);
        }
        (
            self.low_since.is_some_and(|start| pos - start >= 4.0),
            rewind,
        )
    }
}

/// Where one step lands. A forward step that reaches the edge is its own case,
/// because the live edge has a different path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Target(f64),
    Edge,
}

/// The range a live seek may move inside, when it is sane and holds the
/// playhead. A range from another timeline, or one the playhead has left, is
/// no range, and the caller keeps its old behaviour.
pub fn window(
    range: Option<SeekableRange>,
    time_pos: Option<f64>,
    margin: f64,
) -> Option<SeekableRange> {
    let range = sane_range(range)?;
    let time_pos = time_pos.filter(|value| value.is_finite() && *value >= 0.0)?;
    let holds =
        time_pos >= range.start - tolerance(margin) && time_pos <= range.end + tolerance(margin);
    holds.then_some(range)
}

fn sane_range(range: Option<SeekableRange>) -> Option<SeekableRange> {
    let range = range?;
    (range.start.is_finite() && range.end.is_finite() && range.end > range.start).then_some(range)
}

/// The furthest position a seek may land inside the range. The margin stays
/// before the end so playback has a frame to play.
pub fn edge(range: SeekableRange, margin: f64) -> f64 {
    (range.end - margin).max(range.start)
}

/// Where a hold moves the playhead when it drifts too close to the buffered
/// end. A gap under the floor leaves no runway for the next segment, so the
/// hold returns the live delay margin instead. The floor is half the margin,
/// but never less than one second.
pub fn hold(
    proxied: bool,
    range: Option<SeekableRange>,
    time_pos: Option<f64>,
    margin: f64,
) -> Option<f64> {
    // The proxy appends segments in bursts. A low cache between appends
    // should let mpv buffer, since a seek would replay content.
    if proxied {
        return None;
    }
    let range = window(range, time_pos, margin)?;
    let time_pos = time_pos?;
    let gap = range.end - time_pos;
    let floor = (margin / 2.0).max(1.0);
    // Seeking to the first frame cannot restore a margin that hasn't loaded.
    if gap >= floor || range.end - range.start < margin {
        return None;
    }
    let target = edge(range, margin);
    (target < time_pos).then_some(target)
}

/// The pause a reload after the live file ends starts with, and whether the
/// pause hold ends there. mpv sets its own pause when keep-open reaches the
/// end of the file, so the reported pause is not the viewer's. Only a pause
/// the viewer owns stays; otherwise the reload plays on, including after a
/// catch-up seek that reached the end of the buffered range.
pub fn reload_pause(viewer_paused: bool) -> (bool, bool) {
    (viewer_paused, !viewer_paused)
}

/// Where one step of `delta` seconds lands, clamped to the range.
pub fn step(range: SeekableRange, position: f64, delta: f64, margin: f64) -> Step {
    let position = position.clamp(range.start, range.end);
    if delta > 0.0 {
        let target = position + delta;
        return if target >= edge(range, margin) {
            Step::Edge
        } else {
            Step::Target(target)
        };
    }
    Step::Target((position + delta).max(range.start))
}

/// Limit the rail to history both the proxy and mpv can seek through.
pub fn span(window_seconds: f64, range: SeekableRange) -> f64 {
    let cached = (range.end - range.start).max(0.0);
    if window_seconds.is_finite() && window_seconds > 0.0 {
        window_seconds.min(cached)
    } else {
        cached
    }
}

/// The position a click at `fraction` of the rail lands on, kept inside the
/// range and one margin before the edge. The span is the same one the handle
/// is drawn with, so a click lands where the pointer is.
pub fn position_at(range: SeekableRange, fraction: f32, span: f64, margin: f64) -> f64 {
    let fraction = f64::from(fraction.clamp(0.0, 1.0));
    (range.end - (1.0 - fraction) * span.max(0.0)).clamp(range.start, edge(range, margin))
}

/// Where the playhead sits on the rail, from 0 at the oldest point of the span
/// to 1 at the live edge. The edge is the anchor: the handle shows how far the
/// playhead is behind it inside a window of this length, so the window sliding
/// forward does not move the handle on its own.
pub fn fraction(range: SeekableRange, position: f64, span: f64) -> f32 {
    if span <= 0.0 {
        return 1.0;
    }
    (1.0 - (range.end - position) / span).clamp(0.0, 1.0) as f32
}

/// Whole seconds behind the live edge, or None when the viewer is at the edge
/// or mpv cannot report the position. A reported range wins; `duration` is the
/// fallback for a player that has only that.
pub fn delay(
    range: Option<SeekableRange>,
    duration: Option<f64>,
    time_pos: Option<f64>,
    margin: f64,
) -> Option<u32> {
    behind(range, duration, time_pos, margin).map(|gap| gap as u32)
}

/// The exact gap behind the live edge, when the viewer is rewound. A player at
/// the edge and a player with no timeline report none. The end is the one
/// `delay` uses: a reported range wins, `duration` is the fallback.
pub fn behind(
    range: Option<SeekableRange>,
    duration: Option<f64>,
    time_pos: Option<f64>,
    margin: f64,
) -> Option<f64> {
    let time_pos = time_pos.filter(|value| value.is_finite() && *value >= 0.0)?;
    let end = match window(range, Some(time_pos), margin) {
        Some(range) => range.end,
        None => duration.filter(|value| value.is_finite() && *value > 0.0)?,
    };
    let gap = end - time_pos;
    (gap >= tolerance(margin)).then_some(gap)
}

/// The position a jump to the live edge seeks to, or None when there is no
/// range to land inside.
pub fn target(range: Option<SeekableRange>, duration: Option<f64>, margin: f64) -> Option<f64> {
    match sane_range(range) {
        Some(range) => Some(edge(range, margin)),
        None => duration
            .filter(|value| value.is_finite())
            .and_then(|duration| (duration > margin).then_some(duration - margin)),
    }
}

/// The forward step a jump to live takes when the player reports no range to
/// seek inside: the gap the rewind control counted, less the margin, so the
/// step stops the margin before the edge instead of on the newest segment.
pub fn relative_jump(behind: f64, margin: f64) -> f64 {
    (behind - margin).max(0.0)
}

/// What a settle to the live edge does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Settle {
    /// The playhead already sits inside the reserve, so nothing moves.
    Stay,
    /// Seek to this position inside the range.
    Seek(f64),
    /// Step this far forward when the player reports no range.
    Step(f64),
    /// The player reports nothing to seek inside, so a reload is the only way.
    Reload,
}

/// Where a settle to live lands, and whether it fires at all.
///
/// A settle leaves the Live delay margin before the edge, the same place a
/// stream load starts. A playhead already inside the tolerance stays put.
pub fn settle(
    range: Option<SeekableRange>,
    duration: Option<f64>,
    time_pos: Option<f64>,
    behind: Option<f64>,
    margin: f64,
) -> Settle {
    let range = window(range, time_pos, margin);
    let duration = duration.filter(|value| value.is_finite() && *value > 0.0);
    if delay(range, duration, time_pos, margin).is_none() && behind.is_none() {
        // Measured, and the playhead is already at the edge.
        return if range.is_some()
            || (duration.is_some() && time_pos.is_some_and(|pos| pos.is_finite() && pos >= 0.0))
        {
            Settle::Stay
        } else {
            Settle::Reload
        };
    }
    match (target(range, duration, margin), behind) {
        (Some(target), _) => Settle::Seek(target),
        (None, Some(behind)) => Settle::Step(relative_jump(behind, margin)),
        (None, None) => Settle::Stay,
    }
}

/// What a quality switch does with the gap the viewer had. A window that
/// reaches back to it keeps the gap; one that does not starts at its oldest
/// point instead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resume {
    /// The gap fits inside the new window, so the seek lands this far before
    /// its edge.
    Kept(f64),
    /// The gap is older than the new window, so the seek lands on its start.
    Clamped(f64),
}

/// Where a quality switch puts the playhead once the new player reports its
/// window. The old gap is kept against the new edge; a window that cannot
/// reach that far back starts at its oldest point, and no window means no
/// seek.
pub fn resume(range: Option<SeekableRange>, behind: f64, margin: f64) -> Option<Resume> {
    let range = sane_range(range)?;
    let target = range.end - behind.max(margin);
    if target < range.start {
        Some(Resume::Clamped(range.start))
    } else {
        Some(Resume::Kept(target))
    }
}

/// The gap the live readout shows beside the playback state. It sits in a
/// fixed slot, so the button beside the readout stays put when the number
/// appears or clears.
pub fn time_gap(delay: Option<u32>) -> String {
    delay.map_or_else(String::new, |seconds| format!(" -{seconds}s"))
}

#[cfg(test)]
mod tests {
    use super::{
        Resume::{Clamped, Kept},
        Settle,
        Step::{self, Edge, Target},
        behind, delay, fraction, hold, position_at, relative_jump, reload_pause, resume, settle,
        span, step, target, time_gap, window,
    };
    use spectate_player::SeekableRange;

    /// The Normal choice's margin. Most of these cases describe the default.
    const MARGIN: f64 = 4.0;

    fn range(start: f64, end: f64) -> Option<SeekableRange> {
        Some(SeekableRange { start, end })
    }

    #[test]
    fn low_cache_needs_sustained_playback_and_recovers_without_seeking() {
        let mut buffer = super::LiveBuffer::default();
        for pos in [0., 1., 2., 2., 3.] {
            assert_eq!(buffer.sample(Some(pos), Some(1.), 4.), (false, None));
        }
        assert_eq!(buffer.sample(Some(4.), Some(1.), 4.), (true, None));
        buffer.slowed = true;
        assert_eq!(buffer.sample(Some(5.), Some(2.5), 4.), (true, None));
        assert_eq!(buffer.sample(Some(6.), Some(3.), 4.), (false, None));
    }

    #[test]
    fn a_break_disables_speed_changes_but_preserves_rewind_detection() {
        let mut buffer = super::LiveBuffer::default();
        for second in 0..=4 {
            buffer.sample(Some(second as f64), Some(1.), 4.);
        }
        buffer.slowed = true;
        assert_eq!(buffer.sample(Some(5.), None, 4.), (false, None));
        buffer.slowed = false;
        assert_eq!(buffer.sample(Some(4.25), Some(1.), 4.), (false, Some(0.75)));
    }

    #[test]
    fn a_rewind_or_missing_position_resets_the_buffer_sample() {
        let mut buffer = super::LiveBuffer::default();
        buffer.sample(Some(10.), Some(1.), 4.);
        assert_eq!(buffer.sample(Some(9.5), Some(1.), 4.), (false, Some(0.5)));
        assert_eq!(buffer.sample(None, None, 4.), (false, None));
        assert_eq!(buffer.sample(Some(1.), Some(1.), 4.), (false, None));
        assert_eq!(buffer.sample(Some(20.), Some(1.), 4.), (false, None));
    }

    #[test]
    fn startup_does_not_replay_the_first_segment_while_the_buffer_fills() {
        assert_eq!(
            hold(false, range(0.0, 1.966667), Some(0.566667), MARGIN),
            None
        );
        assert_eq!(hold(false, range(0.0, 5.966667), Some(3.0), 8.0), None);
    }

    #[test]
    fn the_rail_only_covers_seekable_history() {
        let cached = range(160.0, 220.0).unwrap();
        let rail = span(180.0, cached);
        assert_eq!(position_at(cached, 0.5, rail, MARGIN), 190.0);
        assert_eq!(fraction(cached, 160.0, rail), 0.0);
        assert_eq!(span(30.0, cached), 30.0);
    }

    #[test]
    fn a_missing_range_has_no_delay() {
        assert_eq!(delay(None, None, Some(10.0), MARGIN), None);
        assert_eq!(delay(None, Some(30.0), None, MARGIN), None);
        assert_eq!(delay(None, None, None, MARGIN), None);
        assert_eq!(delay(None, Some(0.0), Some(0.0), MARGIN), None);
        assert_eq!(delay(None, Some(-5.0), Some(1.0), MARGIN), None);
    }

    #[test]
    fn a_gap_near_the_margin_reads_as_the_edge() {
        assert_eq!(delay(None, Some(30.0), Some(30.0), MARGIN), None);
        assert_eq!(delay(None, Some(30.0), Some(25.1), MARGIN), None);
        assert_eq!(delay(None, Some(30.0), Some(25.0), MARGIN), Some(5));
        assert_eq!(delay(None, Some(30.0), Some(20.0), MARGIN), Some(10));
    }

    #[test]
    fn a_fractional_gap_floors() {
        assert_eq!(delay(None, Some(30.0), Some(20.3), MARGIN), Some(9));
        assert_eq!(delay(None, Some(30.0), Some(20.0), MARGIN), Some(10));
    }

    #[test]
    fn a_playhead_past_the_end_reads_as_the_edge() {
        assert_eq!(delay(None, Some(30.0), Some(31.0), MARGIN), None);
    }

    #[test]
    fn a_value_that_is_not_a_number_has_no_delay() {
        assert_eq!(delay(None, Some(f64::NAN), Some(1.0), MARGIN), None);
        assert_eq!(delay(None, Some(30.0), Some(f64::NAN), MARGIN), None);
        assert_eq!(delay(None, Some(f64::INFINITY), Some(1.0), MARGIN), None);
        assert_eq!(delay(None, Some(30.0), Some(f64::INFINITY), MARGIN), None);
    }

    #[test]
    fn a_range_without_room_has_no_target() {
        assert_eq!(target(None, None, MARGIN), None);
        assert_eq!(target(None, Some(MARGIN), MARGIN), None);
        assert_eq!(target(None, Some(0.5), MARGIN), None);
        assert_eq!(target(None, Some(f64::NAN), MARGIN), None);
        assert_eq!(target(None, Some(f64::INFINITY), MARGIN), None);
        assert_eq!(target(range(10.0, 10.0), None, MARGIN), None);
    }

    #[test]
    fn the_target_sits_two_segments_before_the_end() {
        assert_eq!(target(None, Some(120.0), MARGIN), Some(116.0));
        assert_eq!(target(range(40.0, 220.0), None, MARGIN), Some(216.0));
        assert!(target(None, Some(120.0), MARGIN).is_some_and(f64::is_finite));
    }

    #[test]
    fn a_smaller_margin_moves_the_target_and_tightens_the_tolerance() {
        assert_eq!(target(None, Some(120.0), 2.0), Some(118.0));
        assert_eq!(target(None, Some(120.0), 8.0), Some(112.0));
        // A 3 s gap is behind a 2 s margin but inside the 4 s tolerance.
        assert_eq!(delay(None, Some(30.0), Some(27.0), 2.0), Some(3));
        assert_eq!(delay(None, Some(30.0), Some(27.0), 4.0), None);
    }

    #[test]
    fn a_jump_leaves_the_margin_instead_of_the_last_frame() {
        let duration = Some(120.0);
        let landing = target(None, duration, MARGIN).expect("a seekable range");

        assert_eq!(
            delay(None, duration, Some(landing), MARGIN),
            None,
            "a jump to the target must read as the edge, not as a rewind"
        );
        assert_eq!(
            delay(None, duration, Some(landing - 10.0), MARGIN),
            Some(14),
            "a deliberate rewind still shows its delay"
        );
    }

    #[test]
    fn a_pause_moves_a_fresh_edge_load_behind() {
        // A load lands on the margin, so the gap is under the tolerance and
        // the control reads as at the edge.
        assert_eq!(delay(None, Some(30.0), Some(26.0), MARGIN), None);
        // The same load after a 20 second pause: the playhead held still while
        // the seekable end grew.
        assert_eq!(delay(None, Some(30.0), Some(8.0), MARGIN), Some(22));
    }

    #[test]
    fn a_reported_range_measures_the_delay() {
        // The range wins over duration, which on live only names its end.
        assert_eq!(
            delay(range(40.0, 220.0), Some(15.0), Some(200.0), MARGIN),
            Some(20)
        );
        assert_eq!(delay(range(0.0, 30.0), None, Some(10.0), MARGIN), Some(20));
        // A range the playhead has left is stale, so duration takes over.
        assert_eq!(
            delay(range(40.0, 220.0), Some(50.0), Some(10.0), MARGIN),
            Some(40)
        );
    }

    #[test]
    fn a_window_has_to_be_sane_and_hold_the_playhead() {
        assert_eq!(window(None, Some(10.0), MARGIN), None);
        assert_eq!(window(range(40.0, 220.0), None, MARGIN), None);
        assert_eq!(
            window(range(40.0, 220.0), Some(100.0), MARGIN),
            range(40.0, 220.0)
        );
        assert_eq!(window(range(40.0, 220.0), Some(30.0), MARGIN), None);
        assert_eq!(window(range(40.0, 220.0), Some(500.0), MARGIN), None);
        assert_eq!(window(range(220.0, 40.0), Some(100.0), MARGIN), None);
        assert_eq!(window(range(40.0, f64::NAN), Some(100.0), MARGIN), None);
    }

    #[test]
    fn a_step_past_the_window_clamps() {
        let window = range(40.0, 220.0).expect("a range");
        assert_eq!(step(window, 45.0, -10.0, MARGIN), Target(40.0));
        assert_eq!(step(window, 0.0, -10.0, MARGIN), Target(40.0));
    }

    #[test]
    fn a_step_to_the_edge_reads_zero() {
        let window = range(0.0, 30.0).expect("a range");
        assert_eq!(step(window, 25.0, 10.0, MARGIN), Edge);
        assert_eq!(delay(range(0.0, 30.0), None, Some(29.0), MARGIN), None);
        assert_eq!(time_gap(None), "");
    }

    #[test]
    fn a_forward_step_stops_at_the_edge() {
        let window = range(0.0, 30.0).expect("a range");
        assert_eq!(step(window, 5.0, 10.0, MARGIN), Target(15.0));
        assert_eq!(step(window, 20.0, 10.0, MARGIN), Edge);
        assert_eq!(step(window, 29.0, 10.0, MARGIN), Edge);
    }

    #[test]
    fn the_rail_maps_a_click_into_the_window() {
        let window = range(40.0, 220.0).expect("a range");
        let rail = span(0.0, window);
        assert_eq!(position_at(window, 0.0, rail, MARGIN), 40.0);
        assert_eq!(position_at(window, 0.5, rail, MARGIN), 130.0);
        assert_eq!(position_at(window, 1.0, rail, MARGIN), 216.0);
        assert_eq!(position_at(window, 2.0, rail, MARGIN), 216.0);
        assert_eq!(fraction(window, 130.0, rail), 0.5);
        assert_eq!(fraction(window, 40.0, rail), 0.0);
        assert_eq!(fraction(window, 400.0, rail), 1.0);
    }

    #[test]
    fn the_labels_carry_the_measured_gap() {
        assert_eq!(time_gap(Some(12)), " -12s");
        // A player with no range keeps the label the press count gives it.
        assert_eq!(time_gap(Some(30)), " -30s");
    }

    #[test]
    fn a_missing_range_keeps_the_old_relative_step() {
        // No window means no measured position, so the caller falls back to
        // the press count in live_seek_target.
        assert_eq!(window(None, Some(20.0), MARGIN), None);
        assert_eq!(delay(None, Some(30.0), Some(20.0), MARGIN), Some(10));
    }

    #[test]
    fn a_gap_behind_the_edge_is_measured() {
        assert_eq!(
            behind(range(40.0, 220.0), None, Some(160.0), MARGIN),
            Some(60.0)
        );
        assert_eq!(behind(None, Some(30.0), Some(0.0), MARGIN), Some(30.0));
        assert_eq!(
            behind(range(40.0, 220.0), Some(50.0), Some(219.0), MARGIN),
            None
        );
        assert_eq!(behind(None, None, Some(5.0), MARGIN), None);
    }

    #[test]
    fn a_rewind_inside_the_new_window_is_kept() {
        for margin in [2.0, 4.0, 8.0] {
            let gap = behind(range(40.0, 220.0), None, Some(160.0), margin).unwrap();
            assert_eq!(resume(range(0.0, 90.0), gap, margin), Some(Kept(30.0)));
            assert_eq!(resume(range(0.0, 60.0), gap, margin), Some(Kept(0.0)));
        }
    }

    #[test]
    fn a_jump_ignores_a_range_from_another_timeline() {
        let stale = range(400.0, 580.0);
        assert_eq!(
            settle(stale, Some(50.0), Some(10.0), None, MARGIN),
            Settle::Seek(46.0)
        );
        assert_eq!(
            settle(stale, None, Some(10.0), Some(15.0), MARGIN),
            Settle::Step(11.0)
        );
    }

    #[test]
    fn a_rewind_past_the_oldest_point_clamps() {
        assert_eq!(resume(range(0.0, 30.0), 60.0, MARGIN), Some(Clamped(0.0)));
        assert_eq!(
            resume(range(40.0, 220.0), 300.0, MARGIN),
            Some(Clamped(40.0))
        );
    }

    #[test]
    fn a_player_without_a_window_does_not_seek() {
        assert_eq!(resume(None, 60.0, MARGIN), None);
        assert_eq!(resume(range(10.0, 10.0), 60.0, MARGIN), None);
    }

    /// A catch-up seek that reaches the end of the buffered range reloads
    /// playing. mpv's keep-open pause is not the viewer's, so it does not
    /// keep the next load stopped; a viewer pause does survive.
    #[test]
    fn a_catch_up_that_ends_the_file_reloads_playing_unless_the_viewer_paused() {
        assert_eq!(reload_pause(false), (false, true));
        assert_eq!(reload_pause(true), (true, false));
    }

    #[test]
    fn every_step_variant_is_covered() {
        let window = range(0.0, 30.0).expect("a range");
        assert!(matches!(step(window, 0.0, -10.0, MARGIN), Step::Target(_)));
        assert!(matches!(step(window, 25.0, 10.0, MARGIN), Step::Edge));
    }

    /// The rail stands for the DVR window, not for the range, so a segment
    /// arriving does not slide the handle backwards.
    #[test]
    fn a_new_segment_does_not_move_the_handle() {
        let rail = span(180.0, range(40.0, 220.0).expect("a range"));
        assert_eq!(rail, 180.0);
        // A stream without a reported window uses the range it has.
        assert_eq!(span(0.0, range(40.0, 220.0).expect("a range")), 180.0);
        assert_eq!(span(f64::NAN, range(0.0, 60.0).expect("a range")), 60.0);

        // The playhead sits 30 s behind an edge that has moved on by 20 s.
        let before = range(40.0, 220.0).expect("a range");
        let after = range(60.0, 240.0).expect("a range");
        assert_eq!(fraction(after, 210.0, rail), fraction(before, 190.0, rail));
        // The round trip through the handle's f32 fraction lands on the same
        // second within a rounding error.
        let shown = fraction(after, 210.0, rail);
        assert!((position_at(after, shown, rail, MARGIN) - 210.0).abs() < 0.01);
    }

    /// A press owns the handle and the span it maps through until the release.
    /// The same fraction is the same place while the window slides under it.
    #[test]
    fn a_held_press_does_not_move_when_the_window_slides() {
        let at_press = range(40.0, 220.0).expect("a range");
        let rail = span(180.0, at_press);
        let held = 0.5;
        let target = position_at(at_press, held, rail, MARGIN);
        assert_eq!(target, 130.0);

        // 20 s of segments arrive while the pointer is still down. The held
        // fraction is still the middle of the rail, so the handle has not
        // moved, and the release lands the same distance behind the edge.
        let later = range(60.0, 240.0).expect("a range");
        let landed = position_at(later, held, rail, MARGIN);
        assert_eq!(landed, 150.0);
        assert_eq!(later.end - landed, at_press.end - target);
    }

    /// The jump carries the whole choice: a counted gap with no range must not
    /// step onto the newest segment.
    #[test]
    fn a_jump_without_a_range_stops_the_margin_before_the_edge() {
        assert_eq!(relative_jump(30.0, 2.0), 28.0);
        assert_eq!(relative_jump(30.0, 4.0), 26.0);
        assert_eq!(relative_jump(30.0, 8.0), 22.0);
        assert_eq!(relative_jump(0.0, 4.0), 0.0);
        assert_eq!(relative_jump(3.0, 4.0), 0.0);
    }

    /// The control keeps its second part, empty or not, so the button cannot
    /// change width when the gap appears.
    #[test]
    fn the_control_keeps_its_slot_without_a_gap() {
        assert_eq!(time_gap(None), "");
        assert_eq!(time_gap(Some(4)), " -4s");
    }

    /// Twitch serves 2 s segments, so the range end moves in 2 s steps and can
    /// arrive late. A playhead sitting just inside the edge must still read as
    /// at the edge, not as a rewind, or the control would offer a jump the
    /// viewer does not need.
    #[test]
    fn a_late_segment_at_the_edge_is_not_a_rewind() {
        assert_eq!(delay(range(0.0, 30.0), None, Some(28.0), 2.0), None);
        assert_eq!(delay(range(0.0, 32.0), None, Some(30.0), 2.0), None);
        // A day of steps later, the same reading still holds.
        assert_eq!(delay(range(600.0, 626.0), None, Some(624.0), 2.0), None);
        // A deliberate rewind is still measured.
        assert_eq!(delay(range(0.0, 32.0), None, Some(20.0), 2.0), Some(12));
    }

    /// A catch-up from the DVR window is the viewer's own position. The
    /// measured gap reports it and no jump target pulls the playhead forward
    /// on its own.
    #[test]
    fn a_catch_up_from_the_dvr_window_is_left_alone() {
        let window = range(0.0, 120.0).expect("a range");
        assert_eq!(delay(Some(window), None, Some(60.0), 4.0), Some(60));
        assert_eq!(behind(Some(window), None, Some(60.0), 4.0), Some(60.0));
        // The target is a function of the range and the margin only, so a
        // rewound playhead changes nothing until a control asks for it.
        assert_eq!(target(Some(window), None, 4.0), Some(116.0));
    }

    /// A settle leaves the choice's margin before the end, the same landing a
    /// stream load starts with, for each of the three choices.
    #[test]
    fn a_settle_leaves_the_live_delay_margin() {
        let window = range(0.0, 120.0);
        for (margin, landing) in [(2.0, 118.0), (4.0, 116.0), (8.0, 112.0)] {
            assert_eq!(
                settle(window, None, Some(60.0), None, margin),
                Settle::Seek(landing)
            );
            assert_eq!(
                settle(window, None, Some(60.0), None, margin),
                Settle::Seek(target(window, None, margin).expect("a target"))
            );
        }
    }

    /// A player inside the tolerance has room, so no correction fires.
    #[test]
    fn a_player_with_room_does_not_settle_again() {
        assert_eq!(
            settle(range(0.0, 120.0), None, Some(119.0), None, 4.0),
            Settle::Stay
        );
        assert_eq!(
            settle(None, Some(120.0), Some(119.0), None, 4.0),
            Settle::Stay
        );
    }

    /// The counted gap carries the margin, and a player with nothing to seek
    /// inside reloads.
    #[test]
    fn a_counted_gap_steps_back_by_the_margin() {
        assert_eq!(
            settle(None, None, Some(10.0), Some(30.0), 4.0),
            Settle::Step(26.0)
        );
        assert_eq!(settle(None, None, None, None, 4.0), Settle::Reload);
    }

    /// A player that reports only a duration settles on the margin too.
    #[test]
    fn a_duration_only_player_settles_on_the_margin() {
        assert_eq!(
            settle(None, Some(120.0), Some(60.0), None, 4.0),
            Settle::Seek(116.0)
        );
    }

    /// The hold leaves the margin when the playhead is inside the floor, and
    /// does nothing once it has room. The landing still reads as the edge.
    #[test]
    fn a_playhead_inside_the_hold_floor_moves_back_to_the_margin() {
        let window = range(0.0, 120.0);
        for (margin, floor) in [(2.0, 1.0), (4.0, 2.0), (8.0, 4.0)] {
            let position = Some(120.0 - floor + 0.1);
            assert_eq!(hold(true, window, position, margin), None);
            let landing = hold(false, window, position, margin);
            assert_eq!(landing, Some(120.0 - margin));
            assert_eq!(hold(false, window, Some(120.0 - floor), margin), None);
            assert_eq!(hold(false, window, Some(120.0 - floor - 1.0), margin), None);
            let landing = landing.expect("a hold target");
            assert_eq!(delay(window, None, Some(landing), margin), None);
        }
        // The floor stays at one second even when half the margin is smaller.
        assert_eq!(hold(false, window, Some(119.5), 1.0), Some(119.0));
        assert_eq!(hold(false, window, Some(119.0), 1.0), None);
        // A range too short to hold a margin behind the end has no target.
        assert_eq!(hold(false, range(0.0, 1.0), Some(0.0), MARGIN), None);
        assert_eq!(hold(false, range(0.0, 5.0), Some(0.0), MARGIN), None);
    }

    /// A missing range or playhead gives the hold nothing to measure, and a
    /// range the playhead has left is stale.
    #[test]
    fn a_hold_needs_a_live_window_and_playhead() {
        assert_eq!(hold(false, None, Some(10.0), MARGIN), None);
        assert_eq!(hold(false, range(0.0, 30.0), None, MARGIN), None);
        assert_eq!(hold(false, range(0.0, 30.0), Some(f64::NAN), MARGIN), None);
        assert_eq!(
            hold(false, range(0.0, 30.0), Some(f64::INFINITY), MARGIN),
            None
        );
        assert_eq!(hold(false, range(0.0, 30.0), Some(-1.0), MARGIN), None);
        assert_eq!(hold(false, range(40.0, 220.0), Some(10.0), MARGIN), None);
    }

    /// A jump to live lands the choice's margin before the edge, for each of
    /// the three choices, and the landing reads as the edge.
    #[test]
    fn a_jump_lands_the_margin_before_the_end() {
        let window = range(0.0, 120.0);
        assert_eq!(target(window, None, 2.0), Some(118.0));
        assert_eq!(target(window, None, 4.0), Some(116.0));
        assert_eq!(target(window, None, 8.0), Some(112.0));
        for margin in [2.0, 4.0, 8.0] {
            let landing = target(window, None, margin).expect("a target");
            assert_eq!(
                settle(window, None, Some(60.0), None, margin),
                Settle::Seek(landing)
            );
            assert_eq!(delay(window, None, Some(landing), margin), None);
        }
    }
}
