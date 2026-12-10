//! The local HLS proxy for live playback.
//!
//! mpv is handed one tokenless loopback URL. The proxy fetches the channel's
//! normal and clean media playlists, drops ad segments, splices the clean
//! session in behind `#EXT-X-DISCONTINUITY`, keeps the init sections and a
//! sliding DVR window, and serves the segments itself so no Twitch URL reaches
//! mpv.
//!
//! The splicer and the master rewriter are pure: they take recorded playlist
//! text and return text. The server is the only part that touches a socket.

mod master;
mod server;
mod splice;
mod upstream;

pub use master::{RewrittenMaster, rewrite_master};
pub use server::{DEFAULT_POLL, DEFAULT_WINDOW, Proxy, ProxyConfig, ProxyMetrics, ProxyStatus};
pub use splice::{
    Append, Rendered, Source, Splicer, WINDOW_MAX, WINDOW_MIN, WindowInfo, clamp_window,
};
pub use upstream::{CleanSession, TwitchUpstream, Upstream};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not bind the proxy: {0}")]
    Bind(#[source] std::io::Error),
    #[error("could not start a proxy thread: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("invalid proxy url: {0}")]
    Url(#[from] url::ParseError),
    #[error("the master playlist has no variants")]
    NoVariants,
    /// A separate audio or video rendition would make mpv fetch an upstream
    /// URI, so the proxy declines the master and the app streams directly.
    #[error("the master playlist has a separate rendition URI")]
    SeparateRendition,
    /// Any other tag that names an upstream URI. Declining the master keeps
    /// mpv from ever reading that address. The payload is the tag name, never
    /// the URI.
    #[error("the master playlist has an unrewritten URI tag: {0}")]
    UnproxiedTag(String),
    /// An upstream failure. The message names the step and the status code;
    /// it never contains a URL, a token, or a segment address.
    #[error("upstream: {0}")]
    Upstream(String),
    /// An upstream HTTP rejection, kept structured so the poll loop can tell a
    /// rate limit from a dead session without parsing the message.
    #[error("upstream HTTP {status}: {message}")]
    Status { status: u16, message: String },
}
