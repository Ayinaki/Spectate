mod mpv;
mod playback_speed;
mod protocol;

pub use mpv::{CaptionOptions, Error, Mpv, MpvOptions, default_pipe_name};
pub use playback_speed::{SPEEDS, compact_label, next_speed};
pub use protocol::{Command, Event, parse_line};
pub use url::Url;

pub type Result<T> = std::result::Result<T, Error>;

/// A range mpv can seek inside, in the same seconds timeline as `time_pos`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeekableRange {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackendStats {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub fps: Option<f32>,
    pub cache_duration: Option<f64>,
    pub paused_for_cache: bool,
    pub video_bitrate_kbps: Option<f64>,
    pub dropped_frames: Option<u64>,
    pub decoder_dropped_frames: Option<u64>,
    pub hwdec: Option<String>,
    pub paused: Option<bool>,
    pub volume: Option<f32>,
    /// The last range mpv reports as seekable, when it reports one. A live
    /// playlist has one range that moves as its window slides.
    pub seekable: Option<SeekableRange>,
    pub time_pos: Option<f64>,
    pub duration: Option<f64>,
    pub speed: Option<f64>,
}

pub trait VideoBackend {
    fn load(&mut self, url: &Url, start_paused: bool) -> Result<()>;
    fn set_paused(&mut self, paused: bool) -> Result<()>;
    fn set_volume(&mut self, volume: f32) -> Result<()>;
    fn set_speed(&mut self, speed: f64) -> Result<()>;
    fn set_hardware_decode(&mut self, enabled: bool) -> Result<()>;
    /// Drop video decoding without disturbing audio or the playback session.
    /// The default keeps a backend that has no video track compiling; the app
    /// still hides the video window itself.
    fn set_audio_only(&mut self, _audio_only: bool) -> Result<()> {
        Ok(())
    }
    fn seek(&mut self, seconds: f64) -> Result<()>;
    /// Step by a relative offset inside the loaded playlist. The live proxy
    /// window keeps recent segments; a backend without one can ignore it.
    fn seek_relative(&mut self, _seconds: f64) -> Result<()> {
        Ok(())
    }
    fn stop(&mut self) -> Result<()>;
    fn stats(&self) -> BackendStats;
}
