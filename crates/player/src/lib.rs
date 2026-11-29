mod mpv;
mod protocol;

pub use mpv::{Error, Mpv, MpvOptions, default_pipe_name};
pub use protocol::{Command, Event, parse_line};
pub use url::Url;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackendStats {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub fps: Option<f32>,
    pub cache_duration: Option<f64>,
    pub paused: Option<bool>,
    pub volume: Option<f32>,
}

pub trait VideoBackend {
    fn load(&mut self, url: &Url, start_paused: bool) -> Result<()>;
    fn set_paused(&mut self, paused: bool) -> Result<()>;
    fn set_volume(&mut self, volume: f32) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn stats(&self) -> BackendStats;
}
