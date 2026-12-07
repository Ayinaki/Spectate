use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rand::Rng;
use serde::Deserialize;

use crate::emotes::{Emote, EmoteSet};
use crate::{Error, USER_AGENT};

const API_BASE: &str = "https://7tv.io/v3";
const ZERO_WIDTH_FLAG: i64 = 256;
/// Emote downloads are bounded; a broken body must not grow without limit.
pub const MAX_DOWNLOAD_BYTES: usize = 8 * 1024 * 1024;
/// A set or user response is small. The split-set fetch used to read without
/// a cap, unlike FFZ and BTTV.
const MAX_SET_BODY_BYTES: usize = 4 * 1024 * 1024;

pub struct SevenTv {
    agent: ureq::Agent,
    cancel: Option<Arc<AtomicBool>>,
}

impl SevenTv {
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

    pub fn channel_set(&self, channel_id: &str) -> Result<ChannelSet, Error> {
        if channel_id.is_empty() || !channel_id.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(Error::InvalidChannel);
        }

        let text = self.get_text(&format!("{API_BASE}/users/twitch/{channel_id}"))?;
        let lookup = parse_user_response(&text)?;
        if let Some(set) = lookup.set {
            return Ok(ChannelSet {
                id: lookup.set_id,
                set,
            });
        }

        let Some(set_id) = lookup.set_id else {
            return Err(Error::MissingEmoteSet);
        };
        let set = self.emote_set(&set_id)?;
        Ok(ChannelSet {
            id: Some(set_id),
            set,
        })
    }

    /// Fetch one emote set by id. The split user response uses it, and the
    /// live watcher refetches through it after a change.
    pub fn emote_set(&self, set_id: &str) -> Result<EmoteSet, Error> {
        if !valid_set_id(set_id) {
            return Err(Error::Twitch("invalid emote set id".to_string()));
        }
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
        self.download_limited(url, MAX_DOWNLOAD_BYTES)
    }

    /// Download at most `limit` bytes. A declared `Content-Length` above the
    /// limit is rejected before reading, and an underestimated body is cut off
    /// by a bounded reader.
    pub fn download_limited(&self, url: &str, limit: usize) -> Result<Vec<u8>, Error> {
        let mut retried = false;
        self.check_cancel()?;

        loop {
            self.check_cancel()?;
            match self.agent.get(url).header("User-Agent", USER_AGENT).call() {
                Ok(mut response) => {
                    if let Some(length) = response
                        .headers()
                        .get("content-length")
                        .and_then(|value| value.to_str().ok())
                        .and_then(|value| value.parse::<usize>().ok())
                        && length > limit
                    {
                        return Err(Error::DownloadTooLarge(limit));
                    }
                    let bytes = read_limited(response.body_mut().as_reader(), limit)?;
                    self.check_cancel()?;
                    return Ok(bytes);
                }
                Err(err) if !retried && retryable(&err) => {
                    retried = true;
                    self.backoff()?;
                }
                Err(err) => return Err(err.into()),
            }
        }
    }

    fn get_text(&self, url: &str) -> Result<String, Error> {
        let mut retried = false;
        self.check_cancel()?;

        loop {
            self.check_cancel()?;
            match self.agent.get(url).header("User-Agent", USER_AGENT).call() {
                Ok(mut response) => {
                    return read_text_limited(response.body_mut().as_reader(), MAX_SET_BODY_BYTES);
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
        let millis = 250 + rand::rng().random_range(0..250u64);
        let deadline = std::time::Instant::now() + Duration::from_millis(millis);
        while std::time::Instant::now() < deadline {
            self.check_cancel()?;
            std::thread::sleep(Duration::from_millis(25));
        }
        self.check_cancel()
    }
}

/// A channel's resolved emote set. The id is the key the EventAPI subscribes
/// to, and it is `None` only when 7TV returned neither an inline set nor one.
pub struct ChannelSet {
    pub id: Option<String>,
    pub set: EmoteSet,
}

impl Default for SevenTv {
    fn default() -> Self {
        Self::new()
    }
}

/// Chat image downloads share one client, so a burst of emotes reuses the
/// CDN connections instead of paying a fresh TLS handshake for every image.
static IMAGE_CLIENT: OnceLock<SevenTv> = OnceLock::new();

pub fn download_limited(url: &str, limit: usize) -> Result<Vec<u8>, Error> {
    IMAGE_CLIENT
        .get_or_init(SevenTv::new)
        .download_limited(url, limit)
}

fn read_limited(mut reader: impl Read, limit: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(Error::DownloadTooLarge(limit));
    }
    Ok(bytes)
}

fn read_text_limited(reader: impl Read, limit: usize) -> Result<String, Error> {
    String::from_utf8(read_limited(reader, limit)?).map_err(|err| Error::Http(err.to_string()))
}

pub struct EmoteLookup {
    pub set: Option<EmoteSet>,
    pub set_id: Option<String>,
}

pub fn parse_user_response(text: &str) -> Result<EmoteLookup, Error> {
    let response: UserResponse = serde_json::from_str(text)?;
    let inline_id = response
        .emote_set
        .as_ref()
        .map(|set| set.id.clone())
        .filter(|id| !id.is_empty());
    Ok(EmoteLookup {
        set: response.emote_set.map(|set| to_set(set, false)),
        set_id: response.emote_set_id.or(inline_id),
    })
}

/// 7TV object ids are ULIDs. The check also keeps an id safe to paste into a
/// subscribe frame's JSON.
pub(crate) fn valid_set_id(set_id: &str) -> bool {
    !set_id.is_empty()
        && set_id.len() <= 40
        && set_id.bytes().all(|byte| byte.is_ascii_alphanumeric())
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
            id: String::new(),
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
    // 7TV can carry one broken entry in a set. The id keys the image cache
    // and the name is what chat matches, so an item missing either is dropped
    // here instead of failing the whole set.
    if raw.id.trim().is_empty() || raw.name.trim().is_empty() {
        return None;
    }
    let data = raw.data?;
    let file = pick_file(&data)?;
    // A file entry with no name has no URL to build, so the item is dropped.
    if file.name.trim().is_empty() {
        return None;
    }
    let base = if data.host.url.is_empty() {
        format!("https://cdn.7tv.app/emote/{}", raw.id)
    } else {
        normalize_host(&data.host.url)
    };
    let owner = raw.owner.and_then(owner_name);
    let card_file = pick_card_file(&data);
    let preview_url = card_file.map(|preview| card_file_url(&base, preview, data.animated));
    let mut preview_fallbacks = Vec::new();
    if data.animated && card_file.is_some_and(|preview| preview.format.eq_ignore_ascii_case("GIF"))
    {
        if let Some(preview) = pick_1x_card_file(&data) {
            let url = card_file_url(&base, preview, data.animated);
            if Some(&url) != preview_url.as_ref() {
                preview_fallbacks.push(url);
            }
        }
        if let Some(preview) = pick_static_card_file(&data) {
            let url = card_file_url(&base, preview, data.animated);
            if Some(&url) != preview_url.as_ref() && !preview_fallbacks.contains(&url) {
                preview_fallbacks.push(url);
            }
        }
    }

    Some(Emote {
        id: raw.id,
        name: raw.name,
        url: format!("{}/{}", base.trim_end_matches('/'), file.name),
        preview_url,
        preview_fallbacks,
        zero_width: raw.flags & ZERO_WIDTH_FLAG != 0,
        width: file.width.max(1),
        height: file.height.max(1),
        owner,
        seven_tv: true,
        global,
    })
}

/// Chat needs motion more than resolution, so any animated GIF wins over a
/// larger still WebP. A 26px row takes the 1x GIF when the set has one, which
/// cuts both the download and the frames decoded before the image appears.
fn pick_file(data: &RawData) -> Option<&RawFile> {
    let files = &data.host.files;
    if data.animated {
        files
            .iter()
            .find(|file| file.name.starts_with("1x.") && file.format.eq_ignore_ascii_case("GIF"))
            .or_else(|| {
                files
                    .iter()
                    .find(|file| file.format.eq_ignore_ascii_case("GIF"))
            })
            .or_else(|| {
                files
                    .iter()
                    .find(|file| file.name.starts_with("2x.") && decodable_file(file))
            })
            .or_else(|| files.iter().find(|file| decodable_file(file)))
            .or_else(|| files.first())
    } else {
        files
            .iter()
            .find(|file| file.name.starts_with("2x.") && file.format.eq_ignore_ascii_case("WEBP"))
            .or_else(|| {
                files
                    .iter()
                    .find(|file| file.format.eq_ignore_ascii_case("WEBP"))
            })
            .or_else(|| {
                files
                    .iter()
                    .find(|file| file.name.starts_with("2x.") && decodable_file(file))
            })
            .or_else(|| files.iter().find(|file| decodable_file(file)))
            .or_else(|| files.first())
    }
}

/// The card animates, so it prefers the 2x GIF: large enough for the card and
/// small enough that most of 7TV's frame ceiling fits the decoded-byte cap.
/// A 4x GIF would fill the card but can decode tens of megabytes for one
/// hover; a static 4x WebP is the fallback for stills, sets without a 2x or
/// 1x GIF, and a 2x GIF that exceeds the download or decode cap.
fn pick_card_file(data: &RawData) -> Option<&RawFile> {
    let files = &data.host.files;
    if data.animated
        && let Some(file) = files
            .iter()
            .find(|file| file.name.starts_with("2x.") && file.format.eq_ignore_ascii_case("GIF"))
            .or_else(|| pick_1x_card_file(data))
    {
        return Some(file);
    }

    pick_static_card_file(data)
}

fn pick_1x_card_file(data: &RawData) -> Option<&RawFile> {
    data.host
        .files
        .iter()
        .find(|file| file.name.starts_with("1x.") && file.format.eq_ignore_ascii_case("GIF"))
}

fn pick_static_card_file(data: &RawData) -> Option<&RawFile> {
    let files = &data.host.files;
    files
        .iter()
        .find(|file| file.name.starts_with("4x.") && file.format.eq_ignore_ascii_case("WEBP"))
        .or_else(|| {
            files
                .iter()
                .find(|file| file.name.starts_with("4x.") && decodable_file(file))
        })
        .or_else(|| {
            files
                .iter()
                .find(|file| file.format.eq_ignore_ascii_case("WEBP"))
        })
        .or_else(|| files.iter().find(|file| decodable_file(file)))
        .or_else(|| files.first())
}

fn card_file_url(base: &str, file: &RawFile, animated: bool) -> String {
    // A static_name for an animated GIF points at its still, which is the
    // exact image the card must not use. Animated files therefore keep their
    // normal name; only still fallbacks use the static asset.
    let name = if animated && file.format.eq_ignore_ascii_case("GIF") {
        file.name.as_str()
    } else {
        preview_name(file)
    };
    format!("{}/{name}", base.trim_end_matches('/'))
}

/// The static file is one frame even when the emote animates.
fn preview_name(file: &RawFile) -> &str {
    file.static_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&file.name)
}

/// The app's decoder handles WebP, GIF, PNG and JPEG, but not AVIF.
fn decodable_file(file: &RawFile) -> bool {
    !file.format.eq_ignore_ascii_case("AVIF")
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
    id: String,
    #[serde(default)]
    emotes: Vec<RawEmote>,
}

#[derive(Deserialize)]
struct GlobalResponse {
    #[serde(default)]
    emotes: Vec<RawEmote>,
}

#[derive(Deserialize, Default)]
struct RawEmote {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    flags: i64,
    #[serde(default)]
    owner: Option<RawOwner>,
    #[serde(default)]
    data: Option<RawData>,
}

#[derive(Deserialize)]
struct RawOwner {
    #[serde(default)]
    username: String,
    #[serde(default, rename = "displayName", alias = "display_name")]
    display_name: String,
}

#[derive(Deserialize, Default)]
struct RawData {
    #[serde(default)]
    animated: bool,
    #[serde(default)]
    host: RawHost,
}

#[derive(Deserialize, Default)]
struct RawHost {
    #[serde(default)]
    url: String,
    #[serde(default)]
    files: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    name: String,
    #[serde(default)]
    static_name: Option<String>,
    #[serde(default)]
    format: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::{
        Error, SevenTv, parse_emote_owner, parse_global, parse_set, parse_user_response,
        read_limited, read_text_limited,
    };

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
                            {"name": "2x.gif", "format": "GIF", "width": 64, "height": 64},
                            {"name": "4x.webp", "format": "WEBP", "width": 128, "height": 128},
                            {"name": "4x.gif", "format": "GIF", "width": 128, "height": 128}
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
                            {"name": "2x.webp", "format": "WEBP", "width": 64, "height": 64},
                            {"name": "4x.webp", "format": "WEBP", "width": 128, "height": 128}
                        ]
                    }
                }
            }
        ]
    }"#;

    #[test]
    fn parses_set_and_picks_an_animated_chat_gif() {
        let set = parse_set(SET).unwrap();
        let cat = set.get("catJAM").unwrap();
        assert!(cat.zero_width);
        assert_eq!(cat.url, "https://cdn.7tv.app/emote/01ABC/2x.gif");
        assert_eq!(
            cat.preview_url.as_deref(),
            Some("https://cdn.7tv.app/emote/01ABC/2x.gif")
        );
        assert_eq!(
            cat.preview_fallbacks,
            vec!["https://cdn.7tv.app/emote/01ABC/4x.webp".to_string()]
        );
        assert_eq!((cat.width, cat.height), (64, 64));
        assert!(cat.seven_tv);

        let pepe = set.get("Pepe").unwrap();
        assert!(!pepe.zero_width);
        assert_eq!(pepe.url, "https://cdn.7tv.app/emote/02DEF/2x.webp");
        assert_eq!(
            pepe.preview_url.as_deref(),
            Some("https://cdn.7tv.app/emote/02DEF/4x.webp")
        );
        assert!(pepe.preview_fallbacks.is_empty());
    }

    #[test]
    fn an_animated_chat_prefers_the_smallest_gif() {
        let set = parse_set(r#"{"emotes":[{"id":"06PQR","name":"Moving","flags":0,"data":{"animated":true,"host":{"url":"//cdn.7tv.app/emote/06PQR","files":[{"name":"1x.gif","format":"GIF","width":32,"height":32},{"name":"2x.gif","format":"GIF","width":64,"height":64},{"name":"2x.webp","format":"WEBP","width":64,"height":64},{"name":"4x.webp","format":"WEBP","width":128,"height":128}]}}}]}"#)
            .unwrap();
        let emote = set.get("Moving").unwrap();
        assert_eq!(emote.url, "https://cdn.7tv.app/emote/06PQR/1x.gif");
        assert_eq!(
            emote.preview_url.as_deref(),
            Some("https://cdn.7tv.app/emote/06PQR/2x.gif")
        );
        assert_eq!(
            emote.preview_fallbacks,
            vec![
                "https://cdn.7tv.app/emote/06PQR/1x.gif".to_string(),
                "https://cdn.7tv.app/emote/06PQR/4x.webp".to_string()
            ]
        );
    }

    #[test]
    fn a_card_prefers_an_animated_gif_over_a_static_4x() {
        let set = parse_set(r#"{"emotes":[{"id":"04JKL","name":"Wide","flags":0,"data":{"animated":true,"host":{"url":"//cdn.7tv.app/emote/04JKL","files":[{"name":"1x.gif","format":"GIF","width":32,"height":32},{"name":"4x.webp","format":"WEBP","width":128,"height":128}]}}}]}"#)
            .unwrap();
        let wide = set.get("Wide").unwrap();
        assert_eq!(
            wide.preview_url.as_deref(),
            Some("https://cdn.7tv.app/emote/04JKL/1x.gif")
        );
        assert_eq!(
            wide.preview_fallbacks,
            vec!["https://cdn.7tv.app/emote/04JKL/4x.webp".to_string()]
        );
    }

    #[test]
    fn an_animated_card_does_not_use_the_gif_static_name() {
        let set = parse_set(r#"{"emotes":[{"id":"07STU","name":"MovingCard","flags":0,"data":{"animated":true,"host":{"url":"//cdn.7tv.app/emote/07STU","files":[{"name":"2x.gif","static_name":"2x_static.webp","format":"GIF","width":64,"height":64},{"name":"4x.webp","static_name":"4x_static.webp","format":"WEBP","width":128,"height":128}]}}}]}"#)
            .unwrap();
        let moving = set.get("MovingCard").unwrap();
        assert_eq!(
            moving.preview_url.as_deref(),
            Some("https://cdn.7tv.app/emote/07STU/2x.gif")
        );
        assert_eq!(
            moving.preview_fallbacks,
            vec!["https://cdn.7tv.app/emote/07STU/4x_static.webp".to_string()]
        );
    }

    #[test]
    fn a_card_uses_the_static_preview_when_no_gif_exists() {
        let set = parse_set(r#"{"emotes":[{"id":"08STU","name":"StillCard","flags":0,"data":{"animated":true,"host":{"url":"//cdn.7tv.app/emote/08STU","files":[{"name":"4x.webp","static_name":"4x_static.webp","format":"WEBP","width":128,"height":128}]}}}]}"#)
            .unwrap();
        let still = set.get("StillCard").unwrap();
        assert_eq!(
            still.preview_url.as_deref(),
            Some("https://cdn.7tv.app/emote/08STU/4x_static.webp")
        );
        assert!(still.preview_fallbacks.is_empty());
    }

    #[test]
    fn an_avif_file_is_not_a_fallback_for_a_supported_format() {
        let set = parse_set(r#"{"emotes":[{"id":"05MNO","name":"NoAvif","flags":0,"data":{"animated":false,"host":{"url":"//cdn.7tv.app/emote/05MNO","files":[{"name":"2x.avif","format":"AVIF","width":64,"height":64},{"name":"1x.webp","format":"WEBP","width":32,"height":32}]}}}]}"#)
            .unwrap();
        let emote = set.get("NoAvif").unwrap();
        assert_eq!(emote.url, "https://cdn.7tv.app/emote/05MNO/1x.webp");
        assert_eq!(
            emote.preview_url.as_deref(),
            Some("https://cdn.7tv.app/emote/05MNO/1x.webp")
        );
        assert!(emote.preview_fallbacks.is_empty());
    }

    #[test]
    fn a_missing_4x_card_uses_the_largest_available_format() {
        let set = parse_set(r#"{"emotes":[{"id":"03GHI","name":"Still","flags":0,"data":{"animated":false,"host":{"url":"//cdn.7tv.app/emote/03GHI","files":[{"name":"2x.webp","format":"WEBP","width":64,"height":64}]}}}]}"#)
            .unwrap();
        assert_eq!(
            set.get("Still").unwrap().preview_url.as_deref(),
            Some("https://cdn.7tv.app/emote/03GHI/2x.webp")
        );
    }

    #[test]
    fn a_cancelled_7tv_client_does_not_start_a_download() {
        let client = SevenTv::new().with_cancel(Arc::new(AtomicBool::new(true)));
        let result = client.download_limited("http://127.0.0.1:1/emote", 64);
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn the_download_reader_stops_at_the_limit() {
        let exact = read_limited(Cursor::new(vec![7u8; 16]), 16).unwrap();
        assert_eq!(exact.len(), 16);

        let oversized = read_limited(Cursor::new(vec![7u8; 17]), 16);
        assert!(matches!(oversized, Err(Error::DownloadTooLarge(16))));
    }

    #[test]
    fn a_set_body_is_capped_and_must_be_utf8() {
        assert_eq!(
            read_text_limited(Cursor::new(b"{\"emotes\":[]}".to_vec()), 64).unwrap(),
            "{\"emotes\":[]}"
        );
        assert!(matches!(
            read_text_limited(Cursor::new(vec![7u8; 17]), 16),
            Err(Error::DownloadTooLarge(16))
        ));
        assert!(matches!(
            read_text_limited(Cursor::new(vec![0xff, 0xfe]), 16),
            Err(Error::Http(_))
        ));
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
    fn one_bad_emote_does_not_drop_the_set() {
        let set = parse_set(
            r#"{
                "emotes": [
                    {"id": "01ABC", "name": "catJAM", "flags": 0, "data": {"animated": false, "host": {"url": "//cdn.7tv.app/emote/01ABC", "files": [{"name": "2x.webp", "format": "WEBP", "width": 64, "height": 64}]}}},
                    {"name": "NoId", "flags": 0, "data": {"animated": false, "host": {"url": "//cdn.7tv.app/emote/02DEF", "files": [{"name": "2x.webp", "format": "WEBP", "width": 64, "height": 64}]}}},
                    {"id": "03GHI", "flags": 0, "data": {"animated": false, "host": {"url": "//cdn.7tv.app/emote/03GHI", "files": [{"name": "2x.webp", "format": "WEBP", "width": 64, "height": 64}]}}},
                    {"id": "04JKL", "name": "NoHost", "flags": 0},
                    {"id": "06PQR", "name": "NullData", "flags": 0, "data": null},
                    {"id": "07STU", "name": "NoFileName", "flags": 0, "data": {"animated": false, "host": {"url": "//cdn.7tv.app/emote/07STU", "files": [{}]}}},
                    {"id": "05MNO", "name": "Pepe", "flags": 0, "data": {"animated": false, "host": {"url": "//cdn.7tv.app/emote/05MNO", "files": [{"name": "2x.webp", "format": "WEBP", "width": 64, "height": 64}]}}}
                ]
            }"#,
        )
        .unwrap();

        assert_eq!(set.len(), 2);
        assert!(set.get("catJAM").is_some());
        assert!(set.get("Pepe").is_some());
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
    fn an_inline_set_carries_its_id_for_the_live_watcher() {
        let lookup = parse_user_response(r#"{"emote_set":{"id":"01INLINE","emotes":[]}}"#).unwrap();
        assert!(lookup.set.is_some());
        assert_eq!(lookup.set_id.as_deref(), Some("01INLINE"));
    }

    #[test]
    fn inline_set_is_used_without_a_second_fetch() {
        let text = format!(r#"{{"emote_set":{SET},"emote_set_id":"01SET"}}"#);
        let lookup = parse_user_response(&text).unwrap();
        assert_eq!(lookup.set.unwrap().len(), 2);
    }
}
