//! Fault injection around the local HLS proxy. A fake upstream serves a live
//! media playlist and a scripted fault, then the real proxy is read over HTTP
//! the way mpv reads it. Each test records whether the proxy retries, recovers,
//! or returns a failure.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use spectate_proxy::{CleanSession, Error, Proxy, ProxyConfig, Upstream};
use spectate_twitch::{MediaPlaylist, Variant, parse_media};
use url::Url;

const POLL: Duration = Duration::from_millis(20);
const MASTER: &str = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1400000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\",VIDEO=\"source\"\nhttps://video-edge.test/live/index.m3u8\n";

#[derive(Debug, Clone, Copy)]
enum Fault {
    None,
    DropOnce,
    EmptyOnce,
    TruncatedOnce,
    BadGatewayOnce,
    Hang(Duration),
}

struct State {
    sequence: u64,
    names: Vec<String>,
    fault: Fault,
    segment_attempts: usize,
    playlist_calls: usize,
}

struct FakeUpstream {
    state: Mutex<State>,
}

impl FakeUpstream {
    fn new(sequence: u64, names: &[&str], fault: Fault) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                sequence,
                names: names.iter().map(|name| (*name).to_string()).collect(),
                fault,
                segment_attempts: 0,
                playlist_calls: 0,
            }),
        })
    }

    fn set_window(&self, sequence: u64, names: &[&str]) {
        let mut state = self.state.lock().unwrap();
        state.sequence = sequence;
        state.names = names.iter().map(|name| (*name).to_string()).collect();
    }

    fn segment_attempts(&self) -> usize {
        self.state.lock().unwrap().segment_attempts
    }

    fn playlist_calls(&self) -> usize {
        self.state.lock().unwrap().playlist_calls
    }
}

impl Upstream for FakeUpstream {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let (sequence, names) = {
            let mut state = self.state.lock().unwrap();
            state.playlist_calls += 1;
            (state.sequence, state.names.clone())
        };

        let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n");
        let _ = writeln!(text, "#EXT-X-MEDIA-SEQUENCE:{sequence}");
        for name in names {
            let _ = writeln!(
                text,
                "#EXTINF:2.000,live\nhttps://video-edge.test/live/{name}"
            );
        }

        parse_media(&text, url).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        let (attempt, fault) = {
            let mut state = self.state.lock().unwrap();
            state.segment_attempts += 1;
            (state.segment_attempts, state.fault)
        };
        let name = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .ok_or_else(|| Error::Upstream("the segment URL has no file name".to_string()))?;

        match (fault, attempt) {
            (Fault::DropOnce, 1) => Err(Error::Upstream("the connection dropped".to_string())),
            (Fault::EmptyOnce, 1) => Ok(Vec::new()),
            (Fault::TruncatedOnce, 1) => Err(Error::Upstream(
                "the body ended before its content length".to_string(),
            )),
            (Fault::BadGatewayOnce, 1) => Err(Error::Status {
                status: 502,
                message: "Bad Gateway".to_string(),
            }),
            (Fault::Hang(delay), 1) => {
                std::thread::sleep(delay);
                Ok(segment_body(name))
            }
            _ => Ok(segment_body(name)),
        }
    }

    fn clean_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<CleanSession, Error> {
        Err(Error::Upstream(
            "no clean session in the fault harness".to_string(),
        ))
    }

    fn preview_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<CleanSession, Error> {
        Err(Error::Upstream(
            "no preview in the fault harness".to_string(),
        ))
    }
}

fn variant() -> Variant {
    Variant {
        id: "source".to_string(),
        bitrate_kbps: 1400,
        codecs: "avc1.4d401e,mp4a.40.2".to_string(),
        resolution: Some((640, 360)),
        frame_rate: Some(30.0),
        url: Url::parse("https://video-edge.test/live/index.m3u8").unwrap(),
    }
}

fn start(upstream: Arc<FakeUpstream>, break_timeout: Duration) -> Proxy {
    Proxy::start(ProxyConfig {
        channel: "faults".to_string(),
        index: 0,
        variant: variant(),
        normal_url: Url::parse("https://video-edge.test/live/index.m3u8").unwrap(),
        master_text: MASTER.to_string(),
        upstream,
        window: Duration::from_secs(60),
        poll: POLL,
        break_timeout,
        #[cfg(debug_assertions)]
        fault_after: None,
    })
    .expect("the proxy starts")
}

fn media_url(proxy: &Proxy) -> Url {
    let token = proxy
        .playlist_url()
        .path()
        .split('/')
        .nth(1)
        .expect("a run token");
    proxy
        .playlist_url()
        .join(&format!("/{token}/v/0/live.m3u8"))
        .expect("the media playlist URL")
}

fn get(url: &Url) -> Result<(u16, Vec<u8>), String> {
    let host = url.host_str().ok_or("no host")?;
    let port = url.port().ok_or("no port")?;
    let mut stream = TcpStream::connect((host, port)).map_err(|err| err.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .map_err(|err| err.to_string())?;
    write!(
        stream,
        "GET {} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n",
        url.path()
    )
    .map_err(|err| err.to_string())?;

    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|err| err.to_string())?;
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or("the response had no head")?;
    let head = String::from_utf8_lossy(&response[..split]);
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|value| value.parse().ok())
        .ok_or("the response had no status")?;
    Ok((status, response[split + 4..].to_vec()))
}

fn segment_body(name: &str) -> Vec<u8> {
    let mut body = vec![0x47_u8; 188];
    let bytes = name.as_bytes();
    let length = bytes.len().min(body.len());
    body[..length].copy_from_slice(&bytes[..length]);
    body
}

fn segment_paths(body: &str) -> Vec<String> {
    body.lines()
        .filter(|line| line.contains("/seg/"))
        .map(str::to_string)
        .collect()
}

fn extinf_count(body: &str) -> usize {
    body.matches("#EXTINF:").count()
}

fn wait_for_segments(proxy: &Proxy, wanted: usize, limit: Duration) -> Result<String, String> {
    let media = media_url(proxy);
    let deadline = Instant::now() + limit;
    loop {
        if let Some(fatal) = proxy.status().fatal {
            return Err(format!("the proxy stopped: {fatal}"));
        }
        if let Ok((200, body)) = get(&media) {
            let text = String::from_utf8_lossy(&body);
            if extinf_count(&text) >= wanted {
                return Ok(text.into_owned());
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the playlist never reached {wanted} segments; it has {} (fatal: {:?})",
                proxy.status().segments,
                proxy.status().fatal
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_fatal(proxy: &Proxy, limit: Duration) -> Option<String> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(fatal) = proxy.status().fatal {
            return Some(fatal);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn fetch_segment(proxy: &Proxy, path: &str) -> Result<(u16, Vec<u8>), String> {
    let url = proxy
        .playlist_url()
        .join(path)
        .map_err(|err| err.to_string())?;
    get(&url)
}

fn verify_one_segment_recovers(label: &str, fault: Fault) {
    let upstream = FakeUpstream::new(10, &["part-10.ts"], fault);
    let proxy = start(upstream.clone(), Duration::from_secs(5));
    let body = wait_for_segments(&proxy, 1, Duration::from_secs(2))
        .unwrap_or_else(|err| panic!("{label}: {err}"));
    let path = segment_paths(&body)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("{label}: the playlist named no segment"));

    let started = Instant::now();
    let (status, bytes) = fetch_segment(&proxy, &path)
        .unwrap_or_else(|err| panic!("{label}: the segment request failed: {err}"));
    let elapsed = started.elapsed();

    assert_eq!(
        status,
        200,
        "{label}: expected 200 after one retry, got {status} with body {:?}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(bytes, segment_body("part-10.ts"), "{label}: wrong body");
    assert_eq!(
        upstream.segment_attempts(),
        2,
        "{label}: expected the first fetch to fail and one retry to succeed"
    );
    assert!(
        proxy.status().fatal.is_none(),
        "{label}: the proxy became fatal"
    );
    println!(
        "{label}: recovered after 2 upstream attempts in {} ms; playlist calls {}",
        elapsed.as_millis(),
        upstream.playlist_calls()
    );
}

#[test]
fn dropping_a_segment_once_is_retried_and_recovers() {
    verify_one_segment_recovers("drop", Fault::DropOnce);
}

#[test]
fn an_empty_segment_once_is_retried_and_recovers() {
    verify_one_segment_recovers("empty", Fault::EmptyOnce);
}

#[test]
fn a_truncated_segment_once_is_retried_and_recovers() {
    verify_one_segment_recovers("truncated", Fault::TruncatedOnce);
}

#[test]
fn a_502_segment_once_is_retried_and_recovers() {
    verify_one_segment_recovers("502 once", Fault::BadGatewayOnce);
}

#[test]
fn a_segment_hang_for_several_seconds_recovers() {
    let hang = Duration::from_secs(3);
    let upstream = FakeUpstream::new(10, &["part-10.ts"], Fault::Hang(hang));
    let proxy = start(upstream.clone(), Duration::from_secs(5));
    let body = wait_for_segments(&proxy, 1, Duration::from_secs(2)).expect("a playlist");
    let path = segment_paths(&body).remove(0);
    let url = proxy.playlist_url().join(&path).unwrap();

    let started = Instant::now();
    let segment = std::thread::spawn(move || get(&url));
    std::thread::sleep(Duration::from_millis(100));

    let playlist_started = Instant::now();
    let (playlist_status, playlist_body) =
        get(&media_url(&proxy)).expect("the media playlist while the segment hung");
    let playlist_waited = playlist_started.elapsed();
    assert_eq!(playlist_status, 200);
    assert!(
        String::from_utf8_lossy(&playlist_body).contains("#EXTINF:"),
        "the playlist was empty while the segment hung"
    );
    assert!(
        playlist_waited < Duration::from_secs(1),
        "the hung segment blocked the playlist for {} ms",
        playlist_waited.as_millis()
    );

    let (status, bytes) = segment
        .join()
        .expect("the segment request thread")
        .expect("the segment response");
    let elapsed = started.elapsed();
    assert_eq!(status, 200, "the hung segment did not recover");
    assert_eq!(bytes, segment_body("part-10.ts"), "wrong body after hang");
    assert_eq!(
        upstream.segment_attempts(),
        1,
        "a hang that returned good bytes was retried"
    );
    assert!(
        elapsed >= hang,
        "the request returned before the scripted hang: {:?}",
        elapsed
    );
    assert!(proxy.status().fatal.is_none());
    println!(
        "hang 3s: recovered after {} ms with 1 attempt; playlist served in {} ms",
        elapsed.as_millis(),
        playlist_waited.as_millis()
    );
}

#[test]
fn a_playlist_with_a_missing_next_part_continues_across_a_discontinuity() {
    let upstream = FakeUpstream::new(
        10,
        &["part-10.ts", "part-11.ts", "part-12.ts", "part-13.ts"],
        Fault::None,
    );
    let proxy = start(upstream.clone(), Duration::from_secs(5));
    let _first = wait_for_segments(&proxy, 4, Duration::from_secs(2)).expect("the first window");

    // Part 14 is missing: the next playlist starts at part 15.
    upstream.set_window(
        15,
        &["part-15.ts", "part-16.ts", "part-17.ts", "part-18.ts"],
    );
    let body = wait_for_segments(&proxy, 8, Duration::from_secs(2))
        .expect("the missing part must not stop the playlist");
    assert_eq!(
        body.matches("#EXT-X-DISCONTINUITY\n").count(),
        1,
        "a missing part must make one discontinuity"
    );
    let paths = segment_paths(&body);
    assert_eq!(paths.len(), 8);
    for (path, name) in
        paths[4..]
            .iter()
            .zip(["part-15.ts", "part-16.ts", "part-17.ts", "part-18.ts"])
    {
        let (status, bytes) = fetch_segment(&proxy, path).expect("a later segment");
        assert_eq!(status, 200, "{name} was not served");
        assert_eq!(bytes, segment_body(name));
    }
    assert!(proxy.status().fatal.is_none());
    println!(
        "missing part: continued with 1 discontinuity; {} playlist polls",
        upstream.playlist_calls()
    );
}

#[test]
fn an_empty_playlist_is_not_reported_as_an_ad_break() {
    let upstream = FakeUpstream::new(
        10,
        &["part-10.ts", "part-11.ts", "part-12.ts", "part-13.ts"],
        Fault::None,
    );
    let proxy = start(upstream.clone(), Duration::from_millis(500));
    let _first = wait_for_segments(&proxy, 4, Duration::from_secs(2)).expect("the first window");

    // The upstream answers with a valid header and no parts.
    upstream.set_window(10, &[]);
    let fatal = wait_for_fatal(&proxy, Duration::from_secs(2))
        .expect("an empty playlist never ended in an honest failure");
    assert!(
        !fatal.contains("ad break"),
        "an empty playlist was reported as an ad break: {fatal}"
    );
    assert!(
        fatal.contains("empty") || fatal.contains("stopped advancing"),
        "the empty playlist failure did not name the cause: {fatal}"
    );
    println!("empty playlist: stopped with fatal reason {fatal:?}");
}

#[test]
fn a_part_numbering_reset_mid_stream_continues() {
    let upstream = FakeUpstream::new(
        100,
        &["part-100.ts", "part-101.ts", "part-102.ts", "part-103.ts"],
        Fault::None,
    );
    let proxy = start(upstream.clone(), Duration::from_secs(5));
    let _first = wait_for_segments(&proxy, 4, Duration::from_secs(2)).expect("the first window");

    // The numbering starts over at zero while the stream keeps going.
    upstream.set_window(0, &["part-0.ts", "part-1.ts", "part-2.ts", "part-3.ts"]);
    let body = wait_for_segments(&proxy, 8, Duration::from_secs(8))
        .unwrap_or_else(|err| panic!("part numbering reset stalled playback: {err}"));
    assert_eq!(
        body.matches("#EXT-X-DISCONTINUITY\n").count(),
        1,
        "the renumbered window must join behind one discontinuity"
    );
    let paths = segment_paths(&body);
    assert_eq!(paths.len(), 8);
    let (status, bytes) = fetch_segment(&proxy, paths[7].as_str()).expect("the newest segment");
    assert_eq!(status, 200);
    assert_eq!(bytes, segment_body("part-3.ts"));
    assert!(proxy.status().fatal.is_none());
    println!(
        "numbering reset: continued with 1 discontinuity; {} playlist polls",
        upstream.playlist_calls()
    );
}

#[test]
fn a_part_numbering_jump_forward_mid_stream_continues() {
    let upstream = FakeUpstream::new(
        10,
        &["part-10.ts", "part-11.ts", "part-12.ts", "part-13.ts"],
        Fault::None,
    );
    let proxy = start(upstream.clone(), Duration::from_secs(5));
    let _first = wait_for_segments(&proxy, 4, Duration::from_secs(2)).expect("the first window");

    upstream.set_window(
        1000,
        &[
            "part-1000.ts",
            "part-1001.ts",
            "part-1002.ts",
            "part-1003.ts",
        ],
    );
    let body = wait_for_segments(&proxy, 8, Duration::from_secs(2))
        .expect("a forward numbering jump must not stop the playlist");
    assert_eq!(
        body.matches("#EXT-X-DISCONTINUITY\n").count(),
        1,
        "a numbering jump must make one discontinuity"
    );
    let paths = segment_paths(&body);
    assert_eq!(paths.len(), 8);
    let (status, bytes) = fetch_segment(&proxy, paths[7].as_str()).expect("the newest segment");
    assert_eq!(status, 200);
    assert_eq!(bytes, segment_body("part-1003.ts"));
    assert!(proxy.status().fatal.is_none());
    println!(
        "numbering forward jump: continued with 1 discontinuity; {} playlist polls",
        upstream.playlist_calls()
    );
}
