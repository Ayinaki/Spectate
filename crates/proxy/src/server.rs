use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rand::Rng;
use spectate_twitch::{MediaPlaylist, Variant};
use url::Url;

use crate::Error;
use crate::master::rewrite_master;
use crate::splice::{Append, ByteRange, Source, Splicer, WindowInfo, clamp_window};
use crate::upstream::{CleanSession, Upstream};

/// The DVR window the proxy keeps. Twitch's own media playlist is a rolling
/// handful of segments; the proxy holds more so a seek back has somewhere to
/// play from.
pub const DEFAULT_WINDOW: Duration = Duration::from_secs(180);
/// One poll per second, the same cadence as the direct ad poller.
pub const DEFAULT_POLL: Duration = Duration::from_secs(1);
/// How long a break may go without any clean session before the proxy gives
/// up, so the app can restart the direct stream (which plays the ad) instead
/// of freezing on an empty playlist.
pub const DEFAULT_BREAK_TIMEOUT: Duration = Duration::from_secs(10);

/// How long to wait before trying the full-quality sessions again while a
/// preview plays.
const UPGRADE_RETRY: Duration = Duration::from_secs(5);
/// How long to wait before opening fresh sessions when none is clean.
const SESSION_RETRY: Duration = Duration::from_secs(5);
/// Segment ids this far behind the window start stay fetchable, so mpv never
/// loses a segment it just asked for.
const SEGMENT_GRACE: u64 = 300;
/// Init sections are small; a handful is enough for repeated playlist renders.
const INIT_CACHE_ENTRIES: usize = 8;
/// Keep init bodies well under a segment's size, even for a long VOD.
const INIT_CACHE_BYTES: usize = 4 * 1024 * 1024;

pub struct ProxyConfig {
    pub channel: String,
    /// The selected variant's index in the master, in master order.
    pub index: usize,
    /// The rendition the splice keeps through the break.
    pub variant: Variant,
    /// The normal session's media playlist.
    pub normal_url: Url,
    /// The master playlist text, so `#EXT-X-MEDIA` and the variant
    /// attributes survive the rewrite.
    pub master_text: String,
    pub upstream: Arc<dyn Upstream>,
    pub window: Duration,
    pub poll: Duration,
    /// No clean session for this long ends the proxy instead of freezing.
    pub break_timeout: Duration,
    /// A debug-build fault: the poll loop gives up this long after the proxy
    /// starts, so the app's fatal fallback can be exercised. Never set in a
    /// release build.
    #[cfg(debug_assertions)]
    pub fault_after: Option<Duration>,
}

impl ProxyConfig {
    /// A proxy over the live Twitch client.
    pub fn live(
        channel: String,
        index: usize,
        variant: Variant,
        normal_url: Url,
        master_text: String,
    ) -> Self {
        Self {
            channel,
            index,
            variant,
            normal_url,
            master_text,
            upstream: Arc::new(crate::upstream::TwitchUpstream::new()),
            window: DEFAULT_WINDOW,
            poll: DEFAULT_POLL,
            break_timeout: DEFAULT_BREAK_TIMEOUT,
            #[cfg(debug_assertions)]
            fault_after: None,
        }
    }
}

/// What the app shows from the proxy. Never holds a URL or a token.
#[derive(Debug, Clone, Default)]
pub struct ProxyStatus {
    pub in_break: bool,
    /// A picture-by-picture preview is playing: lower resolution, but clean.
    pub preview: bool,
    /// Splices done so far.
    pub spliced: u64,
    /// Ad detection to the first clean segments in the playlist.
    pub break_ms: Option<u64>,
    /// Segments in the synthetic playlist.
    pub segments: usize,
    /// The playlist's sequence range and total duration. The playlist carries
    /// no program date time, so `seconds` is the window length, not a playback
    /// position.
    pub window: WindowInfo,
    /// Set when the proxy gave up; the app falls back to the direct stream.
    pub fatal: Option<String>,
}

struct Shared {
    token: String,
    index: usize,
    master: String,
    channel: String,
    variant: Variant,
    normal_url: Url,
    upstream: Arc<dyn Upstream>,
    poll: Duration,
    break_timeout: Duration,
    #[cfg(debug_assertions)]
    fault_after: Option<Duration>,
    stop: AtomicBool,
    init_cache: InitCache,
    inner: Mutex<Inner>,
    /// Wakes the media endpoint once the first playlist has segments.
    ready: Condvar,
}

struct Inner {
    splicer: Splicer,
    segments: HashMap<u64, Url>,
    /// Init section id, its upstream URI, and the byte range mpv needs.
    inits: HashMap<u64, (Url, Option<ByteRange>)>,
    status: ProxyStatus,
}

/// Upstream URL plus the exact slice requested from it. The URL is the key
/// because two init ids can point at the same section.
type InitKey = (String, Option<(u64, u64)>);

struct CachedInit {
    bytes: Arc<Vec<u8>>,
    used: u64,
}

/// A bounded LRU for served init sections. The lock covers bookkeeping only;
/// the upstream fetch happens before insertion, so a slow request does not
/// block another handler's lookup.
struct InitCache {
    max_entries: usize,
    max_bytes: usize,
    state: Mutex<InitCacheState>,
}

#[derive(Default)]
struct InitCacheState {
    clock: u64,
    bytes: usize,
    entries: HashMap<InitKey, CachedInit>,
}

impl InitCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_bytes,
            state: Mutex::new(InitCacheState::default()),
        }
    }

    fn get(&self, key: &InitKey) -> Option<Arc<Vec<u8>>> {
        let mut state = self.state.lock().ok()?;
        state.clock = state.clock.wrapping_add(1);
        let used = state.clock;
        let entry = state.entries.get_mut(key)?;
        entry.used = used;
        Some(Arc::clone(&entry.bytes))
    }

    fn insert(&self, key: InitKey, bytes: Vec<u8>) {
        let bytes = Arc::new(bytes);
        let len = bytes.len();
        if len > self.max_bytes {
            return;
        }
        let Ok(mut state) = self.state.lock() else {
            return;
        };

        if let Some(old) = state.entries.remove(&key) {
            state.bytes = state.bytes.saturating_sub(old.bytes.len());
        }
        while !state.entries.is_empty()
            && (state.entries.len() >= self.max_entries || state.bytes + len > self.max_bytes)
        {
            let Some(oldest) = state
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(old) = state.entries.remove(&oldest) {
                state.bytes = state.bytes.saturating_sub(old.bytes.len());
            }
        }

        state.clock = state.clock.wrapping_add(1);
        let used = state.clock;
        state.bytes += len;
        state.entries.insert(key, CachedInit { bytes, used });
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.state
            .lock()
            .map(|state| state.entries.len())
            .unwrap_or(0)
    }

    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.state.lock().map(|state| state.bytes).unwrap_or(0)
    }
}

/// One running proxy. Dropping it stops the server: the listener closes at
/// once and the poll thread exits after its current request.
pub struct Proxy {
    url: Url,
    shared: Arc<Shared>,
    listener: Option<JoinHandle<()>>,
    poller: Option<JoinHandle<()>>,
}

impl Proxy {
    pub fn start(config: ProxyConfig) -> Result<Self, Error> {
        let token = token();
        let base = format!("/{token}");
        let master = rewrite_master(&config.master_text, Some(config.index), |index| {
            format!("{base}/v/{index}/live.m3u8")
        })?
        .body;

        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(Error::Bind)?;
        listener.set_nonblocking(true).map_err(Error::Bind)?;
        let addr = listener.local_addr().map_err(Error::Bind)?;
        let url = Url::parse(&format!("http://{addr}{base}/master.m3u8"))?;

        let window = clamp_window(config.window);
        let shared = Arc::new(Shared {
            token,
            index: config.index,
            master,
            channel: config.channel,
            variant: config.variant,
            normal_url: config.normal_url,
            upstream: config.upstream,
            poll: config.poll.max(Duration::from_millis(20)),
            break_timeout: config.break_timeout,
            #[cfg(debug_assertions)]
            fault_after: config.fault_after,
            stop: AtomicBool::new(false),
            init_cache: InitCache::new(INIT_CACHE_ENTRIES, INIT_CACHE_BYTES),
            ready: Condvar::new(),
            inner: Mutex::new(Inner {
                splicer: Splicer::new(base, window),
                segments: HashMap::new(),
                inits: HashMap::new(),
                status: ProxyStatus::default(),
            }),
        });

        let accept = {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("spectate-proxy".to_string())
                .spawn(move || accept_loop(listener, shared))
                .map_err(Error::Spawn)?
        };
        let stop_on_failure = Arc::clone(&shared);
        let poll = {
            let shared = Arc::clone(&shared);
            match thread::Builder::new()
                .name("spectate-proxy-poll".to_string())
                .spawn(move || poll_loop(shared))
            {
                Ok(poll) => poll,
                Err(err) => {
                    stop_on_failure.stop.store(true, Ordering::Relaxed);
                    let _ = accept.join();
                    return Err(Error::Spawn(err));
                }
            }
        };

        tracing::info!(
            window_seconds = window.as_secs(),
            index = config.index,
            "local HLS proxy started"
        );

        Ok(Self {
            url,
            shared,
            listener: Some(accept),
            poller: Some(poll),
        })
    }

    /// The playlist mpv loads. It is the only URL mpv ever sees.
    pub fn playlist_url(&self) -> &Url {
        &self.url
    }

    pub fn status(&self) -> ProxyStatus {
        self.shared
            .inner
            .lock()
            .map(|inner| inner.status.clone())
            .unwrap_or_default()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);

        // The accept loop wakes on its own within its poll interval, then
        // drops the listener and closes the socket, so mpv's next request
        // fails instead of hanging.
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }

        // The poll thread may be inside a request with a timeout. Let it
        // finish on its own rather than blocking whoever stopped playback.
        drop(self.poller.take());
    }
}

fn token() -> String {
    const CHARS: &[u8] = b"0123456789abcdef";
    let mut rng = rand::rng();

    (0..32)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    while !shared.stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let shared = shared.clone();
                let spawned = thread::Builder::new()
                    .name("spectate-proxy-http".to_string())
                    .spawn(move || serve(stream, &shared));
                if spawned.is_err() {
                    tracing::warn!("could not serve a proxy request");
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break,
        }
    }
}

fn serve(mut stream: TcpStream, shared: &Shared) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));

    let Ok(Some(request)) = Request::read(&mut stream) else {
        return;
    };
    let head_only = request.method == "HEAD";
    let response = route(shared, &request);

    let _ = response.write_to(&mut stream, head_only);
}

struct Request {
    method: String,
    path: String,
}

impl Request {
    fn read(stream: &mut TcpStream) -> std::io::Result<Option<Self>> {
        let mut buffer = Vec::with_capacity(1024);
        let mut chunk = [0u8; 1024];

        while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            if buffer.len() > 8192 {
                return Ok(None);
            }
            let read = stream.read(&mut chunk)?;
            if read == 0 {
                return Ok(None);
            }
            buffer.extend_from_slice(&chunk[..read]);
        }

        let text = String::from_utf8_lossy(&buffer);
        let line = text.lines().next().unwrap_or_default();
        let mut parts = line.split(' ');
        let method = parts.next().unwrap_or_default().to_string();
        let path = parts.next().unwrap_or("/").to_string();

        Ok(Some(Self { method, path }))
    }
}

struct Response {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

impl Response {
    fn playlist(body: String) -> Self {
        Self {
            status: 200,
            content_type: "application/vnd.apple.mpegurl",
            body: body.into_bytes(),
        }
    }

    fn media(body: Vec<u8>) -> Self {
        Self {
            status: 200,
            content_type: "application/octet-stream",
            body,
        }
    }

    fn text(status: u16, body: &str) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: body.as_bytes().to_vec(),
        }
    }

    fn not_found() -> Self {
        Self::text(404, "not found")
    }

    fn write_to(self, stream: &mut TcpStream, head_only: bool) -> std::io::Result<()> {
        let reason = match self.status {
            200 => "OK",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            502 => "Bad Gateway",
            503 => "Service Unavailable",
            _ => "Error",
        };

        let header = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            self.status,
            reason,
            self.content_type,
            self.body.len()
        );

        stream.write_all(header.as_bytes())?;
        if !head_only {
            stream.write_all(&self.body)?;
        }

        stream.flush()
    }
}

fn route(shared: &Shared, request: &Request) -> Response {
    if request.method != "GET" && request.method != "HEAD" {
        return Response::text(405, "method not allowed");
    }

    let path = request.path.split('?').next().unwrap_or("");
    let Some(rest) = path.strip_prefix('/') else {
        return Response::not_found();
    };
    let Some((token, rest)) = rest.split_once('/') else {
        return Response::not_found();
    };
    if token != shared.token {
        return Response::text(403, "forbidden");
    }

    if rest == "master.m3u8" {
        return Response::playlist(shared.master.clone());
    }

    let mut parts = rest.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("v"), Some(index), Some("live.m3u8")) => match index.parse::<usize>() {
            Ok(index) if index == shared.index => media(shared),
            _ => Response::not_found(),
        },
        (Some("seg"), Some(id), None) => segment(shared, id),
        (Some("init"), Some(id), None) => init(shared, id),
        _ => Response::not_found(),
    }
}

fn media(shared: &Shared) -> Response {
    let Ok(mut inner) = shared.inner.lock() else {
        return Response::text(503, "busy");
    };

    // mpv asks for the media playlist as soon as it reads the master. The
    // first upstream poll runs at the same time, so hold this request until
    // there is something to play. A break with no clean session ends in a
    // fatal status, which also stops the wait.
    if inner.splicer.is_empty() {
        let deadline = Instant::now() + shared.break_timeout + Duration::from_secs(2);
        while inner.splicer.is_empty() && inner.status.fatal.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match shared.ready.wait_timeout(inner, left) {
                Ok((guard, _)) => inner = guard,
                Err(err) => inner = err.into_inner().0,
            }
        }
    }
    if inner.splicer.is_empty() {
        // Never hand mpv an empty live playlist; the app restarts the direct
        // stream when the proxy reports the fatal break.
        return Response::text(503, "no stream yet");
    }

    let rendered = inner.splicer.render();
    for (id, url) in rendered.segments {
        inner.segments.insert(id, url);
    }
    for (id, url, byterange) in rendered.inits {
        inner.inits.insert(id, (url, byterange));
    }
    if let Some(oldest) = inner.splicer.oldest_id() {
        inner
            .segments
            .retain(|id, _| id.saturating_add(SEGMENT_GRACE) >= oldest);
    }
    let segments = inner.splicer.len();
    inner.status.segments = segments;
    inner.status.window = inner.splicer.window_info();

    Response::playlist(rendered.body)
}

fn segment(shared: &Shared, id: &str) -> Response {
    let Ok(id) = id.parse::<u64>() else {
        return Response::not_found();
    };

    let url = {
        let Ok(inner) = shared.inner.lock() else {
            return Response::text(503, "busy");
        };
        inner.segments.get(&id).cloned()
    };
    let Some(url) = url else {
        return Response::not_found();
    };

    match shared.upstream.bytes(&url) {
        Ok(bytes) => Response::media(bytes),
        Err(err) => {
            tracing::warn!(error = %err, "proxy segment fetch failed");
            Response::text(502, "upstream fetch failed")
        }
    }
}

fn init(shared: &Shared, id: &str) -> Response {
    let Ok(id) = id.parse::<u64>() else {
        return Response::not_found();
    };

    let entry = {
        let Ok(inner) = shared.inner.lock() else {
            return Response::text(503, "busy");
        };
        inner.inits.get(&id).cloned()
    };
    let Some((url, range)) = entry else {
        return Response::not_found();
    };

    let key: InitKey = (
        url.as_str().to_string(),
        range.map(|range| (range.offset, range.length)),
    );
    if let Some(bytes) = shared.init_cache.get(&key) {
        return Response::media((*bytes).clone());
    }

    // `#EXT-X-MAP` can name a slice of one upstream file. Fetch the whole
    // section and slice it here, so an upstream that ignores a `Range` request
    // cannot hand mpv the wrong bytes.
    let bytes = match shared.upstream.bytes(&url) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::warn!(error = %err, "proxy init fetch failed");
            return Response::text(502, "upstream fetch failed");
        }
    };
    let Some(range) = range else {
        shared.init_cache.insert(key, bytes.clone());
        return Response::media(bytes);
    };

    // Validate the range against the body before serving or caching a slice.
    match range.bytes(&bytes) {
        Some(slice) => {
            shared.init_cache.insert(key, slice.to_vec());
            Response::media(slice.to_vec())
        }
        None => {
            tracing::warn!("the upstream init body is shorter than its byte range");
            Response::text(502, "upstream init range out of bounds")
        }
    }
}

#[derive(Default)]
struct BreakState {
    in_break: bool,
    clean: Option<CleanSession>,
    break_started: Option<Instant>,
    /// When the current run without any clean session began.
    no_clean_since: Option<Instant>,
    retry_at: Option<Instant>,
    upgrade_at: Option<Instant>,
    clean_playing: bool,
    failures: u32,
}

fn poll_loop(shared: Arc<Shared>) {
    let mut state = BreakState::default();
    #[cfg(debug_assertions)]
    let entered = Instant::now();

    while !shared.stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        state.poll(&shared);

        #[cfg(debug_assertions)]
        if let Some(after) = shared.fault_after
            && entered.elapsed() >= after
        {
            tracing::warn!("debug fault injection stopped the local HLS proxy");
            set_status(&shared, |status| {
                status.fatal = Some("debug fault injection".to_string());
            });
            shared.stop.store(true, Ordering::Relaxed);
            break;
        }

        sleep(shared.poll.saturating_sub(started.elapsed()), &shared);
    }
}

impl BreakState {
    fn poll(&mut self, shared: &Shared) {
        let now = Instant::now();

        match shared.upstream.media_playlist(&shared.normal_url) {
            Ok(media) => {
                self.failures = 0;

                if media.has_clean_tail() {
                    if self.in_break {
                        self.end_break(shared);
                    }
                    append(shared, Source::Normal, &media);
                } else {
                    // Keep the normal cursor moving through the ad segments
                    // while a clean session plays, so the exit rejoins after
                    // them instead of replaying the break.
                    observe(shared, Source::Normal, &media);
                    if !self.in_break {
                        self.begin_break(shared, now);
                    }
                }
            }
            Err(err) => self.on_error(shared, err),
        }

        if self.in_break {
            self.poll_break(shared, now);
        }
    }

    fn begin_break(&mut self, shared: &Shared, now: Instant) {
        self.in_break = true;
        self.clean = None;
        self.clean_playing = false;
        self.break_started = Some(now);
        self.no_clean_since = Some(now);
        self.retry_at = None;
        self.upgrade_at = None;
        tracing::info!("ad break detected; opening fresh sessions");
        set_status(shared, |status| {
            status.in_break = true;
            status.preview = false;
        });
        self.open_session(shared, now);
    }

    fn open_session(&mut self, shared: &Shared, now: Instant) {
        match shared
            .upstream
            .clean_session(&shared.channel, &shared.variant)
        {
            Ok(clean) => {
                tracing::info!(variant = %clean.variant.id, "clean full-quality session found");
                self.clean = Some(clean);
                self.retry_at = None;
                self.upgrade_at = None;
                restart_splice(shared, Source::Clean);
                set_status(shared, |status| status.preview = false);
                return;
            }
            Err(err) => {
                tracing::info!(error = %err, "no clean full-quality session yet");
            }
        }

        match shared
            .upstream
            .preview_session(&shared.channel, &shared.variant)
        {
            Ok(preview) => {
                tracing::info!(
                    variant = %preview.variant.id,
                    resolution = ?preview.variant.resolution,
                    "clean preview session found"
                );
                self.clean = Some(preview);
                self.retry_at = None;
                self.upgrade_at = Some(now + UPGRADE_RETRY);
                restart_splice(shared, Source::Clean);
                set_status(shared, |status| status.preview = true);
            }
            Err(err) => {
                tracing::warn!(error = %err, "no clean session for the break");
                self.retry_at = Some(now + SESSION_RETRY);
            }
        }
    }

    fn poll_break(&mut self, shared: &Shared, now: Instant) {
        if self.clean.is_none() {
            // Give up only when the break has gone this long without any
            // clean content. A session that resolves but never serves a clean
            // segment counts, because the clock restarts at its last success.
            if self
                .no_clean_since
                .is_some_and(|since| now.duration_since(since) >= shared.break_timeout)
            {
                self.give_up(shared);
                return;
            }
            if self.retry_at.is_some_and(|retry| now >= retry) {
                self.open_session(shared, now);
            }
            return;
        }

        if let Some(at) = self.upgrade_at
            && now >= at
        {
            // Keep trying the full-quality lists while a preview plays.
            match shared
                .upstream
                .clean_session(&shared.channel, &shared.variant)
            {
                Ok(full) => {
                    tracing::info!("upgraded the preview to a full-quality session");
                    self.clean = Some(full);
                    self.no_clean_since = None;
                    self.upgrade_at = None;
                    restart_splice(shared, Source::Clean);
                    set_status(shared, |status| status.preview = false);
                }
                Err(_) => self.upgrade_at = Some(now + UPGRADE_RETRY),
            }
        }

        let Some(clean) = self.clean.clone() else {
            return;
        };

        match shared.upstream.media_playlist(&clean.url) {
            Ok(media) if media.has_clean_tail() => {
                let outcome = append(shared, Source::Clean, &media);
                if outcome.added > 0 {
                    self.no_clean_since = None;
                }
                if outcome.added > 0 && !self.clean_playing {
                    self.clean_playing = true;
                    if let Some(started) = self.break_started {
                        let waited = started.elapsed();
                        tracing::info!(ms = waited.as_millis(), "clean playback spliced");
                        let ms = u64::try_from(waited.as_millis()).unwrap_or(u64::MAX);
                        set_status(shared, |status| status.break_ms = Some(ms));
                    }
                }
            }
            Ok(_) => {
                tracing::info!("the clean session caught the break; opening another");
                self.clean = None;
                self.no_clean_since.get_or_insert(now);
                self.retry_at = Some(now + SESSION_RETRY);
            }
            Err(err) => {
                tracing::warn!(error = %err, "clean playlist poll failed");
                self.clean = None;
                self.no_clean_since.get_or_insert(now);
                self.retry_at = Some(now + SESSION_RETRY);
            }
        }
    }

    fn give_up(&mut self, shared: &Shared) {
        tracing::warn!("no clean session during the ad break; falling back to the direct stream");
        set_status(shared, |status| {
            status.fatal = Some("no clean stream during the ad break".to_string());
        });
        shared.stop.store(true, Ordering::Relaxed);
    }

    fn end_break(&mut self, shared: &Shared) {
        self.in_break = false;
        self.clean = None;
        self.break_started = None;
        self.no_clean_since = None;
        self.retry_at = None;
        self.upgrade_at = None;
        self.clean_playing = false;
        tracing::info!("ad break over");
        set_status(shared, |status| {
            status.in_break = false;
            status.preview = false;
        });
    }

    fn on_error(&mut self, shared: &Shared, err: Error) {
        let message = err.to_string();

        // A clean session has its own playback token. The normal list failing
        // (an expired token, a 404) must not stop a clean session that is
        // already serving content, so keep polling the clean list.
        if self.clean.is_some() {
            tracing::warn!(
                error = %message,
                "normal playlist poll failed; keeping the clean session"
            );
            return;
        }
        // During a break with no clean session yet, the break timeout decides;
        // the normal list failing is what the timeout exists for.
        if self.in_break {
            tracing::warn!(
                error = %message,
                "normal playlist poll failed during the break"
            );
            return;
        }

        self.failures += 1;
        tracing::warn!(
            error = %message,
            failures = self.failures,
            "normal playlist poll failed"
        );
        if fatal_playlist_error(&message) || self.failures >= 3 {
            tracing::warn!("giving up on the normal session");
            set_status(shared, |status| status.fatal = Some(message));
            // Stop the server so the app's fallback sees a dead proxy. The
            // app then restarts playback on the direct stream.
            shared.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn fatal_playlist_error(message: &str) -> bool {
    ["401", "403", "404", "token", "Unauthorized", "login"]
        .iter()
        .any(|needle| message.contains(needle))
}

fn append(shared: &Shared, source: Source, playlist: &MediaPlaylist) -> Append {
    let outcome = {
        let Ok(mut inner) = shared.inner.lock() else {
            return Append::default();
        };

        let outcome = inner.splicer.append(source, playlist);
        inner.status.segments = inner.splicer.len();
        inner.status.window = inner.splicer.window_info();
        if outcome.spliced {
            inner.status.spliced += 1;
        }
        if outcome.added > 0 {
            // Counts only: the playlists carry session addresses.
            tracing::debug!(
                ?source,
                added = outcome.added,
                ads = outcome.ads,
                jumped = outcome.jumped,
                "synthetic playlist updated"
            );
        }

        outcome
    };

    shared.ready.notify_all();
    outcome
}

fn observe(shared: &Shared, source: Source, playlist: &MediaPlaylist) {
    if let Ok(mut inner) = shared.inner.lock() {
        inner.splicer.observe(source, playlist);
    }
}

fn restart_splice(shared: &Shared, source: Source) {
    if let Ok(mut inner) = shared.inner.lock() {
        inner.splicer.restart(source);
    }
}

fn set_status(shared: &Shared, update: impl FnOnce(&mut ProxyStatus)) {
    if let Ok(mut inner) = shared.inner.lock() {
        update(&mut inner.status);
    }
    // A request may be waiting for the first segments or for a fatal break.
    shared.ready.notify_all();
}

fn sleep(duration: Duration, shared: &Shared) {
    let deadline = Instant::now() + duration;

    while !shared.stop.load(Ordering::Relaxed) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(Duration::from_millis(25)));
    }
}

#[cfg(test)]
mod tests {
    use super::{InitCache, InitKey};

    fn key(name: &str) -> InitKey {
        (name.to_string(), None)
    }

    #[test]
    fn a_cached_init_is_returned_and_marked_recent() {
        let cache = InitCache::new(2, 100);
        cache.insert(key("a"), vec![1, 2]);
        cache.insert(key("b"), vec![3]);
        assert_eq!(
            cache.get(&key("a")).as_deref().map(Vec::as_slice),
            Some(&[1, 2][..])
        );

        cache.insert(key("c"), vec![4]);

        assert!(cache.get(&key("a")).is_some());
        assert!(cache.get(&key("b")).is_none());
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn the_byte_budget_evicts_the_oldest_entry() {
        let cache = InitCache::new(4, 6);
        cache.insert(key("a"), vec![0; 4]);
        cache.insert(key("b"), vec![0; 4]);

        assert!(cache.get(&key("a")).is_none());
        assert!(cache.get(&key("b")).is_some());
        assert_eq!(cache.bytes(), 4);
    }

    #[test]
    fn an_init_larger_than_the_budget_is_not_cached() {
        let cache = InitCache::new(4, 3);
        cache.insert(key("large"), vec![0; 4]);

        assert!(cache.get(&key("large")).is_none());
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.bytes(), 0);
    }

    #[test]
    fn replacing_a_key_does_not_double_count_its_bytes() {
        let cache = InitCache::new(2, 10);
        cache.insert(key("a"), vec![0; 3]);
        cache.insert(key("a"), vec![0; 2]);

        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), 2);
        assert_eq!(cache.get(&key("a")).map(|bytes| bytes.len()), Some(2));
    }

    #[test]
    fn range_and_whole_section_keys_are_distinct() {
        let cache = InitCache::new(3, 100);
        cache.insert(("url".to_string(), None), vec![1]);
        cache.insert(("url".to_string(), Some((0, 2))), vec![2, 3]);

        assert_eq!(cache.len(), 2);
        assert_eq!(
            cache
                .get(&("url".to_string(), Some((0, 2))))
                .map(|bytes| bytes.len()),
            Some(2)
        );
    }
}
