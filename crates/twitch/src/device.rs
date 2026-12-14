//! Twitch's device code grant, the pairing-code login a desktop app can use
//! without a client secret. The viewer creates one public app, pastes its
//! client id, and approves a short code at `twitch.tv/activate`.

use std::fmt;

use serde::Deserialize;

use crate::{AccessToken, Error};

pub const DEVICE_URL: &str = "https://id.twitch.tv/oauth2/device";
pub const OAUTH_TOKEN_URL: &str = "https://id.twitch.tv/oauth2/token";
pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// The follows endpoint needs `user:read:follows`. Sending and reading chat
/// need the chat scopes. The viewer's emote list, sub emotes included, needs
/// `user:read:emotes`, so pairing asks for all four up front.
pub const LOGIN_SCOPES: &[&str] = &[
    "user:read:follows",
    "user:read:emotes",
    "chat:edit",
    "chat:read",
];

/// Sending needs both chat scopes. A token without them can still read chat
/// anonymously, but the composer must stay disabled.
pub fn has_chat_scope(scopes: &[String]) -> bool {
    ["chat:edit", "chat:read"]
        .iter()
        .all(|required| scopes.iter().any(|scope| scope == required))
}

/// The follows endpoint needs `user:read:follows`. Pairing requests it up
/// front; a pasted session token carries whatever the browser session has, so
/// it often lacks the scope.
pub fn has_follow_scope(scopes: &[String]) -> bool {
    scopes.iter().any(|scope| scope == "user:read:follows")
}

/// The viewer's own emote list needs `user:read:emotes`. A pasted website
/// token usually carries it, and an older pairing token does not, so the
/// picker asks before it sends the request.
pub fn has_emote_scope(scopes: &[String]) -> bool {
    scopes.iter().any(|scope| scope == "user:read:emotes")
}

pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

impl fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCode")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct DeviceToken {
    pub access_token: AccessToken,
    pub refresh_token: Option<AccessToken>,
    pub scopes: Vec<String>,
}

impl fmt::Debug for DeviceToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceToken { .. }")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePoll {
    Pending,
    SlowDown,
    Expired,
    Denied,
    Approved(DeviceToken),
}

fn form(pairs: &[(&str, &str)]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in pairs {
        serializer.append_pair(key, value);
    }
    serializer.finish()
}

pub fn device_request(client_id: &str) -> String {
    let scopes = LOGIN_SCOPES.join(" ");
    form(&[("client_id", client_id), ("scopes", &scopes)])
}

pub fn device_token_request(client_id: &str, device_code: &str) -> String {
    let scopes = LOGIN_SCOPES.join(" ");
    form(&[
        ("client_id", client_id),
        ("scopes", &scopes),
        ("device_code", device_code),
        ("grant_type", DEVICE_GRANT),
    ])
}

/// Public clients refresh without a secret. Twitch rotates the refresh token,
/// so the caller must save the returned one.
pub fn refresh_request(client_id: &str, refresh_token: &str) -> String {
    form(&[
        ("client_id", client_id),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ])
}

#[derive(Deserialize)]
struct RawDeviceCode {
    #[serde(default)]
    device_code: String,
    #[serde(default)]
    user_code: String,
    #[serde(default)]
    verification_uri: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    interval: u64,
}

pub fn parse_device_code(text: &str) -> Result<DeviceCode, Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;

    if let Some(message) = value.get("message").and_then(|value| value.as_str()) {
        return Err(Error::Twitch(message.to_string()));
    }

    let raw: RawDeviceCode = serde_json::from_value(value)?;
    if raw.device_code.is_empty() || raw.user_code.is_empty() {
        return Err(Error::Twitch(
            "Twitch did not return a pairing code".to_string(),
        ));
    }

    Ok(DeviceCode {
        device_code: raw.device_code,
        user_code: raw.user_code,
        verification_uri: if raw.verification_uri.is_empty() {
            "https://www.twitch.tv/activate".to_string()
        } else {
            raw.verification_uri
        },
        expires_in: if raw.expires_in == 0 {
            900
        } else {
            raw.expires_in
        },
        interval: raw.interval.max(5),
    })
}

#[derive(Deserialize)]
struct RawToken {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    scope: Vec<String>,
}

pub fn parse_device_token(text: &str) -> Result<DeviceToken, Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;

    if let Some(message) = value.get("message").and_then(|value| value.as_str()) {
        return Err(Error::Twitch(message.to_string()));
    }

    let raw: RawToken = serde_json::from_value(value)?;
    if raw.access_token.is_empty() {
        return Err(Error::Twitch(
            "Twitch did not return an access token".to_string(),
        ));
    }

    Ok(DeviceToken {
        access_token: AccessToken::new(raw.access_token),
        refresh_token: (!raw.refresh_token.is_empty()).then(|| AccessToken::new(raw.refresh_token)),
        scopes: raw.scope,
    })
}

/// Twitch answers the poll with 400 until the viewer approves. The message
/// string, not the status, tells the pending cases apart.
pub fn parse_device_poll(text: &str) -> Result<DevicePoll, Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;

    if value
        .get("access_token")
        .and_then(|value| value.as_str())
        .is_some_and(|token| !token.is_empty())
    {
        return parse_device_token(text).map(DevicePoll::Approved);
    }

    let message = value
        .get("message")
        .and_then(|value| value.as_str())
        .unwrap_or("the device login failed");

    match message {
        "authorization_pending" => Ok(DevicePoll::Pending),
        "slow_down" => Ok(DevicePoll::SlowDown),
        "expired_token" => Ok(DevicePoll::Expired),
        "access_denied" => Ok(DevicePoll::Denied),
        other => Err(Error::Twitch(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEVICE_GRANT, DevicePoll, LOGIN_SCOPES, device_request, device_token_request,
        has_chat_scope, has_emote_scope, has_follow_scope, parse_device_code, parse_device_poll,
        parse_device_token, refresh_request,
    };
    use crate::AccessToken;

    #[test]
    fn the_device_request_asks_for_follows_and_chat() {
        let body = device_request("abc123");
        assert!(body.contains("client_id=abc123"));
        assert!(body.contains("user%3Aread%3Afollows"));
        assert!(body.contains("chat%3Aedit"));
        assert!(body.contains("chat%3Aread"));
    }

    #[test]
    fn chat_scopes_require_both_grants() {
        let both = ["chat:edit".to_string(), "chat:read".to_string()];
        assert!(has_chat_scope(&both));
        assert!(!has_chat_scope(&["chat:edit".to_string()]));
        assert!(!has_chat_scope(&["chat:read".to_string()]));
        assert!(!has_chat_scope(&["user:read:follows".to_string()]));
    }

    /// Pairing asks for the follow scope, so its logins can load followed
    /// channels. A pasted session token only gets whatever the browser session
    /// carries, which is usually nothing.
    #[test]
    fn followed_channels_need_the_follow_scope() {
        let pairing: Vec<String> = LOGIN_SCOPES.iter().map(|scope| scope.to_string()).collect();
        assert!(has_follow_scope(&pairing));
        assert!(!has_follow_scope(&["chat:read".to_string()]));
        assert!(!has_follow_scope(&[]));
    }

    #[test]
    fn the_viewer_emote_list_needs_the_emote_scope() {
        let pairing: Vec<String> = LOGIN_SCOPES.iter().map(|scope| scope.to_string()).collect();
        assert!(has_emote_scope(&pairing));
        assert!(!has_emote_scope(&["user:read:follows".to_string()]));
        assert!(!has_emote_scope(&[]));
    }

    #[test]
    fn the_token_request_carries_the_device_grant_and_chat_scopes() {
        let body = device_token_request("abc123", "device-secret");
        assert!(body.contains("device_code=device-secret"));
        assert!(body.contains("chat%3Aedit"));
        assert!(body.contains("chat%3Aread"));
        assert!(body.contains(&format!(
            "grant_type={}",
            url::form_urlencoded::byte_serialize(DEVICE_GRANT.as_bytes()).collect::<String>()
        )));
    }

    #[test]
    fn parses_a_pairing_code() {
        let text = r#"{
            "device_code":"device-secret",
            "user_code":"ABCD1234",
            "verification_uri":"https://www.twitch.tv/activate",
            "expires_in":1800,
            "interval":5
        }"#;

        let code = parse_device_code(text).unwrap();
        assert_eq!(code.user_code, "ABCD1234");
        assert_eq!(code.verification_uri, "https://www.twitch.tv/activate");
        assert_eq!(code.expires_in, 1800);
        assert_eq!(code.interval, 5);
        assert!(!format!("{code:?}").contains("device-secret"));
    }

    #[test]
    fn reports_a_rejected_client() {
        let text = r#"{"status":400,"message":"invalid client"}"#;
        let err = parse_device_code(text).unwrap_err();
        assert!(err.to_string().contains("invalid client"));
    }

    #[test]
    fn pending_and_denied_are_not_tokens() {
        let pending =
            parse_device_poll(r#"{"status":400,"message":"authorization_pending"}"#).unwrap();
        assert_eq!(pending, DevicePoll::Pending);

        let slow = parse_device_poll(r#"{"status":400,"message":"slow_down"}"#).unwrap();
        assert_eq!(slow, DevicePoll::SlowDown);

        let expired = parse_device_poll(r#"{"status":400,"message":"expired_token"}"#).unwrap();
        assert_eq!(expired, DevicePoll::Expired);

        let denied = parse_device_poll(r#"{"status":400,"message":"access_denied"}"#).unwrap();
        assert_eq!(denied, DevicePoll::Denied);
    }

    #[test]
    fn an_approved_poll_returns_the_tokens() {
        let text = r#"{
            "access_token":"access-secret",
            "refresh_token":"refresh-secret",
            "expires_in":14399,
            "scope":["user:read:follows"],
            "token_type":"bearer"
        }"#;

        let poll = parse_device_poll(text).unwrap();
        let DevicePoll::Approved(token) = poll else {
            panic!("expected tokens");
        };
        assert_eq!(token.access_token.as_str(), "access-secret");
        assert_eq!(
            token.refresh_token.as_ref().map(AccessToken::as_str),
            Some("refresh-secret")
        );
        assert_eq!(token.scopes, ["user:read:follows"]);
        assert!(!has_chat_scope(&token.scopes));
        assert!(!format!("{token:?}").contains("secret"));
    }

    #[test]
    fn a_refresh_request_has_no_secret() {
        let body = refresh_request("abc123", "refresh-secret");
        assert!(body.contains("grant_type=refresh_token"));
        assert!(body.contains("refresh_token=refresh-secret"));
        assert!(!body.contains("client_secret"));
    }

    #[test]
    fn tokens_without_an_access_token_are_rejected() {
        let err = parse_device_token(r#"{"refresh_token":"only","scope":[]}"#).unwrap_err();
        assert!(err.to_string().contains("access token"));
    }
}
