//! The first-launch tour: four short steps over the core loop, with Skip on
//! every step. The app owns the overlay; this file owns the wording and the
//! step movement.

pub struct Step {
    pub title: &'static str,
    pub body: &'static str,
}

pub const STEPS: [Step; 4] = [
    Step {
        title: "Pick a channel",
        body: "Type a Twitch channel name in the top bar and press Enter or Watch. \
        Followed channels and channels you watched before sit in the left sidebar.",
    },
    Step {
        title: "Control playback",
        body: "The player bar holds pause, volume, and the live controls. \
        The channel bar's quality menu picks a rendition. F11 gives fullscreen and F12 fills the window.",
    },
    Step {
        title: "Chat and emotes",
        body: "Chat sits in the right column with Twitch and 7TV emotes. \
        Type : or press the Emotes button to open the emote picker. F1 lists every shortcut.",
    },
    Step {
        title: "Make it yours",
        body: "The account button opens Settings for playback, chat, and shortcuts. \
        The Profiles tab shows your watch activity and the streamers you watch most.",
    },
];

pub const LAST: usize = STEPS.len() - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Next,
    Back,
    Skip,
    Other,
}

/// Map a key name to the tour's action. Enter, Right, and Space move forward,
/// Left moves back, and Escape skips the tour.
pub fn on_key(key: &str) -> Key {
    match key.to_ascii_lowercase().as_str() {
        "enter" | "right" | "space" => Key::Next,
        "left" => Key::Back,
        "escape" => Key::Skip,
        _ => Key::Other,
    }
}

/// The step after `step`, or None when `step` is the last one (Finish).
pub fn next_step(step: usize) -> Option<usize> {
    (step < LAST).then_some(step + 1)
}

/// The step before `step`, stopping at the first step.
pub fn back_step(step: usize) -> usize {
    step.saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tour_has_four_written_steps_without_em_dashes() {
        assert_eq!(STEPS.len(), 4);
        for step in STEPS {
            assert!(!step.title.trim().is_empty());
            assert!(!step.body.trim().is_empty());
            assert!(!step.title.contains('\u{2014}'));
            assert!(!step.body.contains('\u{2014}'));
        }
    }

    #[test]
    fn the_last_step_finishes_instead_of_moving_on() {
        assert_eq!(next_step(0), Some(1));
        assert_eq!(next_step(LAST - 1), Some(LAST));
        assert_eq!(next_step(LAST), None);
    }

    #[test]
    fn back_stops_at_the_first_step() {
        assert_eq!(back_step(0), 0);
        assert_eq!(back_step(2), 1);
        assert_eq!(back_step(LAST), LAST - 1);
    }

    #[test]
    fn keys_map_to_next_back_skip_or_nothing() {
        for key in ["Enter", "right", "SPACE"] {
            assert_eq!(on_key(key), Key::Next, "{key}");
        }
        assert_eq!(on_key("Left"), Key::Back);
        assert_eq!(on_key("Escape"), Key::Skip);
        assert_eq!(on_key("a"), Key::Other);
    }
}
