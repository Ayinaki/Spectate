//! Two proxies at once: each one keeps its own port, its own window, and its
//! own stream. Dropping one leaves the other serving.
//!
//! The upstream is a fake that names its channel in every body, so a body the
//! proxy serves proves which upstream it read.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use spectate_proxy::{CleanSession, Error, Proxy, ProxyConfig, Upstream};
use spectate_twitch::{MediaPlaylist, Variant, parse_media};
use url::Url;

/// A fake upstream that answers with its own channel's segments.
struct Leaf {
    channel: &'static str,
}

impl Upstream for Leaf {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let channel = self.channel;
        let text = format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n\
             #EXTINF:2.000,live\nhttps://video-edge.test/live/{channel}-10.ts\n\
             #EXTINF:2.000,live\nhttps://video-edge.test/live/{channel}-11.ts\n"
        );
        parse_media(&text, url).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        Ok(format!("bytes of {}", url.path()).into_bytes())
    }

    fn clean_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        // The playlist never carries an ad, so a clean session is never asked
        // for in this test.
        Err(Error::Upstream("no break in the test".to_string()))
    }

    fn preview_session(
        &self,
        _channel: &str,
        _wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        Err(Error::Upstream("no preview in the test".to_string()))
    }
}

fn variant(channel: &str) -> Variant {
    Variant {
        id: "source".to_string(),
        bitrate_kbps: 1_400,
        codecs: "avc1.4d401e,mp4a.40.2".to_string(),
        resolution: Some((640, 360)),
        frame_rate: Some(30.0),
        url: Url::parse(&format!("https://video-edge.test/normal/{channel}.m3u8")).unwrap(),
    }
}

fn master(channel: &str) -> String {
    format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1400000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\"\n\
         https://video-edge.test/normal/{channel}.m3u8\n"
    )
}

fn config(channel: &'static str) -> ProxyConfig {
    ProxyConfig {
        channel: channel.to_string(),
        index: 0,
        variant: variant(channel),
        normal_url: Url::parse(&format!("https://video-edge.test/live/{channel}.m3u8")).unwrap(),
        master_text: master(channel),
        upstream: Arc::new(Leaf { channel }),
        window: Duration::from_secs(30),
        poll: Duration::from_millis(50),
        break_timeout: Duration::from_secs(5),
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

/// Wait for the poll loop to render a playlist with two segments.
fn wait_for_media(proxy: &Proxy) -> String {
    let url = media_url(proxy);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (status, body) = http_get(&url);
        let body = String::from_utf8_lossy(&body).to_string();
        if status == 200 && body.matches("#EXTINF").count() >= 2 {
            return body;
        }
        if Instant::now() >= deadline {
            panic!("the proxy never rendered a media playlist: {status} {body:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The first segment URI in a rendered playlist, resolved against it.
fn first_segment(proxy: &Proxy, body: &str) -> Url {
    let line = body
        .lines()
        .find(|line| line.contains("/seg/"))
        .expect("a segment uri");
    media_url(proxy).join(line).expect("a segment url")
}

fn port_closed(port: u16) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn two_proxies_keep_their_own_port_and_stream() {
    let first = Proxy::start(config("alpha")).expect("the first proxy");
    let second = Proxy::start(config("beta")).expect("the second proxy");

    let first_port = first.playlist_url().port().expect("a first port");
    let second_port = second.playlist_url().port().expect("a second port");
    assert_ne!(
        first_port, second_port,
        "the two proxies share a port, so one cannot run beside the other"
    );

    // Each master points at its own rendition path.
    for proxy in [&first, &second] {
        let (status, body) = http_get(proxy.playlist_url());
        assert_eq!(status, 200, "the master of {}", proxy.playlist_url());
        assert!(
            String::from_utf8_lossy(&body).contains("/v/0/live.m3u8"),
            "the master names its own media playlist"
        );
    }

    // Each media playlist and its segments come from that proxy's upstream.
    let first_media = wait_for_media(&first);
    let second_media = wait_for_media(&second);
    let first_uri = first_segment(&first, &first_media);
    let second_uri = first_segment(&second, &second_media);

    let (status, body) = http_get(&first_uri);
    assert_eq!(status, 200);
    let body = String::from_utf8(body).expect("a text body");
    assert!(body.contains("alpha-"), "the first body was {body:?}");
    assert!(!body.contains("beta-"), "the first body was {body:?}");

    let (status, body) = http_get(&second_uri);
    assert_eq!(status, 200);
    let body = String::from_utf8(body).expect("a text body");
    assert!(body.contains("beta-"), "the second body was {body:?}");
    assert!(!body.contains("alpha-"), "the second body was {body:?}");

    // Dropping one closes its socket and leaves the other serving.
    drop(first);
    assert!(
        port_closed(first_port),
        "the dropped proxy's port {first_port} stayed open"
    );
    assert_eq!(
        http_get(second.playlist_url()).0,
        200,
        "the second proxy stopped when the first one dropped"
    );
    assert_eq!(
        http_get(&second_uri).0,
        200,
        "the second proxy stopped serving segments"
    );
}
