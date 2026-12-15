//! Adaptive rendition choice for live playback.
//!
//! mpv reports frame drops as cumulative counters. This turns the difference
//! between samples into one decision per measured window: a struggling decoder
//! loses one rendition instead of stuttering, and a recovered stream gets it
//! back. Every rule is a function of the samples fed in, so a recorded series
//! tests the step down, the cooldown, and the resume without playback.

use std::time::Duration;

/// One measurement window. Long enough that a single bad second is not a
/// trend, short enough that the viewer is not left stuttering.
pub const ASSESS: Duration = Duration::from_secs(10);
/// Dropped frames per second that count as a struggling decoder. A 60 fps
/// stream reaches this only while it is visibly stuttering.
pub const STEP_DOWN_PER_SECOND: f64 = 2.0;
/// At or below this rate the stream counts as healthy again.
pub const STEP_UP_PER_SECOND: f64 = 0.2;
/// Drops right after a load belong to the load, not to the stream.
pub const WARMUP: Duration = Duration::from_secs(6);
/// No second step in either direction this soon after one, so the previous
/// step has time to show whether it helped. This is what stops a step from
/// oscillating.
pub const COOLDOWN: Duration = Duration::from_secs(30);
/// Clean playback needed before stepping back up. Several assess windows, so a
/// brief recovery is not enough to climb again.
pub const STEP_UP_STABLE: Duration = Duration::from_secs(60);
/// A gap this long between samples is not playback, so it measures nothing: a
/// pause, a sleeping machine, or a stalled poll loop.
pub const MAX_GAP: Duration = Duration::from_secs(5);
/// A picture that has not moved for this long counts as stalled. The player
/// counts a stream as stopped after ten seconds without progress, so this
/// must stay shorter to step down before recovery reconnects.
pub const STALL: Duration = Duration::from_secs(6);

/// A rendition step the app should take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Down,
    Up,
}

/// Why a step was taken. Drops covers a step up as well as a step down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    Drops,
    Stall,
}

/// What the player and the viewer allow right now.
#[derive(Debug, Clone, Copy, Default)]
pub struct Limits {
    /// The viewer picked the quality by hand. No step in either direction.
    pub pinned: bool,
    /// Already at the lowest rendition.
    pub at_floor: bool,
    /// Already at the rendition this playback started on, so there is nothing
    /// to climb back to.
    pub at_ceiling: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AdaptiveQuality {
    /// When the current sample series began. The warmup is measured from here.
    started: Option<Duration>,
    /// The previous sample, and the counter it carried.
    last: Option<(Duration, u64)>,
    /// Drops and time accumulated towards the current window.
    window_drops: u64,
    window_span: Duration,
    /// Clean time accumulated towards a step up.
    clean: Duration,
    cooldown_until: Duration,
    /// The last playhead position and how long it has held still.
    last_pos: Option<f64>,
    pos_since: Duration,
}

impl AdaptiveQuality {
    /// Drop every sample and cooldown. Called for a new playback or a quality
    /// the viewer picked; an automatic step keeps the cooldown.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Start a clean measurement window for a new file. A load drops frames on
    /// its own, so the window, the warmup, and the clean streak begin again.
    /// The cooldown from an earlier step keeps running, and the pin and the
    /// ceiling are the view's, so a reload never clears them.
    pub fn reload(&mut self) {
        self.started = None;
        self.last = None;
        self.window_drops = 0;
        self.window_span = Duration::ZERO;
        self.clean = Duration::ZERO;
        self.last_pos = None;
        self.pos_since = Duration::ZERO;
    }

    /// A pause freezes the playhead on purpose, so it is not a stalled
    /// picture. Clear the stall clock; the next sample anchors it again.
    pub fn pause(&mut self) {
        self.anchor_position(None);
    }

    /// Feed one reading of the summed drop counters and the playhead position.
    /// `now` is monotonic, such as the process clock, and must not repeat.
    pub fn sample(
        &mut self,
        now: Duration,
        dropped: u64,
        position: Option<f64>,
        limits: Limits,
    ) -> Option<(Step, Cause)> {
        let started = *self.started.get_or_insert(now);
        if now < started {
            // The clock went backwards with playback. Start over rather than
            // measuring a negative span.
            self.reset();
            self.started = Some(now);
            return None;
        }

        let Some((last_at, last_dropped)) = self.last else {
            self.last = Some((now, dropped));
            self.anchor_position(position);
            return None;
        };
        if now <= last_at {
            return None;
        }
        self.last = Some((now, dropped));

        // mpv restarts its counters with a new file. A lower total is a reload,
        // not a burst of drops.
        if dropped < last_dropped {
            self.window_drops = 0;
            self.window_span = Duration::ZERO;
            self.anchor_position(position);
            return None;
        }
        // A pause is not clean playback, and a long gap spans time nobody
        // watched. Drop the window rather than credit the gap.
        if now - last_at > MAX_GAP {
            self.window_drops = 0;
            self.window_span = Duration::ZERO;
            self.anchor_position(position);
            return None;
        }

        self.track_position(now - last_at, position);
        // A load or a rendition switch drops frames on its own.
        if now <= started + WARMUP {
            return None;
        }
        // A frozen picture has no new drops to measure, so it steps down
        // before the recovery limit reconnects the stream.
        if self.pos_since >= STALL {
            self.clean = Duration::ZERO;
            self.window_drops = 0;
            self.window_span = Duration::ZERO;
            if limits.pinned || limits.at_floor || now < self.cooldown_until {
                return None;
            }
            self.cooldown_until = now + COOLDOWN;
            return Some((Step::Down, Cause::Stall));
        }

        self.window_drops += dropped - last_dropped;
        self.window_span += now - last_at;
        if self.window_span < ASSESS {
            return None;
        }

        let span = self.window_span;
        let rate = self.window_drops as f64 / span.as_secs_f64();
        self.window_drops = 0;
        self.window_span = Duration::ZERO;

        if rate >= STEP_DOWN_PER_SECOND {
            self.clean = Duration::ZERO;
            if limits.pinned || limits.at_floor || now < self.cooldown_until {
                return None;
            }
            self.cooldown_until = now + COOLDOWN;
            return Some((Step::Down, Cause::Drops));
        }

        if rate > STEP_UP_PER_SECOND {
            // Between the two rates the stream is neither stuttering nor
            // clean. Hold where it is and let the next window decide.
            self.clean = Duration::ZERO;
            return None;
        }

        if limits.pinned || limits.at_ceiling {
            return None;
        }
        self.clean += span;
        if self.clean < STEP_UP_STABLE || now < self.cooldown_until {
            return None;
        }
        self.cooldown_until = now + COOLDOWN;
        self.clean = Duration::ZERO;
        Some((Step::Up, Cause::Drops))
    }

    /// Start the stall clock from this reading, or clear it when the player
    /// reports no usable position.
    fn anchor_position(&mut self, position: Option<f64>) {
        self.last_pos = valid_position(position);
        self.pos_since = Duration::ZERO;
    }

    /// Add one sample's elapsed time to the stall clock while the position
    /// stands still, and restart the clock on any change.
    fn track_position(&mut self, elapsed: Duration, position: Option<f64>) {
        let Some(position) = valid_position(position) else {
            self.last_pos = None;
            self.pos_since = Duration::ZERO;
            return;
        };
        if self.last_pos.is_some_and(|last| last == position) {
            self.pos_since += elapsed;
        } else {
            self.last_pos = Some(position);
            self.pos_since = Duration::ZERO;
        }
    }
}

fn valid_position(position: Option<f64>) -> Option<f64> {
    position.filter(|value| value.is_finite() && *value >= 0.0)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        ASSESS, AdaptiveQuality, COOLDOWN, Cause, Limits, STALL, STEP_UP_STABLE, Step, WARMUP,
    };

    /// Feeds one sample per second, near the cadence the app polls at.
    struct Runner {
        engine: AdaptiveQuality,
        now: Duration,
        dropped: u64,
        position: f64,
    }

    impl Runner {
        fn new() -> Self {
            Self {
                engine: AdaptiveQuality::default(),
                now: Duration::ZERO,
                dropped: 0,
                position: 0.0,
            }
        }

        /// Add `seconds` of constant-rate samples and return each step with
        /// the time it was taken. The position advances each second, so these
        /// samples describe a moving picture unless a test freezes it.
        fn feed(
            &mut self,
            seconds: u64,
            per_second: u64,
            limits: Limits,
        ) -> Vec<(Duration, Step, Cause)> {
            let mut steps = Vec::new();

            for _ in 0..seconds {
                self.now += Duration::from_secs(1);
                self.dropped += per_second;
                self.position += 1.0;
                if let Some((step, cause)) =
                    self.engine
                        .sample(self.now, self.dropped, Some(self.position), limits)
                {
                    steps.push((self.now, step, cause));
                }
            }

            steps
        }

        /// Feed samples at one fixed position, for a frozen picture.
        fn feed_fixed(
            &mut self,
            seconds: u64,
            per_second: u64,
            position: f64,
            limits: Limits,
        ) -> Vec<(Duration, Step, Cause)> {
            let mut steps = Vec::new();

            for _ in 0..seconds {
                self.now += Duration::from_secs(1);
                self.dropped += per_second;
                if let Some((step, cause)) =
                    self.engine
                        .sample(self.now, self.dropped, Some(position), limits)
                {
                    steps.push((self.now, step, cause));
                }
            }

            steps
        }

        /// mpv restarted its counters with a new file.
        fn reload(&mut self, dropped: u64) {
            self.dropped = dropped;
        }
    }

    #[test]
    fn a_bad_window_steps_down_once() {
        let mut runner = Runner::new();

        let steps = runner.feed(40, 20, Limits::default());

        assert_eq!(steps.len(), 1, "expected one step: {steps:?}");
        assert_eq!(steps[0].1, Step::Down);
        assert!(
            steps[0].0 >= WARMUP + ASSESS,
            "stepped before a full window was measured"
        );
    }

    #[test]
    fn a_step_down_waits_out_the_cooldown() {
        let mut runner = Runner::new();
        let first = runner.feed(40, 20, Limits::default());
        assert_eq!(first.len(), 1, "{first:?}");
        let stepped_at = first[0].0;

        let rest = runner.feed(60, 20, Limits::default());

        assert!(
            rest.iter().all(|(at, _, _)| *at >= stepped_at + COOLDOWN),
            "a second step came before the cooldown: {rest:?}"
        );
        assert!(
            rest.iter().all(|(_, step, _)| *step == Step::Down),
            "a stream this bad must not step up: {rest:?}"
        );
    }

    #[test]
    fn a_flapping_stream_never_climbs_back() {
        let mut runner = Runner::new();
        let mut steps = Vec::new();

        // Ten bad seconds, ten clean seconds, for three minutes.
        for _ in 0..9 {
            steps.extend(runner.feed(10, 20, Limits::default()));
            steps.extend(runner.feed(10, 0, Limits::default()));
        }

        assert!(
            steps.iter().all(|(_, step, _)| *step == Step::Down),
            "flapping climbed back: {steps:?}"
        );
        for pair in steps.windows(2) {
            assert!(
                pair[1].0 >= pair[0].0 + COOLDOWN,
                "two steps inside one cooldown: {steps:?}"
            );
        }
    }

    #[test]
    fn a_borderline_stream_holds_its_rendition() {
        let mut runner = Runner::new();

        // One drop per second: above the healthy rate, below the step-down
        // rate. Neither stepping nor flapping.
        let steps = runner.feed(600, 1, Limits::default());

        assert!(steps.is_empty(), "a borderline stream stepped: {steps:?}");
    }

    #[test]
    fn a_clean_minute_resumes_the_rendition() {
        let mut runner = Runner::new();
        let down = runner.feed(20, 20, Limits::default());
        assert_eq!(down.len(), 1, "{down:?}");
        let stepped_down_at = down[0].0;

        let up = runner.feed(120, 0, Limits::default());

        assert_eq!(up.len(), 1, "expected exactly one step up: {up:?}");
        assert_eq!(up[0].1, Step::Up);
        assert!(
            up[0].0 >= stepped_down_at + COOLDOWN,
            "stepped up during the cooldown"
        );
        assert!(
            up[0].0 >= stepped_down_at + STEP_UP_STABLE - ASSESS,
            "stepped up before the stream had been clean long enough"
        );
    }

    #[test]
    fn a_clean_stream_at_the_top_never_steps() {
        let top = Limits {
            at_ceiling: true,
            ..Limits::default()
        };
        let mut runner = Runner::new();

        let steps = runner.feed(300, 0, top);

        assert!(steps.is_empty(), "{steps:?}");
    }

    #[test]
    fn a_pinned_quality_is_never_overridden() {
        let pinned = Limits {
            pinned: true,
            ..Limits::default()
        };
        let mut runner = Runner::new();

        let down = runner.feed(120, 40, pinned);
        let up = runner.feed(300, 0, pinned);

        assert!(
            down.is_empty(),
            "a hand-picked quality was stepped: {down:?}"
        );
        assert!(up.is_empty(), "a hand-picked quality was stepped: {up:?}");
    }

    #[test]
    fn the_floor_and_the_ceiling_are_respected() {
        let floor = Limits {
            at_floor: true,
            ..Limits::default()
        };
        let ceiling = Limits {
            at_ceiling: true,
            ..Limits::default()
        };

        let mut bottom = Runner::new();
        assert!(bottom.feed(120, 40, floor).is_empty());

        let mut top = Runner::new();
        assert!(top.feed(300, 0, ceiling).is_empty());
    }

    #[test]
    fn a_restarted_counter_is_not_a_drop_burst() {
        let mut runner = Runner::new();
        runner.feed(20, 20, Limits::default());
        let before = runner.dropped;
        assert!(before > 0);

        // A reload resets the totals to nearly nothing.
        runner.reload(3);
        let steps = runner.feed(40, 0, Limits::default());

        assert!(
            steps.is_empty(),
            "a counter restart read as drops: {steps:?}"
        );
    }

    #[test]
    fn the_warmup_ignores_the_load() {
        let mut runner = Runner::new();

        // Six seconds at 200 drops per second, then a healthy stream.
        let load = runner.feed(6, 200, Limits::default());
        let after = runner.feed(60, 0, Limits::default());

        assert!(load.is_empty(), "{load:?}");
        assert!(
            after.is_empty(),
            "the load's drops caused a step: {after:?}"
        );
    }

    #[test]
    fn a_load_does_not_step_again_after_a_step() {
        let mut runner = Runner::new();
        let first = runner.feed(17, 20, Limits::default());
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].1, Step::Down);

        // The step reloads the rendition, and the new one plays clean until
        // the cooldown is over.
        runner.reload(0);
        runner.engine.reload();
        runner.feed(30, 0, Limits::default());

        // A rendition loads at the end of the cooldown. The load drops 200
        // frames a second of its own, and no cooldown covers it now.
        runner.reload(0);
        runner.engine.reload();
        let load = runner.feed(6, 200, Limits::default());
        let after = runner.feed(120, 0, Limits::default());

        let steps: Vec<_> = load.iter().chain(after.iter()).collect();
        assert_eq!(
            steps
                .iter()
                .filter(|(_, step, _)| *step == Step::Down)
                .count(),
            0,
            "the load's drops caused a second step: {steps:?}"
        );
    }

    #[test]
    fn a_reload_keeps_the_cooldown() {
        let mut runner = Runner::new();
        let first = runner.feed(17, 20, Limits::default());
        assert_eq!(first.len(), 1, "{first:?}");
        let stepped_at = first[0].0;

        // The step reloads the rendition, which stutters as soon as its warmup
        // ends, still inside the cooldown from the step.
        runner.reload(0);
        runner.engine.reload();
        let inside = runner.feed(20, 20, Limits::default());

        assert!(
            inside.is_empty(),
            "the reload lifted the cooldown: {inside:?}"
        );
        assert!(runner.now < stepped_at + COOLDOWN);

        // The cooldown keeps its own deadline: the next step waits it out.
        let after = runner.feed(COOLDOWN.as_secs(), 20, Limits::default());
        let next = after.first().copied();
        assert!(
            next.is_some_and(|(at, step, _)| at >= stepped_at + COOLDOWN && step == Step::Down),
            "the reload moved the cooldown: {after:?}"
        );
    }

    #[test]
    fn a_pause_is_not_clean_time() {
        let mut runner = Runner::new();
        let down = runner.feed(40, 20, Limits::default());
        assert_eq!(down.len(), 1, "{down:?}");

        // Paused for five minutes: the counters do not move.
        runner.now += Duration::from_secs(300);
        assert_eq!(
            runner.engine.sample(
                runner.now,
                runner.dropped,
                Some(runner.position),
                Limits::default(),
            ),
            None
        );

        let after = runner.feed(10, 0, Limits::default());
        assert!(after.is_empty(), "a pause counted as recovery: {after:?}");
    }

    #[test]
    fn a_reset_starts_a_fresh_series() {
        let mut runner = Runner::new();
        runner.feed(40, 20, Limits::default());
        runner.engine.reset();
        runner.now = Duration::ZERO;
        runner.dropped = 0;
        runner.position = 0.0;

        let steps = runner.feed(6, 200, Limits::default());

        assert!(steps.is_empty(), "a reset kept the old cooldown: {steps:?}");
    }

    /// A picture frozen from the load still steps before the player's ten
    /// second recovery limit, because the stall clock starts with the first
    /// sample even while the load's drop warmup is running.
    #[test]
    fn a_frozen_picture_steps_down_before_the_recovery() {
        let mut runner = Runner::new();

        let steps = runner.feed_fixed(9, 0, 42.0, Limits::default());

        assert_eq!(steps.len(), 1, "expected one stall step: {steps:?}");
        assert_eq!(steps[0].1, Step::Down);
        assert_eq!(steps[0].2, Cause::Stall);
        assert!(
            steps[0].0 >= STALL,
            "stepped before the stall window: {steps:?}"
        );
        assert!(
            steps[0].0 < Duration::from_secs(10),
            "stepped after the recovery limit: {steps:?}"
        );
    }

    /// A freeze after warmup steps one rendition down once, and does not
    /// keep firing while the cooldown runs.
    #[test]
    fn a_frozen_picture_after_warmup_steps_once() {
        let mut runner = Runner::new();
        assert!(runner.feed(10, 0, Limits::default()).is_empty());
        let frozen_at = runner.now;
        let position = runner.position;

        let steps = runner.feed_fixed(10, 0, position, Limits::default());

        assert_eq!(steps.len(), 1, "expected one stall step: {steps:?}");
        assert_eq!(steps[0].0, frozen_at + STALL);
        assert_eq!(steps[0].1, Step::Down);
        assert_eq!(steps[0].2, Cause::Stall);
        assert!(steps[0].0 < frozen_at + Duration::from_secs(10));
    }

    #[test]
    fn a_moving_picture_is_not_a_stall() {
        let top = Limits {
            at_ceiling: true,
            ..Limits::default()
        };
        let mut runner = Runner::new();

        let steps = runner.feed(300, 0, top);

        assert!(steps.is_empty(), "a moving picture stalled: {steps:?}");
    }

    #[test]
    fn a_stalled_picture_respects_pin_and_floor() {
        let pinned = Limits {
            pinned: true,
            ..Limits::default()
        };
        let floor = Limits {
            at_floor: true,
            ..Limits::default()
        };

        for limits in [pinned, floor] {
            let mut runner = Runner::new();
            let steps = runner.feed_fixed(20, 0, 5.0, limits);
            assert!(steps.is_empty(), "a blocked quality stepped: {steps:?}");
        }
    }

    #[test]
    fn a_short_pause_does_not_count_toward_a_stall() {
        let mut runner = Runner::new();
        let before = runner.feed_fixed(5, 0, 7.0, Limits::default());
        assert!(before.is_empty(), "{before:?}");

        runner.engine.pause();
        runner.now += Duration::from_secs(3);
        let after = runner.feed_fixed(5, 0, 7.0, Limits::default());

        assert!(
            after.is_empty(),
            "a short pause counted as a stall: {after:?}"
        );
    }

    #[test]
    fn a_pause_resets_the_stall_anchor() {
        let mut runner = Runner::new();
        // Five seconds of a frozen picture leaves four seconds on the clock.
        let fixed = runner.feed_fixed(5, 0, 7.0, Limits::default());
        assert!(fixed.is_empty(), "{fixed:?}");

        runner.now += Duration::from_secs(300);
        assert_eq!(
            runner
                .engine
                .sample(runner.now, runner.dropped, Some(7.0), Limits::default(),),
            None
        );

        // The paused gap restarted the clock, so four more seconds do not
        // carry the old count over the stall window.
        let after = runner.feed_fixed(4, 0, 7.0, Limits::default());
        assert!(
            after.is_empty(),
            "the pause kept the old stall anchor: {after:?}"
        );
    }
}
