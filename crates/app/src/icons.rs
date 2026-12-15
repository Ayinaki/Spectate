use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

pub const CLOSE: &str = "icons/xmark.svg";
/// Window-control glyphs: a 10px figure in a 14px box, authored for the Windows
/// buttons rather than as scaled-down 24px icons. `window_control` owns the why.
pub const CAPTION_SIZE: f32 = 14.0;
pub const CAPTION_MINIMIZE: &str = "icons/caption-minimize.svg";
pub const CAPTION_MAXIMIZE: &str = "icons/caption-maximize.svg";
pub const CAPTION_RESTORE: &str = "icons/caption-restore.svg";
pub const CAPTION_CLOSE: &str = "icons/caption-close.svg";
pub const SIDEBAR_COLLAPSE: &str = "icons/sidebar-collapse.svg";
pub const SIDEBAR_EXPAND: &str = "icons/sidebar-expand.svg";
pub const SOUND_OFF: &str = "icons/sound-off.svg";
pub const SOUND_MIN: &str = "icons/sound-min.svg";
pub const SOUND_LOW: &str = "icons/sound-low.svg";
pub const SOUND_HIGH: &str = "icons/sound-high.svg";
pub const PLAY: &str = "icons/play.svg";
pub const PAUSE: &str = "icons/pause.svg";
pub const REWIND: &str = "icons/rewind.svg";
pub const FORWARD: &str = "icons/forward.svg";
pub const EXPAND: &str = "icons/expand.svg";
pub const COLLAPSE: &str = "icons/collapse.svg";
pub const FILL: &str = "icons/maximize.svg";
pub const STAR: &str = "icons/star.svg";
pub const ARROW_DOWN: &str = "icons/arrow-down.svg";
pub const EMOTE: &str = "icons/emote.svg";
pub const PICKER_RECENT: &str = "icons/picker-recent.svg";
pub const PICKER_7TV: &str = "icons/picker-7tv.svg";
pub const PICKER_7TV_GLOBAL: &str = "icons/picker-7tv-global.svg";
pub const PICKER_TWITCH: &str = "icons/picker-twitch.svg";
pub const PICKER_SUB: &str = "icons/picker-sub.svg";
pub const PICKER_FFZ: &str = "icons/picker-ffz.svg";
pub const PICKER_BTTV: &str = "icons/picker-bttv.svg";

const ICONS: &[(&str, &[u8])] = &[
    (CLOSE, include_bytes!("../../../assets/icons/xmark.svg")),
    (
        CAPTION_MINIMIZE,
        include_bytes!("../../../assets/icons/caption-minimize.svg"),
    ),
    (
        CAPTION_MAXIMIZE,
        include_bytes!("../../../assets/icons/caption-maximize.svg"),
    ),
    (
        CAPTION_RESTORE,
        include_bytes!("../../../assets/icons/caption-restore.svg"),
    ),
    (
        CAPTION_CLOSE,
        include_bytes!("../../../assets/icons/caption-close.svg"),
    ),
    (
        SIDEBAR_COLLAPSE,
        include_bytes!("../../../assets/icons/sidebar-collapse.svg"),
    ),
    (
        SIDEBAR_EXPAND,
        include_bytes!("../../../assets/icons/sidebar-expand.svg"),
    ),
    (
        SOUND_OFF,
        include_bytes!("../../../assets/icons/sound-off.svg"),
    ),
    (
        SOUND_MIN,
        include_bytes!("../../../assets/icons/sound-min.svg"),
    ),
    (
        SOUND_LOW,
        include_bytes!("../../../assets/icons/sound-low.svg"),
    ),
    (
        SOUND_HIGH,
        include_bytes!("../../../assets/icons/sound-high.svg"),
    ),
    (PLAY, include_bytes!("../../../assets/icons/play.svg")),
    (PAUSE, include_bytes!("../../../assets/icons/pause.svg")),
    (REWIND, include_bytes!("../../../assets/icons/rewind.svg")),
    (FORWARD, include_bytes!("../../../assets/icons/forward.svg")),
    (EXPAND, include_bytes!("../../../assets/icons/expand.svg")),
    (
        COLLAPSE,
        include_bytes!("../../../assets/icons/collapse.svg"),
    ),
    (FILL, include_bytes!("../../../assets/icons/maximize.svg")),
    (STAR, include_bytes!("../../../assets/icons/star.svg")),
    (
        ARROW_DOWN,
        include_bytes!("../../../assets/icons/arrow-down.svg"),
    ),
    (EMOTE, include_bytes!("../../../assets/icons/emote.svg")),
    (
        PICKER_RECENT,
        include_bytes!("../../../assets/icons/picker-recent.svg"),
    ),
    (
        PICKER_7TV,
        include_bytes!("../../../assets/icons/picker-7tv.svg"),
    ),
    (
        PICKER_7TV_GLOBAL,
        include_bytes!("../../../assets/icons/picker-7tv-global.svg"),
    ),
    (
        PICKER_TWITCH,
        include_bytes!("../../../assets/icons/picker-twitch.svg"),
    ),
    (
        PICKER_SUB,
        include_bytes!("../../../assets/icons/picker-sub.svg"),
    ),
    (
        PICKER_FFZ,
        include_bytes!("../../../assets/icons/picker-ffz.svg"),
    ),
    (
        PICKER_BTTV,
        include_bytes!("../../../assets/icons/picker-bttv.svg"),
    ),
];

/// The icon set is small and fixed, so embedding it avoids a runtime asset
/// directory while GPUI still rasterizes each SVG at its painted size.
pub struct IconAssets;

impl AssetSource for IconAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find_map(|(candidate, bytes)| (*candidate == path).then_some(Cow::Borrowed(*bytes))))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_embedded() {
        for (path, bytes) in ICONS {
            assert!(bytes.starts_with(b"<svg"), "{path} is not an embedded SVG");
        }
        assert!(IconAssets.load(CLOSE).unwrap().is_some());
    }

    #[test]
    fn unknown_assets_are_missing() {
        assert!(IconAssets.load("icons/not-an-icon.svg").unwrap().is_none());
    }
}
