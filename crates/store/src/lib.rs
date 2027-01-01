//! Settings persistence for Spectate.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const APP_DIR: &str = "Spectate";
/// A file in the executable's folder that makes the build portable.
const PORTABLE_MARKER: &str = "portable.txt";
/// The folder a portable build keeps its config, log, and history in.
const PORTABLE_DIR: &str = "config";
const MIN_WINDOW_WIDTH: f32 = 640.0;
const MIN_WINDOW_HEIGHT: f32 = 480.0;
const MAX_WINDOW_SIZE: f32 = 16_384.0;
/// The player exposes the normal 0..=100 range; mpv's 130 boost is not offered.
pub const MAX_VOLUME: f32 = 100.0;
/// The chat header slider spans this text size in logical pixels.
pub const MIN_CHAT_SCALE: f32 = 10.0;
pub const MAX_CHAT_SCALE: f32 = 16.0;
pub const DEFAULT_CHAT_SCALE: f32 = 12.0;
/// The chat column's width in logical pixels. The layout's own breakpoint
/// falls back to the default when a window is too narrow to show chat.
pub const MIN_CHAT_WIDTH: f32 = 240.0;
pub const MAX_CHAT_WIDTH: f32 = 420.0;
pub const DEFAULT_CHAT_WIDTH: f32 = 300.0;
/// The two toggles the settings sheet can put back. HLS proxy is not here:
/// its default follows the build profile, so no single value could be
/// restored with confidence.
pub const DEFAULT_HARDWARE_DECODE: bool = true;
pub const DEFAULT_CHAT_TIMESTAMPS: bool = false;
/// Command messages are the one filter a new install starts with.
pub const DEFAULT_CHAT_HIDE_COMMANDS: bool = true;
/// The live DVR choices, in seconds from the live edge.
pub const DVR_WINDOW_SECONDS: [u32; 3] = [60, 180, 300];
pub const DEFAULT_DVR_WINDOW: u32 = 180;

/// The public client id of Spectate's own Twitch app. It is not a secret. A
/// viewer's own id in `settings.json` overrides it.
pub const DEFAULT_TWITCH_CLIENT_ID: &str = "a6jp285pto55pvdx3e9fpntlen29s1";

/// How far before the live edge playback runs. A load starts one segment
/// deeper than the margin, because the demuxer's playable end trails the
/// playlist tail by about one segment, so the picture lands on the margin. A
/// jump to live lands on the same margin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveDelay {
    /// Two segments in, about 2 s behind the edge.
    Small,
    /// Three segments in, about 4 s behind the edge. This is the default.
    #[default]
    Normal,
    /// Five segments in, about 8 s behind the edge.
    Large,
}

impl LiveDelay {
    /// The demuxer start index, counted back from the newest segment. One
    /// segment deeper than `edge_margin_seconds`, so a load lands the margin
    /// before the demuxer's playable end.
    pub fn start_index(self) -> i32 {
        match self {
            Self::Small => -2,
            Self::Normal => -3,
            Self::Large => -5,
        }
    }

    /// The gap in seconds between the playhead and the playable live edge.
    /// A load and a jump to live both land on this margin.
    pub fn edge_margin_seconds(self) -> f64 {
        match self {
            Self::Small => 2.0,
            Self::Normal => 4.0,
            Self::Large => 8.0,
        }
    }
}

/// A hand-edited or newer choice this build does not know loads as Normal,
/// so one bad value cannot lose the whole settings file.
fn deserialize_live_delay<'de, D>(deserializer: D) -> Result<LiveDelay, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(match value.to_ascii_lowercase().as_str() {
        "small" => LiveDelay::Small,
        "large" => LiveDelay::Large,
        _ => LiveDelay::Normal,
    })
}

fn deserialize_caption_size<'de, D: serde::Deserializer<'de>>(input: D) -> Result<u8, D::Error> {
    Ok(i64::deserialize(input)?.clamp(50, 200) as u8)
}

fn caption_choice<'de, const DEFAULT: u8, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<u8, D::Error> {
    Ok(match i64::deserialize(input)? {
        choice @ 0..=2 => choice as u8,
        _ => DEFAULT,
    })
}

/// A followed channel that goes live flashes the taskbar button, because the
/// window is often behind something else while the viewer waits.
pub const DEFAULT_FLASH_LIVE_FOLLOWS: bool = true;
/// A followed channel that goes live raises a Windows toast while Spectate is
/// out of sight. The app shows live cards without a switch, so this starts on.
pub const DEFAULT_NOTIFY_LIVE_TOASTS: bool = true;
/// Start each channel on the quality last picked there.
pub const DEFAULT_REMEMBER_QUALITY: bool = true;
/// Saved VOD positions are one f64 each, but an account that watches for
/// years should not make every settings write grow without bound.
const MAX_VOD_POSITIONS: usize = 200;
/// Watch history entries the file keeps. Each one is a channel, a start time,
/// a length, and at most one VOD position, so the cap bounds the file.
pub const MAX_WATCH_HISTORY: usize = 200;
/// Days the activity chart keeps. One year fills the grid and bounds the file.
pub const MAX_WATCH_DAYS: usize = 366;
/// Channels the per-streamer totals keep. Past this many the smallest total
/// goes, so the list stays bounded.
pub const MAX_WATCH_CHANNELS: usize = 200;
/// The per-channel map has the same growth problem: one entry per channel
/// ever tuned. Past this many the entry used longest ago goes.
const MAX_CHANNEL_PREFS: usize = 200;
/// Twitch logins are at most 25 characters.
const MAX_CHANNEL_CHARS: usize = 25;

fn default_volume() -> f32 {
    100.0
}

fn default_chat_density() -> f32 {
    DEFAULT_CHAT_SCALE
}

fn sane_chat_density(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(MIN_CHAT_SCALE, MAX_CHAT_SCALE)
    } else {
        DEFAULT_CHAT_SCALE
    }
}

fn default_chat_width() -> f32 {
    DEFAULT_CHAT_WIDTH
}

fn default_record_history() -> bool {
    true
}

fn default_watch_tracking() -> bool {
    true
}

/// The longest login list the settings file will carry. The list is text the
/// viewer typed, so a corrupt file must not make every write grow.
const MAX_CHAT_HIDDEN_LOGINS: usize = 512;
/// Emote names the picker keeps in its recent section.
pub const RECENT_EMOTES_MAX: usize = 24;
/// Emote names the picker keeps in its favourites source.
pub const FAVORITE_EMOTES_MAX: usize = 100;
/// Channel search queries the dropdown keeps as recent rows.
pub const RECENT_SEARCHES_MAX: usize = 6;
/// A public channel search accepts at most this many characters.
const MAX_SEARCH_CHARS: usize = 40;

fn default_flash_live_follows() -> bool {
    DEFAULT_FLASH_LIVE_FOLLOWS
}

fn default_dvr_window() -> u32 {
    DEFAULT_DVR_WINDOW
}

fn default_notify_live_toasts() -> bool {
    DEFAULT_NOTIFY_LIVE_TOASTS
}

fn sane_chat_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(MIN_CHAT_WIDTH, MAX_CHAT_WIDTH)
    } else {
        DEFAULT_CHAT_WIDTH
    }
}

/// Older settings kept 0, 1, or 2 for compact, cozy, or comfortable text.
fn deserialize_chat_density<'de, D>(deserializer: D) -> Result<f32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let scale = f32::deserialize(deserializer)?;
    Ok(match scale {
        0.0 => 11.0,
        1.0 => 12.0,
        2.0 => 13.0,
        scale => sane_chat_density(scale),
    })
}

/// The last account that logged in. Kept after logout so the signed-out
/// Account row can offer it by name and avatar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastIdentity {
    pub login: String,
    pub display_name: String,
    pub avatar_url: String,
    /// The ISO 8601 creation timestamp from the Twitch profile, empty when the
    /// profile did not carry one.
    #[serde(default)]
    pub created_at: String,
}

/// The chat filters, kept in one block so an older settings file gets the whole
/// set from `Default` rather than one field at a time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatFilters {
    /// Hide messages that start with `!`.
    pub hide_commands: bool,
    /// Hide messages from Twitch-marked chatbots and the common bot list.
    pub hide_bots: bool,
    /// Hide messages from the logins in `logins`.
    pub hide_logins: bool,
    /// Logins the viewer hides, separated by commas or spaces.
    pub logins: String,
}

impl Default for ChatFilters {
    fn default() -> Self {
        Self {
            hide_commands: DEFAULT_CHAT_HIDE_COMMANDS,
            hide_bots: false,
            hide_logins: false,
            logins: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub channel: String,
    pub window: Option<WindowSize>,
    #[serde(default = "default_volume")]
    pub volume: f32,
    pub muted: bool,
    /// Ask mpv for hardware decoding. Off selects software decode.
    pub hardware_decode: bool,
    /// Run live playback through the local HLS proxy. Release builds
    /// default to on; a debug build can still opt in with the env var.
    pub hls_proxy: bool,
    /// How far back the local proxy keeps live video, in seconds.
    #[serde(default = "default_dvr_window")]
    pub dvr_window: u32,
    /// How far behind the newest live segment playback starts. Older files
    /// without the key get Normal, which keeps the old 4 s.
    #[serde(default, deserialize_with = "deserialize_live_delay")]
    pub live_delay: LiveDelay,
    pub captions: bool,
    /// Vertical placement, from top (0) through center (1) to bottom (2).
    #[serde(deserialize_with = "caption_choice::<2, _>")]
    pub caption_position: u8,
    /// Percentage of the default caption size.
    #[serde(deserialize_with = "deserialize_caption_size")]
    pub caption_size: u8,
    /// Horizontal alignment, from left (0) through center (1) to right (2).
    #[serde(deserialize_with = "caption_choice::<1, _>")]
    pub caption_alignment: u8,
    /// Hide the video window and decode audio only, keeping chat visible.
    pub audio_only: bool,
    /// The viewer's own Twitch app client id. It is not a secret. Empty uses
    /// the built-in Spectate app id.
    #[serde(default)]
    pub twitch_client_id: String,
    /// The last account that logged in, kept after sign-out so the Account row
    /// can offer it by name.
    #[serde(default)]
    pub last_identity: Option<LastIdentity>,
    pub sidebar_collapsed: bool,
    /// The one-time space-to-pause hint has been shown.
    pub space_pause_hint_seen: bool,
    /// The build whose release notes were last shown. The notes open once
    /// when this differs from the running version.
    #[serde(default)]
    pub notes_version: String,
    /// Saved playback positions for VODs, keyed by video id.
    #[serde(default)]
    pub vod_positions: HashMap<String, f64>,
    /// The `Settings::channel_clock` stamp of the last write to each saved
    /// position, keyed by video id. A file from before the stamp existed loads
    /// with none here, which makes its positions the first the cap drops.
    #[serde(default)]
    pub vod_position_used: HashMap<String, u64>,
    /// VODs the viewer has started, newest first. The app caps the list.
    #[serde(default)]
    pub vod_history: Vec<VodHistoryEntry>,
    /// Emote names the viewer picked most recently, newest first. The picker
    /// shows them as its first section.
    #[serde(default)]
    pub recent_emotes: Vec<String>,
    /// Emote names the viewer marked as favourites, in the order added. The
    /// picker shows them as its own source.
    #[serde(default)]
    pub favorite_emotes: Vec<String>,
    /// Channel search queries the viewer picked a result from, newest first.
    /// The dropdown shows them when the field is empty.
    #[serde(default)]
    pub recent_searches: Vec<String>,
    /// Ask before a VOD resumes at its saved position. Off always starts the
    /// VOD from the beginning.
    pub vod_resume: bool,
    /// Seek past Twitch's muted ranges while a VOD plays.
    pub vod_skip_muted: bool,
    /// Show a VOD's chat replay beside the video, following the playback
    /// position. Off by default, so live chat keeps its own column.
    pub vod_chat: bool,
    /// Chat text size in logical pixels. Old files without it, and old 0/1/2
    /// tiers, load a usable scale.
    #[serde(
        default = "default_chat_density",
        deserialize_with = "deserialize_chat_density"
    )]
    pub chat_density: f32,
    /// The chat column's width in logical pixels while the window is wide
    /// enough to show chat.
    #[serde(default = "default_chat_width")]
    pub chat_width: f32,
    /// Show the send time in front of each live chat message.
    pub chat_timestamps: bool,
    /// The rules that keep commands, bots, and chosen logins out of chat.
    #[serde(default)]
    pub chat_filters: ChatFilters,
    /// Show the VOD time as time remaining instead of elapsed.
    pub time_remaining: bool,
    /// Reopen the channel from the last session when the app starts.
    pub resume_last_channel: bool,
    /// Flash the taskbar button when a followed channel goes live while the
    /// window is in the background. Older files without the key get the
    /// documented default, which is on.
    #[serde(default = "default_flash_live_follows")]
    pub flash_live_follows: bool,
    /// Raise a Windows toast with the channel, game, and viewers when a followed
    /// channel goes live while the window is out of sight. One per live session.
    #[serde(default = "default_notify_live_toasts")]
    pub notify_live_toasts: bool,
    /// Mute or unmute the focused player with Ctrl+Alt+M while Spectate is in
    /// the background. Off by default, so Spectate claims no chord until the
    /// viewer asks.
    pub global_mute_hotkey: bool,
    /// Per-channel choices, keyed by the normalized channel login. A load
    /// prunes it, and a save writes at most `MAX_CHANNEL_PREFS` of it.
    #[serde(default)]
    pub channel_prefs: BTreeMap<String, ChannelPrefs>,
    /// The last stamp handed to a `ChannelPrefs` entry or a saved VOD position.
    /// It orders those two maps only, so each cap can drop the entry used
    /// longest ago.
    #[serde(default)]
    pub channel_clock: u64,
    /// Start each channel on the quality last picked there. Off starts every
    /// channel on Auto.
    pub remember_quality: bool,
    /// Move to the next live followed channel when the watched stream goes
    /// offline. Off by default, so playback stays where the viewer put it.
    pub auto_next: bool,
    /// Record a channel in the watch history once it has played for more than
    /// 30 seconds. Older files without the key get the documented default, on.
    #[serde(default = "default_record_history")]
    pub record_history: bool,
    /// Channels watched for more than 30 seconds, newest first. A load and a
    /// save both cap it, so a hand-edited file cannot grow without bound.
    #[serde(default)]
    pub watch_history: Vec<WatchEntry>,
    /// Record watch time per day and per channel. On by default; off records
    /// nothing new and keeps the totals already there.
    #[serde(default = "default_watch_tracking")]
    pub watch_tracking: bool,
    /// Watch time totals for the profiles page. A load and a save both cap it.
    #[serde(default)]
    pub watch_stats: WatchStats,
    /// The first-launch tour was skipped or finished. `Settings::default()` is
    /// true so an existing settings file never shows the tour; a fresh install
    /// is detected by the missing file and sets this false.
    pub onboarding_done: bool,
    /// Channels the viewer pinned, as normalized logins. They lead the followed
    /// list: live favourites first, then offline favourites.
    #[serde(default)]
    pub favorite_channels: BTreeSet<String>,
    /// The viewer's own chords, keyed by the shortcut's action id. A missing id
    /// uses the shipped chord. The app drops anything it cannot use on load.
    #[serde(default)]
    pub keys: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelPrefs {
    /// Twitch rendition id last chosen on this channel.
    pub quality: Option<String>,
    /// Last volume above zero, in the player's 0..=100 range.
    pub volume: Option<f32>,
    /// This channel's own mute. It overrides the global mute when set.
    pub muted: Option<bool>,
    /// The `Settings::channel_clock` stamp of the last write here. A file from
    /// before the stamp existed loads as zero, which makes it the first entry
    /// the cap drops.
    pub used: u64,
}

/// One channel watched for at least 30 seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchEntry {
    /// The login the app played, normalized.
    pub channel: String,
    /// Unix seconds when playback started.
    #[serde(default)]
    pub started_at: u64,
    /// How long it played, in whole seconds.
    #[serde(default)]
    pub seconds: u64,
    /// The last VOD position in seconds, when a VOD was playing.
    #[serde(default)]
    pub vod_position: Option<f64>,
}

/// Local watch time totals: seconds per local day for the activity chart and
/// seconds per channel for the streamer list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchStats {
    pub days: BTreeMap<String, u64>,
    pub channels: BTreeMap<String, u64>,
}

impl WatchStats {
    /// Add seconds to one day and one channel. Blank names and zero seconds are
    /// ignored, and both maps are capped after every write.
    pub fn add(&mut self, day: &str, channel: &str, seconds: u64) {
        let day = day.trim();
        let channel = channel_key(channel);
        if day.is_empty() || channel.is_empty() || seconds == 0 {
            return;
        }
        *self.days.entry(day.to_string()).or_insert(0) += seconds;
        *self.channels.entry(channel).or_insert(0) += seconds;
        self.cap();
    }

    /// The channel totals, largest first, with the name as the tie breaker.
    pub fn sorted_channels(&self) -> Vec<(String, u64)> {
        let mut rows: Vec<(String, u64)> = self
            .channels
            .iter()
            .filter(|(channel, seconds)| !channel.is_empty() && **seconds > 0)
            .map(|(channel, seconds)| (channel.clone(), *seconds))
            .collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        rows
    }

    pub fn total_seconds(&self) -> u64 {
        self.days.values().sum()
    }

    pub fn is_empty(&self) -> bool {
        self.days.is_empty() && self.channels.is_empty()
    }

    pub fn clear(&mut self) {
        self.days.clear();
        self.channels.clear();
    }

    /// Drop junk rows, normalize channel keys, and apply both caps. A
    /// hand-edited file cannot grow the settings file without bound.
    pub fn sanitize(&mut self) {
        self.days
            .retain(|day, seconds| !day.trim().is_empty() && *seconds > 0);
        self.channels
            .retain(|channel, seconds| !channel_key(channel).is_empty() && *seconds > 0);
        let channels = std::mem::take(&mut self.channels);
        for (channel, seconds) in channels {
            *self.channels.entry(channel_key(&channel)).or_insert(0) += seconds;
        }
        self.cap();
    }

    /// Keep the newest days and the channels with the largest totals.
    fn cap(&mut self) {
        while self.days.len() > MAX_WATCH_DAYS {
            let Some(oldest) = self.days.keys().next().cloned() else {
                break;
            };
            self.days.remove(&oldest);
        }
        while self.channels.len() > MAX_WATCH_CHANNELS {
            let Some(smallest) = self
                .channels
                .iter()
                .min_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(channel, _)| channel.clone())
            else {
                break;
            };
            self.channels.remove(&smallest);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VodHistoryEntry {
    pub id: String,
    pub channel: String,
    pub title: String,
    pub length_seconds: u64,
    pub published_at: String,
    pub thumbnail_url: String,
    pub game: Option<String>,
}

/// Normalized key for per-channel settings.
pub fn channel_key(channel: &str) -> String {
    channel.trim().trim_start_matches('#').to_ascii_lowercase()
}

/// Put `name` at the front of the recent emote list. A repeat moves up instead
/// of appearing twice, and the oldest entry goes past the cap.
pub fn remember_emote(recent: &mut Vec<String>, name: &str) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    recent.retain(|existing| existing != name);
    recent.insert(0, name.to_string());
    recent.truncate(RECENT_EMOTES_MAX);
}

/// Put `query` at the front of the recent channel searches. A repeat moves up
/// instead of appearing twice, and the oldest entry goes past the cap. A blank
/// query or one with control characters is ignored.
pub fn remember_search(recent: &mut Vec<String>, query: &str) {
    let query = query.trim();
    if query.is_empty() || query.chars().any(char::is_control) {
        return;
    }
    let query: String = query.chars().take(MAX_SEARCH_CHARS).collect();
    recent.retain(|existing| !existing.eq_ignore_ascii_case(&query));
    recent.insert(0, query);
    recent.truncate(RECENT_SEARCHES_MAX);
}

/// Add or remove an emote favourite. A new name goes at the end, so the list
/// keeps the order the viewer added them in. Returns whether the name is now a
/// favourite.
pub fn toggle_favorite_emote(favorites: &mut Vec<String>, name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    if let Some(index) = favorites.iter().position(|existing| existing == name) {
        favorites.remove(index);
        false
    } else {
        if favorites.len() >= FAVORITE_EMOTES_MAX {
            favorites.remove(0);
        }
        favorites.push(name.to_string());
        true
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            channel: String::new(),
            window: None,
            volume: default_volume(),
            muted: false,
            hardware_decode: DEFAULT_HARDWARE_DECODE,
            hls_proxy: !cfg!(debug_assertions),
            dvr_window: DEFAULT_DVR_WINDOW,
            live_delay: LiveDelay::Normal,
            captions: false,
            caption_position: 2,
            caption_size: 100,
            caption_alignment: 1,
            audio_only: false,
            twitch_client_id: String::new(),
            last_identity: None,
            sidebar_collapsed: false,
            space_pause_hint_seen: false,
            notes_version: String::new(),
            vod_positions: HashMap::new(),
            vod_position_used: HashMap::new(),
            vod_history: Vec::new(),
            recent_emotes: Vec::new(),
            favorite_emotes: Vec::new(),
            recent_searches: Vec::new(),
            vod_resume: true,
            vod_skip_muted: false,
            vod_chat: false,
            chat_density: DEFAULT_CHAT_SCALE,
            chat_width: DEFAULT_CHAT_WIDTH,
            chat_timestamps: DEFAULT_CHAT_TIMESTAMPS,
            chat_filters: ChatFilters::default(),
            time_remaining: false,
            resume_last_channel: true,
            flash_live_follows: DEFAULT_FLASH_LIVE_FOLLOWS,
            notify_live_toasts: DEFAULT_NOTIFY_LIVE_TOASTS,
            global_mute_hotkey: false,
            auto_next: false,
            record_history: default_record_history(),
            watch_history: Vec::new(),
            watch_tracking: default_watch_tracking(),
            watch_stats: WatchStats::default(),
            onboarding_done: true,
            channel_prefs: BTreeMap::new(),
            channel_clock: 0,
            remember_quality: DEFAULT_REMEMBER_QUALITY,
            favorite_channels: BTreeSet::new(),
            keys: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The client id Twitch sign-in uses: the viewer's own saved id when one
    /// is set, else the built-in Spectate app id.
    pub fn client_id(&self) -> &str {
        let saved = self.twitch_client_id.trim();
        if saved.is_empty() {
            DEFAULT_TWITCH_CLIENT_ID
        } else {
            saved
        }
    }

    /// The player accepts 0..=MAX_VOLUME. A corrupt settings file must not silence playback.
    pub fn sane_volume(&self) -> f32 {
        if self.volume.is_finite() && (0.0..=MAX_VOLUME).contains(&self.volume) {
            self.volume
        } else {
            default_volume()
        }
    }

    /// Make every loaded setting safe to render. A hand-edited or corrupt
    /// settings file must not produce invalid layout.
    fn sanitize(&mut self) {
        self.channel = channel_key(&self.channel)
            .chars()
            .take(MAX_CHANNEL_CHARS)
            .collect();
        if !self.volume.is_finite() || !(0.0..=MAX_VOLUME).contains(&self.volume) {
            self.volume = default_volume();
        }
        self.chat_density = sane_chat_density(self.chat_density);
        self.chat_width = sane_chat_width(self.chat_width);
        self.chat_filters.logins = self
            .chat_filters
            .logins
            .chars()
            .take(MAX_CHAT_HIDDEN_LOGINS)
            .collect();
        if !DVR_WINDOW_SECONDS.contains(&self.dvr_window) {
            self.dvr_window = DEFAULT_DVR_WINDOW;
        }
        self.prune_vod_positions(None);
        self.prune_channel_prefs();
        // A hand-edited or oversized list is cut on load, and junk rows go, so
        // the sidebar never renders an entry it cannot name or time.
        self.watch_history.retain(|entry| {
            !channel_key(&entry.channel).is_empty()
                && entry.seconds > 0
                && entry
                    .vod_position
                    .is_none_or(|position| position.is_finite() && position >= 0.0)
        });
        self.watch_history.truncate(MAX_WATCH_HISTORY);
        self.watch_stats.sanitize();
        // A hand-edited list cannot grow without bound or carry a name the
        // picker would show as an empty cell.
        self.recent_emotes.retain(|name| !name.trim().is_empty());
        self.recent_emotes.truncate(RECENT_EMOTES_MAX);
        // Recent searches are trimmed, deduplicated without case, and capped
        // through the same rule the UI records them with.
        let mut searches = Vec::new();
        for query in self.recent_searches.drain(..).rev() {
            remember_search(&mut searches, &query);
        }
        self.recent_searches = searches;
        // Favourites keep the order they were added in, so a hand-edited file
        // cannot duplicate a name or grow past the cap.
        let mut favorites = Vec::new();
        for name in self.favorite_emotes.drain(..) {
            let name = name.trim();
            if !name.is_empty() && !favorites.iter().any(|existing| existing == name) {
                favorites.push(name.to_string());
            }
        }
        self.favorite_emotes = favorites;
        self.favorite_emotes.truncate(FAVORITE_EMOTES_MAX);

        for prefs in self.channel_prefs.values_mut() {
            if prefs
                .volume
                .is_some_and(|volume| !volume.is_finite() || !(0.0..=MAX_VOLUME).contains(&volume))
            {
                prefs.volume = None;
            }
        }
    }

    /// Remember a VOD's playhead and keep the map bounded. `id` is never the
    /// entry removed: the viewer is watching it right now.
    pub fn set_vod_position(&mut self, id: &str, position: f64) {
        self.vod_positions.insert(id.to_string(), position);
        self.channel_clock = self.channel_clock.saturating_add(1);
        self.vod_position_used
            .insert(id.to_string(), self.channel_clock);
        self.prune_vod_positions(Some(id));
    }

    /// Record one finished watch. Newest first, capped, and a no-op while
    /// recording is off or watch tracking is off, which leaves the entries
    /// already there in place.
    pub fn record_watch(&mut self, entry: WatchEntry) {
        if !self.record_history || !self.watch_tracking {
            return;
        }
        self.watch_history.insert(0, entry);
        self.watch_history.truncate(MAX_WATCH_HISTORY);
    }

    /// Drop every watch history entry. Saved VOD positions stay, so a VOD
    /// reopened from a channel row still resumes.
    pub fn clear_watch_history(&mut self) {
        self.watch_history.clear();
    }

    /// Record playback seconds on one local day for one channel. Returns false
    /// and records nothing while tracking is off, so opting out stops new data
    /// without dropping what is already there.
    pub fn add_watch_time(&mut self, day: &str, channel: &str, seconds: u64) -> bool {
        if !self.watch_tracking
            || seconds == 0
            || day.trim().is_empty()
            || channel_key(channel).is_empty()
        {
            return false;
        }
        self.watch_stats.add(day, channel, seconds);
        true
    }

    /// Drop the profiles page totals. The sidebar watch history and saved VOD
    /// positions stay.
    pub fn clear_watch_stats(&mut self) {
        self.watch_stats.clear();
    }

    /// Remove all sidebar sessions for one channel, keeping VOD positions.
    pub fn remove_watch_channel(&mut self, channel: &str) -> bool {
        let before = self.watch_history.len();
        self.watch_history
            .retain(|entry| !entry.channel.eq_ignore_ascii_case(channel));
        self.watch_history.len() != before
    }

    /// Past the cap the position watched longest ago goes, so a video the
    /// viewer came back to keeps its place over one opened once. A position
    /// saved before the watch stamp existed counts as the oldest. `keep` is the
    /// video playing now and is never removed. The UI intentionally keeps a
    /// position after its history row is removed, which is why this is not
    /// pruned by `vod_history`.
    fn prune_vod_positions(&mut self, keep: Option<&str>) {
        // A position removed through the map itself leaves its stamp behind.
        self.vod_position_used
            .retain(|id, _| self.vod_positions.contains_key(id));
        while self.vod_positions.len() > MAX_VOD_POSITIONS {
            let old = self
                .vod_positions
                .keys()
                .filter(|key| Some(key.as_str()) != keep)
                .min_by_key(|key| {
                    (
                        self.vod_position_used
                            .get(key.as_str())
                            .copied()
                            .unwrap_or(0),
                        key.as_str(),
                    )
                })
                .cloned();
            match old {
                Some(key) => {
                    self.vod_positions.remove(&key);
                    self.vod_position_used.remove(&key);
                }
                None => break,
            }
        }
    }

    /// One entry per channel ever tuned would grow the settings file for the
    /// life of the install. Past the cap the least recently used entry goes,
    /// which keeps the channels the viewer actually watches. The channel being
    /// played is never the one removed.
    fn prune_channel_prefs(&mut self) {
        let keep = self.channel.clone();
        while self.channel_prefs.len() > MAX_CHANNEL_PREFS {
            let old = self
                .channel_prefs
                .iter()
                .filter(|(key, _)| key.as_str() != keep.as_str())
                .min_by_key(|(key, prefs)| (prefs.used, key.as_str()))
                .map(|(key, _)| key.clone());
            match old {
                Some(key) => {
                    self.channel_prefs.remove(&key);
                }
                None => break,
            }
        }
    }

    /// The prefs for one channel, stamped as just used. Every write goes
    /// through here so the cap drops the channel nobody has touched for the
    /// longest rather than an arbitrary one.
    pub fn channel_prefs_mut(&mut self, channel: &str) -> &mut ChannelPrefs {
        self.channel_clock = self.channel_clock.saturating_add(1);
        let stamp = self.channel_clock;
        let prefs = self.channel_prefs.entry(channel_key(channel)).or_default();
        prefs.used = stamp;
        prefs
    }

    /// Save the rendition the viewer picked on a channel. It is this channel's
    /// starting quality until the pick is cleared.
    pub fn remember_quality(&mut self, channel: &str, quality: &str) {
        self.channel_prefs_mut(channel).quality = Some(quality.to_string());
        self.prune_channel_prefs();
    }

    /// Drop one channel's saved rendition, so its next watch starts on the
    /// automatic pick. A volume or mute set on the channel stays.
    pub fn forget_quality(&mut self, channel: &str) {
        let key = channel_key(channel);
        let Some(prefs) = self.channel_prefs.get_mut(&key) else {
            return;
        };
        prefs.quality = None;
        if prefs.volume.is_none() && prefs.muted.is_none() {
            self.channel_prefs.remove(&key);
        }
    }

    /// Put every setting back to the built-in default. What the viewer made
    /// stays: the saved window, the login, the last channel, watch history,
    /// saved VOD positions, favourites, and per-channel choices.
    pub fn reset_to_defaults(&mut self) {
        let kept = std::mem::take(self);
        *self = Self {
            channel: kept.channel,
            window: kept.window,
            twitch_client_id: kept.twitch_client_id,
            last_identity: kept.last_identity,
            vod_positions: kept.vod_positions,
            vod_position_used: kept.vod_position_used,
            vod_history: kept.vod_history,
            watch_history: kept.watch_history,
            watch_tracking: kept.watch_tracking,
            watch_stats: kept.watch_stats,
            onboarding_done: kept.onboarding_done,
            channel_prefs: kept.channel_prefs,
            channel_clock: kept.channel_clock,
            favorite_channels: kept.favorite_channels,
            favorite_emotes: kept.favorite_emotes,
            ..Self::default()
        };
    }
}

/// A saved window: its restore size, where it sat on screen, and whether it
/// was maximized. Files written before the place was saved hold only the size,
/// so the origin is optional.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: f32,
    pub height: f32,
    /// Screen origin in logical pixels.
    #[serde(default)]
    pub x: Option<f32>,
    #[serde(default)]
    pub y: Option<f32>,
    /// The window was maximized when it was last saved. The size and origin are
    /// then the rectangle it returns to when it is unmaximized.
    #[serde(default)]
    pub maximized: bool,
}

impl WindowSize {
    /// Returns the window if its size and origin are finite and within a usable
    /// range.
    pub fn sane(self) -> Option<Self> {
        let in_range =
            |value: f32, min: f32| value.is_finite() && (min..=MAX_WINDOW_SIZE).contains(&value);
        let placed = self.x.is_none_or(f32::is_finite) && self.y.is_none_or(f32::is_finite);
        (in_range(self.width, MIN_WINDOW_WIDTH)
            && in_range(self.height, MIN_WINDOW_HEIGHT)
            && placed)
            .then_some(self)
    }
}

/// `%APPDATA%\Spectate`, or `config` beside the executable when a
/// `portable.txt` marker sits there, or the current directory when APPDATA is
/// unset.
pub fn config_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    resolve_config_dir(exe_dir, std::env::var_os("APPDATA").map(PathBuf::from))
}

/// The portable choice depends only on the executable's folder and APPDATA, so
/// it can be tested without touching either.
fn resolve_config_dir(exe_dir: Option<PathBuf>, appdata: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = exe_dir.filter(|dir| dir.join(PORTABLE_MARKER).is_file()) {
        return dir.join(PORTABLE_DIR);
    }
    appdata.unwrap_or_else(|| PathBuf::from(".")).join(APP_DIR)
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
    let mut settings: Settings = serde_json::from_str(&text).map_err(LoadError::Parse)?;
    settings.sanitize();
    Ok(settings)
}

/// Copies the settings at `path` to `settings.json.bak` beside it, before a
/// replacement writes over the only copy. Returns the copy's path, or None
/// when there was nothing to copy. A failed copy is an error, so the caller
/// keeps the current file instead of overwriting it.
pub fn backup(path: &Path) -> io::Result<Option<PathBuf>> {
    if !path.is_file() {
        return Ok(None);
    }
    let copy = path.with_extension("json.bak");
    fs::copy(path, &copy)?;
    Ok(Some(copy))
}

static SAVE_LOCK: Mutex<()> = Mutex::new(());

pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    // The debounced writer, the shutdown flush, and an import or export can
    // overlap. They all use one temp path, so serialize the write and rename.
    let _guard = SAVE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    // Cap the copy on disk even when the live map is over the limit, so a
    // long session cannot grow the file.
    let mut capped = settings.clone();
    capped.prune_channel_prefs();
    // The same bound on the copy, so a live list over the cap never grows the
    // file even if the write happens between a record and the next load.
    capped.watch_history.truncate(MAX_WATCH_HISTORY);
    capped.watch_stats.sanitize();
    capped.recent_emotes.truncate(RECENT_EMOTES_MAX);
    capped.favorite_emotes.truncate(FAVORITE_EMOTES_MAX);
    capped.recent_searches.truncate(RECENT_SEARCHES_MAX);
    let json = serde_json::to_vec_pretty(&capped).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(&json)?;
    // The rename can reach disk before the data without this flush, which
    // leaves a zero-length settings file after a power loss.
    file.sync_all()?;
    drop(file);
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

    fn sized(width: f32, height: f32) -> WindowSize {
        WindowSize {
            width,
            height,
            x: None,
            y: None,
            maximized: false,
        }
    }

    #[test]
    fn a_settings_file_without_the_global_mute_key_keeps_the_hotkey_off() {
        let mut value = serde_json::to_value(Settings::default()).expect("settings serialize");
        value
            .as_object_mut()
            .expect("settings are an object")
            .remove("global_mute_hotkey");
        let loaded: Settings = serde_json::from_value(value).expect("old file loads");
        assert!(!loaded.global_mute_hotkey);

        let on = Settings {
            global_mute_hotkey: true,
            ..Settings::default()
        };
        let text = serde_json::to_string(&on).expect("settings serialize");
        let back: Settings = serde_json::from_str(&text).expect("settings load");
        assert!(back.global_mute_hotkey);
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
                x: Some(-1600.0),
                y: Some(80.0),
                maximized: true,
            }),
            volume: 35.0,
            muted: true,
            hardware_decode: false,
            hls_proxy: false,
            dvr_window: 300,
            live_delay: LiveDelay::Large,
            captions: true,
            caption_position: 0,
            caption_size: 150,
            caption_alignment: 2,
            audio_only: true,
            twitch_client_id: "abc123".to_string(),
            last_identity: Some(LastIdentity {
                login: "viewer".to_string(),
                display_name: "Viewer".to_string(),
                avatar_url: "https://example.test/avatar.png".to_string(),
                created_at: "2014-09-12T01:23:45Z".to_string(),
            }),
            sidebar_collapsed: true,
            space_pause_hint_seen: true,
            notes_version: "0.1.40".to_string(),
            vod_positions: HashMap::from([("2943617316".to_string(), 1800.0)]),
            vod_position_used: HashMap::from([("2943617316".to_string(), 1)]),
            vod_history: vec![VodHistoryEntry {
                id: "2943617316".to_string(),
                channel: "shroud".to_string(),
                title: "Late night raid".to_string(),
                length_seconds: 7200,
                published_at: "2026-11-20T02:00:00Z".to_string(),
                thumbnail_url: "https://example.test/thumb.jpg".to_string(),
                game: Some("Escape from Tarkov".to_string()),
            }],
            recent_emotes: vec!["Kappa".to_string(), "Wave".to_string()],
            favorite_emotes: vec!["Kappa".to_string()],
            recent_searches: vec!["tarik".to_string(), "shroud".to_string()],
            vod_resume: false,
            vod_skip_muted: true,
            vod_chat: true,
            chat_density: 13.5,
            chat_width: 360.0,
            chat_timestamps: true,
            time_remaining: true,
            resume_last_channel: false,
            flash_live_follows: false,
            notify_live_toasts: true,
            global_mute_hotkey: true,
            record_history: true,
            watch_history: vec![WatchEntry {
                channel: "shroud".to_string(),
                started_at: 1_763_000_000,
                seconds: 95,
                vod_position: None,
            }],
            channel_prefs: BTreeMap::from([(
                "tarik".to_string(),
                ChannelPrefs {
                    quality: Some("720p60".to_string()),
                    volume: Some(55.0),
                    muted: Some(false),
                    used: 1,
                },
            )]),
            channel_clock: 1,
            remember_quality: false,
            auto_next: true,
            favorite_channels: BTreeSet::from(["Tarik".to_string()]),
            keys: BTreeMap::from([("pause".to_string(), vec!["J".to_string()])]),
            watch_tracking: false,
            watch_stats: WatchStats {
                days: BTreeMap::from([("2026-12-15".to_string(), 3600)]),
                channels: BTreeMap::from([("shroud".to_string(), 3600)]),
            },
            onboarding_done: true,
            chat_filters: Default::default(),
        };

        save(&path, &settings).unwrap();
        assert_eq!(load(&path).unwrap(), settings);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recent_emotes_survive_save_and_load() {
        let dir = temp_dir("recent-emotes");
        let path = dir.join("settings.json");
        let settings = Settings {
            recent_emotes: vec!["Kappa".to_string(), "Wave".to_string()],
            ..Settings::default()
        };

        save(&path, &settings).unwrap();

        assert_eq!(load(&path).unwrap().recent_emotes, settings.recent_emotes);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_pick_moves_to_the_front_and_the_list_stays_capped() {
        let mut recent = vec!["Wave".to_string(), "Kappa".to_string()];

        remember_emote(&mut recent, "Kappa");
        assert_eq!(recent, vec!["Kappa".to_string(), "Wave".to_string()]);

        remember_emote(&mut recent, "  ");
        assert_eq!(recent.len(), 2, "a blank name is ignored");

        for index in 0..RECENT_EMOTES_MAX + 5 {
            remember_emote(&mut recent, &format!("Emote{index}"));
        }
        assert_eq!(recent.len(), RECENT_EMOTES_MAX);
        assert_eq!(recent[0], format!("Emote{}", RECENT_EMOTES_MAX + 4));
    }

    #[test]
    fn a_settings_file_without_recent_emotes_loads_an_empty_list() {
        let dir = temp_dir("no-recent");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"tarik"}"#).unwrap();

        assert!(load(&path).unwrap().recent_emotes.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn favorite_emotes_survive_save_and_load() {
        let dir = temp_dir("favorite-emotes");
        let path = dir.join("settings.json");
        let settings = Settings {
            favorite_emotes: vec!["Kappa".to_string(), "Wave".to_string()],
            ..Settings::default()
        };

        save(&path, &settings).unwrap();

        assert_eq!(
            load(&path).unwrap().favorite_emotes,
            settings.favorite_emotes
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_favorite_toggle_adds_in_order_and_removes() {
        let mut favorites = Vec::new();

        assert!(toggle_favorite_emote(&mut favorites, "Kappa"));
        assert!(toggle_favorite_emote(&mut favorites, "Wave"));
        assert_eq!(favorites, vec!["Kappa".to_string(), "Wave".to_string()]);

        assert!(!toggle_favorite_emote(&mut favorites, "Kappa"));
        assert_eq!(favorites, vec!["Wave".to_string()]);

        assert!(!toggle_favorite_emote(&mut favorites, "  "));
        assert_eq!(favorites, vec!["Wave".to_string()]);
    }

    #[test]
    fn a_favorite_at_the_cap_drops_the_oldest() {
        let mut favorites: Vec<String> = (0..FAVORITE_EMOTES_MAX)
            .map(|index| format!("Emote{index}"))
            .collect();

        assert!(toggle_favorite_emote(&mut favorites, "New"));

        assert_eq!(favorites.len(), FAVORITE_EMOTES_MAX);
        assert_eq!(favorites[0], "Emote1");
        assert_eq!(favorites.last().unwrap(), "New");
    }

    #[test]
    fn recent_searches_move_to_front_dedupe_and_cap() {
        let mut recent = vec!["Wave".to_string(), "Kappa".to_string()];

        remember_search(&mut recent, "  kappa ");
        assert_eq!(
            recent,
            vec!["kappa".to_string(), "Wave".to_string()],
            "a case-insensitive repeat moves to the front"
        );

        remember_search(&mut recent, "   ");
        remember_search(&mut recent, "bad\nquery");
        assert_eq!(recent.len(), 2, "blank and control rows are ignored");

        for index in 0..RECENT_SEARCHES_MAX + 5 {
            remember_search(&mut recent, &format!("query{index}"));
        }
        assert_eq!(recent.len(), RECENT_SEARCHES_MAX);
        assert_eq!(recent[0], format!("query{}", RECENT_SEARCHES_MAX + 4));

        remember_search(&mut recent, &"x".repeat(MAX_SEARCH_CHARS + 10));
        assert_eq!(recent[0].chars().count(), MAX_SEARCH_CHARS);
    }

    #[test]
    fn recent_searches_survive_save_and_load_and_sanitize() {
        let dir = temp_dir("recent-searches");
        let path = dir.join("settings.json");
        let settings = Settings {
            recent_searches: vec![
                " Tarik ".to_string(),
                "tarik".to_string(),
                "".to_string(),
                "bad\nline".to_string(),
                "shroud".to_string(),
            ],
            ..Settings::default()
        };

        save(&path, &settings).unwrap();
        let loaded = load(&path).unwrap();

        assert_eq!(
            loaded.recent_searches,
            vec!["Tarik".to_string(), "shroud".to_string()]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_settings_file_without_recent_searches_loads_an_empty_list() {
        let dir = temp_dir("no-recent-searches");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"tarik"}"#).unwrap();

        assert!(load(&path).unwrap().recent_searches.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_settings_file_without_favorite_emotes_loads_an_empty_list() {
        let dir = temp_dir("no-favorite-emotes");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"tarik"}"#).unwrap();

        assert!(load(&path).unwrap().favorite_emotes.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn favorite_emotes_are_trimmed_deduped_and_capped() {
        let mut settings = Settings {
            favorite_emotes: vec![
                " Kappa ".to_string(),
                "Wave".to_string(),
                "Kappa".to_string(),
                "  ".to_string(),
            ],
            ..Settings::default()
        };

        settings.sanitize();

        assert_eq!(
            settings.favorite_emotes,
            vec!["Kappa".to_string(), "Wave".to_string()]
        );

        for index in 0..FAVORITE_EMOTES_MAX + 5 {
            settings.favorite_emotes.push(format!("Emote{index}"));
        }
        settings.sanitize();

        assert_eq!(settings.favorite_emotes.len(), FAVORITE_EMOTES_MAX);
        assert_eq!(settings.favorite_emotes[0], "Kappa");
        assert_eq!(
            settings.favorite_emotes.last().unwrap(),
            &format!("Emote{}", FAVORITE_EMOTES_MAX - 3)
        );
    }

    /// A settings file written before the remembered account existed loads with
    /// no identity instead of failing the parse.
    #[test]
    fn old_settings_files_without_an_identity_still_load() {
        let dir = temp_dir("no-identity");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"tarik","volume":40.0}"#).unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.last_identity, None);
        assert_eq!(settings.channel, "tarik");

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A settings file written before the release notes existed loads with an
    /// empty version, so the first start after the update shows the notes.
    #[test]
    fn old_settings_files_load_with_no_notes_version() {
        let dir = temp_dir("no-notes-version");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"tarik","volume":40.0}"#).unwrap();

        let settings = load(&path).unwrap();
        assert!(settings.notes_version.is_empty());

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
        assert_eq!(settings.volume, 100.0);
        assert!(!settings.muted);
        assert!(settings.hardware_decode);
        assert_eq!(settings.dvr_window, DEFAULT_DVR_WINDOW);
        assert!(!settings.captions);
        assert_eq!(settings.caption_position, 2);
        assert_eq!(settings.caption_size, 100);
        assert_eq!(settings.caption_alignment, 1);
        assert!(settings.twitch_client_id.is_empty());
        assert_eq!(settings.client_id(), DEFAULT_TWITCH_CLIENT_ID);
        assert!(!settings.sidebar_collapsed);
        assert!(settings.vod_positions.is_empty());
        assert!(settings.vod_position_used.is_empty());
        assert!(settings.vod_history.is_empty());
        assert!(settings.vod_resume);
        assert!(!settings.vod_skip_muted);
        assert!(!settings.vod_chat);
        assert_eq!(settings.chat_density, 12.0);
        assert_eq!(settings.chat_width, 300.0);
        assert!(!settings.chat_timestamps);
        assert!(settings.chat_filters.hide_commands);
        assert!(!settings.chat_filters.hide_bots);
        assert!(!settings.chat_filters.hide_logins);
        assert!(settings.chat_filters.logins.is_empty());
        assert!(!settings.time_remaining);
        assert!(settings.resume_last_channel);
        assert!(settings.channel_prefs.is_empty());
        assert!(settings.remember_quality);
        assert!(settings.favorite_channels.is_empty());
        assert!(settings.watch_tracking);
        assert!(settings.watch_stats.is_empty());
        assert!(settings.onboarding_done);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// Each live delay choice names its seconds behind the edge and starts the
    /// load one segment deeper, so the player never sits on the edge.
    #[test]
    fn live_delay_choices_keep_their_runway_and_their_margin() {
        assert_eq!(LiveDelay::Small.start_index(), -2);
        assert_eq!(LiveDelay::Small.edge_margin_seconds(), 2.0);
        assert_eq!(LiveDelay::Normal.start_index(), -3);
        assert_eq!(LiveDelay::Normal.edge_margin_seconds(), 4.0);
        assert_eq!(LiveDelay::Large.start_index(), -5);
        assert_eq!(LiveDelay::Large.edge_margin_seconds(), 8.0);
    }

    /// A fresh load lands on the jump margin. The start index counts from the
    /// playlist tail, and the demuxer's playable end trails that tail by one
    /// 2 s segment, so a load sits `-start_index - 1` segments behind the end
    /// mpv reports, which is the margin a jump to live seeks to.
    #[test]
    fn a_load_lands_on_the_jump_margin() {
        const SEGMENT_SECONDS: f64 = 2.0;
        for choice in [LiveDelay::Small, LiveDelay::Normal, LiveDelay::Large] {
            let load_gap = (-f64::from(choice.start_index()) - 1.0) * SEGMENT_SECONDS;
            assert_eq!(load_gap, choice.edge_margin_seconds(), "{choice:?}");
        }
    }

    #[test]
    fn a_saved_client_id_wins_over_the_built_in_one() {
        let mut settings = Settings::default();
        assert_eq!(settings.client_id(), DEFAULT_TWITCH_CLIENT_ID);
        settings.twitch_client_id = "myownclientid".to_string();
        assert_eq!(settings.client_id(), "myownclientid");
        // Whitespace around a saved id is ignored, and a blank id falls back.
        settings.twitch_client_id = "  myownclientid  ".to_string();
        assert_eq!(settings.client_id(), "myownclientid");
        settings.twitch_client_id = "  ".to_string();
        assert_eq!(settings.client_id(), DEFAULT_TWITCH_CLIENT_ID);
    }

    /// A settings file written before the choice existed keeps today's 4 s.
    #[test]
    fn a_settings_file_without_a_live_delay_loads_as_normal() {
        let dir = temp_dir("live-delay-missing");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"tarik"}"#).unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.live_delay, LiveDelay::Normal);
        assert_eq!(settings.live_delay.edge_margin_seconds(), 4.0);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A name this build does not know falls back instead of failing the whole
    /// settings load.
    #[test]
    fn an_unknown_live_delay_loads_as_normal() {
        let dir = temp_dir("live-delay-unknown");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"tarik","live_delay":"huge"}"#).unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.live_delay, LiveDelay::Normal);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A hand-edited or older DVR value that is not one of the three choices
    /// falls back to the normal window instead of reaching the proxy.
    #[test]
    fn an_unknown_dvr_window_loads_as_normal() {
        let dir = temp_dir("dvr-window");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"channel":"tarik","dvr_window":42}"#).unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.dvr_window, DEFAULT_DVR_WINDOW);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A settings file written before the quality memory existed loads with it
    /// on, so a viewer who upgrades keeps the behaviour they had.
    #[test]
    fn old_settings_files_start_with_the_quality_memory_on() {
        let dir = temp_dir("quality-memory");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &path,
            r#"{"channel":"tarik","channel_prefs":{"tarik":{"quality":"720p60"}}}"#,
        )
        .unwrap();

        let settings = load(&path).unwrap();
        assert!(settings.remember_quality);
        assert_eq!(
            settings.channel_prefs["tarik"].quality.as_deref(),
            Some("720p60")
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn channel_keys_are_normalized() {
        assert_eq!(channel_key(" Tarik "), "tarik");
        assert_eq!(channel_key("#TARIK"), "tarik");
    }

    #[test]
    fn a_huge_channel_setting_is_normalized_and_clamped() {
        let mut settings = Settings {
            channel: format!("#{}", "A".repeat(1000)),
            ..Settings::default()
        };

        settings.sanitize();

        assert_eq!(settings.channel, "a".repeat(MAX_CHANNEL_CHARS));
    }

    #[test]
    fn vod_positions_are_capped_and_keep_the_current_video() {
        let mut settings = Settings::default();
        for index in 0..MAX_VOD_POSITIONS {
            settings.set_vod_position(&format!("video-{index}"), index as f64);
        }
        assert_eq!(settings.vod_positions.len(), MAX_VOD_POSITIONS);

        settings.set_vod_position("current", 42.0);

        assert_eq!(settings.vod_positions.len(), MAX_VOD_POSITIONS);
        assert_eq!(settings.vod_positions.get("current"), Some(&42.0));
    }

    /// Over the cap the position watched longest ago goes, and only the cap
    /// stays.
    #[test]
    fn the_cap_drops_the_position_watched_longest_ago() {
        let mut settings = Settings::default();
        for index in 0..=MAX_VOD_POSITIONS {
            settings.set_vod_position(&format!("video-{index}"), index as f64);
        }

        assert_eq!(settings.vod_positions.len(), MAX_VOD_POSITIONS);
        assert!(!settings.vod_positions.contains_key("video-0"));
        assert!(settings.vod_positions.contains_key("video-1"));
        assert!(
            settings
                .vod_positions
                .contains_key(&format!("video-{MAX_VOD_POSITIONS}"))
        );
    }

    /// The video playing now stays even when it is the oldest entry, and the
    /// oldest one that is not playing goes instead.
    #[test]
    fn the_video_playing_now_is_never_the_one_dropped() {
        let mut settings = Settings::default();
        for index in 0..MAX_VOD_POSITIONS {
            settings.set_vod_position(&format!("video-{index}"), index as f64);
        }

        // No stamp, so the cap would take this one first were it not playing.
        settings.vod_positions.insert("playing".to_string(), 120.0);
        settings.prune_vod_positions(Some("playing"));

        assert_eq!(settings.vod_positions.len(), MAX_VOD_POSITIONS);
        assert_eq!(settings.vod_positions.get("playing"), Some(&120.0));
        assert!(!settings.vod_positions.contains_key("video-0"));
    }

    /// A video watched again is newer than one opened once, even when it was
    /// added first, so the cap keeps the one the viewer went back to.
    #[test]
    fn a_video_watched_again_outlives_one_left_behind() {
        let mut settings = Settings::default();
        for index in 0..MAX_VOD_POSITIONS {
            settings.set_vod_position(&format!("video-{index}"), index as f64);
        }

        settings.set_vod_position("video-0", 1800.0);
        settings.set_vod_position("video-new", 30.0);

        assert_eq!(settings.vod_positions.len(), MAX_VOD_POSITIONS);
        assert_eq!(settings.vod_positions.get("video-0"), Some(&1800.0));
        assert!(!settings.vod_positions.contains_key("video-1"));
    }

    /// A file from before the watch stamp keeps its positions, and it is the
    /// untimed ones the cap drops once it has to.
    #[test]
    fn saved_positions_without_a_watch_stamp_still_load() {
        let dir = temp_dir("position-stamp-missing");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            &path,
            r#"{"vod_positions": {"2943617316": 1800.0, "2943617317": 90.0}}"#,
        )
        .unwrap();
        let settings = load(&path).unwrap();
        assert_eq!(settings.vod_positions.get("2943617316"), Some(&1800.0));
        assert_eq!(settings.vod_positions.get("2943617317"), Some(&90.0));
        assert!(settings.vod_position_used.is_empty());

        let positions = (0..MAX_VOD_POSITIONS + 2)
            .map(|index| format!("\"video-{index}\": {index}.0"))
            .collect::<Vec<_>>()
            .join(",");
        fs::write(&path, format!(r#"{{"vod_positions": {{{positions}}}}}"#)).unwrap();
        let mut settings = load(&path).unwrap();
        assert_eq!(settings.vod_positions.len(), MAX_VOD_POSITIONS);

        // The next watch is stamped, and an untimed position is the one that
        // goes when the cap is over again.
        settings.set_vod_position("current", 42.0);
        assert_eq!(settings.vod_positions.len(), MAX_VOD_POSITIONS);
        assert_eq!(settings.vod_positions.get("current"), Some(&42.0));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_position_saved_before_close_survives_a_reload() {
        let dir = temp_dir("close-position");
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        settings.set_vod_position("2943617316", 1830.0);

        save(&path, &settings).unwrap();
        let loaded = load(&path).unwrap();

        assert_eq!(loaded.vod_positions.get("2943617316"), Some(&1830.0));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn loading_caps_an_oversized_position_map() {
        let dir = temp_dir("position-cap");
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        for index in 0..MAX_VOD_POSITIONS + 50 {
            settings
                .vod_positions
                .insert(format!("video-{index}"), index as f64);
        }

        save(&path, &settings).unwrap();
        let loaded = load(&path).unwrap();

        assert_eq!(loaded.vod_positions.len(), MAX_VOD_POSITIONS);
        fs::remove_dir_all(&dir).unwrap();
    }

    fn many_channel_prefs() -> Settings {
        let mut settings = Settings::default();
        for index in 0..MAX_CHANNEL_PREFS + 50 {
            settings.channel_prefs.insert(
                format!("channel-{index:03}"),
                ChannelPrefs {
                    quality: Some("720p60".to_string()),
                    used: index as u64,
                    ..ChannelPrefs::default()
                },
            );
        }
        settings
    }

    #[test]
    fn channel_prefs_stop_at_the_cap() {
        let mut settings = many_channel_prefs();

        settings.sanitize();

        assert_eq!(settings.channel_prefs.len(), MAX_CHANNEL_PREFS);
    }

    #[test]
    fn the_least_recently_used_channel_prefs_are_the_ones_dropped() {
        let mut settings = many_channel_prefs();

        settings.sanitize();

        assert!(!settings.channel_prefs.contains_key("channel-000"));
        assert!(!settings.channel_prefs.contains_key("channel-049"));
        assert!(settings.channel_prefs.contains_key("channel-050"));
        assert!(settings.channel_prefs.contains_key("channel-249"));
    }

    /// The file is written without `save`, so it really carries every entry.
    #[test]
    fn an_oversized_saved_channel_pref_map_still_loads() {
        let dir = temp_dir("channel-pref-cap");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, serde_json::to_string(&many_channel_prefs()).unwrap()).unwrap();

        let loaded = load(&path).unwrap();

        assert_eq!(loaded.channel_prefs.len(), MAX_CHANNEL_PREFS);
        assert!(loaded.channel_prefs.contains_key("channel-249"));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The rendition picked on a channel comes back after a restart, and a
    /// clear is gone after one.
    #[test]
    fn a_picked_quality_survives_a_save_and_a_load() {
        let dir = temp_dir("quality-round-trip");
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        settings.remember_quality("Tarik", "720p60");
        settings.remember_quality("shroud", "1080p60");

        save(&path, &settings).unwrap();
        let loaded = load(&path).unwrap();

        assert_eq!(
            loaded.channel_prefs["tarik"].quality.as_deref(),
            Some("720p60")
        );
        assert_eq!(
            loaded.channel_prefs["shroud"].quality.as_deref(),
            Some("1080p60")
        );

        settings.forget_quality("tarik");
        save(&path, &settings).unwrap();
        let cleared = load(&path).unwrap();

        assert!(!cleared.channel_prefs.contains_key("tarik"));
        assert_eq!(
            cleared.channel_prefs["shroud"].quality.as_deref(),
            Some("1080p60")
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Past the cap the channel used longest ago goes, not the lowest login.
    #[test]
    fn the_quality_map_keeps_the_two_hundred_most_recent_channels() {
        let mut settings = Settings::default();
        for index in 0..MAX_CHANNEL_PREFS + 50 {
            settings.remember_quality(&format!("channel-{index:03}"), "720p60");
        }

        assert_eq!(settings.channel_prefs.len(), MAX_CHANNEL_PREFS);
        assert!(!settings.channel_prefs.contains_key("channel-000"));
        assert!(!settings.channel_prefs.contains_key("channel-049"));
        assert!(settings.channel_prefs.contains_key("channel-249"));

        // A channel watched again becomes the newest entry, so the next
        // eviction takes the one after it instead.
        settings.remember_quality("channel-000", "480p");
        assert_eq!(settings.channel_prefs.len(), MAX_CHANNEL_PREFS);
        assert!(settings.channel_prefs.contains_key("channel-000"));
        assert!(!settings.channel_prefs.contains_key("channel-050"));
    }

    /// The channel being played is never the entry the cap drops.
    #[test]
    fn the_channel_being_played_keeps_its_quality() {
        let mut settings = Settings {
            channel: "channel-000".to_string(),
            ..Settings::default()
        };
        for index in 0..MAX_CHANNEL_PREFS + 5 {
            settings.remember_quality(&format!("channel-{index:03}"), "720p60");
        }

        assert_eq!(settings.channel_prefs.len(), MAX_CHANNEL_PREFS);
        assert!(settings.channel_prefs.contains_key("channel-000"));
    }

    /// Best available drops the rendition and leaves the rest of the channel.
    #[test]
    fn clearing_a_quality_keeps_the_volume_and_mute() {
        let mut settings = Settings::default();
        settings.remember_quality("tarik", "720p60");
        {
            let prefs = settings.channel_prefs_mut("tarik");
            prefs.volume = Some(40.0);
            prefs.muted = Some(true);
        }

        settings.forget_quality("Tarik");

        let prefs = &settings.channel_prefs["tarik"];
        assert_eq!(prefs.quality, None);
        assert_eq!(prefs.volume, Some(40.0));
        assert_eq!(prefs.muted, Some(true));

        let mut only_quality = Settings::default();
        only_quality.remember_quality("shroud", "1080p60");
        only_quality.forget_quality("shroud");
        assert!(only_quality.channel_prefs.is_empty());

        // Clearing a channel with nothing saved is not an error.
        only_quality.forget_quality("nobody");
        assert!(only_quality.channel_prefs.is_empty());
    }

    #[test]
    fn rejects_impossible_volumes() {
        let mut settings = Settings::default();
        assert_eq!(settings.sane_volume(), 100.0);

        settings.volume = -2.0;
        assert_eq!(settings.sane_volume(), 100.0);

        settings.volume = 130.0;
        assert_eq!(settings.sane_volume(), 100.0);
    }

    #[test]
    fn corrupt_chat_scale_is_sanitized_on_load() {
        let dir = temp_dir("chat-scale");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"chat_density": 99}"#).unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.chat_density, MAX_CHAT_SCALE);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn corrupt_chat_width_is_sanitized_on_load() {
        let dir = temp_dir("chat-width");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();

        for (written, expected) in [("900", MAX_CHAT_WIDTH), ("10", MIN_CHAT_WIDTH)] {
            fs::write(&path, format!(r#"{{"chat_width": {written}}}"#)).unwrap();
            assert_eq!(load(&path).unwrap().chat_width, expected);
        }

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_moment_settings_still_load_and_rewrite_without_moments() {
        let dir = temp_dir("old-moments");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &path,
            r#"{
                "chat_density": 2,
                "vod_moments": {"2943617316": [120, 480]}
            }"#,
        )
        .unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.chat_density, 13.0);
        save(&path, &settings).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("vod_moments"));
        assert_eq!(load(&path).unwrap().chat_density, 13.0);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_chat_tiers_load_as_scales() {
        let dir = temp_dir("chat-tier");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();

        for (tier, scale) in [(0, 11.0), (1, 12.0), (2, 13.0)] {
            fs::write(&path, format!(r#"{{"chat_density": {tier}}}"#)).unwrap();
            assert_eq!(load(&path).unwrap().chat_density, scale);
        }

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn portable_marker_beside_the_executable_keeps_config_there() {
        let portable = temp_dir("portable");
        let appdata = temp_dir("portable-appdata");
        fs::create_dir_all(&portable).unwrap();
        fs::write(portable.join(PORTABLE_MARKER), "").unwrap();

        assert_eq!(
            resolve_config_dir(Some(portable.clone()), Some(appdata.clone())),
            portable.join(PORTABLE_DIR)
        );

        fs::remove_dir_all(&portable).unwrap();
    }

    #[test]
    fn without_the_marker_config_lives_under_appdata() {
        let exe = temp_dir("installed");
        let appdata = temp_dir("installed-appdata");
        fs::create_dir_all(&exe).unwrap();

        assert_eq!(
            resolve_config_dir(Some(exe.clone()), Some(appdata.clone())),
            appdata.join(APP_DIR)
        );
        assert_eq!(
            resolve_config_dir(None, None),
            PathBuf::from(".").join(APP_DIR)
        );

        fs::remove_dir_all(&exe).unwrap();
    }

    #[test]
    fn exported_settings_import_back_whole() {
        let dir = temp_dir("export-import");
        let exported = dir.join("spectate-settings.json");
        let mut original = Settings {
            channel: "tarik".to_string(),
            volume: 40.0,
            captions: true,
            caption_position: 1,
            caption_size: 75,
            caption_alignment: 0,
            ..Settings::default()
        };
        original.channel_prefs.insert(
            "shroud".to_string(),
            ChannelPrefs {
                quality: Some("1080p60".to_string()),
                volume: Some(70.0),
                muted: Some(true),
                used: 1,
            },
        );
        original.favorite_channels.insert("tarik".to_string());

        save(&exported, &original).unwrap();
        let imported = load(&exported).unwrap();
        assert_eq!(imported, original);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn imported_captions_keep_valid_placement_and_size() {
        let dir = temp_dir("caption-import");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &path,
            r#"{"caption_position":-1,"caption_alignment":300,"caption_size":300}"#,
        )
        .unwrap();
        let settings = load(&path).unwrap();
        assert_eq!(settings.caption_position, 2);
        assert_eq!(settings.caption_alignment, 1);
        assert_eq!(settings.caption_size, 200);
        fs::write(&path, r#"{"caption_size":-10}"#).unwrap();
        assert_eq!(load(&path).unwrap().caption_size, 50);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn importing_a_corrupt_file_is_rejected() {
        let dir = temp_dir("import-corrupt");
        let path = dir.join("hand-edited.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"volume": 40, "channel": "tarik""#).unwrap();

        assert!(matches!(load(&path), Err(LoadError::Parse(_))));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn importing_ignores_unknown_fields_and_sanitizes_values() {
        let dir = temp_dir("import-unknown");
        let path = dir.join("newer.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &path,
            r#"{
                "channel": "tarik",
                "volume": 130,
                "chat_density": 99,
                "channel_prefs": {"shroud": {"volume": 900.0}},
                "future_setting": true
            }"#,
        )
        .unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.channel, "tarik");
        assert_eq!(settings.volume, MAX_VOLUME);
        assert_eq!(settings.chat_density, MAX_CHAT_SCALE);
        assert_eq!(settings.channel_prefs["shroud"].volume, None);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn backup_copies_the_old_settings_beside_them() {
        let dir = temp_dir("backup");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "old").unwrap();

        let copy = backup(&path).unwrap().unwrap();
        assert_eq!(copy, dir.join("settings.json.bak"));
        assert_eq!(fs::read_to_string(&copy).unwrap(), "old");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_unusable_window_sizes() {
        assert_eq!(sized(10.0, 10.0).sane(), None);
        assert_eq!(sized(f32::NAN, 720.0).sane(), None);
        assert!(sized(1280.0, 720.0).sane().is_some());

        let mut placed = sized(1280.0, 720.0);
        placed.x = Some(f32::INFINITY);
        assert_eq!(placed.sane(), None);
        placed.x = Some(0.0);
        placed.y = Some(f32::NAN);
        assert_eq!(placed.sane(), None);
    }

    /// A file written before the place was saved holds only the size. It must
    /// load, and the window opens centred.
    #[test]
    fn an_older_saved_window_keeps_its_size_and_has_no_place() {
        let dir = temp_dir("window-place");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"window":{"width":1280.0,"height":720.0}}"#).unwrap();

        assert_eq!(load(&path).unwrap().window, Some(sized(1280.0, 720.0)));

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A saved window must reopen at its size down to the smallest usable
    /// rectangle, and nothing just inside or outside the range may be rounded
    /// into an unusable one.
    #[test]
    fn a_window_at_either_end_of_the_usable_range_is_judged_exactly() {
        for (size, usable) in [
            (sized(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT), true),
            (sized(MAX_WINDOW_SIZE, MAX_WINDOW_SIZE), true),
            (sized(MIN_WINDOW_WIDTH - 0.1, MIN_WINDOW_HEIGHT), false),
            (sized(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT - 0.1), false),
            (sized(MAX_WINDOW_SIZE + 0.5, 720.0), false),
            (sized(-MIN_WINDOW_WIDTH, 720.0), false),
        ] {
            assert_eq!(size.sane().is_some(), usable, "{size:?}");
        }
    }

    /// A first launch has no settings file. The defaults the app renders must
    /// be usable, must not route a debug build through the HLS proxy, and must
    /// survive the first save unchanged.
    #[test]
    fn a_profile_that_was_never_saved_starts_usable_and_reloads_unchanged() {
        let dir = temp_dir("fresh-profile");
        let path = dir.join("settings.json");
        assert!(matches!(load(&path), Err(LoadError::Missing)));

        let defaults = Settings::default();
        assert_eq!(defaults.volume, MAX_VOLUME);
        assert!((MIN_CHAT_SCALE..=MAX_CHAT_SCALE).contains(&defaults.chat_density));
        assert!((MIN_CHAT_WIDTH..=MAX_CHAT_WIDTH).contains(&defaults.chat_width));
        assert_eq!(defaults.hls_proxy, !cfg!(debug_assertions));

        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "{}").unwrap();
        assert_eq!(load(&path).unwrap(), defaults);

        save(&path, &defaults).unwrap();
        assert_eq!(load(&path).unwrap(), defaults);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// The chat column keeps the width it was saved at inside the slider range.
    /// A hand-edited or older value just outside lands on the nearer end, so
    /// the column cannot open wider than the layout allows.
    #[test]
    fn the_chat_column_reopens_at_the_width_it_was_saved() {
        let dir = temp_dir("chat-width-bounds");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();

        for (written, expected) in [
            (MIN_CHAT_WIDTH, MIN_CHAT_WIDTH),
            (MAX_CHAT_WIDTH, MAX_CHAT_WIDTH),
            (MIN_CHAT_WIDTH - 0.1, MIN_CHAT_WIDTH),
            (MAX_CHAT_WIDTH + 0.1, MAX_CHAT_WIDTH),
            (300.5, 300.5),
        ] {
            fs::write(&path, format!(r#"{{"chat_width": {written}}}"#)).unwrap();
            assert_eq!(load(&path).unwrap().chat_width, expected, "{written}");
        }

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A text size at either end of the header slider reopens at that size, and
    /// one outside the range is pulled to the nearer end instead of growing the
    /// chat past what the rows were laid out for.
    #[test]
    fn a_chat_text_size_at_either_end_of_its_range_survives_a_reload() {
        let dir = temp_dir("chat-scale-bounds");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();

        for (written, expected) in [
            (MIN_CHAT_SCALE, MIN_CHAT_SCALE),
            (MAX_CHAT_SCALE, MAX_CHAT_SCALE),
            (MIN_CHAT_SCALE - 0.5, MIN_CHAT_SCALE),
            (MAX_CHAT_SCALE + 0.5, MAX_CHAT_SCALE),
        ] {
            fs::write(&path, format!(r#"{{"chat_density": {written}}}"#)).unwrap();
            assert_eq!(load(&path).unwrap().chat_density, expected, "{written}");
        }

        fs::remove_dir_all(&dir).unwrap();
    }

    /// Two saves in a row leave only the settings file: a leftover temp file is
    /// what a crash between write and rename used to leave, and the next launch
    /// must never read from it.
    #[test]
    fn a_save_leaves_no_temporary_file_for_the_next_launch_to_find() {
        let dir = temp_dir("no-tmp");
        let path = dir.join("settings.json");
        let mut settings = Settings {
            volume: 42.0,
            ..Settings::default()
        };

        save(&path, &settings).unwrap();
        settings.volume = 43.0;
        save(&path, &settings).unwrap();

        assert!(!dir.join("settings.json.tmp").exists());
        assert_eq!(load(&path).unwrap().volume, 43.0);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// Pulling the volume to zero is a choice, not a corrupt value. A restart
    /// must not raise the app back to full volume, globally or for a channel
    /// that was set to zero on its own.
    #[test]
    fn a_volume_of_zero_survives_a_restart_instead_of_jumping_back_to_full() {
        let dir = temp_dir("zero-volume");
        let path = dir.join("settings.json");
        let mut settings = Settings {
            volume: 0.0,
            ..Settings::default()
        };
        settings.channel_prefs.insert(
            "tarik".to_string(),
            ChannelPrefs {
                quality: None,
                volume: Some(0.0),
                muted: None,
                used: 1,
            },
        );

        save(&path, &settings).unwrap();
        let loaded = load(&path).unwrap();

        assert_eq!(loaded.volume, 0.0);
        assert_eq!(loaded.channel_prefs["tarik"].volume, Some(0.0));

        fs::remove_dir_all(&dir).unwrap();
    }

    /// An override outside the player's range is impossible to honour, so it is
    /// dropped and the channel inherits the global volume instead of being
    /// pinned at a level the player cannot reach.
    #[test]
    fn a_channel_override_outside_the_player_range_falls_back_to_the_global_volume() {
        let dir = temp_dir("bad-pref-volume");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &path,
            r#"{
                "volume": 60,
                "channel_prefs": {
                    "tarik": {"volume": -5.0},
                    "shroud": {"volume": 101.0}
                }
            }"#,
        )
        .unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.channel_prefs["tarik"].volume, None);
        assert_eq!(settings.channel_prefs["shroud"].volume, None);
        assert_eq!(settings.volume, 60.0);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A favourite and its channel override are stored under the normalized
    /// login, so after a restart the sidebar lookup still finds both when it
    /// asks with any casing of the same channel name.
    #[test]
    fn a_favourite_and_its_channel_override_still_match_the_channel_after_a_restart() {
        let dir = temp_dir("favourite-key");
        let path = dir.join("settings.json");
        let key = channel_key("#Tarik ");
        assert_eq!(key, "tarik");

        let mut settings = Settings::default();
        settings.favorite_channels.insert(key.clone());
        settings.channel_prefs.insert(
            key.clone(),
            ChannelPrefs {
                quality: Some("720p60".to_string()),
                volume: Some(35.0),
                muted: Some(false),
                used: 1,
            },
        );

        save(&path, &settings).unwrap();
        let loaded = load(&path).unwrap();

        assert!(loaded.favorite_channels.contains(&channel_key("TARIK")));
        assert_eq!(
            loaded
                .channel_prefs
                .get(&channel_key("Tarik"))
                .and_then(|prefs| prefs.volume),
            Some(35.0)
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A settings file written before the launch switch existed reopens the
    /// last channel, and a viewer who turned it off keeps it off after a
    /// restart.
    #[test]
    fn the_launch_switch_defaults_on_and_keeps_being_off_once_turned_off() {
        let dir = temp_dir("launch-switch");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();

        fs::write(&path, r#"{"channel":"tarik"}"#).unwrap();
        assert!(load(&path).unwrap().resume_last_channel);

        let settings = Settings {
            channel: "tarik".to_string(),
            resume_last_channel: false,
            ..Settings::default()
        };
        save(&path, &settings).unwrap();
        assert!(!load(&path).unwrap().resume_last_channel);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// Autoplay uses the channel the app last played, so a value written with a
    /// hash, capitals, or padding must reopen as the login the resolver takes.
    #[test]
    fn a_channel_saved_with_a_hash_and_capitals_reopens_as_the_login() {
        let dir = temp_dir("channel-login");
        let path = dir.join("settings.json");
        let settings = Settings {
            channel: "  #TwitchPresents  ".to_string(),
            ..Settings::default()
        };

        save(&path, &settings).unwrap();

        assert_eq!(load(&path).unwrap().channel, "twitchpresents");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A profile with every reset field away from its default, plus the records
    /// a reset must leave alone.
    fn varied_settings() -> Settings {
        Settings {
            channel: "tarik".to_string(),
            window: Some(WindowSize {
                width: 1280.0,
                height: 720.0,
                x: Some(-1600.0),
                y: Some(80.0),
                maximized: true,
            }),
            volume: 30.0,
            muted: true,
            hardware_decode: false,
            hls_proxy: false,
            dvr_window: 300,
            live_delay: LiveDelay::Large,
            captions: true,
            caption_position: 1,
            caption_size: 200,
            caption_alignment: 0,
            audio_only: true,
            twitch_client_id: "abc123".to_string(),
            last_identity: Some(LastIdentity {
                login: "viewer".to_string(),
                display_name: "Viewer".to_string(),
                avatar_url: "https://example.test/avatar.png".to_string(),
                created_at: "2014-09-12T01:23:45Z".to_string(),
            }),
            sidebar_collapsed: true,
            space_pause_hint_seen: true,
            notes_version: "0.1.40".to_string(),
            vod_positions: HashMap::from([("2943617316".to_string(), 1800.0)]),
            vod_position_used: HashMap::from([("2943617316".to_string(), 1)]),
            vod_history: vec![VodHistoryEntry {
                id: "2943617316".to_string(),
                channel: "shroud".to_string(),
                title: "Late night raid".to_string(),
                length_seconds: 7200,
                published_at: "2026-11-20T02:00:00Z".to_string(),
                thumbnail_url: "https://example.test/thumb.jpg".to_string(),
                game: Some("Escape from Tarkov".to_string()),
            }],
            recent_emotes: vec!["Kappa".to_string(), "Wave".to_string()],
            favorite_emotes: vec!["Kappa".to_string()],
            recent_searches: vec!["tarik".to_string(), "shroud".to_string()],
            vod_resume: false,
            vod_skip_muted: true,
            vod_chat: true,
            chat_density: 15.0,
            chat_width: 380.0,
            chat_timestamps: true,
            time_remaining: true,
            resume_last_channel: false,
            flash_live_follows: false,
            notify_live_toasts: true,
            global_mute_hotkey: true,
            record_history: true,
            watch_history: vec![WatchEntry {
                channel: "shroud".to_string(),
                started_at: 1_763_000_000,
                seconds: 95,
                vod_position: None,
            }],
            channel_prefs: BTreeMap::from([(
                "shroud".to_string(),
                ChannelPrefs {
                    quality: Some("720p60".to_string()),
                    volume: Some(55.0),
                    muted: Some(false),
                    used: 1,
                },
            )]),
            channel_clock: 1,
            remember_quality: false,
            auto_next: true,
            favorite_channels: BTreeSet::from(["tarik".to_string()]),
            keys: BTreeMap::from([("pause".to_string(), vec!["J".to_string()])]),
            watch_tracking: false,
            watch_stats: WatchStats {
                days: BTreeMap::from([("2026-12-15".to_string(), 3600)]),
                channels: BTreeMap::from([("shroud".to_string(), 3600)]),
            },
            onboarding_done: false,
            chat_filters: Default::default(),
        }
    }

    /// The settings a reset produces: the defaults, with the viewer's own
    /// records carried over.
    fn kept_after_reset(before: &Settings) -> Settings {
        Settings {
            channel: before.channel.clone(),
            window: before.window,
            twitch_client_id: before.twitch_client_id.clone(),
            last_identity: before.last_identity.clone(),
            vod_positions: before.vod_positions.clone(),
            vod_position_used: before.vod_position_used.clone(),
            vod_history: before.vod_history.clone(),
            watch_history: before.watch_history.clone(),
            watch_tracking: before.watch_tracking,
            watch_stats: before.watch_stats.clone(),
            onboarding_done: before.onboarding_done,
            channel_prefs: before.channel_prefs.clone(),
            channel_clock: before.channel_clock,
            favorite_channels: before.favorite_channels.clone(),
            favorite_emotes: before.favorite_emotes.clone(),
            ..Settings::default()
        }
    }

    fn watch_entry(channel: &str, started_at: u64, seconds: u64) -> WatchEntry {
        WatchEntry {
            channel: channel.to_string(),
            started_at,
            seconds,
            vod_position: None,
        }
    }

    #[test]
    fn the_watch_history_keeps_the_newest_two_hundred() {
        let mut settings = Settings::default();
        for index in 0..250u64 {
            settings.record_watch(watch_entry(&format!("channel{index}"), index, 60));
        }

        assert_eq!(settings.watch_history.len(), MAX_WATCH_HISTORY);
        assert_eq!(settings.watch_history[0].channel, "channel249");
        assert_eq!(
            settings.watch_history[MAX_WATCH_HISTORY - 1].channel,
            "channel50"
        );
        assert!(
            settings
                .watch_history
                .iter()
                .all(|entry| entry.channel != "channel49")
        );
    }

    #[test]
    fn recording_off_writes_nothing_and_keeps_what_is_there() {
        let mut settings = Settings::default();
        settings.record_watch(watch_entry("kept", 1, 60));
        settings.record_history = false;

        settings.record_watch(watch_entry("dropped", 2, 60));

        assert_eq!(settings.watch_history.len(), 1);
        assert_eq!(settings.watch_history[0].channel, "kept");
    }

    #[test]
    fn clearing_empties_the_watch_history() {
        let mut settings = Settings::default();
        settings.record_watch(watch_entry("a", 1, 60));
        settings.record_watch(watch_entry("b", 2, 60));

        settings.clear_watch_history();

        assert!(settings.watch_history.is_empty());
        settings.record_watch(watch_entry("c", 3, 60));
        assert_eq!(settings.watch_history.len(), 1);
    }

    #[test]
    fn removing_a_watch_channel_leaves_other_sessions_in_order() {
        let mut settings = Settings::default();
        settings.record_watch(watch_entry("a", 1, 60));
        settings.record_watch(watch_entry("b", 2, 90));
        settings.record_watch(watch_entry("c", 3, 120));
        let newest = settings.watch_history[0].clone();
        let oldest = settings.watch_history[2].clone();

        settings.record_watch(watch_entry("B", 4, 120));
        assert!(settings.remove_watch_channel("B"));

        assert_eq!(settings.watch_history.len(), 2);
        assert_eq!(settings.watch_history[0].channel, "c");
        assert_eq!(settings.watch_history[0].started_at, newest.started_at);
        assert_eq!(settings.watch_history[0].seconds, newest.seconds);
        assert_eq!(settings.watch_history[1].channel, "a");
        assert_eq!(settings.watch_history[1].started_at, oldest.started_at);
        assert_eq!(settings.watch_history[1].seconds, oldest.seconds);

        assert!(!settings.remove_watch_channel("b"));
        assert_eq!(settings.watch_history.len(), 2);
    }

    #[test]
    fn a_long_file_loads_capped_with_the_junk_dropped() {
        let dir = temp_dir("history-cap");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        let mut file = Settings::default();
        for index in 0..250u64 {
            file.watch_history
                .push(watch_entry(&format!("channel{index}"), index, 60));
        }
        file.watch_history[0].channel = "  ".to_string();
        file.watch_history[1].seconds = 0;
        // NaN cannot survive JSON, so a negative position stands in for a
        // hand-edited value the renderer could not use.
        file.watch_history[2].vod_position = Some(-5.0);
        let json = serde_json::to_string(&file).unwrap();
        fs::write(&path, json).unwrap();

        let loaded = load(&path).unwrap();

        assert_eq!(loaded.watch_history.len(), MAX_WATCH_HISTORY);
        assert_eq!(loaded.watch_history[0].channel, "channel3");
        assert!(
            loaded
                .watch_history
                .iter()
                .all(|entry| !entry.channel.trim().is_empty() && entry.seconds > 0)
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_old_file_gets_recording_on_and_no_history() {
        let dir = temp_dir("history-old");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        let mut json = serde_json::to_value(Settings::default()).unwrap();
        json.as_object_mut().unwrap().remove("record_history");
        json.as_object_mut().unwrap().remove("watch_history");
        fs::write(&path, serde_json::to_string(&json).unwrap()).unwrap();

        let loaded = load(&path).unwrap();

        assert!(loaded.record_history);
        assert!(loaded.watch_history.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reset_writes_the_defaults_back_exactly() {
        let dir = temp_dir("reset-exact");
        let path = dir.join("settings.json");
        let mut settings = varied_settings();
        let expected = kept_after_reset(&settings);

        settings.reset_to_defaults();
        assert_eq!(settings, expected);

        save(&path, &settings).unwrap();
        let written: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written, serde_json::to_value(&expected).unwrap());
        assert_eq!(load(&path).unwrap(), expected);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reset_keeps_the_saved_window_rectangle() {
        let dir = temp_dir("reset-window");
        let path = dir.join("settings.json");
        let mut settings = varied_settings();
        let window = settings.window;

        settings.reset_to_defaults();
        save(&path, &settings).unwrap();

        assert_eq!(load(&path).unwrap().window, window);
        assert_eq!(window.unwrap().x, Some(-1600.0));
        assert!(window.unwrap().maximized);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reset_keeps_a_saved_vod_position() {
        let dir = temp_dir("reset-position");
        let path = dir.join("settings.json");
        let mut settings = varied_settings();

        settings.reset_to_defaults();
        save(&path, &settings).unwrap();

        assert_eq!(
            load(&path).unwrap().vod_positions.get("2943617316"),
            Some(&1800.0)
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reset_keeps_the_login_and_identity() {
        let dir = temp_dir("reset-login");
        let path = dir.join("settings.json");
        let mut settings = varied_settings();
        let identity = settings.last_identity.clone();
        let client_id = settings.twitch_client_id.clone();

        settings.reset_to_defaults();
        save(&path, &settings).unwrap();
        let loaded = load(&path).unwrap();

        assert_eq!(loaded.last_identity, identity);
        assert_eq!(loaded.twitch_client_id, client_id);
        assert_eq!(loaded.client_id(), client_id);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reset_keeps_the_last_channel() {
        let dir = temp_dir("reset-channel");
        let path = dir.join("settings.json");
        let mut settings = varied_settings();

        settings.reset_to_defaults();
        save(&path, &settings).unwrap();

        assert_eq!(load(&path).unwrap().channel, "tarik");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reset_drops_an_unknown_key_from_the_old_file() {
        let dir = temp_dir("reset-unknown");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &path,
            r#"{"volume": 30.0, "future_setting": true, "chat_density": 15.0}"#,
        )
        .unwrap();

        let mut settings = load(&path).unwrap();
        assert_eq!(settings.volume, 30.0);
        settings.reset_to_defaults();
        save(&path, &settings).unwrap();

        assert!(
            !fs::read_to_string(&path)
                .unwrap()
                .contains("future_setting")
        );
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.volume, MAX_VOLUME);
        assert_eq!(loaded.chat_density, DEFAULT_CHAT_SCALE);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reset_keeps_history_favourites_and_channel_choices() {
        let dir = temp_dir("reset-records");
        let path = dir.join("settings.json");
        let mut settings = varied_settings();
        let before = settings.clone();

        settings.reset_to_defaults();
        save(&path, &settings).unwrap();
        let loaded = load(&path).unwrap();

        assert_eq!(loaded.channel, before.channel);
        assert_eq!(loaded.twitch_client_id, before.twitch_client_id);
        assert_eq!(loaded.last_identity, before.last_identity);
        assert_eq!(loaded.vod_history, before.vod_history);
        assert_eq!(loaded.vod_positions, before.vod_positions);
        assert_eq!(loaded.favorite_channels, before.favorite_channels);
        assert_eq!(loaded.channel_prefs, before.channel_prefs);
        assert_eq!(loaded.volume, MAX_VOLUME);
        assert_eq!(loaded.hardware_decode, DEFAULT_HARDWARE_DECODE);
        assert_eq!(loaded.chat_density, DEFAULT_CHAT_SCALE);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tracking_off_records_nothing_and_keeps_the_totals() {
        let mut settings = Settings::default();
        assert!(settings.add_watch_time("2026-12-15", "Tarik", 120));
        settings.watch_tracking = false;

        assert!(!settings.add_watch_time("2026-12-15", "tarik", 300));
        settings.record_watch(WatchEntry {
            channel: "tarik".to_string(),
            started_at: 1,
            seconds: 60,
            vod_position: None,
        });
        assert_eq!(settings.watch_stats.days["2026-12-15"], 120);
        assert_eq!(settings.watch_stats.channels["tarik"], 120);
        assert!(
            settings.watch_history.is_empty(),
            "tracking off records no history"
        );
    }

    #[test]
    fn watch_time_accumulates_per_day_and_channel() {
        let mut settings = Settings::default();
        assert!(settings.add_watch_time("2026-12-14", "#Shroud", 90));
        assert!(settings.add_watch_time("2026-12-15", "shroud", 30));
        assert!(settings.add_watch_time("2026-12-15", "tarik", 60));
        assert!(!settings.add_watch_time("2026-12-15", "tarik", 0));
        assert!(!settings.add_watch_time("2026-12-15", "  ", 60));
        assert!(!settings.add_watch_time("", "tarik", 60));

        assert_eq!(settings.watch_stats.days["2026-12-15"], 90);
        assert_eq!(settings.watch_stats.channels["shroud"], 120);
        assert_eq!(
            settings.watch_stats.sorted_channels(),
            vec![("shroud".to_string(), 120), ("tarik".to_string(), 60)]
        );
        assert_eq!(settings.watch_stats.total_seconds(), 180);
    }

    #[test]
    fn watch_days_stop_at_the_cap_and_keep_the_newest() {
        let mut stats = WatchStats::default();
        for day in 0..MAX_WATCH_DAYS + 5 {
            stats.add(&format!("2025-{day:03}-01"), "tarik", 1);
        }

        assert_eq!(stats.days.len(), MAX_WATCH_DAYS);
        assert!(!stats.days.contains_key("2025-000-01"));
        assert!(
            stats
                .days
                .contains_key(&format!("2025-{:03}-01", MAX_WATCH_DAYS + 4))
        );
    }

    #[test]
    fn watch_channels_stop_at_the_cap_and_keep_the_largest_totals() {
        let mut stats = WatchStats::default();
        for index in 0..MAX_WATCH_CHANNELS + 5 {
            stats.add(
                "2026-12-15",
                &format!("channel{index:03}"),
                (index + 1) as u64,
            );
        }

        assert_eq!(stats.channels.len(), MAX_WATCH_CHANNELS);
        assert!(!stats.channels.contains_key("channel000"));
        assert!(
            stats
                .channels
                .contains_key(&format!("channel{:03}", MAX_WATCH_CHANNELS + 4))
        );
    }

    #[test]
    fn clearing_empties_the_watch_stats() {
        let mut settings = Settings::default();
        settings.add_watch_time("2026-12-15", "tarik", 60);
        settings.add_watch_time("2026-12-15", "shroud", 120);

        settings.clear_watch_stats();

        assert!(settings.watch_stats.is_empty());
        assert_eq!(settings.watch_stats.total_seconds(), 0);
    }

    #[test]
    fn a_hand_edited_stats_block_is_bounded_and_normalized_on_load() {
        let dir = temp_dir("watch-stats-load");
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        let channels = (0..MAX_WATCH_CHANNELS + 3)
            .map(|index| format!("\"ch{index:03}\": {}", index + 1))
            .collect::<Vec<_>>()
            .join(",");
        fs::write(
            &path,
            format!(
                r#"{{"watch_stats":{{"days":{{"2026-12-15":30,"":5,"2026-12-14":0}},"channels":{{{channels},"Shroud":9999,"shroud":1}}}}}}"#
            ),
        )
        .unwrap();

        let settings = load(&path).unwrap();
        assert_eq!(settings.watch_stats.days.len(), 1);
        assert_eq!(settings.watch_stats.days["2026-12-15"], 30);
        assert_eq!(settings.watch_stats.channels.len(), MAX_WATCH_CHANNELS);
        assert_eq!(settings.watch_stats.channels.get("shroud"), Some(&10000));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_default_profile_treats_the_tour_as_done() {
        assert!(Settings::default().onboarding_done);
    }

    #[test]
    fn reset_keeps_watch_stats_tracking_and_tour_state() {
        let mut settings = varied_settings();
        let before = settings.watch_stats.clone();
        assert!(!settings.watch_tracking);
        assert!(!settings.onboarding_done);

        settings.reset_to_defaults();

        assert_eq!(settings.watch_stats, before);
        assert!(!settings.watch_tracking);
        assert!(!settings.onboarding_done);
    }
}
