#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod channel_audio;
mod chat_style;
mod icons;
mod image_cache;
mod image_decode;
mod layout;
mod logging;
mod placement;
mod shortcuts;
mod time_display;
mod ui;
mod update;
mod win32;

use spectate_store::{LoadError, Settings};

fn main() {
    logging::init();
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
            tracing::warn!(error = %err, "settings unreadable, starting with defaults");
            Settings::default()
        }
    };

    tracing::info!(version = env!("CARGO_PKG_VERSION"), "spectate starting");
    ui::run(settings, settings_path);
}
