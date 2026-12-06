use serde::Deserialize;
use serde_json::json;

use crate::{Error, normalize_channel};

const METADATA_QUERY: &str = r#"
query($login: String!) {
  user(login: $login) {
    displayName
    stream {
      title
      viewersCount
      createdAt
      game {
        displayName
        name
      }
    }
  }
}
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamMetadata {
    pub channel: String,
    pub display_name: Option<String>,
    pub exists: bool,
    pub live: bool,
    pub title: Option<String>,
    pub game: Option<String>,
    pub viewers: Option<u64>,
    /// When the live stream started, in seconds since the Unix epoch.
    pub started_at: Option<u64>,
}

pub fn metadata_request(channel: &str) -> Result<String, Error> {
    let login = normalize_channel(channel)?;

    Ok(json!({
        "query": METADATA_QUERY,
        "variables": {
            "login": login,
        }
    })
    .to_string())
}

#[derive(Deserialize)]
struct MetadataResponse {
    #[serde(default)]
    data: Option<MetadataData>,
    #[serde(default)]
    errors: Option<Vec<GqlError>>,
}

#[derive(Deserialize)]
struct MetadataData {
    #[serde(default)]
    user: Option<MetadataUser>,
}

#[derive(Deserialize)]
struct MetadataUser {
    #[serde(default, rename = "displayName")]
    display_name: Option<String>,
    #[serde(default)]
    stream: Option<MetadataStream>,
}

#[derive(Deserialize)]
struct MetadataStream {
    #[serde(default)]
    title: Option<String>,
    #[serde(default, rename = "viewersCount")]
    viewers_count: Option<u64>,
    #[serde(default, rename = "createdAt")]
    started_at: Option<String>,
    #[serde(default)]
    game: Option<MetadataGame>,
}

#[derive(Deserialize)]
struct MetadataGame {
    #[serde(default, rename = "displayName")]
    display_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct GqlError {
    #[serde(default)]
    message: String,
}

pub fn parse_metadata(text: &str, channel: &str) -> Result<StreamMetadata, Error> {
    let response: MetadataResponse = serde_json::from_str(text)?;

    if let Some(data) = response.data {
        let Some(user) = data.user else {
            return Ok(StreamMetadata {
                channel: channel.to_string(),
                display_name: None,
                exists: false,
                live: false,
                title: None,
                game: None,
                viewers: None,
                started_at: None,
            });
        };

        let stream = user.stream;
        return Ok(StreamMetadata {
            channel: channel.to_string(),
            display_name: non_empty(user.display_name),
            exists: true,
            live: stream_is_live(stream.as_ref()),
            title: stream
                .as_ref()
                .and_then(|stream| non_empty(stream.title.clone())),
            game: stream.as_ref().and_then(|stream| {
                stream.game.as_ref().and_then(|game| {
                    non_empty(game.display_name.clone()).or_else(|| non_empty(game.name.clone()))
                })
            }),
            started_at: stream
                .as_ref()
                .and_then(|stream| stream.started_at.as_deref())
                .and_then(parse_iso_seconds),
            viewers: stream.and_then(|stream| stream.viewers_count),
        });
    }

    let message = response
        .errors
        .and_then(|errors| errors.into_iter().next())
        .map(|error| error.message)
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| "no channel metadata in the response".to_string());

    Err(Error::Twitch(message))
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

/// Twitch returns the `stream` object only while the channel is live, so a
/// null stream is the offline decision. One predicate keeps the parser and the
/// recorded-response tests on the same rule.
fn stream_is_live(stream: Option<&MetadataStream>) -> bool {
    stream.is_some()
}

/// A Twitch start time, `YYYY-MM-DDTHH:MM:SSZ`, as seconds since the Unix
/// epoch. The stream object carries no other date shape, and a malformed value
/// is dropped rather than guessed.
fn parse_iso_seconds(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }

    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: u32 = text.get(5..7)?.parse().ok()?;
    let day: u32 = text.get(8..10)?.parse().ok()?;
    let hour: u64 = text.get(11..13)?.parse().ok()?;
    let minute: u64 = text.get(14..16)?.parse().ok()?;
    let second: u64 = text.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }

    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Days since 1970-01-01 for a civil date, counting leap years in the
/// Gregorian calendar. This is the usual days-from-civil arithmetic, with
/// the 719468 days from 0000-03-01 to the Unix epoch taken off, so a leap
/// day needs no table.
fn days_from_civil(year: i64, month: u32, day: u32) -> u64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = if month > 2 {
        i64::from(month) - 3
    } else {
        i64::from(month) + 9
    };
    let day_of_year = (153 * month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    days.max(0) as u64
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{metadata_request, parse_metadata};

    /// The live response recorded from `gql.twitch.tv` for xqc on 2026-12-05.
    /// `Stream` has no `startedAt` field; asking for one makes Twitch reject
    /// the whole query, which showed every live channel as offline.
    const LIVE_PAGE: &str = include_str!("../tests/fixtures/metadata_live_xqc.json");
    /// The real offline response for pge4, recorded the same day.
    const OFFLINE_PAGE: &str = include_str!("../tests/fixtures/metadata_offline_pge4.json");

    #[test]
    fn request_normalizes_the_channel() {
        let body = metadata_request("  #TwitchPresents ").unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        let query = value["query"].as_str().unwrap();

        assert_eq!(value["variables"]["login"], "twitchpresents");
        assert!(query.contains("viewersCount"));
        assert!(
            query.contains("createdAt"),
            "the stream start time is Stream.createdAt"
        );
        assert!(
            !query.contains("startedAt"),
            "Twitch rejects the whole query for an unknown stream field"
        );
    }

    #[test]
    fn a_recorded_live_response_is_live_with_its_start_time() {
        let info = parse_metadata(LIVE_PAGE, "xqc").unwrap();

        assert!(info.live);
        assert_eq!(info.display_name.as_deref(), Some("xQc"));
        assert_eq!(info.game.as_deref(), Some("Just Chatting"));
        assert_eq!(info.viewers, Some(8_600));
        assert_eq!(info.started_at, Some(1_796_500_347));
    }

    #[test]
    fn a_recorded_offline_response_is_not_live() {
        let info = parse_metadata(OFFLINE_PAGE, "pge4").unwrap();

        assert!(info.exists);
        assert!(!info.live);
        assert_eq!(info.started_at, None);
    }

    #[test]
    fn parses_a_live_stream() {
        let text = r#"{
            "data": {
                "user": {
                    "displayName": "pge4",
                    "stream": {
                        "title": "Building the thing",
                        "viewersCount": 12345,
                        "createdAt": "2024-03-04T19:20:30Z",
                        "game": {"displayName": "Software and Game Development", "name": "Software"}
                    }
                }
            }
        }"#;

        let info = parse_metadata(text, "pge4").unwrap();
        assert!(info.exists);
        assert!(info.live);
        assert_eq!(info.channel, "pge4");
        assert_eq!(info.display_name.as_deref(), Some("pge4"));
        assert_eq!(info.title.as_deref(), Some("Building the thing"));
        assert_eq!(info.game.as_deref(), Some("Software and Game Development"));
        assert_eq!(info.viewers, Some(12_345));
        assert_eq!(info.started_at, Some(1_709_580_030));
    }

    #[test]
    fn parses_an_offline_channel() {
        let text = r#"{"data":{"user":{"displayName":"pge4","stream":null}}}"#;
        let info = parse_metadata(text, "pge4").unwrap();

        assert!(info.exists);
        assert!(!info.live);
        assert_eq!(info.display_name.as_deref(), Some("pge4"));
        assert_eq!(info.title, None);
        assert_eq!(info.started_at, None);
    }

    #[test]
    fn a_malformed_start_time_is_dropped() {
        let text = r#"{
            "data": {
                "user": {
                    "displayName": "pge4",
                    "stream": {"title": "Live", "viewersCount": 2, "createdAt": "yesterday"}
                }
            }
        }"#;
        let info = parse_metadata(text, "pge4").unwrap();

        assert!(info.live);
        assert_eq!(info.started_at, None);
    }

    #[test]
    fn missing_user_is_not_found() {
        let text = r#"{"data":{"user":null}}"#;
        let info = parse_metadata(text, "nobodyhere").unwrap();

        assert!(!info.exists);
        assert!(!info.live);
        assert_eq!(info.channel, "nobodyhere");
    }

    #[test]
    fn reports_a_graphql_error() {
        let text = r#"{"data":null,"errors":[{"message":"service unavailable"}]}"#;
        let err = parse_metadata(text, "pge4").unwrap_err();

        assert!(err.to_string().contains("service unavailable"));
    }
}
