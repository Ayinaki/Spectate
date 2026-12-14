//! Measures the live edge of one channel through the real proxy and the
//! pinned mpv, so a stall is a number and not a memory.
//!
//! It prints the segment length, how often a new segment is published, the gap
//! between the playhead and the end of the playable range, the buffer mpv
//! holds, every wait over 300 ms with its length and its distance from live,
//! and one verdict line. It runs with
//! `--vo=null --ao=null`, so it measures decoding and the demuxer, not
//! rendering, sound or the window.
//!
//! `cargo run --release --bin stall-probe -- <channel> --seconds 150`
//!
//! `--quality 720p60` picks a rendition; the default is the channel's best.
//! `--start-index -1` moves the load back to an older edge, which is how a
//! change to the Live delay is compared before it ships. The pinned mpv comes
//! from `SPECTATE_MPV`, or `tools/mpv/mpv.exe` when that is unset.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use spectate_player::{BackendStats, Mpv, MpvOptions, VideoBackend};
use spectate_proxy::{Proxy, ProxyConfig};
use spectate_twitch::Client;

/// The sample an animation frame would give the app, near enough.
const SAMPLE: Duration = Duration::from_millis(100);
/// A wait shorter than this is the demuxer's own reload.
const WAIT: Duration = Duration::from_millis(300);
/// One upstream poll a second, the same cadence the app's proxy uses.
const POLL: Duration = Duration::from_secs(1);
const DEFAULT_SECONDS: u64 = 150;
/// The load fills its buffer in the first seconds, so those samples say
/// nothing about the edge.
const WARMUP: Duration = Duration::from_secs(5);
/// A median buffer under this sits on the edge, where the next segment decides.
pub const THIN_FLOOR: f64 = 0.5;
/// A poll that failed for longer than this is not a late segment.
const MAX_POLL_GAP: Duration = Duration::from_secs(10);

struct Args {
    channel: String,
    seconds: u64,
    quality: Option<String>,
    start_index: i32,
}

impl Args {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut channel = None;
        let mut seconds = DEFAULT_SECONDS;
        let mut quality = None;
        let mut start_index = None;
        let mut args = args.peekable();

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--seconds" => {
                    seconds = args
                        .next()
                        .ok_or("--seconds needs a value after it")?
                        .parse()
                        .map_err(|_| "--seconds needs a whole number")?;
                }
                "--quality" => quality = Some(args.next().ok_or("--quality needs a value")?),
                "--start-index" => {
                    start_index = Some(
                        args.next()
                            .ok_or("--start-index needs a value")?
                            .parse()
                            .map_err(|_| "--start-index needs a whole number")?,
                    );
                }
                "--help" | "-h" => {
                    return Err("stall-probe <channel> [--seconds 150] [--quality 720p60] \
                         [--start-index -3]"
                        .to_string());
                }
                other if other.starts_with('-') => return Err(format!("unknown option {other}")),
                other => channel = Some(other.to_string()),
            }
        }

        Ok(Self {
            channel: channel.ok_or("stall-probe needs a channel")?,
            seconds,
            quality,
            start_index: start_index.unwrap_or_else(|| MpvOptions::new("mpv").live_start_index),
        })
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    let executable = std::env::var("SPECTATE_MPV").unwrap_or_else(|_| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/mpv/mpv.exe")
            .display()
            .to_string()
    });

    let resolved = Client::new().resolve_quality(&args.channel, args.quality.as_deref())?;
    let index = resolved
        .master
        .variants
        .iter()
        .position(|variant| variant.id == resolved.selected.id)
        .unwrap_or(0);
    println!(
        "stall-probe: {} {} at {} kbps, start index {}, {} s, no video or audio",
        args.channel,
        resolved.selected.id,
        resolved.selected.bitrate_kbps,
        args.start_index,
        args.seconds
    );

    let proxy = Proxy::start(ProxyConfig::live(
        resolved.channel.clone(),
        index,
        resolved.selected.clone(),
        resolved.selected.url.clone(),
        resolved.master_text.clone(),
        None,
    ))?;
    let playlist = proxy.playlist_url().clone();
    let upstream = resolved.selected.url.clone();

    let mut options = MpvOptions::new(PathBuf::from(executable));
    options.audio = false;
    options.video = false;
    options.live_start_index = args.start_index;
    let mut mpv = Mpv::spawn(options)?;
    mpv.load(&playlist, false)?;

    let client = Client::new();
    let mut lengths = Vec::new();
    let mut target = 0.0f32;
    let mut publish = Publish::default();
    let mut run = Run::default();
    let mut next_poll = Instant::now();
    let started = Instant::now();
    let seconds = Duration::from_secs(args.seconds);

    while started.elapsed() < seconds {
        std::thread::sleep(SAMPLE);
        let now = Instant::now();

        if now >= next_poll {
            next_poll = now + POLL;
            if let Ok(media) = client.media_playlist_once(&upstream) {
                lengths = media
                    .segments
                    .iter()
                    .map(|segment| segment.duration)
                    .collect();
                target = media.target_duration;
                publish.observe(now, media.media_sequence);
            }
        }

        run.sample(now, &mpv.stats());
    }

    println!(
        "segments: {}, target {target:.0} s, {} in the window",
        lengths
            .first()
            .map(|length| format!("{length:.3} s each"))
            .unwrap_or_else(|| "not measured".to_string()),
        lengths.len()
    );
    match publish.summary() {
        Some((count, mean, p95, max, holes)) => println!(
            "publish: {count} advances, mean {mean:.2} s, p95 {p95:.2} s, max {max:.2} s{}",
            if holes > 0 {
                format!(
                    " ({holes} poll gaps over {} s skipped)",
                    MAX_POLL_GAP.as_secs()
                )
            } else {
                String::new()
            }
        ),
        None => println!("publish: not measured (the playlist never advanced)"),
    }
    run.print();
    if run.waits == 0 {
        println!("waits: none over {} ms", WAIT.as_millis());
    } else {
        println!(
            "waits: {}, {:.1} s in total, longest {:.1} s",
            run.waits,
            run.waited.as_secs_f64(),
            run.longest.as_secs_f64()
        );
        for event in &run.events {
            println!(
                "  {:.1} s at {:.0} s into the run, {}",
                event.waited.as_secs_f64(),
                event.at,
                event
                    .behind
                    .map(|behind| format!("{behind:.1} s behind live"))
                    .unwrap_or_else(|| "no live distance reported".to_string())
            );
        }
    }
    println!("verdict: {}", run.summary().verdict());

    Ok(())
}

/// What the run measured, in the terms the verdict reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub waits: u32,
    pub waited: Duration,
    pub longest: Duration,
    /// The lowest buffer the demuxer reported. One dip to zero is not a stop,
    /// so the verdict reads the median instead.
    pub floor: Option<f64>,
    pub median: Option<f64>,
    pub samples: usize,
}

impl Summary {
    /// One line that says whether the edge held, and why.
    pub fn verdict(&self) -> String {
        if self.samples == 0 {
            return "no data: the player reported no position in this run".to_string();
        }
        if self.waits > 0 {
            return format!(
                "failed: {} waits, {:.1} s in total, longest {:.1} s, buffer floor {}",
                self.waits,
                self.waited.as_secs_f64(),
                self.longest.as_secs_f64(),
                self.floor
                    .map(|floor| format!("{floor:.1} s"))
                    .unwrap_or_else(|| "not reported".to_string())
            );
        }
        match (self.median, self.floor) {
            // A single dip is a discontinuity or a reload, not a stop, so the
            // median decides and the lowest sample is only reported.
            (Some(median), _) if median < THIN_FLOOR => format!(
                "thin: no wait, but the buffer median was {median:.1} s at the edge (lowest {})",
                self.floor
                    .map(|floor| format!("{floor:.1} s"))
                    .unwrap_or_else(|| "not reported".to_string())
            ),
            (Some(median), Some(floor)) => {
                format!("healthy: no wait, buffer median {median:.1} s (lowest {floor:.1} s)")
            }
            (Some(median), None) => format!("healthy: no wait, buffer median {median:.1} s"),
            (None, _) => "unclear: no wait, but the player reported no buffer at all".to_string(),
        }
    }
}

/// The samples the report prints, taken once per `SAMPLE`.
#[derive(Default)]
struct Run {
    gaps: Vec<f64>,
    buffers: Vec<f64>,
    last: Option<f64>,
    since: Option<Instant>,
    started: Option<Instant>,
    waits: u32,
    waited: Duration,
    longest: Duration,
    behind: Option<f64>,
    events: Vec<Event>,
}

/// One wait, with where in the run it happened.
struct Event {
    at: f64,
    waited: Duration,
    behind: Option<f64>,
}

impl Run {
    fn sample(&mut self, now: Instant, stats: &BackendStats) {
        let Some(time) = stats.time_pos.filter(|time| time.is_finite()) else {
            return;
        };
        if let Some(range) = stats.seekable
            && range.end > range.start
        {
            self.gaps.push((range.end - time).max(0.0));
        }
        // The load holds no buffer yet, so a floor from that stretch is the
        // start of playback and not the edge.
        let started = *self.started.get_or_insert(now);
        if now.saturating_duration_since(started) < WARMUP {
            self.last = Some(time);
            return;
        }
        if let Some(buffer) = stats.cache_duration.filter(|buffer| buffer.is_finite()) {
            self.buffers.push(buffer);
        }

        let moved = self.last.is_none_or(|last| time > last + 0.01);
        self.last = Some(time);
        if stats.paused == Some(true) {
            self.since = None;
            return;
        }
        if moved {
            if let Some(since) = self.since.take() {
                let waited = now.saturating_duration_since(since);
                // A wait with no live distance was the load filling its own
                // buffer, not the edge.
                if waited >= WAIT && self.behind.is_some() {
                    self.waits += 1;
                    self.waited += waited;
                    self.longest = self.longest.max(waited);
                    self.events.push(Event {
                        at: self
                            .started
                            .map(|started| now.saturating_duration_since(started).as_secs_f64())
                            .unwrap_or(0.0),
                        waited,
                        behind: self.behind,
                    });
                }
                self.behind = None;
            }
        } else {
            self.since.get_or_insert(now);
            // How far behind live the playhead was while it waited.
            self.behind = stats
                .seekable
                .map(|range| (range.end - time).max(0.0))
                .or(self.behind);
        }
    }

    fn summary(&self) -> Summary {
        Summary {
            waits: self.waits,
            waited: self.waited,
            longest: self.longest,
            floor: self.buffers.iter().copied().reduce(f64::min),
            median: percentile(&sorted(&self.buffers), 0.5),
            samples: self.buffers.len(),
        }
    }

    fn print(&self) {
        let gaps = sorted(&self.gaps);
        match (
            percentile(&gaps, 0.05),
            percentile(&gaps, 0.5),
            percentile(&gaps, 0.95),
        ) {
            (Some(p05), Some(p50), Some(p95)) => println!(
                "gap to the playable end: p05 {p05:.2} s, p50 {p50:.2} s, p95 {p95:.2} s ({} samples after a 5 s warmup)",
                gaps.len()
            ),
            _ => println!("gap to the playable end: not measured (no seekable range)"),
        }
        match self.summary().floor {
            Some(floor) => println!(
                "buffer held: lowest {floor:.2} s, p50 {:.2} s, p95 {:.2} s",
                percentile(&sorted(&self.buffers), 0.5).unwrap_or(0.0),
                percentile(&sorted(&self.buffers), 0.95).unwrap_or(0.0)
            ),
            None => println!("buffer held: not measured (no demuxer cache duration)"),
        }
    }
}

/// How often the upstream playlist gains a segment, which is the jitter a
/// load on the margin has to survive.
#[derive(Default)]
struct Publish {
    sequence: Option<u64>,
    at: Option<Instant>,
    gaps: Vec<Duration>,
    /// Polls that failed for longer than the poll gap limit.
    holes: u32,
}

impl Publish {
    fn observe(&mut self, now: Instant, sequence: u64) {
        match self.sequence {
            Some(last) if sequence > last => {
                if let Some(at) = self.at {
                    let gap = now.saturating_duration_since(at);
                    // A poll that failed is not a segment that arrived late.
                    if gap > MAX_POLL_GAP {
                        self.holes += 1;
                    } else {
                        self.gaps.push(gap);
                    }
                }
                self.sequence = Some(sequence);
                self.at = Some(now);
            }
            Some(_) => {}
            None => {
                self.sequence = Some(sequence);
                self.at = Some(now);
            }
        }
    }

    fn summary(&self) -> Option<(usize, f64, f64, f64, u32)> {
        if self.gaps.is_empty() {
            return None;
        }
        let seconds: Vec<f64> = self.gaps.iter().map(|gap| gap.as_secs_f64()).collect();
        let sorted = sorted(&seconds);
        let mean = seconds.iter().sum::<f64>() / seconds.len() as f64;
        Some((
            sorted.len(),
            mean,
            percentile(&sorted, 0.95)?,
            *sorted.last()?,
            self.holes,
        ))
    }
}

fn sorted(values: &[f64]) -> Vec<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    sorted
}

fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let index = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted.get(index).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(waits: u32, waited: f64, floor: Option<f64>, median: Option<f64>) -> Summary {
        Summary {
            waits,
            waited: Duration::from_secs_f64(waited),
            longest: Duration::from_secs_f64(waited),
            floor,
            median,
            samples: 100,
        }
    }

    /// A load with runway holds buffer, so the verdict says the edge held.
    #[test]
    fn a_clean_run_reads_as_healthy() {
        let verdict = summary(0, 0.0, Some(1.2), Some(2.6)).verdict();

        assert!(verdict.starts_with("healthy"), "{verdict}");
        assert!(verdict.contains("1.2 s"), "{verdict}");
    }

    /// One wait of about two seconds is the stall a viewer sees, and the
    /// verdict names it rather than calling the run healthy.
    #[test]
    fn one_wait_reads_as_failed() {
        let verdict = summary(1, 2.07, Some(0.0), Some(2.1)).verdict();

        assert!(verdict.starts_with("failed"), "{verdict}");
        assert!(verdict.contains("2.1 s"), "{verdict}");
    }

    /// A run that never waits but sits on the edge is not healthy: the next
    /// late segment is a stall. The verdict says thin instead.
    #[test]
    fn a_run_at_the_edge_reads_as_thin() {
        let verdict = summary(0, 0.0, Some(0.0), Some(0.2)).verdict();

        assert!(verdict.starts_with("thin"), "{verdict}");
    }

    /// One dip to zero with a healthy median is not a stop, so the verdict
    /// still says the edge held.
    #[test]
    fn one_dip_to_zero_with_a_full_buffer_reads_as_healthy() {
        let verdict = summary(0, 0.0, Some(0.0), Some(4.0)).verdict();

        assert!(verdict.starts_with("healthy"), "{verdict}");
    }

    /// A player that reported nothing must not read as healthy.
    #[test]
    fn a_run_without_samples_reads_as_no_data() {
        let mut empty = summary(0, 0.0, None, None);
        empty.samples = 0;

        assert!(
            empty.verdict().starts_with("no data"),
            "{}",
            empty.verdict()
        );
    }

    /// The percentile helper takes the nearest sample, so a short run still
    /// reports each of its own samples.
    #[test]
    fn percentiles_come_from_the_samples_that_ran() {
        let sorted = sorted(&[0.4, 0.0, 0.2]);

        assert_eq!(percentile(&sorted, 0.05), Some(0.0));
        assert_eq!(percentile(&sorted, 0.5), Some(0.2));
        assert_eq!(percentile(&sorted, 0.95), Some(0.4));
        assert_eq!(percentile(&[], 0.5), None);
    }

    /// A playlist that stands still is no advance, so no interval.
    #[test]
    fn a_playlist_that_does_not_advance_reports_no_publish_interval() {
        let mut publish = Publish::default();
        let now = Instant::now();

        publish.observe(now, 10);
        publish.observe(now + Duration::from_secs(1), 10);

        assert_eq!(publish.summary(), None);
    }

    /// A pause is not a wait on the demuxer end, so it never counts.
    #[test]
    fn a_paused_sample_is_not_a_wait() {
        let mut run = Run::default();
        let start = Instant::now();
        let mut stats = BackendStats {
            time_pos: Some(10.0),
            paused: Some(true),
            ..BackendStats::default()
        };

        run.sample(start, &stats);
        stats.time_pos = Some(10.0);
        run.sample(start + Duration::from_secs(1), &stats);
        stats.paused = Some(false);
        run.sample(start + Duration::from_secs(1) + SAMPLE, &stats);

        assert_eq!(run.waits, 0);
    }
}
