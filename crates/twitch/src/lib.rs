mod auth;
mod channel;
mod client;
mod device;
mod emotes;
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
    device_token_request, has_chat_scope, has_emote_scope, has_follow_scope, parse_device_code,
    parse_device_poll, parse_device_token, refresh_request,
};
pub use emotes::{ChatEmote, parse_chat_emotes};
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
    /// No Twitch account has this login. The channel name is wrong, so a retry
    /// cannot help.
    #[error("no Twitch channel has this login")]
    NotFound,
    /// The account exists and has no live stream. The usher answers 404 for
    /// that case, which is not a transport failure and must stay apart from
    /// `NotFound`.
    #[error("the channel is not live")]
    Offline,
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

/// Statuses that end a playlist for good: the token is dead or the rendition is
/// gone, so a retry or a step down cannot recover it. Every other status stays
/// recoverable, and a rate limit especially so.
pub fn fatal_playlist_status(status: u16) -> bool {
    matches!(status, 401 | 403 | 404)
}

impl Error {
    /// Whether this error ends a playlist. `Unauthorized` is the app's stricter
    /// case, where the login is gone before any status is read; the proxy has
    /// no such state, so it asks only about the shared status rule.
    pub fn is_fatal_playlist(&self) -> bool {
        match self {
            Error::Unauthorized => true,
            Error::Status(status, _) => fatal_playlist_status(*status),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, fatal_playlist_status};

    #[test]
    fn only_a_dead_session_status_ends_a_playlist() {
        assert!(fatal_playlist_status(401));
        assert!(fatal_playlist_status(403));
        assert!(fatal_playlist_status(404));
        assert!(!fatal_playlist_status(429));
        assert!(!fatal_playlist_status(500));
        assert!(!fatal_playlist_status(200));
    }

    #[test]
    fn the_login_error_is_fatal_without_a_status() {
        assert!(Error::Unauthorized.is_fatal_playlist());
        assert!(Error::Status(403, String::new()).is_fatal_playlist());
        assert!(!Error::Status(429, String::new()).is_fatal_playlist());
        assert!(!Error::Cancelled.is_fatal_playlist());
    }
}
