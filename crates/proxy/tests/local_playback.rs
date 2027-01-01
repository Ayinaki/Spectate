//! A local end-to-end pass: ffmpeg generates a small HLS stream, the proxy
//! splices a scripted break into one synthetic playlist, and the pinned mpv
//! plays it. No Twitch, no live break.
//!
//! `cargo test -p spectate-proxy --test local_playback -- --ignored --nocapture`
//!
//! It asserts the M4 exit criteria that can be checked locally: entering and
//! leaving the break stalls playback for less than 500 ms, and a 60 second
//! seek back resumes. The proxy window is 120 s and mpv's demuxer cache is
//! small on purpose, so the seek has to come from the proxy. The pipeline
//! runs with `video=false` and `audio=false`, so the first frame is the first
//! decoded frame; rendering and A/V sync are not measured.
//!
//! The third test is the DVR proof run: it checks that the player stores the
//! seekable range mpv reports in `demuxer-cache-state` and that `duration`
//! exists over a dated growing playlist, seeks back inside the window, and
//! holds the window to check that a paused segment survives the prune.
//!
//! `cargo test -p spectate-proxy --test local_playback dvr_proof -- --ignored --nocapture`

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use spectate_player::{Event, Mpv, MpvOptions, VideoBackend};
use spectate_proxy::{Error, Proxy, ProxyConfig, Upstream};
use spectate_twitch::{MediaPlaylist, Variant, parse_media};
use url::Url;

/// The normal session carries ads on these segment indices.
const BREAK: std::ops::Range<usize> = 10..20;
/// The proxy polls quickly so the scripted break appears promptly.
const POLL: Duration = Duration::from_millis(50);

struct Local {
    dir: PathBuf,
    segments: usize,
    started: Instant,
}

impl Local {
    fn stamp(index: usize) -> String {
        let seconds = 10 * 3_600 + index * 2;
        format!(
            "2026-11-29T{:02}:{:02}:{:02}.000Z",
            seconds / 3_600,
            (seconds % 3_600) / 60,
            seconds % 60
        )
    }

    fn live(&self) -> usize {
        4 + (self.started.elapsed().as_secs_f64() / 2.0).floor() as usize
    }
}

impl Upstream for Local {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let clean = url.path().contains("/clean/");
        let mut live = self.live().min(self.segments - 1);
        // The first ad-free polls trail the backup by two segments.
        if !clean && (BREAK.end..BREAK.end + 4).contains(&live) {
            live = live.saturating_sub(2).max(BREAK.end - 1);
        }
        let start = live.saturating_sub(12);
        let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n");
        text.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{start}\n"));

        for index in start..=live {
            let ad = !clean && BREAK.contains(&index);
            let title = if ad {
                format!("ad{index}")
            } else {
                "live".to_string()
            };
            text.push_str(&format!(
                "#EXT-X-PROGRAM-DATE-TIME:{}\n#EXTINF:2.000,{title}\nseg-{index:03}.ts\n",
                Self::stamp(index)
            ));
        }

        parse_media(&text, url).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        let name = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .ok_or_else(|| Error::Upstream("no segment name".to_string()))?;

        std::fs::read(self.dir.join(name)).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn clean_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<spectate_proxy::CleanSession, Error> {
        Ok(spectate_proxy::CleanSession {
            variant: variant(),
            url: Url::parse("https://local.test/clean/live.m3u8").unwrap(),
        })
    }

    fn preview_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<spectate_proxy::CleanSession, Error> {
        Err(Error::Upstream("no preview in the local test".to_string()))
    }
}

fn variant() -> Variant {
    Variant {
        id: "source".to_string(),
        bitrate_kbps: 1_400,
        codecs: "avc1.4d401e,mp4a.40.2".to_string(),
        resolution: Some((640, 360)),
        frame_rate: Some(30.0),
        url: Url::parse("https://local.test/normal/live.m3u8").unwrap(),
    }
}

fn master() -> &'static str {
    "#EXTM3U\n#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID=\"chunked\",NAME=\"source\",AUTOSELECT=YES,DEFAULT=YES\n#EXT-X-STREAM-INF:BANDWIDTH=1400000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\",VIDEO=\"chunked\"\nhttps://local.test/normal/live.m3u8\n"
}

fn generate(dir: &Path) -> Result<usize, String> {
    let output = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "130",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "60",
            "-keyint_min",
            "60",
            "-sc_threshold",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-b:v",
            "1200k",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-f",
            "hls",
            "-hls_time",
            "2",
            "-hls_list_size",
            "0",
            "-hls_flags",
            "independent_segments",
            "-hls_segment_filename",
        ])
        .arg(dir.join("seg-%03d.ts"))
        .arg(dir.join("source.m3u8"))
        .output()
        .map_err(|err| format!("ffmpeg did not start: {err}"))?;

    if !output.status.success() {
        return Err(format!(
            "ffmpeg failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let segments = std::fs::read_dir(dir)
        .map_err(|err| err.to_string())?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("seg-"))
        .count();

    if segments < 40 {
        return Err(format!("only {segments} segments were generated"));
    }

    Ok(segments)
}

fn mpv_path() -> PathBuf {
    std::env::var("SPECTATE_MPV")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/mpv/mpv.exe")
        })
}

#[test]
#[ignore = "runs ffmpeg and mpv; takes about two minutes"]
fn mpv_plays_through_a_synthetic_break_and_seeks_back() {
    let dir = std::env::temp_dir().join(format!("spectate-hls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp directory");

    let segments = generate(&dir).expect("the generated stream");
    println!("generated {segments} segments");

    let upstream = std::sync::Arc::new(Local {
        dir: dir.clone(),
        segments,
        started: Instant::now(),
    });
    let proxy = Proxy::start(ProxyConfig {
        channel: "local".to_string(),
        index: 0,
        variant: variant(),
        normal_url: Url::parse("https://local.test/normal/live.m3u8").unwrap(),
        master_text: master().to_string(),
        upstream,
        window: Duration::from_secs(120),
        poll: POLL,
        break_timeout: Duration::from_secs(5),
        #[cfg(debug_assertions)]
        fault_after: None,
    })
    .expect("the proxy");

    let mut options = MpvOptions::new(mpv_path());
    // Measure decoding, not rendering, and force a seek to leave the demuxer
    // cache so the proxy's window has to serve it.
    options.audio = false;
    options.video = false;
    options.demuxer_max_bytes = 6 * 1024 * 1024;

    let mut mpv = Mpv::spawn(options).expect("mpv");
    mpv.load(proxy.playlist_url(), false).expect("load");

    let started = Instant::now();
    let mut first_decoded_frame = None;
    let mut previous = 0.0_f64;
    let mut stalled: Option<Instant> = None;
    let mut longest: Duration = Duration::ZERO;
    let mut break_seen = false;
    let mut break_ms = None;
    let mut seek: Option<(Instant, f64, f64, Option<Duration>)> = None;

    while started.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(100));

        while let Some(event) = mpv.try_event() {
            if let Event::PropertyChange { name, value } = event
                && (name == "width" || name == "height")
                && value.as_u64().is_some_and(|size| size > 0)
            {
                first_decoded_frame.get_or_insert(started.elapsed());
            }
        }

        let status = proxy.status();
        if status.in_break {
            break_seen = true;
        }
        if break_ms.is_none() {
            break_ms = status.break_ms;
        }

        let time = mpv.stats().time_pos.unwrap_or(previous);
        // Ignore mpv's startup buffering: the splice is what matters.
        if time > previous + 0.01 {
            if let Some(since) = stalled.take()
                && seek.is_none()
            {
                longest = longest.max(since.elapsed());
            }
        } else if stalled.is_none() && seek.is_none() && time > 5.0 {
            stalled = Some(Instant::now());
        }
        previous = time;

        if seek.is_none() && started.elapsed() >= Duration::from_secs(95) && time > 60.0 {
            let target = time - 60.0;
            if mpv.seek(target).is_ok() {
                println!("seek back 60 s from {time:.1} s to {target:.1} s");
                seek = Some((Instant::now(), target, time, None));
            }
        }

        if let Some((issued, target, last, resumed)) = seek.as_mut()
            && resumed.is_none()
            && time >= *target
            && time > *last
        {
            *resumed = Some(issued.elapsed());
            println!(
                "seek back 60 s resumed in {} ms",
                issued.elapsed().as_millis()
            );
        }
        if let Some((_, _, last, _)) = seek.as_mut() {
            *last = time;
        }
    }

    let status = proxy.status();
    let resumed = seek.as_ref().and_then(|(_, _, _, resumed)| *resumed);
    println!(
        "first decoded frame: {:?}\nbreak seen: {break_seen} (proxy splice {break_ms:?})\nlongest stall: {} ms\nseek: {resumed:?}\nsegments: {}",
        first_decoded_frame,
        longest.as_millis(),
        status.segments
    );

    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        first_decoded_frame.is_some(),
        "mpv never reported a decoded frame size"
    );
    assert!(break_seen, "the synthetic break was never detected");
    assert!(
        !status.in_break,
        "playback never returned to the main stream"
    );
    assert!(
        break_ms.is_some_and(|ms| ms < 5_000),
        "clean playback did not follow the detection: {break_ms:?}"
    );
    assert!(
        longest < Duration::from_millis(500),
        "playback stalled for {} ms through the break",
        longest.as_millis()
    );
    assert!(resumed.is_some(), "the 60 second seek back never resumed");
}

/// An fMP4 window whose init section sits behind 512 bytes of prefix in one
/// upstream file. Only the tagged slice is a valid init, so mpv can decode a
/// frame only when the proxy serves exactly that slice.
const INIT_PREFIX: usize = 512;

struct Fmp4 {
    dir: PathBuf,
    init: usize,
    segments: usize,
}

impl Upstream for Fmp4 {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n");
        text.push_str(&format!(
            "#EXT-X-MAP:URI=\"init-prefixed.mp4\",BYTERANGE=\"{}@{INIT_PREFIX}\"\n",
            self.init
        ));
        let seconds = 10 * 3_600;
        for index in 0..self.segments {
            let seconds = seconds + index * 2;
            text.push_str(&format!(
                "#EXT-X-PROGRAM-DATE-TIME:2026-11-29T{:02}:{:02}:{:02}.000Z\n#EXTINF:2.000,live\nseg-{index:03}.m4s\n",
                seconds / 3_600,
                (seconds % 3_600) / 60,
                seconds % 60
            ));
        }

        parse_media(&text, url).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        let name = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .ok_or_else(|| Error::Upstream("no segment name".to_string()))?;

        std::fs::read(self.dir.join(name)).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn clean_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<spectate_proxy::CleanSession, Error> {
        Err(Error::Upstream(
            "no clean session in the fMP4 test".to_string(),
        ))
    }

    fn preview_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<spectate_proxy::CleanSession, Error> {
        Err(Error::Upstream("no preview in the fMP4 test".to_string()))
    }
}

fn generate_fmp4(dir: &Path) -> Result<(usize, usize), String> {
    let output = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "20",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "60",
            "-keyint_min",
            "60",
            "-sc_threshold",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-f",
            "hls",
            "-hls_time",
            "2",
            "-hls_list_size",
            "0",
            "-hls_segment_type",
            "fmp4",
            "-hls_fmp4_init_filename",
        ])
        .arg(dir.join("init.mp4"))
        .arg("-hls_segment_filename")
        .arg(dir.join("seg-%03d.m4s"))
        .arg(dir.join("source.m3u8"))
        .output()
        .map_err(|err| format!("ffmpeg did not start: {err}"))?;

    if !output.status.success() {
        return Err(format!(
            "ffmpeg failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let init = std::fs::read(dir.join("init.mp4")).map_err(|err| err.to_string())?;
    let mut prefixed = vec![0_u8; INIT_PREFIX];
    prefixed.extend_from_slice(&init);
    std::fs::write(dir.join("init-prefixed.mp4"), prefixed).map_err(|err| err.to_string())?;

    let segments = std::fs::read_dir(dir)
        .map_err(|err| err.to_string())?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("seg-"))
        .count();

    if segments < 8 {
        return Err(format!("only {segments} segments were generated"));
    }

    Ok((init.len(), segments))
}

fn fmp4_variant() -> Variant {
    Variant {
        id: "source".to_string(),
        bitrate_kbps: 240,
        codecs: "avc1.4d401e,mp4a.40.2".to_string(),
        resolution: Some((320, 180)),
        frame_rate: Some(30.0),
        url: Url::parse("https://local.test/normal/live.m3u8").unwrap(),
    }
}

fn fmp4_master() -> &'static str {
    "#EXTM3U\n#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID=\"chunked\",NAME=\"source\",AUTOSELECT=YES,DEFAULT=YES\n#EXT-X-STREAM-INF:BANDWIDTH=240000,RESOLUTION=320x180,CODECS=\"avc1.4d401e,mp4a.40.2\",VIDEO=\"chunked\"\nhttps://local.test/normal/live.m3u8\n"
}

#[test]
#[ignore = "runs ffmpeg and mpv; takes about half a minute"]
fn mpv_decodes_an_fmp4_window_with_a_byte_ranged_init() {
    let dir = std::env::temp_dir().join(format!("spectate-fmp4-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp directory");

    let (init, segments) = generate_fmp4(&dir).expect("the generated fMP4 stream");
    println!("generated {segments} segments with a {init} byte init");

    let proxy = Proxy::start(ProxyConfig {
        channel: "local-fmp4".to_string(),
        index: 0,
        variant: fmp4_variant(),
        normal_url: Url::parse("https://local.test/normal/live.m3u8").unwrap(),
        master_text: fmp4_master().to_string(),
        upstream: std::sync::Arc::new(Fmp4 {
            dir: dir.clone(),
            init,
            segments,
        }),
        window: Duration::from_secs(120),
        poll: POLL,
        break_timeout: Duration::from_secs(5),
        #[cfg(debug_assertions)]
        fault_after: None,
    })
    .expect("the proxy");

    let mut options = MpvOptions::new(mpv_path());
    options.audio = false;
    options.video = false;
    options.demuxer_max_bytes = 6 * 1024 * 1024;

    let mut mpv = Mpv::spawn(options).expect("mpv");
    mpv.load(proxy.playlist_url(), false).expect("load");

    let started = Instant::now();
    let mut decoded = false;
    while started.elapsed() < Duration::from_secs(25) {
        std::thread::sleep(Duration::from_millis(100));
        while let Some(event) = mpv.try_event() {
            if let Event::PropertyChange { name, value } = event
                && (name == "width" || name == "height")
                && value.as_u64().is_some_and(|size| size > 0)
            {
                decoded = true;
            }
        }
        if decoded {
            break;
        }
    }
    assert!(decoded, "mpv never decoded a frame through the sliced init");

    std::thread::sleep(Duration::from_secs(2));
    let position = mpv.stats().time_pos;
    println!("decoded a frame; position after two seconds: {position:?}");
    assert!(
        position.is_some_and(|time| time > 0.5),
        "playback did not advance through the sliced init"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// The DVR proof window. Small enough that a pause outlives it in a short run.
const PROOF_WINDOW: Duration = Duration::from_secs(20);

/// A growing live source with no ads: the newest ten segments, dated, so the
/// proxy writes `#EXT-X-PROGRAM-DATE-TIME` on the window start.
struct Growing {
    dir: PathBuf,
    segments: usize,
    started: Instant,
}

impl Upstream for Growing {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let live = 1 + (self.started.elapsed().as_secs_f64() / 2.0).floor() as usize;
        let live = live.min(self.segments - 1);
        let start = live.saturating_sub(9);
        let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n");
        text.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{start}\n"));

        for index in start..=live {
            text.push_str(&format!(
                "#EXT-X-PROGRAM-DATE-TIME:{}\n#EXTINF:2.000,live\nseg-{index:03}.ts\n",
                Local::stamp(index)
            ));
        }

        parse_media(&text, url).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        let name = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .ok_or_else(|| Error::Upstream("no segment name".to_string()))?;

        std::fs::read(self.dir.join(name)).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn clean_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<spectate_proxy::CleanSession, Error> {
        Err(Error::Upstream(
            "no clean session in the dvr test".to_string(),
        ))
    }

    fn preview_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<spectate_proxy::CleanSession, Error> {
        Err(Error::Upstream("no preview in the dvr test".to_string()))
    }
}

/// A second client on mpv's own ipc pipe, so the test can read properties the
/// player never asks for. mpv accepts more than one client and sends events to
/// each, so replies are matched by request id.
struct Ipc {
    reader: std::io::BufReader<std::fs::File>,
    next: u64,
}

impl Ipc {
    fn open(pipe: &str) -> Self {
        let path = format!(r"\\.\pipe\{pipe}");
        let deadline = Instant::now() + Duration::from_secs(5);

        loop {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
            {
                Ok(file) => {
                    return Self {
                        reader: std::io::BufReader::new(file),
                        next: 1,
                    };
                }
                Err(err) => {
                    assert!(Instant::now() < deadline, "mpv ipc never opened: {err}");
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    /// One `get_property`; returns mpv's raw reply line with its parsed value.
    fn property(&mut self, name: &str) -> (String, serde_json::Value) {
        self.command(&format!("[\"get_property\",\"{name}\"]"))
    }

    fn command(&mut self, command: &str) -> (String, serde_json::Value) {
        use std::io::{BufRead, Write};

        let request = self.next;
        self.next += 1;
        let line = format!("{{\"command\":{command},\"request_id\":{request}}}\n");
        self.reader
            .get_mut()
            .write_all(line.as_bytes())
            .expect("ipc write");
        self.reader.get_mut().flush().expect("ipc flush");

        loop {
            let mut reply = String::new();
            let read = self.reader.read_line(&mut reply).expect("ipc read");
            assert!(read > 0, "mpv closed the ipc while answering {command}");
            let Ok(value) = serde_json::from_str::<serde_json::Value>(reply.trim()) else {
                continue;
            };
            if value.get("request_id").and_then(|id| id.as_u64()) == Some(request) {
                return (reply.trim().to_string(), value);
            }
        }
    }
}

/// The proxy's media playlist for one variant index.
fn media_url(proxy: &Proxy, index: usize) -> Url {
    let token = proxy
        .playlist_url()
        .path()
        .split('/')
        .nth(1)
        .expect("a run token");

    proxy
        .playlist_url()
        .join(&format!("/{token}/v/{index}/live.m3u8"))
        .expect("the media url")
}

fn fetch_playlist(url: &Url) -> String {
    use std::io::{Read, Write};

    let host = url.host_str().expect("a host");
    let port = url.port().expect("a port");
    let mut stream = std::net::TcpStream::connect((host, port)).expect("the proxy socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a read timeout");
    write!(
        stream,
        "GET {} HTTP/1.1\r\nHost: proxy\r\nConnection: close\r\n\r\n",
        url.path()
    )
    .expect("the request");

    let mut response = String::new();
    stream.read_to_string(&mut response).expect("the body");
    let (_, body) = response.split_once("\r\n\r\n").expect("a playlist body");
    body.to_string()
}

fn playlist_uris(body: &str) -> Vec<String> {
    body.lines()
        .filter(|line| line.contains("/seg/"))
        .map(str::to_string)
        .collect()
}

fn playlist_seconds(body: &str) -> f64 {
    body.lines()
        .filter_map(|line| line.strip_prefix("#EXTINF:"))
        .filter_map(|rest| rest.split(',').next())
        .filter_map(|seconds| seconds.parse::<f64>().ok())
        .sum()
}

#[test]
#[ignore = "runs ffmpeg and mpv; takes about two minutes"]
fn dvr_proof_reports_a_range_keeps_a_seek_and_holds_a_pause() {
    let dir = std::env::temp_dir().join(format!("spectate-dvr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp directory");

    let segments = generate(&dir).expect("the generated stream");
    println!("generated {segments} segments");

    let proxy = Proxy::start(ProxyConfig {
        channel: "local-dvr".to_string(),
        index: 0,
        variant: variant(),
        normal_url: Url::parse("https://local.test/normal/live.m3u8").unwrap(),
        master_text: master().to_string(),
        upstream: Arc::new(Growing {
            dir: dir.clone(),
            segments,
            started: Instant::now(),
        }),
        window: PROOF_WINDOW,
        poll: POLL,
        break_timeout: Duration::from_secs(5),
        #[cfg(debug_assertions)]
        fault_after: None,
    })
    .expect("the proxy");
    let media = media_url(&proxy, 0);

    let mut options = MpvOptions::new(mpv_path());
    // Headless, so the run is silent and opens no window.
    options.audio = false;
    options.video = false;
    options.demuxer_max_bytes = 6 * 1024 * 1024;
    let pipe = options.pipe_name.clone();

    let mut mpv = Mpv::spawn(options).expect("mpv");
    mpv.load(proxy.playlist_url(), false).expect("load");
    let mut ipc = Ipc::open(&pipe);

    let started = Instant::now();
    while mpv.stats().time_pos.unwrap_or(0.0) < 16.0 {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "playback never reached 16 seconds"
        );
        std::thread::sleep(Duration::from_millis(100));
        while mpv.try_event().is_some() {}
    }

    // The player observes `demuxer-cache-state`, id 17, and reads the ranges
    // out of it. A direct read of `seekable-ranges` still answers, but the
    // observe of it never carried data, so this is the property that matters.
    let range_deadline = Instant::now() + Duration::from_secs(30);
    let range = loop {
        if let Some(range) = mpv.stats().seekable {
            break range;
        }
        assert!(
            Instant::now() < range_deadline,
            "the player stored no seekable range from demuxer-cache-state"
        );
        std::thread::sleep(Duration::from_millis(100));
        while mpv.try_event().is_some() {}
    };
    assert!(
        range.end > range.start,
        "the player stored an empty range: {range:?}"
    );
    println!(
        "player stats seekable range: {:.3} s to {:.3} s",
        range.start, range.end
    );

    let (ranges_raw, _ranges) = ipc.property("seekable-ranges");
    let (state_raw, _state) = ipc.property("demuxer-cache-state");
    let (duration_raw, duration) = ipc.property("duration");
    let (seekable_raw, seekable) = ipc.property("seekable");
    let status = proxy.status();
    println!("seekable-ranges raw: {ranges_raw}");
    println!("demuxer-cache-state raw: {state_raw}");
    println!("duration raw: {duration_raw}");
    println!("seekable raw: {seekable_raw}");
    println!(
        "proxy window at 16 s: {} segments, {:.1} s",
        status.segments, status.window.seconds
    );

    // Step 1: a seek back inside the reported range lands and keeps playing.
    let before = mpv.stats().time_pos.unwrap_or(0.0);
    let target = if range.start + 4.0 < before {
        range.start + 2.0
    } else {
        (before - 6.0).max(0.0)
    };
    mpv.seek(target).expect("seek");
    println!("seek from {before:.2} s to {target:.2} s");

    let seek_started = Instant::now();
    let mut landed = None;
    let mut resumed = None;
    while seek_started.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(100));
        while mpv.try_event().is_some() {}
        let time = mpv.stats().time_pos.unwrap_or(0.0);
        if landed.is_none() && time <= target + 1.0 {
            landed = Some(time);
        }
        if let Some(landed) = landed
            && time > landed + 2.0
        {
            resumed = Some((time, seek_started.elapsed()));
            break;
        }
    }
    println!("landed at {landed:?}, playing again at {resumed:?}");

    // Step 2: pause, hold the window, and check the pause survives a window.
    mpv.set_paused(true).expect("pause");
    std::thread::sleep(Duration::from_millis(500));
    let paused = mpv.stats().time_pos.unwrap_or(0.0);
    proxy.hold(true);
    let held_body = fetch_playlist(&media);
    let held_uris = playlist_uris(&held_body);
    let held_seconds = playlist_seconds(&held_body);
    println!(
        "paused at {paused:.2} s; playlist at hold: {} segments, {:.1} s",
        held_uris.len(),
        held_seconds
    );

    std::thread::sleep(PROOF_WINDOW + Duration::from_secs(6));
    let grown_body = fetch_playlist(&media);
    let grown_uris = playlist_uris(&grown_body);
    let grown_seconds = playlist_seconds(&grown_body);
    let (held_state_raw, _) = ipc.property("demuxer-cache-state");
    println!(
        "while held: {} segments, {:.1} s, oldest kept: {}",
        grown_uris.len(),
        grown_seconds,
        grown_uris.first() == held_uris.first()
    );
    println!("demuxer-cache-state while paused: {held_state_raw}");

    proxy.hold(false);
    std::thread::sleep(Duration::from_secs(3));
    let pruned_body = fetch_playlist(&media);
    let pruned_uris = playlist_uris(&pruned_body);
    let pruned_seconds = playlist_seconds(&pruned_body);
    println!(
        "after release: {} segments, {:.1} s, oldest still there: {}",
        pruned_uris.len(),
        pruned_seconds,
        pruned_uris.first() == held_uris.first()
    );
    let _ = std::fs::remove_dir_all(&dir);

    // The range the app would act on after the hold: the player's own struct,
    // not the raw reply the test read.
    assert!(
        mpv.stats()
            .seekable
            .is_some_and(|range| range.end > range.start),
        "the player lost its seekable range through the hold: {held_state_raw}"
    );
    assert!(
        duration["data"]
            .as_f64()
            .is_some_and(|duration| duration > 0.0),
        "mpv reported no duration: {duration_raw}"
    );
    assert_eq!(
        seekable["data"].as_bool(),
        Some(true),
        "mpv does not treat the proxy playlist as seekable: {seekable_raw}"
    );
    assert!(landed.is_some(), "the seek never moved the playhead");
    assert!(resumed.is_some(), "playback never continued after the seek");
    assert!(
        grown_seconds >= paused + 2.0,
        "the paused playhead left the held window: {paused:.1} s in {grown_seconds:.1} s"
    );
    assert_eq!(
        grown_uris.first(),
        held_uris.first(),
        "the held window pruned its oldest segment"
    );
    assert_ne!(
        pruned_uris.first(),
        held_uris.first(),
        "the window did not prune after the hold was released"
    );
}
