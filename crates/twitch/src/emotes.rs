//! The two Helix emote reads the picker needs: the viewed channel's own Twitch
//! emotes, and the viewer's emotes, which include the ones from their subs.
//! Both are small JSON pages with the same shape.

use serde::Deserialize;

use crate::Error;

/// One emote from a Helix emote endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEmote {
    pub id: String,
    pub name: String,
    /// The 2x image, which is the size the chat and the picker draw.
    pub url: String,
}

#[derive(Deserialize)]
struct EmoteResponse {
    /// Helix answers a null list at times, and a null or partly null entry
    /// inside it. Neither is a reason to drop the page.
    #[serde(default)]
    data: Option<Vec<Option<EmoteData>>>,
    #[serde(default)]
    pagination: Option<Cursor>,
}

#[derive(Deserialize)]
struct Cursor {
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Deserialize)]
struct EmoteData {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    images: Option<Images>,
}

#[derive(Deserialize)]
struct Images {
    #[serde(default)]
    url_2x: String,
}

/// Returns the page and the cursor for the next page. An entry without an id,
/// a name, or a 2x image is dropped: none of them can be drawn or inserted.
pub fn parse_chat_emotes(body: &[u8]) -> Result<(Vec<ChatEmote>, Option<String>), Error> {
    let response: EmoteResponse = serde_json::from_slice(body)?;
    let cursor = response
        .pagination
        .and_then(|pagination| pagination.cursor)
        .filter(|cursor| !cursor.is_empty());
    let emotes = response
        .data
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let url = entry.images.map(|images| images.url_2x)?;
            if entry.id.is_empty() || entry.name.is_empty() || url.is_empty() {
                return None;
            }
            Some(ChatEmote {
                id: entry.id,
                name: entry.name,
                url,
            })
        })
        .collect();

    Ok((emotes, cursor))
}

#[cfg(test)]
mod tests {
    use super::{ChatEmote, parse_chat_emotes};

    const PAGE: &str = r#"{
        "data": [
            {
                "id": "25",
                "name": "Kappa",
                "images": {
                    "url_1x": "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/1.0",
                    "url_2x": "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0",
                    "url_4x": "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/3.0"
                },
                "tier": null,
                "emote_type": "global",
                "emote_set_id": "0",
                "owner_id": "0",
                "format": ["static"],
                "scale": ["1.0", "2.0", "3.0"],
                "theme_mode": ["light", "dark"]
            },
            {
                "id": "emotesv2_abc",
                "name": "ayayaDance",
                "images": {
                    "url_1x": "https://static-cdn.jtvnw.net/emoticons/v2/emotesv2_abc/animated/dark/1.0",
                    "url_2x": "https://static-cdn.jtvnw.net/emoticons/v2/emotesv2_abc/animated/dark/2.0",
                    "url_4x": "https://static-cdn.jtvnw.net/emoticons/v2/emotesv2_abc/animated/dark/3.0"
                },
                "tier": "1000",
                "emote_type": "subscriptions",
                "emote_set_id": "301590448",
                "owner_id": "42",
                "format": ["animated"],
                "scale": ["1.0", "2.0", "3.0"],
                "theme_mode": ["light", "dark"]
            }
        ],
        "pagination": {"cursor": "eyJiIjpudWxsfQ"}
    }"#;

    #[test]
    fn reads_the_id_name_and_2x_image() {
        let (emotes, cursor) = parse_chat_emotes(PAGE.as_bytes()).unwrap();

        assert_eq!(
            emotes,
            vec![
                ChatEmote {
                    id: "25".to_string(),
                    name: "Kappa".to_string(),
                    url: "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0"
                        .to_string(),
                },
                ChatEmote {
                    id: "emotesv2_abc".to_string(),
                    name: "ayayaDance".to_string(),
                    url: "https://static-cdn.jtvnw.net/emoticons/v2/emotesv2_abc/animated/dark/2.0"
                        .to_string(),
                },
            ]
        );
        assert_eq!(cursor.as_deref(), Some("eyJiIjpudWxsfQ"));
    }

    #[test]
    fn a_last_page_has_no_cursor() {
        let text = r#"{"data":[],"pagination":{}}"#;
        let (emotes, cursor) = parse_chat_emotes(text.as_bytes()).unwrap();

        assert!(emotes.is_empty());
        assert_eq!(cursor, None);
    }

    #[test]
    fn an_entry_without_an_image_is_dropped() {
        let text = r#"{
            "data": [
                {"id":"1","name":"NoImage","images":{"url_1x":"a"}},
                {"id":"2","name":"","images":{"url_2x":"b"}},
                {"id":"","name":"NoId","images":{"url_2x":"c"}},
                {"id":"3","name":"Good","images":{"url_2x":"d"}}
            ]
        }"#;
        let (emotes, _) = parse_chat_emotes(text.as_bytes()).unwrap();

        assert_eq!(emotes.len(), 1);
        assert_eq!(emotes[0].name, "Good");
    }

    #[test]
    fn a_null_list_is_an_empty_page() {
        let text = r#"{"data":null}"#;
        let (emotes, cursor) = parse_chat_emotes(text.as_bytes()).unwrap();

        assert!(emotes.is_empty());
        assert_eq!(cursor, None);
    }

    #[test]
    fn a_malformed_body_is_an_error() {
        assert!(parse_chat_emotes(b"not json").is_err());
        assert!(parse_chat_emotes(b"{}").is_ok());
    }
}
