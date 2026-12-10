use serde::Deserialize;
use serde_json::json;
use url::Url;

use crate::Error;
use crate::vod::normalize_video_id;

/// A storyboard URL is fetched by the client, so it must stay on Twitch's
/// HTTPS CDNs. Twitch's seek previews live on twitch.tv, ttvnw.net,
/// jtvnw.net, twitchcdn.net, and CloudFront.
const MEDIA_HOST_SUFFIXES: &[&str] = &[
    "twitch.tv",
    "ttvnw.net",
    "jtvnw.net",
    "twitchcdn.net",
    "cloudfront.net",
];

pub(crate) fn is_twitch_media_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some_and(|host| {
            MEDIA_HOST_SUFFIXES.iter().any(|suffix| {
                host == *suffix
                    || host
                        .strip_suffix(*suffix)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            })
        })
}

/// The seek preview sheets for one VOD. Twitch publishes a small JSON file
/// that names the sheet images and their grid; the tiles are laid out left to
/// right, top to bottom, one every `interval` seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Storyboard {
    pub interval: f64,
    pub count: usize,
    pub cols: usize,
    pub rows: usize,
    pub tile_width: f32,
    pub tile_height: f32,
    pub images: Vec<Url>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StoryboardTile {
    pub image: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Storyboard {
    pub fn tile_at(&self, seconds: f64) -> Option<StoryboardTile> {
        let index = (seconds / self.interval).floor();
        if !index.is_finite() || index < 0.0 {
            return None;
        }
        let index = index as usize;
        if index >= self.count {
            return None;
        }

        // The grid comes from the info JSON. Two large dimensions multiply
        // past usize, which panics in a debug build, so a grid that does not
        // fit has no tile.
        let per_image = self.cols.checked_mul(self.rows)?;
        if per_image == 0 {
            return None;
        }
        let image = index / per_image;
        if image >= self.images.len() {
            return None;
        }
        let tile = index % per_image;

        Some(StoryboardTile {
            image,
            x: (tile % self.cols) as f32 * self.tile_width,
            y: (tile / self.cols) as f32 * self.tile_height,
            width: self.tile_width,
            height: self.tile_height,
        })
    }
}

/// The web player query that carries the storyboard URL. It is not a persisted
/// query, so the field list lives here.
pub fn storyboard_request(video_id: &str) -> Result<String, Error> {
    let id = normalize_video_id(video_id)?;

    Ok(json!({
        "query": format!("query {{ video(id: \"{id}\") {{ seekPreviewsURL }} }}"),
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
    #[serde(default)]
    video: Option<GqlVideo>,
}

#[derive(Deserialize)]
struct GqlVideo {
    #[serde(default, rename = "seekPreviewsURL")]
    seek_previews_url: Option<String>,
}

#[derive(Deserialize)]
struct GqlError {
    message: Option<String>,
}

#[derive(Deserialize)]
struct RawStoryboard {
    count: usize,
    width: u32,
    height: u32,
    rows: usize,
    cols: usize,
    images: Vec<String>,
    interval: f64,
    #[serde(default)]
    quality: String,
}

/// The storyboard URL for a VOD, as reported by the web player query.
pub fn parse_seek_previews(text: &str) -> Result<Url, Error> {
    let response: GqlResponse = serde_json::from_str(text)?;

    if let Some(video) = response.data.and_then(|data| data.video)
        && let Some(url) = video.seek_previews_url
    {
        return Ok(Url::parse(&url)?);
    }

    if let Some(message) = response
        .errors
        .and_then(|errors| errors.into_iter().find_map(|error| error.message))
    {
        return Err(Error::Twitch(message));
    }

    Err(Error::Twitch("this VOD has no seek previews".to_string()))
}

/// Parse the info JSON and resolve each sheet name against the info URL.
pub fn parse_storyboard_info(text: &str, info_url: &Url) -> Result<Storyboard, Error> {
    let entries: Vec<RawStoryboard> = serde_json::from_str(text)?;
    let entry = entries
        .iter()
        .find(|entry| entry.quality == "high")
        .or_else(|| entries.first())
        .filter(|entry| {
            entry.count > 0
                && entry.cols > 0
                && entry.rows > 0
                && entry.interval.is_finite()
                && entry.interval > 0.0
                && !entry.images.is_empty()
        })
        .ok_or_else(|| Error::Twitch("the VOD storyboard is empty".to_string()))?;

    let mut images = Vec::with_capacity(entry.images.len());
    for name in &entry.images {
        images.push(info_url.join(name)?);
    }

    Ok(Storyboard {
        interval: entry.interval,
        count: entry.count,
        cols: entry.cols,
        rows: entry.rows,
        tile_width: entry.width as f32,
        tile_height: entry.height as f32,
        images,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = r#"[
        {"count":200,"width":160,"rows":40,"images":["2936064102-low-0.jpg"],"interval":154,"quality":"low","cols":5,"height":90},
        {"count":200,"width":220,"rows":10,"images":["2936064102-high-0.jpg","2936064102-high-1.jpg","2936064102-high-2.jpg","2936064102-high-3.jpg"],"interval":154,"quality":"high","cols":5,"height":124}
    ]"#;

    #[test]
    fn parses_the_high_sheets_and_resolves_names() {
        let info_url = Url::parse(
            "https://d3stzm2eumvgb4.cloudfront.net/hash/storyboards/2936064102-info.json",
        )
        .unwrap();
        let storyboard = parse_storyboard_info(INFO, &info_url).unwrap();

        assert_eq!(storyboard.count, 200);
        assert_eq!(storyboard.interval, 154.0);
        assert_eq!(storyboard.cols, 5);
        assert_eq!(storyboard.rows, 10);
        assert_eq!(storyboard.tile_width, 220.0);
        assert_eq!(storyboard.tile_height, 124.0);
        assert_eq!(storyboard.images.len(), 4);
        assert_eq!(
            storyboard.images[3].as_str(),
            "https://d3stzm2eumvgb4.cloudfront.net/hash/storyboards/2936064102-high-3.jpg"
        );
    }

    #[test]
    fn maps_times_to_grid_tiles() {
        let info_url = Url::parse("https://example.test/storyboards/1-info.json").unwrap();
        let storyboard = parse_storyboard_info(INFO, &info_url).unwrap();

        let first = storyboard.tile_at(0.0).unwrap();
        assert_eq!((first.image, first.x, first.y), (0, 0.0, 0.0));

        let second_sheet = storyboard.tile_at(154.0 * 50.0).unwrap();
        assert_eq!(
            (second_sheet.image, second_sheet.x, second_sheet.y),
            (1, 0.0, 0.0)
        );

        let last = storyboard.tile_at(154.0 * 199.0).unwrap();
        assert_eq!((last.image, last.x, last.y), (3, 4.0 * 220.0, 9.0 * 124.0));

        assert!(storyboard.tile_at(154.0 * 200.0).is_none());
        assert!(storyboard.tile_at(-1.0).is_none());
    }

    #[test]
    fn finds_the_storyboard_url() {
        let text = r#"{"data":{"video":{"seekPreviewsURL":"https://example.test/1-info.json"}}}"#;
        assert_eq!(
            parse_seek_previews(text).unwrap().as_str(),
            "https://example.test/1-info.json"
        );

        let missing = r#"{"data":{"video":{"seekPreviewsURL":null}}}"#;
        assert!(parse_seek_previews(missing).is_err());
    }

    #[test]
    fn only_twitch_media_hosts_are_accepted() {
        let ok = [
            "https://d3stzm2eumvgb4.cloudfront.net/hash/storyboards/1-high-0.jpg",
            "https://vod-secure.twitch.tv/storyboards/1.jpg",
            "https://cdn.jtvnw.net/storyboards/1.jpg",
        ];
        for url in ok {
            assert!(is_twitch_media_url(&Url::parse(url).unwrap()), "{url}");
        }

        let bad = [
            "http://d3stzm2eumvgb4.cloudfront.net/storyboards/1.jpg",
            "https://127.0.0.1/storyboards/1.jpg",
            "https://localhost/storyboards/1.jpg",
            "https://evil.test/storyboards/1.jpg",
            "https://cloudfront.net.evil.test/storyboards/1.jpg",
        ];
        for url in bad {
            assert!(!is_twitch_media_url(&Url::parse(url).unwrap()), "{url}");
        }
    }

    #[test]
    fn rejects_an_empty_storyboard() {
        let info_url = Url::parse("https://example.test/1-info.json").unwrap();
        assert!(parse_storyboard_info("[]", &info_url).is_err());
    }

    #[test]
    fn a_tile_grid_that_overflows_has_no_tile() {
        let storyboard = super::Storyboard {
            interval: 1.0,
            count: 10,
            cols: usize::MAX,
            rows: 2,
            tile_width: 1.0,
            tile_height: 1.0,
            images: vec![Url::parse("https://example.test/1.jpg").unwrap()],
        };

        assert_eq!(storyboard.tile_at(0.0), None);
    }

    #[test]
    fn a_storyboard_with_no_interval_has_no_tile() {
        let storyboard = super::Storyboard {
            interval: 0.0,
            count: 10,
            cols: 1,
            rows: 1,
            tile_width: 1.0,
            tile_height: 1.0,
            images: vec![Url::parse("https://example.test/1.jpg").unwrap()],
        };

        assert_eq!(storyboard.tile_at(0.0), None);
        assert_eq!(storyboard.tile_at(5.0), None);
    }
}
