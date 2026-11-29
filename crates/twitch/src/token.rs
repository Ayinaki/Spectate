use std::fmt;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Error, normalize_channel};

pub const GQL_URL: &str = "https://gql.twitch.tv/gql";
pub const CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
pub const USER_AGENT: &str = concat!("Spectate/", env!("CARGO_PKG_VERSION"));

const PLAYBACK_TOKEN_QUERY: &str = r#"
query($login: String!, $playerType: String!, $disableHTTPS: Boolean!) {
  streamPlaybackAccessToken(
    channelName: $login
    params: {
      disableHTTPS: $disableHTTPS
      playerType: $playerType
      platform: "web"
      playerBackend: "mediaplayer"
    }
  ) {
    value
    signature
  }
}
"#;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlayerType {
    #[default]
    Site,
    PictureInPicture,
}

impl PlayerType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Site => "site",
            Self::PictureInPicture => "picture-by-picture",
        }
    }
}

/// The token and signature from GQL. Never derive `Debug` on the raw fields.
#[derive(Clone, PartialEq, Eq)]
pub struct PlaybackToken {
    pub value: String,
    pub signature: String,
}

impl fmt::Debug for PlaybackToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PlaybackToken { .. }")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenInfo {
    pub channel: String,
    pub channel_id: Option<String>,
}

/// Build the JSON body for the playback access token query.
pub fn token_request(channel: &str, player_type: PlayerType) -> Result<String, Error> {
    let login = normalize_channel(channel)?;

    Ok(json!({
        "query": PLAYBACK_TOKEN_QUERY,
        "variables": {
            "login": login,
            "playerType": player_type.as_str(),
            "disableHTTPS": false,
        }
    })
    .to_string())
}

#[derive(Deserialize)]
struct GqlResponse {
    #[serde(default)]
    data: Option<GqlData>,
    #[serde(default)]
    errors: Option<Vec<GqlError>>,
}

#[derive(Deserialize)]
struct GqlData {
    #[serde(default, rename = "streamPlaybackAccessToken")]
    token: Option<RawToken>,
}

#[derive(Deserialize)]
struct RawToken {
    value: String,
    signature: String,
}

#[derive(Deserialize)]
struct GqlError {
    #[serde(default)]
    message: String,
}

pub fn parse_token_response(text: &str) -> Result<PlaybackToken, Error> {
    let response: GqlResponse = serde_json::from_str(text)?;

    if let Some(token) = response.data.and_then(|data| data.token) {
        return Ok(PlaybackToken {
            value: token.value,
            signature: token.signature,
        });
    }

    let message = response
        .errors
        .and_then(|errors| errors.into_iter().next())
        .map(|error| error.message)
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| "no playback token in the response".to_string());

    Err(Error::Twitch(message))
}

#[derive(Deserialize)]
struct TokenValue {
    channel: String,
    #[serde(default)]
    channel_id: Value,
}

/// `value` is a JSON string, not an object.
pub fn parse_token_value(raw: &str) -> Result<TokenInfo, Error> {
    let value: TokenValue = serde_json::from_str(raw)?;

    Ok(TokenInfo {
        channel: value.channel,
        channel_id: value.channel_id.as_str().map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{PlayerType, parse_token_response, parse_token_value, token_request};

    #[test]
    fn request_carries_channel_and_player_type() {
        let body = token_request("  #TwitchPresents ", PlayerType::Site).unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();

        assert_eq!(value["variables"]["login"], "twitchpresents");
        assert_eq!(value["variables"]["playerType"], "site");
        assert_eq!(value["variables"]["disableHTTPS"], false);
        assert!(
            value["query"]
                .as_str()
                .unwrap()
                .contains("streamPlaybackAccessToken")
        );
    }

    #[test]
    fn request_asks_for_the_clean_list() {
        let body = token_request("monstercat", PlayerType::PictureInPicture).unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();

        assert_eq!(value["variables"]["playerType"], "picture-by-picture");
    }

    #[test]
    fn parses_a_token_response() {
        let value = json!({
            "channel": "monstercat",
            "channel_id": "12345",
            "expires": 1760000000,
        })
        .to_string();

        let text = json!({
            "data": {
                "streamPlaybackAccessToken": {
                    "value": value.clone(),
                    "signature": "abc123",
                }
            }
        })
        .to_string();

        let token = parse_token_response(&text).unwrap();
        assert_eq!(token.value, value);
        assert_eq!(token.signature, "abc123");
    }

    #[test]
    fn reports_an_offline_channel() {
        let text = r#"{"data":{"streamPlaybackAccessToken":null},"errors":[{"message":"channel is offline"}]}"#;
        let err = parse_token_response(text).unwrap_err();

        assert!(err.to_string().contains("channel is offline"));
    }

    #[test]
    fn parses_token_value() {
        let info = parse_token_value(
            r#"{"channel":"monstercat","channel_id":"12345","expires":1760000000}"#,
        )
        .unwrap();

        assert_eq!(info.channel, "monstercat");
        assert_eq!(info.channel_id.as_deref(), Some("12345"));
    }

    #[test]
    fn rejects_bad_channel_names() {
        assert!(token_request("bad name", PlayerType::Site).is_err());
        assert!(token_request("", PlayerType::Site).is_err());
    }
}
