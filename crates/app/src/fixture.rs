//! A debug-only playback source for the CI smoke job.
//!
//! `SPECTATE_FIXTURE_URL` points at a live media playlist. The channel is
//! never resolved through Twitch, and the session is built from one synthetic
//! rendition so `begin_session`, the player bar, and the player itself run
//! unchanged. A release build does not compile this module.

use std::time::Duration;

use spectate_player::Url;
use spectate_twitch::{MasterPlaylist, Resolved, TokenInfo, parse_master};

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
