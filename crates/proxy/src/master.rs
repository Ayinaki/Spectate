use crate::Error;

/// The rewritten master. Its variants point at the proxy, so mpv never reads
/// an upstream URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewrittenMaster {
    pub body: String,
}

/// Rewrite a Twitch master playlist so its variants go through the proxy.
///
/// `only` keeps a single variant by its master order; `route` builds the local
/// URI for that index. `#EXT-X-MEDIA` lines and the `#EXT-X-STREAM-INF`
/// attributes are copied verbatim, so audio groups and renditions survive the
/// rewrite. `#EXT-X-I-FRAME-STREAM-INF` (trick play) is dropped: the proxy
/// does not serve iframe playlists, and passing the upstream URI through would
/// hand mpv a Twitch address. Any other tag that names a URI and is not
/// rewritten is declined, except session metadata, which is dropped: mpv must
/// never receive an upstream address.
pub fn rewrite_master(
    text: &str,
    only: Option<usize>,
    route: impl Fn(usize) -> String,
) -> Result<RewrittenMaster, Error> {
    let mut body = String::with_capacity(text.len());
    let mut index = 0;
    let mut pending = false;
    let mut kept = 0;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if line.starts_with("#EXT-X-STREAM-INF:") {
            pending = true;
            if only.is_none_or(|only| only == index) {
                body.push_str(line);
                body.push('\n');
            }
            continue;
        }

        if line.starts_with("#EXT-X-I-FRAME-STREAM-INF:") {
            continue;
        }

        if line.starts_with('#') {
            // A rendition with its own URI is a separate playlist mpv would
            // fetch upstream. Twitch's live masters are muxed, so decline
            // the rest instead of leaking an address to mpv.
            if line.starts_with("#EXT-X-MEDIA:") && line.contains("URI=") {
                return Err(Error::SeparateRendition);
            }
            // Every other tag that names a URI would hand mpv an upstream
            // address too. Session metadata carries no media, so it is the
            // one such tag that can be dropped; the rest are declined.
            if line.contains("URI=") {
                if line.starts_with("#EXT-X-SESSION-DATA:") {
                    continue;
                }
                let tag = line.split(':').next().unwrap_or(line);
                return Err(Error::UnproxiedTag(tag.to_string()));
            }
            body.push_str(line);
            body.push('\n');
            continue;
        }

        if !pending {
            // An orphan URI has no variant to rewrite it for.
            continue;
        }
        pending = false;

        if only.is_none_or(|only| only == index) {
            body.push_str(&route(index));
            body.push('\n');
            kept += 1;
        }
        index += 1;
    }

    if kept == 0 {
        return Err(Error::NoVariants);
    }

    Ok(RewrittenMaster { body })
}

#[cfg(test)]
mod tests {
    use super::rewrite_master;

    const MASTER: &str = include_str!("../tests/fixtures/master.m3u8");

    #[test]
    fn rewrites_every_variant_and_keeps_the_media_lines() {
        let rewritten =
            rewrite_master(MASTER, None, |index| format!("/t/v/{index}/live.m3u8")).unwrap();

        assert_eq!(rewritten.body.matches("#EXT-X-STREAM-INF:").count(), 3);
        assert!(rewritten.body.contains("/t/v/0/live.m3u8"));
        assert!(rewritten.body.contains("/t/v/1/live.m3u8"));
        assert!(rewritten.body.contains("/t/v/2/live.m3u8"));

        for line in MASTER
            .lines()
            .filter(|line| line.starts_with("#EXT-X-MEDIA:"))
        {
            assert!(
                rewritten.body.contains(line),
                "the audio group line must survive: {line}"
            );
        }

        assert!(
            rewritten
                .body
                .contains("#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,CODECS=\"avc1.64002a,mp4a.40.2\",VIDEO=\"chunked\",FRAME-RATE=60.000")
        );
        assert!(!rewritten.body.contains("https://"));
        assert!(!rewritten.body.contains("video-weaver"));
    }

    #[test]
    fn keeps_one_selected_rendition() {
        let rewritten =
            rewrite_master(MASTER, Some(1), |index| format!("/t/v/{index}/live.m3u8")).unwrap();

        assert_eq!(rewritten.body.matches("#EXT-X-STREAM-INF:").count(), 1);
        assert!(rewritten.body.contains("RESOLUTION=1280x720"));
        assert!(rewritten.body.contains("/t/v/1/live.m3u8"));
        assert!(!rewritten.body.contains("/t/v/0/live.m3u8"));
        assert!(!rewritten.body.contains("/t/v/2/live.m3u8"));
    }

    #[test]
    fn a_selected_index_outside_the_master_is_an_error() {
        assert!(
            rewrite_master(MASTER, Some(9), |index| format!("/t/v/{index}/live.m3u8")).is_err()
        );
    }

    #[test]
    fn declines_a_separate_rendition_uri() {
        let text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"audio\",URI=\"https://video-edge.test/audio.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=2000,AUDIO=\"a\"\nhttps://video-edge.test/v.m3u8\n";

        assert!(matches!(
            rewrite_master(text, None, |_| "/t/v/0/live.m3u8".to_string()),
            Err(crate::Error::SeparateRendition)
        ));
    }

    #[test]
    fn drops_session_metadata_that_names_a_uri() {
        let text = "#EXTM3U\n#EXT-X-SESSION-DATA:DATA-ID=\"com.example\",URI=\"https://video-edge.test/meta.json\"\n#EXT-X-STREAM-INF:BANDWIDTH=2000\nhttps://video-edge.test/v.m3u8\n";
        let rewritten = rewrite_master(text, None, |_| "/t/v/0/live.m3u8".to_string()).unwrap();

        assert!(!rewritten.body.contains("SESSION-DATA"));
        assert!(!rewritten.body.contains("https://"));
        assert!(!rewritten.body.contains("video-edge"));
        assert!(rewritten.body.contains("/t/v/0/live.m3u8"));
    }

    #[test]
    fn declines_a_session_key_that_names_a_uri() {
        let text = "#EXTM3U\n#EXT-X-SESSION-KEY:METHOD=AES-128,URI=\"https://video-edge.test/key\"\n#EXT-X-STREAM-INF:BANDWIDTH=2000\nhttps://video-edge.test/v.m3u8\n";

        match rewrite_master(text, None, |_| "/t/v/0/live.m3u8".to_string()) {
            Err(crate::Error::UnproxiedTag(tag)) => assert_eq!(tag, "#EXT-X-SESSION-KEY"),
            other => panic!("expected the session key to be declined, got {other:?}"),
        }
    }

    #[test]
    fn declines_a_key_that_names_a_uri() {
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://video-edge.test/key\"\n#EXT-X-STREAM-INF:BANDWIDTH=2000\nhttps://video-edge.test/v.m3u8\n";

        match rewrite_master(text, None, |_| "/t/v/0/live.m3u8".to_string()) {
            Err(crate::Error::UnproxiedTag(tag)) => assert_eq!(tag, "#EXT-X-KEY"),
            other => panic!("expected the key to be declined, got {other:?}"),
        }
    }

    #[test]
    fn drops_iframe_variants() {
        let text = "#EXTM3U\n#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1000,URI=\"https://video-edge.test/iframes.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=2000\nhttps://video-edge.test/v.m3u8\n";
        let rewritten = rewrite_master(text, None, |_| "/t/v/0/live.m3u8".to_string()).unwrap();

        assert!(!rewritten.body.contains("iframes"));
        assert!(rewritten.body.contains("#EXT-X-STREAM-INF:BANDWIDTH=2000"));
        assert!(rewritten.body.contains("/t/v/0/live.m3u8"));
        assert!(!rewritten.body.contains("https://"));
    }
}
