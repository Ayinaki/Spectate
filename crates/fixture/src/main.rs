//! A local live HLS source for the app's debug fixture mode and for CI.
//!
//! The twelve 2 second segments were generated once, because ffmpeg is not on
//! the GitHub Windows runner. To regenerate them, run this from the crate
//! directory and keep the `.ts` files:
//!
//! ```text
//! ffmpeg -y -f lavfi -i testsrc2=size=320x180:rate=30 \
//!   -f lavfi -i sine=frequency=440:sample_rate=48000 -t 24 \
//!   -c:v libx264 -preset ultrafast -profile:v baseline -g 60 \
//!   -keyint_min 60 -sc_threshold 0 -pix_fmt yuv420p -b:v 250k \
//!   -c:a aac -b:a 64k -f hls -hls_time 2 -hls_list_size 0 \
//!   -hls_segment_filename 'segments/seg-%02d.ts' source.m3u8
//! ```
//!
//! The playlist is made at request time from the elapsed clock, so it keeps a
//! live sliding window. It stops at the last segment instead of looping, so
//! timestamps never jump backwards and a ten second check stays clean.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

mod chat;

const SEGMENTS: [&[u8]; 12] = [
    include_bytes!("../segments/seg-00.ts"),
    include_bytes!("../segments/seg-01.ts"),
    include_bytes!("../segments/seg-02.ts"),
    include_bytes!("../segments/seg-03.ts"),
    include_bytes!("../segments/seg-04.ts"),
    include_bytes!("../segments/seg-05.ts"),
    include_bytes!("../segments/seg-06.ts"),
    include_bytes!("../segments/seg-07.ts"),
    include_bytes!("../segments/seg-08.ts"),
    include_bytes!("../segments/seg-09.ts"),
    include_bytes!("../segments/seg-10.ts"),
    include_bytes!("../segments/seg-11.ts"),
];

const MASTER: &str = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=400000,RESOLUTION=320x180,CODECS=\"avc1.42c01e,mp4a.40.2\"\nlive.m3u8\n";
const PLAYLIST_TYPE: &str = "application/vnd.apple.mpegurl";

fn main() {
    let mut bind = "127.0.0.1:0".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => match args.next() {
                Some(value) => bind = value,
                None => fail("--bind needs an address"),
            },
            "--help" | "-h" => {
                println!("Usage: spectate-fixture [--bind 127.0.0.1:PORT]");
                return;
            }
            other => fail(&format!("unknown argument {other:?}")),
        }
    }

    let listener = match TcpListener::bind(&bind) {
        Ok(listener) => listener,
        Err(err) => fail(&format!("could not bind {bind}: {err}")),
    };
    let address = match listener.local_addr() {
        Ok(address) => address,
        Err(err) => fail(&format!("could not read the bound address: {err}")),
    };
    println!("fixture url http://{address}/live.m3u8");
    println!("fixture next http://{address}/next/live.m3u8");
    if io::stdout().flush().is_err() {
        fail("could not print the fixture url");
    }

    // The chat socket is a second listener on its own loopback port, so the
    // HTTP parser above stays the only thing that reads a playlist request.
    let chat_listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(err) => fail(&format!("could not bind the chat socket: {err}")),
    };
    let chat_address = match chat_listener.local_addr() {
        Ok(address) => address,
        Err(err) => fail(&format!("could not read the chat address: {err}")),
    };
    println!("fixture chat ws://{chat_address}/");
    if io::stdout().flush().is_err() {
        fail("could not print the chat url");
    }
    thread::spawn(move || {
        for stream in chat_listener.incoming() {
            let Ok(stream) = stream else {
                continue;
            };
            thread::spawn(move || chat::serve(stream));
        }
    });

    let started = Instant::now();
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        thread::spawn(move || serve(stream, started));
    }
}

fn fail(message: &str) -> ! {
    eprintln!("spectate-fixture: {message}");
    std::process::exit(2);
}

/// The live media playlist at this moment. The window holds the newest 2
/// second segment and the sequence number advances with the clock, so a player
/// sits at the live edge and the app paints its edge state. The window stops
/// on the last segment: the media is 24 seconds long and timestamps must not
/// jump backwards.
fn live_playlist(elapsed: Duration) -> String {
    let last = SEGMENTS.len() as u64 - 1;
    let sequence = (2 + elapsed.as_secs() / 2).min(last);
    let mut text = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n");
    text.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{sequence}\n"));
    for entry in sequence..=sequence {
        text.push_str(&format!(
            "#EXT-X-PROGRAM-DATE-TIME:{}\n#EXTINF:2.000,\nseg-{entry:02}.ts\n",
            stamp(entry)
        ));
    }
    text
}

/// The second stream: a live window that keeps advancing for as long as the
/// fixture runs, so an auto-next run can move onto it at any moment. The live
/// window above clamps on the last segment; this one cycles. Segment URIs are
/// root absolute because this playlist sits one directory down.
fn next_playlist(elapsed: Duration) -> String {
    let step = elapsed.as_secs() / 2;
    let sequence = 1000 + step;
    let index = step % SEGMENTS.len() as u64;
    format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{sequence}\n#EXT-X-PROGRAM-DATE-TIME:{}\n#EXTINF:2.000,\n/seg-{index:02}.ts\n",
        stamp_at(12 * 3_600, step)
    )
}

/// A window that never stops. The sequence advances every two seconds, and the
/// media index advances every second sequence, so each segment URI is listed
/// twice in a row. The proxy fetches the first listing and serves the second
/// from its segment cache, which is what the proxy smoke job checks.
fn loop_playlist(elapsed: Duration) -> String {
    let sequence = 2 + elapsed.as_secs() / 2;
    let index = (sequence / 2) as usize % SEGMENTS.len();
    let mut text = String::from(
        "#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:2
",
    );
    text.push_str(&format!(
        "#EXT-X-MEDIA-SEQUENCE:{sequence}
"
    ));
    text.push_str(&format!(
        "#EXT-X-PROGRAM-DATE-TIME:{}
#EXTINF:2.000,
seg-{index:02}.ts
",
        stamp(sequence)
    ));
    text
}

/// Ten seconds of live content, then ten seconds of ad segments, then content
/// from a media sequence six ahead of the last pre-ad one. The ads carry the
/// tags Twitch uses: a discontinuity and `#EXT-X-CUE-OUT`, a hex title, then
/// `#EXT-X-CUE-IN`. The proxy's splicer should never hand an ad segment to the
/// player.
const ADBREAK_PRE_TICKS: u64 = 5;
const ADBREAK_AD_TICKS: u64 = 5;
const PREVIEW_AD_TICKS: u64 = 10;
const ADBREAK_SEQUENCE: u64 = 200;
const CLEAN_SEQUENCE: u64 = 500;

fn adbreak_playlist(elapsed: Duration) -> String {
    break_playlist(elapsed, ADBREAK_AD_TICKS)
}

fn preview_playlist(elapsed: Duration) -> String {
    break_playlist(elapsed, PREVIEW_AD_TICKS)
}

fn break_playlist(elapsed: Duration, ad_ticks: u64) -> String {
    let tick = elapsed.as_secs() / 2;
    let first = tick.saturating_sub(1);
    let mut text = String::from(
        "#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:2
",
    );
    text.push_str(&format!(
        "#EXT-X-MEDIA-SEQUENCE:{}
",
        ADBREAK_SEQUENCE + first
    ));
    let first_discontinuity = discontinuity_at(first, ad_ticks);
    if first_discontinuity > 0 {
        text.push_str(&format!(
            "#EXT-X-DISCONTINUITY-SEQUENCE:{first_discontinuity}
"
        ));
    }
    let mut previous = first_discontinuity;
    let ad_end = ADBREAK_PRE_TICKS + ad_ticks;
    for index in first..=tick {
        let discontinuity = discontinuity_at(index, ad_ticks);
        if index > first && discontinuity > previous {
            text.push_str(
                "#EXT-X-DISCONTINUITY
",
            );
        }
        if index == ADBREAK_PRE_TICKS {
            text.push_str(&format!(
                "#EXT-X-CUE-OUT:{}.000
",
                ad_ticks * 2
            ));
        }
        if index == ad_end {
            text.push_str(
                "#EXT-X-CUE-IN
",
            );
        }
        let in_ads = (ADBREAK_PRE_TICKS..ad_end).contains(&index);
        let name = if in_ads {
            format!("ad-{:02}.ts", index - ADBREAK_PRE_TICKS)
        } else {
            format!("seg-{:02}.ts", index % SEGMENTS.len() as u64)
        };
        let title = if in_ads {
            format!("{:08x}", 0x0f3d_8c1a_u64 + index)
        } else {
            "live".to_string()
        };
        text.push_str(&format!(
            "#EXT-X-PROGRAM-DATE-TIME:{}
#EXTINF:2.000,{title}
{name}
",
            stamp(index)
        ));
        previous = discontinuity;
    }
    text
}

/// The discontinuity a segment index belongs to: pre-ad content, the ads, then
/// the content that returns ahead of the break.
fn discontinuity_at(index: u64, ad_ticks: u64) -> u64 {
    if index < ADBREAK_PRE_TICKS {
        0
    } else if index < ADBREAK_PRE_TICKS + ad_ticks {
        1
    } else {
        2
    }
}

/// A break that never returns. The cue lasts ten minutes and every window from
/// the first ad on ends in an ad, so the proxy's break timeout is the only way
/// out.
fn timeout_playlist(elapsed: Duration) -> String {
    let tick = elapsed.as_secs() / 2;
    let first = tick.saturating_sub(1);
    let mut text = String::from(
        "#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:2
",
    );
    text.push_str(&format!(
        "#EXT-X-MEDIA-SEQUENCE:{}
",
        ADBREAK_SEQUENCE + first
    ));
    if first >= ADBREAK_PRE_TICKS {
        text.push_str(
            "#EXT-X-DISCONTINUITY-SEQUENCE:1
",
        );
    }
    for index in first..=tick {
        if index == ADBREAK_PRE_TICKS {
            text.push_str(
                "#EXT-X-DISCONTINUITY
#EXT-X-CUE-OUT:600.000
",
            );
        }
        let in_ads = index >= ADBREAK_PRE_TICKS;
        let name = if in_ads {
            format!("ad-{:02}.ts", index - ADBREAK_PRE_TICKS)
        } else {
            format!("seg-{:02}.ts", index % SEGMENTS.len() as u64)
        };
        let title = if in_ads {
            format!("{:08x}", 0x0f3d_8c1a_u64 + index)
        } else {
            "live".to_string()
        };
        text.push_str(&format!(
            "#EXT-X-PROGRAM-DATE-TIME:{}
#EXTINF:2.000,{title}
{name}
",
            stamp(index)
        ));
    }
    text
}

/// The clean session's content while the normal list carries ads. Two entries,
/// so a fetch that lands one tick late still joins on the first segment the
/// break replaced.
fn clean_playlist(elapsed: Duration) -> String {
    let tick = elapsed.as_secs() / 2;
    let first = tick.saturating_sub(1);
    let mut text = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n");
    text.push_str(&format!(
        "#EXT-X-MEDIA-SEQUENCE:{}\n",
        CLEAN_SEQUENCE + first
    ));
    for entry in first..=tick {
        text.push_str(&format!(
            "#EXT-X-PROGRAM-DATE-TIME:{}\n#EXTINF:2.000,live\nseg-{:02}.ts\n",
            stamp(entry),
            entry % SEGMENTS.len() as u64
        ));
    }
    text
}

/// Where the end-mode timeline stands. The clock starts at the first playlist
/// request, so the app's own start times the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Live,
    Ended,
    Resumed,
}

const END_AT: Duration = Duration::from_secs(15);
const RESUME_AT: Duration = Duration::from_secs(25);
/// Well past the player's ten second stall limit, so the watchdog has to fire.
const STALL_LONG_RESUME_AT: Duration = Duration::from_secs(40);
const END_SEQUENCE: u64 = 9;
const RESUME_SEQUENCE: u64 = 100;

/// The scenario the job asked for. `live` is the plain window the smoke job
/// uses, `end` ends the playlist with ENDLIST, `stall` freezes the playlist
/// without ENDLIST, `stall-long` holds that freeze past the stall limit, and
/// `offline` answers the playlist with the live usher's 404 from then on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Live,
    End,
    Stall,
    StallLong,
    /// A window that never stops and lists each segment twice, so the proxy
    /// serves the repeat from its segment cache.
    Loop,
    /// The stream goes offline after `END_AT` and every playlist request
    /// answers the usher's 404.
    Offline,
    /// A normal session that runs an ad break, with a clean session the proxy
    /// can splice in while the ads run.
    AdBreak,
    /// A longer break while every full-quality clean session carries an ad at
    /// its tail. The proxy plays the 360p preview and retries the upgrade.
    Preview,
    /// A break that never returns and offers no clean or preview session, so
    /// the proxy's break timeout fires.
    Timeout,
}

static SCENARIO: OnceLock<Scenario> = OnceLock::new();
static FIRST_PLAYLIST: OnceLock<Instant> = OnceLock::new();
static ENDED_ONCE: AtomicBool = AtomicBool::new(false);
static STALLED_ONCE: AtomicBool = AtomicBool::new(false);
static RESUMED_ONCE: AtomicBool = AtomicBool::new(false);
static OFFLINE_ONCE: AtomicBool = AtomicBool::new(false);

/// The exact body the live usher sends for a channel with no stream up. The
/// app reads this string to tell an offline channel from a dead network.
const USHER_NOT_FOUND: &str = r#"[{"error":"Can not find channel"}]"#;

/// The offline mode: the window plays for `END_AT`, then every playlist
/// request answers the usher's 404. A channel that goes offline leaves the
/// CDN answering 404 rather than ending the file, so this is the shape the
/// player and the app meet when a stream dies mid-watch.
fn offline_now(started: Instant) -> bool {
    scenario() == Scenario::Offline && {
        let first = *FIRST_PLAYLIST.get_or_init(Instant::now);
        let _ = started;
        first.elapsed() >= END_AT
    }
}

fn scenario() -> Scenario {
    *SCENARIO.get_or_init(|| match std::env::var("SPECTATE_FIXTURE_MODE") {
        Ok(mode) if mode.trim() == "end" => Scenario::End,
        Ok(mode) if mode.trim() == "stall" => Scenario::Stall,
        Ok(mode) if mode.trim() == "stall-long" => Scenario::StallLong,
        Ok(mode) if mode.trim() == "loop" => Scenario::Loop,
        Ok(mode) if mode.trim() == "offline" => Scenario::Offline,
        Ok(mode) if mode.trim() == "adbreak" => Scenario::AdBreak,
        Ok(mode) if mode.trim() == "preview" => Scenario::Preview,
        Ok(mode) if mode.trim() == "timeout" => Scenario::Timeout,
        _ => Scenario::Live,
    })
}

fn resume_at(scenario: Scenario) -> Duration {
    if scenario == Scenario::StallLong {
        STALL_LONG_RESUME_AT
    } else {
        RESUME_AT
    }
}

fn phase(elapsed: Duration, resume_at: Duration) -> Phase {
    if elapsed < END_AT {
        Phase::Live
    } else if elapsed < resume_at {
        Phase::Ended
    } else {
        Phase::Resumed
    }
}

/// The media playlist at this request. In end mode the first request starts
/// the clock: fifteen seconds of live window, ten seconds of a playlist that
/// ends with `#EXT-X-ENDLIST`, then a fresh window. The ENDLIST is what makes
/// the player report a real end of stream; a playlist that only stops growing
/// looks like a stalled one.
fn media_playlist(started: Instant) -> String {
    let scenario = scenario();
    if scenario == Scenario::Live {
        return live_playlist(started.elapsed());
    }
    if scenario == Scenario::Loop {
        return loop_playlist(started.elapsed());
    }
    if scenario == Scenario::AdBreak {
        return adbreak_playlist(started.elapsed());
    }
    if scenario == Scenario::Preview {
        return preview_playlist(started.elapsed());
    }
    if scenario == Scenario::Timeout {
        return timeout_playlist(started.elapsed());
    }
    let first = *FIRST_PLAYLIST.get_or_init(Instant::now);
    let elapsed = first.elapsed();
    let resume = resume_at(scenario);
    match phase(elapsed, resume) {
        Phase::Live => live_playlist(elapsed),
        Phase::Ended => match scenario {
            Scenario::End => {
                if !ENDED_ONCE.swap(true, Ordering::Relaxed) {
                    println!("fixture ended");
                    let _ = io::stdout().flush();
                }
                ended_playlist()
            }
            Scenario::Stall | Scenario::StallLong => {
                if !STALLED_ONCE.swap(true, Ordering::Relaxed) {
                    println!("fixture stalled");
                    let _ = io::stdout().flush();
                }
                stalled_playlist()
            }
            Scenario::AdBreak => adbreak_playlist(elapsed),
            Scenario::Live
            | Scenario::Loop
            | Scenario::Offline
            | Scenario::Preview
            | Scenario::Timeout => live_playlist(elapsed),
        },
        Phase::Resumed => {
            if !RESUMED_ONCE.swap(true, Ordering::Relaxed) {
                // The job compares its timestamp with the app's own start line.
                let at_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                println!("fixture resumed at_ms={at_ms}");
                let _ = io::stdout().flush();
            }
            resumed_playlist(elapsed, resume)
        }
    }
}

/// The last live segment frozen at the sequence the clock reached. `endlist`
/// separates a real end from a stall: both stop the window, but only ENDLIST
/// tells the player the file is over.
fn freeze_playlist(endlist: bool) -> String {
    let mut text = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{END_SEQUENCE}\n#EXT-X-PROGRAM-DATE-TIME:{}\n#EXTINF:2.000,\nseg-{END_SEQUENCE:02}.ts\n",
        stamp(END_SEQUENCE)
    );
    if endlist {
        text.push_str("#EXT-X-ENDLIST\n");
    }
    text
}

fn ended_playlist() -> String {
    freeze_playlist(true)
}

/// The same window with no ENDLIST: the player sees the same segment again and
/// waits, the way it does when a segment fetch dies upstream.
fn stalled_playlist() -> String {
    freeze_playlist(false)
}

/// A fresh live window after the end: new sequence numbers, a discontinuity,
/// and a timestamp an hour later, so nothing jumps backwards. It advances one
/// segment every two seconds and never stops, so the window does not turn into
/// a stall after the resume. The committed segments repeat once the index
/// passes them, which keeps a long run fed.
fn resumed_playlist(elapsed: Duration, resume_at: Duration) -> String {
    let index = elapsed.saturating_sub(resume_at).as_secs() / 2;
    let sequence = RESUME_SEQUENCE + index;
    let file = index as usize % SEGMENTS.len();
    format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{sequence}\n#EXT-X-DISCONTINUITY\n#EXT-X-PROGRAM-DATE-TIME:{}\n#EXTINF:2.000,\nseg-{file:02}.ts\n",
        stamp_at(11 * 3_600, index)
    )
}

/// A wall-clock stamp for one entry. The fixture only runs for minutes, so
/// the date is fixed and the time of day advances two seconds per entry.
fn stamp(entry: u64) -> String {
    stamp_at(10 * 3_600, entry)
}

fn stamp_at(base: u64, entry: u64) -> String {
    let seconds = (base + entry * 2) % 86_400;
    format!(
        "2026-12-10T{:02}:{:02}:{:02}.000Z",
        seconds / 3_600,
        (seconds % 3_600) / 60,
        seconds % 60
    )
}

fn segment_index(path: &str) -> Option<usize> {
    let name = path.strip_prefix("/seg-")?.strip_suffix(".ts")?;
    name.parse().ok()
}

fn ad_index(path: &str) -> Option<usize> {
    let name = path.strip_prefix("/ad-")?.strip_suffix(".ts")?;
    name.parse().ok()
}

/// The path a request line names, without its query string. A malformed line
/// yields an empty path, so a request log line always has three fields.
fn request_path(line: &str) -> &str {
    let target = line.split_whitespace().nth(1).unwrap_or("");
    target.split('?').next().unwrap_or("")
}

fn serve(mut stream: TcpStream, started: Instant) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut buffer = [0_u8; 8192];
    let mut used = 0;
    loop {
        if used == buffer.len() {
            respond(&mut stream, 400, "text/plain", b"request too long", false);
            return;
        }
        match stream.read(&mut buffer[used..]) {
            Ok(0) => break,
            Ok(read) => {
                used += read;
                if buffer[..used]
                    .windows(4)
                    .any(|window| window == b"\r\n\r\n")
                {
                    break;
                }
            }
            Err(_) => return,
        }
    }

    let head = String::from_utf8_lossy(&buffer[..used]);
    let Some(request_line) = head.lines().next() else {
        respond(&mut stream, 400, "text/plain", b"no request", false);
        return;
    };
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(_target)) = (parts.next(), parts.next()) else {
        respond(&mut stream, 400, "text/plain", b"bad request", false);
        return;
    };
    let head_only = match method {
        "GET" => false,
        "HEAD" => true,
        _ => {
            respond(&mut stream, 405, "text/plain", b"only GET and HEAD", false);
            return;
        }
    };

    let path = request_path(request_line);
    if path.starts_with("/seg-") || path.starts_with("/ad-") {
        println!(
            "fixture segment {path} tick {}",
            started.elapsed().as_secs() / 2
        );
        let _ = io::stdout().flush();
    }
    let (status, content_type, body) = match path {
        "/master.m3u8" => (200, PLAYLIST_TYPE, MASTER.as_bytes().to_vec()),
        // The second stream never ends, so an auto-next run can play it.
        "/next/live.m3u8" => (
            200,
            PLAYLIST_TYPE,
            next_playlist(started.elapsed()).into_bytes(),
        ),
        "/live.m3u8" => {
            if offline_now(started) {
                if !OFFLINE_ONCE.swap(true, Ordering::Relaxed) {
                    println!("fixture offline");
                    let _ = io::stdout().flush();
                }
                (404, "application/json", USHER_NOT_FOUND.as_bytes().to_vec())
            } else {
                (200, PLAYLIST_TYPE, media_playlist(started).into_bytes())
            }
        }
        "/clean.m3u8" | "/preview.m3u8" => (
            200,
            PLAYLIST_TYPE,
            clean_playlist(started.elapsed()).into_bytes(),
        ),
        _ => match segment_index(path) {
            Some(index) if index < SEGMENTS.len() => (200, "video/mp2t", SEGMENTS[index].to_vec()),
            _ => match ad_index(path) {
                Some(index) => (200, "video/mp2t", SEGMENTS[index % SEGMENTS.len()].to_vec()),
                None => (404, "text/plain", b"not found".to_vec()),
            },
        },
    };
    // Every request gets one line, so a run can show that no ad body was ever
    // fetched while both panes played through a break.
    println!("fixture request {method} {path} {status}");
    let _ = io::stdout().flush();
    respond(&mut stream, status, content_type, &body, head_only);
}

fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8], head_only: bool) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        405 => "Method Not Allowed",
        404 => "Not Found",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    if !head_only {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::{
        MASTER, Phase, RESUME_AT, STALL_LONG_RESUME_AT, Scenario, ad_index, adbreak_playlist,
        clean_playlist, ended_playlist, live_playlist, loop_playlist, phase, preview_playlist,
        request_path, resume_at, resumed_playlist, segment_index, stalled_playlist, stamp,
        timeout_playlist,
    };
    use std::time::Duration;

    #[test]
    fn the_window_holds_the_newest_segment() {
        let text = live_playlist(Duration::ZERO);

        assert_eq!(text.matches("#EXTINF").count(), 1);
        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:2"));
        assert!(!text.contains("#EXT-X-ENDLIST"));
        assert_eq!(text.matches("#EXT-X-PROGRAM-DATE-TIME").count(), 1);
        assert!(text.contains("seg-02.ts\n"));
    }

    #[test]
    fn the_sequence_follows_the_clock() {
        assert!(live_playlist(Duration::ZERO).contains("#EXT-X-MEDIA-SEQUENCE:2"));
        assert!(live_playlist(Duration::from_secs(10)).contains("#EXT-X-MEDIA-SEQUENCE:7"));
        assert!(live_playlist(Duration::from_secs(18)).contains("#EXT-X-MEDIA-SEQUENCE:11"));
    }

    #[test]
    fn the_window_stops_on_the_last_segment() {
        let text = live_playlist(Duration::from_secs(600));
        let entries: Vec<&str> = text.lines().filter(|line| line.contains("seg-")).collect();

        assert_eq!(entries, vec!["seg-11.ts"]);
        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:11"));
        assert!(!text.contains("#EXT-X-DISCONTINUITY"));
    }

    #[test]
    fn every_entry_moves_two_seconds() {
        assert_eq!(stamp(0), "2026-12-10T10:00:00.000Z");
        assert_eq!(stamp(1), "2026-12-10T10:00:02.000Z");
        assert_eq!(stamp(3), "2026-12-10T10:00:06.000Z");
    }

    #[test]
    fn a_segment_path_is_named_by_its_number() {
        assert_eq!(segment_index("/seg-00.ts"), Some(0));
        assert_eq!(segment_index("/seg-11.ts"), Some(11));
        assert_eq!(segment_index("/seg-12.ts"), Some(12));
        assert_eq!(segment_index("/seg-x.ts"), None);
        assert_eq!(segment_index("/other.ts"), None);
    }

    #[test]
    fn the_end_playlist_is_a_real_end() {
        let text = ended_playlist();

        assert!(text.contains("#EXT-X-ENDLIST"));
        assert_eq!(text.matches("#EXTINF").count(), 1);
        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:9"));
        assert!(text.contains("seg-09.ts"));
    }

    #[test]
    fn the_stall_playlist_has_no_endlist() {
        let text = stalled_playlist();

        assert!(!text.contains("#EXT-X-ENDLIST"));
        assert_eq!(text.matches("#EXTINF").count(), 1);
        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:9"));
        assert!(text.contains("seg-09.ts"));
    }

    #[test]
    fn the_resume_playlist_starts_a_new_window() {
        let text = resumed_playlist(RESUME_AT, RESUME_AT);

        assert_eq!(text.matches("#EXTINF").count(), 1);
        assert!(!text.contains("#EXT-X-ENDLIST"));
        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:100"));
        assert!(text.contains("#EXT-X-DISCONTINUITY"));
        assert!(text.contains("2026-12-10T11:00:00.000Z"));
        assert!(text.contains("seg-00.ts"));
    }

    #[test]
    fn the_resume_window_grows_like_live() {
        let text = resumed_playlist(Duration::from_secs(29), RESUME_AT);

        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:102"));
        assert!(text.contains("seg-02.ts"));
        assert!(text.contains("2026-12-10T11:00:04.000Z"));
        assert!(!text.contains("#EXT-X-ENDLIST"));

        // Past the committed media the window keeps advancing, and the
        // segment files cycle, so a long run never stops growing.
        let late = resumed_playlist(Duration::from_secs(600), RESUME_AT);
        assert!(late.contains("#EXT-X-MEDIA-SEQUENCE:387"));
        assert!(late.contains("seg-11.ts"));

        let later = resumed_playlist(Duration::from_secs(602), RESUME_AT);
        assert!(later.contains("#EXT-X-MEDIA-SEQUENCE:388"));
        assert!(later.contains("seg-00.ts"));
    }

    #[test]
    fn the_end_mode_switches_after_ten_seconds() {
        assert_eq!(phase(Duration::from_secs(14), RESUME_AT), Phase::Live);
        assert_eq!(phase(Duration::from_secs(15), RESUME_AT), Phase::Ended);
        assert_eq!(phase(Duration::from_secs(24), RESUME_AT), Phase::Ended);
        assert_eq!(phase(Duration::from_secs(25), RESUME_AT), Phase::Resumed);
    }

    #[test]
    fn the_long_stall_holds_the_window_past_the_stall_limit() {
        assert_eq!(resume_at(Scenario::StallLong), STALL_LONG_RESUME_AT);
        assert_eq!(resume_at(Scenario::Stall), RESUME_AT);
        assert_eq!(
            phase(Duration::from_secs(35), STALL_LONG_RESUME_AT),
            Phase::Ended
        );
        assert_eq!(
            phase(Duration::from_secs(40), STALL_LONG_RESUME_AT),
            Phase::Resumed
        );

        let text = resumed_playlist(Duration::from_secs(40), STALL_LONG_RESUME_AT);
        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:100"));
        assert!(text.contains("#EXT-X-DISCONTINUITY"));
        assert!(text.contains("seg-00.ts"));
    }

    #[test]
    fn the_ad_break_runs_ads_then_returns_ahead() {
        let pre = adbreak_playlist(Duration::ZERO);
        assert!(pre.contains("#EXT-X-MEDIA-SEQUENCE:200"));
        assert!(pre.contains("seg-00.ts"));
        assert!(!pre.contains("#EXT-X-CUE-OUT"));
        assert!(!pre.contains("#EXT-X-DISCONTINUITY-SEQUENCE"));

        let first_ad = adbreak_playlist(Duration::from_secs(10));
        assert!(first_ad.contains("#EXT-X-MEDIA-SEQUENCE:204"));
        assert!(first_ad.contains("seg-04.ts"));
        assert!(first_ad.contains("#EXT-X-DISCONTINUITY\n"));
        assert!(first_ad.contains("#EXT-X-CUE-OUT:10.000"));
        assert!(first_ad.contains("ad-00.ts"));

        let post = adbreak_playlist(Duration::from_secs(20));
        assert!(post.contains("#EXT-X-MEDIA-SEQUENCE:209"));
        assert!(post.contains("#EXT-X-DISCONTINUITY-SEQUENCE:1"));
        assert!(post.contains("#EXT-X-CUE-IN"));
        assert!(post.contains("seg-10.ts"));
        assert!(post.contains("10:00:20.000Z"));

        let after = adbreak_playlist(Duration::from_secs(24));
        assert!(after.contains("#EXT-X-MEDIA-SEQUENCE:211"));
        assert!(after.contains("#EXT-X-DISCONTINUITY-SEQUENCE:2"));
        assert!(!after.contains("#EXT-X-CUE"));
    }

    #[test]
    fn the_preview_break_holds_the_ads_past_the_upgrade() {
        let first = preview_playlist(Duration::from_secs(10));
        assert!(first.contains("#EXT-X-CUE-OUT:20.000"));
        assert!(first.contains("ad-00.ts"));
        let last = preview_playlist(Duration::from_secs(28));
        assert!(last.contains("ad-09.ts"));
        assert!(!last.contains("#EXT-X-CUE-IN"));
        let back = preview_playlist(Duration::from_secs(30));
        assert!(back.contains("#EXT-X-CUE-IN"));
        assert!(back.contains("seg-03.ts"));
    }

    #[test]
    fn the_timeout_break_never_returns() {
        let start = timeout_playlist(Duration::from_secs(10));
        assert!(start.contains("#EXT-X-CUE-OUT:600.000"));
        assert!(start.contains("ad-00.ts"));
        let later = timeout_playlist(Duration::from_secs(60));
        assert!(later.contains("ad-25.ts"));
        assert!(!later.contains("#EXT-X-CUE-IN"));
        assert!(!later.contains("seg-"));
    }

    #[test]
    fn the_clean_window_holds_the_content_the_break_replaced() {
        let clean = clean_playlist(Duration::from_secs(10));
        assert!(clean.contains("#EXT-X-MEDIA-SEQUENCE:504"));
        assert!(clean.contains("seg-04.ts"));
        assert!(clean.contains("seg-05.ts"));
        assert!(!clean.contains("CUE"));
        assert!(!clean.contains("ad-"));
    }

    #[test]
    fn an_ad_segment_path_is_named_by_its_number() {
        assert_eq!(ad_index("/ad-00.ts"), Some(0));
        assert_eq!(ad_index("/ad-04.ts"), Some(4));
        assert_eq!(ad_index("/seg-00.ts"), None);
    }

    #[test]
    fn the_loop_playlist_repeats_a_segment_once() {
        let first = loop_playlist(Duration::ZERO);
        let second = loop_playlist(Duration::from_secs(2));

        assert!(first.contains("#EXT-X-MEDIA-SEQUENCE:2"));
        assert!(second.contains("#EXT-X-MEDIA-SEQUENCE:3"));
        assert!(first.contains("seg-01.ts"));
        assert!(second.contains("seg-01.ts"));
        assert_ne!(
            first
                .lines()
                .find(|line| line.contains("PROGRAM-DATE-TIME")),
            second
                .lines()
                .find(|line| line.contains("PROGRAM-DATE-TIME"))
        );
    }

    #[test]
    fn the_loop_playlist_keeps_moving_past_the_segment_count() {
        let text = loop_playlist(Duration::from_secs(70));

        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:37"));
        assert!(text.contains("seg-06.ts"));
        assert!(!text.contains("#EXT-X-ENDLIST"));
    }

    #[test]
    fn request_path_drops_the_query_and_keeps_the_path() {
        assert_eq!(request_path("GET /ad-01.ts HTTP/1.1"), "/ad-01.ts");
        assert_eq!(
            request_path("GET /live.m3u8?token=abc&x=1 HTTP/1.1"),
            "/live.m3u8"
        );
        assert_eq!(request_path(""), "");
        assert_eq!(request_path("garbage"), "");
    }

    #[test]
    fn the_master_names_one_rendition() {
        assert!(MASTER.contains("BANDWIDTH=400000"));
        assert!(MASTER.contains("RESOLUTION=320x180"));
        assert!(MASTER.contains("\nlive.m3u8\n"));
    }
}
