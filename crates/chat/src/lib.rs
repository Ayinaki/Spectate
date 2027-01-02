//! Read-only Twitch chat, IRC parsing, and 7TV, FFZ, and BTTV emote resolution.

mod badges;
mod bttv;
mod client;
mod compose;
mod emote_picker;
mod emotes;
mod ffz;
mod highlight;
mod http;
mod irc;
mod limit;
mod links;
mod mention;
mod pins;
mod replay;
mod seven_tv;
mod seven_tv_events;

pub const USER_AGENT: &str = concat!("Spectate/", env!("CARGO_PKG_VERSION"));

pub use badges::BadgeSet;
/// BTTV channel and global emote sets. The app merges these with the 7TV
/// and FFZ sets into one channel set and one global set, preferring 7TV,
/// then BTTV, then FFZ on a name collision.
pub use bttv::Bttv;
pub use client::{ChatConnection, ChatCredentials, ChatEvent};
pub use compose::Composer;
pub use emote_picker::{
    EmoteFragment, EmoteSection, GridKey, MAX_EMOTE_RESULTS, PICKER_CELL, PICKER_GRID_MAX,
    PICKER_RECENT_LABEL, emote_fragment, emote_ranked, emote_sections, grid_cell_visible,
    grid_columns, grid_first_row, grid_move,
};
pub use emotes::{Emote, EmoteSet, Fragment, merge_sets, resolve};
/// FFZ channel and global emote sets. The app merges these with the 7TV
/// and BTTV sets into one channel set and one global set, preferring 7TV,
/// then BTTV, then FFZ on a name collision.
pub use ffz::Ffz;
pub use highlight::LocalHighlight;
pub use irc::{
    Author, Badge, ChatMessage, NativeEmote, ParsedLine, RaidNotice, ReplyContext, RoomModes,
    RoomStateUpdate, UserNotice, parse_line,
};
pub use limit::SendBudget;
/// Http and https runs in a message, split out so the chat row can paint a
/// link and open it in the browser.
pub use links::{LinkRun, split_links};
pub use mention::mentions;
pub use pins::PinnedMessage;
pub use replay::{ChatReplay, ReplayMessage, ReplayPage, next_page_offset, probe_page_offset};
pub use seven_tv::{
    ChannelSet, EmoteLookup, SevenTv, download_limited, parse_emote_owner, parse_global, parse_set,
    parse_user_response,
};
pub use seven_tv_events::SevenTvEvents;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid channel name")]
    InvalidChannel,
    #[error("chat websocket failed: {0}")]
    WebSocket(#[from] tungstenite::Error),
    #[error("chat socket failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("http request failed: {0}")]
    Http(String),
    #[error("could not parse the response: {0}")]
    Json(#[from] serde_json::Error),
    #[error("7TV returned a user without an emote set")]
    MissingEmoteSet,
    #[error("{0}")]
    Twitch(String),
    #[error("request cancelled")]
    Cancelled,
    #[error("download exceeds the {0} byte limit")]
    DownloadTooLarge(usize),
}

impl From<ureq::Error> for Error {
    fn from(err: ureq::Error) -> Self {
        match err {
            ureq::Error::BadUri(_) => Error::Http("invalid request url".to_string()),
            other => Error::Http(other.to_string()),
        }
    }
}
