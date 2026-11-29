use std::fs;
use std::path::PathBuf;

/// Starts file logging in the config directory. Returns the log path, or None
/// when the file could not be opened (the app still runs).
pub fn init() -> Option<PathBuf> {
    let dir = spectate_store::config_dir();
    let path = dir.join("spectate.log");

    let file = fs::create_dir_all(&dir)
        .and_then(|()| fs::OpenOptions::new().create(true).append(true).open(&path));

    let file = match file {
        Ok(file) => file,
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
        .with_writer(move || file.try_clone().expect("log file clone"))
        .init();

    Some(path)
}
