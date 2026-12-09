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

/// The `#EXT-X-MAP` init section an fMP4 playlist points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitSection {
    pub url: Url,
    /// The `BYTERANGE` attribute, kept so the proxy can select those bytes.
    pub byterange: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub duration: f32,
    pub title: String,
    pub url: Url,
    pub is_ad: bool,
    /// The init section in force for this segment. MPEG-TS playlists have none.
    pub init: Option<InitSection>,
    /// `#EXT-X-PROGRAM-DATE-TIME` for this segment's start, in Unix seconds.
    pub program_date_time: Option<f64>,
    /// An `#EXT-X-DISCONTINUITY` tag before this segment.
    pub discontinuity: bool,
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

/// What a normal-list poll failure should do to the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalFailure {
    Keep,
    Recover,
}

/// A clean session has its own playback token and keeps playing while the
/// normal list fails. Without one, a fatal error or three failures in a row
/// means the session is gone.
pub fn normal_failure(clean_backup: bool, fatal: bool, errors: u32) -> NormalFailure {
    if clean_backup {
        NormalFailure::Keep
    } else if fatal || errors >= 3 {
        NormalFailure::Recover
    } else {
        NormalFailure::Keep
    }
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
    let mut target_duration: f32 = 0.0;
    let mut media_sequence = 0;
    let mut has_endlist = false;
    let mut pending: Option<(f32, String)> = None;
    let mut init: Option<InitSection> = None;
    let mut pending_start_time: Option<f64> = None;
    let mut carried_start_time: Option<f64> = None;
    let mut pending_discontinuity = false;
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
            if !target_duration.is_finite() || target_duration < 0.0 {
                return Err(Error::Playlist(format!(
                    "bad target duration: {}",
                    value.trim()
                )));
            }
        } else if let Some(value) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_sequence = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("#EXTINF:") {
            let (raw_duration, title) = value.split_once(',').unwrap_or((value, ""));
            let duration = raw_duration.trim().parse::<f32>().map_err(|_| {
                Error::Playlist(format!("bad segment duration: {}", raw_duration.trim()))
            })?;
            // `NaN` and `inf` parse as floats. Either would spread through
            // every duration the window sums, so the playlist is rejected
            // instead of carrying a segment that cannot be scheduled.
            if !duration.is_finite() || duration < 0.0 {
                return Err(Error::Playlist(format!(
                    "bad segment duration: {}",
                    raw_duration.trim()
                )));
            }
            pending = Some((duration, title.trim().to_string()));
        } else if let Some(value) = line.strip_prefix("#EXT-X-MAP:") {
            // A MAP applies to every following segment until the next one.
            init = parse_init(value, base);
        } else if let Some(value) = line.strip_prefix("#EXT-X-PROGRAM-DATE-TIME:") {
            pending_start_time = parse_program_date_time(value);
        } else if line == "#EXT-X-DISCONTINUITY" {
            pending_discontinuity = true;
            // Times do not carry across a discontinuity; the next segment
            // must be tagged if the stream wants program date time there.
            carried_start_time = None;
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

            // A tag on one segment dates it; later segments follow by their
            // durations until the next tag or discontinuity.
            let program_date_time = pending_start_time.take().or(carried_start_time);
            segments.push(Segment {
                duration,
                is_ad: in_cue_out || is_ad_title(&title),
                title,
                url,
                init: init.clone(),
                program_date_time,
                discontinuity: std::mem::take(&mut pending_discontinuity),
            });
            if let Some(start) = program_date_time {
                carried_start_time = Some(start + f64::from(duration));
            }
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
                .map(|bits| (bits / 1000).min(u64::from(u32::MAX)) as u32)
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

/// `#EXT-X-MAP:URI="init.mp4",BYTERANGE="720@0"`. An inline `data:` init is
/// not proxied, so it is treated as absent.
fn parse_init(value: &str, base: &Url) -> Option<InitSection> {
    let line = value.trim();
    if line.starts_with("data:") {
        return None;
    }

    let attrs = parse_attributes(line);
    let uri = attrs.get("URI")?;
    let url = base.join(uri).ok()?;

    Some(InitSection {
        url,
        byterange: attrs.get("BYTERANGE").cloned(),
    })
}

/// Parse an ISO 8601 `#EXT-X-PROGRAM-DATE-TIME` into Unix seconds. A `Z`
/// suffix and a missing suffix are both UTC; numeric offsets are applied.
fn parse_program_date_time(text: &str) -> Option<f64> {
    let text = text.trim();
    let (date, rest) = text.split_once('T')?;

    let mut date = date.split('-');
    let year: i64 = date.next()?.parse().ok()?;
    let month: u32 = date.next()?.parse().ok()?;
    let day: u32 = date.next()?.parse().ok()?;
    // The date arithmetic below is i64. A year past this range overflows it,
    // which is a panic in a debug build, so the tag is dropped instead.
    if !(1..=9999).contains(&year)
        || date.next().is_some()
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
    {
        return None;
    }

    let rest = rest.strip_suffix('Z').unwrap_or(rest);
    let (time, offset) = split_offset(rest).unwrap_or((rest, 0.0));

    let mut time = time.split(':');
    let hour: u32 = time.next()?.parse().ok()?;
    let minute: u32 = time.next()?.parse().ok()?;
    let seconds = time.next()?;
    if time.next().is_some() || hour > 23 || minute > 59 {
        return None;
    }

    let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    let whole: u32 = whole.parse().ok()?;
    if whole > 60 || !fraction.chars().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let fraction: f64 = if fraction.is_empty() {
        0.0
    } else {
        format!("0.{fraction}").parse().ok()?
    };

    let days = days_from_civil(year, month, day) as f64;

    Some(
        days * 86_400.0
            + f64::from(hour) * 3_600.0
            + f64::from(minute) * 60.0
            + f64::from(whole)
            + fraction
            - offset,
    )
}

/// Split a numeric zone offset such as `-05:00` into the time part and the
/// offset in seconds.
fn split_offset(text: &str) -> Option<(&str, f64)> {
    let index = text.rfind(['+', '-'])?;
    let time = text.get(..index)?;
    let zone = text.get(index..)?;
    let sign = if zone.starts_with('-') { -1.0 } else { 1.0 };
    let zone = zone.get(1..)?;
    let (hours, minutes) = zone.split_once(':').unwrap_or((zone, "0"));
    let hours: f64 = hours.parse().ok()?;
    let minutes: f64 = minutes.parse().ok()?;

    Some((time, sign * (hours * 3_600.0 + minutes * 60.0)))
}

/// Days from 1970-01-01, the standard civil calendar algorithm.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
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

    use super::{NormalFailure, is_ad_title, normal_failure, parse_master, parse_media};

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

    /// A playlist cut off after a duration must not invent a segment with no
    /// URL; the proxy would serve it and mpv would wait on a 404.
    #[test]
    fn a_playlist_cut_off_after_a_duration_has_no_segment() {
        let media = parse_media(
            "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,live\n",
            &base(),
        )
        .unwrap();

        assert!(media.segments.is_empty());
    }

    /// A URL with no `#EXTINF` before it is ignored, so a stray line cannot
    /// enter the window as a zero-length segment.
    #[test]
    fn a_url_without_a_duration_is_ignored() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\nhttps://video-edge.example/a.ts\n#EXTINF:2.000,live\nhttps://video-edge.example/b.ts\n";
        let media = parse_media(text, &base()).unwrap();

        assert_eq!(media.segments.len(), 1);
        assert_eq!(
            media.segments[0].url.as_str(),
            "https://video-edge.example/b.ts"
        );
    }

    /// A broken target duration is an error, not a zero: the proxy schedules
    /// its poll from this value, and zero would reload without pause.
    #[test]
    fn a_broken_target_duration_is_rejected() {
        assert!(parse_media("#EXTM3U\n#EXT-X-TARGETDURATION:two\n", &base()).is_err());
    }

    /// A segment URL that cannot be resolved fails the whole playlist instead
    /// of shortening the window and hiding the missing moment.
    #[test]
    fn an_unresolvable_segment_url_is_an_error() {
        assert!(
            parse_media(
                "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,live\nhttp://[\n",
                &base()
            )
            .is_err()
        );
    }

    /// A master whose only STREAM-INF has no URI after it is truncated, not an
    /// empty success; the app must ask for a fresh master instead.
    #[test]
    fn a_master_that_names_no_playable_rendition_is_an_error() {
        assert!(parse_master("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=6000000\n", &base()).is_err());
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

    #[test]
    fn a_clean_backup_keeps_playing_through_any_normal_failure() {
        assert_eq!(normal_failure(true, false, 0), NormalFailure::Keep);
        assert_eq!(normal_failure(true, true, 0), NormalFailure::Keep);
        assert_eq!(normal_failure(true, false, 3), NormalFailure::Keep);
        assert_eq!(normal_failure(true, true, 3), NormalFailure::Keep);
        assert_eq!(normal_failure(false, false, 0), NormalFailure::Keep);
        assert_eq!(normal_failure(false, false, 2), NormalFailure::Keep);
        assert_eq!(normal_failure(false, true, 0), NormalFailure::Recover);
        assert_eq!(normal_failure(false, true, 3), NormalFailure::Recover);
        assert_eq!(normal_failure(false, false, 3), NormalFailure::Recover);
    }

    #[test]
    fn parses_init_sections_and_program_date_time() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"\n#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:00.000Z\n#EXTINF:4.000,\nhttps://video-edge.example/a.m4s\n#EXTINF:4.000,\nhttps://video-edge.example/b.m4s\n";
        let media = parse_media(text, &base()).unwrap();

        assert_eq!(media.segments.len(), 2);
        let init = media.segments[0].init.as_ref().unwrap();
        assert_eq!(
            init.url.as_str(),
            "https://usher.example/api/channel/hls/init.mp4"
        );
        assert_eq!(init.byterange.as_deref(), Some("720@0"));
        assert_eq!(
            media.segments[1].init.as_ref().unwrap().url,
            init.url,
            "a map applies to every following segment"
        );
        let start = media.segments[0].program_date_time.unwrap();
        let derived = media.segments[1].program_date_time.unwrap();
        assert!(
            (derived - (start + 4.0)).abs() < 1e-6,
            "an untagged segment follows by its duration: {derived}"
        );
        assert!(!media.segments[0].discontinuity);
    }

    #[test]
    fn program_date_time_does_not_cross_a_discontinuity() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-PROGRAM-DATE-TIME:2026-11-29T10:00:00.000Z\n#EXTINF:4.000,\na.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4.000,\nb.ts\n";
        let media = parse_media(text, &base()).unwrap();

        assert!(media.segments[0].program_date_time.is_some());
        assert_eq!(media.segments[1].program_date_time, None);
        assert!(media.segments[1].discontinuity);
    }

    #[test]
    fn parses_discontinuity_before_a_segment() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\na.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:2.000,\nb.ts\n";
        let media = parse_media(text, &base()).unwrap();

        assert!(!media.segments[0].discontinuity);
        assert!(media.segments[1].discontinuity);
    }

    #[test]
    fn program_date_time_handles_offsets_and_fractions() {
        let utc = super::parse_program_date_time("2026-11-29T10:00:00.000Z").unwrap();
        assert_eq!(
            super::parse_program_date_time("2026-11-29T10:00:01Z").unwrap() - utc,
            1.0
        );
        assert_eq!(
            super::parse_program_date_time("2026-11-29T10:00:00.500Z").unwrap() - utc,
            0.5
        );
        assert_eq!(
            super::parse_program_date_time("2026-11-29T15:00:00+05:00").unwrap(),
            utc
        );
        assert_eq!(
            super::parse_program_date_time("2026-11-29T05:00:00-05:00").unwrap(),
            utc
        );
        assert_eq!(
            super::parse_program_date_time("1970-01-01T00:00:00Z"),
            Some(0.0)
        );
        assert_eq!(super::parse_program_date_time("not a date"), None);
    }

    #[test]
    fn rejects_a_segment_duration_that_is_not_finite() {
        for value in ["NaN", "inf", "-inf", "-1"] {
            let text = format!(
                "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:{value},live\nhttps://video-edge.example/a.ts\n"
            );
            assert!(
                parse_media(&text, &base()).is_err(),
                "{value} is not a playable duration"
            );
        }
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,live\nhttps://video-edge.example/a.ts\n";
        assert_eq!(parse_media(text, &base()).unwrap().segments.len(), 1);
    }

    #[test]
    fn rejects_a_target_duration_that_is_not_finite() {
        for value in ["NaN", "inf", "-2"] {
            let text = format!("#EXTM3U\n#EXT-X-TARGETDURATION:{value}\n");
            assert!(parse_media(&text, &base()).is_err(), "{value}");
        }
    }

    #[test]
    fn an_oversized_bandwidth_saturates_instead_of_wrapping() {
        let text =
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=18446744073709551615,VIDEO=\"big\"\nbig.m3u8\n";
        let master = parse_master(text, &base()).unwrap();

        assert_eq!(master.variants[0].bitrate_kbps, u32::MAX);
    }

    #[test]
    fn a_program_date_time_year_outside_the_calendar_is_dropped() {
        assert_eq!(
            super::parse_program_date_time("9223372036854775807-01-01T00:00:00Z"),
            None
        );
        assert_eq!(super::parse_program_date_time("0000-01-01T00:00:00Z"), None);
        assert!(super::parse_program_date_time("2026-11-29T10:00:00Z").is_some());
    }
}
