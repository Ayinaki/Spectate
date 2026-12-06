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
        let live = self.live().min(self.segments - 1);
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
