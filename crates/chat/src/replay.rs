use std::time::Duration;

use serde::Deserialize;

use crate::http;
use crate::{Author, Badge, ChatMessage, Error, NativeEmote, USER_AGENT};

const GQL_URL: &str = "https://gql.twitch.tv/gql";
/// The public client id of Twitch's own web player. Not a secret.
const WEB_CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
/// The persisted comment query the web player's chat replay calls.
const COMMENTS_HASH: &str = "b70a3591ff0f4e0313d126c6a1502d79a1c02baebb288227c582044aa76adf6a";

/// One VOD comment and the playback second it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayMessage {
    pub offset: f64,
    pub message: ChatMessage,
}

/// One page of VOD comments and the channel the VOD belongs to. A page with a
/// video carries `video.creator`, so the replay can start its 7TV sets from the
/// page without waiting for a separate profile request.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayPage {
    /// The VOD channel's numeric Twitch id, when the response carries one.
    pub channel_id: Option<String>,
    pub messages: Vec<ReplayMessage>,
}

/// A page covers a window around its offset and overlaps the previous page. Keep
/// the page's last whole second so the next fetch can include the rest of that
/// second, and only step one second when a page was all overlap or all before
/// the seek point.
pub fn next_page_offset(last_offset: f64, page_last: f64, fresh: usize) -> f64 {
    if page_last > last_offset {
        page_last
    } else if fresh == 0 {
        last_offset + 1.0
    } else {
        last_offset
    }
}

/// A quiet stretch or a VOD whose chat starts late is not the end. Probe a
/// minute ahead, at most to the VOD's length, before giving up.
pub fn probe_page_offset(last_offset: f64, length: f64) -> Option<f64> {
    const PROBE_STEP: f64 = 60.0;
    (length > 0.0 && last_offset + PROBE_STEP < length).then_some(last_offset + PROBE_STEP)
}

/// Reads VOD chat pages by offset. One fetch returns a window of comments
/// around the whole playback second, so callers drop the page overlap.
pub struct ChatReplay {
    agent: ureq::Agent,
}

impl ChatReplay {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .timeout_connect(Some(Duration::from_secs(5)))
            .build();

        Self {
            agent: config.into(),
        }
    }

    /// Fetch one page at a whole playback second. The offset query returns a
    /// window of comments around the offset, so callers advance past the last
    /// comment they kept and drop the overlap by message id.
    pub fn fetch(&self, video_id: &str, offset_seconds: u64) -> Result<ReplayPage, Error> {
        let id = normalize_video_id(video_id)?;
        let body = replay_request(&id, offset_seconds);
        let text = self.post(&body)?;
        parse_page(&text)
    }

    pub(crate) fn post(&self, body: &str) -> Result<String, Error> {
        // A page has no cancel flag of its own; it is dropped with the
        // playback that asked for it.
        http::retry(
            None,
            || {
                self.agent
                    .post(GQL_URL)
                    .header("Client-ID", WEB_CLIENT_ID)
                    .header("Content-Type", "application/json")
                    .header("User-Agent", USER_AGENT)
                    .send(body)
            },
            |response| {
                response
                    .body_mut()
                    .read_to_string()
                    .map_err(|err| Error::Http(err.to_string()))
            },
        )
    }
}

impl Default for ChatReplay {
    fn default() -> Self {
        Self::new()
    }
}

pub fn replay_request(video_id: &str, offset_seconds: u64) -> String {
    serde_json::json!([{
        "operationName": "VideoCommentsByOffsetOrCursor",
        "variables": {
            "videoID": video_id,
            "contentOffsetSeconds": offset_seconds,
        },
        "extensions": {
            "persistedQuery": {
                "version": 1,
                "sha256Hash": COMMENTS_HASH,
            }
        }
    }])
    .to_string()
}

fn normalize_video_id(video_id: &str) -> Result<String, Error> {
    let id = video_id.trim();

    if id.is_empty() || id.len() > 20 || !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::Twitch("invalid video id".to_string()));
    }

    Ok(id.to_string())
}

/// Parse one replay page. `video.creator.id` is the VOD's channel, carried by
/// a page with a video even when the page itself has no comments.
pub fn parse_page(text: &str) -> Result<ReplayPage, Error> {
    let responses: Vec<ReplayResponse> = serde_json::from_str(text)?;
    let Some(response) = responses.into_iter().next() else {
        return Err(Error::Twitch("no chat replay response".to_string()));
    };
    if let Some(errors) = response.errors
        && let Some(error) = errors.into_iter().next()
        && !error.message.is_empty()
    {
        return Err(Error::Twitch(error.message));
    }
    // A VOD can have no chat at all, which the query reports as a null list.
    let Some(video) = response.data.and_then(|data| data.video) else {
        return Ok(ReplayPage {
            channel_id: None,
            messages: Vec::new(),
        });
    };
    let channel_id = video
        .creator
        .map(|creator| creator.id.trim().to_owned())
        .filter(|id| !id.is_empty());
    let Some(comments) = video.comments else {
        return Ok(ReplayPage {
            channel_id,
            messages: Vec::new(),
        });
    };

    Ok(ReplayPage {
        channel_id,
        messages: comments
            .edges
            .into_iter()
            .filter_map(|edge| to_replay(edge.node))
            .collect(),
    })
}

fn to_replay(node: RawComment) -> Option<ReplayMessage> {
    let offset = node.content_offset_seconds;
    if !offset.is_finite() || offset < 0.0 {
        return None;
    }
    let commenter = node.commenter?;
    let message = node.message?;
    if message.fragments.is_empty() {
        return None;
    }

    let mut text = String::new();
    let mut emotes = Vec::new();
    let mut characters = 0usize;
    for fragment in message.fragments {
        let count = fragment.text.chars().count();
        if let Some(emote) = fragment.emote
            && !emote.emote_id.is_empty()
            && count > 0
        {
            emotes.push(NativeEmote {
                id: emote.emote_id,
                name: fragment.text.clone(),
                start: characters,
                end: characters + count - 1,
            });
        }
        text.push_str(&fragment.text);
        characters += count;
    }
    if text.is_empty() {
        return None;
    }

    let display = commenter.display_name.trim();
    let login = commenter.login.trim();
    let name = if !display.is_empty() {
        display.to_string()
    } else if !login.is_empty() {
        login.to_string()
    } else {
        "anonymous".to_string()
    };
    let handle = if login.is_empty() {
        name.clone()
    } else {
        login.to_string()
    };
    let color = message.user_color.filter(|color| !color.trim().is_empty());
    let badges = message
        .user_badges
        .into_iter()
        .filter(|badge| !badge.set_id.is_empty())
        .map(|badge| Badge {
            name: badge.set_id,
            version: badge.version,
        })
        .collect();

    Some(ReplayMessage {
        offset,
        message: ChatMessage {
            id: node.id,
            author: Author {
                name,
                login: handle,
                color,
                badges,
            },
            text,
            emotes,
            sent_at: parse_created_at(node.created_at.trim()),
            reply: None,
        },
    })
}

/// Twitch sends a comment's `createdAt` as `2026-12-03T19:17:38.268Z`. A
/// replay row shows the clock the message was sent at, the same as a live row,
/// so this returns Unix epoch milliseconds and leaves the local offset to the
/// renderer. A missing or malformed value leaves the row without a clock.
pub(crate) fn parse_created_at(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let number = |start: usize, len: usize| text.get(start..start + len)?.parse::<u32>().ok();
    let year = number(0, 4)? as i64;
    let month = number(5, 2)?;
    let day = number(8, 2)?;
    let hour = number(11, 2)?;
    let minute = number(14, 2)?;
    let second = number(17, 2)?;
    if day == 0 || day > days_in_month(year, month) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut millis = 0u64;
    let mut rest = text.get(19..)?;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits: String = fraction.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() || digits.len() > 3 {
            return None;
        }
        millis = digits.parse::<u64>().ok()? * 10u64.pow(3 - digits.len() as u32);
        rest = &fraction[digits.len()..];
    }
    if !matches!(rest, "" | "Z" | "z") {
        return None;
    }

    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour as i64 * 3_600 + minute as i64 * 60 + second as i64;
    Some(seconds.max(0) as u64 * 1_000 + millis)
}

/// The number of days a month has, so a date like February 31 is rejected
/// instead of rolling into the next month.
fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let shifted = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * shifted + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[derive(Deserialize)]
struct ReplayResponse {
    #[serde(default)]
    data: Option<ReplayData>,
    #[serde(default)]
    errors: Option<Vec<GqlError>>,
}

#[derive(Deserialize)]
struct ReplayData {
    #[serde(default)]
    video: Option<ReplayVideo>,
}

#[derive(Deserialize)]
struct ReplayVideo {
    #[serde(default)]
    comments: Option<ReplayComments>,
    #[serde(default)]
    creator: Option<ReplayCreator>,
}

#[derive(Deserialize)]
struct ReplayCreator {
    #[serde(default)]
    id: String,
}

#[derive(Deserialize)]
struct ReplayComments {
    #[serde(default)]
    edges: Vec<ReplayEdge>,
}

#[derive(Deserialize)]
struct ReplayEdge {
    node: RawComment,
}

#[derive(Deserialize)]
struct RawComment {
    #[serde(rename = "contentOffsetSeconds")]
    content_offset_seconds: f64,
    #[serde(default)]
    id: String,
    #[serde(default, rename = "createdAt")]
    created_at: String,
    #[serde(default)]
    commenter: Option<RawCommenter>,
    #[serde(default)]
    message: Option<RawMessage>,
}

#[derive(Deserialize)]
struct RawCommenter {
    #[serde(default, rename = "displayName")]
    display_name: String,
    #[serde(default)]
    login: String,
}

#[derive(Deserialize)]
struct RawMessage {
    #[serde(default)]
    fragments: Vec<RawFragment>,
    #[serde(default, rename = "userColor")]
    user_color: Option<String>,
    #[serde(default, rename = "userBadges")]
    user_badges: Vec<RawBadge>,
}

#[derive(Deserialize)]
struct RawFragment {
    #[serde(default)]
    text: String,
    #[serde(default)]
    emote: Option<RawEmote>,
}

#[derive(Deserialize)]
struct RawEmote {
    #[serde(default, rename = "emoteID")]
    emote_id: String,
}

#[derive(Deserialize)]
struct RawBadge {
    #[serde(default, rename = "setID")]
    set_id: String,
    #[serde(default)]
    version: String,
}

#[derive(Deserialize)]
struct GqlError {
    #[serde(default)]
    message: String,
}

#[cfg(test)]
mod tests {
    use super::{
        ChatReplay, next_page_offset, parse_created_at, parse_page, probe_page_offset,
        replay_request,
    };
    use serde_json::Value;

    /// Recorded from video 2948219250 (shroud) at offset 0 on 2026-12-04.
    /// The second node's fragments were rewritten to carry one 7TV-style emote,
    /// which the live page did not have at its start.
    const PAGE: &str = r##"[{
        "data": {
            "video": {
                "id": "2948219250",
                "creator": {"id": "37402112"},
                "comments": {
                    "edges": [
                        {
                            "cursor": "eyJpZCI6IjZkNTU0YmFjIn0",
                            "node": {
                                "id": "2dc321e8-1892-46ce-b93c-d855c6df8da7",
                                "commenter": {"id": "530691241", "login": "iwrckdgaming", "displayName": "iwrckdgaming"},
                                "contentOffsetSeconds": 20,
                                "createdAt": "2026-12-03T19:17:38.268Z",
                                "message": {
                                    "fragments": [{"emote": null, "text": "1st"}],
                                    "userBadges": [{"id": "Ozs=", "setID": "", "version": ""}, {"id": "cGljaHU7MTs=", "setID": "pichu", "version": "1"}],
                                    "userColor": "#00FF7F"
                                }
                            }
                        },
                        {
                            "cursor": "eyJpZCI6IjZkNTU0YmFjIn0",
                            "node": {
                                "id": "467317d5-f9eb-4b67-8a63-dc9126568812",
                                "commenter": {"id": "19769098", "login": "twistana", "displayName": "Twistana"},
                                "contentOffsetSeconds": 50,
                                "createdAt": "2026-12-03T19:18:08.217Z",
                                "message": {
                                    "fragments": [
                                        {"emote": null, "text": "oooof "},
                                        {"emote": {"emoteID": "emotesv2_abc"}, "text": "catJAM"},
                                        {"emote": null, "text": " ok"}
                                    ],
                                    "userBadges": [{"id": "cHJlbWl1bTsxOw==", "setID": "premium", "version": "1"}],
                                    "userColor": "#9ACD32"
                                }
                            }
                        }
                    ]
                }
            }
        },
        "extensions": {"durationMilliseconds": 28}
    }]"##;

    #[test]
    fn a_page_boundary_keeps_the_last_whole_second() {
        assert_eq!(next_page_offset(25895.0, 25904.0, 10), 25904.0);
        assert_eq!(next_page_offset(0.0, 548.0, 59), 548.0);
    }

    #[test]
    fn an_overlap_page_steps_past_itself() {
        assert_eq!(next_page_offset(25904.0, 25904.0, 0), 25905.0);
        assert_eq!(next_page_offset(5000.0, 4999.0, 0), 5001.0);
        assert_eq!(next_page_offset(5000.0, 5100.0, 3), 5100.0);
    }

    #[test]
    fn a_quiet_page_probes_ahead_but_stops_at_the_end() {
        assert_eq!(probe_page_offset(0.0, 25925.0), Some(60.0));
        assert_eq!(probe_page_offset(25900.0, 25925.0), None);
        assert_eq!(probe_page_offset(0.0, 0.0), None);
    }

    #[test]
    fn parses_a_replay_page_in_playback_order() {
        let messages = parse_page(PAGE).unwrap().messages;
        assert_eq!(messages.len(), 2);

        let first = &messages[0].message;
        assert_eq!(messages[0].offset, 20.0);
        assert_eq!(first.id, "2dc321e8-1892-46ce-b93c-d855c6df8da7");
        assert_eq!(first.author.name, "iwrckdgaming");
        assert_eq!(first.author.color.as_deref(), Some("#00FF7F"));
        assert_eq!(first.author.badges.len(), 1);
        assert_eq!(first.author.badges[0].name, "pichu");
        assert_eq!(first.author.badges[0].version, "1");
        assert_eq!(first.text, "1st");
        assert!(first.emotes.is_empty());

        let second = &messages[1].message;
        assert_eq!(second.author.name, "Twistana");
        assert_eq!(second.text, "oooof catJAM ok");
        assert_eq!(second.emotes.len(), 1);
        assert_eq!(second.emotes[0].id, "emotesv2_abc");
        assert_eq!(second.emotes[0].name, "catJAM");
        assert_eq!(second.emotes[0].start, 6);
        assert_eq!(second.emotes[0].end, 11);
    }

    #[test]
    fn a_page_carries_the_vod_channel() {
        let page = parse_page(PAGE).unwrap();
        assert_eq!(page.channel_id.as_deref(), Some("37402112"));
        assert_eq!(page.messages.len(), 2);

        let text = r#"[{"data":{"video":{"id":"2948219250","creator":{"id":"37402112"},"comments":null}}}]"#;
        let page = parse_page(text).unwrap();
        assert_eq!(page.channel_id.as_deref(), Some("37402112"));
        assert!(page.messages.is_empty());

        let text = r#"[{"data":{"video":{"id":"2948219250","comments":null}}}]"#;
        assert_eq!(parse_page(text).unwrap().channel_id, None);
    }

    #[test]
    fn a_replay_page_carries_the_send_time_of_each_comment() {
        let messages = parse_page(PAGE).unwrap().messages;
        assert_eq!(messages[0].message.sent_at, Some(1_796_325_458_268));
        assert_eq!(messages[1].message.sent_at, Some(1_796_325_488_217));
    }

    #[test]
    fn a_created_at_becomes_unix_milliseconds() {
        assert_eq!(
            parse_created_at("2026-12-03T19:17:38.268Z"),
            Some(1_796_325_458_268)
        );
        assert_eq!(
            parse_created_at("2026-12-03T19:18:08.217Z"),
            Some(1_796_325_488_217)
        );
        assert_eq!(
            parse_created_at("2024-02-29T00:00:00.000Z"),
            Some(1_709_164_800_000)
        );
        assert_eq!(
            parse_created_at("2026-12-03T19:17:38Z"),
            Some(1_796_325_458_000)
        );
        assert_eq!(
            parse_created_at("2026-12-03T19:17:38.2Z"),
            Some(1_796_325_458_200)
        );
    }

    #[test]
    fn a_bad_created_at_leaves_the_comment_without_a_time() {
        assert_eq!(parse_created_at(""), None);
        assert_eq!(parse_created_at("2026-12-03"), None);
        assert_eq!(parse_created_at("2026-13-03T19:17:38.268Z"), None);
        assert_eq!(parse_created_at("2023-02-29T00:00:00.000Z"), None);
        assert_eq!(parse_created_at("2026-12-03T24:17:38.268Z"), None);
        assert_eq!(parse_created_at("2026-12-03T19:17:38.268X"), None);
    }

    #[test]
    fn a_comment_without_a_time_still_parses() {
        let text = r#"[{"data":{"video":{"id":"1","comments":{"edges":[
            {"node":{"id":"a","commenter":{"login":"x","displayName":"X"},"contentOffsetSeconds":5,"message":{"fragments":[{"text":"hi"}],"userBadges":[]}}},
            {"node":{"id":"b","commenter":{"login":"x","displayName":"X"},"contentOffsetSeconds":6,"createdAt":"not a date","message":{"fragments":[{"text":"yo"}],"userBadges":[]}}}
        ]}}}}]"#;

        let messages = parse_page(text).unwrap().messages;
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].message.sent_at, None);
        assert_eq!(messages[1].message.sent_at, None);
    }

    #[test]
    fn a_null_commenter_is_skipped() {
        let text = r#"[{"data":{"video":{"id":"1","comments":{"edges":[
            {"node":{"id":"a","commenter":null,"contentOffsetSeconds":5,"message":{"fragments":[{"text":"hi"}],"userBadges":[]}}},
            {"node":{"id":"b","commenter":{"login":"x","displayName":"X"},"contentOffsetSeconds":6,"message":{"fragments":[{"text":"yo"}],"userBadges":[]}}}
        ]}}}}]"#;

        let messages = parse_page(text).unwrap().messages;
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].message.id, "b");
    }

    #[test]
    fn a_vod_without_comments_is_an_empty_page() {
        let text = r#"[{"data":{"video":{"id":"2948219250","comments":null}}}]"#;
        assert!(parse_page(text).unwrap().messages.is_empty());
        let text = r#"[{"data":{"video":null}}]"#;
        assert!(parse_page(text).unwrap().messages.is_empty());
    }

    #[test]
    fn surfaces_the_gql_error() {
        let err = parse_page(r#"[{"errors":[{"message":"failed integrity check"}]}]"#).unwrap_err();
        assert!(err.to_string().contains("failed integrity check"));
    }

    #[test]
    fn rejects_bad_video_ids_and_offsets() {
        let replay = ChatReplay::new();
        assert!(replay.fetch("", 0).is_err());
        assert!(replay.fetch("12x3", 0).is_err());
        assert!(replay.fetch("-123", 0).is_err());
    }

    #[test]
    fn asks_for_comments_at_an_integer_offset() {
        let body = replay_request("2948219250", 90);
        let value: Value = serde_json::from_str(&body).unwrap();

        assert_eq!(value[0]["operationName"], "VideoCommentsByOffsetOrCursor");
        assert_eq!(value[0]["variables"]["videoID"], "2948219250");
        assert_eq!(
            value[0]["variables"]["contentOffsetSeconds"],
            serde_json::json!(90)
        );
        assert!(value[0]["variables"].get("cursor").is_none());
        assert_eq!(
            value[0]["extensions"]["persistedQuery"]["sha256Hash"],
            "b70a3591ff0f4e0313d126c6a1502d79a1c02baebb288227c582044aa76adf6a"
        );
    }
}
