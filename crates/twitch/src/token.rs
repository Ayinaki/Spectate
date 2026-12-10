use std::fmt;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Error, normalize_channel, vod::normalize_video_id};

pub const GQL_URL: &str = "https://gql.twitch.tv/gql";
pub const CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
pub const USER_AGENT: &str = concat!("Spectate/", env!("CARGO_PKG_VERSION"));

const VOD_TOKEN_QUERY: &str = r#"
query($id: ID!, $playerType: String!) {
  videoPlaybackAccessToken(
    id: $id
    params: {
      platform: "web"
      playerBackend: "mediaplayer"
      playerType: $playerType
    }
  ) {
    value
    signature
  }
}
"#;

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
    Popout,
    MobileWeb,
    Embed,
    PictureInPicture,
}

impl PlayerType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Site => "site",
            Self::Popout => "popout",
            Self::MobileWeb => "mobile_web",
            Self::Embed => "embed",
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

/// Build the JSON body for a VOD playback access token.
pub fn vod_token_request(video_id: &str, player_type: PlayerType) -> Result<String, Error> {
    let id = normalize_video_id(video_id)?;

    Ok(json!({
        "query": VOD_TOKEN_QUERY,
        "variables": {
            "id": id,
            "playerType": player_type.as_str(),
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
    #[serde(default, rename = "videoPlaybackAccessToken")]
    vod_token: Option<RawToken>,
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
    parse_token_response_for(text, false)
}

pub fn parse_vod_token_response(text: &str) -> Result<PlaybackToken, Error> {
    parse_token_response_for(text, true)
}

fn parse_token_response_for(text: &str, vod: bool) -> Result<PlaybackToken, Error> {
    let response: GqlResponse = serde_json::from_str(text)?;
    let GqlResponse { data, errors } = response;

    let token = data.and_then(|data| if vod { data.vod_token } else { data.token });
    if let Some(token) = token {
        return Ok(PlaybackToken {
            value: token.value,
            signature: token.signature,
        });
    }

    let message = errors
        .and_then(|errors| errors.into_iter().next())
        .map(|error| error.message)
        .filter(|message| !message.is_empty());

    match (vod, message) {
        // Twitch answers a live token request for an offline channel with a
        // token, so a null token and no error means the login is not an
        // account. An offline channel therefore never reaches this arm.
        (false, None) => Err(Error::NotFound),
        (true, None) => Err(Error::Twitch(
            "no VOD playback token in the response".to_string(),
        )),
        (_, Some(message)) => Err(Error::Twitch(message)),
    }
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

    use super::{
        Error, PlayerType, parse_token_response, parse_token_value, parse_vod_token_response,
        token_request, vod_token_request,
    };

    #[test]
    fn a_null_live_token_means_no_such_channel() {
        let err =
            parse_token_response(r#"{"data":{"streamPlaybackAccessToken":null}}"#).unwrap_err();

        assert!(matches!(err, Error::NotFound));
    }

    #[test]
    fn a_null_vod_token_keeps_its_own_message() {
        let err =
            parse_vod_token_response(r#"{"data":{"videoPlaybackAccessToken":null}}"#).unwrap_err();

        assert!(err.to_string().contains("no VOD playback token"));
    }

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
    fn request_can_open_full_quality_backup_sessions() {
        for (player_type, name) in [
            (PlayerType::Popout, "popout"),
            (PlayerType::MobileWeb, "mobile_web"),
            (PlayerType::Embed, "embed"),
        ] {
            let body = token_request("monstercat", player_type).unwrap();
            let value: Value = serde_json::from_str(&body).unwrap();

            assert_eq!(value["variables"]["playerType"], name);
        }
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
    fn vod_request_carries_the_video_and_player_type() {
        let body = vod_token_request(" 2943617316 ", PlayerType::Site).unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();

        assert_eq!(value["variables"]["id"], "2943617316");
        assert_eq!(value["variables"]["playerType"], "site");
        assert!(
            value["query"]
                .as_str()
                .unwrap()
                .contains("videoPlaybackAccessToken")
        );
    }

    #[test]
    fn parses_a_vod_token_response() {
        let text = json!({
            "data": {
                "videoPlaybackAccessToken": {
                    "value": "{\"vod_id\":2943617316}",
                    "signature": "vod-sig",
                }
            }
        })
        .to_string();

        let token = parse_vod_token_response(&text).unwrap();
        assert_eq!(token.signature, "vod-sig");
        assert!(token.value.contains("vod_id"));
    }

    #[test]
    fn vod_request_rejects_a_non_numeric_id() {
        assert!(vod_token_request("abc", PlayerType::Site).is_err());
        assert!(vod_token_request("", PlayerType::Site).is_err());
    }

    #[test]
    fn rejects_bad_channel_names() {
        assert!(token_request("bad name", PlayerType::Site).is_err());
        assert!(token_request("", PlayerType::Site).is_err());
    }
}
