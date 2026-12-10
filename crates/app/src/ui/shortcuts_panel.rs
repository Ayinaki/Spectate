//! One table of the keys the app handles, and the panel that lists them.
//!
//! The panel draws this table and the README's Keys section is checked against
//! it, so a key that changes here cannot leave either one behind. Every entry
//! is a key press the shell or one of its fields actually reads.

/// Where a shortcut works, in panel order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Group {
    Playback,
    Seek,
    Chat,
    Channel,
    Window,
}

impl Group {
    pub(super) const ALL: [Group; 5] = [
        Group::Playback,
        Group::Seek,
        Group::Chat,
        Group::Channel,
        Group::Window,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Group::Playback => "Playback",
            Group::Seek => "Seek",
            Group::Chat => "Chat",
            Group::Channel => "Channel",
            Group::Window => "Window",
        }
    }
}

/// One shortcut. `keys` holds the key caps, separated by ` / `; a chord puts
/// its parts together with `+`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Shortcut {
    pub group: Group,
    pub keys: &'static str,
    pub action: &'static str,
}

impl Shortcut {
    /// The caps a row shows, in press order.
    pub(super) fn caps(&self) -> impl Iterator<Item = &'static str> {
        self.keys.split(" / ")
    }
}

pub(super) const TITLE: &str = "Keyboard shortcuts";

/// What the panel lists. The handler in `ui.rs` and each field is the authority
/// on these keys; a new one is added here in the same change.
pub(super) const SHORTCUTS: &[Shortcut] = &[
    // Playback
    Shortcut {
        group: Group::Playback,
        keys: "Space / K",
        action: "Pause or resume",
    },
    Shortcut {
        group: Group::Playback,
        keys: "Up / Down",
        action: "Volume up or down by 5",
    },
    Shortcut {
        group: Group::Playback,
        keys: "M",
        action: "Mute or unmute",
    },
    Shortcut {
        group: Group::Playback,
        keys: "Home / End",
        action: "Volume to 0 or 100, with the volume control focused",
    },
    // Seek
    Shortcut {
        group: Group::Seek,
        keys: "Left / Right",
        action: "Seek 10 seconds back or forward, on a VOD",
    },
    Shortcut {
        group: Group::Seek,
        keys: "Shift+Left / Shift+Right",
        action: "Seek 60 seconds back or forward, on a VOD",
    },
    // Chat
    Shortcut {
        group: Group::Chat,
        keys: "C",
        action: "Show or hide the chat column",
    },
    Shortcut {
        group: Group::Chat,
        keys: "Enter",
        action: "Send the message in the chat field",
    },
    Shortcut {
        group: Group::Chat,
        keys: "Esc",
        action: "Clear the chat field and leave it",
    },
    Shortcut {
        group: Group::Chat,
        keys: "Ctrl+V",
        action: "Paste into the chat field",
    },
    // Channel
    Shortcut {
        group: Group::Channel,
        keys: "Enter",
        action: "Watch the typed channel or the selected search row",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Up / Down",
        action: "Move through the search results or the followed list",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Esc",
        action: "Clear the search highlight, close the results, or leave the followed list",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Ctrl+A",
        action: "Select the whole channel field",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Ctrl+C",
        action: "Copy the selection, or the clicked chat message",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Ctrl+X",
        action: "Cut the selection",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Ctrl+V",
        action: "Paste into the channel field",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Tab",
        action: "Hand the keyboard to the followed list",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Shift+F10",
        action: "Open the followed row's menu",
    },
    Shortcut {
        group: Group::Channel,
        keys: "[ / ]",
        action: "Previous or next live followed channel",
    },
    Shortcut {
        group: Group::Channel,
        keys: "Ctrl+K / Ctrl+F",
        action: "Open the quick switcher",
    },
    // Window
    Shortcut {
        group: Group::Window,
        keys: "F1",
        action: "Show or hide this panel",
    },
    Shortcut {
        group: Group::Window,
        keys: "P",
        action: "Split the video into two panes, or close the second one",
    },
    Shortcut {
        group: Group::Window,
        keys: "F11",
        action: "Borderless fullscreen",
    },
    Shortcut {
        group: Group::Window,
        keys: "F12 / F",
        action: "Windowed fill",
    },
    Shortcut {
        group: Group::Window,
        keys: "S",
        action: "Stats panel",
    },
    Shortcut {
        group: Group::Window,
        keys: "Tab / Shift+Tab",
        action: "Move the keyboard between controls",
    },
    Shortcut {
        group: Group::Window,
        keys: "Enter / Space",
        action: "Press the control in focus",
    },
    Shortcut {
        group: Group::Window,
        keys: "Esc",
        action: "Leave fullscreen or fill, or close an open panel",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The README section the keys are checked against.
    const README_KEYS_HEADING: &str = "### Keys";
    const README: &str = include_str!("../../../../README.md");

    /// The README's Keys section as plain text, heading excluded.
    fn readme_keys_section() -> String {
        let rest = README
            .split_once(README_KEYS_HEADING)
            .map(|(_, rest)| rest)
            .unwrap_or_default();
        rest.split("\n### ").next().unwrap_or_default().to_string()
    }

    /// The words one README section carries, so a key cap has to appear as its
    /// own token instead of inside a longer word. A chord stays one token.
    fn tokens(text: &str) -> Vec<String> {
        text.split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '+' | '[' | ']')))
            .filter(|token| !token.is_empty())
            .map(|token| token.to_ascii_lowercase())
            .collect()
    }

    #[test]
    fn no_key_is_bound_twice_in_one_group() {
        for group in Group::ALL {
            let mut seen: Vec<&str> = Vec::new();
            for shortcut in SHORTCUTS.iter().filter(|shortcut| shortcut.group == group) {
                for cap in shortcut.caps() {
                    assert!(
                        !seen.iter().any(|seen| seen.eq_ignore_ascii_case(cap)),
                        "{} lists {cap} twice",
                        group.label()
                    );
                    seen.push(cap);
                }
            }
        }
    }

    #[test]
    fn every_entry_has_a_description() {
        for shortcut in SHORTCUTS {
            assert!(
                !shortcut.action.trim().is_empty(),
                "{} has no description",
                shortcut.keys
            );
            assert!(!shortcut.keys.trim().is_empty());
        }
        for group in Group::ALL {
            assert!(
                SHORTCUTS.iter().any(|shortcut| shortcut.group == group),
                "{} lists nothing",
                group.label()
            );
        }
    }

    /// A key that the panel lists has to be named in the README's Keys section,
    /// so the two cannot drift apart.
    #[test]
    fn the_readme_names_every_listed_key() {
        let section = readme_keys_section();
        assert!(!section.trim().is_empty(), "the README has no Keys section");
        let named = tokens(&section);

        for shortcut in SHORTCUTS {
            for cap in shortcut.caps() {
                assert!(
                    named.iter().any(|token| token == &cap.to_ascii_lowercase()),
                    "the README Keys section never names {cap}"
                );
            }
        }
    }

    #[test]
    fn every_cap_is_a_whole_key_name() {
        for shortcut in SHORTCUTS {
            for cap in shortcut.caps() {
                assert_eq!(cap.trim(), cap, "{} has loose spacing", shortcut.keys);
            }
        }
    }
}
