use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing_subscriber::fmt::MakeWriter;

/// GPUI's window drop calls RevokeDragDrop and DestroyWindow after the close
/// path already destroyed the HWND. Both fail with these codes on every normal
/// shutdown. The window and its drop target are gone, so nothing is leaked;
/// keep them at debug so a diagnostics copy does not call them faults.
fn is_expected_teardown(record: &log::Record<'_>) -> bool {
    if record.target().is_empty() && record.level() == log::Level::Error {
        let message = record.args().to_string();
        message.starts_with("Error { code: HRESULT(0x80040102)")
            || message.starts_with("Error { code: HRESULT(0x80070578)")
    } else {
        false
    }
}

/// The `log` bridge, with the two expected shutdown records at debug level.
struct TeardownFilter {
    inner: tracing_log::LogTracer,
}

impl log::Log for TeardownFilter {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        self.inner.enabled(metadata)
    }

    fn log(&self, record: &log::Record<'_>) {
        if is_expected_teardown(record) {
            let demoted = log::Record::builder()
                .args(*record.args())
                .level(log::Level::Debug)
                .target(record.target())
                .module_path(record.module_path())
                .file(record.file())
                .line(record.line())
                .build();
            self.inner.log(&demoted);
        } else {
            self.inner.log(record);
        }
    }

    fn flush(&self) {
        self.inner.flush();
    }
}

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

    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(LogFile {
            inner: Mutex::new(log),
        })
        .finish();

    tracing::subscriber::set_global_default(subscriber)
        .expect("the logging subscriber is installed once");
    log::set_boxed_logger(Box::new(TeardownFilter {
        inner: tracing_log::LogTracer::new(),
    }))
    .expect("the log bridge is installed once");
    log::set_max_level(log::LevelFilter::Trace);

    Some(path)
}

/// Backtrace lines kept in a panic report. The standard library lists the
/// innermost frame first, so the first lines are the ones that name the crash;
/// the rest makes the log hard to read and adds nothing.
const MAX_BACKTRACE_LINES: usize = 12;

/// The one line every panic writes: message, file and line, thread, version.
/// Newlines in the message become literal `\n` so the line stays one line.
fn panic_line(
    message: &str,
    location: Option<(&str, u32)>,
    thread: Option<&str>,
    version: &str,
) -> String {
    let message = message.replace(['\n', '\r'], "\\n");
    let at = match location {
        Some((file, line)) => format!("{file}:{line}"),
        None => "an unknown location".to_string(),
    };
    let thread = thread.unwrap_or("<unnamed>");
    format!("panic: {message} at {at} (thread \"{thread}\", spectate {version})")
}

/// Keep the frames nearest the panic, capped so one crash cannot fill the log.
fn cap_backtrace(text: &str) -> String {
    let mut out = String::new();
    let mut lines = text.lines();
    for line in lines.by_ref().take(MAX_BACKTRACE_LINES) {
        out.push_str(line);
        out.push('\n');
    }
    if lines.next().is_some() {
        out.push_str("    ...\n");
    }
    out
}

/// Logs a panic and then hands it to the hook that was installed before this
/// one, so the default message and exit behaviour stay.
///
/// The hook runs while a panic is unwinding, so it avoids anything that can
/// deadlock: it never takes the tracing writer's mutex and writes with its own
/// append-only file handle. Formatting goes into a `String`, which cannot fail;
/// only the file write can, and its error falls back to stderr. The payload is
/// read by downcast, never through a formatter that could panic on an unknown
/// type.
pub fn install_panic_hook(log: Option<&Path>) {
    let log = log.map(Path::to_path_buf);
    let previous = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<panic payload is not a string>");
        let location = info.location().map(|loc| (loc.file(), loc.line()));
        let thread = std::thread::current();
        let report = format!(
            "{}\n{}",
            panic_line(message, location, thread.name(), env!("CARGO_PKG_VERSION")),
            cap_backtrace(&std::backtrace::Backtrace::force_capture().to_string())
        );
        let written = log
            .as_ref()
            .is_some_and(|path| append(path, &report).is_ok());
        if !written {
            eprintln!("{report}");
        }
        previous(info);
    }));
}

/// Append one report to the live log. Kept separate from the tracing writer so
/// the hook does not depend on the subscriber being installed, and so a panic
/// inside the writer's lock cannot deadlock the hook.
fn append(path: &Path, text: &str) -> io::Result<()> {
    // The hook can run before `init` creates the config directory on a fresh
    // install. Best effort only: a missing directory falls back to stderr.
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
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
    fn a_panic_line_names_the_message_location_thread_and_version() {
        let line = super::panic_line(
            "index out of bounds",
            Some(("crates/app/src/ui.rs", 1234)),
            Some("main"),
            "0.1.17",
        );

        assert_eq!(
            line,
            "panic: index out of bounds at crates/app/src/ui.rs:1234 \
             (thread \"main\", spectate 0.1.17)"
        );
    }

    #[test]
    fn a_panic_line_stays_one_line_and_names_missing_details() {
        let line = super::panic_line("first\nsecond", None, None, "0.1.17");

        assert!(!line.contains('\n'), "the report must stay one line");
        assert!(line.contains("first\\nsecond"));
        assert!(line.contains("at an unknown location"));
        assert!(line.contains("thread \"<unnamed>\""));
    }

    #[test]
    fn the_expected_shutdown_records_are_recognized() {
        for message in [
            "Error { code: HRESULT(0x80040102), message: \"Invalid window handle\" }",
            "Error { code: HRESULT(0x80070578), message: \"Invalid window handle.\" }",
        ] {
            let args = format_args!("{message}");
            let record = log::Record::builder()
                .args(args)
                .level(log::Level::Error)
                .target("")
                .build();
            assert!(super::is_expected_teardown(&record), "{message}");
        }
    }

    #[test]
    fn a_different_error_is_not_teardown_noise() {
        let args =
            format_args!("Error {{ code: HRESULT(0x80070005), message: \"Access denied\" }}");
        let record = log::Record::builder()
            .args(args)
            .level(log::Level::Error)
            .target("")
            .build();
        assert!(!super::is_expected_teardown(&record));

        let args = format_args!(
            "Error {{ code: HRESULT(0x80070578), message: \"Invalid window handle.\" }}"
        );
        let targeted = log::Record::builder()
            .args(args)
            .level(log::Level::Error)
            .target("gpui")
            .build();
        assert!(!super::is_expected_teardown(&targeted));
    }

    #[test]
    fn the_backtrace_cap_keeps_the_frames_nearest_the_panic() {
        let full = (0..40)
            .map(|frame| format!("   {frame}: frame{frame}"))
            .collect::<Vec<_>>()
            .join("\n");

        let capped = super::cap_backtrace(&full);

        assert_eq!(capped.lines().count(), MAX_BACKTRACE_LINES + 1);
        assert!(capped.contains("0: frame0"));
        assert!(capped.contains("11: frame11"));
        assert!(!capped.contains("12: frame12"));
        assert!(capped.ends_with("...\n"));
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
