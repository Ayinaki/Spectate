use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rand::Rng;
use spectate_twitch::{AccessToken, MediaPlaylist, NormalFailure, Variant, normal_failure};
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
/// A clean-session resolve that outlives this is abandoned. Its client calls
/// have their own timeouts, but a stuck one must not hold the break deadline.
const RESOLVE_BUDGET: Duration = Duration::from_secs(8);
/// Playlist fetches run on this many workers, created once per proxy.
const FETCH_WORKERS: usize = 2;
/// Fetch jobs waiting behind the workers. A full queue backs the caller off.
const FETCH_BACKLOG: usize = 8;
/// Segment ids this far behind the window start stay fetchable, so mpv never
/// loses a segment it just asked for.
const SEGMENT_GRACE: u64 = 300;
/// Init sections are small; a handful is enough for repeated playlist renders.
const INIT_CACHE_ENTRIES: usize = 8;
/// Keep init bodies well under a segment's size, even for a long VOD.
const INIT_CACHE_BYTES: usize = 4 * 1024 * 1024;
/// Segment bodies kept for a seek back. A 1080p60 segment measured 1.84 MiB
/// and about two seconds, so a 60, 180, or 300 second window needs roughly 30,
/// 90, or 150 bodies. These entry caps leave room for a few more.
const SEGMENT_CACHE_ENTRIES_SHORT: usize = 36;
const SEGMENT_CACHE_ENTRIES_NORMAL: usize = 108;
const SEGMENT_CACHE_ENTRIES_LONG: usize = 180;
/// The byte budgets for the same windows. They hold 34, 104, and 174 measured
/// bodies, or 68, 208, and 348 seconds, which is headroom over each window.
const SEGMENT_CACHE_BYTES_SHORT: usize = 64 * 1024 * 1024;
const SEGMENT_CACHE_BYTES_NORMAL: usize = 192 * 1024 * 1024;
const SEGMENT_CACHE_BYTES_LONG: usize = 320 * 1024 * 1024;
/// A single body over this size is served but not kept.
const SEGMENT_CACHE_MAX_BODY: usize = 8 * 1024 * 1024;

/// Give each DVR window a cache with room for its own segments. The earlier
/// 24, 64, and 96 MiB numbers assumed six second segments; the live stream
/// serves two second segments, so those caps held only 26, 68, and 104 seconds
/// and evicted bodies the window still needed.
fn segment_cache_entries(window: Duration) -> usize {
    let seconds = window.as_secs();
    if seconds <= 60 {
        SEGMENT_CACHE_ENTRIES_SHORT
    } else if seconds <= 180 {
        SEGMENT_CACHE_ENTRIES_NORMAL
    } else {
        SEGMENT_CACHE_ENTRIES_LONG
    }
}

fn segment_cache_bytes(window: Duration) -> usize {
    let seconds = window.as_secs();
    if seconds <= 60 {
        SEGMENT_CACHE_BYTES_SHORT
    } else if seconds <= 180 {
        SEGMENT_CACHE_BYTES_NORMAL
    } else {
        SEGMENT_CACHE_BYTES_LONG
    }
}
/// A wait this long for the playlist lock can hold up a segment request, so
/// it gets a log line.
const LOCK_WAIT: Duration = Duration::from_millis(50);
/// A poll stage or iteration this long is worth a line: mpv reloads the media
/// playlist every couple of seconds, so a slow poll is half of a stall.
const SLOW_POLL: Duration = Duration::from_millis(100);
/// A single upstream fetch this long is part of the tail. One debug line names
/// the kind, host and cache state, so a slow summary can be traced to a cause.
const SLOW_FETCH: Duration = Duration::from_millis(100);
/// A poll loop that has not finished an iteration for this long is stuck.
const POLL_STALL: Duration = Duration::from_secs(2);
/// A poll loop stuck this long is dead. The watchdog records a fatal and stops
/// the proxy, so the app's direct-stream fallback runs instead of waiting for
/// mpv to give up on a playlist that will not advance.
const POLL_DEAD: Duration = Duration::from_secs(6);
/// A playlist fetch pending this long has stopped making progress. It keeps
/// the poll loop's progress check disabled, so it is a stall of its own.
const FETCH_STALL: Duration = Duration::from_secs(8);
/// How often the watchdog reads the poll loop's heartbeat.
const WATCHDOG_TICK: Duration = Duration::from_millis(250);
/// A media playlist request this overdue names itself. mpv reloads every
/// couple of seconds, so a normal gap never reaches this; the silence that
/// preceded the end of file was four seconds.
const MEDIA_QUIET: Duration = Duration::from_secs(4);
/// Concurrent segment and init fetches. mpv holds a few of those and one media
/// playlist at once, so eight leaves room without letting a local client start
/// threads without limit.
const MAX_CONNECTIONS: usize = 8;
/// Spare connections for playlist requests, on top of `MAX_CONNECTIONS`. A
/// segment fetch holds its connection for its whole upstream read, so without
/// this headroom a slow segment refuses mpv the media playlist it reloads
/// every couple of seconds.
const PLAYLIST_CONNECTIONS: usize = 2;
/// The longest one read may wait. It is only the upper bound: each read gets
/// the smaller of this and the request's remaining time.
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// One request's whole head must arrive within this, however slowly the client
/// sends it, so a byte every few seconds cannot hold a thread. Tests use a
/// short deadline so a partial request does not add ten seconds to the suite;
/// shortcut: no test covers the production value, raise the test deadline if
/// the read loop changes.
const REQUEST_DEADLINE: Duration = Duration::from_millis(if cfg!(test) { 800 } else { 10_000 });
/// The largest request head accepted. A request line, a host and a couple of
/// headers fit well inside it, so a client that sends more is answered 400
/// instead of being dropped without a reply.
const MAX_HEAD: usize = 8192;
/// Consecutive rate-limit answers that mean the normal session is gone. Each
/// one is a delay, so this many is minutes of waiting, not a burst.
const RATE_LIMIT_ATTEMPTS: u32 = 8;
/// A dead normal session gets this many full resolves before the proxy gives up.
const NORMAL_RECOVERY_ATTEMPTS: u8 = 3;
/// Waits before the second and third recovery attempts, so the whole sequence
/// stays near fifteen seconds before the old fatal path runs.
const NORMAL_RECOVERY_DELAYS: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(10)];
/// How often a running proxy writes its summary line.
const SUMMARY_INTERVAL: Duration = Duration::from_secs(60);
/// Fetch times kept for the percentile in one summary. The longest wait is
/// tracked separately, so this only has to hold enough samples for a stable
/// p95.
const FETCH_SAMPLES: usize = 256;
/// A rejected segment URL can refresh the media playlist at most once in this
/// window, so a real outage cannot turn into a request storm.
const SEGMENT_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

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
        auth: Option<(AccessToken, bool)>,
    ) -> Self {
        Self {
            channel,
            index,
            variant,
            normal_url,
            master_text,
            upstream: Arc::new(crate::upstream::TwitchUpstream::new(auth)),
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
    /// Distinct ad segments this proxy refused to hand the player.
    pub ads_skipped: u64,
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

/// Counters for the app's Stats panel. Every field is a plain atomic read, so
/// the panel never waits for the playlist lock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProxyMetrics {
    /// Non-empty segment bodies served to the player.
    pub segments_served: u64,
    /// Master and media playlist responses served with a 200.
    pub playlists_served: u64,
    /// Segment or init bodies returned from a cache without an upstream read.
    pub cache_hits: u64,
    /// Segment or init bodies that had to be fetched upstream.
    pub cache_misses: u64,
    /// Segment and init upstream reads that returned an error or an empty body.
    pub fetch_failures: u64,
    /// The longest segment or init upstream read since the last reset.
    pub longest_wait_ms: u64,
    /// Distinct ad segments this proxy refused to hand the player.
    pub ads_skipped: u64,
    /// Segment bodies held in the cache right now.
    pub cache_entries: usize,
    /// Bytes those bodies occupy.
    pub cache_bytes: usize,
    /// Entries removed to make room since the proxy started.
    pub evictions: u64,
}

/// The atomics behind `ProxyMetrics`. Nothing here takes a lock.
#[derive(Default)]
struct Metrics {
    segments_served: AtomicU64,
    playlists_served: AtomicU64,
    cache_hits: AtomicU64,
    cache_misses: AtomicU64,
    fetch_failures: AtomicU64,
    longest_wait_ms: AtomicU64,
    ads_skipped: AtomicU64,
    window: Mutex<FetchWindow>,
}

impl Metrics {
    fn snapshot(&self) -> ProxyMetrics {
        ProxyMetrics {
            segments_served: self.segments_served.load(Ordering::Relaxed),
            playlists_served: self.playlists_served.load(Ordering::Relaxed),
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
            cache_misses: self.cache_misses.load(Ordering::Relaxed),
            fetch_failures: self.fetch_failures.load(Ordering::Relaxed),
            longest_wait_ms: self.longest_wait_ms.load(Ordering::Relaxed),
            ads_skipped: self.ads_skipped.load(Ordering::Relaxed),
            cache_entries: 0,
            cache_bytes: 0,
            evictions: 0,
        }
    }

    /// Count the ad segments the splicer dropped instead of rendering.
    fn note_ads_skipped(&self, ads: u64) {
        self.ads_skipped.fetch_add(ads, Ordering::Relaxed);
    }

    fn reset_longest_wait(&self) {
        self.longest_wait_ms.store(0, Ordering::Relaxed);
    }

    /// The summary for the current window, if any fetch was measured. The
    /// existing Stats counters stay cumulative; this takes their deltas.
    fn take_summary(&self, channel: &str, cache: CacheUsage) -> Option<String> {
        let now = self.snapshot();
        let mut window = self.window.lock().ok()?;
        window.take(channel, now, cache)
    }

    fn note_segment(&self) {
        self.segments_served.fetch_add(1, Ordering::Relaxed);
    }

    fn note_playlist(&self) {
        self.playlists_served.fetch_add(1, Ordering::Relaxed);
    }

    fn note_cache_hit(&self) {
        self.cache_hits.fetch_add(1, Ordering::Relaxed);
    }

    fn note_cache_miss(&self) {
        self.cache_misses.fetch_add(1, Ordering::Relaxed);
    }

    fn note_fetch_failure(&self) {
        self.fetch_failures.fetch_add(1, Ordering::Relaxed);
    }

    fn note_wait(&self, waited: Duration) {
        let millis = u64::try_from(waited.as_millis()).unwrap_or(u64::MAX);
        self.longest_wait_ms.fetch_max(millis, Ordering::Relaxed);
        if let Ok(mut window) = self.window.lock() {
            window.push(millis);
        }
    }
}

/// The fetch times for one summary window. The ring is fixed size and never
/// allocates; the summary drains it once a minute.
struct FetchWindow {
    samples: [u32; FETCH_SAMPLES],
    len: usize,
    next: usize,
    longest_ms: u32,
    last: ProxyMetrics,
}

impl Default for FetchWindow {
    fn default() -> Self {
        Self {
            samples: [0; FETCH_SAMPLES],
            len: 0,
            next: 0,
            longest_ms: 0,
            last: ProxyMetrics::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FetchStats {
    median_ms: u64,
    p95_ms: u64,
    longest_ms: u64,
}

/// The segment cache numbers that go into one summary line.
#[derive(Debug, Clone, Copy)]
struct CacheUsage {
    entries: usize,
    bytes: usize,
    evictions: u64,
    cap_bytes: usize,
    cap_entries: usize,
}

impl FetchWindow {
    fn push(&mut self, millis: u64) {
        let sample = u32::try_from(millis).unwrap_or(u32::MAX);
        self.samples[self.next] = sample;
        self.next = (self.next + 1) % FETCH_SAMPLES;
        self.len = (self.len + 1).min(FETCH_SAMPLES);
        self.longest_ms = self.longest_ms.max(sample);
    }

    fn stats(&self) -> Option<FetchStats> {
        if self.len == 0 {
            return None;
        }

        // A stack copy, not a heap list. Sorting 256 numbers once a minute is
        // cheap, and the hot path only writes one slot.
        let mut sorted = [0u32; FETCH_SAMPLES];
        sorted[..self.len].copy_from_slice(&self.samples[..self.len]);
        sorted[..self.len].sort_unstable();

        let middle = self.len / 2;
        let median_ms = if self.len.is_multiple_of(2) {
            (u64::from(sorted[middle - 1]) + u64::from(sorted[middle])) / 2
        } else {
            u64::from(sorted[middle])
        };
        // Nearest-rank p95: the smallest value at or above 95 percent of the
        // samples. The index is clamped for a one-sample window.
        let rank = (95 * self.len).div_ceil(100);
        let p95 = sorted[rank.saturating_sub(1).min(self.len - 1)];

        Some(FetchStats {
            median_ms,
            p95_ms: u64::from(p95),
            longest_ms: u64::from(self.longest_ms),
        })
    }

    /// Format one line and clear the window. `last` advances even when the
    /// window had no samples, so skipped intervals do not leak counts forward.
    fn take(&mut self, channel: &str, now: ProxyMetrics, cache: CacheUsage) -> Option<String> {
        let fetched = now.cache_misses.saturating_sub(self.last.cache_misses);
        let cached = now.cache_hits.saturating_sub(self.last.cache_hits);
        let playlists = now
            .playlists_served
            .saturating_sub(self.last.playlists_served);
        let failures = now.fetch_failures.saturating_sub(self.last.fetch_failures);
        self.last = now;

        let stats = self.stats();
        self.len = 0;
        self.next = 0;
        self.longest_ms = 0;
        let stats = stats?;

        let total = fetched.saturating_add(cached);
        let hit_pct = if total == 0 {
            0.0
        } else {
            cached as f64 * 100.0 / total as f64
        };

        Some(format!(
            "channel={channel} proxy 60s summary: segments_fetched={fetched} segments_cached={cached} cache_hit_pct={hit_pct:.1} playlist_requests={playlists} upstream_fetch_failures={failures} segment_cache_entries={} segment_cache_bytes={} segment_cache_cap_bytes={} segment_cache_cap_entries={} segment_cache_evictions={} median_ms={} p95_ms={} longest_wait_ms={}",
            cache.entries,
            cache.bytes,
            cache.cap_bytes,
            cache.cap_entries,
            cache.evictions,
            stats.median_ms,
            stats.p95_ms,
            stats.longest_ms
        ))
    }
}

struct Shared {
    token: String,
    index: usize,
    master: String,
    channel: String,
    variant: Variant,
    normal_url: Mutex<Url>,
    upstream: Arc<dyn Upstream>,
    /// Playlist fetches, so a poll does not create a thread every second.
    fetchers: FetchPool,
    poll: Duration,
    break_timeout: Duration,
    #[cfg(debug_assertions)]
    fault_after: Option<Duration>,
    stop: AtomicBool,
    /// Connections being served, capped by `MAX_CONNECTIONS` plus the playlist
    /// headroom.
    connections: AtomicUsize,
    /// Segment and init fetches being served, capped by `MAX_CONNECTIONS`.
    segments: AtomicUsize,
    /// Counters for the app's Stats panel.
    metrics: Metrics,
    init_cache: InitCache,
    /// Segment bodies kept for a seek back, keyed by absolute URL.
    segment_cache: SegmentCache,
    /// Media playlist request counts, reported once a second.
    playlist: PlaylistStats,
    /// When the last media playlist response was served, for slow-fetch logs.
    last_playlist: Mutex<Option<Instant>>,
    /// The last time a segment 401 or 403 refreshed the media playlist.
    last_segment_refresh: Mutex<Option<Instant>>,
    /// Stamped by the poll loop, read by the watchdog.
    heartbeat: Heartbeat,
    /// The last poll stage the loop finished, read by the watchdog.
    stage: StageClock,
    /// The fatal reason, kept outside `inner` so a poisoned playlist lock
    /// cannot hide it from `status()`.
    fatal: Mutex<Option<String>>,
    /// Set the first time a poisoned lock is recovered, so the warning is one
    /// line rather than one per request.
    poisoned: AtomicBool,
    inner: Mutex<Inner>,
    /// Wakes the media endpoint once the first playlist has segments.
    ready: Condvar,
}

impl Shared {
    fn has_segments(&self) -> bool {
        !lock_inner(self, "has_segments").splicer.is_empty()
    }

    fn log_summary(&self) {
        let (cache_entries, cache_bytes) = self.segment_cache.occupancy();
        let cache = CacheUsage {
            entries: cache_entries,
            bytes: cache_bytes,
            evictions: self.segment_cache.evictions(),
            cap_bytes: self.segment_cache.max_bytes(),
            cap_entries: self.segment_cache.max_entries(),
        };
        if let Some(line) = self.metrics.take_summary(&self.channel, cache) {
            tracing::info!("{}", line);
        }
    }

    fn note_playlist_served(&self) {
        if let Ok(mut at) = self.last_playlist.lock() {
            *at = Some(Instant::now());
        }
    }

    fn since_playlist_ms(&self) -> Option<u128> {
        let at = self.last_playlist.lock().ok()?;
        at.as_ref().map(|at| at.elapsed().as_millis())
    }

    fn current_normal_url(&self) -> Url {
        self.normal_url
            .lock()
            .map(|url| url.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }

    fn set_normal_url(&self, url: Url) {
        *self
            .normal_url
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = url;
    }

    /// Reserve the one refresh allowed in this window. The timestamp is set
    /// before the network call, so two failed requests cannot both refresh.
    fn begin_segment_refresh(&self) -> bool {
        let Ok(mut last) = self.last_segment_refresh.lock() else {
            return false;
        };
        let now = Instant::now();
        if last
            .as_ref()
            .is_some_and(|at| now.saturating_duration_since(*at) < SEGMENT_REFRESH_INTERVAL)
        {
            return false;
        }
        *last = Some(now);
        true
    }
}

/// `since_playlist_ms` is read when the fetch ends. Subtract `waited_ms` for
/// the gap when it started.
fn note_slow_fetch(
    shared: &Shared,
    kind: &'static str,
    cache_miss: bool,
    host: &str,
    id: Option<u64>,
    waited: Duration,
) {
    if waited < SLOW_FETCH {
        return;
    }

    tracing::debug!(
        kind,
        cache_miss,
        host,
        id = ?id,
        waited_ms = waited.as_millis(),
        since_playlist_ms = ?shared.since_playlist_ms(),
        "slow upstream fetch"
    );
}

/// A dropped or empty segment fetch is retried once after this pause, so a
/// transient read does not reach mpv as a 502 and end the file.
const SEGMENT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// A transport failure, a 5xx, or an empty body gets one retry. HTTP rejections
/// keep their own paths: a 401 or 403 refreshes the playlist, and the rest are
/// real upstream answers rather than a dropped read or a bad gateway.
fn retryable_segment(result: &Result<Vec<u8>, Error>) -> bool {
    match result {
        Ok(bytes) => bytes.is_empty(),
        Err(Error::Upstream(_)) => true,
        Err(Error::Status { status, .. }) => *status >= 500,
        Err(_) => false,
    }
}

fn segment_auth_failure(err: &Error) -> bool {
    matches!(err, Error::Status { status, .. } if matches!(status, 401 | 403))
}

/// Re-read the media playlist and find the same segment by path. The query is
/// the signature that changed, so the path is the stable part.
fn refresh_segment_url(shared: &Shared, stale: &Url) -> Result<Url, Error> {
    let normal_url = shared.current_normal_url();
    let fresh = shared.upstream.media_playlist(&normal_url)?;
    fresh
        .segments
        .iter()
        .find(|segment| !segment.is_ad && segment.url.path() == stale.path())
        .map(|segment| segment.url.clone())
        .ok_or_else(|| {
            Error::Upstream("the refreshed playlist did not contain the segment".to_string())
        })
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

struct CachedSegment {
    bytes: Arc<Vec<u8>>,
    used: u64,
}

/// A bounded LRU for served segment bodies. The key is the absolute upstream
/// URL, so two ids that name the same body share one entry. The lock covers
/// bookkeeping only; the fetch happens before insertion.
struct SegmentCache {
    max_entries: usize,
    max_bytes: usize,
    max_body: usize,
    state: Mutex<SegmentCacheState>,
}

#[derive(Default)]
struct SegmentCacheState {
    clock: u64,
    bytes: usize,
    evictions: u64,
    entries: HashMap<String, CachedSegment>,
}

impl SegmentCache {
    fn new(max_entries: usize, max_bytes: usize, max_body: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_bytes,
            max_body,
            state: Mutex::new(SegmentCacheState::default()),
        }
    }

    fn get(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        let mut state = self.state.lock().ok()?;
        state.clock = state.clock.wrapping_add(1);
        let used = state.clock;
        let entry = state.entries.get_mut(key)?;
        entry.used = used;
        Some(Arc::clone(&entry.bytes))
    }

    fn insert(&self, key: String, bytes: Vec<u8>) {
        let bytes = Arc::new(bytes);
        let len = bytes.len();
        if len > self.max_body || len > self.max_bytes {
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
                state.evictions = state.evictions.saturating_add(1);
            }
        }

        state.clock = state.clock.wrapping_add(1);
        let used = state.clock;
        state.bytes += len;
        state.entries.insert(key, CachedSegment { bytes, used });
    }

    fn clear(&self) {
        if let Ok(mut state) = self.state.lock() {
            *state = SegmentCacheState::default();
        }
    }

    fn occupancy(&self) -> (usize, usize) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.entries.len(), state.bytes)
    }

    fn evictions(&self) -> u64 {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.evictions
    }

    fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// Fill the cache numbers for one metrics reading. One lock covers all
    /// three, so a reading never mixes two states.
    fn fill_metrics(&self, metrics: &mut ProxyMetrics) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        metrics.cache_entries = state.entries.len();
        metrics.cache_bytes = state.bytes;
        metrics.evictions = state.evictions;
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.occupancy().0
    }

    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.occupancy().1
    }
}

/// Media playlist requests, counted by clock second. One line a second shows a
/// request that never came back without a line per request. The poll loop sweeps
/// it, so the last second before a silence is written even when no later
/// request arrives to close it.
struct PlaylistStats {
    origin: Instant,
    state: Mutex<PlaylistSecond>,
}

#[derive(Default)]
struct PlaylistSecond {
    second: Option<u64>,
    requests: u32,
    last_us: u128,
    max_us: u128,
    /// The last second that saw a request, so a silence is measured from the
    /// request rather than from the last sweep.
    last_request: Option<u64>,
    /// Set once after the requests stop, so a long silence is one line.
    idle_reported: bool,
}

impl PlaylistStats {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            state: Mutex::new(PlaylistSecond::default()),
        }
    }

    fn note(&self, elapsed: Duration) {
        let second = self.origin.elapsed().as_secs();
        self.note_at(second, elapsed);
    }

    fn note_at(&self, second: u64, elapsed: Duration) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let us = elapsed.as_micros();
        state.last_request = Some(second);
        state.idle_reported = false;

        if state.second == Some(second) {
            state.requests += 1;
            state.last_us = us;
            state.max_us = state.max_us.max(us);
            return;
        }
        close(&mut state, second);
        state.second = Some(second);
        state.requests = 1;
        state.last_us = us;
        state.max_us = us;
    }

    /// Close a second in which no media request arrived. The poll loop calls
    /// this every iteration, so a proxy that stops being asked says so instead
    /// of leaving its last line looking healthy.
    fn sweep(&self) {
        let second = self.origin.elapsed().as_secs();
        self.sweep_at(second);
    }

    fn sweep_at(&self, second: u64) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let Some(at) = state.second else {
            return;
        };
        if second <= at {
            return;
        }

        close(&mut state, second);
        state.second = Some(second);

        let Some(last) = state.last_request else {
            return;
        };
        let quiet = second.saturating_sub(last);
        if quiet >= MEDIA_QUIET.as_secs() && !state.idle_reported {
            tracing::warn!(since_ms = quiet * 1000, "no media playlist request arrived");
            state.idle_reported = true;
        }
    }
}

/// Write the second that just ended and reset the counters. `gap_ms` is how far
/// behind the new request is, so a four second silence and a one second tick
/// look different in the same line.
fn close(state: &mut PlaylistSecond, second: u64) {
    let Some(at) = state.second else {
        return;
    };
    if state.requests == 0 {
        return;
    }
    tracing::info!(
        requests = state.requests,
        last_ms = state.last_us / 1000,
        max_ms = state.max_us / 1000,
        gap_ms = second.saturating_sub(at + 1) * 1000,
        "media playlist requests in a second"
    );
    state.requests = 0;
    state.last_us = 0;
    state.max_us = 0;
}

/// Stamped by the poll loop, read by the watchdog. The loop writes once poll
/// ticks and the watchdog reads four times that, so the lock is not a concern.
struct Heartbeat {
    last: Mutex<Instant>,
}

impl Heartbeat {
    fn new() -> Self {
        Self {
            last: Mutex::new(Instant::now()),
        }
    }

    fn beat(&self) {
        if let Ok(mut last) = self.last.lock() {
            *last = Instant::now();
        }
    }

    fn since(&self) -> Duration {
        self.last
            .lock()
            .map(|last| last.elapsed())
            .unwrap_or_default()
    }
}

fn stalled(since: Duration) -> bool {
    since >= POLL_STALL
}

/// The panic payload, named once for the log. The unwind consumes it, so this
/// is the only place the message survives.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "a panic without a message".to_string()
    }
}

/// A test-only brake on the poll loop, so a test can freeze an iteration and
/// watch the watchdog escalate.
#[cfg(test)]
static FREEZE: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
fn freeze_hook() {
    while FREEZE.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(10));
    }
}

/// The stages of one poll, in the order `BreakState::poll` runs them.
const POLL_STAGES: [&str; 8] = [
    "apply_pending",
    "abandon_overdue",
    "apply_normal_recovery",
    "apply_normal_playlist",
    "apply_clean_playlist",
    "check_progress",
    "poll_normal",
    "poll_break",
];

/// Where the poll loop last was. The loop records a stage as it finishes it,
/// so a loop that stops inside the next one names the stage it finished and
/// how long ago, which points at the one holding it.
struct StageClock {
    index: AtomicU8,
    done: Mutex<Instant>,
}

impl StageClock {
    fn new() -> Self {
        Self {
            index: AtomicU8::new(0),
            done: Mutex::new(Instant::now()),
        }
    }

    fn note(&self, index: u8) {
        self.index.store(index, Ordering::Relaxed);
        if let Ok(mut done) = self.done.lock() {
            *done = Instant::now();
        }
    }

    fn last(&self) -> (&'static str, Duration) {
        let index = usize::from(self.index.load(Ordering::Relaxed));
        let name = POLL_STAGES.get(index).copied().unwrap_or("unknown");
        let since = self
            .done
            .lock()
            .map(|done| done.elapsed())
            .unwrap_or_default();

        (name, since)
    }
}

/// The index of a stage name in `POLL_STAGES`.
fn stage_index(name: &str) -> Option<u8> {
    POLL_STAGES
        .iter()
        .position(|candidate| *candidate == name)
        .and_then(|index| u8::try_from(index).ok())
}

/// One running proxy. Dropping it stops the server: the listener closes at
/// once and the poll thread exits after its current request.
pub struct Proxy {
    url: Url,
    shared: Arc<Shared>,
    listener: Option<JoinHandle<()>>,
    poller: Option<JoinHandle<()>>,
    watchdog: Option<JoinHandle<()>>,
}

impl Proxy {
    pub fn start(config: ProxyConfig) -> Result<Self, Error> {
        let token = token();
        let base = format!("/{token}");
        let master = rewrite_master(&config.master_text, Some(config.index), |index| {
            format!("{base}/v/{index}/live.m3u8")
        })?
        .body;

        // Bind before any thread starts, so a bind failure returns the error
        // with nothing left running behind it.
        let listener = bind_listener(0)?;
        listener.set_nonblocking(true).map_err(Error::Bind)?;
        let addr = listener.local_addr().map_err(Error::Bind)?;
        let url = Url::parse(&format!("http://{addr}{base}/master.m3u8"))?;

        // A fetch pool that cannot progress would stall the proxy with no way
        // to recover, so a start with no worker fails here.
        let fetchers = FetchPool::start(FETCH_WORKERS, FETCH_BACKLOG).map_err(Error::Spawn)?;

        let window = clamp_window(config.window);
        let shared = Arc::new(Shared {
            token,
            index: config.index,
            master,
            channel: config.channel,
            variant: config.variant,
            normal_url: Mutex::new(config.normal_url),
            upstream: config.upstream,
            fetchers,
            poll: config.poll.max(Duration::from_millis(20)),
            break_timeout: config.break_timeout,
            #[cfg(debug_assertions)]
            fault_after: config.fault_after,
            stop: AtomicBool::new(false),
            connections: AtomicUsize::new(0),
            segments: AtomicUsize::new(0),
            metrics: Metrics::default(),
            init_cache: InitCache::new(INIT_CACHE_ENTRIES, INIT_CACHE_BYTES),
            segment_cache: SegmentCache::new(
                segment_cache_entries(window),
                segment_cache_bytes(window),
                SEGMENT_CACHE_MAX_BODY,
            ),
            playlist: PlaylistStats::new(),
            last_playlist: Mutex::new(None),
            last_segment_refresh: Mutex::new(None),
            heartbeat: Heartbeat::new(),
            stage: StageClock::new(),
            fatal: Mutex::new(None),
            poisoned: AtomicBool::new(false),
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
        let watchdog = {
            let shared = Arc::clone(&shared);
            match thread::Builder::new()
                .name("spectate-proxy-watchdog".to_string())
                .spawn(move || watchdog(shared))
            {
                Ok(watchdog) => watchdog,
                Err(err) => {
                    stop_on_failure.stop.store(true, Ordering::Relaxed);
                    let _ = poll.join();
                    let _ = accept.join();
                    return Err(Error::Spawn(err));
                }
            }
        };

        tracing::info!(
            channel = %shared.channel,
            window_seconds = window.as_secs(),
            index = config.index,
            port = addr.port(),
            "local HLS proxy started"
        );

        Ok(Self {
            url,
            shared,
            listener: Some(accept),
            poller: Some(poll),
            watchdog: Some(watchdog),
        })
    }

    /// The playlist mpv loads. It is the only URL mpv ever sees.
    pub fn playlist_url(&self) -> &Url {
        &self.url
    }

    pub fn status(&self) -> ProxyStatus {
        let mut status = lock_inner(&self.shared, "status").status.clone();
        if let Some(reason) = fatal_reason(&self.shared) {
            status.fatal = Some(reason);
        }
        status
    }

    /// Hold or release the DVR window for a paused live playback. The poll
    /// keeps appending, so the playlist grows; only the prune stops, and the
    /// next append after release trims back to the window. Idempotent.
    pub fn hold(&self, hold: bool) {
        lock_inner(&self.shared, "hold").splicer.hold(hold);
    }

    /// The proxy's own counters. Every field is atomic, so this never waits for
    /// a playlist render or an upstream read.
    pub fn metrics(&self) -> ProxyMetrics {
        let mut metrics = self.shared.metrics.snapshot();
        self.shared.segment_cache.fill_metrics(&mut metrics);
        metrics
    }

    /// Clear the longest upstream wait. The app calls this when the Stats panel
    /// opens, so the number covers the time since the last look.
    pub fn reset_longest_wait(&self) {
        self.shared.metrics.reset_longest_wait();
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        // One proxy is one live session. A channel or quality change drops it,
        // so release the segment cache here instead of waiting for the last
        // request thread to let go of `Shared`.
        self.shared.segment_cache.clear();
        self.shared.stop.store(true, Ordering::Relaxed);

        // A media request waiting for its first playlist holds this condvar.
        // Take the lock so the wake cannot land between that request's stop
        // check and its wait, or it waits out the whole deadline first.
        {
            let _inner = lock_inner(&self.shared, "drop");
            self.shared.ready.notify_all();
        }

        // The accept loop wakes on its own within its poll interval, then
        // drops the listener and closes the socket, so mpv's next request
        // fails instead of hanging.
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }

        // The poll thread may be inside a request with a timeout. Let it
        // finish on its own rather than blocking whoever stopped playback.
        drop(self.poller.take());
        // The watchdog checks the stop flag every tick and exits on its own.
        drop(self.watchdog.take());
    }
}

/// Bind the loopback listener. The proxy asks for port 0, so a busy port is
/// not the usual failure, but an occupied loopback, a firewall or a full
/// listener table all arrive here as an error the caller can report.
fn bind_listener(port: u16) -> Result<TcpListener, Error> {
    TcpListener::bind(("127.0.0.1", port)).map_err(Error::Bind)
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
                if shared.connections.fetch_add(1, Ordering::Relaxed)
                    >= MAX_CONNECTIONS + PLAYLIST_CONNECTIONS
                {
                    shared.connections.fetch_sub(1, Ordering::Relaxed);
                    refuse(stream);
                    continue;
                }
                let served = shared.clone();
                let spawned = thread::Builder::new()
                    .name("spectate-proxy-http".to_string())
                    .spawn(move || {
                        let _slot = Connection(&served.connections);
                        serve(stream, &served);
                    });
                if spawned.is_err() {
                    // The failed spawn never ran the slot guard.
                    shared.connections.fetch_sub(1, Ordering::Relaxed);
                    tracing::warn!("could not serve a proxy request");
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            // Windows reports a client that reset between SYN and accept as
            // an aborted connection, and an interrupted accept is also
            // normal. Neither means the listener is dead.
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            // No accept error ends the listener. This arm used to break out of
            // the loop, and a dead listener looks exactly like a live stream
            // dying: the poll loop and the watchdog keep reporting normally
            // while nothing is served again. One bad accept must not stop
            // playback for good.
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    kind = ?err.kind(),
                    "proxy accept failed"
                );
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// One in-flight connection slot, released when the request ends. A panic in
/// the request path still drops this, so the count cannot leak.
struct Connection<'a>(&'a AtomicUsize);

impl Drop for Connection<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// One segment or init fetch slot, released when the request ends. Only those
/// two kinds take it, so a slow upstream read cannot use up the room a media
/// playlist reload needs.
struct SegmentSlot<'a>(&'a AtomicUsize);

impl<'a> SegmentSlot<'a> {
    fn take(count: &'a AtomicUsize) -> Option<Self> {
        if count.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
            count.fetch_sub(1, Ordering::Relaxed);
            return None;
        }

        Some(Self(count))
    }
}

impl Drop for SegmentSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Answer a connection over the cap and close it. mpv treats the 503 as a
/// failed request, exactly like a proxy that has stopped.
fn refuse(mut stream: TcpStream) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    // Read the request before closing: a close with data still queued resets
    // the connection, and the client would lose the 503 with it.
    drain(
        &mut stream,
        MAX_HEAD,
        Instant::now() + Duration::from_millis(200),
    );

    if let Err(err) = Response::text(503, "too many proxy connections").write_to(&mut stream, false)
    {
        tracing::debug!(error = %err, "the refusal did not reach the client");
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

/// Read and discard what the client is still sending, up to `limit` bytes or
/// `deadline`, and stop at the end of the head. A close with unread data
/// queued resets the connection, and the client loses the response with it.
fn drain(stream: &mut TcpStream, limit: usize, deadline: Instant) {
    let mut sink = Vec::new();
    let mut chunk = [0u8; 512];
    while sink.len() < limit
        && Instant::now() < deadline
        && !sink.windows(4).any(|window| window == b"\r\n\r\n")
    {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => sink.extend_from_slice(&chunk[..read]),
        }
    }
}

fn serve(mut stream: TcpStream, shared: &Shared) {
    // An accepted socket can inherit the listener's non-blocking mode, and a
    // read that returns at once would let a partial request end early instead
    // of waiting under the deadline.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));

    let deadline = Instant::now() + REQUEST_DEADLINE;
    let request = match Request::read(&mut stream, deadline) {
        Ok(RequestRead::Request(request)) => request,
        Ok(RequestRead::Empty) => {
            tracing::debug!("proxy request ended before a full request line");
            return;
        }
        Ok(RequestRead::TimedOut) => {
            tracing::debug!("proxy request missed its deadline");
            let _ = Response::text(408, "request timed out").write_to(&mut stream, false);
            return;
        }
        Ok(RequestRead::Malformed) => {
            tracing::debug!("proxy request head was malformed");
            // The client may still be sending; read that off before the reply
            // or the close resets the connection and the 400 is lost.
            drain(
                &mut stream,
                MAX_HEAD * 8,
                Instant::now() + Duration::from_millis(200),
            );
            let _ = Response::text(400, "malformed request").write_to(&mut stream, false);
            return;
        }
        Err(err) => {
            tracing::warn!(error = %err, "proxy request could not be read");
            return;
        }
    };
    let head_only = request.method == "HEAD";
    let (kind, id) = describe(&request.path);
    let _segment = if matches!(kind, "seg" | "init") {
        match SegmentSlot::take(&shared.segments) {
            Some(slot) => Some(slot),
            None => {
                tracing::info!(kind, id = id.unwrap_or("-"), "proxy segment slots full");
                let _ = Response::text(503, "all segment connections are busy")
                    .write_to(&mut stream, head_only);
                return;
            }
        }
    } else {
        None
    };
    let started = Instant::now();
    let response = route(shared, &request);
    if response.status == 200 && kind == "media" {
        shared.note_playlist_served();
    }
    if response.status == 200 && matches!(kind, "media" | "master") {
        shared.metrics.note_playlist();
    }
    if kind == "media" {
        shared.playlist.note(started.elapsed());
    }
    if response.status != 200 {
        tracing::info!(
            status = response.status,
            kind,
            id = id.unwrap_or("-"),
            "proxy response not ok"
        );
    }

    if let Err(err) = response.write_to(&mut stream, head_only) {
        // A player that reloads or abandons a request drops the connection on
        // purpose, so a failed write ends this request and nothing else. The
        // connection slot is released by its guard on the way out.
        tracing::debug!(error = %err, "proxy response did not reach the client");
    }
}

struct Request {
    method: String,
    path: String,
}

/// What one request read produced.
enum RequestRead {
    Request(Request),
    /// The peer closed before a request line.
    Empty,
    /// The head did not arrive inside the deadline.
    TimedOut,
    /// The head arrived, but its request line or a header line is not valid,
    /// or it grew past `MAX_HEAD`.
    Malformed,
}

impl Request {
    /// Read one request head before `deadline`. Each read waits for the smaller
    /// of the per-read timeout and the time left, so a client trickling bytes
    /// cannot extend the total.
    fn read(stream: &mut TcpStream, deadline: Instant) -> std::io::Result<RequestRead> {
        let mut buffer = Vec::with_capacity(1024);
        let mut chunk = [0u8; 1024];

        while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            if buffer.len() > MAX_HEAD {
                return Ok(RequestRead::Malformed);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(RequestRead::TimedOut);
            }
            // A zero timeout means no timeout, so never round down to one.
            stream.set_read_timeout(Some(left.min(READ_TIMEOUT).max(Duration::from_millis(1))))?;
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(RequestRead::Empty),
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    return Ok(RequestRead::TimedOut);
                }
                Err(err) => return Err(err),
            }
        }

        // A head whose terminator arrived in the same read as its overflow
        // still has to be refused for its size.
        if buffer.len() > MAX_HEAD {
            return Ok(RequestRead::Malformed);
        }

        let text = String::from_utf8_lossy(&buffer);
        let mut lines = text.split("\r\n");
        let line = lines.next().unwrap_or_default();
        let mut parts = line.split(' ');
        let method = parts.next().unwrap_or_default();
        let path = parts.next().unwrap_or_default();

        // A request line needs a method and an absolute path, and every header
        // line needs its colon. Anything else cannot be routed, so it ends in
        // a 400 instead of a guessed path.
        if method.is_empty()
            || method.len() > 16
            || !path.starts_with('/')
            || lines.any(|header| !header.is_empty() && !header.contains(':'))
        {
            return Ok(RequestRead::Malformed);
        }

        Ok(RequestRead::Request(Self {
            method: method.to_string(),
            path: path.to_string(),
        }))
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
            400 => "Bad Request",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            408 => "Request Timeout",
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

/// The request's class and its local id, for a log line. The path carries the
/// proxy token, so nothing else from it is logged.
fn describe(path: &str) -> (&'static str, Option<&str>) {
    let path = path.split('?').next().unwrap_or_default();
    let rest = path
        .strip_prefix('/')
        .and_then(|path| path.split_once('/'))
        .map_or("", |(_, rest)| rest);
    let (head, tail) = rest.split_once('/').unwrap_or((rest, ""));

    match head {
        "master.m3u8" => ("master", None),
        "v" => ("media", None),
        "seg" => ("seg", Some(tail)),
        "init" => ("init", Some(tail)),
        _ => ("unknown", None),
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

/// The synthetic playlist lock, timed. A segment request waits on the same
/// lock as a playlist render, so a long hold is worth a line. A poisoned lock
/// still holds its data, so recovering it keeps one panicking stage from
/// turning every later request into a permanent 503.
fn lock_inner<'a>(shared: &'a Shared, path: &'static str) -> MutexGuard<'a, Inner> {
    let started = Instant::now();
    let guard = match shared.inner.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            if !shared.poisoned.swap(true, Ordering::Relaxed) {
                tracing::warn!(path, "the inner playlist lock was poisoned; recovering");
            }
            poisoned.into_inner()
        }
    };
    let waited = started.elapsed();
    if waited >= LOCK_WAIT {
        tracing::info!(
            path,
            waited_ms = waited.as_millis(),
            "waited for the inner playlist lock"
        );
    }

    guard
}

fn media(shared: &Shared) -> Response {
    let arrived = Instant::now();
    // mpv reloads this every couple of seconds. An arrival line with no render
    // after it names a request that hung in the lock or the first-segment
    // wait; no arrival line at all names mpv that stopped asking.
    tracing::info!("media playlist request arrived");
    let mut inner = lock_inner(shared, "media");

    // mpv asks for the media playlist as soon as it reads the master. The
    // first upstream poll runs at the same time, so hold this request until
    // there is something to play. A break with no clean session ends in a
    // fatal status, which also stops the wait.
    if inner.splicer.is_empty() {
        let waiting = Instant::now();
        // mpv gives up at ten seconds. Answer one second before that so the
        // first load fails inside the proxy, not after a second resolve. A
        // deliberately short timeout (tests) still gets a moment to reach its
        // fatal state.
        let deadline = Instant::now()
            + shared
                .break_timeout
                .saturating_sub(Duration::from_secs(1))
                .max(Duration::from_secs(1));
        while inner.splicer.is_empty()
            && inner.status.fatal.is_none()
            && !shared.stop.load(Ordering::Relaxed)
        {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match shared.ready.wait_timeout(inner, left) {
                Ok((guard, _)) => inner = guard,
                Err(err) => inner = err.into_inner().0,
            }
        }
        tracing::info!(
            waited_ms = waiting.elapsed().as_millis(),
            status = if inner.splicer.is_empty() { 503 } else { 200 },
            fatal = inner.status.fatal.is_some(),
            "media playlist waited for the first segments"
        );
    }
    if inner.splicer.is_empty() {
        // Never hand mpv an empty live playlist; the app restarts the direct
        // stream when the proxy reports the fatal break.
        return Response::text(503, "no stream yet");
    }

    let rendered = inner.splicer.render();
    // Init sections are only useful while a segment in the current window
    // references them. Keep every id this window renders and drop the rest;
    // the map otherwise grows for the life of a long fMP4 session.
    let keep: Vec<u64> = rendered.inits.iter().map(|(id, _, _)| *id).collect();
    for (id, url) in rendered.segments {
        inner.segments.insert(id, url);
    }
    for (id, url, byterange) in rendered.inits {
        inner.inits.insert(id, (url, byterange));
    }
    inner.inits.retain(|id, _| keep.contains(id));
    if let Some(oldest) = inner.splicer.oldest_id() {
        inner
            .segments
            .retain(|id, _| id.saturating_add(SEGMENT_GRACE) >= oldest);
    }
    let segments = inner.splicer.len();
    inner.status.segments = segments;
    inner.status.window = inner.splicer.window_info();
    let window = inner.status.window;
    tracing::info!(
        start_sequence = ?window.start_sequence,
        end_sequence = ?window.end_sequence,
        segments,
        served_ms = arrived.elapsed().as_millis(),
        "media playlist rendered"
    );

    Response::playlist(rendered.body)
}

fn segment(shared: &Shared, id: &str) -> Response {
    let Ok(id) = id.parse::<u64>() else {
        return Response::not_found();
    };

    let url = lock_inner(shared, "segment").segments.get(&id).cloned();
    let Some(url) = url else {
        return Response::not_found();
    };

    // Only content segment ids reach this map. The splicer never appends an ad
    // segment, so an ad body cannot enter the cache.
    let key = url.as_str().to_string();
    if let Some(bytes) = shared.segment_cache.get(&key) {
        shared.metrics.note_cache_hit();
        shared.metrics.note_segment();
        return Response::media((*bytes).clone());
    }
    shared.metrics.note_cache_miss();

    let started = Instant::now();
    let mut fetch_url = url;
    let mut result = shared.upstream.bytes(&fetch_url);
    if retryable_segment(&result) {
        std::thread::sleep(SEGMENT_RETRY_DELAY);
        result = shared.upstream.bytes(&fetch_url);
        tracing::warn!(
            retry_ok = result.as_ref().is_ok_and(|bytes| !bytes.is_empty()),
            "segment fetch failed; retried once"
        );
    }
    if result.as_ref().err().is_some_and(segment_auth_failure) && shared.begin_segment_refresh() {
        let rejected = match &result {
            Err(Error::Status { status, .. }) => *status,
            _ => 0,
        };
        match refresh_segment_url(shared, &fetch_url) {
            Ok(fresh) => {
                fetch_url = fresh;
                result = shared.upstream.bytes(&fetch_url);
                tracing::warn!(
                    status = rejected,
                    host = fetch_url.host_str().unwrap_or("-"),
                    retry_ok = result.is_ok(),
                    "segment URL rejected; refreshed the media playlist and retried once"
                );
            }
            Err(err) => {
                tracing::warn!(
                    status = rejected,
                    error = %err,
                    "segment URL rejected; media playlist refresh failed"
                );
            }
        }
    }
    let waited = started.elapsed();
    note_slow_fetch(
        shared,
        "segment",
        true,
        fetch_url.host_str().unwrap_or("-"),
        Some(id),
        waited,
    );
    shared.metrics.note_wait(waited);
    match result {
        // A zero byte body is not a segment. Serving it as a 200 would make
        // mpv fail on a file it thought it had, so it is an upstream failure.
        Ok(bytes) if bytes.is_empty() => {
            shared.metrics.note_fetch_failure();
            tracing::warn!(
                waited_ms = waited.as_millis(),
                "an upstream segment body was empty"
            );
            Response::text(502, "the upstream segment was empty")
        }
        Ok(bytes) => {
            shared.segment_cache.insert(key, bytes.clone());
            shared.metrics.note_segment();
            Response::media(bytes)
        }
        Err(err) => {
            shared.metrics.note_fetch_failure();
            tracing::warn!(
                error = %err,
                waited_ms = waited.as_millis(),
                "proxy segment fetch failed"
            );
            Response::text(502, "upstream fetch failed")
        }
    }
}

fn init(shared: &Shared, id: &str) -> Response {
    let Ok(id) = id.parse::<u64>() else {
        return Response::not_found();
    };

    let entry = lock_inner(shared, "init").inits.get(&id).cloned();
    let Some((url, range)) = entry else {
        return Response::not_found();
    };

    let key: InitKey = (
        url.as_str().to_string(),
        range.map(|range| (range.offset, range.length)),
    );
    if let Some(bytes) = shared.init_cache.get(&key) {
        shared.metrics.note_cache_hit();
        return Response::media((*bytes).clone());
    }
    shared.metrics.note_cache_miss();

    // `#EXT-X-MAP` can name a slice of one upstream file. Fetch the whole
    // section and slice it here, so an upstream that ignores a `Range` request
    // cannot hand mpv the wrong bytes.
    let started = Instant::now();
    let mut result = shared.upstream.bytes(&url);
    if retryable_segment(&result) {
        std::thread::sleep(SEGMENT_RETRY_DELAY);
        result = shared.upstream.bytes(&url);
        tracing::warn!(
            retry_ok = result.as_ref().is_ok_and(|bytes| !bytes.is_empty()),
            "init fetch failed; retried once"
        );
    }
    let waited = started.elapsed();
    note_slow_fetch(
        shared,
        "init",
        true,
        url.host_str().unwrap_or("-"),
        Some(id),
        waited,
    );
    shared.metrics.note_wait(waited);
    let bytes = match result {
        Ok(bytes) if bytes.is_empty() => {
            shared.metrics.note_fetch_failure();
            tracing::warn!(
                waited_ms = waited.as_millis(),
                "an upstream init body was empty"
            );
            return Response::text(502, "the upstream init section was empty");
        }
        Ok(bytes) => bytes,
        Err(err) => {
            shared.metrics.note_fetch_failure();
            tracing::warn!(
                error = %err,
                waited_ms = waited.as_millis(),
                "proxy init fetch failed"
            );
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResolveKind {
    Break,
    Upgrade,
}

struct PendingResolve {
    rx: Receiver<Result<(CleanSession, bool), Error>>,
    kind: ResolveKind,
    cancel: Arc<AtomicBool>,
    generation: u64,
    started: Instant,
}

/// One playlist fetch in flight. The poll loop never blocks on the network;
/// it starts at most one normal and one clean fetch and applies their results
/// on a later tick.
struct PendingPlaylist {
    rx: Receiver<Result<MediaPlaylist, Error>>,
    /// Invalidates a charted clean URL after a break ends or the session
    /// changes.
    generation: u64,
    /// When the fetch was queued. A pending fetch disables the progress check,
    /// so its own age is watched instead.
    started: Instant,
}

struct NormalRecovery {
    rx: Receiver<Result<(Url, MediaPlaylist), Error>>,
    cancel: Arc<AtomicBool>,
    /// The playlist error that started the recovery. This is the fatal reason
    /// if every attempt fails, so the app sees the same error as before.
    original: String,
}

struct BreakState {
    in_break: bool,
    clean: Option<CleanSession>,
    break_started: Option<Instant>,
    /// When the current run without any clean session began.
    no_clean_since: Option<Instant>,
    /// Backoff for the clean session list and for new break sessions.
    retry_at: Option<Instant>,
    /// Backoff for the normal list only, so a 429 there cannot stop the clean
    /// session that is already playing.
    normal_retry_at: Option<Instant>,
    upgrade_at: Option<Instant>,
    clean_playing: bool,
    /// The last clean playlist poll returned an empty playlist.
    clean_was_empty: bool,
    failures: u32,
    pending: Option<PendingResolve>,
    normal_fetch: Option<PendingPlaylist>,
    clean_fetch: Option<PendingPlaylist>,
    normal_recovery: Option<NormalRecovery>,
    recovery_delays: [Duration; 2],
    playlist_generation: u64,
    resolve_generation: u64,
    retry_attempt: u32,
    /// The last time a content segment landed in the synthetic playlist.
    last_progress: Option<Instant>,
    /// Three target durations, clamped so a short playlist cannot trip the
    /// watchdog instantly and a long one cannot hide a stall for a minute.
    progress_after: Duration,
}

impl Default for BreakState {
    fn default() -> Self {
        Self {
            in_break: false,
            clean: None,
            break_started: None,
            no_clean_since: None,
            retry_at: None,
            normal_retry_at: None,
            upgrade_at: None,
            clean_playing: false,
            clean_was_empty: false,
            failures: 0,
            pending: None,
            normal_fetch: None,
            clean_fetch: None,
            normal_recovery: None,
            recovery_delays: NORMAL_RECOVERY_DELAYS,
            playlist_generation: 0,
            resolve_generation: 0,
            retry_attempt: 0,
            last_progress: None,
            progress_after: Duration::from_secs(6),
        }
    }
}

fn retry_delay(attempt: u32) -> Duration {
    match attempt {
        0 => Duration::from_secs(5),
        1 => Duration::from_secs(10),
        _ => Duration::from_secs(30),
    }
}

type Job = Box<dyn FnOnce() + Send + 'static>;

/// A fixed pool for playlist fetches. A thread per poll would create a new OS
/// thread every second for the life of the proxy. The workers exit when the
/// proxy drops its last `Shared`, which drops the sender.
struct FetchPool {
    jobs: SyncSender<Job>,
}

impl FetchPool {
    /// A pool with no worker can never finish a job, so a start that spawns
    /// nothing is an error instead of a pool that looks alive.
    fn start(workers: usize, backlog: usize) -> Result<Self, std::io::Error> {
        let (jobs, rx) = mpsc::sync_channel::<Job>(backlog.max(1));
        let rx = Arc::new(Mutex::new(rx));
        let mut started = 0;
        let mut last = None;

        for index in 0..workers.max(1) {
            let rx = Arc::clone(&rx);
            let spawned = thread::Builder::new()
                .name(format!("spectate-proxy-fetch{index}"))
                .spawn(move || {
                    loop {
                        // The lock covers taking a job only; the fetch runs
                        // without it, so both workers can be in the network.
                        let job = {
                            let Ok(rx) = rx.lock() else { return };
                            rx.recv()
                        };
                        let Ok(job) = job else { return };
                        job();
                    }
                });
            match spawned {
                Ok(_) => started += 1,
                Err(err) => {
                    tracing::warn!(error = %err, "could not start a playlist fetch worker");
                    last = Some(err);
                }
            }
        }

        if started == 0 {
            return Err(
                last.unwrap_or_else(|| std::io::Error::other("no playlist fetch worker started"))
            );
        }

        Ok(Self { jobs })
    }

    /// A full queue is a local backoff, not a lost poll: the caller retries on
    /// its next tick through `retry_at`.
    fn submit(&self, job: impl FnOnce() + Send + 'static) -> bool {
        self.jobs.try_send(Box::new(job)).is_ok()
    }
}

/// A resolve older than its budget is abandoned, so a stuck client cannot
/// pause the break deadline or the retry ladder.
fn resolve_overdue(started: Instant, now: Instant, budget: Duration) -> bool {
    now.saturating_duration_since(started) >= budget
}

/// Queue one playlist fetch on the shared pool. The poll loop only ever polls
/// the receiver, so a slow upstream cannot block the media endpoint.
fn spawn_playlist(
    shared: &Shared,
    url: Url,
    generation: u64,
    now: Instant,
) -> Option<PendingPlaylist> {
    let (tx, rx) = mpsc::channel();
    let upstream = Arc::clone(&shared.upstream);
    let submitted = shared.fetchers.submit(move || {
        let started = Instant::now();
        let result = upstream.media_playlist(&url);
        let waited = started.elapsed();
        if waited >= SLOW_FETCH {
            tracing::debug!(
                kind = "playlist",
                cache_miss = false,
                host = url.host_str().unwrap_or("-"),
                waited_ms = waited.as_millis(),
                "slow upstream fetch"
            );
        }
        let _ = tx.send(result);
    });

    if submitted {
        Some(PendingPlaylist {
            rx,
            generation,
            started: now,
        })
    } else {
        None
    }
}

fn progress_window(target_duration: f32) -> Duration {
    let seconds = if target_duration.is_finite() && target_duration > 0.0 {
        (target_duration * 3.0).clamp(6.0, 15.0)
    } else {
        6.0
    };

    Duration::from_secs_f32(seconds)
}

fn poll_loop(shared: Arc<Shared>) {
    let mut state = BreakState::default();
    let mut summary_at = Instant::now() + SUMMARY_INTERVAL;
    #[cfg(debug_assertions)]
    let entered = Instant::now();

    while !shared.stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        #[cfg(test)]
        freeze_hook();

        // A panic in one poll must not leave a loop that still looks alive.
        // The payload names the failure in the log, and the fatal reason is
        // what the app falls back on.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            state.poll(&shared);
        }));
        shared.heartbeat.beat();
        shared.playlist.sweep();

        if let Err(payload) = outcome {
            let message = panic_message(payload.as_ref());
            tracing::error!(panic = %message, "the playlist poll loop panicked");
            stop_with_fatal(&shared, "the playlist poll loop panicked");
            break;
        }

        let took = started.elapsed();
        if slow(took) {
            tracing::warn!(ms = took.as_millis(), "a playlist poll iteration was slow");
        }

        #[cfg(debug_assertions)]
        if let Some(after) = shared.fault_after
            && entered.elapsed() >= after
        {
            tracing::warn!("debug fault injection stopped the local HLS proxy");
            stop_with_fatal(&shared, "debug fault injection");
            break;
        }

        let now = Instant::now();
        if now >= summary_at {
            shared.log_summary();
            summary_at = now + SUMMARY_INTERVAL;
        }

        sleep(shared.poll.saturating_sub(started.elapsed()), &shared);
    }

    // A break can still be resolving when the app stops playback. Cancel it
    // so its retries stop and a late result cannot touch a dead proxy.
    state.cancel_pending();
}

/// The poll loop stamps its heartbeat every iteration. A frozen loop cannot
/// report itself, so this thread watches from outside and says how long it has
/// been since the last completed iteration, then when the loop came back.
fn watchdog(shared: Arc<Shared>) {
    let mut reported = false;

    while !shared.stop.load(Ordering::Relaxed) {
        thread::sleep(WATCHDOG_TICK);
        let since = shared.heartbeat.since();
        if !stalled(since) {
            if reported {
                tracing::info!(
                    after_ms = since.as_millis(),
                    "the playlist poll loop is running again"
                );
                reported = false;
            }
            continue;
        }

        let (stage, stage_ms) = shared.stage.last();
        if since < POLL_DEAD {
            if !reported {
                tracing::warn!(
                    since_ms = since.as_millis(),
                    stage,
                    stage_ms = stage_ms.as_millis(),
                    "the playlist poll loop has not completed an iteration"
                );
                reported = true;
            }
            continue;
        }

        // The loop is not slow, it is gone. Record the reason and stop, so the
        // app's fallback runs now instead of after mpv's own timeout.
        tracing::error!(
            since_ms = since.as_millis(),
            stage,
            stage_ms = stage_ms.as_millis(),
            "the playlist poll loop is dead"
        );
        stop_with_fatal(&shared, "the playlist poll loop stopped");
        break;
    }
}

/// A stage that takes too long names itself, so a slow poll says which part
/// held it instead of only that it was slow. Every finished stage is recorded
/// for the watchdog, which cannot ask a stuck loop where it is.
fn stage(shared: &Shared, name: &'static str, mark: &mut Instant) {
    let now = Instant::now();
    let took = now.saturating_duration_since(*mark);
    if slow(took) {
        tracing::warn!(
            stage = name,
            ms = took.as_millis(),
            "a playlist poll stage was slow"
        );
    }
    if let Some(index) = stage_index(name) {
        shared.stage.note(index);
    }
    *mark = now;
}

fn slow(took: Duration) -> bool {
    took >= SLOW_POLL
}

impl BreakState {
    fn poll(&mut self, shared: &Shared) {
        let now = Instant::now();
        let mut mark = now;

        self.apply_pending(shared, now);
        stage(shared, "apply_pending", &mut mark);
        self.abandon_overdue(now);
        stage(shared, "abandon_overdue", &mut mark);
        self.apply_normal_recovery(shared, now);
        stage(shared, "apply_normal_recovery", &mut mark);
        self.apply_normal_playlist(shared, now);
        stage(shared, "apply_normal_playlist", &mut mark);
        self.apply_clean_playlist(shared, now);
        stage(shared, "apply_clean_playlist", &mut mark);
        self.check_progress(shared, now);
        stage(shared, "check_progress", &mut mark);
        self.poll_normal(shared, now);
        stage(shared, "poll_normal", &mut mark);

        if self.in_break {
            self.poll_break(shared, now);
            stage(shared, "poll_break", &mut mark);
        }
    }

    /// A resolve on its own thread can outlive its deadline. Drop it at the
    /// budget so the break deadline and the ladder keep moving; the thread
    /// sees its cancel flag and exits on its own.
    fn abandon_overdue(&mut self, now: Instant) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        if !resolve_overdue(pending.started, now, RESOLVE_BUDGET) {
            return;
        }

        tracing::warn!("a clean-session resolve overran its budget; retrying");
        if let Some(pending) = self.pending.take() {
            pending.cancel.store(true, Ordering::Release);
        }
        // A result that was already sent must not land after the abandon.
        self.resolve_generation = self.resolve_generation.wrapping_add(1);
        self.retry_at = Some(now + retry_delay(self.retry_attempt));
        self.retry_attempt = self.retry_attempt.saturating_add(1);
    }

    fn poll_normal(&mut self, shared: &Shared, now: Instant) {
        if self.normal_fetch.is_some() || self.normal_recovery.is_some() {
            return;
        }
        if self.normal_retry_at.is_some_and(|at| now < at) {
            return;
        }
        self.normal_retry_at = None;

        match spawn_playlist(shared, shared.current_normal_url(), 0, now) {
            Some(fetch) => self.normal_fetch = Some(fetch),
            None => {
                self.normal_retry_at = Some(now + retry_delay(self.retry_attempt));
                self.retry_attempt = self.retry_attempt.saturating_add(1);
            }
        }
    }

    fn apply_normal_recovery(&mut self, shared: &Shared, now: Instant) {
        let Some(recovery) = self.normal_recovery.as_ref() else {
            return;
        };
        let result = match recovery.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::Upstream(
                "the normal session recovery stopped".to_string(),
            )),
        };
        let Some(recovery) = self.normal_recovery.take() else {
            return;
        };

        match result {
            Ok((url, media)) => {
                shared.set_normal_url(url);
                // A recovered channel can restart its media sequence from zero.
                // The old cursor would skip the new window, so join it as a new
                // normal session.
                restart_splice(shared, Source::Normal);
                self.apply_normal_media(shared, media, now);
            }
            Err(_) => {
                tracing::warn!(
                    channel = %shared.channel,
                    attempts = NORMAL_RECOVERY_ATTEMPTS,
                    "normal session recovery gave up"
                );
                stop_with_fatal(shared, &recovery.original);
            }
        }
    }

    fn apply_normal_playlist(&mut self, shared: &Shared, now: Instant) {
        let Some(fetch) = self.normal_fetch.as_ref() else {
            return;
        };
        let result = match fetch.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::Upstream(
                "the normal playlist fetch stopped".to_string(),
            )),
        };
        let Some(_fetch) = self.normal_fetch.take() else {
            return;
        };

        match result {
            Ok(media) => self.apply_normal_media(shared, media, now),
            Err(err) => self.on_error(shared, err, now),
        }
    }

    fn apply_normal_media(&mut self, shared: &Shared, media: MediaPlaylist, now: Instant) {
        // An empty playlist is not an ad break. Counting it as a failed poll
        // lets one empty answer recover on the next good poll and a run of
        // them end with an honest reason instead of "no clean stream".
        if media.segments.is_empty() {
            tracing::warn!("the normal playlist had no segments");
            self.on_error(
                shared,
                Error::Upstream("the normal playlist was empty".to_string()),
                now,
            );
            return;
        }

        self.failures = 0;
        self.normal_retry_at = None;

        if media.has_clean_tail() {
            let outcome = append(shared, Source::Normal, &media);
            if outcome.added > 0 {
                // An ad-free playlist can still be behind the backup's last frame.
                if self.in_break {
                    self.end_break(shared);
                }
                self.note_progress(now, &media);
            }
        } else {
            // Keep the normal cursor moving through the ad segments while a
            // clean session plays, so the exit rejoins after them instead of
            // replaying the break. The count is what this proxy refused to
            // hand the player.
            let window_segments = media.segments.len();
            let ads = observe(shared, Source::Normal, &media);
            if ads > 0 {
                shared.metrics.note_ads_skipped(ads);
                set_status(shared, |status| {
                    status.ads_skipped = status.ads_skipped.saturating_add(ads);
                });
                let total = lock_inner(shared, "ads_skipped").status.ads_skipped;
                tracing::info!(ads, total, "ad segments dropped from the normal window");
            }
            if !self.in_break {
                self.begin_break(shared, now, window_segments);
            }
        }
    }

    fn apply_clean_playlist(&mut self, shared: &Shared, now: Instant) {
        let Some(fetch) = self.clean_fetch.as_ref() else {
            return;
        };
        let result = match fetch.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::Upstream(
                "the clean playlist fetch stopped".to_string(),
            )),
        };
        let Some(fetch) = self.clean_fetch.take() else {
            return;
        };
        if fetch.generation != self.playlist_generation || !self.in_break || self.clean.is_none() {
            return;
        }

        match result {
            Ok(media) if media.has_clean_tail() => {
                self.retry_at = None;
                self.retry_attempt = 0;
                let outcome = append(shared, Source::Clean, &media);
                if outcome.added > 0 {
                    self.no_clean_since = None;
                    self.note_progress(now, &media);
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
            Ok(media) if media.segments.is_empty() => {
                tracing::warn!("the clean playlist was empty; opening another");
                self.clean_was_empty = true;
                self.drop_clean_session(shared, now);
            }
            Ok(_) => {
                self.clean_was_empty = false;
                tracing::info!("the clean session caught the break; opening another");
                self.drop_clean_session(shared, now);
            }
            Err(err) if is_rate_limited(&err) => {
                self.clean_was_empty = false;
                tracing::warn!(error = %err, "clean playlist is rate limited");
                self.retry_at = Some(now + retry_delay(self.retry_attempt));
                self.retry_attempt = self.retry_attempt.saturating_add(1);
            }
            Err(err) => {
                self.clean_was_empty = false;
                tracing::warn!(error = %err, "clean playlist poll failed");
                self.drop_clean_session(shared, now);
            }
        }
    }

    /// Drop a clean session that cannot serve clean content. The preview flag
    /// belongs to that session, so the status must not read preview while the
    /// buffered segments of the dropped one play out.
    fn drop_clean_session(&mut self, shared: &Shared, now: Instant) {
        self.cancel_pending();
        self.clean = None;
        self.no_clean_since.get_or_insert(now);
        self.retry_at = Some(now + retry_delay(self.retry_attempt));
        self.retry_attempt = self.retry_attempt.saturating_add(1);
        set_status(shared, |status| status.preview = false);
    }

    fn note_progress(&mut self, now: Instant, media: &MediaPlaylist) {
        self.last_progress = Some(now);
        self.progress_after = progress_window(media.target_duration);
    }

    /// A playlist that keeps returning the same window is not healthy. Once
    /// mpv has played out the synthetic window it waits forever, so the proxy
    /// gives up and the app restarts the direct stream instead.
    fn check_progress(&mut self, shared: &Shared, now: Instant) {
        // A fetch that never returns keeps `normal_fetch` or `clean_fetch` set,
        // which skips every check below. The fetch client has its own timeout,
        // so a request this old is stuck, not slow.
        let fetch_stalled = self
            .normal_fetch
            .as_ref()
            .or(self.clean_fetch.as_ref())
            .is_some_and(|fetch| now.saturating_duration_since(fetch.started) >= FETCH_STALL);
        if fetch_stalled {
            tracing::warn!(
                limit_ms = FETCH_STALL.as_millis(),
                "a playlist fetch has not returned"
            );
            stop_with_fatal(shared, "a playlist fetch stopped making progress");
            return;
        }

        if self.normal_fetch.is_some()
            || self.clean_fetch.is_some()
            || self.normal_recovery.is_some()
            || self.normal_retry_at.is_some()
            || self.retry_at.is_some()
        {
            return;
        }
        if self.in_break && self.clean.is_none() {
            return;
        }
        let Some(last) = self.last_progress else {
            return;
        };
        if now.duration_since(last) < self.progress_after {
            return;
        }
        if !shared.has_segments() {
            return;
        }

        tracing::warn!("the upstream playlist stopped advancing");
        stop_with_fatal(shared, "the upstream playlist stopped advancing");
    }

    fn apply_pending(&mut self, shared: &Shared, now: Instant) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        let result = match pending.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::Upstream(
                "the clean-session resolve stopped".to_string(),
            )),
        };
        let Some(pending) = self.pending.take() else {
            return;
        };
        if pending.generation != self.resolve_generation {
            return;
        }

        match (pending.kind, result) {
            (ResolveKind::Break, Ok((clean, preview))) => {
                tracing::info!(
                    variant = %clean.variant.id,
                    preview,
                    "clean session found"
                );
                self.clean = Some(clean);
                // A fetch for the previous session must not consume this one's
                // restart marker.
                self.clean_fetch = None;
                self.playlist_generation = self.playlist_generation.wrapping_add(1);
                self.retry_at = None;
                self.upgrade_at = preview.then_some(now + UPGRADE_RETRY);
                self.no_clean_since = None;
                self.retry_attempt = 0;
                self.last_progress = Some(now);
                restart_splice(shared, Source::Clean);
                set_status(shared, |status| status.preview = preview);
            }
            (ResolveKind::Break, Err(err)) => {
                if stream_ended_during_break(&err) {
                    tracing::warn!("the stream ended during the ad break");
                    stop_with_fatal(shared, "the stream ended during the ad break");
                    return;
                }
                self.clean_was_empty = clean_playlist_was_empty(&err);
                tracing::warn!(error = %err, "no clean session for the break");
                self.retry_at = Some(now + retry_delay(self.retry_attempt));
                self.retry_attempt = self.retry_attempt.saturating_add(1);
            }
            (ResolveKind::Upgrade, Ok((clean, _))) => {
                tracing::info!("upgraded the preview to a full-quality session");
                self.clean = Some(clean);
                self.clean_fetch = None;
                self.playlist_generation = self.playlist_generation.wrapping_add(1);
                self.no_clean_since = None;
                self.upgrade_at = None;
                self.retry_attempt = 0;
                self.last_progress = Some(now);
                restart_splice(shared, Source::Clean);
                set_status(shared, |status| status.preview = false);
            }
            (ResolveKind::Upgrade, Err(err)) => {
                tracing::info!(error = %err, "could not upgrade the preview");
                self.upgrade_at = Some(now + UPGRADE_RETRY);
            }
        }
    }

    fn cancel_pending(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.cancel.store(true, Ordering::Release);
        }
        if let Some(recovery) = self.normal_recovery.take() {
            recovery.cancel.store(true, Ordering::Release);
        }
        self.normal_fetch = None;
        self.clean_fetch = None;
        // A result that was already sent must not land after the break ended.
        self.resolve_generation = self.resolve_generation.wrapping_add(1);
        self.playlist_generation = self.playlist_generation.wrapping_add(1);
    }

    /// One in-flight resolve at a time. The network work runs on its own
    /// thread; the poll loop only checks whether it has finished.
    fn request_session(&mut self, shared: &Shared, kind: ResolveKind, now: Instant) {
        if self.pending.is_some() {
            return;
        }
        self.resolve_generation = self.resolve_generation.wrapping_add(1);
        let generation = self.resolve_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let upstream = Arc::clone(&shared.upstream);
        let channel = shared.channel.clone();
        let variant = shared.variant.clone();
        let thread_cancel = Arc::clone(&cancel);

        let spawned = thread::Builder::new()
            .name("spectate-proxy-resolve".to_string())
            .spawn(move || {
                let result = match kind {
                    ResolveKind::Break => {
                        match upstream.clean_session(&channel, &variant, &thread_cancel) {
                            Ok(clean) => Ok((clean, false)),
                            Err(err) => {
                                tracing::info!(
                                    error = %err,
                                    "no clean full-quality session yet"
                                );
                                upstream
                                    .preview_session(&channel, &variant, &thread_cancel)
                                    .map(|preview| (preview, true))
                            }
                        }
                    }
                    ResolveKind::Upgrade => upstream
                        .clean_session(&channel, &variant, &thread_cancel)
                        .map(|clean| (clean, false)),
                };
                let _ = tx.send(result);
            });

        if let Err(err) = spawned {
            tracing::warn!(error = %err, "could not start a clean-session resolve");
            self.retry_at = Some(now + retry_delay(self.retry_attempt));
            self.retry_attempt = self.retry_attempt.saturating_add(1);
            return;
        }

        self.pending = Some(PendingResolve {
            rx,
            kind,
            cancel,
            generation,
            started: now,
        });
    }

    fn begin_break(&mut self, shared: &Shared, now: Instant, window_segments: usize) {
        self.in_break = true;
        self.clean = None;
        self.clean_fetch = None;
        self.playlist_generation = self.playlist_generation.wrapping_add(1);
        self.clean_playing = false;
        self.clean_was_empty = false;
        self.break_started = Some(now);
        self.no_clean_since = Some(now);
        self.retry_at = None;
        self.normal_retry_at = None;
        self.upgrade_at = None;
        self.retry_attempt = 0;
        self.last_progress = Some(now);
        self.progress_after = Duration::from_secs(6);
        let ads = lock_inner(shared, "begin_break").status.ads_skipped;
        tracing::info!(
            ads,
            window_segments,
            "ad break detected; opening fresh sessions"
        );
        set_status(shared, |status| {
            status.in_break = true;
            status.preview = false;
            // A splice time from the previous break says nothing about this one.
            status.break_ms = None;
        });
        self.request_session(shared, ResolveKind::Break, now);
    }

    fn poll_break(&mut self, shared: &Shared, now: Instant) {
        if self.clean.is_none() {
            // Give up when the break has gone this long without any clean
            // content. A session that resolves but never serves a clean
            // segment counts, because the clock restarts at its last success.
            // A resolve does not pause this deadline; a stuck one would
            // otherwise freeze the picture for as long as it takes.
            if self
                .no_clean_since
                .is_some_and(|since| now.duration_since(since) >= shared.break_timeout)
            {
                self.give_up(shared);
                return;
            }
            if self.pending.is_none() && self.retry_at.is_some_and(|retry| now >= retry) {
                self.request_session(shared, ResolveKind::Break, now);
            }
            return;
        }

        if self.pending.is_none()
            && let Some(at) = self.upgrade_at
            && now >= at
        {
            self.request_session(shared, ResolveKind::Upgrade, now);
        }

        // A 429 on the clean list backs this fetch off, but keeps the current
        // session so its already-buffered segments can play out. Clear it once
        // it has passed, or the progress watchdog stays disabled for the rest
        // of the break.
        if self.retry_at.is_some_and(|at| now < at) {
            return;
        }
        self.retry_at = None;

        if self.clean_fetch.is_some() {
            return;
        }
        let Some(clean) = self.clean.clone() else {
            return;
        };

        match spawn_playlist(shared, clean.url, self.playlist_generation, now) {
            Some(fetch) => self.clean_fetch = Some(fetch),
            None => {
                self.retry_at = Some(now + retry_delay(self.retry_attempt));
                self.retry_attempt = self.retry_attempt.saturating_add(1);
            }
        }
    }

    fn give_up(&mut self, shared: &Shared) {
        let reason = if self.clean_was_empty {
            "the clean playlist was empty"
        } else {
            "no clean stream during the ad break"
        };
        tracing::warn!(
            reason,
            "no clean session during the ad break; falling back to the direct stream"
        );
        self.cancel_pending();
        stop_with_fatal(shared, reason);
    }

    fn end_break(&mut self, shared: &Shared) {
        self.in_break = false;
        self.clean = None;
        self.break_started = None;
        self.no_clean_since = None;
        self.retry_at = None;
        self.normal_retry_at = None;
        self.upgrade_at = None;
        self.retry_attempt = 0;
        self.clean_playing = false;
        self.clean_was_empty = false;
        self.cancel_pending();
        tracing::info!("ad break over");
        set_status(shared, |status| {
            status.in_break = false;
            status.preview = false;
        });
    }

    fn on_error(&mut self, shared: &Shared, err: Error, now: Instant) {
        let message = err.to_string();

        // A clean session has its own playback token. The normal list failing
        // (an expired token, a 404) must not stop a clean session that is
        // already serving content, so keep polling the clean list. A 429 only
        // backs off the normal list, never the clean one.
        if self.clean.is_some() {
            tracing::warn!(
                error = %message,
                "normal playlist poll failed; keeping the clean session"
            );
            if is_rate_limited(&err) {
                self.normal_retry_at = Some(now + retry_delay(self.retry_attempt));
                self.retry_attempt = self.retry_attempt.saturating_add(1);
            }
            return;
        }
        // During a break with no clean session yet, the break timeout decides;
        // the normal list failing is what the timeout exists for.
        if self.in_break {
            if stream_ended_during_break(&err) {
                tracing::warn!("the stream ended during the ad break");
                stop_with_fatal(shared, "the stream ended during the ad break");
                return;
            }
            // A rate limit still deserves a pause while the break timeout runs
            // its own clock.
            if is_rate_limited(&err) {
                self.normal_retry_at = Some(now + retry_delay(self.retry_attempt));
                self.retry_attempt = self.retry_attempt.saturating_add(1);
            }
            tracing::warn!(
                error = %message,
                "normal playlist poll failed during the break"
            );
            return;
        }

        if is_rate_limited(&err) {
            // A rate limit is worth waiting out, but not forever: a session
            // that never stops answering 429 is gone, and the app needs a
            // fatal state to fall back on instead of a frozen picture.
            if self.retry_attempt >= RATE_LIMIT_ATTEMPTS {
                tracing::warn!(
                    attempts = self.retry_attempt,
                    "the normal playlist stayed rate limited"
                );
                stop_with_fatal(shared, "the normal playlist stayed rate limited");
                return;
            }
            self.failures = 0;
            self.normal_retry_at = Some(now + retry_delay(self.retry_attempt));
            self.retry_attempt = self.retry_attempt.saturating_add(1);
            tracing::warn!(error = %message, "normal playlist is rate limited");
            return;
        }

        self.failures += 1;
        self.retry_attempt = 0;
        tracing::warn!(
            error = %message,
            failures = self.failures,
            "normal playlist poll failed"
        );
        if normal_failure(
            self.clean.is_some(),
            fatal_playlist_error(&err),
            self.failures,
        ) == NormalFailure::Recover
        {
            if fatal_playlist_error(&err) {
                self.start_normal_recovery(shared, &message);
                return;
            }
            tracing::warn!("giving up on the normal session");
            // Stop the server so the app's fallback sees a dead proxy. The
            // app then restarts playback on the direct stream.
            stop_with_fatal(shared, &message);
        }
    }

    /// A dead normal session gets three fresh resolves before the old fatal
    /// path runs. The network work is on its own thread so the poll loop keeps
    /// serving the current window while the channel comes back.
    fn start_normal_recovery(&mut self, shared: &Shared, original: &str) {
        if self.normal_recovery.is_some() {
            return;
        }

        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let upstream = Arc::clone(&shared.upstream);
        let channel = shared.channel.clone();
        let variant = shared.variant.clone();
        let delays = self.recovery_delays;
        let thread_cancel = Arc::clone(&cancel);
        let spawned = thread::Builder::new()
            .name("spectate-proxy-recover".to_string())
            .spawn(move || {
                let result =
                    recover_session(&*upstream, &channel, &variant, delays, &thread_cancel);
                let _ = tx.send(result);
            });

        if let Err(err) = spawned {
            tracing::warn!(
                channel = %shared.channel,
                error = %err,
                "could not start normal session recovery"
            );
            stop_with_fatal(shared, original);
            return;
        }

        self.normal_recovery = Some(NormalRecovery {
            rx,
            cancel,
            original: original.to_string(),
        });
    }
}

fn is_rate_limited(err: &Error) -> bool {
    matches!(err, Error::Status { status: 429, .. })
}

fn stream_ended_during_break(err: &Error) -> bool {
    matches!(err, Error::Status { status: 404, .. })
        || matches!(
            err,
            Error::Upstream(message)
                if message.contains("not live") || message.contains("offline")
        )
}

fn clean_playlist_was_empty(err: &Error) -> bool {
    matches!(err, Error::Upstream(message) if message.contains("clean playlist was empty"))
}

/// The playlist errors that mean the session itself is gone. The proxy gives
/// these a bounded fresh resolve before the old fatal fallback.
fn fatal_playlist_error(err: &Error) -> bool {
    // The status list is the rule shared with the app; this side has no login
    // state, so it does not treat anything else as fatal.
    matches!(
        err,
        Error::Status { status, .. } if spectate_twitch::fatal_playlist_status(*status)
    )
}

fn append(shared: &Shared, source: Source, playlist: &MediaPlaylist) -> Append {
    let outcome = {
        let mut inner = lock_inner(shared, "append");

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

/// Move a cursor over a playlist without rendering it. Returns the ad segments
/// the splicer saw for the first time, so the caller can report them.
fn observe(shared: &Shared, source: Source, playlist: &MediaPlaylist) -> u64 {
    lock_inner(shared, "observe")
        .splicer
        .observe(source, playlist)
}

fn restart_splice(shared: &Shared, source: Source) {
    lock_inner(shared, "restart_splice").splicer.restart(source);
}

fn set_status(shared: &Shared, update: impl FnOnce(&mut ProxyStatus)) {
    update(&mut lock_inner(shared, "status").status);
    // A request may be waiting for the first segments or for a fatal break.
    shared.ready.notify_all();
}

/// The fatal reason, readable even while `inner` is poisoned.
fn fatal_reason(shared: &Shared) -> Option<String> {
    shared
        .fatal
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Record the reason the app falls back on. `inner` may be poisoned, so the
/// reason lives outside it and is mirrored into the status it holds.
fn set_fatal(shared: &Shared, reason: &str) {
    let reason = reason.to_string();
    *shared
        .fatal
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(reason.clone());
    set_status(shared, |status| status.fatal = Some(reason));
}

/// The exit every fatal path takes: record why, then stop the server so the
/// app restarts playback on the direct stream.
fn stop_with_fatal(shared: &Shared, reason: &str) {
    set_fatal(shared, reason);
    shared.stop.store(true, Ordering::Relaxed);
}

/// One bounded recovery: fresh resolve, then media playlist, three attempts.
/// The last error is returned for the attempt log, but the caller keeps the
/// original playlist error as the fatal reason.
fn recover_session(
    upstream: &dyn Upstream,
    channel: &str,
    variant: &Variant,
    delays: [Duration; 2],
    cancel: &AtomicBool,
) -> Result<(Url, MediaPlaylist), Error> {
    let mut last = Error::Upstream("normal session recovery failed".to_string());

    for attempt in 1..=NORMAL_RECOVERY_ATTEMPTS {
        if cancel.load(Ordering::Acquire) {
            return Err(last);
        }
        if attempt > 1 {
            let delay = delays[usize::from(attempt - 2)];
            if !sleep_cancelled(delay, cancel) {
                return Err(last);
            }
        }

        let result = upstream
            .resolve_url(channel, variant)
            .and_then(|url| upstream.media_playlist(&url).map(|media| (url, media)));
        match result {
            Ok(pair) => {
                tracing::warn!(channel, attempt, "normal session recovered");
                return Ok(pair);
            }
            Err(err) => {
                tracing::warn!(
                    channel,
                    attempt,
                    error = %err,
                    "normal session recovery attempt failed"
                );
                last = err;
            }
        }
    }

    Err(last)
}

fn sleep_cancelled(duration: Duration, cancel: &AtomicBool) -> bool {
    let deadline = Instant::now() + duration;

    while !cancel.load(Ordering::Acquire) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        thread::sleep(left.min(Duration::from_millis(50)));
    }

    false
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
    use super::{
        BreakState, CacheUsage, FETCH_STALL, FetchPool, FetchWindow, Heartbeat, InitCache, InitKey,
        Inner, MAX_CONNECTIONS, Metrics, NORMAL_RECOVERY_ATTEMPTS, NORMAL_RECOVERY_DELAYS,
        PLAYLIST_CONNECTIONS, POLL_DEAD, POLL_STAGES, POLL_STALL, PendingPlaylist, PendingResolve,
        PlaylistStats, Proxy, ProxyConfig, ProxyMetrics, ProxyStatus, ResolveKind,
        SEGMENT_CACHE_BYTES_LONG, SEGMENT_CACHE_BYTES_NORMAL, SEGMENT_CACHE_BYTES_SHORT,
        SEGMENT_CACHE_ENTRIES_LONG, SEGMENT_CACHE_ENTRIES_NORMAL, SEGMENT_CACHE_ENTRIES_SHORT,
        SEGMENT_CACHE_MAX_BODY, SLOW_POLL, SegmentCache, Shared, StageClock, append, fatal_reason,
        init, recover_session, resolve_overdue, segment, segment_cache_bytes,
        segment_cache_entries, set_fatal, set_status, slow, stalled, stop_with_fatal,
    };
    use crate::Error;
    use crate::splice::{Source, Splicer};
    use crate::upstream::{CleanSession, Upstream};
    use spectate_twitch::{MediaPlaylist, Variant, parse_media};
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::{Duration, Instant};
    use url::Url;

    /// The live 1080p60 stream on kaicenat served two second segments at
    /// 1.84 MiB. Round up so a cap cannot pass on a lucky sample.
    const MEASURED_SEGMENT_BYTES: usize = 1_930_000;
    /// The segment duration measured with that body size.
    const MEASURED_SEGMENT_SECONDS: usize = 2;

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

    #[test]
    fn a_resolve_is_abandoned_at_its_budget() {
        let started = Instant::now();
        let budget = Duration::from_secs(8);

        assert!(!resolve_overdue(
            started,
            started + Duration::from_millis(7_999),
            budget
        ));
        assert!(resolve_overdue(
            started,
            started + Duration::from_secs(8),
            budget
        ));
        assert!(resolve_overdue(
            started,
            started + Duration::from_secs(9),
            budget
        ));
    }

    #[test]
    fn retry_delays_are_capped() {
        assert_eq!(super::retry_delay(0), Duration::from_secs(5));
        assert_eq!(super::retry_delay(1), Duration::from_secs(10));
        assert_eq!(super::retry_delay(2), Duration::from_secs(30));
        assert_eq!(
            super::retry_delay(u32::MAX),
            Duration::from_secs(30),
            "a long run of failures must not wait longer than the cap"
        );
    }

    #[test]
    fn a_rate_limit_that_never_clears_ends_in_a_fatal() {
        let shared = shared_for_test();
        let mut state = BreakState::default();
        let mut now = Instant::now();
        let rate_limited = || Error::Status {
            status: 429,
            message: "slow down".to_string(),
        };

        for _ in 0..super::RATE_LIMIT_ATTEMPTS {
            now += Duration::from_secs(1);
            state.on_error(&shared, rate_limited(), now);
            assert!(
                super::fatal_reason(&shared).is_none(),
                "the proxy gave up before its attempt cap"
            );
            assert!(
                state.normal_retry_at.is_some(),
                "a rate limit must back off instead of polling again at once"
            );
            state.normal_retry_at = None;
        }

        now += Duration::from_secs(1);
        state.on_error(&shared, rate_limited(), now);

        assert_eq!(
            super::fatal_reason(&shared).as_deref(),
            Some("the normal playlist stayed rate limited"),
            "a permanent rate limit must end in a state the app can show"
        );
        assert!(
            shared.stop.load(Ordering::Relaxed),
            "the server must stop so the app falls back"
        );
    }

    #[test]
    fn a_taken_loopback_port_is_a_bind_error() {
        let held = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a held port");
        let port = held.local_addr().expect("a bound address").port();

        let err = super::bind_listener(port).expect_err("the port is taken");
        assert!(matches!(err, Error::Bind(_)), "unexpected error: {err:?}");
        assert!(
            super::bind_listener(0).is_ok(),
            "a free port must still bind"
        );
    }

    #[test]
    fn a_fixed_pool_bounds_playlist_fetches() {
        let pool = FetchPool::start(2, 64).unwrap();
        let workers = Arc::new(Mutex::new(Vec::new()));
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let done = Arc::new(AtomicUsize::new(0));

        for _ in 0..32 {
            let workers = Arc::clone(&workers);
            let running = Arc::clone(&running);
            let peak = Arc::clone(&peak);
            let done = Arc::clone(&done);
            assert!(
                pool.submit(move || {
                    let id = std::thread::current().id();
                    let mut seen = workers.lock().unwrap();
                    if !seen.contains(&id) {
                        seen.push(id);
                    }
                    drop(seen);
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(2));
                    running.fetch_sub(1, Ordering::SeqCst);
                    done.fetch_add(1, Ordering::SeqCst);
                }),
                "the pool refused a job it had room for"
            );
        }

        let deadline = Instant::now() + Duration::from_secs(2);
        while done.load(Ordering::SeqCst) < 32 {
            assert!(Instant::now() < deadline, "the pool dropped jobs");
            std::thread::sleep(Duration::from_millis(5));
        }

        assert!(
            workers.lock().unwrap().len() <= 2,
            "the pool started a thread per job"
        );
        assert!(
            peak.load(Ordering::SeqCst) <= 2,
            "the pool over-ran its workers"
        );
    }

    #[test]
    fn the_last_second_before_a_silence_is_still_reported() {
        let stats = PlaylistStats::new();
        stats.note_at(10, Duration::from_millis(2));
        stats.note_at(10, Duration::from_millis(4));
        assert_eq!(stats.state.lock().unwrap().requests, 2);

        stats.sweep_at(11);

        let state = stats.state.lock().unwrap();
        assert_eq!(
            state.requests, 0,
            "the second was closed without a later request"
        );
        assert_eq!(state.second, Some(11));
        assert_eq!(state.max_us, 0);
    }

    #[test]
    fn a_silent_proxy_is_reported_once() {
        let stats = PlaylistStats::new();
        stats.note_at(10, Duration::from_millis(1));

        stats.sweep_at(11);
        assert!(
            !stats.state.lock().unwrap().idle_reported,
            "one second between reloads is normal"
        );
        stats.sweep_at(13);
        assert!(!stats.state.lock().unwrap().idle_reported);

        stats.sweep_at(14);
        assert!(
            stats.state.lock().unwrap().idle_reported,
            "four seconds without a request names itself"
        );

        stats.sweep_at(40);
        assert!(stats.state.lock().unwrap().idle_reported);

        stats.note_at(41, Duration::from_millis(1));
        assert!(
            !stats.state.lock().unwrap().idle_reported,
            "a request clears the silence flag"
        );
    }

    #[test]
    fn a_skipped_second_is_visible_in_the_gap() {
        let stats = PlaylistStats::new();
        stats.note_at(10, Duration::from_millis(1));
        stats.sweep_at(11);
        stats.sweep_at(15);
        stats.note_at(16, Duration::from_millis(1));

        let state = stats.state.lock().unwrap();
        assert_eq!(state.second, Some(16));
        assert_eq!(state.requests, 1);
    }

    #[test]
    fn a_stall_is_two_seconds_and_a_slow_poll_is_a_hundred_milliseconds() {
        assert!(!stalled(POLL_STALL - Duration::from_millis(1)));
        assert!(stalled(POLL_STALL));
        assert!(!slow(SLOW_POLL - Duration::from_millis(1)));
        assert!(slow(SLOW_POLL));
    }

    #[test]
    fn the_stage_table_names_the_stages_the_loop_records() {
        assert_eq!(POLL_STAGES.len(), 8);
        assert_eq!(POLL_STAGES[7], "poll_break");

        let clock = StageClock::new();
        assert_eq!(clock.last().0, "apply_pending");

        clock.note(super::stage_index("poll_break").expect("a known stage"));
        assert_eq!(clock.last().0, "poll_break");
    }

    const MASTER: &str = include_str!("../tests/fixtures/master.m3u8");
    const PLAYLIST: &str = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.000,live\nhttps://video-edge.test/live/641.ts\n#EXTINF:2.000,live\nhttps://video-edge.test/live/642.ts\n";

    /// Proxy tests share the process-wide freeze hook, so they run one at a
    /// time.
    static SERIAL: Mutex<()> = Mutex::new(());

    /// A recorded upstream that answers instantly, or never answers.
    struct TestUpstream {
        block: bool,
    }

    impl Upstream for TestUpstream {
        fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
            if self.block {
                // Past FETCH_STALL, and detached so the test does not wait.
                std::thread::sleep(Duration::from_secs(20));
            }
            parse_media(PLAYLIST, url).map_err(|err| Error::Upstream(err.to_string()))
        }

        fn bytes(&self, _url: &Url) -> Result<Vec<u8>, Error> {
            Err(Error::Upstream("no bodies in this test".to_string()))
        }

        fn clean_session(
            &self,
            _channel: &str,
            _wanted: &Variant,
            _cancel: &Arc<AtomicBool>,
        ) -> Result<CleanSession, Error> {
            Err(Error::Upstream("no clean session in this test".to_string()))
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

    /// An upstream whose segment and init bodies return after a short wait.
    /// The flag makes every body read fail, so the failure path is measured.
    struct BodyUpstream {
        sleep: Duration,
        fail: bool,
        calls: AtomicUsize,
    }

    impl BodyUpstream {
        fn new(fail: bool) -> Self {
            Self {
                sleep: Duration::from_millis(20),
                fail,
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl Upstream for BodyUpstream {
        fn media_playlist(&self, _url: &Url) -> Result<MediaPlaylist, Error> {
            Err(Error::Upstream("no playlist in this test".to_string()))
        }

        fn bytes(&self, _url: &Url) -> Result<Vec<u8>, Error> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(self.sleep);
            if self.fail {
                Err(Error::Upstream("no body in this test".to_string()))
            } else {
                Ok(vec![1, 2, 3])
            }
        }

        fn clean_session(
            &self,
            _channel: &str,
            _wanted: &Variant,
            _cancel: &Arc<AtomicBool>,
        ) -> Result<CleanSession, Error> {
            Err(Error::Upstream("no clean session in this test".to_string()))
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

    /// A fake stale segment URL. The fresh playlist changes only the signature.
    const REFRESH_PLAYLIST: &str = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.000,live\n0.ts?token=fresh\n";

    /// A segment source whose first fetch fails once, then serves bytes.
    /// `always` keeps failing so the 502 path stays covered, and `empty`
    /// returns an empty body for the first fetch instead of an error.
    struct FlakyUpstream {
        calls: AtomicUsize,
        playlist_calls: AtomicUsize,
        empty: bool,
        always: bool,
    }

    impl FlakyUpstream {
        fn new(empty: bool, always: bool) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                playlist_calls: AtomicUsize::new(0),
                empty,
                always,
            }
        }
    }

    impl Upstream for FlakyUpstream {
        fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
            self.playlist_calls.fetch_add(1, Ordering::Relaxed);
            parse_media(PLAYLIST, url).map_err(|err| Error::Upstream(err.to_string()))
        }

        fn bytes(&self, _url: &Url) -> Result<Vec<u8>, Error> {
            let call = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
            if call == 1 && !self.always {
                if self.empty {
                    Ok(Vec::new())
                } else {
                    Err(Error::Upstream("the fetch dropped".to_string()))
                }
            } else if self.always {
                Err(Error::Upstream("the fetch dropped".to_string()))
            } else {
                Ok(vec![9, 8])
            }
        }

        fn clean_session(
            &self,
            _channel: &str,
            _wanted: &Variant,
            _cancel: &Arc<AtomicBool>,
        ) -> Result<CleanSession, Error> {
            Err(Error::Upstream("no clean session in this test".to_string()))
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

    fn segment_entry(shared: &Shared) {
        let mut inner = shared.inner.lock().unwrap();
        inner
            .segments
            .insert(0, Url::parse("https://video-edge.test/live/0.ts").unwrap());
    }

    #[test]
    fn a_failed_segment_is_retried_once_before_the_502() {
        let upstream = Arc::new(FlakyUpstream::new(false, false));
        let shared = shared_with(upstream.clone());
        segment_entry(&shared);

        let response = segment(&shared, "0");

        assert_eq!(response.status, 200);
        assert_eq!(response.body, vec![9, 8]);
        assert_eq!(upstream.calls.load(Ordering::Relaxed), 2);
        assert_eq!(upstream.playlist_calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn an_empty_segment_body_is_retried_once() {
        let upstream = Arc::new(FlakyUpstream::new(true, false));
        let shared = shared_with(upstream.clone());
        segment_entry(&shared);

        let response = segment(&shared, "0");

        assert_eq!(response.status, 200);
        assert_eq!(response.body, vec![9, 8]);
        assert_eq!(upstream.calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_segment_that_fails_twice_returns_502() {
        let upstream = Arc::new(FlakyUpstream::new(false, true));
        let shared = shared_with(upstream.clone());
        segment_entry(&shared);

        let response = segment(&shared, "0");

        assert_eq!(response.status, 502);
        assert_eq!(upstream.calls.load(Ordering::Relaxed), 2);
    }

    struct RefreshUpstream {
        playlist_calls: AtomicUsize,
        segment_calls: AtomicUsize,
        retry_ok: bool,
        playlist_fails: bool,
    }

    impl RefreshUpstream {
        fn new(retry_ok: bool, playlist_fails: bool) -> Self {
            Self {
                playlist_calls: AtomicUsize::new(0),
                segment_calls: AtomicUsize::new(0),
                retry_ok,
                playlist_fails,
            }
        }
    }

    impl Upstream for RefreshUpstream {
        fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
            self.playlist_calls.fetch_add(1, Ordering::Relaxed);
            if self.playlist_fails {
                return Err(Error::Status {
                    status: 403,
                    message: "stale playlist".to_string(),
                });
            }
            parse_media(REFRESH_PLAYLIST, url).map_err(|err| Error::Upstream(err.to_string()))
        }

        fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
            self.segment_calls.fetch_add(1, Ordering::Relaxed);
            if self.retry_ok && url.query() == Some("token=fresh") {
                Ok(vec![7])
            } else {
                Err(Error::Status {
                    status: 403,
                    message: "stale segment".to_string(),
                })
            }
        }

        fn clean_session(
            &self,
            _channel: &str,
            _wanted: &Variant,
            _cancel: &Arc<AtomicBool>,
        ) -> Result<CleanSession, Error> {
            Err(Error::Upstream("no clean session in this test".to_string()))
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

    /// A fake upstream that fails the normal playlist, then serves a fresh
    /// resolve on a chosen attempt. `succeed_on` is one-based; zero never wins.
    struct RecoverUpstream {
        resolve_calls: AtomicUsize,
        succeed_on: usize,
    }

    impl RecoverUpstream {
        fn new(succeed_on: usize) -> Self {
            Self {
                resolve_calls: AtomicUsize::new(0),
                succeed_on,
            }
        }
    }

    impl Upstream for RecoverUpstream {
        fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
            if url.path() != "/live/fresh.m3u8" {
                return Err(Error::Status {
                    status: 403,
                    message: "stale normal playlist".to_string(),
                });
            }
            parse_media(REFRESH_PLAYLIST, url).map_err(|err| Error::Upstream(err.to_string()))
        }

        fn bytes(&self, _url: &Url) -> Result<Vec<u8>, Error> {
            Ok(vec![1])
        }

        fn resolve_url(&self, _channel: &str, _wanted: &Variant) -> Result<Url, Error> {
            let attempt = self.resolve_calls.fetch_add(1, Ordering::Relaxed) + 1;
            if self.succeed_on == attempt {
                Ok(Url::parse("https://video-edge.test/live/fresh.m3u8").unwrap())
            } else {
                Err(Error::Status {
                    status: 403,
                    message: "session still dead".to_string(),
                })
            }
        }

        fn clean_session(
            &self,
            _channel: &str,
            _wanted: &Variant,
            _cancel: &Arc<AtomicBool>,
        ) -> Result<CleanSession, Error> {
            Err(Error::Upstream("no clean session in this test".to_string()))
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

    /// A fake upstream that serves the recorded playlist and one small body,
    /// so a proxy can run through the real segment path. `calls` counts bodies.
    struct CacheUpstream {
        calls: AtomicUsize,
    }

    impl CacheUpstream {
        fn new() -> Self {
            Self {
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl Upstream for CacheUpstream {
        fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
            parse_media(PLAYLIST, url).map_err(|err| Error::Upstream(err.to_string()))
        }

        fn bytes(&self, _url: &Url) -> Result<Vec<u8>, Error> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(vec![9u8; 4])
        }

        fn clean_session(
            &self,
            _channel: &str,
            _wanted: &Variant,
            _cancel: &Arc<AtomicBool>,
        ) -> Result<CleanSession, Error> {
            Err(Error::Upstream("no clean session in this test".to_string()))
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
            id: "720p60".to_string(),
            bitrate_kbps: 3000,
            codecs: "avc1.4d401f,mp4a.40.2".to_string(),
            resolution: Some((1280, 720)),
            frame_rate: Some(60.0),
            url: Url::parse("https://video-weaver.test/hls/720p60/index-dvr.m3u8").unwrap(),
        }
    }

    fn proxy(fake: TestUpstream) -> Proxy {
        proxy_with(Arc::new(fake))
    }

    fn proxy_with(upstream: Arc<dyn Upstream>) -> Proxy {
        Proxy::start(ProxyConfig {
            channel: "test".to_string(),
            index: 1,
            variant: variant(),
            normal_url: Url::parse("https://video-edge.test/live/index.m3u8").unwrap(),
            master_text: MASTER.to_string(),
            upstream,
            window: Duration::from_secs(60),
            poll: Duration::from_millis(50),
            break_timeout: Duration::from_secs(5),
            #[cfg(debug_assertions)]
            fault_after: None,
        })
        .unwrap()
    }

    fn media_url(proxy: &Proxy) -> Url {
        let token = proxy
            .playlist_url()
            .path()
            .split('/')
            .nth(1)
            .expect("a run token")
            .to_string();
        proxy
            .playlist_url()
            .join(&format!("/{token}/v/1/live.m3u8"))
            .unwrap()
    }

    fn get(url: &Url) -> Option<(u16, String)> {
        let host = url.host_str()?;
        let port = url.port()?;
        let mut stream = TcpStream::connect((host, port)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        write!(
            stream,
            "GET {} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n",
            url.path()
        )
        .ok()?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).ok()?;
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&response[..split]);
        let status = head.split(' ').nth(1)?.parse().ok()?;
        Some((
            status,
            String::from_utf8_lossy(&response[split + 4..]).to_string(),
        ))
    }

    fn wait_for_playlist(proxy: &Proxy) -> String {
        let media = media_url(proxy);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some((200, body)) = get(&media)
                && body.contains("#EXTINF")
            {
                return body;
            }
            assert!(Instant::now() < deadline, "the proxy served no playlist");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn wait_for_fatal(proxy: &Proxy, limit: Duration) -> String {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(fatal) = proxy.status().fatal {
                return fatal;
            }
            assert!(
                Instant::now() < deadline,
                "the proxy never recorded a fatal"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// A shared state with nothing playing, so the break state machine can be
    /// driven by hand instead of through a socket and the poll's clock.
    fn shared_for_test() -> Shared {
        shared_with(Arc::new(TestUpstream { block: false }))
    }

    fn shared_with(upstream: Arc<dyn Upstream>) -> Shared {
        Shared {
            token: "test".to_string(),
            index: 1,
            master: MASTER.to_string(),
            channel: "test".to_string(),
            variant: variant(),
            normal_url: Mutex::new(Url::parse("https://video-edge.test/live/index.m3u8").unwrap()),
            upstream,
            fetchers: FetchPool::start(1, 8).expect("a fetch worker"),
            poll: Duration::from_millis(50),
            break_timeout: Duration::from_secs(5),
            #[cfg(debug_assertions)]
            fault_after: None,
            stop: AtomicBool::new(false),
            connections: AtomicUsize::new(0),
            segments: AtomicUsize::new(0),
            metrics: Metrics::default(),
            init_cache: InitCache::new(4, 1024),
            segment_cache: SegmentCache::new(
                segment_cache_entries(Duration::from_secs(180)),
                SEGMENT_CACHE_BYTES_NORMAL,
                SEGMENT_CACHE_MAX_BODY,
            ),
            playlist: PlaylistStats::new(),
            last_playlist: Mutex::new(None),
            last_segment_refresh: Mutex::new(None),
            heartbeat: Heartbeat::new(),
            stage: StageClock::new(),
            fatal: Mutex::new(None),
            poisoned: AtomicBool::new(false),
            ready: Condvar::new(),
            inner: Mutex::new(Inner {
                splicer: Splicer::new("/test", Duration::from_secs(60)),
                segments: HashMap::new(),
                inits: HashMap::new(),
                status: ProxyStatus::default(),
            }),
        }
    }

    #[test]
    fn the_since_playlist_clock_starts_empty_and_records_a_time() {
        let shared = shared_for_test();
        assert!(shared.since_playlist_ms().is_none());

        shared.note_playlist_served();
        assert!(shared.since_playlist_ms().is_some());
    }

    fn cache_usage(entries: usize, bytes: usize, evictions: u64) -> CacheUsage {
        CacheUsage {
            entries,
            bytes,
            evictions,
            cap_bytes: SEGMENT_CACHE_BYTES_NORMAL,
            cap_entries: SEGMENT_CACHE_ENTRIES_NORMAL,
        }
    }

    #[test]
    fn a_summary_window_with_samples_names_every_counter() {
        let metrics = Metrics::default();
        metrics.cache_misses.store(3, Ordering::Relaxed);
        metrics.cache_hits.store(7, Ordering::Relaxed);
        metrics.playlists_served.store(30, Ordering::Relaxed);
        metrics.fetch_failures.store(1, Ordering::Relaxed);
        for ms in [10, 20, 30, 40] {
            metrics.note_wait(Duration::from_millis(ms));
        }

        assert_eq!(
            metrics
                .take_summary("test", cache_usage(2, 1024, 4))
                .as_deref(),
            Some(
                "channel=test proxy 60s summary: segments_fetched=3 segments_cached=7 cache_hit_pct=70.0 playlist_requests=30 upstream_fetch_failures=1 segment_cache_entries=2 segment_cache_bytes=1024 segment_cache_cap_bytes=201326592 segment_cache_cap_entries=108 segment_cache_evictions=4 median_ms=25 p95_ms=40 longest_wait_ms=40"
            )
        );
    }

    #[test]
    fn an_empty_summary_window_prints_nothing() {
        let metrics = Metrics::default();

        assert!(metrics.take_summary("test", cache_usage(0, 0, 0)).is_none());
        assert!(metrics.take_summary("test", cache_usage(0, 0, 0)).is_none());
    }

    #[test]
    fn the_fetch_window_keeps_the_last_256_and_its_percentiles() {
        let mut window = FetchWindow::default();
        for ms in 1..=300 {
            window.push(ms);
        }

        assert_eq!(window.len, 256);
        assert!(!window.samples.contains(&44));
        assert!(window.samples.contains(&45));
        assert!(window.samples.contains(&300));

        let stats = window.stats().expect("a full window");
        assert_eq!(stats.median_ms, 172);
        assert_eq!(stats.p95_ms, 288);
        assert_eq!(stats.longest_ms, 300);
    }

    #[test]
    fn a_summary_resets_the_fetch_window() {
        let metrics = Metrics::default();
        metrics.cache_misses.store(1, Ordering::Relaxed);
        metrics.note_wait(Duration::from_millis(12));

        assert!(metrics.take_summary("test", cache_usage(0, 0, 0)).is_some());
        {
            let window = metrics.window.lock().unwrap();
            assert_eq!(window.len, 0);
            assert_eq!(window.longest_ms, 0);
        }
        assert!(metrics.take_summary("test", cache_usage(0, 0, 0)).is_none());
    }

    fn stale_segment(shared: &Shared) {
        let mut inner = shared.inner.lock().unwrap();
        inner.segments.insert(
            0,
            Url::parse("https://video-edge.test/live/0.ts?token=stale").unwrap(),
        );
    }

    #[test]
    fn a_403_refreshes_the_playlist_once_and_retries_once() {
        let upstream = Arc::new(RefreshUpstream::new(false, false));
        let shared = shared_with(upstream.clone());
        stale_segment(&shared);

        let response = segment(&shared, "0");

        assert_eq!(response.status, 502);
        assert_eq!(upstream.playlist_calls.load(Ordering::Relaxed), 1);
        assert_eq!(upstream.segment_calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_second_403_within_thirty_seconds_does_not_refresh() {
        let upstream = Arc::new(RefreshUpstream::new(false, false));
        let shared = shared_with(upstream.clone());
        stale_segment(&shared);

        assert_eq!(segment(&shared, "0").status, 502);
        assert_eq!(segment(&shared, "0").status, 502);

        assert_eq!(upstream.playlist_calls.load(Ordering::Relaxed), 1);
        assert_eq!(upstream.segment_calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn a_200_after_the_refresh_serves_the_segment() {
        let upstream = Arc::new(RefreshUpstream::new(true, false));
        let shared = shared_with(upstream.clone());
        stale_segment(&shared);

        let response = segment(&shared, "0");

        assert_eq!(response.status, 200);
        assert_eq!(response.body, vec![7]);
        assert_eq!(upstream.playlist_calls.load(Ordering::Relaxed), 1);
        assert_eq!(upstream.segment_calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_failed_playlist_refresh_keeps_the_original_error() {
        let upstream = Arc::new(RefreshUpstream::new(true, true));
        let shared = shared_with(upstream.clone());
        stale_segment(&shared);

        let response = segment(&shared, "0");

        assert_eq!(response.status, 502);
        assert_eq!(
            String::from_utf8_lossy(&response.body),
            "upstream fetch failed"
        );
        assert_eq!(upstream.playlist_calls.load(Ordering::Relaxed), 1);
        assert_eq!(upstream.segment_calls.load(Ordering::Relaxed), 1);
    }

    fn pump_recovery(state: &mut BreakState, shared: &Shared, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !done() {
            assert!(Instant::now() < deadline, "the recovery never finished");
            state.poll(shared);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn normal_recovery_is_three_attempts_with_five_and_ten_second_waits() {
        assert_eq!(NORMAL_RECOVERY_ATTEMPTS, 3);
        assert_eq!(
            NORMAL_RECOVERY_DELAYS,
            [Duration::from_secs(5), Duration::from_secs(10)]
        );

        let upstream = RecoverUpstream::new(0);
        let started = Instant::now();
        let result = recover_session(
            &upstream,
            "test",
            &variant(),
            [Duration::from_millis(20); 2],
            &AtomicBool::new(false),
        );

        assert!(result.is_err());
        assert!(started.elapsed() >= Duration::from_millis(40));
        assert_eq!(upstream.resolve_calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn a_dead_session_gives_up_after_three_attempts_with_the_original_error() {
        let upstream = Arc::new(RecoverUpstream::new(0));
        let shared = shared_with(upstream.clone());
        let mut state = BreakState {
            recovery_delays: [Duration::ZERO; 2],
            ..Default::default()
        };

        state.on_error(
            &shared,
            Error::Status {
                status: 403,
                message: "gone".to_string(),
            },
            Instant::now(),
        );
        pump_recovery(&mut state, &shared, || shared.stop.load(Ordering::Relaxed));

        assert!(shared.stop.load(Ordering::Relaxed));
        assert!(
            fatal_reason(&shared)
                .is_some_and(|reason| reason.contains("403") && reason.contains("gone")),
            "the final error was not the original playlist error"
        );
        assert_eq!(upstream.resolve_calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn a_second_recovery_attempt_keeps_the_session_alive() {
        let upstream = Arc::new(RecoverUpstream::new(2));
        let shared = shared_with(upstream.clone());
        let mut state = BreakState {
            recovery_delays: [Duration::ZERO; 2],
            ..Default::default()
        };

        state.on_error(
            &shared,
            Error::Status {
                status: 403,
                message: "gone".to_string(),
            },
            Instant::now(),
        );
        pump_recovery(&mut state, &shared, || {
            shared.has_segments() || shared.stop.load(Ordering::Relaxed)
        });

        assert!(!shared.stop.load(Ordering::Relaxed));
        assert!(fatal_reason(&shared).is_none());
        assert!(
            shared.has_segments(),
            "the recovered playlist was not applied"
        );
        assert_eq!(upstream.resolve_calls.load(Ordering::Relaxed), 2);
        assert_eq!(shared.current_normal_url().path(), "/live/fresh.m3u8");
    }

    #[test]
    fn metrics_count_a_segment_a_cache_hit_and_a_failed_fetch() {
        let upstream = Arc::new(BodyUpstream::new(false));
        let shared = shared_with(upstream.clone());
        {
            let mut inner = shared.inner.lock().unwrap();
            inner
                .segments
                .insert(0, Url::parse("https://video.test/seg.ts").unwrap());
            inner.inits.insert(
                0,
                (Url::parse("https://video.test/init.mp4").unwrap(), None),
            );
        }

        assert_eq!(segment(&shared, "0").status, 200);
        assert_eq!(init(&shared, "0").status, 200);
        assert_eq!(init(&shared, "0").status, 200);

        let metrics = shared.metrics.snapshot();
        assert_eq!(metrics.segments_served, 1);
        assert_eq!(metrics.cache_misses, 2);
        assert_eq!(metrics.cache_hits, 1);
        assert!(
            metrics.longest_wait_ms > 0,
            "the upstream wait was not recorded"
        );
        assert_eq!(metrics.fetch_failures, 0);
        assert_eq!(upstream.calls.load(Ordering::Relaxed), 2);

        let failing = shared_with(Arc::new(BodyUpstream::new(true)));
        {
            let mut inner = failing.inner.lock().unwrap();
            inner
                .segments
                .insert(0, Url::parse("https://video.test/bad.ts").unwrap());
        }
        assert_eq!(segment(&failing, "0").status, 502);

        let metrics = failing.metrics.snapshot();
        assert_eq!(metrics.fetch_failures, 1);
        assert_eq!(metrics.segments_served, 0);
        assert!(metrics.longest_wait_ms > 0);
    }

    #[test]
    fn a_segment_cache_hit_skips_the_upstream_read() {
        let upstream = Arc::new(BodyUpstream::new(false));
        let shared = shared_with(upstream.clone());
        {
            let mut inner = shared.inner.lock().unwrap();
            inner
                .segments
                .insert(0, Url::parse("https://video.test/seg.ts").unwrap());
        }

        let first = segment(&shared, "0");
        let second = segment(&shared, "0");

        assert_eq!(first.status, 200);
        assert_eq!(second.status, 200);
        assert_eq!(first.content_type, second.content_type);
        assert_eq!(first.body, second.body);
        assert_eq!(upstream.calls.load(Ordering::Relaxed), 1);

        let metrics = shared.metrics.snapshot();
        assert_eq!(metrics.segments_served, 2);
        assert_eq!(metrics.cache_misses, 1);
        assert_eq!(metrics.cache_hits, 1);
    }

    #[test]
    fn the_segment_cache_cap_follows_the_dvr_window() {
        assert_eq!(
            segment_cache_entries(Duration::from_secs(60)),
            SEGMENT_CACHE_ENTRIES_SHORT
        );
        assert_eq!(
            segment_cache_entries(Duration::from_secs(180)),
            SEGMENT_CACHE_ENTRIES_NORMAL
        );
        assert_eq!(
            segment_cache_entries(Duration::from_secs(300)),
            SEGMENT_CACHE_ENTRIES_LONG
        );
        assert_eq!(
            segment_cache_bytes(Duration::from_secs(60)),
            SEGMENT_CACHE_BYTES_SHORT
        );
        assert_eq!(
            segment_cache_bytes(Duration::from_secs(180)),
            SEGMENT_CACHE_BYTES_NORMAL
        );
        assert_eq!(
            segment_cache_bytes(Duration::from_secs(300)),
            SEGMENT_CACHE_BYTES_LONG
        );
    }

    #[test]
    fn the_dvr_cache_cap_holds_every_window() {
        for seconds in [60_u64, 180, 300] {
            let window = Duration::from_secs(seconds);
            let held_by_bytes =
                segment_cache_bytes(window) * MEASURED_SEGMENT_SECONDS / MEASURED_SEGMENT_BYTES;
            let held_by_entries = segment_cache_entries(window) * MEASURED_SEGMENT_SECONDS;

            assert!(
                held_by_bytes >= seconds as usize,
                "the {seconds} second window holds {held_by_bytes} seconds by bytes"
            );
            assert!(
                held_by_entries >= seconds as usize,
                "the {seconds} second window holds {held_by_entries} seconds by entries"
            );
        }
    }

    #[test]
    fn the_segment_cache_counts_cap_evictions() {
        let cache = SegmentCache::new(60, 10, 10);
        cache.insert("a".to_string(), vec![0u8; 6]);
        cache.insert("b".to_string(), vec![1u8; 6]);

        assert_eq!(cache.evictions(), 1);
        assert_eq!(cache.max_bytes(), 10);
    }

    #[test]
    fn the_segment_cache_evicts_at_its_entry_cap() {
        let cache = SegmentCache::new(
            SEGMENT_CACHE_ENTRIES_NORMAL,
            SEGMENT_CACHE_BYTES_NORMAL,
            SEGMENT_CACHE_MAX_BODY,
        );
        for i in 0..=SEGMENT_CACHE_ENTRIES_NORMAL {
            cache.insert(format!("u{i}"), vec![i as u8]);
        }

        assert_eq!(cache.len(), SEGMENT_CACHE_ENTRIES_NORMAL);
        assert!(cache.get("u0").is_none(), "the first entry was not evicted");
        assert!(
            cache
                .get(&format!("u{}", SEGMENT_CACHE_ENTRIES_NORMAL))
                .is_some(),
            "the newest entry was not kept"
        );
        assert_eq!(
            cache.evictions(),
            1,
            "the one entry removed to make room was not counted"
        );
    }

    #[test]
    fn the_segment_cache_evicts_to_fit_the_byte_budget() {
        let cache = SegmentCache::new(60, 10, 10);
        cache.insert("a".to_string(), vec![0u8; 6]);
        cache.insert("b".to_string(), vec![1u8; 6]);

        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), 6);
        assert!(
            cache.get("a").is_none(),
            "the byte budget kept the old entry"
        );
        assert!(cache.get("b").is_some());
    }

    #[test]
    fn a_segment_over_the_body_limit_is_not_cached() {
        let cache = SegmentCache::new(60, 100, 8);
        cache.insert("big".to_string(), vec![0u8; 9]);

        assert_eq!(cache.len(), 0);
        assert_eq!(cache.bytes(), 0);
    }

    #[test]
    fn the_segment_cache_evicts_the_least_recently_used() {
        let cache = SegmentCache::new(2, 100, 100);
        cache.insert("a".to_string(), vec![1u8]);
        cache.insert("b".to_string(), vec![2u8]);
        assert!(cache.get("a").is_some());
        cache.insert("c".to_string(), vec![3u8]);

        assert!(cache.get("a").is_some(), "the used entry was evicted");
        assert!(cache.get("b").is_none(), "the stale entry was kept");
        assert!(cache.get("c").is_some());
    }

    #[test]
    fn clearing_the_segment_cache_empties_it() {
        let cache = SegmentCache::new(2, 100, 100);
        cache.insert("a".to_string(), vec![1u8; 4]);
        cache.clear();

        assert_eq!(cache.len(), 0);
        assert_eq!(cache.bytes(), 0);
        assert!(cache.get("a").is_none());
    }

    #[test]
    fn dropping_a_proxy_clears_the_segment_cache() {
        let proxy = proxy(TestUpstream { block: false });
        proxy
            .shared
            .segment_cache
            .insert("https://video.test/seg.ts".to_string(), vec![1, 2, 3]);
        let shared = Arc::clone(&proxy.shared);
        drop(proxy);

        assert_eq!(shared.segment_cache.len(), 0);
        assert_eq!(shared.segment_cache.bytes(), 0);
    }

    #[test]
    fn a_new_session_does_not_reuse_the_segment_cache() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let first_upstream = Arc::new(CacheUpstream::new());
        let first = proxy_with(first_upstream.clone());
        let body = wait_for_playlist(&first);
        let path = body
            .lines()
            .find(|line| line.starts_with('/'))
            .expect("a segment path")
            .to_string();
        let url = first.playlist_url().join(&path).unwrap();
        assert_eq!(get(&url).expect("the first segment").0, 200);
        assert_eq!(first_upstream.calls.load(Ordering::Relaxed), 1);
        assert_eq!(first.metrics().cache_misses, 1);
        assert_eq!(first.metrics().cache_hits, 0);
        drop(first);

        let second_upstream = Arc::new(CacheUpstream::new());
        let second = proxy_with(second_upstream.clone());
        let body = wait_for_playlist(&second);
        let path = body
            .lines()
            .find(|line| line.starts_with('/'))
            .expect("a segment path")
            .to_string();
        let url = second.playlist_url().join(&path).unwrap();
        assert_eq!(get(&url).expect("the second segment").0, 200);
        assert_eq!(second_upstream.calls.load(Ordering::Relaxed), 1);
        assert_eq!(second.metrics().cache_misses, 1);
        assert_eq!(second.metrics().cache_hits, 0);
    }

    #[test]
    fn reset_clears_only_the_longest_wait() {
        let shared = shared_for_test();
        shared.metrics.note_segment();
        shared.metrics.note_cache_hit();
        shared.metrics.note_fetch_failure();
        shared.metrics.note_wait(Duration::from_millis(123));

        shared.metrics.reset_longest_wait();

        let metrics = shared.metrics.snapshot();
        assert_eq!(metrics.longest_wait_ms, 0);
        assert_eq!(metrics.segments_served, 1);
        assert_eq!(metrics.cache_hits, 1);
        assert_eq!(metrics.fetch_failures, 1);
    }

    #[test]
    fn metrics_do_not_wait_for_the_playlist_lock() {
        let shared = Arc::new(shared_for_test());
        let guard = shared.inner.lock().unwrap();
        let (tx, rx) = mpsc::channel();
        let reader = Arc::clone(&shared);
        let handle = std::thread::spawn(move || {
            let _ = tx.send(reader.metrics.snapshot());
        });

        let metrics = rx
            .recv_timeout(Duration::from_secs(1))
            .expect("the metrics accessor waited for the playlist lock");
        assert_eq!(metrics, ProxyMetrics::default());

        drop(guard);
        handle.join().expect("the metrics reader");
    }

    #[test]
    fn a_served_playlist_is_counted() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let proxy = proxy(TestUpstream { block: false });
        wait_for_playlist(&proxy);

        assert!(
            proxy.metrics().playlists_served >= 1,
            "a served media playlist was not counted"
        );
    }

    fn status_of(shared: &Shared) -> ProxyStatus {
        super::lock_inner(shared, "test").status.clone()
    }

    fn preview_session() -> CleanSession {
        CleanSession {
            variant: variant(),
            url: Url::parse("https://video-weaver.test/hls/720p60/clean.m3u8").unwrap(),
        }
    }

    /// A clean session's own list whose live edge is an ad, so the session is
    /// no good and the proxy drops it.
    fn ad_ending_playlist() -> MediaPlaylist {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.000,ad\nhttps://video-weaver.test/hls/720p60/643.ts\n";
        let url = Url::parse("https://video-weaver.test/hls/720p60/clean.m3u8").unwrap();
        parse_media(text, &url).expect("a recorded playlist")
    }

    fn clean_fetch(state: &BreakState, result: Result<MediaPlaylist, Error>) -> PendingPlaylist {
        let (tx, rx) = mpsc::channel();
        tx.send(result).expect("a queued fetch result");
        PendingPlaylist {
            rx,
            generation: state.playlist_generation,
            started: Instant::now(),
        }
    }

    #[test]
    fn an_ad_ending_clean_list_clears_the_preview_status() {
        let shared = shared_for_test();
        set_status(&shared, |status| status.preview = true);
        let mut state = BreakState {
            in_break: true,
            clean: Some(preview_session()),
            ..Default::default()
        };
        state.clean_fetch = Some(clean_fetch(&state, Ok(ad_ending_playlist())));

        state.apply_clean_playlist(&shared, Instant::now());

        assert!(
            state.clean.is_none(),
            "the ad-ending list must drop the clean session"
        );
        assert!(
            !status_of(&shared).preview,
            "the preview flag outlived the session it described"
        );
    }

    #[test]
    fn a_failed_clean_poll_clears_the_preview_status() {
        let shared = shared_for_test();
        set_status(&shared, |status| status.preview = true);
        let mut state = BreakState {
            in_break: true,
            clean: Some(preview_session()),
            ..Default::default()
        };
        let failed: Result<MediaPlaylist, Error> =
            Err(Error::Upstream("the clean list is gone".to_string()));
        state.clean_fetch = Some(clean_fetch(&state, failed));

        state.apply_clean_playlist(&shared, Instant::now());

        assert!(state.clean.is_none());
        assert!(!status_of(&shared).preview);
    }

    #[test]
    fn a_new_break_forgets_the_last_break_time() {
        let shared = shared_for_test();
        set_status(&shared, |status| status.break_ms = Some(420));

        BreakState::default().begin_break(&shared, Instant::now(), 2);

        let status = status_of(&shared);
        assert!(status.in_break);
        assert_eq!(
            status.break_ms, None,
            "the previous break's splice time survived the new break"
        );
    }

    /// Freezes the poll loop until it drops, and releases it even when a test
    /// fails.
    struct Brake;

    impl Brake {
        fn on() -> Self {
            super::FREEZE.store(true, Ordering::SeqCst);
            Self
        }
    }

    impl Drop for Brake {
        fn drop(&mut self) {
            super::FREEZE.store(false, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_dead_poll_loop_records_a_fatal_and_stops_serving() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let proxy = proxy(TestUpstream { block: false });
        wait_for_playlist(&proxy);

        let _brake = Brake::on();
        let fatal = wait_for_fatal(&proxy, POLL_DEAD + Duration::from_secs(3));
        assert!(
            fatal.contains("poll loop"),
            "unexpected fatal reason: {fatal}"
        );

        let url = media_url(&proxy);
        let host = url.host_str().unwrap().to_string();
        let port = url.port().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if TcpStream::connect((host.as_str(), port)).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        panic!("the proxy kept serving after its poll loop died");
    }

    #[test]
    fn a_poisoned_playlist_lock_still_reports_the_fatal() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let proxy = proxy(TestUpstream { block: false });
        wait_for_playlist(&proxy);

        let shared = Arc::clone(&proxy.shared);
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = shared.inner.lock().unwrap();
            panic!("poison the playlist lock");
        }));
        assert!(poisoned.is_err(), "the lock was not poisoned");

        set_fatal(&proxy.shared, "the test recorded a fatal");
        assert_eq!(
            proxy.status().fatal.as_deref(),
            Some("the test recorded a fatal"),
            "a poisoned lock hid the fatal reason"
        );

        // Reads recover through the poisoned guard instead of answering 503.
        let media = media_url(&proxy);
        assert_eq!(get(&media).map(|(status, _)| status), Some(200));
    }

    #[test]
    fn a_playlist_fetch_that_never_returns_is_a_stall() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let proxy = proxy(TestUpstream { block: true });

        let fatal = wait_for_fatal(&proxy, FETCH_STALL + Duration::from_secs(3));
        assert!(fatal.contains("fetch"), "unexpected fatal reason: {fatal}");

        // Nothing was rendered, so the media endpoint never answers 200.
        let media = media_url(&proxy);
        assert_ne!(get(&media).map(|(status, _)| status), Some(200));
    }

    #[test]
    fn dropping_a_proxy_releases_a_request_waiting_for_the_first_playlist() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // This upstream never produces a segment, so the media request waits on
        // the first-playlist condvar until the drop or its four second deadline.
        let proxy = proxy(TestUpstream { block: true });
        let media = media_url(&proxy);
        let (done_tx, done_rx) = mpsc::channel();
        let request = std::thread::spawn(move || {
            let result = get(&media);
            let _ = done_tx.send(result.clone());
            result
        });

        std::thread::sleep(Duration::from_millis(200));
        assert!(
            done_rx.try_recv().is_err(),
            "the request returned before the drop"
        );

        let started = Instant::now();
        drop(proxy);
        let result = request.join().expect("the request thread");

        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the request waited out its deadline: {:?}",
            started.elapsed()
        );
        assert_eq!(result.map(|(status, _)| status), Some(503));
    }

    /// Open a socket to the proxy without sending anything yet.
    fn connect_stream(url: &Url) -> TcpStream {
        let host = url.host_str().expect("a proxy host");
        let port = url.port().expect("a proxy port");
        TcpStream::connect((host, port)).expect("a proxy connection")
    }

    #[test]
    fn a_partial_request_is_closed_at_its_deadline() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let proxy = proxy(TestUpstream { block: false });
        let mut stream = connect_stream(proxy.playlist_url());
        stream
            .write_all(b"GET /partial HTTP/1.1\r\nHost: proxy\r\n")
            .expect("a partial request");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("a read timeout");

        let started = Instant::now();
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .expect("the proxy answered");

        assert!(
            response.starts_with("HTTP/1.1 408"),
            "a request that never finishes must be timed out: {response:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "the request waited for something other than its deadline: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_connection_over_the_cap_is_refused() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let proxy = proxy(TestUpstream { block: false });
        let url = proxy.playlist_url().clone();

        // Partial requests keep each connection's thread in the read loop, so
        // the cap is still full when the next connection arrives.
        let mut held = Vec::new();
        for _ in 0..MAX_CONNECTIONS + PLAYLIST_CONNECTIONS {
            let mut stream = connect_stream(&url);
            stream
                .write_all(b"GET /held HTTP/1.1\r\nHost: proxy\r\n")
                .expect("a partial request");
            held.push(stream);
        }

        let mut extra = connect_stream(&url);
        extra
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("a read timeout");
        write!(
            extra,
            "GET {} HTTP/1.1\r\nHost: proxy\r\nConnection: close\r\n\r\n",
            url.path()
        )
        .expect("a full request");
        let mut response = String::new();
        extra
            .read_to_string(&mut response)
            .expect("the proxy answered");

        assert!(
            response.starts_with("HTTP/1.1 503"),
            "a connection over the cap must be refused: {response:?}"
        );
        drop(held);
    }

    /// A recorded upstream whose segment bodies take a while.
    struct SlowSegments;

    impl Upstream for SlowSegments {
        fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
            parse_media(PLAYLIST, url).map_err(|err| Error::Upstream(err.to_string()))
        }

        fn bytes(&self, _url: &Url) -> Result<Vec<u8>, Error> {
            std::thread::sleep(Duration::from_millis(1_500));
            Ok(vec![0u8; 8])
        }

        fn clean_session(
            &self,
            _channel: &str,
            _wanted: &Variant,
            _cancel: &Arc<AtomicBool>,
        ) -> Result<CleanSession, Error> {
            Err(Error::Upstream("no clean session in this test".to_string()))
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

    #[test]
    fn the_media_playlist_is_served_while_segment_fetches_fill_the_cap() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let proxy = proxy_with(Arc::new(SlowSegments));
        let body = wait_for_playlist(&proxy);
        let paths: Vec<String> = body
            .lines()
            .filter(|line| line.starts_with('/'))
            .map(str::to_string)
            .collect();
        assert!(!paths.is_empty(), "the playlist named no segments");

        let url = proxy.playlist_url().clone();
        let mut slow = Vec::new();
        for path in paths.iter().cycle().take(MAX_CONNECTIONS) {
            let url = url.clone();
            let path = path.clone();
            slow.push(std::thread::spawn(move || {
                let host = url.host_str().expect("a proxy host");
                let port = url.port().expect("a proxy port");
                let mut stream = TcpStream::connect((host, port)).expect("a segment connection");
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("a read timeout");
                write!(
                    stream,
                    "GET {path} HTTP/1.1\r\nHost: proxy\r\nConnection: close\r\n\r\n"
                )
                .expect("a segment request");
                let mut response = Vec::new();
                let _ = stream.read_to_end(&mut response);
            }));
        }
        std::thread::sleep(Duration::from_millis(300));

        let started = Instant::now();
        let (status, body) = get(&media_url(&proxy)).expect("the proxy answered");
        let took = started.elapsed();

        assert_eq!(
            status, 200,
            "the media playlist was refused while segments were slow"
        );
        assert!(body.contains("#EXTINF"));
        assert!(
            took < Duration::from_millis(500),
            "the media playlist waited {took:?} for a slow segment"
        );

        for thread in slow {
            let _ = thread.join();
        }
    }

    fn parsed(text: &str) -> MediaPlaylist {
        let url = Url::parse("https://video-edge.test/live/index.m3u8").unwrap();
        parse_media(text, &url).expect("a recorded playlist")
    }

    fn clean_media() -> MediaPlaylist {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.000,live\nhttps://video-weaver.test/hls/720p60/900.ts\n";
        let url = Url::parse("https://video-weaver.test/hls/720p60/clean.m3u8").unwrap();
        parse_media(text, &url).expect("a recorded clean playlist")
    }

    /// A normal-list fetch whose result is already waiting.
    fn queued(media: MediaPlaylist) -> PendingPlaylist {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(media)).expect("a queued playlist");
        PendingPlaylist {
            rx,
            generation: 0,
            started: Instant::now(),
        }
    }

    /// A preview upgrade that has already answered.
    fn upgrade_result(
        result: Result<(CleanSession, bool), Error>,
        generation: u64,
    ) -> PendingResolve {
        let (tx, rx) = mpsc::channel();
        tx.send(result).expect("a queued resolve");
        PendingResolve {
            rx,
            kind: ResolveKind::Upgrade,
            cancel: Arc::new(AtomicBool::new(false)),
            generation,
            started: Instant::now(),
        }
    }

    /// Once the app has been told to fall back, a poll that lands afterwards
    /// must not make the proxy look healthy again: the app would keep mpv on a
    /// server that has already stopped.
    #[test]
    fn a_proxy_that_gave_up_cannot_report_healthy_again() {
        let shared = shared_for_test();
        append(&shared, Source::Normal, &parsed(PLAYLIST));
        stop_with_fatal(&shared, "the playlist poll loop stopped");

        append(&shared, Source::Normal, &parsed(PLAYLIST));

        let status = status_of(&shared);
        assert!(status.segments > 0, "the window should still be readable");
        assert_eq!(
            status.fatal.as_deref(),
            Some("the playlist poll loop stopped")
        );
        assert_eq!(
            fatal_reason(&shared).as_deref(),
            Some("the playlist poll loop stopped")
        );
        assert!(
            shared.stop.load(Ordering::Relaxed),
            "the proxy resumed serving after it gave up"
        );
    }

    /// Two failures in a row are a hiccup, not a dead session. A good poll
    /// resets the count, so a stream that drops now and then never falls back.
    #[test]
    fn a_stream_that_fails_twice_in_a_row_keeps_playing() {
        let shared = shared_for_test();
        let mut state = BreakState::default();
        let now = Instant::now();

        for _ in 0..2 {
            state.on_error(&shared, Error::Upstream("drop".to_string()), now);
        }
        assert!(fatal_reason(&shared).is_none());
        assert!(!shared.stop.load(Ordering::Relaxed));

        state.normal_fetch = Some(queued(parsed(PLAYLIST)));
        state.apply_normal_playlist(&shared, now);
        for _ in 0..2 {
            state.on_error(&shared, Error::Upstream("drop".to_string()), now);
        }

        assert!(
            fatal_reason(&shared).is_none(),
            "a good poll did not reset the failure count"
        );
        assert!(!shared.stop.load(Ordering::Relaxed));
    }

    /// The third failure in a row is the point where the app must restart on
    /// the direct stream instead of waiting on a playlist that will not come.
    #[test]
    fn the_third_failure_in_a_row_hands_back_to_the_direct_stream() {
        let shared = shared_for_test();
        let mut state = BreakState::default();
        let now = Instant::now();

        for _ in 0..2 {
            state.on_error(&shared, Error::Upstream("drop".to_string()), now);
        }
        assert!(fatal_reason(&shared).is_none());

        state.on_error(&shared, Error::Upstream("drop".to_string()), now);

        assert!(
            fatal_reason(&shared).is_some_and(|reason| reason.contains("drop")),
            "the third failure was not recorded as a fatal"
        );
        assert!(
            shared.stop.load(Ordering::Relaxed),
            "the proxy kept running after the session was gone"
        );
    }

    /// A 429 is a pause, never a dead session. Counting it toward the fallback
    /// would throw away a stream that is only being throttled.
    #[test]
    fn a_rate_limited_normal_list_never_hands_back_to_the_direct_stream() {
        let shared = shared_for_test();
        let mut state = BreakState::default();
        let now = Instant::now();

        for _ in 0..5 {
            state.on_error(
                &shared,
                Error::Status {
                    status: 429,
                    message: "slow down".to_string(),
                },
                now,
            );
        }

        assert!(fatal_reason(&shared).is_none());
        assert!(!shared.stop.load(Ordering::Relaxed));
        assert!(
            state.normal_retry_at.is_some(),
            "a rate limit must wait before the next normal poll"
        );
    }

    /// A 403 starts the bounded recovery instead of handing back at once.
    #[test]
    fn a_fatal_normal_status_starts_the_bounded_recovery() {
        let shared = shared_for_test();
        let mut state = BreakState::default();

        state.on_error(
            &shared,
            Error::Status {
                status: 403,
                message: "gone".to_string(),
            },
            Instant::now(),
        );

        assert!(state.normal_recovery.is_some());
        assert!(fatal_reason(&shared).is_none());
        assert!(!shared.stop.load(Ordering::Relaxed));
        state.cancel_pending();
    }

    /// An upstream that returns the same window forever is not healthy: mpv
    /// plays out the synthetic window and waits. A retry backoff in progress is
    /// not that freeze, so the check must wait for it.
    #[test]
    fn a_frozen_upstream_hands_back_but_a_retry_wait_does_not() {
        let shared = shared_for_test();
        append(&shared, Source::Normal, &parsed(PLAYLIST));
        let mut state = BreakState::default();
        let now = Instant::now();
        state.last_progress = Some(now - state.progress_after - Duration::from_secs(1));
        state.normal_retry_at = Some(now + Duration::from_secs(5));

        state.check_progress(&shared, now);
        assert!(
            fatal_reason(&shared).is_none(),
            "a paused retry was reported as a frozen stream"
        );

        state.normal_retry_at = None;
        state.check_progress(&shared, now);

        assert!(
            fatal_reason(&shared).is_some_and(|reason| reason.contains("stopped advancing")),
            "a playlist that stopped advancing kept the viewer waiting"
        );
        assert!(shared.stop.load(Ordering::Relaxed));
    }

    /// Startup has no segments yet and must not be mistaken for a freeze.
    #[test]
    fn an_empty_window_is_not_a_frozen_upstream() {
        let shared = shared_for_test();
        let mut state = BreakState::default();
        let now = Instant::now();
        state.last_progress = Some(now - state.progress_after - Duration::from_secs(1));

        state.check_progress(&shared, now);

        assert!(fatal_reason(&shared).is_none());
        assert!(!shared.stop.load(Ordering::Relaxed));
    }

    /// A viewer on the low-quality preview must keep watching it while the app
    /// retries the full-quality session, instead of losing the clean picture.
    #[test]
    fn a_failed_preview_upgrade_keeps_the_clean_picture_and_retries() {
        let shared = shared_for_test();
        set_status(&shared, |status| status.preview = true);
        let mut state = BreakState {
            in_break: true,
            clean: Some(preview_session()),
            clean_playing: true,
            ..Default::default()
        };
        state.pending = Some(upgrade_result(
            Err(Error::Upstream("no full quality yet".to_string())),
            state.resolve_generation,
        ));

        state.apply_pending(&shared, Instant::now());

        assert!(state.clean.is_some(), "the preview session was dropped");
        assert!(status_of(&shared).preview);
        assert!(state.upgrade_at.is_some(), "the upgrade was not retried");
        assert!(fatal_reason(&shared).is_none());
    }

    #[test]
    fn a_late_normal_stream_keeps_the_backup_until_it_can_continue() {
        let shared = shared_for_test();
        let mut state = BreakState {
            in_break: true,
            clean: Some(preview_session()),
            clean_playing: true,
            ..Default::default()
        };
        let now = Instant::now();
        let mut backup = clean_media();
        backup.segments[0].program_date_time = Some(100.0);
        append(&shared, Source::Clean, &backup);
        let mut normal = parsed(PLAYLIST);
        normal.segments[0].program_date_time = Some(98.0);
        normal.segments[1].program_date_time = Some(100.0);
        state.apply_normal_media(&shared, normal.clone(), now);
        assert!(state.in_break && state.clean.is_some());

        backup.media_sequence += 1;
        backup.segments[0].program_date_time = Some(102.0);
        state.clean_fetch = Some(clean_fetch(&state, Ok(backup)));
        state.apply_clean_playlist(&shared, now);
        assert_eq!(status_of(&shared).segments, 2);

        normal.media_sequence += 2;
        normal.segments[0].program_date_time = Some(102.0);
        normal.segments[1].program_date_time = Some(104.0);
        state.apply_normal_media(&shared, normal, now);
        assert!(!state.in_break && state.clean.is_none());
        assert_eq!(status_of(&shared).segments, 3);
    }

    /// A clean list that answers after the break has ended belongs to a replaced
    /// session. Splicing it would put clean segments into normal playback.
    #[test]
    fn a_late_clean_playlist_cannot_splice_after_the_break() {
        let shared = shared_for_test();
        let mut state = BreakState::default();
        state.clean_fetch = Some(clean_fetch(&state, Ok(clean_media())));
        state.playlist_generation = state.playlist_generation.wrapping_add(1);

        state.apply_clean_playlist(&shared, Instant::now());

        assert!(state.clean.is_none());
        assert!(
            !shared.has_segments(),
            "a stale clean playlist reached playback"
        );
    }

    /// A 429 on the clean list pauses the fetch but keeps the session, so the
    /// viewer stays on the clean picture instead of dropping into the ad.
    #[test]
    fn a_rate_limited_clean_list_keeps_the_session_playing() {
        let shared = shared_for_test();
        set_status(&shared, |status| status.preview = true);
        let mut state = BreakState {
            in_break: true,
            clean: Some(preview_session()),
            clean_playing: true,
            ..Default::default()
        };
        state.clean_fetch = Some(clean_fetch(
            &state,
            Err(Error::Status {
                status: 429,
                message: "slow down".to_string(),
            }),
        ));

        state.apply_clean_playlist(&shared, Instant::now());

        assert!(state.clean.is_some(), "a 429 dropped the clean session");
        assert!(status_of(&shared).preview);
        assert!(state.retry_at.is_some());
    }
}
