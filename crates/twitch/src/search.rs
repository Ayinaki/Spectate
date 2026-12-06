//! Anonymous channel search for the top bar.
//!
//! The query is the same persisted GQL operation Twitch's web client runs, with
//! the public web client id the playback token request already uses. A live
//! check on 2026-12-05 returned 15 hits for `pge4`, including one live at 2544
//! viewers and one offline, so the parser handles both states.

use serde::Deserialize;
use serde_json::json;

use crate::{Error, normalize_channel};

/// The web player's channel search operation, verified live.
const SEARCH_HASH: &str = "f6c2575aee4418e8a616e03364d8bcdbf0b10a5c87b59f523569dacc963e8da5";
const SEARCH_OPERATION: &str = "SearchResultsPage_SearchResults";
/// The channel field caps a login at 25 characters; a search term is a little
/// looser because it can match a display name.
pub const MAX_QUERY_CHARS: usize = 40;
/// The app shows a short dropdown, so a wider page would only cost parsing.
pub const MAX_RESULTS: usize = 10;

/// One channel from Twitch's search, live or offline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelHit {
    pub login: String,
    pub display_name: String,
    pub game: Option<String>,
    pub viewers: Option<u64>,
    pub live: bool,
    pub avatar_url: Option<String>,
}

/// Build the GQL body for a channel search. The term is trimmed, a leading
/// `#` is dropped, and control characters are rejected because the value goes
/// into a JSON string the app also renders.
pub fn search_request(query: &str) -> Result<String, Error> {
    let query = normalize_query(query)?;

    Ok(json!([{
        "operationName": SEARCH_OPERATION,
        "variables": {
            "platform": "web",
            "query": query,
            "options": {
                "targets": [{"index": "CHANNEL"}],
                "shouldSkipDiscoveryControl": false,
            },
            "includeIsDJ": true,
        },
        "extensions": {
            "persistedQuery": {
                "version": 1,
                "sha256Hash": SEARCH_HASH,
            },
        },
    }])
    .to_string())
}

fn normalize_query(raw: &str) -> Result<String, Error> {
    let query = raw.trim().trim_start_matches('#').trim();

    if query.is_empty()
        || query.chars().count() > MAX_QUERY_CHARS
        || query.chars().any(char::is_control)
    {
        return Err(Error::InvalidSearch);
    }

    Ok(query.to_string())
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    data: Option<SearchData>,
    #[serde(default)]
    errors: Option<Vec<GqlError>>,
}

#[derive(Deserialize)]
struct SearchData {
    #[serde(default, rename = "searchFor")]
    search_for: Option<SearchFor>,
}

#[derive(Deserialize)]
struct SearchFor {
    #[serde(default)]
    channels: Option<SearchChannels>,
}

#[derive(Deserialize)]
struct SearchChannels {
    #[serde(default)]
    edges: Vec<SearchEdge>,
}

/// A live response puts the channel in `item`. The fixtures keep `node` as a
/// fallback so an older shape does not empty the dropdown.
#[derive(Deserialize)]
struct SearchEdge {
    #[serde(default)]
    item: Option<SearchItem>,
    #[serde(default)]
    node: Option<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    #[serde(default)]
    login: String,
    #[serde(default, rename = "displayName")]
    display_name: Option<String>,
    #[serde(default, rename = "profileImageURL")]
    profile_image_url: Option<String>,
    #[serde(default)]
    stream: Option<SearchStream>,
}

#[derive(Deserialize)]
struct SearchStream {
    #[serde(default, rename = "viewersCount")]
    viewers_count: Option<u64>,
    #[serde(default)]
    game: Option<SearchGame>,
}

#[derive(Deserialize)]
struct SearchGame {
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

/// Parse a search response into hits, keeping Twitch's order. Invalid logins are
/// skipped, duplicate logins keep their first hit, and the result is capped at
/// `limit` (at most `MAX_RESULTS`).
pub fn parse_search(text: &str, limit: usize) -> Result<Vec<ChannelHit>, Error> {
    let responses: Vec<SearchResponse> = match serde_json::from_str(text) {
        Ok(responses) => responses,
        Err(_) => vec![serde_json::from_str(text)?],
    };
    let Some(response) = responses.into_iter().next() else {
        return Err(Error::Twitch("no channel search response".to_string()));
    };

    if let Some(errors) = response.errors
        && let Some(error) = errors.into_iter().next()
        && !error.message.is_empty()
    {
        return Err(Error::Twitch(error.message));
    }

    let Some(data) = response.data else {
        return Err(Error::Twitch(
            "no channel search results in the response".to_string(),
        ));
    };
    let edges = data
        .search_for
        .and_then(|search| search.channels)
        .map(|channels| channels.edges)
        .unwrap_or_default();
    let limit = limit.clamp(1, MAX_RESULTS);
    let mut hits = Vec::with_capacity(edges.len().min(limit));
    let mut seen = std::collections::HashSet::with_capacity(edges.len());

    for edge in edges {
        let Some(item) = edge.item.or(edge.node) else {
            continue;
        };
        let Ok(login) = normalize_channel(&item.login) else {
            continue;
        };
        if !seen.insert(login.clone()) {
            continue;
        }

        let stream = item.stream;
        let game = stream
            .as_ref()
            .and_then(|stream| stream.game.as_ref())
            .and_then(|game| {
                non_empty(game.display_name.clone()).or_else(|| non_empty(game.name.clone()))
            });
        let display_name = non_empty(item.display_name).unwrap_or_else(|| login.clone());

        hits.push(ChannelHit {
            login,
            display_name,
            game,
            viewers: stream.as_ref().and_then(|stream| stream.viewers_count),
            live: stream.is_some(),
            avatar_url: non_empty(item.profile_image_url),
        });
        if hits.len() >= limit {
            break;
        }
    }

    Ok(hits)
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{MAX_QUERY_CHARS, MAX_RESULTS, parse_search, search_request};
    use crate::Client;

    const PAGE: &str = r#"[
        {
            "data": {
                "searchFor": {
                    "channels": {
                        "edges": [
                            {
                                "item": {
                                    "login": "pge4",
                                    "displayName": "pge4",
                                    "profileImageURL": "https://static-cdn.example/pge4.jpeg",
                                    "stream": {
                                        "viewersCount": 2544,
                                        "game": {"displayName": "Deadlock", "name": "Deadlock"}
                                    }
                                }
                            },
                            {
                                "item": {
                                    "login": "xqc",
                                    "displayName": "xQc",
                                    "profileImageURL": "https://static-cdn.example/xqc.jpeg",
                                    "stream": null
                                }
                            },
                            {
                                "item": {
                                    "login": "PGE4",
                                    "displayName": "duplicate",
                                    "profileImageURL": "",
                                    "stream": {"viewersCount": 9, "game": null}
                                }
                            },
                            {
                                "item": {
                                    "login": "bad name",
                                    "displayName": "bad",
                                    "profileImageURL": "",
                                    "stream": null
                                }
                            },
                            {
                                "item": {
                                    "login": "pgl",
                                    "displayName": "",
                                    "profileImageURL": null,
                                    "stream": null
                                }
                            }
                        ]
                    }
                }
            }
        }
    ]"#;

    #[test]
    fn request_carries_the_channel_target_and_hash() {
        let body = search_request("  #xQc  ").unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();

        assert_eq!(value[0]["operationName"], "SearchResultsPage_SearchResults");
        assert_eq!(value[0]["variables"]["query"], "xQc");
        assert_eq!(value[0]["variables"]["platform"], "web");
        assert_eq!(value[0]["variables"]["includeIsDJ"], true);
        assert_eq!(
            value[0]["variables"]["options"]["targets"][0]["index"],
            "CHANNEL"
        );
        assert_eq!(
            value[0]["extensions"]["persistedQuery"]["sha256Hash"],
            "f6c2575aee4418e8a616e03364d8bcdbf0b10a5c87b59f523569dacc963e8da5"
        );
        assert_eq!(value[0]["extensions"]["persistedQuery"]["version"], 1);
    }

    #[test]
    fn query_validation_trims_and_caps() {
        assert!(search_request("").is_err());
        assert!(search_request("   #   ").is_err());
        assert!(search_request("bad\u{7f}name").is_err());
        assert!(search_request("bad\nname").is_err());
        assert!(search_request(&"a".repeat(MAX_QUERY_CHARS)).is_ok());
        assert!(search_request(&"a".repeat(MAX_QUERY_CHARS + 1)).is_err());
    }

    #[test]
    fn parses_live_and_offline_hits_in_order() {
        let hits = parse_search(PAGE, MAX_RESULTS).unwrap();

        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].login, "pge4");
        assert!(hits[0].live);
        assert_eq!(hits[0].viewers, Some(2544));
        assert_eq!(hits[0].game.as_deref(), Some("Deadlock"));
        assert_eq!(hits[0].display_name, "pge4");
        assert_eq!(
            hits[0].avatar_url.as_deref(),
            Some("https://static-cdn.example/pge4.jpeg")
        );

        assert_eq!(hits[1].login, "xqc");
        assert!(!hits[1].live);
        assert_eq!(hits[1].display_name, "xQc");
        assert_eq!(hits[1].viewers, None);
        assert_eq!(hits[1].game, None);

        assert_eq!(hits[2].login, "pgl");
        assert_eq!(hits[2].display_name, "pgl");
        assert_eq!(hits[2].avatar_url, None);
    }

    #[test]
    fn caps_the_result_count() {
        let hits = parse_search(PAGE, 2).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(parse_search(PAGE, 0).unwrap().len(), 1);
        assert_eq!(parse_search(PAGE, 500).unwrap().len(), 3);
    }

    #[test]
    fn surfaces_the_graphql_error() {
        let err =
            parse_search(r#"[{"errors":[{"message":"service unavailable"}]}]"#, 10).unwrap_err();
        assert!(err.to_string().contains("service unavailable"));

        let err = parse_search(r#"[{"data":null}]"#, 10).unwrap_err();
        assert!(err.to_string().contains("no channel search results"));
    }

    #[test]
    fn accepts_a_single_object_response() {
        let text = r#"{"data":{"searchFor":{"channels":{"edges":[
            {"node":{"login":"xqc","displayName":"xQc","stream":null}}
        ]}}}}"#;
        let hits = parse_search(text, 5).unwrap();

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].login, "xqc");
        assert_eq!(hits[0].display_name, "xQc");
    }

    #[test]
    fn an_empty_page_is_an_empty_list() {
        let text = r#"[{"data":{"searchFor":{"channels":{"edges":[]}}}}]"#;
        assert!(parse_search(text, 10).unwrap().is_empty());
    }

    /// This hits Twitch, so it is ignored in the normal suite.
    #[test]
    #[ignore]
    fn live_search_finds_a_known_channel() {
        let hits = Client::for_metadata()
            .search_channels("pge4", 5)
            .expect("search");
        assert!(
            hits.iter().any(|hit| hit.login == "pge4"),
            "pge4 should be in the first hits: {hits:?}"
        );
    }
}
