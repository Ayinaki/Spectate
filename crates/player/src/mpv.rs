use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::protocol::{Command, Event, parse_line};
use crate::{BackendStats, Result, SeekableRange, Url, VideoBackend};

/// A brand-purple speaker with an X, drawn as ASS vectors so it does not need
/// an emoji font. The ASS colour is #9146FF in BGR; keep it in step with the
/// app's BRAND.
const MUTED_ICON: &str = r#"{\an9\p1\c&HFF4691&\bord2\3c&H000000&\shad0}m 2 12 l 10 12 l 20 4 l 20 32 l 10 24 l 2 24 m 35 22 l 27 30 l 23 26 l 31 18 l 23 10 l 27 6 l 35 14 l 43 6 l 47 10 l 39 18 l 47 26 l 43 30"#;

/// The control client only sends commands and drains their replies. Without
/// this, every global event mpv broadcasts (file-loaded, end-file, ...) queues
/// a line nobody reads and the pipe eventually fills. Events keep arriving on
/// the observer connection.
const DISABLE_EVENTS: &str = "{\"command\":[\"disable_event\",\"all\"],\"request_id\":0}\n";

/// The reply id the startup `disable_event` used, before any command.
const DISABLE_REQUEST_ID: u64 = 0;

/// mpv log lines the player keeps in memory for a failure report.
const LOG_RING: usize = 50;

/// The event queue's capacity. A stalled poll would otherwise buffer every
/// `time-pos` tick and log line for as long as the stall lasts.
const EVENT_QUEUE: usize = 256;

/// How long `time-pos` may stand still before playback counts as lost. Live
/// segments arrive every couple of seconds and mpv reports `time-pos` several
/// times a second while it plays, so ten seconds of silence is a stalled
/// decoder or a dead pipe, not a slow one. It matches mpv's
/// `--network-timeout`: a shorter limit would race libavformat's own retry of
/// a dropped connection and churn the session on a transient stall.
const STALL_LIMIT_MS: u64 = 10_000;

/// How long a sent command may wait for its reply before the control pipe
/// counts as wedged. Property sets and `loadfile` answer at once; this is
/// slack for a screenshot on a busy decoder, not a normal reply time.
const REPLY_LIMIT_MS: u64 = 2_000;

/// The health clock's value when a pump has not reported that moment.
const NEVER: u64 = u64::MAX;

const OBSERVED: [(u64, &str); 18] = [
    (1, "pause"),
    (2, "volume"),
    (3, "width"),
    (4, "height"),
    (5, "video-codec"),
    (6, "estimated-vf-fps"),
    (7, "demuxer-cache-duration"),
    (8, "video-bitrate"),
    (9, "frame-drop-count"),
    (10, "decoder-frame-drop-count"),
    (11, "hwdec-current"),
    (12, "audio-codec-name"),
    (13, "time-pos"),
    (14, "duration"),
    (15, "speed"),
    // With --keep-open mpv holds the file and sends no end-file. This
    // property is how the app learns the live stream ended.
    (16, "eof-reached"),
    // The live window mpv can seek inside, once the playlist clock gives the
    // demuxer a timeline. A direct observe of `seekable-ranges` sends no data,
    // so the range comes out of this cache state's own array.
    (17, "demuxer-cache-state"),
    (18, "paused-for-cache"),
];

static NEXT_PIPE: AtomicU64 = AtomicU64::new(0);

pub fn default_pipe_name() -> String {
    let next = NEXT_PIPE.fetch_add(1, Ordering::Relaxed);
    format!("spectate-mpv-{}-{next}", std::process::id())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptionOptions {
    pub enabled: bool,
    pub position: u8,
    pub alignment: u8,
    pub size: u8,
}

impl Default for CaptionOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            position: 2,
            alignment: 1,
            size: 100,
        }
    }
}

impl CaptionOptions {
    fn properties(self) -> [(&'static str, String); 4] {
        let x = match self.alignment {
            0 => "left",
            2 => "right",
            _ => "center",
        };
        let y = match self.position {
            0 => "top",
            1 => "center",
            _ => "bottom",
        };
        let scale = f64::from(self.size.clamp(50, 200)) / 100.0;
        [
            ("sub-align-x", x.into()),
            ("sub-align-y", y.into()),
            ("sub-scale", scale.to_string()),
            (
                "sub-visibility",
                if self.enabled { "yes" } else { "no" }.into(),
            ),
        ]
    }
}

#[derive(Debug, Clone)]
pub struct MpvOptions {
    pub executable: PathBuf,
    pub wid: Option<u64>,
    pub pipe_name: String,
    pub audio: bool,
    pub video: bool,
    pub hardware_decode: bool,
    pub captions: CaptionOptions,
    /// The HLS segment a live load starts on, counted back from the newest
    /// one. The app maps its live delay choice to this number.
    pub live_start_index: i32,
    /// Forward buffer for the demuxer. The local proxy probe shrinks it so a
    /// seek back has to come from the proxy's window, not mpv's cache.
    pub demuxer_max_bytes: u64,
    /// mpv's `--msg-level`. `all=warn,ffmpeg=info` is the default: quiet
    /// enough for a long stream, while ffmpeg's own reload and HTTP lines
    /// still reach the failure ring. The `SPECTATE_MPV_LOG` environment
    /// variable widens it to `all=info` or `all=v` for a diagnostic run; any
    /// other value keeps the default.
    pub msg_level: String,
    /// The level mpv is asked to deliver as `log-message` events. It has to be
    /// requested explicitly: mpv's default is `no`, which is why the ring was
    /// empty at the first end of file.
    pub log_request: &'static str,
    /// Hold the last frame at the end of a file instead of unloading it.
    pub keep_open: bool,
}

impl MpvOptions {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            wid: None,
            pipe_name: default_pipe_name(),
            audio: true,
            video: true,
            hardware_decode: true,
            captions: CaptionOptions::default(),
            live_start_index: -3,
            demuxer_max_bytes: 64 * 1024 * 1024,
            msg_level: msg_level_from_env(),
            log_request: log_request_from_env(),
            keep_open: true,
        }
    }

    fn pipe_path(&self) -> String {
        format!(r"\\.\pipe\{}", self.pipe_name)
    }

    fn args(&self) -> Vec<String> {
        let mut args = vec![
            "--no-config".to_string(),
            "--title=Spectate".to_string(),
            "--no-border".to_string(),
            "--no-osc".to_string(),
            // The app owns the embedded host size. Let mpv letterbox inside
            // it instead of trying to lock the host to the video aspect.
            "--keepaspect-window=no".to_string(),
            "--auto-window-resize=no".to_string(),
            "--no-input-default-bindings".to_string(),
            "--focus-on=never".to_string(),
            "--idle=yes".to_string(),
            "--cache=yes".to_string(),
            "--sub-ass-override=strip".to_string(),
            // Select an available track even if the stream has no default.
            "--subs-fallback=yes".to_string(),
            format!("--demuxer-max-bytes={}", self.demuxer_max_bytes),
            "--network-timeout=10".to_string(),
            // One dropped connection from the local proxy must not end the
            // session, so libavformat retries it instead of failing the open.
            "--stream-lavf-o=reconnect=1,reconnect_streamed=1".to_string(),
            // An HLS load starts at the segment the app picks and plays
            // forward. Three segments in leaves one segment of runway beyond
            // the demuxer's own delay at Twitch's 2 s segment length, so the
            // next segment is read before playback reaches the end of the
            // playlist. A finished playlist ignores this option.
            format!(
                "--demuxer-lavf-o=live_start_index={}",
                self.live_start_index
            ),
            format!("--msg-level={}", self.msg_level),
            "--osd-level=1".to_string(),
            "--osd-align-x=right".to_string(),
            "--osd-align-y=top".to_string(),
            "--osd-margin-x=24".to_string(),
            "--osd-margin-y=24".to_string(),
            format!(
                "--hwdec={}",
                if self.hardware_decode {
                    "auto-safe"
                } else {
                    "no"
                }
            ),
            format!("--input-ipc-server={}", self.pipe_path()),
        ];

        for (name, value) in self.captions.properties() {
            args.push(format!("--{name}={value}"));
        }

        // A file that ends should leave its last frame on screen. With the
        // default keep-open=no mpv unloads at eof, tears down its video output,
        // and the host shows its own background until the next session paints,
        // which is the gray flash on a live reconnect.
        args.push(format!(
            "--keep-open={}",
            if self.keep_open { "yes" } else { "no" }
        ));
        if self.keep_open {
            args.push("--keep-open-pause=yes".to_string());
        }

        if let Some(wid) = self.wid {
            args.push(format!("--wid={wid}"));
        }
        if !self.video {
            args.push("--vo=null".to_string());
        }
        if !self.audio {
            args.push("--ao=null".to_string());
        }

        args
    }
}

pub struct Mpv {
    child: Child,
    commands: Sender<Command>,
    events: Receiver<Event>,
    stats: Arc<Mutex<BackendStats>>,
    log: Arc<Mutex<VecDeque<String>>>,
    health: Arc<Health>,
}

/// Liveness of the two mpv pipes, written by their threads and read by the app
/// poll. Every field is atomic, so neither side waits on the other.
struct Health {
    /// The player's start. Stamps are milliseconds from here, so the probe
    /// compares plain integers.
    origin: Instant,
    observer_alive: AtomicBool,
    control_alive: AtomicBool,
    /// Last event of any kind.
    event_ms: AtomicU64,
    /// Last `time-pos` change.
    progress_ms: AtomicU64,
    /// Send time of a command still waiting for its reply.
    pending_ms: AtomicU64,
    paused: AtomicBool,
}

impl Health {
    /// Both pumps start alive: the pipes are connected before the app can see
    /// the player, and each pump clears its flag on the way out.
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            observer_alive: AtomicBool::new(true),
            control_alive: AtomicBool::new(true),
            event_ms: AtomicU64::new(NEVER),
            progress_ms: AtomicU64::new(NEVER),
            pending_ms: AtomicU64::new(NEVER),
            paused: AtomicBool::new(false),
        }
    }

    fn now_ms(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    fn on_event(&self, event: &Event) {
        let now = self.now_ms();
        self.event_ms.store(now, Ordering::Relaxed);
        let Event::PropertyChange { name, value } = event else {
            return;
        };
        match name.as_str() {
            "time-pos" => self.progress_ms.store(now, Ordering::Relaxed),
            "pause" => self
                .paused
                .store(value.as_bool() == Some(true), Ordering::Relaxed),
            _ => {}
        }
    }

    fn command_sent(&self) {
        self.pending_ms.store(self.now_ms(), Ordering::Relaxed);
    }

    fn reply_read(&self) {
        self.pending_ms.store(NEVER, Ordering::Relaxed);
    }

    fn report(&self) -> Report {
        Report {
            observer_alive: self.observer_alive.load(Ordering::Relaxed),
            control_alive: self.control_alive.load(Ordering::Relaxed),
            paused: self.paused.load(Ordering::Relaxed),
            event_ms: self.event_ms.load(Ordering::Relaxed),
            progress_ms: self.progress_ms.load(Ordering::Relaxed),
            pending_ms: self.pending_ms.load(Ordering::Relaxed),
        }
    }

    fn is_live(&self) -> bool {
        report_is_live(self.report(), self.now_ms())
    }
}

/// One reading of the health state, so the rule below is a plain function of
/// its inputs and a test can drive it with a synthetic clock.
#[derive(Debug, Clone, Copy)]
struct Report {
    observer_alive: bool,
    control_alive: bool,
    paused: bool,
    event_ms: u64,
    progress_ms: u64,
    pending_ms: u64,
}

/// Whether a reported moment is older than its allowance. `NEVER` is not
/// stale: the pump has not had anything to report yet.
fn stale(at_ms: u64, now_ms: u64, limit_ms: u64) -> bool {
    at_ms != NEVER && now_ms.saturating_sub(at_ms) > limit_ms
}

/// Whether both pumps are alive and the picture is moving. A paused player
/// stops `time-pos` on purpose, so only its pipes have to answer. Before the
/// first `time-pos`, an event is the proof the pipe is moving; a load that
/// never finishes belongs to the app's load watchdog.
fn report_is_live(report: Report, now_ms: u64) -> bool {
    if !report.observer_alive || !report.control_alive {
        return false;
    }
    if stale(report.pending_ms, now_ms, REPLY_LIMIT_MS) {
        return false;
    }
    if report.paused {
        return true;
    }
    let last = if report.progress_ms == NEVER {
        report.event_ms
    } else {
        report.progress_ms
    };
    !stale(last, now_ms, STALL_LIMIT_MS)
}

impl Mpv {
    pub fn spawn(options: MpvOptions) -> Result<Self> {
        Self::spawn_cancellable(options, Arc::new(AtomicBool::new(false)))
    }

    /// Start mpv, but let the caller abandon a startup that is no longer
    /// wanted. Cancellation is checked before the process spawn, after it, and
    /// on every pipe-connect attempt; the child is killed and reaped on the
    /// way out.
    pub fn spawn_cancellable(options: MpvOptions, cancel: Arc<AtomicBool>) -> Result<Self> {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }

        let mut child = ProcessCommand::new(&options.executable)
            .args(options.args())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(Error::Spawn)?;

        if cancel.load(Ordering::Relaxed) {
            stop_child(&mut child);
            return Err(Error::Cancelled);
        }

        let pipe_path = options.pipe_path();

        // Two clients on the same pipe: one subscribes and only reads events,
        // the other only writes commands and reads their replies. Sharing one
        // handle between a blocked reader and a writer wedges this pipe on
        // Windows, which is what froze playback.
        let observer = match connect(&pipe_path, Duration::from_secs(5), &cancel) {
            Ok(file) => file,
            Err(err) => {
                stop_child(&mut child);
                return Err(err);
            }
        };
        let mut observer = BufReader::new(observer);
        let mut observes = String::new();
        for (id, name) in OBSERVED {
            observes.push_str(&Command::ObserveProperty { id, name }.to_line());
        }
        observes.push_str(&Command::RequestLogMessages(options.log_request).to_line());
        if let Err(err) = observer
            .get_mut()
            .write_all(observes.as_bytes())
            .and_then(|_| observer.get_mut().flush())
        {
            stop_child(&mut child);
            return Err(Error::Io(err));
        }

        let (tx, events) = mpsc::sync_channel(EVENT_QUEUE);
        let stats = Arc::new(Mutex::new(BackendStats::default()));
        let log = Arc::new(Mutex::new(VecDeque::with_capacity(LOG_RING)));
        let health = Arc::new(Health::new());

        let thread_stats = stats.clone();
        let thread_log = Arc::clone(&log);
        let thread_health = Arc::clone(&health);
        std::thread::spawn(move || {
            observe(observer, &tx, &thread_stats, &thread_log, &thread_health);
        });

        let mut command_pipe = match connect(&pipe_path, Duration::from_secs(5), &cancel) {
            Ok(file) => file,
            Err(err) => {
                stop_child(&mut child);
                return Err(err);
            }
        };
        if let Err(err) = command_pipe
            .write_all(DISABLE_EVENTS.as_bytes())
            .and_then(|_| command_pipe.flush())
        {
            stop_child(&mut child);
            return Err(Error::Io(err));
        }
        let (command_tx, command_rx) = mpsc::channel::<Command>();
        let control_health = Arc::clone(&health);
        if let Err(err) = std::thread::Builder::new()
            .name("mpv-control".to_string())
            .spawn(move || {
                let mut pipe = BufReader::new(command_pipe);
                control(&mut pipe, &command_rx, &control_health);
            })
        {
            stop_child(&mut child);
            return Err(Error::Spawn(err));
        }

        Ok(Self {
            child,
            commands: command_tx,
            events,
            stats,
            log,
            health,
        })
    }

    /// Wait for mpv's first `file-loaded`. The events that arrived before it
    /// come back too, so a probe keeps the `end-file` that explains a load
    /// that never happened.
    pub fn wait_for_file_loaded(&self, timeout: Duration) -> (Vec<Event>, bool) {
        wait_for_loaded(&self.events, timeout)
    }

    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// The mpv log lines the player kept, oldest first, at most `LOG_RING`.
    /// The app writes these when a live session ends where mpv reported eof
    /// but the proxy was still serving segments.
    pub fn recent_log(&self) -> Vec<String> {
        self.log
            .lock()
            .map(|ring| ring.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Whether the mpv process is still alive. A crashed player never sends
    /// `end-file`, so the app polls this instead of waiting for an event.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Whether both mpv pipes are moving and the picture is advancing. A live
    /// process can outlive its pipes: with `--keep-open` mpv holds the last
    /// frame and sends nothing, so without this probe the app would keep
    /// reporting Live over a frozen stream.
    pub fn is_healthy(&self) -> bool {
        self.health.is_live()
    }

    /// Write the frame mpv is showing to a PNG. mpv captures and writes the
    /// file before it answers, so the file is complete once this returns; the
    /// app paints it to hold the picture across a reconnect that replaces mpv.
    pub fn screenshot_to_file(&mut self, path: &Path) -> Result<()> {
        self.send(&Command::ScreenshotToFile(
            path.to_string_lossy().into_owned(),
        ))
    }

    /// Show or clear the brand-purple muted speaker icon in the video's top right.
    pub fn set_muted_icon(&mut self, visible: bool) -> Result<()> {
        let (format, data) = if visible {
            ("ass-events", MUTED_ICON)
        } else {
            ("none", "")
        };
        self.send(&Command::OsdOverlay {
            id: 1,
            format,
            data,
        })
    }

    pub fn set_captions(&mut self, captions: CaptionOptions) -> Result<()> {
        for (name, value) in captions.properties() {
            self.send(&Command::SetCaptionProperty(name, value))?;
        }
        Ok(())
    }

    fn send(&mut self, command: &Command) -> Result<()> {
        self.commands
            .send(command.clone())
            .map_err(|_| Error::WriterClosed)
    }
}

impl VideoBackend for Mpv {
    fn load(&mut self, url: &Url, start_paused: bool) -> Result<()> {
        self.send(&Command::LoadFile(url.to_string()))?;
        self.send(&Command::SetPaused(start_paused))?;
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) -> Result<()> {
        self.send(&Command::SetPaused(paused))
    }

    fn set_volume(&mut self, volume: f32) -> Result<()> {
        self.send(&Command::SetVolume(volume))
    }

    fn set_speed(&mut self, speed: f64) -> Result<()> {
        self.send(&Command::SetSpeed(speed))
    }

    fn set_hardware_decode(&mut self, enabled: bool) -> Result<()> {
        self.send(&Command::SetHardwareDecode(enabled))
    }

    fn set_audio_only(&mut self, audio_only: bool) -> Result<()> {
        self.send(&Command::SetAudioOnly(audio_only))
    }

    fn seek(&mut self, seconds: f64) -> Result<()> {
        self.send(&Command::Seek(seconds))
    }

    /// Step back inside the loaded playlist, used by the live proxy window.
    fn seek_relative(&mut self, seconds: f64) -> Result<()> {
        self.send(&Command::SeekRelative(seconds))
    }

    fn stop(&mut self) -> Result<()> {
        self.send(&Command::Stop)
    }

    fn stats(&self) -> BackendStats {
        self.stats
            .lock()
            .map(|stats| stats.clone())
            .unwrap_or_default()
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        // Do not write `quit` here: a stopped mpv can leave its control pipe
        // unread, and the write would never complete. Terminating the child is
        // bounded and releases its window and audio immediately.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn connect(path: &str, timeout: Duration, cancel: &AtomicBool) -> Result<File> {
    let deadline = Instant::now() + timeout;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        match OpenOptions::new().read(true).write(true).open(path) {
            Ok(file) => return Ok(file),
            Err(err) => {
                if Instant::now() >= deadline {
                    tracing::warn!(error = %err, "mpv control pipe did not open");
                    return Err(Error::PipeTimeout);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Wait for the first `file-loaded` on a player's event queue. Everything
/// drained on the way is returned with the flag, in the order mpv sent it.
fn wait_for_loaded(events: &Receiver<Event>, timeout: Duration) -> (Vec<Event>, bool) {
    let deadline = Instant::now() + timeout;
    let mut drained = Vec::new();

    while Instant::now() < deadline {
        match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(event) => {
                let loaded = matches!(event, Event::FileLoaded);
                drained.push(event);
                if loaded {
                    return (drained, true);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return (drained, false),
        }
    }

    (drained, false)
}

/// The observer pump: one line at a time into the event queue. Every event
/// stamps the health clock and `time-pos` stamps progress. Any end of the pipe
/// clears the alive flag, so the app can tell a quiet player from a dead one.
fn observe<R: BufRead>(
    reader: R,
    tx: &SyncSender<Event>,
    stats: &Mutex<BackendStats>,
    log: &Mutex<VecDeque<String>>,
    health: &Health,
) {
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        let Some(event) = parse_line(&line) else {
            continue;
        };
        record(stats, log, &event);
        health.on_event(&event);
        if !send_event(tx, event) {
            break;
        }
    }
    health.observer_alive.store(false, Ordering::Relaxed);
}

/// Push one mpv event. Property changes and log lines are the bulk of a stalled
/// queue and the next poll replaces them, so a full queue drops them. Every
/// other event waits for room, because `file-loaded` and `end-file` are what
/// tell a load probe what happened. False means the receiver is gone.
fn send_event(tx: &SyncSender<Event>, event: Event) -> bool {
    match event {
        Event::PropertyChange { .. } | Event::LogMessage { .. } => {
            !matches!(tx.try_send(event), Err(TrySendError::Disconnected(_)))
        }
        event => tx.send(event).is_ok(),
    }
}

/// The control connection is one pipe that both takes commands and answers
/// them. `BufReader<File>` reads lines but does not write, so the pump works
/// over this pair of operations instead.
trait ControlPipe: BufRead {
    fn send_line(&mut self, line: &str) -> std::io::Result<()>;
    fn flush_commands(&mut self) -> std::io::Result<()>;
}

impl<T: Read + Write> ControlPipe for BufReader<T> {
    fn send_line(&mut self, line: &str) -> std::io::Result<()> {
        self.get_mut().write_all(line.as_bytes())
    }

    fn flush_commands(&mut self) -> std::io::Result<()> {
        self.get_mut().flush()
    }
}

/// The control pump: write one command, wait for its reply, repeat. The send
/// time stays stamped until the reply line arrives, so a read that never
/// returns shows up as an outstanding command in the health probe.
fn control<P: ControlPipe>(pipe: &mut P, commands: &Receiver<Command>, health: &Health) {
    // The startup `disable_event` is already on the pipe. Its reply arrives
    // first, so consuming it here keeps every later reply matched to the
    // command that asked for it.
    match read_reply(pipe, DISABLE_REQUEST_ID) {
        Some(reply) => report_reply("disable_event", DISABLE_REQUEST_ID, reply),
        None => {
            health.control_alive.store(false, Ordering::Relaxed);
            return;
        }
    }

    let mut request_id = DISABLE_REQUEST_ID;
    for command in commands {
        request_id = request_id.wrapping_add(1);
        if pipe
            .send_line(&command.to_line_with_id(request_id))
            .is_err()
            || pipe.flush_commands().is_err()
        {
            break;
        }
        health.command_sent();
        match read_reply(pipe, request_id) {
            Some(reply) => {
                health.reply_read();
                report_reply(command.name(), request_id, reply);
            }
            None => break,
        }
    }
    health.control_alive.store(false, Ordering::Relaxed);
}

/// Read lines until the reply to `request_id`. mpv may interleave a global
/// event here; the observer connection already delivers those. `None` means
/// the pipe ended.
fn read_reply<P: ControlPipe>(
    pipe: &mut P,
    request_id: u64,
) -> Option<std::result::Result<(), String>> {
    loop {
        let mut line = String::new();
        match pipe.read_line(&mut line) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
        if let Some(reply) = reply_for(&line, request_id) {
            return Some(reply);
        }
    }
}

/// Whether one line answers `request_id`, and whether mpv accepted it. A reply
/// without an id still answers the only command in flight.
fn reply_for(line: &str, request_id: u64) -> Option<std::result::Result<(), String>> {
    let Event::Reply {
        request_id: id,
        error,
        ..
    } = parse_line(line)?
    else {
        return None;
    };
    if id.is_some_and(|id| id != request_id) {
        return None;
    }

    Some(if error == "success" {
        Ok(())
    } else {
        Err(error)
    })
}

/// A rejected command used to look successful. The reply text and the command
/// that caused it belong in the log.
fn report_reply(command: &str, request_id: u64, reply: std::result::Result<(), String>) {
    if let Err(error) = reply {
        tracing::warn!(
            command,
            request_id,
            error = %error,
            "mpv rejected a command"
        );
    }
}

/// The `--msg-level` value the environment asks for. Only the variable's
/// value matters; anything unrecognised keeps the quiet default.
fn msg_level_from_env() -> String {
    msg_level_for(std::env::var("SPECTATE_MPV_LOG").ok().as_deref())
}

fn msg_level_for(value: Option<&str>) -> String {
    match value.map(str::trim) {
        Some("info") => "all=info".to_string(),
        Some("v" | "verbose") => "all=v".to_string(),
        _ => "all=warn,ffmpeg=info".to_string(),
    }
}

/// The level to request from mpv. `info` covers the default message level and
/// the widened one; a verbose run needs `v` or its own lines are filtered out
/// of the events even though mpv generated them.
fn log_request_from_env() -> &'static str {
    log_request_for(std::env::var("SPECTATE_MPV_LOG").ok().as_deref())
}

fn log_request_for(value: Option<&str>) -> &'static str {
    match value.map(str::trim) {
        Some("v" | "verbose") => "v",
        _ => "info",
    }
}

/// One observer line: property changes update the stats, mpv's own messages go
/// to the failure ring, and the app gets the event either way.
fn record(stats: &Mutex<BackendStats>, log: &Mutex<VecDeque<String>>, event: &Event) {
    apply_event(stats, event);
    if let Event::LogMessage {
        prefix,
        level,
        text,
    } = event
    {
        push_log(log, format!("{level} {prefix}: {}", one_line(text)));
    }
}

/// mpv's message text ends with a newline and can hold several lines. The log
/// writes one line per entry, so a break inside a message would split it and
/// the lines after it would lose their fields.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Keep the newest log line in a fixed-size ring. The event reader must never
/// stall on this buffer, so a contended lock drops the line instead of
/// waiting; the pipe is the only thing that has to keep moving.
fn push_log(ring: &Mutex<VecDeque<String>>, line: String) {
    let Ok(mut ring) = ring.try_lock() else {
        return;
    };
    if ring.len() == LOG_RING {
        ring.pop_front();
    }
    ring.push_back(line);
}

fn apply_event(stats: &Mutex<BackendStats>, event: &Event) {
    let Event::PropertyChange { name, value } = event else {
        return;
    };
    let Ok(mut stats) = stats.lock() else {
        return;
    };

    match name.as_str() {
        "pause" => stats.paused = value.as_bool(),
        "paused-for-cache" => {
            if let Some(paused) = value.as_bool()
                && paused != stats.paused_for_cache
            {
                stats.paused_for_cache = paused;
                tracing::info!(
                    paused_for_cache = paused,
                    time_seconds = stats.time_pos,
                    cache_seconds = stats.cache_duration,
                    "mpv buffering state changed"
                );
            }
        }
        "volume" => stats.volume = finite_f32(value),
        "width" => stats.width = as_u32(value),
        "height" => stats.height = as_u32(value),
        "video-codec" => stats.video_codec = value.as_str().map(str::to_owned),
        "audio-codec-name" => stats.audio_codec = value.as_str().map(str::to_owned),
        "estimated-vf-fps" => stats.fps = finite_f32(value),
        "demuxer-cache-duration" => stats.cache_duration = value.as_f64(),
        "video-bitrate" => {
            stats.video_bitrate_kbps = value.as_f64().map(|bits| bits / 1000.0);
        }
        "frame-drop-count" => stats.dropped_frames = value.as_u64(),
        "decoder-frame-drop-count" => stats.decoder_dropped_frames = value.as_u64(),
        "hwdec-current" => stats.hwdec = value.as_str().map(str::to_owned),
        "time-pos" => stats.time_pos = value.as_f64(),
        "duration" => stats.duration = value.as_f64(),
        "speed" => stats.speed = value.as_f64(),
        "demuxer-cache-state" => stats.seekable = cache_seekable_range(value),
        _ => {}
    }
}

/// The seekable range inside one `demuxer-cache-state` snapshot. Only the
/// ranges are kept: the rest of the cache state changes on every tick and
/// nothing else in the app reads it.
fn cache_seekable_range(state: &Value) -> Option<SeekableRange> {
    seekable_range(state.get("seekable-ranges")?)
}

/// The last range in mpv's `seekable-ranges` list. A live playlist reports
/// one range for the segments it still lists, and a VOD can list more; the
/// newest is the one a playhead can move inside.
fn seekable_range(value: &Value) -> Option<SeekableRange> {
    value.as_array()?.iter().rev().find_map(|range| {
        let start = range.get("start")?.as_f64()?;
        let end = range.get("end")?.as_f64()?;
        (start.is_finite() && end.is_finite() && end > start)
            .then_some(SeekableRange { start, end })
    })
}

fn as_u32(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|value| u32::try_from(value).ok())
}

/// A numeric property that is not finite, or too large for the stats field,
/// is a bad reading rather than a value. Drop it instead of showing an
/// infinity or a NaN in the stats line.
fn finite_f32(value: &Value) -> Option<f32> {
    value
        .as_f64()
        .map(|number| number as f32)
        .filter(|number| number.is_finite())
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not start mpv: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("mpv control pipe failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("mpv did not open its control pipe in time")]
    PipeTimeout,
    #[error("mpv control writer stopped")]
    WriterClosed,
    #[error("mpv startup was cancelled")]
    Cancelled,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::{MpvOptions, apply_event, as_u32};
    use crate::BackendStats;
    use crate::protocol::Event;

    #[test]
    fn the_default_message_level_is_a_warning_filter() {
        assert_eq!(super::msg_level_for(None), "all=warn,ffmpeg=info");
        assert_eq!(super::msg_level_for(Some("")), "all=warn,ffmpeg=info");
        assert_eq!(super::msg_level_for(Some(" info ")), "all=info");
        assert_eq!(super::msg_level_for(Some("v")), "all=v");
        assert_eq!(super::msg_level_for(Some("verbose")), "all=v");
        assert_eq!(super::msg_level_for(Some("debug")), "all=warn,ffmpeg=info");
    }

    #[test]
    fn mpv_is_asked_for_the_log_events_it_does_not_send_by_default() {
        assert_eq!(super::log_request_for(None), "info");
        assert_eq!(super::log_request_for(Some("info")), "info");
        assert_eq!(super::log_request_for(Some("v")), "v");
        assert_eq!(super::log_request_for(Some("verbose")), "v");

        let mut options = MpvOptions::new("mpv.exe");
        options.log_request = "info";
        let request: serde_json::Value = serde_json::from_str(
            &crate::protocol::Command::RequestLogMessages(options.log_request).to_line(),
        )
        .expect("valid mpv command");
        assert_eq!(request["command"][0], "request_log_messages");
        assert_eq!(request["command"][1], "info");
    }

    #[test]
    fn log_events_reach_the_ring_before_the_file_ends() {
        let stats = std::sync::Mutex::new(crate::BackendStats::default());
        let ring = std::sync::Mutex::new(std::collections::VecDeque::new());
        let lines = [
            r#"{"event":"log-message","prefix":"ffmpeg/demuxer","level":"warn","text":"hls: Failed to reload playlist 0\n"}"#,
            r#"{"event":"log-message","prefix":"ffmpeg","level":"error","text":"http: HTTP error 404 Not Found\nsecond line\n"}"#,
        ];
        for line in lines {
            let event = crate::protocol::parse_line(line).expect("a log event");
            super::record(&stats, &ring, &event);
        }
        let end = crate::protocol::parse_line(r#"{"event":"end-file","reason":"eof"}"#)
            .expect("an end-file event");
        super::record(&stats, &ring, &end);

        let ring = ring.lock().unwrap();
        assert_eq!(ring.len(), 2, "the ring kept what mpv said before the end");
        assert_eq!(
            ring.front().unwrap(),
            "warn ffmpeg/demuxer: hls: Failed to reload playlist 0"
        );
        assert!(
            ring.back().unwrap().ends_with("404 Not Found second line"),
            "a multi-line message stays on one log line"
        );
    }

    #[test]
    fn the_message_level_reaches_the_command_line() {
        let mut options = MpvOptions::new("mpv.exe");
        options.msg_level = "all=warn".to_string();
        assert!(options.args().contains(&"--msg-level=all=warn".to_string()));

        options.msg_level = "all=v".to_string();
        assert!(options.args().contains(&"--msg-level=all=v".to_string()));
    }

    #[test]
    fn the_log_ring_keeps_the_newest_lines() {
        let ring = std::sync::Mutex::new(std::collections::VecDeque::new());
        for index in 0..(super::LOG_RING + 10) {
            super::push_log(&ring, format!("line {index}"));
        }

        let ring = ring.lock().unwrap();
        assert_eq!(ring.len(), super::LOG_RING);
        assert_eq!(ring.front().unwrap(), "line 10");
        assert_eq!(ring.back().unwrap(), "line 59");
    }

    #[test]
    fn the_muted_icon_uses_the_brand_purple() {
        assert!(super::MUTED_ICON.contains(r"\c&HFF4691&"));
    }

    #[test]
    fn the_control_client_disables_event_broadcasts() {
        let line: serde_json::Value =
            serde_json::from_str(super::DISABLE_EVENTS.trim()).expect("valid mpv command");
        assert_eq!(line["command"][0], "disable_event");
        assert_eq!(line["command"][1], "all");
        assert_eq!(line["request_id"], super::DISABLE_REQUEST_ID);
    }

    #[test]
    fn captions_use_the_same_settings_at_startup_and_during_playback() {
        let mut options = MpvOptions::new("mpv");
        let args = options.args();
        for expected in [
            "--sub-visibility=no",
            "--sub-align-x=center",
            "--sub-align-y=bottom",
            "--sub-scale=1",
            "--sub-ass-override=strip",
            "--subs-fallback=yes",
        ] {
            assert!(args.iter().any(|arg| arg == expected));
        }

        options.captions = super::CaptionOptions {
            enabled: true,
            position: 0,
            alignment: 2,
            size: 125,
        };
        let args = options.args();
        for ((name, value), expected) in options
            .captions
            .properties()
            .into_iter()
            .zip(["right", "top", "1.25", "yes"])
        {
            assert!(args.contains(&format!("--{name}={expected}")));
            let command = crate::Command::SetCaptionProperty(name, value);
            let line: serde_json::Value = serde_json::from_str(&command.to_line()).unwrap();
            assert_eq!(line["command"], json!(["set_property", name, expected]));
        }
    }

    #[test]
    fn caption_settings_clamp_size_and_default_invalid_positions() {
        let mut captions = super::CaptionOptions {
            position: 255,
            alignment: 255,
            size: 0,
            ..Default::default()
        };
        let properties = captions.properties();
        assert_eq!(properties[0].1, "center");
        assert_eq!(properties[1].1, "bottom");
        assert_eq!(properties[2].1, "0.5");
        captions.size = 255;
        assert_eq!(captions.properties()[2].1, "2");
    }

    #[test]
    fn builds_embedding_arguments() {
        let mut options = MpvOptions::new("mpv.exe");
        options.wid = Some(1234);
        options.pipe_name = "spectate-test".to_string();

        let args = options.args();
        assert!(args.contains(&"--wid=1234".to_string()));
        assert!(args.contains(&"--title=Spectate".to_string()));
        assert!(args.contains(&r"--input-ipc-server=\\.\pipe\spectate-test".to_string()));
        assert!(args.contains(&"--no-input-default-bindings".to_string()));
        assert!(args.contains(&"--keepaspect-window=no".to_string()));
        assert!(args.contains(&"--auto-window-resize=no".to_string()));
        assert!(args.contains(&"--idle=yes".to_string()));
        assert!(args.contains(&"--hwdec=auto-safe".to_string()));
    }

    #[test]
    fn hardware_decoding_can_be_disabled() {
        let mut options = MpvOptions::new("mpv.exe");
        options.hardware_decode = false;

        assert!(options.args().contains(&"--hwdec=no".to_string()));
    }

    #[test]
    fn a_session_keeps_its_last_frame() {
        let mut options = MpvOptions::new("mpv.exe");
        let args = options.args();
        assert!(args.contains(&"--keep-open=yes".to_string()));
        assert!(args.contains(&"--keep-open-pause=yes".to_string()));

        options.keep_open = false;
        let args = options.args();
        assert!(args.contains(&"--keep-open=no".to_string()));
        assert!(!args.contains(&"--keep-open-pause=yes".to_string()));
    }

    #[test]
    fn a_dropped_connection_is_retried_not_fatal() {
        let options = MpvOptions::new("mpv.exe");
        let args = options.args();

        assert!(
            args.contains(&"--stream-lavf-o=reconnect=1,reconnect_streamed=1".to_string()),
            "one reset must be retried by libavformat"
        );
        assert!(args.contains(&"--network-timeout=10".to_string()));
    }

    #[test]
    fn a_live_load_keeps_a_segment_of_runway() {
        let options = MpvOptions::new("mpv.exe");
        let args = options.args();

        // A load on the margin itself leaves no runway: the demuxer's playable
        // end trails the playlist tail by about one segment, so the picture
        // waits there for the next segment. Three segments in is the Normal
        // margin plus that one segment.
        assert!(
            args.contains(&"--demuxer-lavf-o=live_start_index=-3".to_string()),
            "a live load must leave a segment of runway past the margin"
        );
        assert!(
            !args.contains(&"--demuxer-lavf-o=live_start_index=-2".to_string()),
            "a load on the margin itself leaves no runway"
        );
        // The stream layer keeps its reconnect options; this is a demuxer
        // option, so it must not replace that argument.
        assert!(args.contains(&"--stream-lavf-o=reconnect=1,reconnect_streamed=1".to_string()));
    }

    #[test]
    fn the_live_start_index_comes_from_the_option() {
        let mut options = MpvOptions::new("mpv.exe");
        options.live_start_index = -4;

        assert!(
            options
                .args()
                .contains(&"--demuxer-lavf-o=live_start_index=-4".to_string())
        );
    }

    #[test]
    fn the_screenshot_command_names_the_file_and_the_video_frame() {
        let command = crate::protocol::Command::ScreenshotToFile("hold.png".to_string());
        let line: serde_json::Value =
            serde_json::from_str(command.to_line().trim()).expect("valid mpv command");

        assert_eq!(line["command"][0], "screenshot-to-file");
        assert_eq!(line["command"][1], "hold.png");
        assert_eq!(line["command"][2], "video");
    }

    #[test]
    fn headless_arguments_disable_output() {
        let mut options = MpvOptions::new("mpv.exe");
        options.audio = false;
        options.video = false;

        let args = options.args();
        assert!(args.contains(&"--vo=null".to_string()));
        assert!(args.contains(&"--ao=null".to_string()));
    }

    #[test]
    fn pipe_names_are_unique() {
        assert_ne!(
            super::default_pipe_name(),
            super::default_pipe_name(),
            "two mpv instances need different pipes"
        );
    }

    #[test]
    fn speed_is_observed_as_property_fifteen() {
        assert_eq!(
            super::OBSERVED.iter().find(|(id, _)| *id == 15),
            Some(&(15, "speed"))
        );
    }

    #[test]
    fn the_end_of_a_kept_open_file_is_observed() {
        assert_eq!(
            super::OBSERVED.iter().find(|(id, _)| *id == 16),
            Some(&(16, "eof-reached")),
            "keep-open sends no end-file, so this property is the only eof signal"
        );
    }

    #[test]
    fn property_changes_update_stats() {
        let stats = std::sync::Mutex::new(BackendStats::default());

        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "width".to_string(),
                value: json!(1920),
            },
        );
        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "video-codec".to_string(),
                value: json!("avc1"),
            },
        );
        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "video-bitrate".to_string(),
                value: json!(6_000_000.0),
            },
        );
        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "frame-drop-count".to_string(),
                value: json!(2),
            },
        );
        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "time-pos".to_string(),
                value: json!(91.5),
            },
        );
        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "duration".to_string(),
                value: json!(19_911.0),
            },
        );
        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "speed".to_string(),
                value: json!(1.25),
            },
        );

        let stats = stats.lock().unwrap();
        assert_eq!(stats.width, Some(1920));
        assert_eq!(stats.video_codec.as_deref(), Some("avc1"));
        assert_eq!(stats.video_bitrate_kbps, Some(6000.0));
        assert_eq!(stats.dropped_frames, Some(2));
        assert_eq!(stats.time_pos, Some(91.5));
        assert_eq!(stats.duration, Some(19_911.0));
        assert_eq!(stats.speed, Some(1.25));
    }

    #[test]
    fn the_live_range_is_observed_through_the_cache_state() {
        assert_eq!(
            super::OBSERVED.iter().find(|(id, _)| *id == 17),
            Some(&(17, "demuxer-cache-state")),
            "a direct observe of seekable-ranges carries no data"
        );
    }

    #[test]
    fn an_observed_cache_state_lands_its_range_in_stats() {
        let stats = std::sync::Mutex::new(BackendStats::default());

        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "demuxer-cache-state".to_string(),
                value: json!({
                    "cache-end": 221.0,
                    "eof": false,
                    "seekable-ranges": [{"start": 40.0, "end": 220.0}]
                }),
            },
        );

        assert_eq!(
            stats.lock().unwrap().seekable,
            Some(crate::SeekableRange {
                start: 40.0,
                end: 220.0
            })
        );
    }

    #[test]
    fn a_cache_state_reply_yields_its_seekable_range() {
        assert_eq!(
            super::cache_seekable_range(&json!({
                "cache-end": 15.966667,
                "seekable-ranges": [{"start": 2.005334, "end": 15.966667}]
            })),
            Some(crate::SeekableRange {
                start: 2.005334,
                end: 15.966667
            })
        );
        // Without the array, or with an empty one, there is no range and the
        // app falls back to duration.
        assert_eq!(
            super::cache_seekable_range(&json!({"cache-end": 15.966667})),
            None
        );
        assert_eq!(
            super::cache_seekable_range(&json!({"seekable-ranges": []})),
            None
        );
        assert_eq!(super::cache_seekable_range(&json!(null)), None);
    }

    #[test]
    fn a_broken_seekable_range_is_no_range() {
        assert_eq!(super::seekable_range(&json!(null)), None);
        assert_eq!(super::seekable_range(&json!([])), None);
        assert_eq!(
            super::seekable_range(&json!([{"start": 90.0, "end": 90.0}])),
            None
        );
        assert_eq!(
            super::seekable_range(&json!([{"start": "a", "end": 5.0}])),
            None
        );
        // The newest range wins when a file lists more than one.
        assert_eq!(
            super::seekable_range(
                &json!([{"start": 0.0, "end": 10.0}, {"start": 10.0, "end": 40.0}])
            ),
            Some(crate::SeekableRange {
                start: 10.0,
                end: 40.0
            })
        );
    }

    #[test]
    fn converts_u32_without_wrapping() {
        assert_eq!(as_u32(&json!(1920)), Some(1920));
        assert_eq!(as_u32(&json!(-1)), None);
    }

    #[test]
    fn spawn_rejects_a_missing_executable() {
        let options = MpvOptions::new("definitely-not-mpv-here.exe");
        let err = super::Mpv::spawn(options).err().expect("spawn should fail");
        assert!(matches!(err, super::Error::Spawn(_)));
    }

    #[test]
    fn a_pre_cancelled_spawn_does_not_start_a_process() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let options = MpvOptions::new("definitely-not-mpv-here.exe");
        let err = super::Mpv::spawn_cancellable(options, cancel)
            .err()
            .expect("spawn should be cancelled");
        assert!(matches!(err, super::Error::Cancelled));
    }

    #[test]
    fn a_cancelled_connect_returns_promptly() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let path = format!(r"\\.\pipe\spectate-cancel-test-{}", std::process::id());
        let handle = std::thread::spawn(move || {
            super::connect(&path, std::time::Duration::from_secs(5), &worker_cancel)
        });

        std::thread::sleep(std::time::Duration::from_millis(80));
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);

        let result = handle.join().expect("connect thread should finish");
        assert!(matches!(result, Err(super::Error::Cancelled)));
    }

    /// A health reading with the picture moving and no command in flight.
    fn live_report(now_ms: u64) -> super::Report {
        super::Report {
            observer_alive: true,
            control_alive: true,
            paused: false,
            event_ms: now_ms,
            progress_ms: now_ms,
            pending_ms: super::NEVER,
        }
    }

    /// One poll tick is a quarter second, so a picture that last reported on
    /// the previous tick is still live; one millisecond past the limit is not.
    #[test]
    fn a_picture_that_stops_moving_goes_stale_after_ten_seconds() {
        let report = live_report(1_000);

        assert!(super::report_is_live(report, 1_000), "fresh");
        assert!(super::report_is_live(report, 1_250), "one tick old");
        assert!(super::report_is_live(report, 1_000 + super::STALL_LIMIT_MS));
        assert!(!super::report_is_live(
            report,
            1_001 + super::STALL_LIMIT_MS
        ));
    }

    #[test]
    fn a_paused_player_is_live_without_moving() {
        let mut report = live_report(1_000);
        report.paused = true;
        report.progress_ms = 0;

        assert!(super::report_is_live(report, 60_000));
    }

    #[test]
    fn a_command_with_no_reply_for_two_seconds_means_a_wedged_pipe() {
        let mut report = live_report(1_000);
        report.pending_ms = 1_000;

        assert!(super::report_is_live(report, 3_000));
        assert!(!super::report_is_live(report, 3_001));
    }

    #[test]
    fn a_dead_pump_is_never_live() {
        let mut report = live_report(1_000);
        report.observer_alive = false;
        assert!(!super::report_is_live(report, 1_000));

        let mut report = live_report(1_000);
        report.control_alive = false;
        assert!(!super::report_is_live(report, 1_000));
    }

    /// Run the observer pump over a synthetic pipe. The control flag starts
    /// alive, so the probe can only fail on what the observer reports.
    fn run_observer(lines: &[u8]) -> (super::Health, std::sync::mpsc::Receiver<Event>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(super::EVENT_QUEUE);
        let stats = std::sync::Mutex::new(BackendStats::default());
        let ring = std::sync::Mutex::new(std::collections::VecDeque::new());
        let health = super::Health::new();

        super::observe(
            std::io::Cursor::new(lines.to_vec()),
            &tx,
            &stats,
            &ring,
            &health,
        );
        (health, rx)
    }

    #[test]
    fn a_load_probe_returns_the_events_before_file_loaded() {
        let (tx, rx) = std::sync::mpsc::sync_channel(super::EVENT_QUEUE);
        tx.send(Event::EndFile {
            reason: "error".to_string(),
        })
        .expect("queued");
        tx.send(Event::FileLoaded).expect("queued");
        drop(tx);

        let (drained, loaded) = super::wait_for_loaded(&rx, Duration::from_secs(1));

        assert!(loaded);
        assert!(
            matches!(drained.as_slice(), [Event::EndFile { reason }, Event::FileLoaded] if reason == "error"),
            "the probe must return the end-file before the load: {drained:?}"
        );
    }

    #[test]
    fn a_full_queue_drops_a_property_change_but_keeps_the_end_of_file() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let property = || Event::PropertyChange {
            name: "time-pos".to_string(),
            value: json!(1.0),
        };
        assert!(super::send_event(&tx, property()), "the first event fits");
        assert!(
            super::send_event(&tx, property()),
            "a dropped event is not a dead queue"
        );

        // The end of the file waits for room instead of being dropped with it.
        let sender = std::thread::spawn(move || {
            super::send_event(
                &tx,
                Event::EndFile {
                    reason: "eof".to_string(),
                },
            )
        });
        assert!(matches!(rx.recv(), Ok(Event::PropertyChange { .. })));
        assert!(sender.join().expect("sender thread"));
        assert!(matches!(rx.recv(), Ok(Event::EndFile { .. })));
    }

    #[test]
    fn an_observer_that_reaches_eof_stops_reporting_live() {
        let (health, events) = run_observer(b"{\"event\":\"file-loaded\"}\n");

        assert!(matches!(events.try_recv(), Ok(Event::FileLoaded)));
        assert!(!health.report().observer_alive);
        assert!(!health.is_live());
    }

    #[test]
    fn an_observer_that_cannot_read_a_line_stops_reporting_live() {
        let (health, events) = run_observer(b"{\"event\":\"file-loaded\"}\n\xff\xfe\n");

        assert!(matches!(events.try_recv(), Ok(Event::FileLoaded)));
        assert!(
            !health.report().observer_alive,
            "a line that is not UTF-8 ends the pump"
        );
        assert!(!health.is_live());
    }

    /// One control pipe: it answers the first command, then refuses the next
    /// write. That is the shape of a pipe that closed between two commands.
    struct OneShotPipe {
        sent: usize,
        reply: std::io::Cursor<&'static [u8]>,
    }

    impl std::io::Read for OneShotPipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.reply.read(buf)
        }
    }

    impl std::io::BufRead for OneShotPipe {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            self.reply.fill_buf()
        }

        fn consume(&mut self, amount: usize) {
            self.reply.consume(amount);
        }
    }

    impl super::ControlPipe for OneShotPipe {
        fn send_line(&mut self, _line: &str) -> std::io::Result<()> {
            if self.sent == 1 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "the pipe closed",
                ));
            }
            self.sent += 1;
            Ok(())
        }

        fn flush_commands(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_control_pipe_that_refuses_a_write_stops_reporting_live() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(crate::Command::SetPaused(true)).expect("queued");
        tx.send(crate::Command::SetPaused(false)).expect("queued");
        let mut pipe = OneShotPipe {
            sent: 0,
            reply: std::io::Cursor::new(b"{\"error\":\"success\"}\n".as_slice()),
        };
        let health = super::Health::new();

        super::control(&mut pipe, &rx, &health);

        assert_eq!(pipe.sent, 1, "one write landed before the pipe failed");
        assert!(!health.report().control_alive);
        assert!(!health.is_live());
    }

    /// A control pipe with scripted replies that records what was written.
    struct ScriptedPipe {
        written: Vec<String>,
        replies: std::io::Cursor<Vec<u8>>,
    }

    impl ScriptedPipe {
        fn new(replies: &[u8]) -> Self {
            Self {
                written: Vec::new(),
                replies: std::io::Cursor::new(replies.to_vec()),
            }
        }
    }

    impl std::io::Read for ScriptedPipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.replies.read(buf)
        }
    }

    impl std::io::BufRead for ScriptedPipe {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            self.replies.fill_buf()
        }

        fn consume(&mut self, amount: usize) {
            self.replies.consume(amount);
        }
    }

    impl super::ControlPipe for ScriptedPipe {
        fn send_line(&mut self, line: &str) -> std::io::Result<()> {
            self.written.push(line.to_string());
            Ok(())
        }

        fn flush_commands(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_rejected_reply_is_matched_to_its_command() {
        assert_eq!(
            super::reply_for(r#"{"request_id":7,"error":"invalid parameter"}"#, 7),
            Some(Err("invalid parameter".to_string()))
        );
        assert_eq!(
            super::reply_for(r#"{"request_id":7,"error":"invalid parameter"}"#, 8),
            None,
            "another command's reply is not ours"
        );
        assert_eq!(
            super::reply_for(r#"{"request_id":7,"error":"success"}"#, 7),
            Some(Ok(()))
        );
    }

    #[test]
    fn the_disable_reply_is_consumed_before_the_first_command_reply() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(crate::Command::SetPaused(true)).expect("queued");
        drop(tx);
        let mut pipe = ScriptedPipe::new(
            b"{\"request_id\":0,\"error\":\"success\"}\n{\"request_id\":1,\"error\":\"invalid parameter\"}\n",
        );
        let health = super::Health::new();

        super::control(&mut pipe, &rx, &health);

        assert_eq!(pipe.written.len(), 1, "one command was queued");
        let written: serde_json::Value =
            serde_json::from_str(pipe.written[0].trim()).expect("a command line");
        assert_eq!(
            written["request_id"], 1,
            "the command id must follow the disable reply"
        );
        assert_eq!(written["command"][0], "set_property");
        assert!(!health.report().control_alive);
    }

    #[test]
    fn cache_pauses_are_independent_of_viewer_pause() {
        assert!(super::OBSERVED.contains(&(18, "paused-for-cache")));
        let stats = std::sync::Mutex::new(BackendStats::default());
        for (value, expected) in [
            (json!(false), false),
            (json!(true), true),
            (json!(null), true),
            (json!(false), false),
        ] {
            apply_event(
                &stats,
                &Event::PropertyChange {
                    name: "paused-for-cache".into(),
                    value,
                },
            );
            let stats = stats.lock().unwrap();
            assert_eq!(stats.paused_for_cache, expected);
            assert_eq!(stats.paused, None);
        }
    }

    #[test]
    fn a_property_too_large_for_the_stats_is_dropped() {
        let stats = std::sync::Mutex::new(BackendStats::default());

        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "volume".to_string(),
                value: json!(1e300),
            },
        );
        apply_event(
            &stats,
            &Event::PropertyChange {
                name: "estimated-vf-fps".to_string(),
                value: json!(-1e300),
            },
        );

        let stats = stats.lock().unwrap();
        assert_eq!(stats.volume, None, "an overflowing reading is not a volume");
        assert_eq!(
            stats.fps, None,
            "an overflowing reading is not a frame rate"
        );
    }
}
