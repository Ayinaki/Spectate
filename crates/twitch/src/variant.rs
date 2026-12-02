use crate::{MasterPlaylist, Variant};

/// Prefer the saved rendition id, then the highest bitrate.
pub fn pick_variant<'a>(master: &'a MasterPlaylist, saved_id: Option<&str>) -> Option<&'a Variant> {
    if let Some(id) = saved_id
        && let Some(variant) = master.variants.iter().find(|variant| variant.id == id)
    {
        return Some(variant);
    }

    master
        .variants
        .iter()
        .max_by_key(|variant| variant.bitrate_kbps)
}

/// Match the clean playlist to the rendition already playing. The clean
/// session is a separate master, so the group id can be absent; fall back to
/// the same resolution, then the highest bitrate.
pub fn pick_matching_variant<'a>(
    master: &'a MasterPlaylist,
    wanted: &Variant,
) -> Option<&'a Variant> {
    if let Some(variant) = master
        .variants
        .iter()
        .find(|variant| variant.id == wanted.id)
    {
        return Some(variant);
    }

    if let Some(resolution) = wanted.resolution
        && let Some(variant) = master
            .variants
            .iter()
            .filter(|variant| variant.resolution == Some(resolution))
            .max_by_key(|variant| variant.bitrate_kbps)
    {
        return Some(variant);
    }

    master
        .variants
        .iter()
        .max_by_key(|variant| variant.bitrate_kbps)
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::{pick_matching_variant, pick_variant};
    use crate::{MasterPlaylist, Variant};

    fn variant(id: &str, bitrate_kbps: u32) -> Variant {
        Variant {
            id: id.to_string(),
            bitrate_kbps,
            codecs: String::new(),
            resolution: None,
            frame_rate: None,
            url: Url::parse("https://video-edge.example/variant.m3u8").unwrap(),
        }
    }

    fn sized(id: &str, bitrate_kbps: u32, resolution: (u32, u32)) -> Variant {
        Variant {
            resolution: Some(resolution),
            ..variant(id, bitrate_kbps)
        }
    }

    fn master() -> MasterPlaylist {
        MasterPlaylist {
            variants: vec![
                variant("chunked", 6000),
                variant("720p60", 3000),
                variant("480p", 1200),
            ],
        }
    }

    #[test]
    fn picks_the_saved_variant() {
        let master = master();

        assert_eq!(pick_variant(&master, Some("720p60")).unwrap().id, "720p60");
    }

    #[test]
    fn falls_back_to_the_highest_bitrate() {
        let master = master();

        assert_eq!(pick_variant(&master, None).unwrap().id, "chunked");
        assert_eq!(pick_variant(&master, Some("gone")).unwrap().id, "chunked");
    }

    #[test]
    fn a_1440p_source_is_offered_and_picked_by_default() {
        let master = MasterPlaylist {
            variants: vec![
                sized("chunked", 9000, (2560, 1440)),
                sized("1080p60", 6000, (1920, 1080)),
                sized("720p60", 3000, (1280, 720)),
            ],
        };

        let selected = pick_variant(&master, None).unwrap();
        assert_eq!(selected.id, "chunked");
        assert_eq!(selected.resolution, Some((2560, 1440)));
    }

    #[test]
    fn clean_list_matches_by_id_then_resolution() {
        let wanted = sized("720p60", 3000, (1280, 720));
        let exact = master();
        assert_eq!(pick_matching_variant(&exact, &wanted).unwrap().id, "720p60");

        let renamed = MasterPlaylist {
            variants: vec![
                sized("source", 6000, (1920, 1080)),
                sized("clean-720", 3100, (1280, 720)),
            ],
        };
        assert_eq!(
            pick_matching_variant(&renamed, &wanted).unwrap().id,
            "clean-720"
        );
    }

    #[test]
    fn clean_list_falls_back_to_its_highest_rendition() {
        let wanted = sized("720p60", 3000, (1280, 720));
        let preview = MasterPlaylist {
            variants: vec![sized("360p", 800, (640, 360))],
        };

        assert_eq!(pick_matching_variant(&preview, &wanted).unwrap().id, "360p");
    }
}
