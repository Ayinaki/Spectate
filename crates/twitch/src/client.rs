use std::time::Duration;

use rand::Rng;
use url::Url;

use crate::{
    CLIENT_ID, Error, GQL_URL, MasterPlaylist, MediaPlaylist, PlaybackToken, PlayerType, TokenInfo,
    USER_AGENT, Variant, normalize_channel, parse_master, parse_media, parse_token_response,
    parse_token_value, pick_variant, token_request, usher_url,
};

#[derive(Debug, Clone)]
pub struct Resolved {
    pub channel: String,
    pub info: TokenInfo,
    pub master: MasterPlaylist,
    pub selected: Variant,
}

/// Blocking client. The app runs it on GPUI's background executor.
pub struct Client {
    agent: ureq::Agent,
}

impl Client {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(5)))
            .build();

        Self {
            agent: config.into(),
        }
    }

    pub fn playback_token(
        &self,
        channel: &str,
        player_type: PlayerType,
    ) -> Result<PlaybackToken, Error> {
        let body = token_request(channel, player_type)?;
        let text = self.post_text(GQL_URL, &body)?;

        parse_token_response(&text)
    }

    pub fn master_playlist(&self, url: &Url) -> Result<MasterPlaylist, Error> {
        let text = self.get_text(url)?;

        parse_master(&text, url)
    }

    pub fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let text = self.get_text(url)?;

        parse_media(&text, url)
    }

    /// Resolve a channel through GQL, usher, and the master playlist.
    pub fn resolve(&self, channel: &str) -> Result<Resolved, Error> {
        let channel = normalize_channel(channel)?;
        let token = self.playback_token(&channel, PlayerType::Site)?;
        let info = parse_token_value(&token.value)?;
        let master_url = usher_url(&channel, &token, false)?;
        let master = self.master_playlist(&master_url)?;
        let selected = pick_variant(&master, None)
            .cloned()
            .ok_or(Error::NoVariants)?;

        Ok(Resolved {
            channel,
            info,
            master,
            selected,
        })
    }

    fn post_text(&self, url: &str, body: &str) -> Result<String, Error> {
        self.with_retry(|| {
            self.agent
                .post(url)
                .header("Client-ID", CLIENT_ID)
                .header("Content-Type", "text/plain; charset=UTF-8")
                .header("User-Agent", USER_AGENT)
                .send(body)
                .and_then(read_body)
        })
    }

    fn get_text(&self, url: &Url) -> Result<String, Error> {
        self.with_retry(|| {
            self.agent
                .get(url.as_str())
                .header("User-Agent", USER_AGENT)
                .call()
                .and_then(read_body)
        })
    }

    /// One retry on transport errors and 5xx, with a short jittered pause.
    fn with_retry(
        &self,
        attempt: impl Fn() -> Result<String, ureq::Error>,
    ) -> Result<String, Error> {
        let mut retried = false;

        loop {
            match attempt() {
                Ok(text) => return Ok(text),
                Err(err) if !retried && retryable(&err) => {
                    retried = true;
                    backoff();
                }
                Err(err) => return Err(err.into()),
            }
        }
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

fn read_body(mut response: ureq::http::Response<ureq::Body>) -> Result<String, ureq::Error> {
    response.body_mut().read_to_string()
}

fn retryable(err: &ureq::Error) -> bool {
    match err {
        ureq::Error::Timeout(_) | ureq::Error::Io(_) => true,
        ureq::Error::StatusCode(status) => *status >= 500,
        _ => false,
    }
}

fn backoff() {
    let millis = 250 + rand::rng().random_range(0..250u64);
    std::thread::sleep(Duration::from_millis(millis));
}
