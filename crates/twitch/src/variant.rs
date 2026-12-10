use crate::{MasterPlaylist, Variant};

/// Prefer the saved rendition id, then the nearest height it names, then the
/// highest bitrate. A channel that changed resolution keeps a usable picture
/// instead of failing on an id Twitch no longer offers.
pub fn pick_variant<'a>(master: &'a MasterPlaylist, saved_id: Option<&str>) -> Option<&'a Variant> {
    if let Some(id) = saved_id
        && let Some(variant) = master.variants.iter().find(|variant| variant.id == id)
    {
        return Some(variant);
    }

    if let Some(height) = saved_id.and_then(rendition_height)
        && let Some(variant) = master
            .variants
            .iter()
            .filter_map(|variant| {
                let (_, variant_height) = variant.resolution?;
                Some((variant_height.abs_diff(height), variant_height, variant))
            })
            .min_by_key(|(distance, variant_height, _)| (*distance, *variant_height))
            .map(|(_, _, variant)| variant)
    {
        return Some(variant);
    }

    master
        .variants
        .iter()
        .max_by_key(|variant| variant.bitrate_kbps)
}

/// The height a Twitch rendition id names, such as 720 for `720p60`. Source and
/// audio ids name none.
fn rendition_height(id: &str) -> Option<u32> {
    let (height, _) = id.split_once('p')?;
    if height.is_empty() || !height.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    height.parse().ok()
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

    /// A stream that dropped to a lower source must start on the nearest
    /// rendition it still offers, not on an unrelated one.
    #[test]
    fn a_missing_rendition_falls_back_to_the_nearest_height() {
        let master = MasterPlaylist {
            variants: vec![
                sized("1080p60", 6000, (1920, 1080)),
                sized("480p", 1200, (854, 480)),
            ],
        };

        assert_eq!(pick_variant(&master, Some("720p60")).unwrap().id, "480p");
        assert_eq!(
            pick_variant(&master, Some("1440p60")).unwrap().id,
            "1080p60"
        );
    }

    #[test]
    fn an_equal_distance_prefers_the_lower_height() {
        let master = MasterPlaylist {
            variants: vec![
                sized("1080p60", 6000, (1920, 1080)),
                sized("360p", 800, (640, 360)),
            ],
        };

        assert_eq!(pick_variant(&master, Some("720p")).unwrap().id, "360p");
    }

    #[test]
    fn an_id_without_a_height_falls_back_to_the_highest_bitrate() {
        let master = MasterPlaylist {
            variants: vec![
                sized("1080p60", 6000, (1920, 1080)),
                sized("480p", 1200, (854, 480)),
            ],
        };

        assert_eq!(
            pick_variant(&master, Some("chunked")).unwrap().id,
            "1080p60"
        );
        assert_eq!(
            pick_variant(&master, Some("audio_only")).unwrap().id,
            "1080p60"
        );
    }

    #[test]
    fn a_master_without_resolutions_falls_back_to_the_highest_bitrate() {
        let master = master();

        assert_eq!(
            pick_variant(&master, Some("1080p60")).unwrap().id,
            "chunked"
        );
    }

    #[test]
    fn an_exact_id_still_wins_over_a_closer_height() {
        let master = MasterPlaylist {
            variants: vec![
                sized("720p60", 3000, (1280, 720)),
                sized("720p", 2900, (1280, 720)),
            ],
        };

        assert_eq!(pick_variant(&master, Some("720p")).unwrap().id, "720p");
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

    /// Audio only is a rendition the viewer picked, not the lowest bitrate. A
    /// reload must keep it instead of jumping back to the source stream.
    #[test]
    fn a_saved_audio_only_rendition_survives_a_reload() {
        let master = MasterPlaylist {
            variants: vec![variant("chunked", 6000), variant("audio_only", 160)],
        };

        assert_eq!(
            pick_variant(&master, Some("audio_only")).unwrap().id,
            "audio_only"
        );
    }

    /// Two clean renditions at the wanted resolution mean the higher bitrate
    /// is the upgrade; the lower one is the preview.
    #[test]
    fn a_clean_session_at_the_same_resolution_picks_the_higher_bitrate() {
        let wanted = sized("720p60", 3000, (1280, 720));
        let clean = MasterPlaylist {
            variants: vec![
                sized("clean-low", 2900, (1280, 720)),
                sized("clean-high", 3100, (1280, 720)),
            ],
        };

        assert_eq!(
            pick_matching_variant(&clean, &wanted).unwrap().id,
            "clean-high"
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
