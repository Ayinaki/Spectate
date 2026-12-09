//! What happens to the remembered channel when Spectate starts.
//!
//! The last watched channel is kept in the settings file. At launch the app
//! looks it up once, without blocking the window, and does one of three
//! things: it opens the channel when the stream is live, it says the channel
//! is offline and leaves the channel field ready, or it drops the name when
//! no channel by that name exists.

use spectate_twitch::{StreamMetadata, normalize_channel};

/// The answer to the one launch lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchCheck {
    /// The channel is live, so it opens and plays.
    Live,
    /// The channel exists but has no stream up.
    Offline,
    /// Twitch has no channel by that name.
    Missing,
    /// The lookup did not answer, so nothing changes.
    Unknown,
}

/// The channel to look up at launch, or None when there is nothing to open:
/// the setting is off, or no usable name was stored.
pub fn launch_channel(stored: &str, enabled: bool) -> Option<String> {
    if !enabled {
        return None;
    }

    normalize_channel(stored).ok()
}

/// Read the lookup result. A channel that no longer exists is Missing, a live
/// stream is Live, and an existing channel without a stream is Offline.
pub fn launch_check(metadata: Option<&StreamMetadata>) -> LaunchCheck {
    let Some(metadata) = metadata else {
        return LaunchCheck::Unknown;
    };

    if !metadata.exists {
        LaunchCheck::Missing
    } else if metadata.live {
        LaunchCheck::Live
    } else {
        LaunchCheck::Offline
    }
}

/// The line shown when the remembered channel has no stream up.
pub fn offline_status(channel: &str) -> String {
    format!("{channel} is offline.")
}

/// The line shown once when the remembered channel no longer exists.
pub fn missing_status(channel: &str) -> String {
    format!("{channel} no longer exists on Twitch.")
}

#[cfg(test)]
mod tests {
    use super::{LaunchCheck, launch_channel, launch_check, missing_status, offline_status};
    use spectate_twitch::StreamMetadata;

    fn metadata(channel: &str, exists: bool, live: bool) -> StreamMetadata {
        StreamMetadata {
            channel: channel.to_string(),
            display_name: exists.then(|| channel.to_string()),
            exists,
            live,
            title: live.then(|| "Title".to_string()),
            game: live.then(|| "Just Chatting".to_string()),
            viewers: live.then_some(100),
            started_at: live.then_some(1_796_500_347),
        }
    }

    #[test]
    fn a_live_channel_is_opened() {
        let live = metadata("tarik", true, true);

        assert_eq!(launch_check(Some(&live)), LaunchCheck::Live);
    }

    #[test]
    fn an_offline_channel_is_reported_and_nothing_is_retried() {
        let offline = metadata("tarik", true, false);

        assert_eq!(launch_check(Some(&offline)), LaunchCheck::Offline);
    }

    #[test]
    fn a_channel_that_no_longer_exists_is_missing() {
        let gone = metadata("nobodyhere", false, false);

        assert_eq!(launch_check(Some(&gone)), LaunchCheck::Missing);
    }

    #[test]
    fn a_failed_lookup_changes_nothing() {
        assert_eq!(launch_check(None), LaunchCheck::Unknown);
    }

    #[test]
    fn the_setting_off_opens_nothing() {
        assert_eq!(launch_channel("tarik", false), None);
    }

    #[test]
    fn an_empty_stored_name_opens_nothing() {
        assert_eq!(launch_channel("", true), None);
        assert_eq!(launch_channel("   ", true), None);
        assert_eq!(launch_channel("#", true), None);
    }

    #[test]
    fn a_stored_name_opens_as_the_login() {
        assert_eq!(launch_channel("  #TARIK ", true).as_deref(), Some("tarik"));
    }

    #[test]
    fn a_missing_channel_is_reported_once() {
        let mut stored = "nobodyhere".to_string();
        let gone = metadata("nobodyhere", false, false);

        assert_eq!(launch_check(Some(&gone)), LaunchCheck::Missing);

        // The handler clears the remembered name, so the next launch has
        // nothing to look up and says nothing.
        stored.clear();
        assert_eq!(launch_channel(&stored, true), None);
    }

    #[test]
    fn the_status_lines_name_the_channel_and_are_calm() {
        for line in [offline_status("tarik"), missing_status("tarik")] {
            assert!(line.contains("tarik"), "{line}");
            assert!(!line.contains('!'), "{line}");
            assert!(line.ends_with('.'), "{line}");
        }
    }
}
