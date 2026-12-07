use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing_subscriber::fmt::MakeWriter;

/// The log rotates past this size. A few MB holds weeks of playback starts and
/// is still small enough to attach to a support message.
const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;
/// The rotated file, replaced on every rotation. One previous file keeps the
/// lines from the build that ran before the current one.
const PREVIOUS_LOG: &str = "spectate.log.1";

/// The log file in the config directory, whether or not this run could open
/// it. The settings sheet names it so a support run knows where to look.
pub fn log_path() -> PathBuf {
    spectate_store::config_dir().join("spectate.log")
}

/// Starts file logging in the config directory. Returns the log path, or None
/// when the file could not be opened (the app still runs).
pub fn init() -> Option<PathBuf> {
    let dir = spectate_store::config_dir();
    let path = dir.join("spectate.log");

    let log = fs::create_dir_all(&dir).and_then(|()| RotatingFile::open(&path));

    let log = match log {
        Ok(log) => log,
        Err(err) => {
            eprintln!("spectate: logging disabled ({err})");
            return None;
        }
    };

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(LogFile {
            inner: Mutex::new(log),
        })
        .init();

    Some(path)
}

/// A panic in an event handler otherwise leaves a debug console line and
/// nothing in the log, and a release build has no console at all. Appending the
/// message and backtrace to the log names the failure the next time it is
/// reported.
pub fn install_panic_hook(log: Option<&Path>) {
    let log = log.map(Path::to_path_buf);

    std::panic::set_hook(Box::new(move |info| {
        let report = format!(
            "panic: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        let written = log
            .as_ref()
            .is_some_and(|path| append(path, &report).is_ok());
        if !written {
            eprintln!("{report}");
        }
    }));
}

/// Append one report to the live log. Kept separate from the tracing writer so
/// the hook does not depend on the subscriber being installed.
fn append(path: &Path, text: &str) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "\n{text}")
}

/// A log file that moves itself to `spectate.log.1` once it passes the cap.
///
/// Rotation runs before a record is appended, never by truncating, so the
/// startup lines that name the build always land in a file that starts empty.
struct RotatingFile {
    file: Option<fs::File>,
    path: PathBuf,
    previous: PathBuf,
    size: u64,
    /// A refused rename must not be retried on every record, or the log turns
    /// into a stream of rotation errors.
    rotation_failed: bool,
}

impl RotatingFile {
    fn open(path: &Path) -> io::Result<Self> {
        let mut log = Self {
            file: None,
            path: path.to_path_buf(),
            previous: path.with_file_name(PREVIOUS_LOG),
            size: 0,
            rotation_failed: false,
        };

        // A log left over the cap by the last session rotates first, so this
        // build's startup lines are not appended behind it.
        if fs::metadata(path).map_or(0, |meta| meta.len()) >= MAX_LOG_BYTES {
            log.rotate()?;
        }
        log.open_live()?;
        Ok(log)
    }

    fn open_live(&mut self) -> io::Result<()> {
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.size = file.metadata()?.len();
        self.file = Some(file);
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        // Close the live handle first: Windows refuses to move a file that is
        // still open.
        if let Some(mut file) = self.file.take() {
            file.flush()?;
            drop(file);
        }
        match fs::remove_file(&self.previous) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        fs::rename(&self.path, &self.previous)?;
        self.size = 0;
        Ok(())
    }

    fn rotate_when_full(&mut self) {
        if self.size < MAX_LOG_BYTES || self.rotation_failed {
            return;
        }
        match self.rotate().and_then(|()| self.open_live()) {
            Ok(()) => {}
            Err(err) => {
                // Keep appending rather than losing the rest of the session.
                // The cap is best effort when the rename is refused.
                self.rotation_failed = true;
                eprintln!("spectate: could not rotate the log ({err})");
                // `rotate` closes the live handle before the rename. Reopen it
                // so a refused rename does not end logging for the session.
                if let Err(err) = self.open_live() {
                    eprintln!("spectate: could not reopen the log ({err})");
                }
            }
        }
    }
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(file) = self.file.as_mut() else {
            return Err(io::Error::other("log file is not open"));
        };
        let written = file.write(buf)?;
        self.size += written as u64;
        self.rotate_when_full();
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

/// The writer handed to `tracing_subscriber`. It owns the rotating file behind
/// a mutex because the subscriber's writer is shared.
struct LogFile {
    inner: Mutex<RotatingFile>,
}

impl<'a> MakeWriter<'a> for LogFile {
    type Writer = LogHandle<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        LogHandle { log: self }
    }
}

struct LogHandle<'a> {
    log: &'a LogFile,
}

impl Write for LogHandle<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.log
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.log
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spectate-log-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("spectate.log")
    }

    #[test]
    fn a_full_log_rotates_at_startup_and_the_new_one_starts_empty() {
        let path = temp_log("startup");
        fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();

        let mut log = RotatingFile::open(&path).unwrap();
        log.write_all(b"spectate starting\n").unwrap();

        let previous = path.with_file_name(PREVIOUS_LOG);
        assert_eq!(
            fs::metadata(&previous).unwrap().len(),
            MAX_LOG_BYTES + 1,
            "the old log is kept whole"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "spectate starting\n",
            "the new build's startup line starts the live log"
        );
    }

    #[test]
    fn a_panic_report_lands_in_the_log() {
        let path = temp_log("panic");

        super::append(&path, "panic: RefCell already borrowed").unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("RefCell already borrowed"));
    }

    #[test]
    fn a_small_log_is_kept_and_appended() {
        let path = temp_log("small");
        fs::write(&path, b"old line\n").unwrap();

        let mut log = RotatingFile::open(&path).unwrap();
        log.write_all(b"new line\n").unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "old line\nnew line\n");
        assert!(!path.with_file_name(PREVIOUS_LOG).exists());
    }

    #[test]
    fn crossing_the_cap_mid_session_rotates_once() {
        let path = temp_log("runtime");
        let mut log = RotatingFile::open(&path).unwrap();
        log.write_all(&vec![b'x'; MAX_LOG_BYTES as usize]).unwrap();
        log.write_all(b"after rotation\n").unwrap();

        let previous = path.with_file_name(PREVIOUS_LOG);
        assert_eq!(fs::metadata(&previous).unwrap().len(), MAX_LOG_BYTES);
        assert_eq!(fs::read_to_string(&path).unwrap(), "after rotation\n");
    }

    #[test]
    fn a_refused_rotation_keeps_appending() {
        let path = temp_log("rotation-refused");
        // A directory where the rotated file goes makes the rename fail, the
        // way a locked target file can on a real machine.
        fs::create_dir(path.with_file_name(PREVIOUS_LOG)).unwrap();
        let mut log = RotatingFile::open(&path).unwrap();

        log.write_all(&vec![b'x'; MAX_LOG_BYTES as usize]).unwrap();
        log.write_all(b"after the refused rotation\n")
            .expect("the log was closed by the refused rotation");

        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.ends_with("after the refused rotation\n"),
            "the record after the refused rotation is missing"
        );
        assert!(text.len() > MAX_LOG_BYTES as usize);
    }
}
