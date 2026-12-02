use spectate_twitch::{Client, MediaPlaylist, PlayerType, Variant};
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

    /// A fresh full-quality session at the wanted rendition. Ad decisions are
    /// per session, so every attempt opens a new one.
    fn clean_session(&self, channel: &str, wanted: &Variant) -> Result<CleanSession, Error>;

    /// The picture-by-picture list, the last resort when every full-quality
    /// session carries the break.
    fn preview_session(&self, channel: &str, wanted: &Variant) -> Result<CleanSession, Error>;
}

pub struct TwitchUpstream {
    client: Client,
}

impl TwitchUpstream {
    pub fn new() -> Self {
        Self {
            client: Client::new(),
        }
    }
}

impl Default for TwitchUpstream {
    fn default() -> Self {
        Self::new()
    }
}

impl Upstream for TwitchUpstream {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        self.client
            .media_playlist(url)
            .map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        self.client
            .bytes(url)
            .map_err(|err| Error::Upstream(err.to_string()))
    }

    fn clean_session(&self, channel: &str, wanted: &Variant) -> Result<CleanSession, Error> {
        let mut last = String::from("no clean full-quality session");

        for player_type in [PlayerType::Popout, PlayerType::MobileWeb, PlayerType::Embed] {
            let resolved = match self.client.resolve_backup(channel, wanted, player_type) {
                Ok(resolved) => resolved,
                Err(err) => {
                    last = err.to_string();
                    continue;
                }
            };

            if resolved.selected.resolution != wanted.resolution {
                continue;
            }

            match self.client.media_playlist(&resolved.selected.url) {
                Ok(media) if media.has_clean_tail() => {
                    let url = resolved.selected.url.clone();
                    return Ok(CleanSession {
                        url,
                        variant: resolved.selected,
                    });
                }
                Ok(_) => last = format!("the {player_type:?} session has an ad at its tail"),
                Err(err) => last = err.to_string(),
            }
        }

        Err(Error::Upstream(last))
    }

    fn preview_session(&self, channel: &str, wanted: &Variant) -> Result<CleanSession, Error> {
        let resolved = self
            .client
            .resolve_clean(channel, wanted)
            .map_err(|err| Error::Upstream(err.to_string()))?;
        let media = self
            .client
            .media_playlist(&resolved.selected.url)
            .map_err(|err| Error::Upstream(err.to_string()))?;

        if !media.has_clean_tail() {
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
