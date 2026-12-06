use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::protocol::{Command, Event, parse_line};
use crate::{BackendStats, Result, Url, VideoBackend};

/// A brand-purple speaker with an X, drawn as ASS vectors so it does not need
/// an emoji font. The ASS colour is #9146FF in BGR; keep it in step with the
/// app's BRAND.
const MUTED_ICON: &str = r#"{\an9\p1\c&HFF4691&\bord2\3c&H000000&\shad0}m 2 12 l 10 12 l 20 4 l 20 32 l 10 24 l 2 24 m 35 22 l 27 30 l 23 26 l 31 18 l 23 10 l 27 6 l 35 14 l 43 6 l 47 10 l 39 18 l 47 26 l 43 30"#;

/// The control client only sends commands and drains their replies. Without
/// this, every global event mpv broadcasts (file-loaded, end-file, ...) queues
/// a line nobody reads and the pipe eventually fills. Events keep arriving on
/// the observer connection.
const DISABLE_EVENTS: &str = "{\"command\":[\"disable_event\",\"all\"]}\n";

const OBSERVED: [(u64, &str); 15] = [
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
];

static NEXT_PIPE: AtomicU64 = AtomicU64::new(0);

pub fn default_pipe_name() -> String {
    let next = NEXT_PIPE.fetch_add(1, Ordering::Relaxed);
    format!("spectate-mpv-{}-{next}", std::process::id())
}

#[derive(Debug, Clone)]
pub struct MpvOptions {
    pub executable: PathBuf,
    pub wid: Option<u64>,
    pub pipe_name: String,
    pub audio: bool,
    pub video: bool,
    pub hardware_decode: bool,
    /// Forward buffer for the demuxer. The local proxy probe shrinks it so a
    /// seek back has to come from the proxy's window, not mpv's cache.
    pub demuxer_max_bytes: u64,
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
            demuxer_max_bytes: 64 * 1024 * 1024,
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
            format!("--demuxer-max-bytes={}", self.demuxer_max_bytes),
            "--network-timeout=10".to_string(),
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
        if let Err(err) = observer
            .get_mut()
            .write_all(observes.as_bytes())
            .and_then(|_| observer.get_mut().flush())
        {
            stop_child(&mut child);
            return Err(Error::Io(err));
        }

        let (tx, events) = mpsc::channel();
        let stats = Arc::new(Mutex::new(BackendStats::default()));

        let thread_stats = stats.clone();
        std::thread::spawn(move || {
            for line in observer.lines() {
                let Ok(line) = line else {
                    break;
                };
                let Some(event) = parse_line(&line) else {
                    continue;
                };
                apply_event(&thread_stats, &event);
                if tx.send(event).is_err() {
                    break;
                }
            }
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
        if let Err(err) = std::thread::Builder::new()
            .name("mpv-control".to_string())
            .spawn(move || {
                let mut pipe = BufReader::new(command_pipe);
                for command in command_rx {
                    if pipe
                        .get_mut()
                        .write_all(command.to_line().as_bytes())
                        .is_err()
                        || pipe.get_mut().flush().is_err()
                    {
                        break;
                    }
                    // Drain one line per command so mpv's reply buffer stays
                    // empty. mpv may interleave a global event here; it is
                    // already delivered on the observer connection.
                    let mut line = String::new();
                    match pipe.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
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
        })
    }

    /// Wait for mpv's first `file-loaded`. Other events stay in the queue's past.
    pub fn wait_for_file_loaded(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;

        while Instant::now() < deadline {
            match self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Event::FileLoaded) => return true,
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }

        false
    }

    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Whether the mpv process is still alive. A crashed player never sends
    /// `end-file`, so the app polls this instead of waiting for an event.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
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

fn apply_event(stats: &Mutex<BackendStats>, event: &Event) {
    let Event::PropertyChange { name, value } = event else {
        return;
    };
    let Ok(mut stats) = stats.lock() else {
        return;
    };

    match name.as_str() {
        "pause" => stats.paused = value.as_bool(),
        "volume" => stats.volume = value.as_f64().map(|value| value as f32),
        "width" => stats.width = as_u32(value),
        "height" => stats.height = as_u32(value),
        "video-codec" => stats.video_codec = value.as_str().map(str::to_owned),
        "audio-codec-name" => stats.audio_codec = value.as_str().map(str::to_owned),
        "estimated-vf-fps" => stats.fps = value.as_f64().map(|value| value as f32),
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
        _ => {}
    }
}

fn as_u32(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|value| u32::try_from(value).ok())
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
    use serde_json::json;

    use super::{MpvOptions, apply_event, as_u32};
    use crate::BackendStats;
    use crate::protocol::Event;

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
}
