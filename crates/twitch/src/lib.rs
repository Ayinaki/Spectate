mod auth;
mod channel;
mod client;
mod device;
mod metadata;
mod playlist;
mod search;
mod storyboard;
mod token;
mod usher;
mod variant;
mod vod;

pub use auth::{
    AccessToken, ChannelProfile, Credentials, FollowedChannel, HELIX_URL, TokenValidation, User,
    VALIDATE_URL, merge_followed, parse_followed, parse_profile, parse_streams, parse_users,
    parse_validation, profile_request,
};
pub use channel::normalize_channel;
pub use client::{Client, Resolved};
pub use device::{
    DEVICE_URL, DeviceCode, DevicePoll, DeviceToken, LOGIN_SCOPES, OAUTH_TOKEN_URL, device_request,
    device_token_request, has_chat_scope, has_follow_scope, parse_device_code, parse_device_poll,
    parse_device_token, refresh_request,
};
pub use metadata::{StreamMetadata, metadata_request, parse_metadata};
pub use playlist::{
    InitSection, MasterPlaylist, MediaPlaylist, NormalFailure, Segment, Variant, is_ad_title,
    normal_failure, parse_master, parse_media,
};
pub use search::{ChannelHit, MAX_QUERY_CHARS, MAX_RESULTS, parse_search, search_request};
pub use storyboard::{
    Storyboard, StoryboardTile, parse_seek_previews, parse_storyboard_info, storyboard_request,
};
pub use token::{
    CLIENT_ID, GQL_URL, PlaybackToken, PlayerType, TokenInfo, USER_AGENT, parse_token_response,
    parse_token_value, parse_vod_token_response, token_request, vod_token_request,
};
pub use usher::{usher_url, vod_usher_url};
pub use variant::{pick_matching_variant, pick_variant};
pub use vod::{
    MutedSegment, Vod, merge_muted, parse_vod_muted, parse_vods, vod_muted_request, vods_request,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("channel names use 1-25 letters, numbers, or underscores")]
    InvalidChannel,
    #[error("search needs 1-40 characters without control characters")]
    InvalidSearch,
    #[error("video ids are numbers")]
    InvalidVideo,
    #[error("twitch rejected the request: {0}")]
    Twitch(String),
    #[error("http request failed: {0}")]
    Http(String),
    #[error("twitch returned HTTP {0}: {1}")]
    Status(u16, String),
    #[error("could not parse the response: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid url: {0}")]
    Url(#[from] url::ParseError),
    #[error("invalid playlist: {0}")]
    Playlist(String),
    #[error("the playlist has no variants")]
    NoVariants,
    #[error("the Twitch login is missing or expired")]
    Unauthorized,
    /// Twitch answered the refresh grant with a real rejection. A transport
    /// error or a 5xx is not this: the saved login is still worth keeping.
    #[error("Twitch rejected the saved login")]
    RefreshRejected,
    #[error("request cancelled")]
    Cancelled,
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
