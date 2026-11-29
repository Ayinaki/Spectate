//! Settings persistence for Spectate.

use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const APP_DIR: &str = "Spectate";
const MIN_WINDOW_WIDTH: f32 = 640.0;
const MIN_WINDOW_HEIGHT: f32 = 480.0;
const MAX_WINDOW_SIZE: f32 = 16_384.0;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub channel: String,
    pub window: Option<WindowSize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: f32,
    pub height: f32,
}

impl WindowSize {
    /// Returns the size if it is finite and within a usable range.
    pub fn sane(self) -> Option<Self> {
        let in_range =
            |value: f32, min: f32| value.is_finite() && (min..=MAX_WINDOW_SIZE).contains(&value);
        (in_range(self.width, MIN_WINDOW_WIDTH) && in_range(self.height, MIN_WINDOW_HEIGHT))
            .then_some(self)
    }
}

/// `%APPDATA%\Spectate`, or the current directory when APPDATA is unset.
pub fn config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_DIR)
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

#[derive(Debug)]
pub enum LoadError {
    Missing,
    Read(io::Error),
    Parse(serde_json::Error),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Missing => write!(f, "no settings file"),
            LoadError::Read(err) => write!(f, "could not read settings: {err}"),
            LoadError::Parse(err) => write!(f, "could not parse settings: {err}"),
        }
    }
}

impl Error for LoadError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            LoadError::Missing => None,
            LoadError::Read(err) => Some(err),
            LoadError::Parse(err) => Some(err),
        }
    }
}

pub fn load(path: &Path) -> Result<Settings, LoadError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(LoadError::Missing),
        Err(err) => return Err(LoadError::Read(err)),
    };
    serde_json::from_str(&text).map_err(LoadError::Parse)
}

pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let json = serde_json::to_vec_pretty(settings).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("spectate-store-{name}-{nanos}"))
    }

    #[test]
    fn round_trips_settings() {
        let dir = temp_dir("round-trip");
        let path = dir.join("settings.json");
        let settings = Settings {
            channel: "twitchpresents".to_string(),
            window: Some(WindowSize {
                width: 1280.0,
                height: 720.0,
            }),
        };

        save(&path, &settings).unwrap();
        assert_eq!(load(&path).unwrap(), settings);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_file_is_distinct_from_a_parse_error() {
        let dir = temp_dir("missing");
        assert!(matches!(
            load(&dir.join("settings.json")),
            Err(LoadError::Missing)
        ));
    }

    #[test]
    fn corrupt_file_is_reported() {
        let dir = temp_dir("corrupt");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "{ not json").unwrap();

        assert!(matches!(load(&path), Err(LoadError::Parse(_))));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_fields_use_defaults() {
        let dir = temp_dir("partial");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"somebody"}"#).unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.channel, "somebody");
        assert_eq!(settings.window, None);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_unusable_window_sizes() {
        assert_eq!(
            WindowSize {
                width: 10.0,
                height: 10.0
            }
            .sane(),
            None
        );
        assert_eq!(
            WindowSize {
                width: f32::NAN,
                height: 720.0
            }
            .sane(),
            None
        );
        assert!(
            WindowSize {
                width: 1280.0,
                height: 720.0
            }
            .sane()
            .is_some()
        );
    }
}
