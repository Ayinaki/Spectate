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
            });
        };

        let stream = user.stream;
        return Ok(StreamMetadata {
            channel: channel.to_string(),
            display_name: non_empty(user.display_name),
            exists: true,
            live: stream.is_some(),
            title: stream
                .as_ref()
                .and_then(|stream| non_empty(stream.title.clone())),
            game: stream.as_ref().and_then(|stream| {
                stream.game.as_ref().and_then(|game| {
                    non_empty(game.display_name.clone()).or_else(|| non_empty(game.name.clone()))
                })
            }),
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

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{metadata_request, parse_metadata};

    #[test]
    fn request_normalizes_the_channel() {
        let body = metadata_request("  #TwitchPresents ").unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();

        assert_eq!(value["variables"]["login"], "twitchpresents");
        assert!(value["query"].as_str().unwrap().contains("viewersCount"));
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
    }

    #[test]
    fn parses_an_offline_channel() {
        let text = r#"{"data":{"user":{"displayName":"pge4","stream":null}}}"#;
        let info = parse_metadata(text, "pge4").unwrap();

        assert!(info.exists);
        assert!(!info.live);
        assert_eq!(info.display_name.as_deref(), Some("pge4"));
        assert_eq!(info.title, None);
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
