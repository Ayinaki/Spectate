//! One channel's playback state. The UI keeps the widgets; this module holds
//! the session facts and the pure break transition helpers.

use std::time::Instant;

use spectate_player::Url;
use spectate_twitch::{MasterPlaylist, MutedSegment};

use crate::ui::QualityChips;

/// A clean backup is worth opening only when there is none, or when a preview
/// still needs upgrading. Polling the original list must not restart it.
pub(crate) fn needs_clean_backup(has_clean_backup: bool, low_quality: bool) -> bool {
    !has_clean_backup || low_quality
}

/// A break end returns to the stream the viewer was watching, never to the
/// clean backup's URL or 360p preview URL.
pub(crate) fn break_return_url(normal_url: &Url, had_clean_backup: bool) -> Option<Url> {
    had_clean_backup.then(|| normal_url.clone())
}

pub(crate) fn clean_result_is_current(
    session_generation: u64,
    generation: u64,
    session_attempt: u64,
    attempt: u64,
    in_break: bool,
) -> bool {
    in_break && session_generation == generation && session_attempt == attempt
}

#[derive(Debug, Clone)]
pub(crate) struct PlaybackSession {
    pub(crate) channel: String,
    pub(crate) master: MasterPlaylist,
    /// Kept for the local proxy's master rewrite on a quality change.
    pub(crate) master_text: String,
    pub(crate) selected: String,
    pub(crate) normal_url: Url,
    /// A clean backup is playing while the normal list is in a break. The
    /// direct poller keeps watching `normal_url`, so it switches once per
    /// break and returns when the normal list is clean again.
    pub(crate) clean_backup: bool,
    /// Bumped for every clean lookup and every break end, so a slow response
    /// from an older break cannot become this break's backup.
    pub(crate) clean_attempt: u64,
    pub(crate) in_break: bool,
    pub(crate) low_quality: bool,
    pub(crate) clean_pending: bool,
    pub(crate) clean_retry_at: Option<Instant>,
    pub(crate) ad_generation: u64,
    pub(crate) ad_errors: u32,
    pub(crate) vod: bool,
    pub(crate) muted: Vec<MutedSegment>,
    /// Whether the current master came from a web viewer session. A saved web
    /// token that Twitch rejects falls back to anonymous and clears this.
    pub(crate) web_session: bool,
    /// The sorted rendition chips for the drawer, built once per session.
    pub(crate) quality_chips: QualityChips,
}

impl PlaybackSession {
    pub(crate) fn quality_chips(&self) -> std::sync::Arc<Vec<(String, String)>> {
        self.quality_chips.get(&self.master.variants)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_backup_is_not_reopened_on_every_poll() {
        let clean = Url::parse("https://video-edge.example/clean.m3u8").unwrap();

        assert!(needs_clean_backup(false, false));
        assert!(!needs_clean_backup(true, false));
        assert!(needs_clean_backup(true, true));

        let normal = Url::parse("https://video-edge.example/normal.m3u8").unwrap();
        assert_eq!(break_return_url(&normal, true), Some(normal.clone()));
        assert_eq!(break_return_url(&normal, false), None);
        assert_ne!(break_return_url(&normal, true), Some(clean));
    }

    #[test]
    fn a_late_clean_result_cannot_cross_a_break_boundary() {
        assert!(clean_result_is_current(4, 4, 2, 2, true));
        assert!(!clean_result_is_current(4, 4, 2, 1, true));
        assert!(!clean_result_is_current(4, 4, 2, 2, false));
        assert!(!clean_result_is_current(4, 5, 2, 2, true));
    }
}
