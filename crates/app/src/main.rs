#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adaptive;
mod auth;
mod channel_audio;
mod chat_style;
mod icons;
mod image_cache;
mod image_decode;
mod last_avatar;
mod layout;
mod logging;
mod placement;
mod shortcuts;
mod time_display;
mod ui;
mod update;
mod win32;

use spectate_store::{LoadError, Settings};

const HELP: &str = "\
Usage: spectate [options]

Spectate is a Twitch viewer for Windows.

Options:
  -h, --help      Show this text and exit
  -V, --version   Show the build version and exit

Without options Spectate opens its window. Playback, quality, chat, and update
choices live in the app itself.
";

/// Prints the version and build target, then exits. Kept before logging so a
/// version query never touches the config directory or the log.
fn print_version() {
    println!(
        "spectate {} ({}-{}, {})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
}

fn main() {
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|arg| arg.to_str())
    {
        Some("--version" | "-V") => {
            print_version();
            return;
        }
        Some("--help" | "-h") => {
            print!("{HELP}");
            return;
        }
        Some(other) => {
            eprintln!("spectate: unknown argument {other:?}");
            eprintln!("Try 'spectate --help'.");
            std::process::exit(2);
        }
        None => {}
    }

    // One copy owns settings and the rotating refresh token. A second launch
    // would race both, so it exits before it touches either file.
    let Some(_instance) = win32::single_instance() else {
        win32::already_running_message();
        return;
    };

    let log_path = logging::init();
    logging::install_panic_hook(log_path.as_deref());
    let settings_path = spectate_store::settings_path();

    let settings = match spectate_store::load(&settings_path) {
        Ok(settings) => {
            tracing::info!(path = %settings_path.display(), "settings loaded");
            settings
        }
        Err(LoadError::Missing) => {
            tracing::info!("no settings file yet, starting with defaults");
            Settings::default()
        }
        Err(err) => {
            // Keep the broken file instead of letting the first save overwrite
            // it with defaults. The .bak is what a support message can inspect.
            let backup = settings_path.with_extension("json.bak");
            // Windows will not rename over an existing file. Replacing an
            // older backup still keeps this launch's broken file.
            let _ = std::fs::remove_file(&backup);
            match std::fs::rename(&settings_path, &backup) {
                Ok(()) => tracing::warn!(
                    error = %err,
                    backup = %backup.display(),
                    "settings unreadable; moved the file aside and starting with defaults"
                ),
                Err(rename) => tracing::warn!(
                    error = %err,
                    rename_error = %rename,
                    "settings unreadable; starting with defaults"
                ),
            }
            Settings::default()
        }
    };

    tracing::info!(version = env!("CARGO_PKG_VERSION"), "spectate starting");
    ui::run(settings, settings_path);
}
