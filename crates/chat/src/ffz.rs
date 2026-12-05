use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rand::Rng;
use serde::Deserialize;

use crate::emotes::{Emote, EmoteSet};
use crate::{Error, USER_AGENT};

const API_BASE: &str = "https://api.frankerfacez.com/v1";
/// One set response is small; a broken body must not grow without limit.
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Reads FFZ channel and global emote sets into the same `EmoteSet` the
/// resolver uses. Endpoints: `/v1/room/id/{channel_id}` for the channel and
/// `/v1/set/global` for the global set, both at `api.frankerfacez.com`.
pub struct Ffz {
    agent: ureq::Agent,
    cancel: Option<Arc<AtomicBool>>,
}

impl Ffz {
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

    /// The channel's FFZ set. The room response carries every set the room
    /// can use and names its default set; when that set is present only it is
    /// kept, otherwise every set is flattened.
    pub fn channel_set(&self, channel_id: &str) -> Result<EmoteSet, Error> {
        if !valid_channel_id(channel_id) {
            return Err(Error::InvalidChannel);
        }

        let text = self.get_text(&format!("{API_BASE}/room/id/{channel_id}"))?;
        parse_room(&text)
    }

    /// Every global FFZ set, flattened. The endpoint returns a map of sets,
    /// not one set.
    pub fn global_set(&self) -> Result<EmoteSet, Error> {
        let text = self.get_text(&format!("{API_BASE}/set/global"))?;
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
                        .map_err(|_| Error::Http("FFZ returned a non-UTF-8 body".to_string()));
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

impl Default for Ffz {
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
            "FFZ response exceeds the {limit} byte limit"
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

pub fn parse_room(text: &str) -> Result<EmoteSet, Error> {
    let response: RoomResponse = serde_json::from_str(text)?;
    let RoomResponse { sets, room } = response;

    if let Some(id) = room.and_then(|room| room.set)
        && let Some(set) = sets.get(&id.to_string())
    {
        return Ok(to_set(std::iter::once(set), false));
    }

    Ok(to_set(sets.values(), false))
}

pub fn parse_global(text: &str) -> Result<EmoteSet, Error> {
    let response: GlobalResponse = serde_json::from_str(text)?;
    Ok(to_set(response.sets.values(), true))
}

fn to_set<'a>(sets: impl IntoIterator<Item = &'a SetResponse>, global: bool) -> EmoteSet {
    let mut out = EmoteSet::default();
    for set in sets {
        let Some(emoticons) = &set.emoticons else {
            continue;
        };
        for raw in emoticons {
            let Some(emote) = to_emote(raw, global) else {
                continue;
            };
            // The first set wins a name collision, and an emote repeated
            // inside one response keeps the first copy.
            if out.get(&emote.name).is_none() {
                out.insert(emote);
            }
        }
    }
    out
}

fn to_emote(raw: &RawEmote, global: bool) -> Option<Emote> {
    if raw.id == 0 {
        return None;
    }
    let name = raw.name.trim();
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return None;
    }

    let url = non_empty(&raw.urls, &["2", "4", "1"])?;
    let static4 = non_empty(&raw.urls, &["4"]);
    let animated2 = non_empty(&raw.animated, &["2"]);
    let animated1 = non_empty(&raw.animated, &["1"]);

    let (preview_url, preview_fallbacks) = if let Some(two) = animated2 {
        let mut fallbacks = Vec::new();
        if let Some(one) = animated1.filter(|one| one != &two) {
            fallbacks.push(one);
        }
        if let Some(four) = static4.clone().filter(|four| four != &two) {
            fallbacks.push(four);
        }
        (Some(two), fallbacks)
    } else if let Some(one) = animated1 {
        let fallbacks = static4.filter(|four| four != &one).into_iter().collect();
        (Some(one), fallbacks)
    } else {
        (static4.or_else(|| Some(url.clone())), Vec::new())
    };

    Some(Emote {
        id: raw.id.to_string(),
        name: name.to_string(),
        url,
        preview_url,
        preview_fallbacks,
        zero_width: raw.modifier,
        width: if raw.width == 0 { 28 } else { raw.width },
        height: if raw.height == 0 { 28 } else { raw.height },
        owner: None,
        seven_tv: false,
        global,
    })
}

fn non_empty(map: &HashMap<String, String>, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        map.get(*key)
            .map(|url| url.trim())
            .filter(|url| !url.is_empty())
            .map(str::to_string)
    })
}

#[derive(Deserialize)]
struct RoomResponse {
    #[serde(default)]
    sets: BTreeMap<String, SetResponse>,
    #[serde(default)]
    room: Option<Room>,
}

#[derive(Deserialize)]
struct Room {
    #[serde(default)]
    set: Option<u64>,
}

#[derive(Deserialize)]
struct GlobalResponse {
    #[serde(default)]
    sets: BTreeMap<String, SetResponse>,
}

#[derive(Deserialize)]
struct SetResponse {
    #[serde(default)]
    emoticons: Option<Vec<RawEmote>>,
}

#[derive(Deserialize)]
struct RawEmote {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    urls: HashMap<String, String>,
    #[serde(default)]
    animated: HashMap<String, String>,
    #[serde(default)]
    modifier: bool,
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::{Ffz, read_limited};
    use crate::Error;

    const ROOM: &str = r#"{
        "sets": {
            "100": {
                "emoticons": [
                    {
                        "id": 1,
                        "name": "Wave",
                        "width": 32,
                        "height": 32,
                        "urls": {
                            "1": "https://cdn.frankerfacez.com/emoticon/1/1",
                            "2": "https://cdn.frankerfacez.com/emoticon/1/2",
                            "4": "https://cdn.frankerfacez.com/emoticon/1/4"
                        },
                        "animated": {
                            "2": "https://cdn.frankerfacez.com/emoticon/1/animated/2"
                        },
                        "modifier": false
                    }
                ]
            },
            "200": {
                "emoticons": [
                    {
                        "id": 2,
                        "name": "Cat",
                        "urls": {"2": "https://cdn.frankerfacez.com/emoticon/2/2"},
                        "animated": {"1": "https://cdn.frankerfacez.com/emoticon/2/animated/1"},
                        "modifier": true
                    }
                ]
            }
        },
        "room": {"set": 200}
    }"#;

    const ALL_SETS: &str = r#"{
        "sets": {
            "100": {"emoticons": [{"id": 1, "name": "Wave", "urls": {"2": "https://cdn.frankerfacez.com/emoticon/1/2"}}]},
            "200": {"emoticons": [{"id": 2, "name": "Cat", "urls": {"2": "https://cdn.frankerfacez.com/emoticon/2/2"}}]}
        },
        "room": {}
    }"#;

    const GLOBAL: &str = r#"{
        "sets": {
            "global": {
                "emoticons": [
                    {"id": 3, "name": "Global", "urls": {"2": "https://cdn.frankerfacez.com/emoticon/3/2"}}
                ]
            }
        }
    }"#;

    #[test]
    fn keeps_the_room_default_set_only() {
        let set = super::parse_room(ROOM).unwrap();
        assert_eq!(set.len(), 1);
        assert!(set.get("Wave").is_none());

        let cat = set.get("Cat").unwrap();
        assert!(cat.zero_width);
        assert!(!cat.seven_tv);
        assert_eq!(cat.url, "https://cdn.frankerfacez.com/emoticon/2/2");
        assert_eq!(
            cat.preview_url.as_deref(),
            Some("https://cdn.frankerfacez.com/emoticon/2/animated/1")
        );
        assert!(cat.preview_fallbacks.is_empty());
        assert_eq!((cat.width, cat.height), (28, 28));
    }

    #[test]
    fn flattens_every_set_when_the_room_has_no_default() {
        let set = super::parse_room(ALL_SETS).unwrap();
        assert_eq!(set.len(), 2);
        assert!(set.get("Wave").is_some());
        assert!(set.get("Cat").is_some());
    }

    #[test]
    fn a_static_chat_url_prefers_two_x_and_a_card_prefers_animation() {
        let set = super::parse_room(
            r#"{"sets":{"1":{"emoticons":[
                {
                    "id": 4,
                    "name": "Moving",
                    "width": 64,
                    "height": 64,
                    "urls": {"1": "https://cdn.frankerfacez.com/emoticon/4/1", "2": "https://cdn.frankerfacez.com/emoticon/4/2", "4": "https://cdn.frankerfacez.com/emoticon/4/4"},
                    "animated": {"2": "https://cdn.frankerfacez.com/emoticon/4/animated/2", "1": "https://cdn.frankerfacez.com/emoticon/4/animated/1"}
                }
            ]}}}"#,
        )
        .unwrap();

        let moving = set.get("Moving").unwrap();
        assert_eq!(moving.url, "https://cdn.frankerfacez.com/emoticon/4/2");
        assert_eq!(
            moving.preview_url.as_deref(),
            Some("https://cdn.frankerfacez.com/emoticon/4/animated/2")
        );
        assert_eq!(
            moving.preview_fallbacks,
            vec![
                "https://cdn.frankerfacez.com/emoticon/4/animated/1".to_string(),
                "https://cdn.frankerfacez.com/emoticon/4/4".to_string()
            ]
        );
    }

    #[test]
    fn parses_the_global_map() {
        let set = super::parse_global(GLOBAL).unwrap();
        assert_eq!(set.len(), 1);
        assert!(set.get("Global").unwrap().global);
    }

    #[test]
    fn skips_empty_or_malformed_emotes() {
        let set = super::parse_room(
            r#"{"sets":{"1":{"emoticons":[
                {"id": 0, "name": "Zero", "urls": {"2": "https://cdn.frankerfacez.com/emoticon/0/2"}},
                {"id": 5, "name": "", "urls": {"2": "https://cdn.frankerfacez.com/emoticon/5/2"}},
                {"id": 6, "name": "NoUrl"},
                {"id": 7, "name": "Good", "urls": {"2": "https://cdn.frankerfacez.com/emoticon/7/2"}}
            ]}}}"#,
        )
        .unwrap();
        assert_eq!(set.len(), 1);
        assert!(set.get("Good").is_some());
    }

    #[test]
    fn a_null_set_list_is_empty_not_an_error() {
        let set =
            super::parse_room(r#"{"sets":{"1":{"emoticons":null}},"room":{"set":1}}"#).unwrap();
        assert!(set.is_empty());
        assert!(super::parse_global(r#"{"sets":{}}"#).unwrap().is_empty());
    }

    #[test]
    fn rejects_bad_channel_ids_without_a_request() {
        let client = Ffz::new();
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
        let client = Ffz::new().with_cancel(Arc::new(AtomicBool::new(true)));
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
