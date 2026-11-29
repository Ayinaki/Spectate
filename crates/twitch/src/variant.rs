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

#[cfg(test)]
mod tests {
    use url::Url;

    use super::pick_variant;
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
}
