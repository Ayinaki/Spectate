use url::Url;

use crate::Error;

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    /// Twitch's rendition group name, such as `chunked` or `720p60`.
    pub id: String,
    pub bitrate_kbps: u32,
    pub codecs: String,
    pub resolution: Option<(u32, u32)>,
    pub frame_rate: Option<f32>,
    pub url: Url,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MasterPlaylist {
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaPlaylist {
    pub target_duration: f32,
    pub media_sequence: u64,
    pub segments: Vec<Segment>,
    pub has_endlist: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub duration: f32,
    pub title: String,
    pub url: Url,
    pub is_ad: bool,
}

impl MediaPlaylist {
    pub fn ends_with_ad(&self) -> bool {
        self.segments.last().is_some_and(|segment| segment.is_ad)
    }

    /// A fresh backup session is usable only when it has segments and the live
    /// edge is content, not a stitched ad.
    pub fn has_clean_tail(&self) -> bool {
        !self.segments.is_empty() && !self.ends_with_ad()
    }
}

/// An empty title, or exactly `live`, is content. Anything else is an ad.
pub fn is_ad_title(title: &str) -> bool {
    !title.is_empty() && title != "live"
}

pub fn parse_master(text: &str, base: &Url) -> Result<MasterPlaylist, Error> {
    let mut pending: Option<StreamInf> = None;
    let mut variants = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending = Some(StreamInf::parse(attrs));
        } else if line.starts_with('#') {
            continue;
        } else if let Some(inf) = pending.take() {
            let url = base
                .join(line)
                .map_err(|err| Error::Playlist(format!("bad variant url: {err}")))?;
            // Twitch names the rendition group in VIDEO. Keep that group id
            // (`chunked`, `720p60`) rather than the display NAME.
            let id = inf
                .video_group
                .clone()
                .or_else(|| inf.resolution.map(|(_, height)| format!("{height}p")))
                .unwrap_or_else(|| format!("{}k", inf.bandwidth_kbps));

            variants.push(Variant {
                id,
                bitrate_kbps: inf.bandwidth_kbps,
                codecs: inf.codecs,
                resolution: inf.resolution,
                frame_rate: inf.frame_rate,
                url,
            });
        }
    }

    if variants.is_empty() {
        return Err(Error::NoVariants);
    }

    Ok(MasterPlaylist { variants })
}

pub fn parse_media(text: &str, base: &Url) -> Result<MediaPlaylist, Error> {
    let mut target_duration = 0.0;
    let mut media_sequence = 0;
    let mut has_endlist = false;
    let mut pending: Option<(f32, String)> = None;
    let mut segments = Vec::new();
    let mut in_cue_out = false;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(value) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration = value
                .trim()
                .parse()
                .map_err(|_| Error::Playlist(format!("bad target duration: {}", value.trim())))?;
        } else if let Some(value) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_sequence = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("#EXTINF:") {
            let (duration, title) = value.split_once(',').unwrap_or((value, ""));
            let duration = duration.trim().parse::<f32>().map_err(|_| {
                Error::Playlist(format!("bad segment duration: {}", duration.trim()))
            })?;
            pending = Some((duration, title.trim().to_string()));
        } else if line.starts_with("#EXT-X-CUE-OUT") {
            in_cue_out = true;
        } else if line.starts_with("#EXT-X-CUE-IN") {
            in_cue_out = false;
        } else if line == "#EXT-X-ENDLIST" {
            has_endlist = true;
        } else if line.starts_with('#') {
            continue;
        } else if let Some((duration, title)) = pending.take() {
            let url = base
                .join(line)
                .map_err(|err| Error::Playlist(format!("bad segment url: {err}")))?;

            segments.push(Segment {
                duration,
                is_ad: in_cue_out || is_ad_title(&title),
                title,
                url,
            });
        }
    }

    Ok(MediaPlaylist {
        target_duration,
        media_sequence,
        segments,
        has_endlist,
    })
}

struct StreamInf {
    bandwidth_kbps: u32,
    codecs: String,
    resolution: Option<(u32, u32)>,
    frame_rate: Option<f32>,
    video_group: Option<String>,
}

impl StreamInf {
    fn parse(input: &str) -> Self {
        let attrs = parse_attributes(input);

        Self {
            bandwidth_kbps: attrs
                .get("BANDWIDTH")
                .and_then(|value| value.parse::<u64>().ok())
                .map(|bits| (bits / 1000) as u32)
                .unwrap_or(0),
            codecs: attrs.get("CODECS").cloned().unwrap_or_default(),
            resolution: attrs
                .get("RESOLUTION")
                .and_then(|value| parse_resolution(value)),
            frame_rate: attrs.get("FRAME-RATE").and_then(|value| value.parse().ok()),
            video_group: attrs.get("VIDEO").cloned(),
        }
    }
}

fn parse_resolution(value: &str) -> Option<(u32, u32)> {
    let (width, height) = value.split_once('x').or_else(|| value.split_once('X'))?;

    Some((width.parse().ok()?, height.parse().ok()?))
}

/// Parse a comma-separated attribute list, ignoring commas inside quotes.
fn parse_attributes(input: &str) -> std::collections::HashMap<String, String> {
    let mut attributes = std::collections::HashMap::new();
    let mut key = String::new();
    let mut value = String::new();
    let mut in_quotes = false;
    let mut in_value = false;

    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '=' if !in_quotes && !in_value => in_value = true,
            ',' if !in_quotes => {
                if !key.trim().is_empty() {
                    attributes.insert(key.trim().to_string(), value.trim().to_string());
                }
                key.clear();
                value.clear();
                in_value = false;
            }
            _ if in_value => value.push(ch),
            _ => key.push(ch),
        }
    }

    if !key.trim().is_empty() {
        attributes.insert(key.trim().to_string(), value.trim().to_string());
    }

    attributes
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::{is_ad_title, parse_master, parse_media};

    const MASTER: &str = r#"#EXTM3U
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID="chunked",NAME="1080p60 (source)",AUTOSELECT=YES,DEFAULT=YES
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID="720p60",NAME="720p60",AUTOSELECT=YES
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID="audio_only",NAME="audio_only"
#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,CODECS="avc1.64002a,mp4a.40.2",VIDEO="chunked",FRAME-RATE=60.000
https://video-edge.example/chunked.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=3000000,RESOLUTION=1280x720,CODECS="avc1.4d401f,mp4a.40.2",VIDEO="720p60",FRAME-RATE=60.000
https://video-edge.example/720p60.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=160000,CODECS="mp4a.40.2",VIDEO="audio_only"
https://video-edge.example/audio_only.m3u8
"#;

    const MEDIA: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:632
#EXT-X-DISCONTINUITY-SEQUENCE:0
#EXTINF:2.000,live
https://video-edge.example/0.ts
#EXTINF:2.000,live
https://video-edge.example/1.ts
#EXTINF:2.000,1234567890
https://video-edge.example/2.ts
#EXT-X-ENDLIST
"#;

    fn base() -> Url {
        Url::parse("https://usher.example/api/channel/hls/monstercat.m3u8?token=secret").unwrap()
    }

    #[test]
    fn parses_master_variants_and_group_names() {
        let master = parse_master(MASTER, &base()).unwrap();

        assert_eq!(master.variants.len(), 3);

        let source = &master.variants[0];
        assert_eq!(source.id, "chunked");
        assert_eq!(source.bitrate_kbps, 6000);
        assert_eq!(source.codecs, "avc1.64002a,mp4a.40.2");
        assert_eq!(source.resolution, Some((1920, 1080)));
        assert_eq!(source.frame_rate, Some(60.0));
        assert_eq!(
            source.url.as_str(),
            "https://video-edge.example/chunked.m3u8"
        );

        assert_eq!(master.variants[1].id, "720p60");
        assert_eq!(master.variants[2].id, "audio_only");
        assert_eq!(master.variants[2].resolution, None);
    }

    #[test]
    fn resolves_relative_variant_urls() {
        let base = Url::parse("https://usher.example/path/master.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nvariant.m3u8\n";

        let master = parse_master(text, &base).unwrap();
        assert_eq!(
            master.variants[0].url.as_str(),
            "https://usher.example/path/variant.m3u8"
        );
    }

    #[test]
    fn empty_master_has_no_variants() {
        assert!(parse_master("#EXTM3U\n", &base()).is_err());
    }

    #[test]
    fn parses_media_segments_and_ads() {
        let media = parse_media(MEDIA, &base()).unwrap();

        assert_eq!(media.target_duration, 2.0);
        assert_eq!(media.media_sequence, 632);
        assert!(media.has_endlist);
        assert_eq!(media.segments.len(), 3);
        assert_eq!(media.segments[0].title, "live");
        assert!(!media.segments[0].is_ad);
        assert_eq!(media.segments[1].duration, 2.0);
        assert!(media.segments[2].is_ad);
        assert!(media.ends_with_ad());
        assert_eq!(
            media.segments[0].url.as_str(),
            "https://video-edge.example/0.ts"
        );
    }

    #[test]
    fn a_live_tail_is_not_an_ad_break() {
        let media = parse_media(MEDIA, &base()).unwrap();
        let mut segments = media.segments.clone();
        segments.pop();

        let media = super::MediaPlaylist { segments, ..media };
        assert!(!media.ends_with_ad());
        assert!(media.has_clean_tail());
    }

    #[test]
    fn cue_out_marks_live_titled_segments_as_ads() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-CUE-OUT:30\n#EXTINF:2.000,live\nhttps://video-edge.example/a.ts\n#EXTINF:2.000,live\nhttps://video-edge.example/b.ts\n#EXT-X-CUE-IN\n#EXTINF:2.000,live\nhttps://video-edge.example/c.ts\n";
        let media = parse_media(text, &base()).unwrap();

        assert!(media.segments[0].is_ad);
        assert!(media.segments[1].is_ad);
        assert!(!media.segments[2].is_ad);
        assert!(!media.ends_with_ad());
        assert!(media.has_clean_tail());
    }

    #[test]
    fn the_ad_predicate_matches_twitch() {
        assert!(!is_ad_title(""));
        assert!(!is_ad_title("live"));
        assert!(is_ad_title("1234567890"));
    }
}
