//! Per-channel audio precedence.
//!
//! A channel can save its own volume and mute state. Those choices override
//! the global audio state when its video starts; a channel without a saved
//! preference falls back to the global state.

use spectate_store::{ChannelPrefs, MAX_VOLUME};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedAudio {
    /// The value sent to mpv. It is zero while muted.
    pub volume: f32,
    pub muted: bool,
    /// A positive volume to restore when mute is turned off.
    pub last_volume: f32,
}

/// Resolve the audio state for a channel.
///
/// A finite channel volume in `0..=100` overrides the global volume, and an
/// explicit channel mute overrides the global mute. Invalid values are ignored
/// rather than poisoning playback, and the result never contains NaN.
pub fn resolve_audio(
    global_volume: f32,
    global_muted: bool,
    global_last_volume: f32,
    channel_prefs: Option<ChannelPrefs>,
) -> ResolvedAudio {
    let global_volume = sane_volume(global_volume).unwrap_or(MAX_VOLUME);
    let channel_volume = channel_prefs
        .as_ref()
        .and_then(|prefs| sane_volume(prefs.volume?));
    let volume = channel_volume.unwrap_or(global_volume);
    let muted = channel_prefs
        .as_ref()
        .and_then(|prefs| prefs.muted)
        .unwrap_or(global_muted)
        || volume <= 0.0;

    let last_volume = channel_volume
        .and_then(positive_volume)
        .or_else(|| positive_volume(global_last_volume))
        .or_else(|| positive_volume(global_volume))
        .or_else(|| positive_volume(volume))
        .unwrap_or(1.0);

    ResolvedAudio {
        volume: if muted { 0.0 } else { volume },
        muted,
        last_volume,
    }
}

fn sane_volume(volume: f32) -> Option<f32> {
    (volume.is_finite() && (0.0..=MAX_VOLUME).contains(&volume)).then_some(volume)
}

fn positive_volume(volume: f32) -> Option<f32> {
    (volume.is_finite() && volume > 0.0).then_some(volume.clamp(1.0, MAX_VOLUME))
}

#[cfg(test)]
mod tests {
    use super::{ChannelPrefs, resolve_audio};

    fn prefs(volume: Option<f32>, muted: Option<bool>) -> ChannelPrefs {
        ChannelPrefs {
            quality: None,
            volume,
            muted,
            ..ChannelPrefs::default()
        }
    }

    #[test]
    fn a_channel_volume_overrides_the_global_volume() {
        let resolved = resolve_audio(35.0, false, 35.0, Some(prefs(Some(70.0), None)));

        assert_eq!(resolved.volume, 70.0);
        assert!(!resolved.muted);
        assert_eq!(resolved.last_volume, 70.0);
    }

    #[test]
    fn channel_mute_overrides_the_global_mute_both_ways() {
        let muted = resolve_audio(65.0, false, 65.0, Some(prefs(Some(50.0), Some(true))));
        assert_eq!(muted.volume, 0.0);
        assert!(muted.muted);
        assert_eq!(muted.last_volume, 50.0);

        let unmuted = resolve_audio(65.0, true, 65.0, Some(prefs(Some(50.0), Some(false))));
        assert_eq!(unmuted.volume, 50.0);
        assert!(!unmuted.muted);
        assert_eq!(unmuted.last_volume, 50.0);
    }

    #[test]
    fn volume_zero_mutes_and_keeps_a_positive_last_volume() {
        let resolved = resolve_audio(40.0, false, 40.0, Some(prefs(Some(0.0), None)));

        assert_eq!(resolved.volume, 0.0);
        assert!(resolved.muted);
        assert_eq!(resolved.last_volume, 40.0);
    }

    #[test]
    fn absent_channel_prefs_use_the_global_values() {
        let resolved = resolve_audio(45.0, false, 45.0, None);
        assert_eq!(resolved.volume, 45.0);
        assert!(!resolved.muted);
        assert_eq!(resolved.last_volume, 45.0);

        let muted = resolve_audio(45.0, true, 45.0, Some(ChannelPrefs::default()));
        assert_eq!(muted.volume, 0.0);
        assert!(muted.muted);
        assert_eq!(muted.last_volume, 45.0);
    }

    #[test]
    fn corrupt_values_fall_back_and_never_return_nan() {
        let resolved = resolve_audio(
            f32::NAN,
            false,
            f32::INFINITY,
            Some(prefs(Some(f32::NAN), Some(false))),
        );
        assert_eq!(resolved.volume, 100.0);
        assert!(!resolved.muted);
        assert_eq!(resolved.last_volume, 100.0);

        let resolved = resolve_audio(-10.0, false, -5.0, Some(prefs(Some(150.0), None)));
        assert_eq!(resolved.volume, 100.0);
        assert!(!resolved.muted);
        assert_eq!(resolved.last_volume, 100.0);

        assert!(!resolved.volume.is_nan());
        assert!(!resolved.last_volume.is_nan());
    }

    #[test]
    fn muting_preserves_the_last_positive_volume() {
        let resolved = resolve_audio(70.0, false, 0.0, Some(prefs(Some(0.0), Some(true))));

        assert_eq!(resolved.volume, 0.0);
        assert!(resolved.muted);
        assert_eq!(resolved.last_volume, 70.0);
    }
}
