#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod a11y;
mod adaptive;
mod auth;
mod channel_audio;
mod chat_filters;
mod chat_history;
mod chat_notice;
mod chat_search;
mod chat_style;
mod cli;
mod emote_cache;
mod empty_states;
mod failure;
#[cfg(debug_assertions)]
mod fake_followed;
#[cfg(debug_assertions)]
mod fake_input;
#[cfg(debug_assertions)]
mod fixture;
mod icons;
mod image_cache;
mod image_decode;
mod last_avatar;
mod layout;
mod live_edge;
mod live_notice;
mod logging;
mod login_warning;
mod notice_panel;
mod notify;
mod onboarding;
mod pause_hold;
mod person_actions;
mod person_avatar;
mod person_card;
mod placement;
mod playback_wait;
mod profiles;
mod release_notes;
mod resume;
mod session;
mod shortcuts;
mod sidebar;
mod sleep_timer;
mod time_display;
mod toast;
mod top_bar;
mod ui;
mod update;
mod wake;
mod win32;

use std::path::Path;

use spectate_store::{LoadError, Settings};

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

/// The temp names this app can leave behind when it exits mid-write or
/// mid-download. The sweep accepts exact names only, so nothing else in the
/// config or temp directory is touched.
fn is_leftover_temp_file(name: &str) -> bool {
    if matches!(name, "auth.bin.tmp" | "last-avatar.img.tmp") {
        return true;
    }
    let middle = |prefix: &str, suffix: &str| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(suffix))
            .is_some_and(|middle| !middle.is_empty())
    };
    middle("spectate-update-", ".exe") || middle("spectate-hold-", ".png")
}

/// Remove the temp files an earlier run left in the two directories this app
/// writes. Best effort: every error is ignored, entries are never followed
/// into, and only names the rule accepts are removed.
fn sweep_leftovers(config_dir: &Path, temp_dir: &Path) -> usize {
    let mut removed = 0;
    for dir in [config_dir, temp_dir] {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !is_leftover_temp_file(name) {
                continue;
            }
            let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
            if is_file && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

fn main() {
    // First, before argument parsing or any window work. The hook only builds
    // the log path, so a panic inside the single-instance check, the settings
    // load, or the window setup all leave a line in the log.
    logging::install_panic_hook(Some(&logging::log_path()));

    let launch = match cli::parse(std::env::args_os().skip(1)) {
        cli::Parsed::Version => {
            print_version();
            return;
        }
        cli::Parsed::Help => {
            print!("{}", cli::HELP);
            return;
        }
        cli::Parsed::Error(line) => {
            eprintln!("{line}");
            std::process::exit(2);
        }
        cli::Parsed::Run(launch) => launch,
    };

    // One copy owns settings and the rotating refresh token. A second launch
    // would race both, so it exits before it touches either file.
    let Some(_instance) = win32::single_instance() else {
        win32::already_running_message();
        return;
    };

    // The writer path is not needed here: the panic hook was installed with
    // the same path before this call.
    let _log_path = logging::init();

    // A deliberate crash for checking the log hook end to end. Debug builds
    // only. It sits after the single-instance check, so a launch while a
    // viewer runs returns above and never reaches this point.
    #[cfg(debug_assertions)]
    if std::env::var_os("SPECTATE_PANIC_TEST").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(3));
        panic!("SPECTATE_PANIC_TEST: deliberate panic for the log hook");
    }

    let removed = sweep_leftovers(&spectate_store::config_dir(), &std::env::temp_dir());
    if removed > 0 {
        tracing::debug!(files = removed, "removed temp files from an earlier run");
    }
    let settings_path = spectate_store::settings_path();

    let mut settings = match spectate_store::load(&settings_path) {
        Ok(settings) => {
            tracing::info!(path = %settings_path.display(), "settings loaded");
            settings
        }
        Err(LoadError::Missing) => {
            tracing::info!("no settings file yet, starting with defaults");
            // A fresh profile sees the first-launch tour once. Existing files
            // load `onboarding_done` as true from the default.
            Settings {
                onboarding_done: false,
                ..Settings::default()
            }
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

    // A hand-edited or older file may name an action that is gone, repeat a
    // chord, or bind a bare key the shell reads while the viewer types. The
    // repaired map is saved so the next load starts clean.
    if ui::sanitize_bindings(&mut settings.keys) {
        tracing::info!("key bindings kept sane on load");
        if let Err(err) = spectate_store::save(&settings_path, &settings) {
            tracing::warn!(error = %err, "could not save the repaired key bindings");
        }
    }

    tracing::info!(version = env!("CARGO_PKG_VERSION"), "spectate starting");
    ui::run(settings, settings_path, launch);
}

#[cfg(test)]
mod tests {
    use super::{is_leftover_temp_file, sweep_leftovers};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("spectate-sweep-{name}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_sweep_rule_matches_only_known_leftovers() {
        for name in [
            "auth.bin.tmp",
            "last-avatar.img.tmp",
            "spectate-update-0.1.15.exe",
            "spectate-hold-1234-0.png",
        ] {
            assert!(is_leftover_temp_file(name), "{name}");
        }
        for name in [
            "auth.bin",
            "auth.bin.tmp.bak",
            "last-avatar.img",
            "notes.txt",
            "spectate-update-.exe",
            "spectate-hold-x.jpg",
            "spectate-update-0.1.15",
            "spectate-hold-1234-0.png.part",
        ] {
            assert!(!is_leftover_temp_file(name), "{name}");
        }
    }

    #[test]
    fn the_sweep_removes_only_leftovers_in_the_two_directories() {
        let base = temp_dir("leftovers");
        let config = base.join("config");
        let temp = base.join("temp");
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&temp).unwrap();

        let leftovers = [
            config.join("auth.bin.tmp"),
            config.join("last-avatar.img.tmp"),
            temp.join("spectate-update-0.1.15.exe"),
            temp.join("spectate-hold-1234-0.png"),
        ];
        for path in &leftovers {
            fs::write(path, b"stale").unwrap();
        }
        let kept = [
            config.join("auth.bin"),
            config.join("last-avatar.img"),
            temp.join("notes.txt"),
            temp.join("spectate-update-.exe"),
            temp.join("spectate-hold-x.jpg"),
        ];
        for path in &kept {
            fs::write(path, b"keep").unwrap();
        }
        // A directory with a leftover name is not a file and is not recursed.
        let nested = temp.join("spectate-hold-2222-0.png");
        fs::create_dir_all(&nested).unwrap();
        let child = nested.join("keep.txt");
        fs::write(&child, b"keep").unwrap();

        let removed = sweep_leftovers(&config, &temp);

        assert_eq!(removed, leftovers.len());
        for path in &leftovers {
            assert!(!path.exists(), "{} should be gone", path.display());
        }
        for path in &kept {
            assert!(path.exists(), "{} should stay", path.display());
        }
        assert!(child.exists(), "the sweep must not recurse");
        fs::remove_dir_all(&base).unwrap();
    }
}
