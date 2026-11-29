use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::protocol::{Command, Event, parse_line};
use crate::{BackendStats, Result, Url, VideoBackend};

const OBSERVED: [(u64, &str); 7] = [
    (1, "pause"),
    (2, "volume"),
    (3, "width"),
    (4, "height"),
    (5, "video-codec"),
    (6, "estimated-vf-fps"),
    (7, "demuxer-cache-duration"),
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
}

impl MpvOptions {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            wid: None,
            pipe_name: default_pipe_name(),
            audio: true,
            video: true,
        }
    }

    fn pipe_path(&self) -> String {
        format!(r"\\.\pipe\{}", self.pipe_name)
    }

    fn args(&self) -> Vec<String> {
        let mut args = vec![
            "--no-config".to_string(),
            "--no-border".to_string(),
            "--no-osc".to_string(),
            "--no-input-default-bindings".to_string(),
            "--focus-on=never".to_string(),
            "--idle=yes".to_string(),
            "--cache=yes".to_string(),
            "--demuxer-max-bytes=64MiB".to_string(),
            "--network-timeout=10".to_string(),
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
    writer: File,
    events: Receiver<Event>,
    stats: Arc<Mutex<BackendStats>>,
}

impl Mpv {
    pub fn spawn(options: MpvOptions) -> Result<Self> {
        let mut child = ProcessCommand::new(&options.executable)
            .args(options.args())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(Error::Spawn)?;

        let pipe_path = options.pipe_path();
        let file = match connect(&pipe_path, Duration::from_secs(5)) {
            Ok(file) => file,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        };
        let reader = file.try_clone()?;
        let (tx, events) = mpsc::channel();
        let stats = Arc::new(Mutex::new(BackendStats::default()));

        let thread_stats = stats.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines() {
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

        let mut mpv = Self {
            child,
            writer: file,
            events,
            stats,
        };

        for (id, name) in OBSERVED {
            mpv.send(&Command::ObserveProperty { id, name })?;
        }

        Ok(mpv)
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

    fn send(&mut self, command: &Command) -> Result<()> {
        self.writer.write_all(command.to_line().as_bytes())?;
        self.writer.flush()?;
        Ok(())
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
        let _ = self.send(&Command::Quit);

        for _ in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn connect(path: &str, timeout: Duration) -> Result<File> {
    let deadline = Instant::now() + timeout;

    loop {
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
        "estimated-vf-fps" => stats.fps = value.as_f64().map(|value| value as f32),
        "demuxer-cache-duration" => stats.cache_duration = value.as_f64(),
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
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{MpvOptions, apply_event, as_u32};
    use crate::BackendStats;
    use crate::protocol::Event;

    #[test]
    fn builds_embedding_arguments() {
        let mut options = MpvOptions::new("mpv.exe");
        options.wid = Some(1234);
        options.pipe_name = "spectate-test".to_string();

        let args = options.args();
        assert!(args.contains(&"--wid=1234".to_string()));
        assert!(args.contains(&r"--input-ipc-server=\\.\pipe\spectate-test".to_string()));
        assert!(args.contains(&"--no-input-default-bindings".to_string()));
        assert!(args.contains(&"--idle=yes".to_string()));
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

        let stats = stats.lock().unwrap();
        assert_eq!(stats.width, Some(1920));
        assert_eq!(stats.video_codec.as_deref(), Some("avc1"));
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
}
