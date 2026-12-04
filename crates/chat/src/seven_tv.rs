use std::io::Read;
use std::time::Duration;

use rand::Rng;
use serde::Deserialize;

use crate::emotes::{Emote, EmoteSet};
use crate::{Error, USER_AGENT};

const API_BASE: &str = "https://7tv.io/v3";
const ZERO_WIDTH_FLAG: i64 = 256;

pub struct SevenTv {
    agent: ureq::Agent,
}

impl SevenTv {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .timeout_connect(Some(Duration::from_secs(5)))
            .build();

        Self {
            agent: config.into(),
        }
    }

    pub fn channel_set(&self, channel_id: &str) -> Result<EmoteSet, Error> {
        if channel_id.is_empty() || !channel_id.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(Error::InvalidChannel);
        }

        let text = self.get_text(&format!("{API_BASE}/users/twitch/{channel_id}"))?;
        let lookup = parse_user_response(&text)?;
        if let Some(set) = lookup.set {
            return Ok(set);
        }

        let Some(set_id) = lookup.set_id else {
            return Err(Error::MissingEmoteSet);
        };
        let text = self.get_text(&format!("{API_BASE}/emote-sets/{set_id}"))?;
        parse_set(&text)
    }

    pub fn global_set(&self) -> Result<EmoteSet, Error> {
        let text = self.get_text(&format!("{API_BASE}/emote-sets/global"))?;
        parse_global(&text)
    }

    /// The set endpoints carry `owner: null`, so the uploader comes from the
    /// emote's own detail endpoint. The app calls this lazily for a hover card.
    pub fn emote_owner(&self, emote_id: &str) -> Result<Option<String>, Error> {
        let id = emote_id.trim();
        let valid = !id.is_empty()
            && id.len() <= 26
            && id
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
        if !valid {
            return Err(Error::Twitch("invalid emote id".to_string()));
        }

        let text = self.get_text(&format!("{API_BASE}/emotes/{id}"))?;
        parse_emote_owner(&text)
    }

    pub fn download(&self, url: &str) -> Result<Vec<u8>, Error> {
        let mut retried = false;

        loop {
            match self.agent.get(url).header("User-Agent", USER_AGENT).call() {
                Ok(mut response) => {
                    let mut bytes = Vec::new();
                    response
                        .body_mut()
                        .as_reader()
                        .read_to_end(&mut bytes)
                        .map_err(|err| Error::Http(err.to_string()))?;
                    return Ok(bytes);
                }
                Err(err) if !retried && retryable(&err) => {
                    retried = true;
                    backoff();
                }
                Err(err) => return Err(err.into()),
            }
        }
    }

    fn get_text(&self, url: &str) -> Result<String, Error> {
        let mut retried = false;

        loop {
            match self.agent.get(url).header("User-Agent", USER_AGENT).call() {
                Ok(mut response) => {
                    return response
                        .body_mut()
                        .read_to_string()
                        .map_err(|err| Error::Http(err.to_string()));
                }
                Err(err) if !retried && retryable(&err) => {
                    retried = true;
                    backoff();
                }
                Err(err) => return Err(err.into()),
            }
        }
    }
}

impl Default for SevenTv {
    fn default() -> Self {
        Self::new()
    }
}

pub fn download(url: &str) -> Result<Vec<u8>, Error> {
    SevenTv::new().download(url)
}

pub struct EmoteLookup {
    pub set: Option<EmoteSet>,
    pub set_id: Option<String>,
}

pub fn parse_user_response(text: &str) -> Result<EmoteLookup, Error> {
    let response: UserResponse = serde_json::from_str(text)?;
    Ok(EmoteLookup {
        set: response.emote_set.map(|set| to_set(set, false)),
        set_id: response.emote_set_id,
    })
}

pub fn parse_set(text: &str) -> Result<EmoteSet, Error> {
    let response: SetResponse = serde_json::from_str(text)?;
    Ok(to_set(response, false))
}

pub fn parse_emote_owner(text: &str) -> Result<Option<String>, Error> {
    let response: EmoteResponse = serde_json::from_str(text)?;
    Ok(response.owner.and_then(owner_name))
}

pub fn parse_global(text: &str) -> Result<EmoteSet, Error> {
    let response: GlobalResponse = serde_json::from_str(text)?;
    Ok(to_set(
        SetResponse {
            emotes: response.emotes,
        },
        true,
    ))
}

fn to_set(response: SetResponse, global: bool) -> EmoteSet {
    let mut set = EmoteSet::default();
    for raw in response.emotes {
        if let Some(emote) = to_emote(raw, global) {
            set.insert(emote);
        }
    }
    set
}

fn to_emote(raw: RawEmote, global: bool) -> Option<Emote> {
    let file = pick_file(&raw.data)?;
    let base = if raw.data.host.url.is_empty() {
        format!("https://cdn.7tv.app/emote/{}", raw.id)
    } else {
        normalize_host(&raw.data.host.url)
    };
    let owner = raw.owner.and_then(owner_name);

    Some(Emote {
        id: raw.id,
        name: raw.name,
        url: format!("{}/{}", base.trim_end_matches('/'), file.name),
        zero_width: raw.flags & ZERO_WIDTH_FLAG != 0,
        width: file.width.max(1),
        height: file.height.max(1),
        owner,
        seven_tv: true,
        global,
    })
}

fn pick_file(data: &RawData) -> Option<&RawFile> {
    let wanted = if data.animated { "GIF" } else { "WEBP" };
    data.host
        .files
        .iter()
        .find(|file| file.format.eq_ignore_ascii_case(wanted) && file.name.starts_with("2x."))
        .or_else(|| {
            data.host
                .files
                .iter()
                .find(|file| file.format.eq_ignore_ascii_case(wanted))
        })
        .or_else(|| data.host.files.first())
}

fn owner_name(owner: RawOwner) -> Option<String> {
    let display = owner.display_name.trim();
    if !display.is_empty() {
        return Some(display.to_string());
    }
    let username = owner.username.trim();
    (!username.is_empty()).then(|| username.to_string())
}

fn normalize_host(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("//") {
        format!("https://{rest}")
    } else if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else {
        format!("https://{url}")
    }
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

#[derive(Deserialize)]
struct UserResponse {
    #[serde(default)]
    emote_set: Option<SetResponse>,
    #[serde(default)]
    emote_set_id: Option<String>,
}

#[derive(Deserialize)]
struct EmoteResponse {
    #[serde(default)]
    owner: Option<RawOwner>,
}

#[derive(Deserialize)]
struct SetResponse {
    #[serde(default)]
    emotes: Vec<RawEmote>,
}

#[derive(Deserialize)]
struct GlobalResponse {
    #[serde(default)]
    emotes: Vec<RawEmote>,
}

#[derive(Deserialize)]
struct RawEmote {
    id: String,
    name: String,
    #[serde(default)]
    flags: i64,
    #[serde(default)]
    owner: Option<RawOwner>,
    data: RawData,
}

#[derive(Deserialize)]
struct RawOwner {
    #[serde(default)]
    username: String,
    #[serde(default, rename = "displayName", alias = "display_name")]
    display_name: String,
}

#[derive(Deserialize)]
struct RawData {
    #[serde(default)]
    animated: bool,
    host: RawHost,
}

#[derive(Deserialize)]
struct RawHost {
    #[serde(default)]
    url: String,
    #[serde(default)]
    files: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawFile {
    name: String,
    format: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
}

#[cfg(test)]
mod tests {
    use super::{parse_emote_owner, parse_global, parse_set, parse_user_response};

    const SET: &str = r#"{
        "emotes": [
            {
                "id": "01ABC",
                "name": "catJAM",
                "flags": 256,
                "data": {
                    "animated": true,
                    "host": {
                        "url": "//cdn.7tv.app/emote/01ABC",
                        "files": [
                            {"name": "1x.webp", "format": "WEBP", "width": 32, "height": 32},
                            {"name": "2x.gif", "format": "GIF", "width": 64, "height": 64}
                        ]
                    }
                }
            },
            {
                "id": "02DEF",
                "name": "Pepe",
                "flags": 0,
                "data": {
                    "animated": false,
                    "host": {
                        "url": "//cdn.7tv.app/emote/02DEF",
                        "files": [
                            {"name": "2x.webp", "format": "WEBP", "width": 64, "height": 64}
                        ]
                    }
                }
            }
        ]
    }"#;

    #[test]
    fn parses_set_and_picks_animated_gif() {
        let set = parse_set(SET).unwrap();
        let cat = set.get("catJAM").unwrap();
        assert!(cat.zero_width);
        assert_eq!(cat.url, "https://cdn.7tv.app/emote/01ABC/2x.gif");
        assert_eq!((cat.width, cat.height), (64, 64));
        assert!(cat.seven_tv);

        let pepe = set.get("Pepe").unwrap();
        assert!(!pepe.zero_width);
        assert_eq!(pepe.url, "https://cdn.7tv.app/emote/02DEF/2x.webp");
    }

    #[test]
    fn parses_the_owner_display_name_and_falls_back_to_the_username() {
        let set = parse_set(r#"{
            "emotes": [
                {
                    "id": "01ABC",
                    "name": "catJAM",
                    "flags": 0,
                    "owner": {"username": "kristiian_i", "displayName": "KRISTIIAN_I"},
                    "data": {"animated": false, "host": {"url": "//cdn.7tv.app/emote/01ABC", "files": [{"name": "2x.webp", "format": "WEBP", "width": 64, "height": 64}]}}
                },
                {
                    "id": "02DEF",
                    "name": "Pepe",
                    "flags": 0,
                    "owner": {"username": "ohnepixel"},
                    "data": {"animated": false, "host": {"url": "//cdn.7tv.app/emote/02DEF", "files": [{"name": "2x.webp", "format": "WEBP", "width": 64, "height": 64}]}}
                }
            ]
        }"#)
        .unwrap();

        assert_eq!(
            set.get("catJAM").unwrap().owner.as_deref(),
            Some("KRISTIIAN_I")
        );
        assert_eq!(set.get("Pepe").unwrap().owner.as_deref(), Some("ohnepixel"));
    }

    #[test]
    fn an_emote_without_an_owner_has_none() {
        let set = parse_set(SET).unwrap();
        assert_eq!(set.get("catJAM").unwrap().owner, None);
    }

    #[test]
    fn parses_the_owner_from_the_emote_detail() {
        let text = r#"{
            "id": "01GHJYX4W80005FXX6VG1VP8QT",
            "name": "HUH",
            "owner": {
                "id": "01FAVT6KQR000C0Z8TR69PABFF",
                "username": "shmovy",
                "display_name": "Shmovy"
            }
        }"#;
        assert_eq!(parse_emote_owner(text).unwrap().as_deref(), Some("Shmovy"));

        let text = r#"{"id":"01GHJYX4W80005FXX6VG1VP8QT","name":"HUH","owner":null}"#;
        assert_eq!(parse_emote_owner(text).unwrap(), None);
    }

    #[test]
    fn parses_global_shape() {
        let set = parse_global(r#"{"emotes":[{"id":"1","name":"G","flags":0,"data":{"animated":false,"host":{"url":"//cdn.7tv.app/emote/1","files":[{"name":"2x.webp","format":"WEBP","width":32,"height":32}]}}}]}"#)
            .unwrap();
        assert_eq!(set.len(), 1);
        assert!(set.get("G").is_some());
    }

    #[test]
    fn null_inline_set_uses_the_id() {
        let lookup =
            parse_user_response(r#"{"emote_set":null,"emote_set_id":"01SET","username":"x"}"#)
                .unwrap();
        assert!(lookup.set.is_none());
        assert_eq!(lookup.set_id.as_deref(), Some("01SET"));
    }

    #[test]
    fn inline_set_is_used_without_a_second_fetch() {
        let text = format!(r#"{{"emote_set":{SET},"emote_set_id":"01SET"}}"#);
        let lookup = parse_user_response(&text).unwrap();
        assert_eq!(lookup.set.unwrap().len(), 2);
    }
}
