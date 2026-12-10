//! A break reaches the proxy as ads, the proxy splices the clean session, and
//! not one ad segment is fetched from upstream or served to the player.
//!
//! The fake upstream records every URL it is asked for and names the stream in
//! every body, so the assertions can tell an ad body from a clean one.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use spectate_proxy::{CleanSession, Error, Proxy, ProxyConfig, Upstream};
use spectate_twitch::{MediaPlaylist, Variant, parse_media};
use url::Url;

/// A normal session that always ends in four ad segments, and a clean session
/// that never carries an ad. Every request is recorded.
struct Break {
    normal_polls: AtomicU64,
    clean_polls: AtomicU64,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Upstream for Break {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        self.requests
            .lock()
            .expect("the request log")
            .push(url.as_str().to_string());

        let text = if url.path().contains("clean") {
            let poll = self.clean_polls.fetch_add(1, Ordering::Relaxed);
            let sequence = 900 + 5 * poll;
            format!(
                "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{sequence}\n\
                 #EXTINF:2.000,live\nhttps://video-edge.test/clean/clean-{sequence}.ts\n\
                 #EXTINF:2.000,live\nhttps://video-edge.test/clean/clean-{}.ts\n\
                 #EXTINF:2.000,live\nhttps://video-edge.test/clean/clean-{}.ts\n",
                sequence + 1,
                sequence + 2
            )
        } else {
            let poll = self.normal_polls.fetch_add(1, Ordering::Relaxed);
            let sequence = 100 + 7 * poll;
            // Two content segments, then four ads at the tail, so the window
            // ends on an ad and the proxy must treat this as a break.
            format!(
                "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{sequence}\n\
                 #EXTINF:2.000,live\nhttps://video-edge.test/normal/seg-{sequence}.ts\n\
                 #EXTINF:2.000,live\nhttps://video-edge.test/normal/seg-{}.ts\n\
                 #EXTINF:2.000,ad-{}.ts\nhttps://video-edge.test/normal/ad-{}.ts\n\
                 #EXTINF:2.000,ad-{}.ts\nhttps://video-edge.test/normal/ad-{}.ts\n\
                 #EXTINF:2.000,ad-{}.ts\nhttps://video-edge.test/normal/ad-{}.ts\n\
                 #EXTINF:2.000,ad-{}.ts\nhttps://video-edge.test/normal/ad-{}.ts\n",
                sequence + 1,
                sequence + 2,
                sequence + 2,
                sequence + 3,
                sequence + 3,
                sequence + 4,
                sequence + 4,
                sequence + 5,
                sequence + 5
            )
        };

        parse_media(&text, url).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        self.requests
            .lock()
            .expect("the request log")
            .push(url.as_str().to_string());
        Ok(format!("bytes of {}", url.path()).into_bytes())
    }

    fn clean_session(
        &self,
        _channel: &str,
        wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        Ok(CleanSession {
            variant: wanted.clone(),
            url: Url::parse("https://video-edge.test/clean/live.m3u8").expect("a clean url"),
        })
    }

    fn preview_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        Err(Error::Upstream("no preview in this test".to_string()))
    }
}

fn variant() -> Variant {
    Variant {
        id: "source".to_string(),
        bitrate_kbps: 1_400,
        codecs: "avc1.4d401e,mp4a.40.2".to_string(),
        resolution: Some((640, 360)),
        frame_rate: Some(30.0),
        url: Url::parse("https://video-edge.test/normal/live.m3u8").expect("a variant url"),
    }
}

fn config(requests: Arc<Mutex<Vec<String>>>) -> ProxyConfig {
    ProxyConfig {
        channel: "adtest".to_string(),
        index: 0,
        variant: variant(),
        normal_url: Url::parse("https://video-edge.test/normal/live.m3u8").expect("a normal url"),
        master_text: "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1400000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\"\nhttps://video-edge.test/normal/live.m3u8\n".to_string(),
        upstream: Arc::new(Break {
            normal_polls: AtomicU64::new(0),
            clean_polls: AtomicU64::new(0),
            requests,
        }),
        window: Duration::from_secs(60),
        poll: Duration::from_millis(50),
        break_timeout: Duration::from_secs(10),
        #[cfg(debug_assertions)]
        fault_after: None,
    }
}

/// The media playlist URL the master advertises for index 0.
fn media_url(proxy: &Proxy) -> Url {
    let base = proxy
        .playlist_url()
        .as_str()
        .trim_end_matches("master.m3u8");
    Url::parse(&format!("{base}v/0/live.m3u8")).expect("a media url")
}

fn http_get(url: &Url) -> (u16, Vec<u8>) {
    let host = url.host_str().expect("a proxy host");
    let port = url.port().expect("a proxy port");
    let target = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    };

    let mut stream = TcpStream::connect((host, port)).expect("a proxy connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a read timeout");
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .expect("a request");

    let mut response = Vec::new();
    stream.read_to_end(&mut response).expect("a response");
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

/// The first segment URI in a rendered playlist, resolved against it.
fn first_segment(proxy: &Proxy, body: &str) -> Option<Url> {
    let line = body.lines().find(|line| line.contains("/seg/"))?;
    media_url(proxy).join(line).ok()
}

#[test]
fn a_break_is_spliced_and_no_ad_segment_is_fetched() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let proxy = Proxy::start(config(Arc::clone(&requests))).expect("the proxy starts");

    let deadline = Instant::now() + Duration::from_secs(15);
    let url = media_url(&proxy);
    let mut bodies: Vec<String> = Vec::new();
    let mut saw_break = false;

    // Drive the playlist until the break has been seen and the player has a
    // playlist with content, which is the moment the splice is in place.
    while Instant::now() < deadline {
        let status = proxy.status();
        saw_break |= status.in_break;
        let (code, body) = http_get(&url);
        let body = String::from_utf8_lossy(&body).to_string();
        if code == 200 && body.contains("#EXTINF") {
            bodies.push(body);
        }
        if saw_break && status.ads_skipped > 0 && !bodies.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let status = proxy.status();
    let metrics = proxy.metrics();
    let requests = requests.lock().expect("the request log").clone();

    assert!(saw_break, "the proxy never reported the break");
    assert!(
        status.ads_skipped >= 4,
        "the proxy dropped {} ad segments, expected the four in one window. Requests: {:?}",
        status.ads_skipped,
        &requests[..requests.len().min(8)]
    );
    assert_eq!(
        metrics.ads_skipped, status.ads_skipped,
        "the metrics and the status disagree on the ad count"
    );
    assert!(
        !requests.iter().any(|request| request.contains("/ad-")),
        "the proxy fetched an ad segment: {:?}",
        requests
            .iter()
            .filter(|request| request.contains("/ad-"))
            .collect::<Vec<_>>()
    );
    for body in &bodies {
        assert!(
            !body.contains("/ad-"),
            "a rendered playlist carried an ad segment: {body:?}"
        );
    }

    // The player is served clean content, and it comes from the clean session.
    let last = bodies.last().expect("a rendered playlist");
    let segment = first_segment(&proxy, last).expect("a segment uri in the playlist");
    let (code, body) = http_get(&segment);
    assert_eq!(code, 200, "the player could not fetch a segment");
    let body = String::from_utf8(body).expect("a text body");
    assert!(
        body.contains("clean-"),
        "the player was served a body that is not from the clean session: {body:?}"
    );
}
