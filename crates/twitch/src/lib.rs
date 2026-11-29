mod channel;
mod client;
mod playlist;
mod token;
mod usher;
mod variant;

pub use channel::normalize_channel;
pub use client::{Client, Resolved};
pub use playlist::{
    MasterPlaylist, MediaPlaylist, Segment, Variant, is_ad_title, parse_master, parse_media,
};
pub use token::{
    CLIENT_ID, GQL_URL, PlaybackToken, PlayerType, TokenInfo, USER_AGENT, parse_token_response,
    parse_token_value, token_request,
};
pub use usher::usher_url;
pub use variant::pick_variant;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("channel names use 1-25 letters, numbers, or underscores")]
    InvalidChannel,
    #[error("twitch rejected the request: {0}")]
    Twitch(String),
    #[error("http request failed: {0}")]
    Http(String),
    #[error("could not parse the response: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid url: {0}")]
    Url(#[from] url::ParseError),
    #[error("invalid playlist: {0}")]
    Playlist(String),
    #[error("the playlist has no variants")]
    NoVariants,
}

impl From<ureq::Error> for Error {
    fn from(err: ureq::Error) -> Self {
        match err {
            // BadUri echoes the URL, and the usher URL carries the token.
            ureq::Error::BadUri(_) => Error::Http("invalid request url".to_string()),
            other => Error::Http(other.to_string()),
        }
    }
}
