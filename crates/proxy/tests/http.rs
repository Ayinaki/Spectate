use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use spectate_proxy::{CleanSession, Error, Proxy, ProxyConfig, Upstream};
use spectate_twitch::{MediaPlaylist, Variant, parse_media};
use url::Url;

const MASTER: &str = include_str!("fixtures/master.m3u8");
const NORMAL_CONTENT: &str = include_str!("fixtures/normal-content.m3u8");
const NORMAL_ADS: &str = include_str!("fixtures/normal-ads.m3u8");
const CLEAN: &str = include_str!("fixtures/clean.m3u8");
const CLEAN_NEXT: &str = include_str!("fixtures/clean-next.m3u8");

/// An fMP4 window whose init section is a slice of one larger upstream file.
const FMP4_MAP: &str = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:5\n#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@512\"\n#EXTINF:2.000,live\nhttps://video-edge.test/live/5.m4s\n";

/// An fMP4 window with a whole-file init section.
const FMP4_PLAIN: &str = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:5\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.000,live\nhttps://video-edge.test/live/5.m4s\n";

const PREVIEW: &str = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:200\n#EXTINF:2.000,live\nhttps://video-edge.test/preview/200.ts\n#EXTINF:2.000,live\nhttps://video-edge.test/preview/201.ts\n";

/// The HTTP layer is exercised against recorded playlists, never Twitch.
struct Fake {
    normal: Mutex<String>,
    clean: Mutex<Option<String>>,
    preview: Mutex<Option<String>>,
    bodies: Mutex<HashMap<String, Vec<u8>>>,
    /// Every rendition a session resolve asked for, in request order.
    requested: Mutex<Vec<String>>,
    /// Hold each clean-session resolve this long, past a short break deadline.
    session_delay: Mutex<Duration>,
    /// Simulate a break that covers every player type.
    no_sessions: AtomicBool,
    /// Simulate the normal playback token expiring, ads or not.
    normal_fails: AtomicBool,
}

impl Fake {
    fn new() -> Self {
        let mut bodies = HashMap::new();
        for name in ["641.ts", "642.ts"] {
            bodies.insert(
                format!("/live/{name}"),
                format!("bytes of {name}").into_bytes(),
            );
        }
        for name in ["ad-643.ts", "ad-644.ts"] {
            bodies.insert(format!("/live/{name}"), b"ad bytes".to_vec());
        }
        for name in [
            "clean-88.ts",
            "clean-89.ts",
            "clean-90.ts",
            "clean-91.ts",
            "clean-92.ts",
        ] {
            bodies.insert(
                format!("/clean/{name}"),
                format!("bytes of {name}").into_bytes(),
            );
        }
        for name in ["preview-200.ts", "preview-201.ts"] {
            bodies.insert(
                format!("/preview/{name}"),
                format!("bytes of {name}").into_bytes(),
            );
        }

        Self {
            normal: Mutex::new(NORMAL_CONTENT.to_string()),
            clean: Mutex::new(Some(CLEAN.to_string())),
            preview: Mutex::new(None),
            bodies: Mutex::new(bodies),
            requested: Mutex::new(Vec::new()),
            session_delay: Mutex::new(Duration::ZERO),
            no_sessions: AtomicBool::new(false),
            normal_fails: AtomicBool::new(false),
        }
    }

    fn set_normal(&self, text: &str) {
        *self.normal.lock().unwrap() = text.to_string();
    }

    fn set_preview(&self, text: &str) {
        *self.preview.lock().unwrap() = Some(text.to_string());
    }

    fn set_clean(&self, text: &str) {
        *self.clean.lock().unwrap() = Some(text.to_string());
    }

    fn fail_normal(&self) {
        self.normal_fails.store(true, Ordering::Relaxed);
    }

    fn set_body(&self, path: &str, bytes: Vec<u8>) {
        self.bodies.lock().unwrap().insert(path.to_string(), bytes);
    }

    fn requested(&self) -> Vec<String> {
        self.requested.lock().unwrap().clone()
    }

    fn delay_sessions(&self, delay: Duration) {
        *self.session_delay.lock().unwrap() = delay;
    }

    /// A session is only usable at the rendition the proxy asked for. The live
    /// upstream refuses anything else, so the fake does too.
    fn session_named(&self, wanted: &Variant) -> Result<(), Error> {
        self.requested.lock().unwrap().push(wanted.id.clone());
        if wanted.resolution != variant().resolution {
            return Err(Error::Upstream(format!(
                "the resolved session is {}, not the requested resolution",
                wanted.id
            )));
        }
        Ok(())
    }
}

impl Upstream for Fake {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let text = if url.path().contains("/preview/") {
            self.preview
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| Error::Upstream("the preview is gone".to_string()))?
        } else if url.path().contains("/clean/") {
            self.clean
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| Error::Upstream("the clean session is gone".to_string()))?
        } else if self.normal_fails.load(Ordering::Relaxed) {
            return Err(Error::Upstream(
                "the normal session token expired".to_string(),
            ));
        } else {
            self.normal.lock().unwrap().clone()
        };

        parse_media(&text, url).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        self.bodies
            .lock()
            .unwrap()
            .get(url.path())
            .cloned()
            .ok_or_else(|| Error::Upstream("the recording has no body".to_string()))
    }

    fn clean_session(
        &self,
        _channel: &str,
        wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        self.session_named(wanted)?;
        let delay = *self.session_delay.lock().unwrap();
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        if self.no_sessions.load(Ordering::Relaxed) {
            return Err(Error::Upstream("every session is in the break".to_string()));
        }
        Ok(CleanSession {
            variant: wanted.clone(),
            url: Url::parse("https://video-edge.test/clean/index.m3u8").unwrap(),
        })
    }

    fn preview_session(
        &self,
        _channel: &str,
        wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        self.session_named(wanted)?;
        if self.preview.lock().unwrap().is_none() {
            return Err(Error::Upstream("no preview was recorded".to_string()));
        }
        Ok(CleanSession {
            variant: wanted.clone(),
            url: Url::parse("https://video-edge.test/preview/index.m3u8").unwrap(),
        })
    }
}

fn variant() -> Variant {
    Variant {
        id: "720p60".to_string(),
        bitrate_kbps: 3000,
        codecs: "avc1.4d401f,mp4a.40.2".to_string(),
        resolution: Some((1280, 720)),
        frame_rate: Some(60.0),
        url: Url::parse("https://video-weaver.test/hls/720p60/index-dvr.m3u8").unwrap(),
    }
}

fn hd_variant() -> Variant {
    Variant {
        id: "1080p60".to_string(),
        bitrate_kbps: 6000,
        codecs: "avc1.64002a,mp4a.40.2".to_string(),
        resolution: Some((1920, 1080)),
        frame_rate: Some(60.0),
        url: Url::parse("https://video-weaver.test/hls/1080p60/index-dvr.m3u8").unwrap(),
    }
}

fn config(fake: Arc<Fake>) -> ProxyConfig {
    ProxyConfig {
        channel: "test".to_string(),
        index: 1,
        variant: variant(),
        normal_url: Url::parse("https://video-edge.test/live/index.m3u8").unwrap(),
        master_text: MASTER.to_string(),
        upstream: fake,
        window: Duration::from_secs(60),
        poll: Duration::from_millis(50),
        break_timeout: Duration::from_secs(5),
        #[cfg(debug_assertions)]
        fault_after: None,
    }
}

fn http_get(url: &Url) -> (u16, Vec<u8>) {
    let host = url.host_str().unwrap();
    let port = url.port().unwrap();
    let target = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    };

    let mut stream = TcpStream::connect((host, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();

    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("an http response");
    let head = String::from_utf8_lossy(&response[..split]);
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .expect("a status code");

    (status, response[split + 4..].to_vec())
}

/// One raw request, for the heads a client library would never build.
fn raw_request(url: &Url, request: &str) -> String {
    let host = url.host_str().expect("a proxy host");
    let port = url.port().expect("a proxy port");
    let mut stream = TcpStream::connect((host, port)).expect("a proxy connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a read timeout");
    stream
        .write_all(request.as_bytes())
        .expect("the request was sent");

    let mut response = String::new();
    // A reset after the answer is a defined ending, so only the answer matters.
    let _ = stream.read_to_string(&mut response);
    response
}

fn wait_until(url: &Url, ready: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);

    loop {
        let (status, body) = http_get(url);
        let body = String::from_utf8_lossy(&body).to_string();
        if status == 200 && ready(&body) {
            return body;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the playlist:\n{body}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn paths(proxy: &Proxy) -> (String, Url) {
    let token = proxy
        .playlist_url()
        .path()
        .split('/')
        .nth(1)
        .expect("a run token")
        .to_string();
    let media = proxy
        .playlist_url()
        .join(&format!("/{token}/v/1/live.m3u8"))
        .unwrap();

    (token, media)
}

fn segment_uris(body: &str) -> Vec<&str> {
    body.lines().filter(|line| line.contains("/seg/")).collect()
}

#[test]
fn the_master_is_rewritten_to_the_loopback() {
    let fake = Arc::new(Fake::new());
    let proxy = Proxy::start(config(fake)).unwrap();
    let (status, body) = http_get(proxy.playlist_url());
    let body = String::from_utf8(body).unwrap();

    assert_eq!(status, 200);
    assert!(body.contains("#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID=\"720p60\""));
    assert!(body.contains("RESOLUTION=1280x720"));
    assert!(body.contains("VIDEO=\"720p60\""));
    assert!(!body.contains("#EXT-X-STREAM-INF:BANDWIDTH=6000000"));
    assert!(!body.contains("https://"));
    assert!(!body.contains("video-weaver"));

    let (token, media) = paths(&proxy);
    assert!(body.contains(&format!("/{token}/v/1/live.m3u8")));
    assert!(media.path().ends_with("/v/1/live.m3u8"));
}

#[test]
fn a_malformed_request_head_is_answered_with_400() {
    let fake = Arc::new(Fake::new());
    let proxy = Proxy::start(config(fake)).unwrap();
    let url = proxy.playlist_url().clone();

    // No request line at all.
    let response = raw_request(&url, "\r\n\r\n");
    assert!(
        response.starts_with("HTTP/1.1 400"),
        "a head with no request line: {response:?}"
    );

    // A request line with no path.
    let response = raw_request(&url, "GET\r\n\r\n");
    assert!(
        response.starts_with("HTTP/1.1 400"),
        "a request line with no path: {response:?}"
    );

    // A header line with no colon.
    let response = raw_request(&url, "GET / HTTP/1.1\r\nHost proxy\r\n\r\n");
    assert!(
        response.starts_with("HTTP/1.1 400"),
        "a header with no colon: {response:?}"
    );

    // A head larger than the proxy accepts.
    let mut oversized = String::from("GET / HTTP/1.1\r\nX-Pad: ");
    oversized.push_str(&"a".repeat(9000));
    oversized.push_str("\r\n\r\n");
    let response = raw_request(&url, &oversized);
    assert!(
        response.starts_with("HTTP/1.1 400"),
        "an oversized head: {response:?}"
    );

    // The proxy keeps serving after every one of them.
    assert_eq!(http_get(&url).0, 200);
    assert!(proxy.status().fatal.is_none());
}

#[test]
fn an_empty_upstream_segment_is_a_bad_gateway() {
    let fake = Arc::new(Fake::new());
    fake.set_body("/live/641.ts", Vec::new());
    let proxy = Proxy::start(config(fake)).unwrap();
    let (_, media) = paths(&proxy);

    let body = wait_until(&media, |body| body.matches("#EXTINF").count() == 2);
    let segment = media.join(segment_uris(&body)[0]).unwrap();

    assert_eq!(
        http_get(&segment).0,
        502,
        "an empty body was served as a segment"
    );
    assert_eq!(
        http_get(&media).0,
        200,
        "a failed segment request stopped the playlist"
    );
}

#[test]
fn clients_that_leave_mid_response_do_not_wedge_the_proxy() {
    let fake = Arc::new(Fake::new());
    // Larger than the socket buffers, so the server is still writing when the
    // client goes away.
    fake.set_body("/live/641.ts", vec![7u8; 400_000]);
    let proxy = Proxy::start(config(fake)).unwrap();
    let (_, media) = paths(&proxy);

    let body = wait_until(&media, |body| body.matches("#EXTINF").count() == 2);
    let segment = media.join(segment_uris(&body)[0]).unwrap();
    let host = segment.host_str().unwrap().to_string();
    let port = segment.port().unwrap();
    let target = segment.path().to_string();

    // More requests than the connection cap, each dropped before it reads.
    for _ in 0..10 {
        let mut stream = TcpStream::connect((host.as_str(), port)).unwrap();
        write!(stream, "GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        drop(stream);
    }

    // Every slot came back: a leaked one would answer 503 here.
    wait_until(&media, |body| body.contains("#EXTINF"));
    assert!(
        proxy.status().fatal.is_none(),
        "an abandoned request stopped the proxy: {:?}",
        proxy.status().fatal
    );
}

#[test]
fn a_wrong_token_and_unknown_paths_are_rejected() {
    let fake = Arc::new(Fake::new());
    let proxy = Proxy::start(config(fake)).unwrap();
    let base = proxy.playlist_url().clone();
    let (token, media) = paths(&proxy);

    let wrong = base
        .join("/00000000000000000000000000000000/master.m3u8")
        .unwrap();
    assert_eq!(http_get(&wrong).0, 403);

    let missing = base.join(&format!("/{token}/nope")).unwrap();
    assert_eq!(http_get(&missing).0, 404);

    let other_variant = base.join(&format!("/{token}/v/0/live.m3u8")).unwrap();
    assert_eq!(http_get(&other_variant).0, 404);

    assert_eq!(http_get(&media).0, 200);
}

#[test]
fn the_media_playlist_drops_ads_and_proxies_segments() {
    let fake = Arc::new(Fake::new());
    let proxy = Proxy::start(config(fake.clone())).unwrap();
    let (_, media) = paths(&proxy);

    let body = wait_until(&media, |body| body.matches("#EXTINF").count() == 2);
    assert!(!body.contains("https://"));
    assert_eq!(body.matches("#EXT-X-DISCONTINUITY").count(), 0);
    assert_eq!(segment_uris(&body).len(), 2);

    // The first segment is proxied, not redirected.
    let segment = segment_uris(&body)[0];
    let (status, bytes) = http_get(&media.join(segment).unwrap());
    assert_eq!(status, 200);
    assert_eq!(bytes, b"bytes of 641.ts");

    // The break starts on the normal list. The clean session replaces it.
    fake.set_normal(NORMAL_ADS);
    let body = wait_until(&media, |body| {
        body.contains("#EXT-X-DISCONTINUITY") && body.matches("#EXTINF").count() == 4
    });

    assert_eq!(segment_uris(&body).len(), 4);
    let mut played = Vec::new();
    for segment in segment_uris(&body) {
        let (status, bytes) = http_get(&media.join(segment).unwrap());
        assert_eq!(status, 200);
        played.push(String::from_utf8(bytes).unwrap());
    }
    assert!(
        played.iter().all(|bytes| !bytes.contains("ad")),
        "an ad segment was served: {played:?}"
    );
    assert!(played.iter().any(|bytes| bytes.contains("clean-89")));
    assert!(played.iter().any(|bytes| bytes.contains("clean-90")));

    let status = proxy.status();
    assert!(status.in_break);
    assert!(status.break_ms.is_some(), "the splice time is recorded");
    assert!(status.spliced >= 1);

    // The status describes the window by media sequence and total duration,
    // because the synthetic playlist carries no program date time.
    assert!(status.segments > 0);
    assert_eq!(status.window.start_sequence, Some(0));
    assert_eq!(status.window.end_sequence, Some(status.segments as u64 - 1));
    assert!(status.window.seconds > 0.0);
    assert!(status.window.seekable);
}

#[test]
fn a_clean_session_must_be_the_configured_rendition() {
    let fake = Arc::new(Fake::new());
    let proxy = Proxy::start(config(fake.clone())).unwrap();
    let (_, media) = paths(&proxy);

    wait_until(&media, |body| body.matches("#EXTINF").count() == 2);
    fake.set_normal(NORMAL_ADS);
    let body = wait_until(&media, |body| body.contains("#EXT-X-DISCONTINUITY"));

    assert!(body.matches("#EXTINF").count() >= 4);
    let status = proxy.status();
    assert!(status.in_break, "the break should still be running");
    assert!(!status.preview, "a full-quality session was available");
    assert!(
        fake.requested().iter().all(|id| id == "720p60"),
        "the proxy resolved another rendition: {:?}",
        fake.requested()
    );
}

#[test]
fn a_clean_session_at_another_rendition_is_refused() {
    let fake = Arc::new(Fake::new());
    let mut config = config(fake.clone());
    config.variant = hd_variant();
    config.break_timeout = Duration::from_millis(300);
    let proxy = Proxy::start(config).unwrap();

    // The fake only hands back 720p60, so nothing it returns can serve a
    // proxy tuned for 1080p60; the break must fall back instead of splicing
    // a session at another resolution.
    fake.set_normal(NORMAL_ADS);
    let deadline = Instant::now() + Duration::from_secs(5);
    while proxy.status().fatal.is_none() {
        assert!(
            Instant::now() < deadline,
            "the proxy accepted a session at the wrong rendition"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    let fatal = proxy.status().fatal.unwrap();
    assert!(fatal.contains("clean"), "unexpected fatal reason: {fatal}");
    assert_eq!(proxy.status().spliced, 0, "an ad-break splice landed");
    assert!(
        !fake.requested().is_empty() && fake.requested().iter().all(|id| id == "1080p60"),
        "the proxy did not ask for its own rendition: {:?}",
        fake.requested()
    );
}

#[test]
fn a_slow_resolve_cannot_hold_the_break_deadline() {
    let fake = Arc::new(Fake::new());
    fake.set_normal(NORMAL_ADS);
    fake.delay_sessions(Duration::from_secs(2));
    let mut config = config(fake);
    config.break_timeout = Duration::from_millis(250);
    let proxy = Proxy::start(config).unwrap();

    // The resolve is still running; the break must fall back before it ends.
    let deadline = Instant::now() + Duration::from_secs(1);
    while proxy.status().fatal.is_none() {
        assert!(
            Instant::now() < deadline,
            "a slow resolve paused the break deadline"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    let fatal = proxy.status().fatal.unwrap();
    assert!(fatal.contains("clean"), "unexpected fatal reason: {fatal}");
    assert_eq!(proxy.status().spliced, 0, "a slow session was spliced");
}

#[test]
fn a_recorded_session_walks_clean_break_and_back() {
    let fake = Arc::new(Fake::new());
    let proxy = Proxy::start(config(fake.clone())).unwrap();
    let (_, media) = paths(&proxy);

    // Normal content: no break and no splice.
    wait_until(&media, |body| body.matches("#EXTINF").count() == 2);
    assert!(!proxy.status().in_break);

    // The recorded normal list grows ads; the proxy opens a clean session.
    fake.set_normal(NORMAL_ADS);
    wait_until(&media, |body| body.contains("#EXT-X-DISCONTINUITY"));
    assert!(proxy.status().in_break);

    // The next recorded normal window is clean, so the break ends and the
    // session returns to the normal source.
    fake.set_normal(NORMAL_CONTENT);
    let deadline = Instant::now() + Duration::from_secs(5);
    while proxy.status().in_break {
        assert!(Instant::now() < deadline, "the break never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!proxy.status().in_break);

    let (status, body) = http_get(&media);
    assert_eq!(status, 200);
    let body = String::from_utf8(body).unwrap();
    assert!(body.matches("#EXTINF").count() >= 4);
    assert!(!body.contains("https://"));
}

#[test]
fn an_init_request_returns_only_its_byte_range() {
    let fake = Arc::new(Fake::new());
    let body: Vec<u8> = (0..4096).map(|byte| (byte % 251) as u8).collect();
    fake.set_normal(FMP4_MAP);
    fake.set_body("/live/init.mp4", body.clone());
    let proxy = Proxy::start(config(fake)).unwrap();
    let (token, media) = paths(&proxy);

    let playlist = wait_until(&media, |body| body.contains("#EXT-X-MAP:"));
    // The loopback init URI is already the slice, so the tag must not repeat
    // BYTERANGE; a player would range-request the sliced body again.
    assert!(!playlist.contains("BYTERANGE"));
    assert!(playlist.contains(&format!("#EXT-X-MAP:URI=\"/{token}/init/0\"")));

    let init = media.join(&format!("/{token}/init/0")).unwrap();
    let (status, bytes) = http_get(&init);
    assert_eq!(status, 200);
    assert_eq!(bytes.len(), 720, "the whole upstream section was served");
    assert_eq!(bytes, body[512..1232]);
}

#[test]
fn an_init_body_shorter_than_its_range_is_refused() {
    let fake = Arc::new(Fake::new());
    fake.set_normal(FMP4_MAP);
    fake.set_body("/live/init.mp4", vec![7; 256]);
    let proxy = Proxy::start(config(fake)).unwrap();
    let (token, media) = paths(&proxy);

    wait_until(&media, |body| body.contains("#EXT-X-MAP:"));
    let init = media.join(&format!("/{token}/init/0")).unwrap();
    assert_eq!(http_get(&init).0, 502);
}

#[test]
fn an_init_without_a_range_serves_the_whole_section() {
    let fake = Arc::new(Fake::new());
    let body: Vec<u8> = (0..1024).map(|byte| (byte % 251) as u8).collect();
    fake.set_normal(FMP4_PLAIN);
    fake.set_body("/live/init.mp4", body.clone());
    let proxy = Proxy::start(config(fake)).unwrap();
    let (token, media) = paths(&proxy);

    let playlist = wait_until(&media, |body| body.contains("#EXT-X-MAP:"));
    assert!(!playlist.contains("BYTERANGE"));

    let init = media.join(&format!("/{token}/init/0")).unwrap();
    let (status, bytes) = http_get(&init);
    assert_eq!(status, 200);
    assert_eq!(bytes, body);
}

#[test]
fn a_failing_normal_list_keeps_a_healthy_clean_session() {
    let fake = Arc::new(Fake::new());
    let proxy = Proxy::start(config(fake.clone())).unwrap();
    let (_, media) = paths(&proxy);

    // Play normal content first, then reach the break.
    wait_until(&media, |body| body.matches("#EXTINF").count() == 2);
    fake.set_normal(NORMAL_ADS);
    wait_until(&media, |body| body.contains("#EXT-X-DISCONTINUITY"));
    assert!(proxy.status().in_break);
    assert!(!proxy.status().preview);

    // The normal token expires while the clean session plays. Three failed
    // polls used to mark the proxy dead and drop the clean stream.
    fake.fail_normal();
    fake.set_clean(CLEAN_NEXT);
    let body = wait_until(&media, |body| body.matches("#EXTINF").count() == 6);

    let status = proxy.status();
    assert!(
        status.fatal.is_none(),
        "a normal failure killed a clean session: {:?}",
        status.fatal
    );
    assert!(status.in_break);
    assert!(!body.contains("https://"));

    let last = *segment_uris(&body).last().unwrap();
    let (status, bytes) = http_get(&media.join(last).unwrap());
    assert_eq!(status, 200);
    assert!(
        String::from_utf8_lossy(&bytes).contains("clean-92"),
        "the clean session stopped serving segments"
    );
}

#[test]
fn a_break_without_any_clean_session_gives_up() {
    let fake = Arc::new(Fake::new());
    fake.no_sessions.store(true, Ordering::Relaxed);
    fake.set_normal(NORMAL_ADS);
    let mut config = config(fake);
    config.break_timeout = Duration::from_millis(150);
    let proxy = Proxy::start(config).unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    while proxy.status().fatal.is_none() {
        assert!(
            Instant::now() < deadline,
            "the proxy kept an empty playlist instead of falling back"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    let fatal = proxy.status().fatal.unwrap();
    assert!(fatal.contains("clean"), "unexpected fatal reason: {fatal}");
}

#[test]
fn a_proxy_started_mid_break_does_not_serve_an_empty_playlist() {
    let fake = Arc::new(Fake::new());
    fake.no_sessions.store(true, Ordering::Relaxed);
    fake.set_normal(NORMAL_ADS);
    let mut config = config(fake);
    config.break_timeout = Duration::from_millis(400);
    let proxy = Proxy::start(config).unwrap();
    let (_, media) = paths(&proxy);

    // The request waits while the break has no clean session, then fails
    // instead of handing mpv an empty playlist.
    let (status, _) = http_get(&media);
    assert_eq!(status, 503, "an empty playlist must not be served");
    assert!(
        proxy.status().fatal.is_some(),
        "the app needs the fatal status to fall back"
    );
}

#[test]
fn a_preview_upgrades_to_full_quality_when_a_session_appears() {
    let fake = Arc::new(Fake::new());
    fake.no_sessions.store(true, Ordering::Relaxed);
    fake.set_preview(PREVIEW);
    fake.set_normal(NORMAL_ADS);
    let proxy = Proxy::start(config(fake.clone())).unwrap();
    let (_, media) = paths(&proxy);

    let body = wait_until(&media, |body| body.matches("#EXTINF").count() == 2);
    assert!(!body.contains("https://"));
    let status = proxy.status();
    assert!(status.in_break);
    assert!(status.preview, "the preview should be playing");

    // Full quality becomes clean on the five second retry.
    fake.no_sessions.store(false, Ordering::Relaxed);
    let deadline = Instant::now() + Duration::from_secs(8);
    while proxy.status().preview {
        assert!(Instant::now() < deadline, "the preview was never upgraded");
        std::thread::sleep(Duration::from_millis(50));
    }

    // The upgrade is spliced like any other new session, not skipped by the
    // preview's sequence cursor.
    let body = wait_until(&media, |body| body.matches("#EXTINF").count() == 6);
    assert!(segment_uris(&body).len() == 6);
    assert!(proxy.status().spliced >= 1);
    let last = *segment_uris(&body).last().unwrap();
    let (status, bytes) = http_get(&media.join(last).unwrap());
    assert_eq!(status, 200);
    assert!(
        String::from_utf8_lossy(&bytes).contains("clean-90"),
        "the upgraded session should serve clean segments"
    );
}

#[test]
fn dropping_the_proxy_closes_the_socket() {
    let fake = Arc::new(Fake::new());
    let proxy = Proxy::start(config(fake)).unwrap();
    let url = proxy.playlist_url().clone();
    let host = url.host_str().unwrap().to_string();
    let port = url.port().unwrap();

    assert_eq!(http_get(&url).0, 200);
    drop(proxy);

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if TcpStream::connect((host.as_str(), port)).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    panic!("the proxy socket stayed open after it was dropped");
}

/// A moving upstream window, the shape Twitch serves: `count` two second
/// segments starting at `media_sequence`.
fn rolling(media_sequence: u64, count: u64) -> String {
    let mut text =
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{media_sequence}\n");
    for sequence in media_sequence..media_sequence + count {
        text.push_str(&format!(
            "#EXTINF:2.000,live\nhttps://video-edge.test/roll/{sequence}.ts\n"
        ));
    }

    text
}

#[test]
fn a_segment_behind_the_live_edge_is_still_served() {
    let fake = Arc::new(Fake::new());
    fake.set_body("/roll/10.ts", b"ten".to_vec());
    fake.set_normal(&rolling(0, 40));
    let proxy = Proxy::start(config(fake.clone())).unwrap();
    let (_, media) = paths(&proxy);

    // Eighty seconds offered, and the sixty second window keeps the newest
    // thirty segments.
    let body = wait_until(&media, |body| {
        body.contains("#EXT-X-MEDIA-SEQUENCE:10\n") && body.matches("#EXTINF").count() == 30
    });
    let oldest = segment_uris(&body)[0].to_string();

    // The window slides on. A viewer rewinds, and mpv asks for a segment that
    // has already left the playlist.
    fake.set_normal(&rolling(40, 40));
    wait_until(&media, |body| body.contains("#EXT-X-MEDIA-SEQUENCE:50\n"));

    let (status, bytes) = http_get(&media.join(&oldest).unwrap());
    assert_eq!(status, 200, "the rewind target stopped being served");
    assert_eq!(bytes, b"ten");
}
