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

/// A rendition step the app should take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Down,
    Up,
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
    }

    /// Feed one reading of the summed drop counters. `now` is monotonic, such
    /// as the process clock, and must not repeat.
    pub fn sample(&mut self, now: Duration, dropped: u64, limits: Limits) -> Option<Step> {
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
            return None;
        }
        // A load or a rendition switch drops frames on its own.
        if now <= started + WARMUP {
            return None;
        }
        // A pause is not clean playback, and a long gap spans time nobody
        // watched. Drop the window rather than credit the gap.
        if now - last_at > MAX_GAP {
            self.window_drops = 0;
            self.window_span = Duration::ZERO;
            return None;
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
            return Some(Step::Down);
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
        Some(Step::Up)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{ASSESS, AdaptiveQuality, COOLDOWN, Limits, STEP_UP_STABLE, Step, WARMUP};

    /// Feeds one sample per second, near the cadence the app polls at.
    struct Runner {
        engine: AdaptiveQuality,
        now: Duration,
        dropped: u64,
    }

    impl Runner {
        fn new() -> Self {
            Self {
                engine: AdaptiveQuality::default(),
                now: Duration::ZERO,
                dropped: 0,
            }
        }

        /// Add `seconds` of constant-rate samples and return each step with
        /// the time it was taken.
        fn feed(&mut self, seconds: u64, per_second: u64, limits: Limits) -> Vec<(Duration, Step)> {
            let mut steps = Vec::new();

            for _ in 0..seconds {
                self.now += Duration::from_secs(1);
                self.dropped += per_second;
                if let Some(step) = self.engine.sample(self.now, self.dropped, limits) {
                    steps.push((self.now, step));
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
            rest.iter().all(|(at, _)| *at >= stepped_at + COOLDOWN),
            "a second step came before the cooldown: {rest:?}"
        );
        assert!(
            rest.iter().all(|(_, step)| *step == Step::Down),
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
            steps.iter().all(|(_, step)| *step == Step::Down),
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
            steps.iter().filter(|(_, step)| *step == Step::Down).count(),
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
            next.is_some_and(|(at, step)| at >= stepped_at + COOLDOWN && step == Step::Down),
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
            runner
                .engine
                .sample(runner.now, runner.dropped, Limits::default()),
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

        let steps = runner.feed(6, 200, Limits::default());

        assert!(steps.is_empty(), "a reset kept the old cooldown: {steps:?}");
    }
}
