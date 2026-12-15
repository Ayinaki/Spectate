use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use spectate_twitch::{AccessToken, Client, MediaPlaylist, PlayerType, Variant};
use url::Url;

use crate::Error;

/// A fresh session that is clean while the break runs.
#[derive(Debug, Clone)]
pub struct CleanSession {
    pub variant: Variant,
    pub url: Url,
}

/// The network the proxy needs. The HTTP tests drive a recorded fake; the app
/// uses [`TwitchUpstream`].
pub trait Upstream: Send + Sync + 'static {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error>;

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error>;

    /// Resolve the channel again and return a fresh media playlist URL for the
    /// same rendition. The default keeps test fakes that do not model resolve.
    fn resolve_url(&self, _channel: &str, _wanted: &Variant) -> Result<Url, Error> {
        Err(Error::Upstream("no resolve in this upstream".to_string()))
    }

    /// A fresh full-quality session at the wanted rendition. Ad decisions are
    /// per session, so every attempt opens a new one. Cancellation stops the
    /// retries and lets the proxy abandon a break that already ended.
    fn clean_session(
        &self,
        channel: &str,
        wanted: &Variant,
        cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error>;

    /// The picture-by-picture list, the last resort when every full-quality
    /// session carries the break.
    fn preview_session(
        &self,
        channel: &str,
        wanted: &Variant,
        cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error>;
}

pub struct TwitchUpstream {
    /// Playback token, usher, and master reads. A signed-in web session is
    /// attached here so a 1440p stream can open a clean session at its own
    /// rendition during a break.
    resolve: Client,
    /// Playlist and segment reads. Six seconds, no retry: mpv aborts a
    /// request at ten seconds and owns the retry budget.
    media: Client,
}

impl TwitchUpstream {
    pub fn new(auth: Option<(AccessToken, bool)>) -> Self {
        let resolve = match auth {
            Some((token, web_login)) => Client::new().with_auth(token, web_login),
            None => Client::new(),
        };

        Self {
            resolve,
            media: Client::with_global_timeout(Duration::from_secs(6)),
        }
    }
}

impl Default for TwitchUpstream {
    fn default() -> Self {
        Self::new(None)
    }
}

/// Keep an HTTP status when Twitch gave one. The status is what decides a
/// retry, a rate-limit backoff, or a dead session; the message is only logged.
fn upstream_error(err: spectate_twitch::Error) -> Error {
    match err {
        spectate_twitch::Error::Status(status, message) => Error::Status { status, message },
        spectate_twitch::Error::Unauthorized => Error::Status {
            status: 401,
            message: "the Twitch login is missing or expired".to_string(),
        },
        other => Error::Upstream(other.to_string()),
    }
}

impl Upstream for TwitchUpstream {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        self.media.media_playlist_once(url).map_err(upstream_error)
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        self.media.bytes_once(url).map_err(upstream_error)
    }

    fn resolve_url(&self, channel: &str, wanted: &Variant) -> Result<Url, Error> {
        let resolved = self
            .resolve
            .resolve_quality(channel, Some(&wanted.id))
            .map_err(upstream_error)?;
        if resolved.selected.id != wanted.id || resolved.selected.resolution != wanted.resolution {
            return Err(Error::Upstream(format!(
                "the channel no longer offers the {} rendition",
                wanted.id
            )));
        }

        Ok(resolved.selected.url)
    }

    fn clean_session(
        &self,
        channel: &str,
        wanted: &Variant,
        cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        let resolve = self.resolve.cancellable(cancel.clone());
        let media = self.media.cancellable(cancel.clone());
        let mut last = String::from("no clean full-quality session");
        // The last resolve failure, kept structured when it had a status.
        let mut last_status: Option<u16> = None;

        for player_type in [PlayerType::Popout, PlayerType::MobileWeb, PlayerType::Embed] {
            let resolved = match resolve.resolve_backup(channel, wanted, player_type) {
                Ok(resolved) => resolved,
                Err(err) => {
                    let status = match &err {
                        spectate_twitch::Error::Status(status, _)
                            if matches!(status, 401 | 403 | 404 | 429) =>
                        {
                            Some(*status)
                        }
                        spectate_twitch::Error::Unauthorized => Some(401),
                        _ => None,
                    };
                    last_status = status.or(last_status);
                    last = err.to_string();
                    continue;
                }
            };

            if resolved.selected.resolution != wanted.resolution {
                continue;
            }

            match media.media_playlist_once(&resolved.selected.url) {
                Ok(media) if media.has_clean_tail() => {
                    let url = resolved.selected.url.clone();
                    return Ok(CleanSession {
                        url,
                        variant: resolved.selected,
                    });
                }
                Ok(media) if media.segments.is_empty() => {
                    last_status = None;
                    last = "the clean playlist was empty".to_string();
                }
                Ok(_) => last = format!("the {player_type:?} session has an ad at its tail"),
                Err(err) => last = err.to_string(),
            }
        }

        match last_status {
            Some(status) => Err(Error::Status {
                status,
                message: last,
            }),
            None => Err(Error::Upstream(last)),
        }
    }

    fn preview_session(
        &self,
        channel: &str,
        wanted: &Variant,
        cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        let resolve = self.resolve.cancellable(cancel.clone());
        let media = self.media.cancellable(cancel.clone());
        let resolved = resolve
            .resolve_clean(channel, wanted)
            .map_err(upstream_error)?;
        let playlist = media
            .media_playlist_once(&resolved.selected.url)
            .map_err(upstream_error)?;

        if playlist.segments.is_empty() {
            return Err(Error::Upstream("the clean playlist was empty".to_string()));
        }
        if !playlist.has_clean_tail() {
            return Err(Error::Upstream(
                "the preview list has an ad at its tail".to_string(),
            ));
        }

        let url = resolved.selected.url.clone();

        Ok(CleanSession {
            url,
            variant: resolved.selected,
        })
    }
}
