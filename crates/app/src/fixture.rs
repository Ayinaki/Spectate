//! A debug-only playback source for the CI smoke job.
//!
//! `SPECTATE_FIXTURE_URL` points at a live media playlist. The channel is
//! never resolved through Twitch, and the session is built from one synthetic
//! rendition so `begin_session`, the player bar, and the player itself run
//! unchanged. A release build does not compile this module.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use spectate_player::Url;
use spectate_proxy::{CleanSession, Error, ProxyConfig, Upstream};
use spectate_twitch::{
    MasterPlaylist, MediaPlaylist, Resolved, TokenInfo, Variant, parse_master, parse_media,
};

/// The local chat socket the fixture serves, when the override is set.
pub fn chat_url() -> Option<String> {
    let raw = std::env::var("SPECTATE_FIXTURE_CHAT_URL").ok()?;
    let raw = raw.trim();

    if raw.is_empty() {
        return None;
    }

    if raw.starts_with("ws://") || raw.starts_with("wss://") {
        Some(raw.to_string())
    } else {
        tracing::warn!(value = %raw, "SPECTATE_FIXTURE_CHAT_URL is not a ws url");
        None
    }
}

/// Whether the debug fixture chat is the chat source.
pub fn chat_active() -> bool {
    chat_url().is_some()
}

/// The fixed login the fixture chat accepts. No Twitch account is involved.
pub fn chat_credentials() -> Option<spectate_chat::ChatCredentials> {
    chat_active().then(|| spectate_chat::ChatCredentials {
        login: "fixtureviewer".to_string(),
        token: "oauth:fixture".to_string(),
    })
}

/// The line the composer sends once the scripted rows are in.
pub fn chat_send_text() -> Option<String> {
    let raw = std::env::var("SPECTATE_FIXTURE_CHAT_SEND").ok()?;
    let raw = raw.trim();

    (!raw.is_empty()).then(|| raw.to_string())
}

/// The channel name the fixture session reports. It is not a Twitch login.
pub const CHANNEL: &str = "fixture";

/// The live playlist the smoke job points at, when the override is set.
pub fn playlist_url() -> Option<Url> {
    let raw = std::env::var("SPECTATE_FIXTURE_URL").ok()?;
    let raw = raw.trim();

    if raw.is_empty() {
        return None;
    }

    match Url::parse(raw) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => Some(url),
        _ => {
            tracing::warn!(value = %raw, "SPECTATE_FIXTURE_URL is not an http url");
            None
        }
    }
}

/// The body the live usher sends for a channel with no stream up. The fixture
/// answers the playlist with it once its stream goes offline, so the app meets
/// the same 404 a real end of stream leaves behind.
const OFFLINE_BODY: &str = "Can not find channel";

/// Ask the fixture playlist whether its stream has gone offline. This is the
/// resolve the app would make against Twitch, previewed on loopback: a 404
/// carrying the usher's body means the channel is not live, which is a final
/// answer. A transport error or any other status is not an offline channel, so
/// the caller carries on and the player reports the real failure.
pub fn went_offline(url: &Url) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(2)))
        .http_status_as_error(false)
        .build()
        .into();
    let Ok(mut response) = agent.get(url.as_str()).call() else {
        return false;
    };
    if response.status().as_u16() != 404 {
        return false;
    }
    let Ok(body) = response.body_mut().read_to_string() else {
        return false;
    };
    body.contains(OFFLINE_BODY)
}

/// The stream a channel plays in fixture mode. `SPECTATE_FIXTURE_URL` is the
/// watched channel; `SPECTATE_FIXTURE_NEXT_URL` is a second live playlist for
/// the login in `SPECTATE_FIXTURE_NEXT_LOGIN`, which is what an auto-next run
/// moves onto. Any other login falls back to the first URL.
pub fn stream(channel: &str) -> Option<(Url, String)> {
    let main = playlist_url()?;
    let next_login = std::env::var("SPECTATE_FIXTURE_NEXT_LOGIN")
        .unwrap_or_else(|_| "fixturetwo".to_string())
        .trim()
        .to_ascii_lowercase();
    if channel.eq_ignore_ascii_case(&next_login)
        && let Ok(raw) = std::env::var("SPECTATE_FIXTURE_NEXT_URL")
        && let Ok(url) = Url::parse(raw.trim())
        && matches!(url.scheme(), "http" | "https")
    {
        return Some((url, next_login));
    }
    Some((main, CHANNEL.to_string()))
}

/// The fixture server as the proxy's upstream. The clean session is the
/// fixture's own `/clean.m3u8`, so an ad break needs no Twitch resolve. Only
/// `SPECTATE_FIXTURE_URL` selects this; an ordinary launch keeps the live
/// upstream.
pub fn with_fixture_upstream(mut config: ProxyConfig) -> ProxyConfig {
    let normal = config.normal_url.clone();
    config.upstream = Arc::new(FixtureUpstream {
        clean: clean_url(&normal, "/clean.m3u8"),
        preview: clean_url(&normal, "/preview.m3u8"),
        mode: fixture_mode(),
        started: Instant::now(),
    });
    config
}

/// What the break tests need from the fixture server. The server picks the
/// playlists from the same environment variable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FixtureMode {
    AdBreak,
    Preview,
    Timeout,
}

fn fixture_mode() -> FixtureMode {
    match std::env::var("SPECTATE_FIXTURE_MODE") {
        Ok(mode) if mode.trim() == "preview" => FixtureMode::Preview,
        Ok(mode) if mode.trim() == "timeout" => FixtureMode::Timeout,
        _ => FixtureMode::AdBreak,
    }
}

fn clean_url(normal: &Url, path: &str) -> Url {
    let mut clean = normal.clone();
    clean.set_path(path);
    clean.set_query(None);
    clean
}

struct FixtureUpstream {
    clean: Url,
    preview: Url,
    mode: FixtureMode,
    started: Instant,
}

impl Upstream for FixtureUpstream {
    fn media_playlist(&self, url: &Url) -> Result<MediaPlaylist, Error> {
        let text = fetch(url)?;
        parse_media(&text, url).map_err(|err| Error::Upstream(err.to_string()))
    }

    fn bytes(&self, url: &Url) -> Result<Vec<u8>, Error> {
        let mut response = request(url)?;
        response
            .body_mut()
            .read_to_vec()
            .map_err(|err| Error::Upstream(err.to_string()))
    }

    fn clean_session(
        &self,
        _channel: &str,
        wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        // Every full-quality session carries an ad at its tail until the
        // fixture says the break has a clean one. The timeout mode never has
        // one, so the proxy's break deadline is the only way out.
        if self.mode == FixtureMode::Timeout {
            return Err(Error::Upstream(
                "the full-quality clean session is in a break".to_string(),
            ));
        }
        if self.mode == FixtureMode::Preview && self.started.elapsed() < Duration::from_secs(18) {
            return Err(Error::Upstream(
                "the full-quality clean session is in a break".to_string(),
            ));
        }
        Ok(CleanSession {
            variant: wanted.clone(),
            url: self.clean.clone(),
        })
    }

    fn preview_session(
        &self,
        _channel: &str,
        wanted: &Variant,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<CleanSession, Error> {
        if self.mode != FixtureMode::Preview {
            return Err(Error::Upstream(
                "no preview session in the fixture".to_string(),
            ));
        }
        let mut preview = wanted.clone();
        preview.id = "360p".to_string();
        preview.resolution = Some((640, 360));
        Ok(CleanSession {
            variant: preview,
            url: self.preview.clone(),
        })
    }
}

fn request(url: &Url) -> Result<ureq::http::Response<ureq::Body>, Error> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .build()
        .into();
    agent
        .get(url.as_str())
        .call()
        .map_err(|err| Error::Upstream(err.to_string()))
}

fn fetch(url: &Url) -> Result<String, Error> {
    let mut response = request(url)?;
    response
        .body_mut()
        .read_to_string()
        .map_err(|err| Error::Upstream(err.to_string()))
}

/// Build the session from one rendition, so the rest of the playback path runs
/// without a resolve. The URL is a live media playlist, not a master.
pub fn resolved(login: &str, url: Url) -> Option<Resolved> {
    let master_text = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=400000,RESOLUTION=320x180,CODECS=\"avc1.42c01e,mp4a.40.2\"\n{url}\n"
    );
    let master: MasterPlaylist = parse_master(&master_text, &url).ok()?;
    let selected = master.variants.first()?.clone();

    Some(Resolved {
        channel: login.to_string(),
        info: TokenInfo {
            channel: login.to_string(),
            channel_id: None,
        },
        master,
        master_text,
        selected,
        web_session: false,
    })
}
