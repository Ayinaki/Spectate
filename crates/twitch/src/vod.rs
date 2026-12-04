use serde::Deserialize;
use serde_json::json;

use crate::{Error, normalize_channel};

const VOD_SEEKBAR_HASH: &str = "c67d32eba8f1c93b02e7efa6a278be46009e390ed5195c02dd0621e4c7ca14ac";

const VODS_QUERY: &str = r#"
query($login: String!) {
  user(login: $login) {
    videos(first: 100, type: ARCHIVE, sort: TIME) {
      edges {
        node {
          id
          title
          lengthSeconds
          publishedAt
          previewThumbnailURL(width: 320)
          game {
            displayName
          }
        }
      }
    }
  }
}
"#;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MutedSegment {
    pub offset: f64,
    pub duration: f64,
}

/// Merges touching or overlapping muted ranges into one range each, in time
/// order. Twitch can split one muted stretch into several touching nodes, and
/// the seek-bar label reads better with the whole stretch as one range.
pub fn merge_muted(segments: &[MutedSegment]) -> Vec<MutedSegment> {
    let mut ranges: Vec<MutedSegment> = segments
        .iter()
        .filter(|segment| {
            segment.offset.is_finite() && segment.duration.is_finite() && segment.duration > 0.0
        })
        .copied()
        .collect();
    ranges.sort_by(|a, b| a.offset.total_cmp(&b.offset));

    let mut merged: Vec<MutedSegment> = Vec::with_capacity(ranges.len());
    for range in ranges {
        let end = range.offset + range.duration;
        if let Some(last) = merged.last_mut() {
            let last_end = last.offset + last.duration;
            if range.offset <= last_end + 0.25 {
                if end > last_end {
                    last.duration = end - last.offset;
                }
                continue;
            }
        }
        merged.push(range);
    }

    merged
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vod {
    pub id: String,
    pub title: String,
    pub length_seconds: u64,
    pub published_at: String,
    pub thumbnail_url: String,
    pub game: Option<String>,
}

pub fn vods_request(channel: &str) -> Result<String, Error> {
    let login = normalize_channel(channel)?;

    Ok(json!({
        "query": VODS_QUERY,
        "variables": {
            "login": login,
        }
    })
    .to_string())
}

/// Twitch's own seek bar reads mute ranges from this persisted query. The
/// hash is the web player's, not an account credential.
pub fn vod_muted_request(video_id: &str) -> Result<String, Error> {
    let id = normalize_video_id(video_id)?;

    Ok(json!([{
        "operationName": "VideoPlayer_VODSeekbar",
        "variables": {
            "includePrivate": false,
            "vodID": id,
        },
        "extensions": {
            "persistedQuery": {
                "version": 1,
                "sha256Hash": VOD_SEEKBAR_HASH,
            }
        }
    }])
    .to_string())
}

pub(crate) fn normalize_video_id(video_id: &str) -> Result<String, Error> {
    let id = video_id.trim();

    if id.is_empty() || id.len() > 20 || !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::InvalidVideo);
    }

    Ok(id.to_string())
}

#[derive(Deserialize)]
struct VodsResponse {
    #[serde(default)]
    data: Option<VodsData>,
    #[serde(default)]
    errors: Option<Vec<GqlError>>,
}

#[derive(Deserialize)]
struct VodsData {
    #[serde(default)]
    user: Option<VodsUser>,
}

#[derive(Deserialize)]
struct VodsUser {
    #[serde(default)]
    videos: Option<VodsConnection>,
}

#[derive(Deserialize)]
struct VodsConnection {
    #[serde(default)]
    edges: Vec<VodsEdge>,
}

#[derive(Deserialize)]
struct VodsEdge {
    node: VodNode,
}

#[derive(Deserialize)]
struct VodNode {
    id: String,
    title: String,
    #[serde(rename = "lengthSeconds")]
    length_seconds: u64,
    #[serde(rename = "publishedAt")]
    published_at: String,
    #[serde(rename = "previewThumbnailURL")]
    preview_thumbnail_url: String,
    #[serde(default)]
    game: Option<VodGame>,
}

#[derive(Deserialize)]
struct VodGame {
    #[serde(rename = "displayName")]
    display_name: String,
}

#[derive(Deserialize)]
struct GqlError {
    #[serde(default)]
    message: String,
}

pub fn parse_vods(text: &str) -> Result<Vec<Vod>, Error> {
    let response: VodsResponse = serde_json::from_str(text)?;

    let Some(data) = response.data else {
        return Err(gql_error(response.errors, "no response from Twitch"));
    };
    let Some(user) = data.user else {
        return Err(Error::Twitch("channel not found".to_string()));
    };
    let Some(videos) = user.videos else {
        return Ok(Vec::new());
    };

    Ok(videos
        .edges
        .into_iter()
        .map(|edge| {
            let node = edge.node;
            Vod {
                id: node.id,
                title: node.title,
                length_seconds: node.length_seconds,
                published_at: node.published_at,
                thumbnail_url: node
                    .preview_thumbnail_url
                    .replace("{width}", "320")
                    .replace("{height}", "180"),
                game: node.game.map(|game| game.display_name),
            }
        })
        .collect())
}

#[derive(Deserialize)]
struct SeekbarOperation {
    #[serde(default)]
    data: Option<SeekbarData>,
    #[serde(default)]
    errors: Option<Vec<GqlError>>,
}

#[derive(Deserialize)]
struct SeekbarData {
    #[serde(default)]
    video: Option<SeekbarVideo>,
}

#[derive(Deserialize)]
struct SeekbarVideo {
    id: String,
    #[serde(rename = "lengthSeconds")]
    length_seconds: f64,
    #[serde(rename = "muteInfo", default)]
    mute_info: Option<SeekbarMuteInfo>,
}

#[derive(Deserialize)]
struct SeekbarMuteInfo {
    #[serde(rename = "mutedSegmentConnection", default)]
    muted_segment_connection: Option<SeekbarMutedConnection>,
}

#[derive(Deserialize)]
struct SeekbarMutedConnection {
    #[serde(default)]
    nodes: Vec<SeekbarMutedNode>,
}

#[derive(Deserialize)]
struct SeekbarMutedNode {
    offset: f64,
    duration: f64,
}

/// Parse the seek bar metadata. A null `muteInfo` is a VOD with no muted
/// ranges; malformed ranges are rejected so they cannot paint a bad bar.
pub fn parse_vod_muted(text: &str, video_id: &str) -> Result<Vec<MutedSegment>, Error> {
    let id = normalize_video_id(video_id)?;
    let operations: Vec<SeekbarOperation> = serde_json::from_str(text)?;
    let Some(operation) = operations.into_iter().next() else {
        return Err(Error::Twitch("no VOD metadata from Twitch".to_string()));
    };
    let Some(data) = operation.data else {
        return Err(gql_error(operation.errors, "no VOD metadata from Twitch"));
    };
    let Some(video) = data.video else {
        return Err(Error::Twitch("VOD not found".to_string()));
    };
    if video.id != id || !video.length_seconds.is_finite() || video.length_seconds <= 0.0 {
        return Err(Error::Twitch("invalid VOD metadata".to_string()));
    }

    let nodes = video
        .mute_info
        .and_then(|info| info.muted_segment_connection)
        .map(|connection| connection.nodes)
        .unwrap_or_default();
    let mut segments = Vec::with_capacity(nodes.len());
    for node in nodes {
        let valid = node.offset.is_finite()
            && node.duration.is_finite()
            && node.offset >= 0.0
            && node.duration > 0.0
            && node.offset + node.duration <= video.length_seconds + 1.0;
        if !valid {
            return Err(Error::Twitch("invalid muted segment data".to_string()));
        }
        segments.push(MutedSegment {
            offset: node.offset,
            duration: node.duration,
        });
    }

    Ok(segments)
}

fn gql_error(errors: Option<Vec<GqlError>>, fallback: &str) -> Error {
    let message = errors
        .and_then(|errors| errors.into_iter().next())
        .map(|error| error.message)
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| fallback.to_string());

    Error::Twitch(message)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{parse_vod_muted, parse_vods, vod_muted_request, vods_request};

    #[test]
    fn request_asks_for_recent_archives() {
        let body = vods_request(" Shroud ").unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();

        assert_eq!(value["variables"]["login"], "shroud");
        let query = value["query"].as_str().unwrap();
        assert!(query.contains("videos(first: 100, type: ARCHIVE, sort: TIME)"));
    }

    #[test]
    fn parses_the_vod_list() {
        let text = r#"{
            "data": {
                "user": {
                    "videos": {
                        "edges": [
                            {
                                "node": {
                                    "id": "2943617316",
                                    "title": "I WILL FINISH CHAPTER 3.",
                                    "lengthSeconds": 19911,
                                    "publishedAt": "2026-11-28T20:35:57Z",
                                    "previewThumbnailURL": "https://static-cdn.jtvnw.net/thumb0-320x{height}.jpg",
                                    "game": { "displayName": "Grand Theft Auto VI" }
                                }
                            },
                            {
                                "node": {
                                    "id": "2942477402",
                                    "title": "chapter 3 small",
                                    "lengthSeconds": 30290,
                                    "publishedAt": "2026-11-27T19:04:57Z",
                                    "previewThumbnailURL": "https://vod-secure.twitch.tv/_404/404_processing_320x{height}.png",
                                    "game": null
                                }
                            }
                        ]
                    }
                }
            }
        }"#;

        let vods = parse_vods(text).unwrap();
        assert_eq!(vods.len(), 2);
        assert_eq!(vods[0].id, "2943617316");
        assert_eq!(vods[0].length_seconds, 19911);
        assert_eq!(vods[0].game.as_deref(), Some("Grand Theft Auto VI"));
        assert_eq!(
            vods[0].thumbnail_url,
            "https://static-cdn.jtvnw.net/thumb0-320x180.jpg"
        );
        assert!(
            vods[1]
                .thumbnail_url
                .ends_with("404_processing_320x180.png")
        );
        assert_eq!(vods[1].game, None);
    }

    #[test]
    fn an_empty_archive_is_not_an_error() {
        let text = r#"{"data":{"user":{"videos":{"edges":[]}}}}"#;
        assert!(parse_vods(text).unwrap().is_empty());
    }

    #[test]
    fn reports_a_missing_channel() {
        let err = parse_vods(r#"{"data":{"user":null}}"#).unwrap_err();
        assert!(err.to_string().contains("channel not found"));
    }

    #[test]
    fn seeks_the_muted_segment_query() {
        let body = vod_muted_request("2943617316").unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();

        assert_eq!(value[0]["operationName"], "VideoPlayer_VODSeekbar");
        assert_eq!(value[0]["variables"]["vodID"], "2943617316");
        assert_eq!(
            value[0]["extensions"]["persistedQuery"]["sha256Hash"],
            "c67d32eba8f1c93b02e7efa6a278be46009e390ed5195c02dd0621e4c7ca14ac"
        );
        assert!(vod_muted_request("not-a-vod").is_err());
    }

    #[test]
    fn parses_muted_segments() {
        let text = r#"[{
            "data": {
                "video": {
                    "id": "2943617316",
                    "lengthSeconds": 19911,
                    "muteInfo": {
                        "mutedSegmentConnection": {
                            "nodes": [
                                { "offset": 1800, "duration": 180 },
                                { "offset": 3600.5, "duration": 90.25 }
                            ]
                        }
                    }
                }
            }
        }]"#;

        let segments = parse_vod_muted(text, "2943617316").unwrap();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].offset, 1800.0);
        assert_eq!(segments[0].duration, 180.0);
        assert_eq!(segments[1].offset, 3600.5);
        assert_eq!(segments[1].duration, 90.25);
    }

    #[test]
    fn touching_muted_ranges_merge_into_one() {
        let text = r#"[{
            "data": {
                "video": {
                    "id": "2943617316",
                    "lengthSeconds": 7200,
                    "muteInfo": {
                        "mutedSegmentConnection": {
                            "nodes": [
                                { "offset": 3060, "duration": 3 },
                                { "offset": 3063, "duration": 3 },
                                { "offset": 3066, "duration": 3 }
                            ]
                        }
                    }
                }
            }
        }]"#;

        let segments = parse_vod_muted(text, "2943617316").unwrap();
        let merged = super::merge_muted(&segments);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].offset, 3060.0);
        assert_eq!(merged[0].duration, 9.0);
    }

    #[test]
    fn a_gap_keeps_two_muted_ranges() {
        let segments = [
            super::MutedSegment {
                offset: 10.0,
                duration: 5.0,
            },
            super::MutedSegment {
                offset: 20.0,
                duration: 5.0,
            },
        ];

        let merged = super::merge_muted(&segments);
        assert_eq!(merged, segments);
    }

    #[test]
    fn unsorted_muted_ranges_are_sorted_before_merging() {
        let segments = [
            super::MutedSegment {
                offset: 30.0,
                duration: 3.0,
            },
            super::MutedSegment {
                offset: 10.0,
                duration: 2.0,
            },
            super::MutedSegment {
                offset: 11.0,
                duration: 4.0,
            },
        ];

        let merged = super::merge_muted(&segments);
        assert_eq!(merged.len(), 2);
        assert_eq!((merged[0].offset, merged[0].duration), (10.0, 5.0));
        assert_eq!((merged[1].offset, merged[1].duration), (30.0, 3.0));
    }

    #[test]
    fn unusable_muted_ranges_are_dropped() {
        let segments = [
            super::MutedSegment {
                offset: 0.0,
                duration: 0.0,
            },
            super::MutedSegment {
                offset: 1.0,
                duration: f64::NAN,
            },
            super::MutedSegment {
                offset: 2.0,
                duration: 3.0,
            },
        ];

        let merged = super::merge_muted(&segments);
        assert_eq!(merged.len(), 1);
        assert_eq!((merged[0].offset, merged[0].duration), (2.0, 3.0));
    }

    #[test]
    fn merging_parsed_segments_is_a_no_op() {
        let text = r#"[{
            "data": {
                "video": {
                    "id": "2943617316",
                    "lengthSeconds": 19911,
                    "muteInfo": {
                        "mutedSegmentConnection": {
                            "nodes": [
                                { "offset": 1800, "duration": 180 },
                                { "offset": 3600.5, "duration": 90.25 }
                            ]
                        }
                    }
                }
            }
        }]"#;

        let segments = parse_vod_muted(text, "2943617316").unwrap();
        assert_eq!(super::merge_muted(&segments), segments);
    }

    #[test]
    fn a_vod_without_mute_info_has_no_segments() {
        let text =
            r#"[{"data":{"video":{"id":"2943617316","lengthSeconds":19911,"muteInfo":null}}}]"#;
        assert!(parse_vod_muted(text, "2943617316").unwrap().is_empty());
    }

    #[test]
    fn rejects_muted_segments_outside_the_vod() {
        let text = r#"[{"data":{"video":{"id":"2943617316","lengthSeconds":100,"muteInfo":{"mutedSegmentConnection":{"nodes":[{"offset":90,"duration":20}]}}}}}]"#;
        assert!(parse_vod_muted(text, "2943617316").is_err());
        assert!(parse_vod_muted(text, "2943617317").is_err());
    }

    #[test]
    fn rejects_bad_video_ids() {
        assert!(super::normalize_video_id("2943617316").is_ok());
        assert!(super::normalize_video_id("").is_err());
        assert!(super::normalize_video_id("12x3").is_err());
        assert!(super::normalize_video_id("-123").is_err());
    }
}
