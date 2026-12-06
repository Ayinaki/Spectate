use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rand::Rng;
use serde::Deserialize;

use crate::emotes::{Emote, EmoteSet};
use crate::{Error, USER_AGENT};

const API_BASE: &str = "https://api.betterttv.net/3/cached";
/// One response is small; a broken body must not grow without limit.
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// BTTV emote ids are short alphanumeric values.
const MAX_EMOTE_ID_LEN: usize = 32;

/// Reads BTTV channel and global emote sets into the same `EmoteSet` the
/// resolver uses. Endpoints: `/3/cached/users/twitch/{channel_id}` for the
/// channel's own and shared emotes, and `/3/cached/emotes/global` for the
/// global set, both at `api.betterttv.net`.
pub struct Bttv {
    agent: ureq::Agent,
    cancel: Option<Arc<AtomicBool>>,
}

impl Bttv {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(8)))
            .timeout_connect(Some(Duration::from_secs(5)))
            .build();

        Self {
            agent: config.into(),
            cancel: None,
        }
    }

    /// Attach a cancellation flag. Once it is set, a retry stops and the
    /// request returns `Error::Cancelled`; an in-flight blocking call still
    /// runs to its own timeout.
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// The channel set: its own emotes first, then the shared ones. The first
    /// copy of a name wins.
    pub fn channel_set(&self, channel_id: &str) -> Result<EmoteSet, Error> {
        if !valid_channel_id(channel_id) {
            return Err(Error::InvalidChannel);
        }

        let text = self.get_text(&format!("{API_BASE}/users/twitch/{channel_id}"))?;
        parse_channel(&text)
    }

    pub fn global_set(&self) -> Result<EmoteSet, Error> {
        let text = self.get_text(&format!("{API_BASE}/emotes/global"))?;
        parse_global(&text)
    }

    fn get_text(&self, url: &str) -> Result<String, Error> {
        let mut retried = false;
        self.check_cancel()?;

        loop {
            self.check_cancel()?;
            match self.agent.get(url).header("User-Agent", USER_AGENT).call() {
                Ok(mut response) => {
                    let bytes = read_limited(response.body_mut().as_reader(), MAX_BODY_BYTES)?;
                    self.check_cancel()?;
                    return String::from_utf8(bytes)
                        .map_err(|_| Error::Http("BTTV returned a non-UTF-8 body".to_string()));
                }
                Err(err) if !retried && retryable(&err) => {
                    retried = true;
                    self.backoff()?;
                }
                Err(err) => return Err(err.into()),
            }
        }
    }

    fn check_cancel(&self) -> Result<(), Error> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
        {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    fn backoff(&self) -> Result<(), Error> {
        self.check_cancel()?;
        let millis = 250 + rand::rng().random_range(0..250u64);
        let deadline = Instant::now() + Duration::from_millis(millis);
        while Instant::now() < deadline {
            self.check_cancel()?;
            std::thread::sleep(Duration::from_millis(25));
        }
        self.check_cancel()
    }
}

impl Default for Bttv {
    fn default() -> Self {
        Self::new()
    }
}

fn valid_channel_id(channel_id: &str) -> bool {
    !channel_id.is_empty()
        && channel_id.len() <= 20
        && channel_id.bytes().all(|byte| byte.is_ascii_digit())
}

fn read_limited(mut reader: impl Read, limit: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(Error::Http(format!(
            "BTTV response exceeds the {limit} byte limit"
        )));
    }
    Ok(bytes)
}

fn retryable(err: &ureq::Error) -> bool {
    match err {
        ureq::Error::Timeout(_) | ureq::Error::Io(_) => true,
        ureq::Error::StatusCode(status) => *status >= 500,
        _ => false,
    }
}

pub fn parse_channel(text: &str) -> Result<EmoteSet, Error> {
    let response: ChannelResponse = serde_json::from_str(text)?;
    let mut set = EmoteSet::default();

    for raw in response
        .channel_emotes
        .into_iter()
        .chain(response.shared_emotes)
    {
        let Some(emote) = to_emote(&raw, false) else {
            continue;
        };
        if set.get(&emote.name).is_none() {
            set.insert(emote);
        }
    }

    Ok(set)
}

pub fn parse_global(text: &str) -> Result<EmoteSet, Error> {
    let response: Vec<RawEmote> = serde_json::from_str(text)?;
    let mut set = EmoteSet::default();

    for raw in &response {
        let Some(emote) = to_emote(raw, true) else {
            continue;
        };
        if set.get(&emote.name).is_none() {
            set.insert(emote);
        }
    }

    Ok(set)
}

fn to_emote(raw: &RawEmote, global: bool) -> Option<Emote> {
    let id = raw.id.trim();
    if id.is_empty()
        || id.len() > MAX_EMOTE_ID_LEN
        || !id.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }

    let name = raw.code.trim();
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return None;
    }

    let ext = match raw.image_type.trim().to_ascii_lowercase().as_str() {
        "gif" => "gif",
        "png" => "png",
        _ => "webp",
    };
    let base = format!("https://cdn.betterttv.net/emote/{id}");
    // A GIF animates even when the payload only says `imageType: gif`, so the
    // card uses the animated file and falls back to the smaller GIF and then
    // the 4x frame.
    let animated = raw.animated || ext == "gif";
    let preview_fallbacks = if animated {
        vec![format!("{base}/1x.gif"), format!("{base}/4x.{ext}")]
    } else {
        Vec::new()
    };

    Some(Emote {
        id: id.to_string(),
        name: name.to_string(),
        url: format!("{base}/2x.{ext}"),
        preview_url: Some(if animated {
            format!("{base}/2x.gif")
        } else {
            format!("{base}/4x.{ext}")
        }),
        preview_fallbacks,
        zero_width: raw.modifier,
        width: if raw.width == 0 { 28 } else { raw.width },
        height: if raw.height == 0 { 28 } else { raw.height },
        owner: None,
        seven_tv: false,
        global,
    })
}

#[derive(Deserialize)]
struct ChannelResponse {
    #[serde(default, rename = "channelEmotes")]
    channel_emotes: Vec<RawEmote>,
    #[serde(default, rename = "sharedEmotes")]
    shared_emotes: Vec<RawEmote>,
}

#[derive(Deserialize)]
struct RawEmote {
    #[serde(default)]
    id: String,
    #[serde(default)]
    code: String,
    #[serde(default, rename = "imageType")]
    image_type: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    animated: bool,
    #[serde(default)]
    modifier: bool,
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::{Bttv, read_limited};
    use crate::Error;

    const CHANNEL: &str = r#"{
        "id": "channel",
        "channelEmotes": [
            {
                "id": "abc123",
                "code": "catJAM",
                "imageType": "gif",
                "width": 64,
                "height": 64,
                "animated": true,
                "modifier": false
            }
        ],
        "sharedEmotes": [
            {
                "id": "def456",
                "code": "Pepe",
                "imageType": "webp",
                "width": 32,
                "height": 32,
                "animated": false,
                "modifier": true
            }
        ]
    }"#;

    const GLOBAL: &str = r#"[
        {
            "id": "ghi789",
            "code": "Global",
            "imageType": "webp",
            "width": 32,
            "height": 32,
            "animated": false
        }
    ]"#;

    #[test]
    fn reads_own_and_shared_channel_emotes() {
        let set = super::parse_channel(CHANNEL).unwrap();
        assert_eq!(set.len(), 2);

        let cat = set.get("catJAM").unwrap();
        assert_eq!(cat.url, "https://cdn.betterttv.net/emote/abc123/2x.gif");
        assert_eq!(
            cat.preview_url.as_deref(),
            Some("https://cdn.betterttv.net/emote/abc123/2x.gif")
        );
        assert_eq!(
            cat.preview_fallbacks,
            vec![
                "https://cdn.betterttv.net/emote/abc123/1x.gif".to_string(),
                "https://cdn.betterttv.net/emote/abc123/4x.gif".to_string()
            ]
        );
        assert!(!cat.zero_width);
        assert_eq!((cat.width, cat.height), (64, 64));
        assert!(!cat.global);

        let pepe = set.get("Pepe").unwrap();
        assert!(pepe.zero_width);
        assert_eq!(pepe.url, "https://cdn.betterttv.net/emote/def456/2x.webp");
        assert_eq!(
            pepe.preview_url.as_deref(),
            Some("https://cdn.betterttv.net/emote/def456/4x.webp")
        );
        assert!(pepe.preview_fallbacks.is_empty());
        assert!(!pepe.global);
    }

    #[test]
    fn parses_the_global_list() {
        let set = super::parse_global(GLOBAL).unwrap();
        assert_eq!(set.len(), 1);
        assert!(set.get("Global").unwrap().global);
        assert_eq!(
            set.get("Global").unwrap().url,
            "https://cdn.betterttv.net/emote/ghi789/2x.webp"
        );
    }

    #[test]
    fn skips_empty_and_malformed_emotes() {
        let set = super::parse_channel(
            r#"{
                "channelEmotes": [
                    {"id": "", "code": "NoId", "imageType": "webp"},
                    {"id": "bad id", "code": "SpaceId", "imageType": "webp"},
                    {"id": "ok1", "code": "", "imageType": "webp"},
                    {"id": "ok2", "code": "Two Words", "imageType": "webp"},
                    {"id": "ok3", "code": "Good", "imageType": "webp"}
                ],
                "sharedEmotes": []
            }"#,
        )
        .unwrap();
        assert_eq!(set.len(), 1);
        assert!(set.get("Good").is_some());
    }

    #[test]
    fn an_empty_response_is_an_empty_set() {
        assert!(
            super::parse_channel(r#"{"channelEmotes":[],"sharedEmotes":[]}"#)
                .unwrap()
                .is_empty()
        );
        assert!(super::parse_global("[]").unwrap().is_empty());
        assert!(super::parse_channel("{}").unwrap().is_empty());
    }

    #[test]
    fn rejects_bad_channel_ids_without_a_request() {
        let client = Bttv::new();
        assert!(matches!(client.channel_set(""), Err(Error::InvalidChannel)));
        assert!(matches!(
            client.channel_set("12x"),
            Err(Error::InvalidChannel)
        ));
        assert!(matches!(
            client.channel_set("-123"),
            Err(Error::InvalidChannel)
        ));
    }

    #[test]
    fn a_cancelled_client_does_not_start_a_request() {
        let client = Bttv::new().with_cancel(Arc::new(AtomicBool::new(true)));
        let result = client.channel_set("12345");
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn the_body_reader_stops_at_the_limit() {
        let exact = read_limited(Cursor::new(vec![7u8; 16]), 16).unwrap();
        assert_eq!(exact.len(), 16);

        let oversized = read_limited(Cursor::new(vec![7u8; 17]), 16);
        assert!(matches!(oversized, Err(Error::Http(_))));
    }
}
