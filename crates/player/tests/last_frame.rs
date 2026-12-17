//! The last frame after a segment source fails, played by the pinned mpv.
//!
//! `cargo test -p spectate-player --test last_frame -- --ignored --nocapture`
//!
//! The app asks mpv for a screenshot when a live file ends so the shell can
//! hold the last picture through a reconnect. This proves the screenshot is
//! still written after the segment source fails and the file ends.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Serve the fixture directory over loopback. Once `fail` is set, every
/// request answers 404, the way a live stream's segment source fails: the next
/// segment fetch returns an error and the player reaches the end.
fn serve(
    dir: PathBuf,
    fail: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) -> (Url, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
    listener
        .set_nonblocking(true)
        .expect("a non-blocking listener");
    let port = listener.local_addr().expect("a loopback address").port();
    let handle = std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => handle_request(stream, &dir, &fail),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    (
        Url::parse(&format!("http://127.0.0.1:{port}/live.m3u8")).expect("a URL"),
        handle,
    )
}

fn handle_request(mut stream: TcpStream, dir: &Path, fail: &AtomicBool) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut request = [0u8; 1024];
    let Ok(read) = stream.read(&mut request) else {
        return;
    };
    let text = String::from_utf8_lossy(&request[..read]);
    let path = text
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    let name = path.trim_start_matches('/');
    let valid = !name.is_empty() && !name.contains('/') && !name.contains("..");
    let file = dir.join(name);
    let body = if fail.load(Ordering::Relaxed) || !valid {
        None
    } else {
        // Slow the segment source so a failure lands while mpv is still
        // reading, not after the whole fixture sits in its cache.
        if !name.ends_with(".m3u8") {
            std::thread::sleep(Duration::from_millis(100));
        }
        std::fs::read(&file).ok()
    };
    let response = match body {
        Some(bytes) => {
            let kind = if name.ends_with(".m3u8") {
                "application/vnd.apple.mpegurl"
            } else {
                "video/mp2t"
            };
            let mut head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: {kind}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .into_bytes();
            head.extend_from_slice(&bytes);
            head
        }
        None => {
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        }
    };
    let _ = stream.write_all(&response);
    let _ = stream.flush();
}

fn write_fixture(dir: &Path) -> PathBuf {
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
            "30",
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
    playlist
}

fn is_png(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    bytes.len() > 8 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
}

#[test]
#[ignore = "runs ffmpeg and the pinned mpv"]
fn a_segment_failure_keeps_the_last_frame() {
    let dir = std::env::temp_dir().join(format!("spectate-last-frame-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp directory");
    write_fixture(&dir);

    let fail = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let (url, server) = serve(dir.clone(), Arc::clone(&fail), Arc::clone(&stop));

    let mut options = MpvOptions::new(mpv_path());
    options.audio = false;
    options.video = false;
    let mut mpv = Mpv::spawn(options).expect("mpv");
    mpv.load(&url, false).expect("load");

    // Wait until a frame has been painted before the source fails.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut painted = false;
    let mut saw_time = false;
    while Instant::now() < deadline && !saw_time {
        while let Some(event) = mpv.try_event() {
            match event {
                Event::PlaybackRestart => painted = true,
                Event::PropertyChange { name, value }
                    if name == "time-pos" && value.as_f64().is_some_and(|time| time > 0.2) =>
                {
                    saw_time = true;
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(painted && saw_time, "the fixture never painted a frame");

    // The segment source fails: every later request is a 404.
    fail.store(true, Ordering::Relaxed);

    // With keep-open mpv holds the file and reports eof-reached rather than
    // end-file, so either signal counts as the end of playback.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut ended = false;
    while Instant::now() < deadline && !ended {
        while let Some(event) = mpv.try_event() {
            match event {
                Event::EndFile { .. } => ended = true,
                Event::PropertyChange { name, value }
                    if name == "eof-reached" && value.as_bool() == Some(true) =>
                {
                    ended = true;
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ended, "the failed source never ended the file");

    let shot = dir.join("last-frame.png");
    mpv.screenshot_to_file(&shot).expect("screenshot command");

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !is_png(&shot) {
        std::thread::sleep(Duration::from_millis(25));
    }
    let written = is_png(&shot);

    drop(mpv);
    stop.store(true, Ordering::Relaxed);
    let _ = server.join();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        written,
        "the last frame screenshot was not written after the segment failure"
    );
}
