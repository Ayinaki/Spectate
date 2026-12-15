//! Identity and followed channels through Twitch's public OAuth and Helix
//! endpoints. The playback path does not depend on any of this.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

use crate::Error;

pub const HELIX_URL: &str = "https://api.twitch.tv/helix";
pub const VALIDATE_URL: &str = "https://id.twitch.tv/oauth2/validate";

/// A user access token from the viewer's own Twitch session. Debug never
/// prints the value, so it cannot reach a log line by accident.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccessToken(String);

impl AccessToken {
    pub fn new(value: impl AsRef<str>) -> Self {
        let value = value.as_ref().trim();
        let value = value.strip_prefix("oauth:").unwrap_or(value);
        Self(value.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken { .. }")
    }
}

#[derive(Clone)]
pub struct Credentials {
    pub token: AccessToken,
    pub client_id: String,
    pub user_id: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("client_id", &self.client_id)
            .field("user_id", &self.user_id)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenValidation {
    pub client_id: String,
    pub login: String,
    pub user_id: String,
    pub scopes: Vec<String>,
    pub expires_in: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub login: String,
    pub display_name: String,
    pub profile_image_url: String,
    pub created_at: String,
    pub broadcaster_type: String,
    pub description: String,
}

impl User {
    pub fn avatar_url(&self) -> &str {
        &self.profile_image_url
    }

    pub fn is_partner(&self) -> bool {
        self.broadcaster_type.eq_ignore_ascii_case("partner")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Followed {
    pub id: String,
    pub login: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStream {
    pub user_id: String,
    pub user_login: String,
    pub title: String,
    pub game: Option<String>,
    pub viewers: u64,
    pub tags: Vec<String>,
    /// Helix preview URL, still carrying its `{width}x{height}` placeholders.
    pub thumbnail_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowedChannel {
    pub id: String,
    pub login: String,
    pub name: String,
    pub avatar_url: String,
    pub live: bool,
    pub title: Option<String>,
    pub game: Option<String>,
    pub viewers: u64,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelProfile {
    pub id: String,
    pub login: String,
    pub display_name: String,
    pub avatar_url: String,
    pub created_at: String,
    pub broadcaster_type: String,
    pub tags: Vec<String>,
}

impl ChannelProfile {
    pub fn is_partner(&self) -> bool {
        self.broadcaster_type.eq_ignore_ascii_case("partner")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileResponse {
    #[serde(default)]
    data: Option<ProfileData>,
}

#[derive(Deserialize)]
struct ProfileData {
    #[serde(default)]
    user: Option<ProfileUser>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileUser {
    #[serde(default)]
    id: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    created_at: String,
    #[serde(default, rename = "profileImageURL")]
    profile_image_url: String,
    #[serde(default)]
    roles: Option<ProfileRoles>,
    #[serde(default)]
    stream: Option<ProfileStream>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProfileRoles {
    #[serde(default)]
    is_partner: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileStream {
    #[serde(default)]
    tags: Vec<ProfileTag>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileTag {
    #[serde(default)]
    localized_name: Option<String>,
}

pub fn profile_request(login: &str) -> Result<String, Error> {
    let body = serde_json::json!({
        "query": "query($login: String!) { user(login: $login) { id displayName createdAt profileImageURL(width: 70) roles { isPartner } stream { tags { localizedName } } } }",
        "variables": { "login": login },
    });

    Ok(body.to_string())
}

pub fn parse_profile(text: &str, login: &str) -> Result<ChannelProfile, Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    if let Some(errors) = value.get("errors").and_then(|errors| errors.as_array()) {
        let message = errors
            .first()
            .and_then(|error| error.get("message"))
            .and_then(|message| message.as_str())
            .unwrap_or("the profile query failed");
        return Err(Error::Twitch(message.to_string()));
    }

    let response: ProfileResponse = serde_json::from_value(value)?;
    let user = response
        .data
        .and_then(|data| data.user)
        .filter(|user| !user.id.is_empty())
        .ok_or_else(|| Error::Twitch("that channel has no Twitch profile".to_string()))?;

    let tags = user
        .stream
        .map(|stream| {
            stream
                .tags
                .into_iter()
                .filter_map(|tag| tag.localized_name)
                .filter(|tag| !tag.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();

    Ok(ChannelProfile {
        id: user.id,
        login: login.to_string(),
        display_name: if user.display_name.is_empty() {
            login.to_string()
        } else {
            user.display_name
        },
        avatar_url: user.profile_image_url,
        created_at: user.created_at,
        broadcaster_type: if user.roles.is_some_and(|roles| roles.is_partner) {
            "partner".to_string()
        } else {
            String::new()
        },
        tags,
    })
}

#[derive(Deserialize)]
struct ValidationResponse {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    expires_in: u64,
}

pub fn parse_validation(text: &str) -> Result<TokenValidation, Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;

    if let Some(message) = value.get("message").and_then(|value| value.as_str()) {
        return Err(Error::Twitch(message.to_string()));
    }

    let response: ValidationResponse = serde_json::from_value(value)?;
    if response.client_id.is_empty() || response.user_id.is_empty() {
        return Err(Error::Twitch(
            "the token response did not include a viewer".to_string(),
        ));
    }

    Ok(TokenValidation {
        client_id: response.client_id,
        login: response.login,
        user_id: response.user_id,
        scopes: response.scopes,
        expires_in: response.expires_in,
    })
}

#[derive(Deserialize)]
struct Data<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
}

#[derive(Deserialize)]
struct Cursor {
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Deserialize)]
struct FollowedResponse {
    #[serde(default, deserialize_with = "null_list")]
    data: Vec<Option<FollowedData>>,
    #[serde(default)]
    pagination: Option<Cursor>,
}

#[derive(Deserialize)]
struct FollowedData {
    #[serde(default)]
    broadcaster_id: Option<String>,
    #[serde(default)]
    broadcaster_login: Option<String>,
    #[serde(default)]
    broadcaster_name: Option<String>,
}

/// Helix sometimes answers with a null list, and sometimes with a null or
/// partly null entry inside it. None of that is a reason to drop the page.
fn null_list<'de, D>(deserializer: D) -> Result<Vec<Option<FollowedData>>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<Vec<Option<FollowedData>>>::deserialize(deserializer)?.unwrap_or_default())
}

/// Returns the page and the cursor for the next page.
pub fn parse_followed(text: &str) -> Result<(Vec<Followed>, Option<String>), Error> {
    let response: FollowedResponse = serde_json::from_str(text)?;
    let cursor = response
        .pagination
        .and_then(|pagination| pagination.cursor)
        .filter(|cursor| !cursor.is_empty());
    let followed = response
        .data
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry.broadcaster_id.unwrap_or_default();
            let login = entry.broadcaster_login.unwrap_or_default();
            if id.is_empty() || login.is_empty() {
                return None;
            }
            Some(Followed {
                id,
                login,
                name: entry.broadcaster_name.unwrap_or_default(),
            })
        })
        .collect();

    Ok((followed, cursor))
}

#[derive(Deserialize)]
struct UserData {
    #[serde(default)]
    id: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    profile_image_url: String,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    broadcaster_type: String,
    #[serde(default)]
    description: String,
}

pub fn parse_users(text: &str) -> Result<Vec<User>, Error> {
    let response: Data<UserData> = serde_json::from_str(text)?;

    Ok(response
        .data
        .into_iter()
        .filter(|user| !user.id.is_empty())
        .map(|user| User {
            id: user.id,
            login: user.login,
            display_name: user.display_name,
            profile_image_url: user.profile_image_url,
            created_at: user.created_at,
            broadcaster_type: user.broadcaster_type,
            description: user.description,
        })
        .collect())
}

#[derive(Deserialize)]
struct StreamData {
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    user_login: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    thumbnail_url: String,
    #[serde(default)]
    game_name: String,
    #[serde(default)]
    viewer_count: u64,
    /// Helix can send null here for a stream without tags.
    #[serde(default)]
    tags: Option<Vec<String>>,
}

pub fn parse_streams(text: &str) -> Result<Vec<LiveStream>, Error> {
    let response: Data<StreamData> = serde_json::from_str(text)?;

    Ok(response
        .data
        .into_iter()
        .filter(|stream| !stream.user_id.is_empty())
        .map(|stream| LiveStream {
            user_id: stream.user_id,
            user_login: stream.user_login,
            title: stream.title,
            thumbnail_url: stream.thumbnail_url,
            game: (!stream.game_name.trim().is_empty()).then_some(stream.game_name),
            viewers: stream.viewer_count,
            tags: stream.tags.unwrap_or_default(),
        })
        .collect())
}

/// Join the followed list with the profile images and live streams fetched in
/// batches. Live channels come first, then by viewers, then by name.
pub fn merge_followed(
    followed: Vec<Followed>,
    users: Vec<User>,
    streams: Vec<LiveStream>,
) -> Vec<FollowedChannel> {
    let users: std::collections::HashMap<String, User> = users
        .into_iter()
        .map(|user| (user.id.clone(), user))
        .collect();
    let streams: std::collections::HashMap<String, LiveStream> = streams
        .into_iter()
        .map(|stream| (stream.user_id.clone(), stream))
        .collect();

    let mut channels: Vec<FollowedChannel> = followed
        .into_iter()
        .map(|entry| {
            let user = users.get(&entry.id);
            let stream = streams.get(&entry.id);
            FollowedChannel {
                avatar_url: user
                    .map(|user| user.profile_image_url.clone())
                    .unwrap_or_default(),
                name: user
                    .map(|user| user.display_name.clone())
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| (!entry.name.trim().is_empty()).then_some(entry.name))
                    .unwrap_or_else(|| entry.login.clone()),
                live: stream.is_some(),
                title: stream
                    .map(|stream| stream.title.clone())
                    .filter(|title| !title.is_empty()),
                game: stream.and_then(|stream| stream.game.clone()),
                thumbnail_url: stream
                    .map(|stream| stream.thumbnail_url.clone())
                    .filter(|url| !url.is_empty()),
                viewers: stream.map(|stream| stream.viewers).unwrap_or(0),
                id: entry.id,
                login: entry.login,
            }
        })
        .collect();

    channels.sort_by(|left, right| {
        right
            .live
            .cmp(&left.live)
            .then_with(|| right.viewers.cmp(&left.viewers))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    channels
}

#[cfg(test)]
mod tests {
    use super::{
        AccessToken, merge_followed, parse_followed, parse_profile, parse_streams, parse_users,
        parse_validation, profile_request,
    };

    #[test]
    fn token_debug_is_redacted() {
        let token = AccessToken::new("oauth:secret-token");
        assert_eq!(token.as_str(), "secret-token");
        assert!(!format!("{token:?}").contains("secret"));
    }

    #[test]
    fn parses_a_validated_token() {
        let text = r#"{
            "client_id": "abc123",
            "login": "someone",
            "scopes": ["user:read:follows", "chat:read"],
            "user_id": "4242",
            "expires_in": 5011271
        }"#;

        let validation = parse_validation(text).unwrap();
        assert_eq!(validation.client_id, "abc123");
        assert_eq!(validation.login, "someone");
        assert_eq!(validation.user_id, "4242");
        assert_eq!(validation.scopes, ["user:read:follows", "chat:read"]);
    }

    #[test]
    fn reports_an_expired_token() {
        let text = r#"{"status":401,"message":"invalid access token"}"#;
        let err = parse_validation(text).unwrap_err();
        assert!(err.to_string().contains("invalid access token"));
    }

    #[test]
    fn parses_followed_channels_and_a_cursor() {
        let text = r#"{
            "total": 2,
            "data": [
                {"broadcaster_id":"1","broadcaster_login":"pge4","broadcaster_name":"pge4","followed_at":"2024-01-01T00:00:00Z"},
                {"broadcaster_id":"2","broadcaster_login":"zackrawrr","broadcaster_name":"ZackRawrr","followed_at":"2023-01-01T00:00:00Z"}
            ],
            "pagination": {"cursor": "next-page"}
        }"#;

        let (followed, cursor) = parse_followed(text).unwrap();
        assert_eq!(followed.len(), 2);
        assert_eq!(followed[0].login, "pge4");
        assert_eq!(followed[1].name, "ZackRawrr");
        assert_eq!(cursor.as_deref(), Some("next-page"));
    }

    #[test]
    fn tolerates_a_null_followed_page() {
        let text = r#"{
            "total": 0,
            "data": null,
            "pagination": {"cursor": "next-page"}
        }"#;

        let (followed, cursor) = parse_followed(text).unwrap();
        assert!(followed.is_empty());
        assert_eq!(cursor.as_deref(), Some("next-page"));

        let text = r#"{
            "total": 3,
            "data": [
                null,
                {"broadcaster_id":"1","broadcaster_login":"pge4","broadcaster_name":"pge4"},
                {"broadcaster_id":"2","broadcaster_login":null,"broadcaster_name":null}
            ],
            "pagination": {}
        }"#;

        let (followed, cursor) = parse_followed(text).unwrap();
        assert_eq!(followed.len(), 1);
        assert_eq!(followed[0].login, "pge4");
        assert_eq!(followed[0].name, "pge4");
        assert_eq!(cursor, None);
    }

    #[test]
    fn parses_users_with_profile_and_partner_state() {
        let text = r#"{"data":[{
            "id":"1",
            "login":"pge4",
            "display_name":"pge4",
            "profile_image_url":"https://static-cdn.jtvnw.net/jtv_user_pictures/abc-profile_image-300x300.png",
            "created_at":"2014-09-12T01:23:45Z",
            "broadcaster_type":"partner",
            "description":"builder"
        }]}"#;

        let users = parse_users(text).unwrap();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].display_name, "pge4");
        assert!(users[0].is_partner());
        assert_eq!(users[0].created_at, "2014-09-12T01:23:45Z");
    }

    #[test]
    fn parses_live_streams_with_tags() {
        let text = r#"{"data":[{
            "id":"9001",
            "user_id":"1",
            "user_login":"pge4",
            "user_name":"pge4",
            "game_name":"Grand Theft Auto V",
            "title":"Building the thing",
            "thumbnail_url":"https://static-cdn.jtvnw.net/previews-ttv/live_user_pge4-{width}x{height}.jpg",
            "viewer_count":31800,
            "tags":["English","Chill"]
        }]}"#;

        let streams = parse_streams(text).unwrap();
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].game.as_deref(), Some("Grand Theft Auto V"));
        assert_eq!(streams[0].viewers, 31_800);
        assert_eq!(streams[0].tags, ["English", "Chill"]);
        assert!(streams[0].thumbnail_url.contains("{width}x{height}"));
    }

    #[test]
    fn null_stream_tags_do_not_drop_the_list() {
        let text = r#"{"data":[{
            "user_id":"1",
            "user_login":"pge4",
            "title":"Building the thing",
            "game_name":"Grand Theft Auto V",
            "viewer_count":31800,
            "tags":null
        }]}"#;

        let streams = parse_streams(text).unwrap();
        assert_eq!(streams.len(), 1);
        assert!(streams[0].tags.is_empty());
    }

    #[test]
    fn parses_a_public_profile_with_partner_and_tags() {
        let text = r#"{"data":{"user":{
            "id":"71092938",
            "displayName":"zackrawrr",
            "createdAt":"2020-07-07T19:40:44.912852Z",
            "profileImageURL":"https://static-cdn.jtvnw.net/jtv_user_pictures/abc-profile_image-70x70.png",
            "roles":{"isPartner":true},
            "stream":{"tags":[{"localizedName":"English"},{"localizedName":""}]}
        }}}"#;

        let profile = parse_profile(text, "zackrawrr").unwrap();
        assert_eq!(profile.display_name, "zackrawrr");
        assert!(profile.is_partner());
        assert!(profile.avatar_url.ends_with("-70x70.png"));
        assert_eq!(profile.tags, ["English"]);
    }

    #[test]
    fn reports_a_missing_profile() {
        let err = parse_profile(r#"{"data":{"user":null}}"#, "nobody").unwrap_err();
        assert!(err.to_string().contains("no Twitch profile"));
    }

    #[test]
    fn the_profile_request_carries_the_login() {
        let body = profile_request("pge4").unwrap();
        assert!(body.contains("\"login\":\"pge4\""));
    }

    #[test]
    fn live_channels_sort_ahead_of_offline_ones() {
        let followed = vec![
            super::Followed {
                id: "1".to_string(),
                login: "offline".to_string(),
                name: "Offline".to_string(),
            },
            super::Followed {
                id: "2".to_string(),
                login: "live".to_string(),
                name: "Live".to_string(),
            },
        ];
        let users = vec![
            super::User {
                id: "1".to_string(),
                login: "offline".to_string(),
                display_name: "Offline".to_string(),
                profile_image_url: String::new(),
                created_at: String::new(),
                broadcaster_type: String::new(),
                description: String::new(),
            },
            super::User {
                id: "2".to_string(),
                login: "live".to_string(),
                display_name: "Live".to_string(),
                profile_image_url: String::new(),
                created_at: String::new(),
                broadcaster_type: String::new(),
                description: String::new(),
            },
        ];
        let streams = vec![super::LiveStream {
            user_id: "2".to_string(),
            user_login: "live".to_string(),
            title: "Now".to_string(),
            game: Some("Game".to_string()),
            viewers: 10,
            tags: vec![],
            thumbnail_url: String::new(),
        }];

        let merged = merge_followed(followed, users, streams);
        assert!(merged[0].live);
        assert_eq!(merged[0].login, "live");
        assert!(!merged[1].live);
    }

    #[test]
    fn merge_followed_falls_back_to_the_login_when_no_display_name_arrives() {
        let followed = vec![super::Followed {
            id: "1".to_string(),
            login: "pge4".to_string(),
            name: String::new(),
        }];
        let merged = merge_followed(followed, Vec::new(), Vec::new());
        assert_eq!(merged[0].name, "pge4");
    }
}
