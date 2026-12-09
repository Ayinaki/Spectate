use rand::Rng;
use url::Url;

use crate::{Error, PlaybackToken, normalize_channel, vod::normalize_video_id};

const USHER_BASE: &str = "https://usher.ttvnw.net/api/channel/hls";
const VOD_USHER_BASE: &str = "https://usher.ttvnw.net/vod";

/// Build the usher URL. `ad_free` is the `picture-by-picture` list, which
/// omits `play_session_id`.
pub fn usher_url(channel: &str, token: &PlaybackToken, ad_free: bool) -> Result<Url, Error> {
    let channel = normalize_channel(channel)?;
    let mut url = Url::parse(&format!("{USHER_BASE}/{channel}.m3u8"))?;

    {
        let mut query = url.query_pairs_mut();
        for (key, value) in [
            ("allow_source", "true"),
            ("allow_audio_only", "true"),
            ("cdm", "wv"),
            ("fast_bread", "true"),
            ("platform", "web"),
            ("player_backend", "mediaplayer"),
            ("playlist_include_framerate", "true"),
            ("reassignments_supported", "true"),
            ("supported_codecs", "av1,h265,h264"),
            ("transcode_mode", "cbr_v1"),
        ] {
            query.append_pair(key, value);
        }

        query.append_pair("p", &random_number());
        query.append_pair("token", &token.value);
        query.append_pair("sig", &token.signature);

        if !ad_free {
            query.append_pair("play_session_id", &random_session_id());
        }
    }

    Ok(url)
}

/// The VOD usher takes the video id and the web player's parameter set. The
/// framerate and codec parameters make 2K and AV1/HEVC renditions appear;
/// `type=any` covers VODs that are not plain archives.
pub fn vod_usher_url(video_id: &str, token: &PlaybackToken) -> Result<Url, Error> {
    let video_id = normalize_video_id(video_id)?;
    let mut url = Url::parse(&format!("{VOD_USHER_BASE}/{video_id}.m3u8"))?;

    {
        let mut query = url.query_pairs_mut();
        query.append_pair("allow_source", "true");
        query.append_pair("allow_audio_only", "true");
        query.append_pair("playlist_include_framerate", "true");
        query.append_pair("player", "twitchweb");
        query.append_pair("supported_codecs", "av1,h265,h264");
        query.append_pair("type", "any");
        query.append_pair("p", &random_number());
        query.append_pair("token", &token.value);
        query.append_pair("sig", &token.signature);
    }

    Ok(url)
}

fn random_number() -> String {
    rand::rng().random_range(0..10_000_000u32).to_string()
}

fn random_session_id() -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

    let mut rng = rand::rng();
    (0..32)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{usher_url, vod_usher_url};
    use crate::PlaybackToken;

    fn token() -> PlaybackToken {
        PlaybackToken {
            value: "v+al/ue=".to_string(),
            signature: "s+ig=".to_string(),
        }
    }

    fn query(url: &url::Url) -> HashMap<String, String> {
        url.query_pairs().into_owned().collect()
    }

    #[test]
    fn builds_the_normal_usher_url() {
        let url = usher_url("monstercat", &token(), false).unwrap();
        let query = query(&url);

        assert_eq!(url.path(), "/api/channel/hls/monstercat.m3u8");
        assert_eq!(query["allow_source"], "true");
        assert_eq!(query["supported_codecs"], "av1,h265,h264");
        assert_eq!(query["token"], "v+al/ue=");
        assert_eq!(query["sig"], "s+ig=");
        assert_eq!(query["play_session_id"].len(), 32);
        assert!(query["p"].parse::<u32>().is_ok());
    }

    #[test]
    fn ad_free_omits_the_session_id() {
        let url = usher_url("monstercat", &token(), true).unwrap();
        let query = query(&url);

        assert!(!query.contains_key("play_session_id"));
        assert_eq!(query["token"], "v+al/ue=");
    }

    /// A channel pasted with a leading hash plays the same list, and a name the
    /// login rules reject never becomes a URL the proxy would request.
    #[test]
    fn a_pasted_channel_keeps_its_url_and_a_bad_name_never_builds_one() {
        assert_eq!(
            usher_url("#Monstercat", &token(), false).unwrap().path(),
            "/api/channel/hls/monstercat.m3u8"
        );
        assert!(usher_url("bad name", &token(), false).is_err());
    }

    #[test]
    fn builds_the_vod_usher_url() {
        let url = vod_usher_url("2943617316", &token()).unwrap();
        let query = query(&url);

        assert_eq!(url.path(), "/vod/2943617316.m3u8");
        assert_eq!(query["allow_source"], "true");
        assert_eq!(query["allow_audio_only"], "true");
        assert_eq!(query["playlist_include_framerate"], "true");
        assert_eq!(query["player"], "twitchweb");
        assert_eq!(query["supported_codecs"], "av1,h265,h264");
        assert_eq!(query["type"], "any");
        assert_eq!(query["token"], "v+al/ue=");
        assert_eq!(query["sig"], "s+ig=");
        assert!(!query.contains_key("play_session_id"));
        assert!(query["p"].parse::<u32>().is_ok());
    }
}
