//! The end of a kept-open live file, played by the pinned mpv.
//!
//! `cargo test -p spectate-player --test eof_reconnect -- --ignored --nocapture`
//!
//! mpv with `--keep-open` holds the last frame and sends no `end-file`; it
//! reports `eof-reached` instead. This proves that signal arrives and that
//! loading the same playlist again fires `file-loaded` and plays, which is
//! the reconnect the app performs.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use spectate_player::{Event, Mpv, MpvOptions, VideoBackend};
use url::Url;

fn mpv_path() -> PathBuf {
    std::env::var("SPECTATE_MPV")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/mpv/mpv.exe")
        })
}

#[test]
#[ignore = "runs ffmpeg and the pinned mpv"]
fn eof_is_reported_and_the_same_playlist_loads_again() {
    let dir = std::env::temp_dir().join(format!("spectate-eof-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp directory");

    let playlist = dir.join("live.m3u8");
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
            "6",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "30",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-f",
            "hls",
            "-hls_time",
            "1",
            "-hls_playlist_type",
            "vod",
            "-hls_segment_filename",
        ])
        .arg(dir.join("seg-%03d.ts"))
        .arg(&playlist)
        .output()
        .expect("ffmpeg did not start");
    assert!(
        output.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let url = Url::from_file_path(&playlist).expect("a file URL");
    let mut options = MpvOptions::new(mpv_path());
    options.audio = false;
    options.video = false;

    let mut mpv = Mpv::spawn(options).expect("mpv");
    mpv.load(&url, false).expect("load");

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut reached = false;
    let mut end_file = false;
    while Instant::now() < deadline && !reached {
        while let Some(event) = mpv.try_event() {
            match event {
                Event::PropertyChange { name, value }
                    if name == "eof-reached" && value.as_bool() == Some(true) =>
                {
                    reached = true;
                }
                Event::EndFile { .. } => end_file = true,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    // Everything the first play queued belongs to the old file.
    while mpv.try_event().is_some() {}

    assert!(reached, "keep-open never reported eof-reached");
    assert!(!end_file, "keep-open must hold the file, not unload it");

    mpv.load(&url, false).expect("reload");

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut loaded = false;
    let mut played = false;
    while Instant::now() < deadline && !(loaded && played) {
        while let Some(event) = mpv.try_event() {
            match event {
                Event::FileLoaded => loaded = true,
                Event::PlaybackRestart => played = true,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    drop(mpv);
    let _ = std::fs::remove_dir_all(&dir);

    assert!(loaded, "the reload produced no file-loaded");
    assert!(played, "the reload produced no playback-restart");
}
