use serde_json::{Value, json};

use crate::replay::parse_created_at;
use crate::{Author, ChatMessage, ChatReplay, Error};

const QUERY: &str = r#"query Pins($login: String!) {
    user(login: $login) {
        channel {
            pinnedChatMessages {
                edges { node { type endsAt pinnedMessage { id sender { login displayName } content { text } } } }
            }
        }
    }
}"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedMessage {
    pub message: ChatMessage,
    /// Unix milliseconds. A moderator can leave a message pinned indefinitely.
    pub ends_at: Option<u64>,
}

impl PinnedMessage {
    pub fn is_expired(&self, now_ms: u64) -> bool {
        self.ends_at.is_some_and(|end| end <= now_ms)
    }
}

impl ChatReplay {
    pub fn pinned_message(&self, login: &str) -> Result<Option<PinnedMessage>, Error> {
        if login.is_empty()
            || login.len() > 25
            || !login
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(Error::InvalidChannel);
        }
        let body = json!({"query": QUERY, "variables": {"login": login}});
        parse_pin(&self.post(&body.to_string())?)
    }
}

fn parse_pin(text: &str) -> Result<Option<PinnedMessage>, Error> {
    let response: Value = serde_json::from_str(text)?;
    let invalid = || Error::Twitch("Invalid pinned message response".into());
    if response["errors"].as_array().is_some_and(|e| !e.is_empty()) {
        return Err(invalid());
    }
    let edges = response
        .pointer("/data/user/channel/pinnedChatMessages/edges")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    let Some(pin) = edges
        .iter()
        .map(|e| &e["node"])
        .find(|p| p["type"] == "MOD")
    else {
        return Ok(None);
    };
    let ends_at = match &pin["endsAt"] {
        Value::Null => None,
        end => Some(
            end.as_str()
                .and_then(parse_created_at)
                .ok_or_else(invalid)?,
        ),
    };
    let message = &pin["pinnedMessage"];
    let field = |path| {
        message
            .pointer(path)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(invalid)
    };
    let login = field("/sender/login")?;
    Ok(Some(PinnedMessage {
        ends_at,
        message: ChatMessage {
            id: field("/id")?.into(),
            author: Author {
                name: field("/sender/displayName").unwrap_or(login).into(),
                login: login.into(),
                color: None,
                badges: Vec::new(),
            },
            text: field("/content/text")?.into(),
            emotes: Vec::new(),
            sent_at: None,
            reply: None,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_moderator_pin_and_its_optional_expiry() {
        // Recorded from sodapoppin, with the body shortened.
        let response = r#"{"data":{"user":{"channel":{"pinnedChatMessages":{"edges":[{"node":{
            "type":"MOD","endsAt":null,"pinnedMessage":{
                "id":"6ea1db63-1d88-4b62-8a4b-bdf84404f374",
                "sender":{"login":"starforgesystems","displayName":"StarforgeSystems"},
                "content":{"text":"New Years PC Sale Now Live!"}
            }
        }}]}}}}}"#;
        let pin = parse_pin(response).unwrap().unwrap();
        assert_eq!(pin.message.author.name, "StarforgeSystems");
        assert_eq!(pin.message.text, "New Years PC Sale Now Live!");
        assert!(!pin.is_expired(u64::MAX));
        let timed = response.replace("null", r#""1970-01-01T00:00:03Z""#);
        let pin = parse_pin(&timed).unwrap().unwrap();
        assert!(!pin.is_expired(2999));
        assert!(pin.is_expired(3000));
    }

    #[test]
    fn unpin_and_failed_fetch_are_distinct() {
        let empty = r#"{"data":{"user":{"channel":{"pinnedChatMessages":{"edges":[]}}}}}"#;
        assert_eq!(parse_pin(empty).unwrap(), None);
        assert!(parse_pin(r#"{"errors":[{"message":"Unavailable"}]}"#).is_err());
        assert!(parse_pin("{}").is_err());
    }
}
