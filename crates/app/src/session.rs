//! One channel's playback state. The UI keeps the widgets; this module holds
//! the session facts, the break transitions, and the recovery ladder.

use std::time::{Duration, Instant};

use spectate_player::Url;
use spectate_twitch::{
    Error, MasterPlaylist, MediaPlaylist, MutedSegment, NormalFailure, Resolved, Variant,
    normal_failure,
};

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

/// The recovery ladder. One failed resolve must not end playback, and a
/// stream that keeps failing must not turn into a resolve loop.
#[derive(Default)]
pub(crate) struct RecoveryBackoff {
    attempt: u32,
}

impl RecoveryBackoff {
    pub(crate) fn next_delay(&mut self) -> Duration {
        const DELAYS: [u64; 5] = [1, 2, 5, 10, 30];
        let index = (self.attempt as usize).min(DELAYS.len() - 1);
        self.attempt = self.attempt.saturating_add(1);
        Duration::from_secs(DELAYS[index])
    }

    pub(crate) fn attempt(&self) -> u32 {
        self.attempt
    }

    pub(crate) fn reset(&mut self) {
        self.attempt = 0;
    }
}

/// What a recovery whose timer expired does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecoveryStep {
    /// The live session can be retried now.
    Run,
    /// A resolve is already working on the next attempt.
    Wait,
    /// The channel is still known, so the attempt goes back on the ladder.
    Retry,
    /// A VOD or a stopped session: nothing will retry.
    Retire,
}

/// A due recovery must not disappear because it cannot run on this tick. A
/// resolve in flight owns its own retry, a live session runs, and a session
/// whose channel is still known goes back on the ladder. A VOD never joins
/// the ladder, and a stopped session has nothing to play, so both retire the
/// attempt instead of leaving a retry on screen that will not happen.
pub(crate) fn recovery_step(
    resolving: bool,
    live: bool,
    vod: bool,
    channel_known: bool,
) -> RecoveryStep {
    if resolving {
        RecoveryStep::Wait
    } else if live && !vod {
        RecoveryStep::Run
    } else if vod || !channel_known {
        RecoveryStep::Retire
    } else {
        RecoveryStep::Retry
    }
}

/// The shell's recovery clock: when the next attempt is due, the ladder that
/// chose the delay, and whether the next load is an attempt that should be
/// reported once it plays. The shell keeps the player and the toast; this
/// holds the decision state.
#[derive(Default)]
pub(crate) struct Recovery {
    backoff: RecoveryBackoff,
    due_at: Option<Instant>,
    attempt: u32,
    delay: Duration,
    resume_pending: bool,
}

impl Recovery {
    /// The moment the next attempt is due, when one is scheduled.
    pub(crate) fn due_at(&self) -> Option<Instant> {
        self.due_at
    }

    pub(crate) fn has_due(&self) -> bool {
        self.due_at.is_some()
    }

    pub(crate) fn is_due(&self, now: Instant) -> bool {
        self.due_at.is_some_and(|at| now >= at)
    }

    pub(crate) fn clear_due(&mut self) {
        self.due_at = None;
    }

    pub(crate) fn reset_ladder(&mut self) {
        self.backoff.reset();
    }

    /// Drop every recovery fact. Used when playback stops for good and when a
    /// new rendition or the direct path replaces the current attempt.
    pub(crate) fn reset_all(&mut self) {
        self.backoff.reset();
        self.due_at = None;
        self.attempt = 0;
        self.delay = Duration::ZERO;
        self.resume_pending = false;
    }

    /// A new channel or a fresh session starts clean, with no queued attempt
    /// and no recovery in flight to report.
    pub(crate) fn reset_for_session(&mut self) {
        self.reset_ladder();
        self.clear_due();
        self.resume_pending = false;
    }

    /// Queue the next attempt on the ladder at `now`, returning its delay.
    pub(crate) fn schedule(&mut self, now: Instant) -> Duration {
        let delay = self.backoff.next_delay();
        self.attempt = self.backoff.attempt();
        self.delay = delay;
        self.due_at = Some(now + delay);
        delay
    }

    pub(crate) fn attempt(&self) -> u32 {
        self.attempt
    }

    pub(crate) fn delay(&self) -> Duration {
        self.delay
    }

    /// Start a recovery attempt now: it replaces any queued timer and is
    /// reported once the next file loads.
    pub(crate) fn begin_attempt(&mut self) {
        self.clear_due();
        self.resume_pending = true;
    }

    pub(crate) fn take_resume_pending(&mut self) -> bool {
        std::mem::take(&mut self.resume_pending)
    }
}

/// Facts that happened to one channel's playback session.
pub(crate) enum SessionEvent {
    /// The normal media playlist answered a poll.
    PlaylistPolled {
        generation: u64,
        result: Result<MediaPlaylist, Error>,
    },
    /// A clean-session lookup answered after an ad break started.
    CleanResolved {
        generation: u64,
        attempt: u64,
        result: Box<Result<(Resolved, bool), Error>>,
    },
    /// The local proxy stopped. The session drops it and returns to the
    /// direct source at the break state the proxy last reported.
    ProxyStopped { in_break: bool },
}

/// Effects the shell performs for a session decision. Nothing here needs a
/// window, mpv, a socket, or settings, so the transition can be tested as a
/// plain value sequence.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SessionAction {
    LoadUrl {
        url: Url,
        label: &'static str,
        paused: bool,
    },
    CloseQuality,
    ResolveClean {
        generation: u64,
        attempt: u64,
        wanted: Variant,
        preview: bool,
    },
    Recover,
    StopOffline,
    BreakStarted,
    AdBreakOver,
    CleanPreview {
        url: Url,
        variant: Variant,
        was_preview: bool,
    },
    CleanBackup {
        url: Url,
        variant: Variant,
    },
    CleanFailed,
    KeepCleanBackup,
    DropProxy,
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

    /// Apply one session fact and return the shell effects it requires.
    pub(crate) fn apply(&mut self, event: SessionEvent, now: Instant) -> Vec<SessionAction> {
        match event {
            SessionEvent::PlaylistPolled { generation, result } => {
                if self.ad_generation != generation {
                    return Vec::new();
                }
                match result {
                    Ok(media) => {
                        self.ad_errors = 0;
                        if media.ends_with_ad() {
                            self.poll_in_break(now)
                        } else {
                            self.poll_clean_tail()
                        }
                    }
                    Err(Error::Cancelled) => Vec::new(),
                    Err(err) => self.poll_failed(&err),
                }
            }
            SessionEvent::CleanResolved {
                generation,
                attempt,
                result,
            } => {
                if !clean_result_is_current(
                    self.ad_generation,
                    generation,
                    self.clean_attempt,
                    attempt,
                    self.in_break,
                ) {
                    return Vec::new();
                }
                self.clean_pending = false;
                match *result {
                    Ok((resolved, preview)) => {
                        let url = resolved.selected.url.clone();
                        let variant = resolved.selected;
                        self.clean_retry_at = None;
                        if preview {
                            let was_preview = self.low_quality;
                            self.low_quality = true;
                            self.clean_backup = true;
                            self.clean_retry_at = Some(now + Duration::from_secs(5));
                            vec![SessionAction::CleanPreview {
                                url,
                                variant,
                                was_preview,
                            }]
                        } else {
                            self.low_quality = false;
                            self.clean_backup = true;
                            vec![
                                SessionAction::CloseQuality,
                                SessionAction::CleanBackup { url, variant },
                            ]
                        }
                    }
                    Err(_) => {
                        self.clean_retry_at = Some(now + Duration::from_secs(5));
                        vec![SessionAction::CleanFailed]
                    }
                }
            }
            SessionEvent::ProxyStopped { in_break } => {
                self.in_break = in_break;
                vec![SessionAction::DropProxy]
            }
        }
    }

    fn poll_in_break(&mut self, now: Instant) -> Vec<SessionAction> {
        let mut actions = Vec::new();
        if !self.in_break {
            self.in_break = true;
            self.clean_backup = false;
            self.clean_pending = false;
            self.clean_retry_at = None;
            actions.push(SessionAction::BreakStarted);
        }

        if needs_clean_backup(self.clean_backup, self.low_quality)
            && !self.clean_pending
            && self.clean_retry_at.is_none_or(|retry| now >= retry)
            && let Some(wanted) = self
                .master
                .variants
                .iter()
                .find(|variant| variant.id == self.selected)
                .cloned()
                .or_else(|| self.master.variants.first().cloned())
        {
            let preview = self.low_quality;
            self.clean_pending = true;
            self.clean_retry_at = None;
            self.clean_attempt += 1;
            actions.push(SessionAction::ResolveClean {
                generation: self.ad_generation,
                attempt: self.clean_attempt,
                wanted,
                preview,
            });
        }
        actions
    }

    fn poll_clean_tail(&mut self) -> Vec<SessionAction> {
        if !self.in_break {
            return Vec::new();
        }
        self.in_break = false;
        self.clean_attempt += 1;
        self.clean_pending = false;
        self.clean_retry_at = None;
        self.low_quality = false;
        let had_clean_backup = self.clean_backup;
        self.clean_backup = false;
        if let Some(url) = break_return_url(&self.normal_url, had_clean_backup) {
            vec![SessionAction::LoadUrl {
                url,
                label: "Ad break over. Returning to the original stream...",
                paused: false,
            }]
        } else {
            vec![SessionAction::AdBreakOver]
        }
    }

    fn poll_failed(&mut self, err: &Error) -> Vec<SessionAction> {
        if self.in_break && !self.clean_backup && matches!(err, Error::Status(404, _)) {
            return vec![SessionAction::StopOffline];
        }
        // A clean backup has its own token, so a normal-list failure does not
        // count against the ladder that decides recovery.
        let errors = if self.clean_backup {
            self.ad_errors
        } else {
            self.ad_errors += 1;
            self.ad_errors
        };
        if normal_failure(self.clean_backup, err.is_fatal_playlist(), errors)
            == NormalFailure::Recover
        {
            vec![SessionAction::Recover]
        } else if self.clean_backup {
            vec![SessionAction::KeepCleanBackup]
        } else {
            Vec::new()
        }
    }

    /// Clear the direct-path break flags when the proxy takes the break over.
    pub(crate) fn hand_break_to_proxy(&mut self) {
        self.in_break = false;
        self.clean_backup = false;
        self.low_quality = false;
        self.clean_pending = false;
        self.clean_retry_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spectate_twitch::Segment;
    use spectate_twitch::TokenInfo;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    fn variant(id: &str, url_text: &str) -> Variant {
        Variant {
            id: id.to_string(),
            bitrate_kbps: 6000,
            codecs: "avc1".to_string(),
            resolution: Some((1280, 720)),
            frame_rate: Some(60.0),
            url: url(url_text),
        }
    }

    fn session() -> PlaybackSession {
        let variant = variant("720p60", "https://video-edge.example/normal.m3u8");
        PlaybackSession {
            channel: "chan".to_string(),
            master: MasterPlaylist {
                variants: vec![variant.clone()],
            },
            master_text: String::new(),
            selected: variant.id.clone(),
            normal_url: variant.url.clone(),
            clean_backup: false,
            clean_attempt: 0,
            in_break: false,
            low_quality: false,
            clean_pending: false,
            clean_retry_at: None,
            ad_generation: 4,
            ad_errors: 0,
            vod: false,
            muted: Vec::new(),
            web_session: false,
            quality_chips: QualityChips::default(),
        }
    }

    fn playlist(title: &str) -> MediaPlaylist {
        MediaPlaylist {
            target_duration: 2.0,
            media_sequence: 1,
            segments: vec![Segment {
                duration: 2.0,
                title: title.to_string(),
                url: url("https://video-edge.example/seg.ts"),
                is_ad: spectate_twitch::is_ad_title(title),
                init: None,
                program_date_time: None,
                discontinuity: false,
            }],
            has_endlist: false,
        }
    }

    fn resolved(url_text: &str) -> Resolved {
        let selected = variant("720p60", url_text);
        Resolved {
            channel: "chan".to_string(),
            info: TokenInfo {
                channel: "chan".to_string(),
                channel_id: Some("1".to_string()),
            },
            master: MasterPlaylist {
                variants: vec![selected.clone()],
            },
            master_text: String::new(),
            selected,
            web_session: false,
        }
    }

    fn poll(session: &mut PlaybackSession, title: &str, now: Instant) -> Vec<SessionAction> {
        session.apply(
            SessionEvent::PlaylistPolled {
                generation: session.ad_generation,
                result: Ok(playlist(title)),
            },
            now,
        )
    }

    #[test]
    fn a_clean_backup_is_not_reopened_on_every_poll() {
        let clean = url("https://video-edge.example/clean.m3u8");

        assert!(needs_clean_backup(false, false));
        assert!(!needs_clean_backup(true, false));
        assert!(needs_clean_backup(true, true));

        let normal = url("https://video-edge.example/normal.m3u8");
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

    #[test]
    fn recovery_backoff_grows_then_resets_after_a_load() {
        let mut backoff = RecoveryBackoff::default();
        let delays: Vec<u64> = (0..8).map(|_| backoff.next_delay().as_secs()).collect();

        assert_eq!(delays, vec![1, 2, 5, 10, 30, 30, 30, 30]);
        assert_eq!(backoff.attempt(), 8);
        backoff.reset();
        assert_eq!(backoff.next_delay(), Duration::from_secs(1));
    }

    #[test]
    fn a_due_recovery_is_never_dropped_silently() {
        use RecoveryStep::{Retire, Retry, Run, Wait};

        // A resolve in flight owns the next attempt.
        assert_eq!(recovery_step(true, true, false, true), Wait);
        // A live session retries now.
        assert_eq!(recovery_step(false, true, false, true), Run);
        // A session that is not live but still names a channel is rescheduled.
        assert_eq!(recovery_step(false, false, false, true), Retry);
        // A VOD has no ladder, and a stopped session has nothing to play.
        assert_eq!(recovery_step(false, false, true, true), Retire);
        assert_eq!(recovery_step(false, false, false, false), Retire);
    }

    #[test]
    fn recovery_schedules_at_the_ladder_delay() {
        let mut recovery = Recovery::default();
        let now = Instant::now();
        assert!(!recovery.has_due());
        assert_eq!(recovery.schedule(now), Duration::from_secs(1));
        assert_eq!(recovery.due_at(), Some(now + Duration::from_secs(1)));
        assert!(recovery.is_due(now + Duration::from_secs(1)));
        assert_eq!(recovery.attempt(), 1);
        assert_eq!(recovery.delay(), Duration::from_secs(1));

        recovery.begin_attempt();
        assert!(!recovery.has_due());
        assert!(recovery.take_resume_pending());
        assert!(!recovery.take_resume_pending());
    }

    #[test]
    fn a_break_resolves_a_clean_backup_and_returns_to_normal() {
        let now = Instant::now();
        let mut session = session();

        let actions = poll(&mut session, "ad", now);
        assert!(session.in_break);
        assert_eq!(
            actions,
            vec![
                SessionAction::BreakStarted,
                SessionAction::ResolveClean {
                    generation: 4,
                    attempt: 1,
                    wanted: session.master.variants[0].clone(),
                    preview: false,
                },
            ]
        );

        // The next poll does not open a second lookup while the first waits.
        assert!(poll(&mut session, "ad", now).is_empty());

        let clean_url = "https://video-edge.example/clean.m3u8";
        let actions = session.apply(
            SessionEvent::CleanResolved {
                generation: 4,
                attempt: 1,
                result: Box::new(Ok((resolved(clean_url), false))),
            },
            now,
        );
        assert_eq!(actions.len(), 2);
        assert!(matches!(actions[0], SessionAction::CloseQuality));
        assert!(matches!(
            &actions[1],
            SessionAction::CleanBackup { url, .. } if url.as_str() == clean_url
        ));
        assert!(session.clean_backup);
        assert!(!session.clean_pending);
        assert!(!session.low_quality);

        let actions = poll(&mut session, "live", now);
        assert!(!session.in_break);
        assert!(!session.clean_backup);
        assert!(matches!(
            actions.as_slice(),
            [SessionAction::LoadUrl { url, .. }] if url == &session.normal_url
        ));
    }

    #[test]
    fn a_preview_upgrades_without_reloading_the_same_preview() {
        let now = Instant::now();
        let mut session = session();

        poll(&mut session, "ad", now);
        let preview_url = "https://video-edge.example/preview.m3u8";
        let actions = session.apply(
            SessionEvent::CleanResolved {
                generation: 4,
                attempt: 1,
                result: Box::new(Ok((resolved(preview_url), true))),
            },
            now,
        );
        assert!(matches!(
            actions.as_slice(),
            [SessionAction::CleanPreview {
                was_preview: false,
                ..
            }]
        ));
        assert!(session.low_quality);
        assert!(session.clean_backup);

        // A preview that is already playing still retries the upgrade, and a
        // second preview result does not reload it.
        assert!(now + Duration::from_secs(6) > session.clean_retry_at.unwrap());
        let actions = poll(&mut session, "ad", now + Duration::from_secs(6));
        assert!(matches!(
            actions.as_slice(),
            [SessionAction::ResolveClean {
                preview: true,
                attempt: 2,
                ..
            }]
        ));
        let actions = session.apply(
            SessionEvent::CleanResolved {
                generation: 4,
                attempt: 2,
                result: Box::new(Ok((resolved(preview_url), true))),
            },
            now + Duration::from_secs(6),
        );
        assert!(matches!(
            actions.as_slice(),
            [SessionAction::CleanPreview {
                was_preview: true,
                ..
            }]
        ));
    }

    #[test]
    fn a_late_clean_result_is_ignored_by_the_session() {
        let now = Instant::now();
        let mut session = session();
        poll(&mut session, "ad", now);

        let actions = session.apply(
            SessionEvent::CleanResolved {
                generation: 4,
                attempt: 0,
                result: Box::new(Ok((
                    resolved("https://video-edge.example/stale.m3u8"),
                    false,
                ))),
            },
            now,
        );
        assert!(actions.is_empty());
        assert!(session.clean_pending);
        assert!(!session.clean_backup);
    }

    #[test]
    fn three_playlist_errors_recover_the_session() {
        let now = Instant::now();
        let mut session = session();
        for error in 1..=3 {
            let actions = session.apply(
                SessionEvent::PlaylistPolled {
                    generation: 4,
                    result: Err(Error::Twitch("failed".to_string())),
                },
                now,
            );
            assert_eq!(session.ad_errors, error);
            if error < 3 {
                assert!(actions.is_empty());
            } else {
                assert!(matches!(actions.as_slice(), [SessionAction::Recover]));
            }
        }
    }

    #[test]
    fn a_404_in_a_break_without_a_backup_stops_the_offline_channel() {
        let now = Instant::now();
        let mut session = session();
        poll(&mut session, "ad", now);
        let actions = session.apply(
            SessionEvent::PlaylistPolled {
                generation: 4,
                result: Err(Error::Status(404, "gone".to_string())),
            },
            now,
        );
        assert!(matches!(actions.as_slice(), [SessionAction::StopOffline]));
    }

    #[test]
    fn a_proxy_stop_returns_to_the_direct_break_state() {
        let mut session = session();
        let actions = session.apply(
            SessionEvent::ProxyStopped { in_break: true },
            Instant::now(),
        );
        assert!(session.in_break);
        assert!(matches!(actions.as_slice(), [SessionAction::DropProxy]));
    }
}
