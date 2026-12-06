//! A live probe for the local HLS proxy.
//!
//! It records four numbers: launch to the first decoded frame, ad detection to
//! clean playback, the time a 60 second seek back takes to resume, and, once a
//! break closes, the longest playback stall inside it.
//!
//! It runs with `--vo=null --ao=null`, so the first decoded frame proves
//! decoding, not rendering or A/V sync; those stay unverified. Run it with the
//! pinned mpv:
//!
//! `cargo run -p spectate-proxy --example live-probe -- <channel>`
//!
//! A break is only measurable when the channel actually takes one, so a run
//! without a break reports that instead of inventing a number, and a measured
//! break prints its stall as soon as the leaving grace ends, so a long run
//! reports each break when it closes. The duration is `SPECTATE_PROBE_SECS`
//! seconds, 240 by default; use up to 2700 to watch through a real break. The
//! demuxer cache is small so a 60 second seek back has to come from the
//! proxy's window.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use spectate_player::{Event, Mpv, MpvOptions, VideoBackend};
use spectate_proxy::{Proxy, ProxyConfig};
use spectate_twitch::Client;

const DEFAULT_PROBE_SECS: u64 = 240;
const SEEK_AFTER: Duration = Duration::from_secs(100);
const SEEK_BACK: f64 = 60.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let channel = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "monstercat".to_string());
    let executable = std::env::var("SPECTATE_MPV").unwrap_or_else(|_| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/mpv/mpv.exe")
            .display()
            .to_string()
    });

    let resolve_started = Instant::now();
    let resolved = Client::new().resolve_quality(&channel, None)?;
    let index = resolved
        .master
        .variants
        .iter()
        .position(|variant| variant.id == resolved.selected.id)
        .unwrap_or(0);
    println!(
        "resolved {channel} to {} at {} kbps in {} ms",
        resolved.selected.id,
        resolved.selected.bitrate_kbps,
        resolve_started.elapsed().as_millis()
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

    let mut options = MpvOptions::new(PathBuf::from(executable));
    // The probe measures decoding, not rendering.
    options.audio = false;
    options.video = false;
    options.demuxer_max_bytes = 6 * 1024 * 1024;
    let launched = Instant::now();
    let mut mpv = Mpv::spawn(options)?;
    mpv.load(&playlist, false)?;

    // The number that matters is process launch to a decoded frame.
    match wait_for_first_decoded_frame(&mpv, Duration::from_secs(30)) {
        Some(_) => println!(
            "launch to first decoded frame: {} ms",
            launched.elapsed().as_millis()
        ),
        None => println!(
            "launch to first decoded frame: mpv never reported a decoded frame size (stopped at {} ms)",
            launched.elapsed().as_millis()
        ),
    }

    let mut status = proxy.status();
    let mut in_break_since: Option<Instant> = None;
    let mut break_seen = false;
    let mut break_duration: Option<Duration> = None;
    let mut clean_ms: Option<u64> = None;
    let mut stalls = Stalls::default();
    let mut seek: Option<Seek> = None;
    let mut saw_splice = status.spliced;
    let started = Instant::now();
    let probe = probe_duration();

    while started.elapsed() < probe {
        std::thread::sleep(Duration::from_millis(100));

        let next = proxy.status();
        if !status.in_break && next.in_break {
            in_break_since = Some(Instant::now());
            break_seen = true;
            clean_ms = None;
            stalls.begin_break();
            println!(
                "ad break detected {} s into playback",
                started.elapsed().as_secs()
            );
        }
        if status.in_break
            && !next.in_break
            && let Some(since) = in_break_since.take()
        {
            break_duration = Some(since.elapsed());
            println!("ad break over after {} ms", since.elapsed().as_millis());
            match clean_ms {
                Some(ms) => println!("ad detection to clean playback: {ms} ms"),
                None => println!("ad detection to clean playback: not recorded"),
            }
            stalls.grace();
        }
        if next.spliced != saw_splice {
            saw_splice = next.spliced;
            stalls.mark_splice();
            // The proxy records detection to the first clean segment. Only
            // adopt it for a break this run actually saw start.
            if break_seen {
                clean_ms = next.break_ms;
            }
        }
        status = next;

        let stats = mpv.stats();
        // A running seek is not a playback stall; measure the two separately.
        // The seek stays in the record after it resumes, so test the resume
        // rather than the record's presence.
        let seeking = seek.as_ref().is_some_and(|seek| seek.resumed.is_none());
        if !seeking {
            stalls.sample(stats.time_pos, stats.paused == Some(false));
        }

        if seek.is_none()
            && started.elapsed() >= SEEK_AFTER
            && let Some(time) = stats.time_pos
            && time > SEEK_BACK
        {
            let target = time - SEEK_BACK;
            if mpv.seek(target).is_ok() {
                println!("seek back {SEEK_BACK:.0} s from {time:.1} s to {target:.1} s");
                stalls.reset();
                seek = Some(Seek {
                    issued: Instant::now(),
                    target,
                    previous: time,
                    resumed: None,
                });
            }
        }

        if let Some(pending) = seek.as_mut()
            && let Some(time) = stats.time_pos
        {
            if pending.resumed.is_none() && time >= pending.target && time > pending.previous {
                pending.resumed = Some(pending.issued.elapsed());
                println!(
                    "seek back {SEEK_BACK:.0} s resumed in {} ms",
                    pending.issued.elapsed().as_millis()
                );
            }
            pending.previous = time;
        }

        // The break is complete only after the leaving grace, because the
        // rejoin is when mpv crosses the discontinuity.
        if stalls.tracking
            && stalls
                .grace_until
                .is_some_and(|until| Instant::now() >= until)
        {
            stalls.finish();
            // Report per break, so a caught break is a measured stall even
            // when the run continues to watch for another one.
            report_stall(
                "longest stall in this break",
                stalls.longest,
                stalls.longest_at_splice,
            );
        }
    }

    println!("---");
    if !break_seen {
        println!("no ad break was observed in {} s", probe.as_secs());
    }
    match clean_ms {
        Some(ms) => println!("ad detection to clean playback: {ms} ms"),
        None => println!("ad detection to clean playback: not recorded"),
    }
    if let Some(elapsed) = break_duration {
        println!("break duration: {} ms", elapsed.as_millis());
    }
    match seek.as_ref().and_then(|seek| seek.resumed) {
        Some(elapsed) => println!("seek back {SEEK_BACK:.0} s: {} ms", elapsed.as_millis()),
        None => println!("seek back {SEEK_BACK:.0} s: never resumed"),
    }
    if stalls.observed {
        report_stall(
            "longest stall across measured breaks",
            stalls.worst,
            stalls.worst_at_splice,
        );
    } else if break_seen {
        println!("longest stall across measured breaks: not measured (still pending)");
    } else {
        println!("longest stall across measured breaks: not measured (no break)");
    }

    Ok(())
}

fn probe_duration() -> Duration {
    std::env::var("SPECTATE_PROBE_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(DEFAULT_PROBE_SECS))
}

fn report_stall(label: &str, stall: Duration, splice: Duration) {
    println!(
        "{label}: {} ms (near a splice: {} ms)",
        stall.as_millis(),
        splice.as_millis()
    );
}

fn wait_for_first_decoded_frame(mpv: &Mpv, timeout: Duration) -> Option<Duration> {
    let started = Instant::now();

    while started.elapsed() < timeout {
        while let Some(event) = mpv.try_event() {
            match event {
                Event::FileLoaded => println!(
                    "mpv loaded the playlist in {} ms",
                    started.elapsed().as_millis()
                ),
                Event::EndFile { reason } => {
                    println!("mpv ended the file before a decoded frame: {reason}");
                    return None;
                }
                Event::PropertyChange { name, value }
                    if (name == "width" || name == "height")
                        && value.as_u64().is_some_and(|size| size > 0) =>
                {
                    return Some(started.elapsed());
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    None
}

struct Seek {
    issued: Instant,
    target: f64,
    previous: f64,
    resumed: Option<Duration>,
}

#[derive(Default)]
struct Stalls {
    last: Option<f64>,
    stalled: Option<Instant>,
    longest: Duration,
    splice_at: Option<Instant>,
    longest_at_splice: Duration,
    /// Stalls count only inside a break this run observed start.
    tracking: bool,
    /// Keep sampling this long past the break end for the rejoin.
    grace_until: Option<Instant>,
    /// The worst measured break in this run.
    worst: Duration,
    worst_at_splice: Duration,
    /// Whether one break was measured to its end.
    observed: bool,
}

impl Stalls {
    fn begin_break(&mut self) {
        self.tracking = true;
        self.grace_until = None;
        self.last = None;
        self.stalled = None;
        self.longest = Duration::ZERO;
        self.longest_at_splice = Duration::ZERO;
        self.splice_at = None;
    }

    /// The rejoin is part of leaving the break, so keep sampling briefly.
    fn grace(&mut self) {
        self.grace_until = Some(Instant::now() + Duration::from_secs(3));
    }

    /// Finish one measured break. Call after the leaving grace has passed.
    fn finish(&mut self) {
        // A stall still running at the end of the grace is at least as long
        // as the grace, which is already past the exit threshold.
        if let Some(since) = self.stalled.take() {
            self.longest = self.longest.max(since.elapsed());
        }
        self.tracking = false;
        self.grace_until = None;
        self.last = None;
        self.worst = self.worst.max(self.longest);
        self.worst_at_splice = self.worst_at_splice.max(self.longest_at_splice);
        self.observed = true;
    }

    /// A seek is not a playback stall, even inside a break.
    fn reset(&mut self) {
        self.last = None;
        self.stalled = None;
    }

    fn mark_splice(&mut self) {
        self.splice_at = Some(Instant::now());
    }

    fn sample(&mut self, time: Option<f64>, playing: bool) {
        if !self.tracking {
            return;
        }
        let Some(time) = time else {
            return;
        };

        let advanced = self.last.is_none_or(|last| time > last + 0.01);
        self.last = Some(time);

        if !playing {
            self.stalled = None;
            return;
        }

        if advanced {
            if let Some(since) = self.stalled.take() {
                let stall = since.elapsed();
                self.longest = self.longest.max(stall);
                if let Some(splice) = self.splice_at
                    && since >= splice
                    && since <= splice + Duration::from_secs(3)
                {
                    self.longest_at_splice = self.longest_at_splice.max(stall);
                }
            }
        } else if self.stalled.is_none() {
            self.stalled = Some(Instant::now());
        }
    }
}
