//! The viewer's own chords, resolved over the one shortcut table.
//!
//! `shortcuts_panel::SHORTCUTS` names every key the shell draws, its shipped
//! chord, and the action a row may be rebound to. This module reads that table:
//! it resolves a binding (the stored chord, else the table's shipped one),
//! checks a new chord before it is stored, and keeps a loaded settings file
//! sane. The F1 panel, the Keys settings section, and the shell's key handler
//! all read the same resolved lists, so no surface keeps its own copy.
//!
//! A chord is one key with optional Ctrl, Shift, and Alt. Field editing keys
//! are not rebindable: the channel field and the chat field own those, and a
//! key that has to type a character there cannot also be a shell shortcut.

use std::collections::BTreeMap;

use spectate_store::Settings;

use super::shortcuts_panel::SHORTCUTS;
use crate::shortcuts::{ChannelStep, PanelAction, TransportAction};

/// The actions the viewer may rebind. Every one is a shell action the table
/// lists; the field and window keys stay fixed.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Action {
    Pause,
    Mute,
    VolumeUp,
    VolumeDown,
    Chat,
    Stats,
    Fullscreen,
    Fill,
    MiniPlayer,
    Split,
    Switcher,
    PrevChannel,
    NextChannel,
    PersonCard,
    SearchChat,
    ChannelSearch,
}

impl Action {
    pub(super) const ALL: [Action; 16] = [
        Action::Pause,
        Action::Mute,
        Action::VolumeUp,
        Action::VolumeDown,
        Action::Chat,
        Action::Stats,
        Action::Fullscreen,
        Action::Fill,
        Action::MiniPlayer,
        Action::Split,
        Action::Switcher,
        Action::PrevChannel,
        Action::NextChannel,
        Action::PersonCard,
        Action::SearchChat,
        Action::ChannelSearch,
    ];

    /// The stored name. It is the settings key, so it never changes.
    pub(super) fn id(self) -> &'static str {
        match self {
            Action::Pause => "pause",
            Action::Mute => "mute",
            Action::VolumeUp => "volume-up",
            Action::VolumeDown => "volume-down",
            Action::Chat => "chat",
            Action::Stats => "stats",
            Action::Fullscreen => "fullscreen",
            Action::Fill => "fill",
            Action::MiniPlayer => "mini-player",
            Action::Split => "split",
            Action::Switcher => "switcher",
            Action::PrevChannel => "previous-channel",
            Action::NextChannel => "next-channel",
            Action::PersonCard => "person-card",
            Action::SearchChat => "search-chat",
            Action::ChannelSearch => "channel-search",
        }
    }

    /// The table row this action rides. A blank row would be a broken table.
    fn row(self) -> &'static super::shortcuts_panel::Shortcut {
        SHORTCUTS
            .iter()
            .find(|shortcut| shortcut.bind == Some(self))
            .expect("every rebindable action has a row")
    }

    /// The action's label, taken from the same table row the F1 panel draws.
    pub(super) fn label(self) -> &'static str {
        self.row().action
    }

    /// Whether the shell reads this action while a text field has focus. These
    /// four are answered before the field check, so a bare key bound to one
    /// would also fire while the viewer types in chat.
    fn reads_in_text_fields(self) -> bool {
        matches!(
            self,
            Action::Switcher | Action::Fullscreen | Action::Fill | Action::ChannelSearch
        )
    }
}

/// One chord, with its modifiers.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Chord {
    ctrl: bool,
    shift: bool,
    alt: bool,
    /// Lowercase for named keys, the character itself otherwise.
    key: String,
}

impl Chord {
    /// Read a chord like `Ctrl+K`, `Space`, or `[`. A list joined by ` / ` is
    /// not a chord; the caller splits a row's caps first.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 24 || text.chars().any(char::is_control) {
            return None;
        }
        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        let mut parts = text.split('+');
        let key = parts.next_back()?.trim();
        for part in parts {
            match part.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "shift" => shift = true,
                "alt" => alt = true,
                _ => return None,
            }
        }
        let key = normal_key(key)?;
        Some(Self {
            ctrl,
            shift,
            alt,
            key,
        })
    }

    /// The chord as the table and the settings file spell it.
    pub(super) fn label(&self) -> String {
        let mut text = String::new();
        if self.ctrl {
            text.push_str("Ctrl+");
        }
        if self.shift {
            text.push_str("Shift+");
        }
        if self.alt {
            text.push_str("Alt+");
        }
        text.push_str(&display_key(&self.key));
        text
    }

    pub(super) fn bare(&self) -> bool {
        !self.ctrl && !self.shift && !self.alt
    }

    /// Whether one press is this chord. A chord with no Shift also answers
    /// Shift plus its key, which the old handlers did for letters and Space.
    pub(super) fn matches(&self, key: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        if self.ctrl != ctrl || self.alt != alt {
            return false;
        }
        if self.shift && !shift {
            return false;
        }
        normal_key(key).is_some_and(|key| key == self.key)
    }
}

/// A key name as it is compared and stored: arrows lose their `Arrow` prefix,
/// Space is `space`, and letters lower.
fn normal_key(key: &str) -> Option<String> {
    if key == " " {
        return Some("space".to_string());
    }
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    if key.eq_ignore_ascii_case("esc") {
        return Some("escape".to_string());
    }
    let lowered = key.to_ascii_lowercase();
    let name = lowered.strip_prefix("arrow").unwrap_or(&lowered);
    if name == " " {
        return Some("space".to_string());
    }
    if is_named_key(name) {
        return Some(name.to_string());
    }
    let mut chars = key.chars();
    let first = chars.next()?;
    if chars.next().is_some() || first.is_control() || first.is_whitespace() {
        return None;
    }
    Some(first.to_ascii_lowercase().to_string())
}

fn is_named_key(name: &str) -> bool {
    matches!(
        name,
        "space"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "tab"
            | "enter"
            | "escape"
            | "backspace"
            | "delete"
            | "pageup"
            | "pagedown"
            | "insert"
    ) || (name.starts_with('f')
        && name[1..]
            .parse::<u8>()
            .is_ok_and(|number| (1..=24).contains(&number)))
}

fn display_key(key: &str) -> String {
    match key {
        "space" => "Space".to_string(),
        "up" => "Up".to_string(),
        "down" => "Down".to_string(),
        "left" => "Left".to_string(),
        "right" => "Right".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "tab" => "Tab".to_string(),
        "enter" => "Enter".to_string(),
        "escape" => "Esc".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" => "Delete".to_string(),
        "pageup" => "PageUp".to_string(),
        "pagedown" => "PageDown".to_string(),
        "insert" => "Insert".to_string(),
        name if name.len() > 1 && name.starts_with('f') => name.to_ascii_uppercase(),
        name => name.to_ascii_uppercase(),
    }
}

/// One action's chords: the stored list when it parses, else the table's
/// shipped chords.
fn resolved(action: Action, settings: &Settings) -> Vec<Chord> {
    let stored: Vec<Chord> = settings
        .keys
        .get(action.id())
        .map(|chords| {
            chords
                .iter()
                .filter_map(|text| Chord::parse(text))
                .collect()
        })
        .unwrap_or_default();
    if !stored.is_empty() {
        return stored;
    }
    action.row().caps().filter_map(Chord::parse).collect()
}

/// Every action's chords, resolved once for one key press or one paint.
pub(super) struct Bindings {
    chords: Vec<(Action, Vec<Chord>)>,
}

impl Bindings {
    pub(super) fn new(settings: &Settings) -> Self {
        Self {
            chords: Action::ALL
                .iter()
                .map(|action| (*action, resolved(*action, settings)))
                .collect(),
        }
    }

    fn chords(&self, action: Action) -> &[Chord] {
        self.chords
            .iter()
            .find(|(entry, _)| *entry == action)
            .map(|(_, chords)| chords.as_slice())
            .unwrap_or(&[])
    }

    /// The caps one row shows, in press order.
    pub(super) fn caps(&self, action: Action) -> Vec<String> {
        self.chords(action).iter().map(Chord::label).collect()
    }

    /// Whether one press is this action's chord.
    pub(super) fn matches(
        &self,
        action: Action,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        self.chords(action)
            .iter()
            .any(|chord| chord.matches(key, ctrl, shift, alt))
    }

    /// The action one press asks for, if any. Chords are unique across actions
    /// and against the fixed rows, so the first match is the only match.
    pub(super) fn action(&self, key: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Action> {
        self.chords
            .iter()
            .find(|(_, chords)| {
                chords
                    .iter()
                    .any(|chord| chord.matches(key, ctrl, shift, alt))
            })
            .map(|(action, _)| *action)
    }

    /// The panel a press toggles, for the four panel actions.
    pub(super) fn panel(
        &self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> Option<PanelAction> {
        match self.action(key, ctrl, shift, alt)? {
            Action::Chat => Some(PanelAction::Chat),
            Action::Fill => Some(PanelAction::Fill),
            Action::Stats => Some(PanelAction::Stats),
            Action::Split => Some(PanelAction::Split),
            _ => None,
        }
    }

    pub(super) fn channel_step(
        &self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> Option<ChannelStep> {
        match self.action(key, ctrl, shift, alt)? {
            Action::PrevChannel => Some(ChannelStep::Previous),
            Action::NextChannel => Some(ChannelStep::Next),
            _ => None,
        }
    }

    /// Playback actions. The seek keys are not rebindable, so their fixed
    /// mapping stays beside the resolved ones.
    pub(super) fn transport(
        &self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        text_field_focused: bool,
    ) -> Option<TransportAction> {
        if text_field_focused {
            return None;
        }
        let seek = if shift { 60.0 } else { 10.0 };
        if let Some(action) = self.action(key, ctrl, shift, alt) {
            match action {
                Action::Pause => return Some(TransportAction::TogglePause),
                Action::Mute => return Some(TransportAction::ToggleMute),
                Action::VolumeUp => return Some(TransportAction::Volume(5.0)),
                Action::VolumeDown => return Some(TransportAction::Volume(-5.0)),
                _ => {}
            }
        }
        if ctrl || alt {
            return None;
        }
        match normal_key(key)?.as_str() {
            "left" => Some(TransportAction::Seek(-seek)),
            "right" => Some(TransportAction::Seek(seek)),
            _ => None,
        }
    }
}

/// Store one new chord for an action. The chord must parse, must not be a key
/// the shell reads while a text field has focus, and must not already belong
/// to another action; a refusal names the holder.
pub(super) fn store_chord(
    settings: &mut Settings,
    action: Action,
    text: &str,
) -> Result<(), String> {
    let Some(chord) = Chord::parse(text) else {
        return Err("Use one key, or a chord like Ctrl+K.".to_string());
    };
    if chord.bare() && action.reads_in_text_fields() {
        return Err("That key fires while the chat field has focus. Add Ctrl or Alt.".to_string());
    }
    let label = chord.label();
    if let Some(holder) = holder(settings, action, &chord) {
        return Err(format!("{label} is already {holder}."));
    }
    settings
        .keys
        .insert(action.id().to_string(), vec![label.clone()]);
    Ok(())
}

/// Who holds a chord now, if anyone: another rebindable action first, then a
/// fixed table row. The action being changed does not count.
fn holder(settings: &Settings, action: Action, chord: &Chord) -> Option<String> {
    let bindings = Bindings::new(settings);
    for other in Action::ALL {
        if other == action {
            continue;
        }
        if bindings
            .chords(other)
            .iter()
            .any(|held| held.label() == chord.label())
        {
            return Some(lower_first(other.label()));
        }
    }
    for shortcut in SHORTCUTS.iter().filter(|shortcut| shortcut.bind.is_none()) {
        for cap in shortcut.caps() {
            if let Some(held) = Chord::parse(cap)
                && held.label() == chord.label()
                && fixed_holder(&held)
            {
                return Some(lower_first(shortcut.action));
            }
        }
    }
    None
}

/// A fixed row only holds a key the shell reads as itself: a modifier chord, a
/// named key, or a function key. A bare letter or Space is held by whatever
/// action binds it, so the action check above names that holder instead and a
/// pause rebound back to Space is not refused by the control-press row.
fn fixed_holder(chord: &Chord) -> bool {
    chord.ctrl
        || chord.alt
        || (!chord.key.chars().all(|ch| ch.is_ascii_lowercase()) && chord.key != "space")
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Drop what a loaded file cannot use: unknown action ids, chords that do not
/// parse, and chords another action or a fixed row already holds. An action
/// left with no chord falls back to the table's default. True when anything
/// changed.
pub(super) fn sanitize(keys: &mut BTreeMap<String, Vec<String>>) -> bool {
    let before = keys.clone();
    let known: Vec<&str> = Action::ALL.iter().map(|action| action.id()).collect();
    keys.retain(|id, _| known.contains(&id.as_str()));

    // Each action's stored chords, parsed once. An action with no usable chord
    // falls back to its shipped chords, so the defaults are what a stored chord
    // must not collide with.
    let mut stored: BTreeMap<Action, Vec<Chord>> = BTreeMap::new();
    for action in Action::ALL {
        let Some(chords) = keys.get(action.id()) else {
            continue;
        };
        let kept: Vec<Chord> = chords
            .iter()
            .filter_map(|text| Chord::parse(text))
            .filter(|chord| !(chord.bare() && action.reads_in_text_fields()))
            .collect();
        if kept.is_empty() {
            // Nothing usable is stored, so the shipped chord takes over.
            keys.remove(action.id());
        } else {
            stored.insert(action, kept);
        }
    }

    let mut taken: Vec<String> = SHORTCUTS
        .iter()
        .filter(|shortcut| shortcut.bind.is_none())
        .flat_map(|shortcut| shortcut.caps())
        .filter_map(Chord::parse)
        .map(|chord| chord.label())
        .collect();
    for action in Action::ALL {
        if !stored.contains_key(&action) {
            taken.extend(
                action
                    .row()
                    .caps()
                    .filter_map(Chord::parse)
                    .map(|ch| ch.label()),
            );
        }
    }

    for action in Action::ALL {
        let Some(chords) = stored.remove(&action) else {
            continue;
        };
        let mut kept: Vec<String> = Vec::new();
        for chord in chords {
            let label = chord.label();
            if taken.contains(&label) {
                continue;
            }
            taken.push(label.clone());
            kept.push(label);
        }
        if kept.is_empty() {
            keys.remove(action.id());
        } else {
            keys.insert(action.id().to_string(), kept);
        }
    }
    *keys != before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_with(action: Action, chord: &str) -> Settings {
        let mut settings = Settings::default();
        settings
            .keys
            .insert(action.id().to_string(), vec![chord.to_string()]);
        settings
    }

    #[test]
    fn a_chord_reads_back_the_way_it_was_written() {
        for text in ["Ctrl+K", "Space", "[", "F11", "Shift+Left"] {
            assert_eq!(Chord::parse(text).unwrap().label(), text);
        }
        assert!(Chord::parse("").is_none());
        assert!(Chord::parse("Ctrl+").is_none());
        assert!(Chord::parse("Ctrl+Shift").is_none());
        assert!(Chord::parse("K+").is_none());
        assert!(Chord::parse("ab").is_none());
        assert!(Chord::parse("Hyper+K").is_none());
    }

    #[test]
    fn a_bare_chord_also_answers_shift_but_not_ctrl() {
        let space = Chord::parse("Space").unwrap();
        assert!(space.matches(" ", false, false, false));
        assert!(space.matches("space", false, true, false));
        assert!(!space.matches("space", true, false, false));
        assert!(!space.matches("space", false, false, true));
        let ctrl_k = Chord::parse("Ctrl+K").unwrap();
        assert!(ctrl_k.matches("k", true, false, false));
        assert!(!ctrl_k.matches("k", false, false, false));
    }

    #[test]
    fn the_shipped_table_resolves_when_nothing_is_stored() {
        let bindings = Bindings::new(&Settings::default());
        assert_eq!(bindings.caps(Action::Pause), ["Space", "K"]);
        assert_eq!(bindings.caps(Action::Switcher), ["Ctrl+K", "Ctrl+F"]);
        assert_eq!(bindings.caps(Action::PrevChannel), ["["]);
        assert_eq!(bindings.caps(Action::NextChannel), ["]"]);
        assert_eq!(bindings.caps(Action::Fullscreen), ["F11"]);
        assert_eq!(bindings.caps(Action::MiniPlayer), ["V"]);
        assert_eq!(bindings.caps(Action::ChannelSearch), ["Ctrl+L"]);
    }

    #[test]
    fn channel_search_refuses_a_bare_key_and_holds_its_own_chord() {
        let mut settings = Settings::default();
        let refused = store_chord(&mut settings, Action::ChannelSearch, "L").unwrap_err();
        assert_eq!(
            refused,
            "That key fires while the chat field has focus. Add Ctrl or Alt."
        );
        assert!(store_chord(&mut settings, Action::ChannelSearch, "Ctrl+L").is_ok());
        let taken = store_chord(&mut settings, Action::Pause, "Ctrl+L").unwrap_err();
        assert_eq!(
            taken,
            "Ctrl+L is already focus the channel search and select its text."
        );
    }

    #[test]
    fn a_stored_chord_replaces_the_shipped_chord() {
        let settings = settings_with(Action::Pause, "J");
        let bindings = Bindings::new(&settings);
        assert_eq!(bindings.caps(Action::Pause), ["J"]);
        assert_eq!(
            bindings.transport("j", false, false, false, false),
            Some(TransportAction::TogglePause)
        );
        // The shipped K no longer pauses.
        assert_eq!(bindings.transport("k", false, false, false, false), None);
    }

    #[test]
    fn a_taken_chord_is_refused_and_names_its_action() {
        let mut settings = Settings::default();
        let refused = store_chord(&mut settings, Action::Pause, "M").unwrap_err();
        assert_eq!(refused, "M is already mute or unmute.");
        let fixed = store_chord(&mut settings, Action::Pause, "Ctrl+V").unwrap_err();
        assert_eq!(fixed, "Ctrl+V is already paste into the chat field.");
    }

    #[test]
    fn the_same_chord_for_its_own_action_is_accepted_again() {
        let mut settings = settings_with(Action::Pause, "J");
        assert!(store_chord(&mut settings, Action::Pause, "J").is_ok());
        assert_eq!(settings.keys["pause"], ["J"]);
    }

    #[test]
    fn a_bare_key_for_an_action_that_reads_while_typing_is_refused() {
        let mut settings = Settings::default();
        let refused = store_chord(&mut settings, Action::Fullscreen, "H").unwrap_err();
        assert_eq!(
            refused,
            "That key fires while the chat field has focus. Add Ctrl or Alt."
        );
        assert!(store_chord(&mut settings, Action::Fullscreen, "Ctrl+H").is_ok());
        // A gated action takes a bare letter: the shell ignores it in a field.
        assert!(store_chord(&mut settings, Action::Pause, "H").is_ok());
    }

    #[test]
    fn a_chord_can_go_back_to_space_or_a_letter_a_fixed_row_also_names() {
        let mut settings = settings_with(Action::Pause, "J");
        assert!(store_chord(&mut settings, Action::Pause, "Space").is_ok());
        assert_eq!(settings.keys["pause"], ["Space"]);
    }

    #[test]
    fn loading_drops_an_unknown_id_and_an_unknown_chord() {
        let mut keys = BTreeMap::new();
        keys.insert("not-an-action".to_string(), vec!["X".to_string()]);
        keys.insert("pause".to_string(), vec!["Hello".to_string()]);
        assert!(sanitize(&mut keys));
        assert!(keys.is_empty());
    }

    #[test]
    fn loading_drops_a_duplicate_and_keeps_the_default_for_that_action() {
        let mut keys = BTreeMap::new();
        keys.insert("pause".to_string(), vec!["M".to_string()]);
        assert!(sanitize(&mut keys));
        assert!(!keys.contains_key("pause"));
        let bindings = Bindings::new(&Settings {
            keys,
            ..Settings::default()
        });
        assert_eq!(bindings.caps(Action::Pause), ["Space", "K"]);
    }

    #[test]
    fn loading_drops_a_bare_chord_for_an_action_that_reads_while_typing() {
        let mut keys = BTreeMap::new();
        keys.insert("switcher".to_string(), vec!["G".to_string()]);
        assert!(sanitize(&mut keys));
        assert!(!keys.contains_key("switcher"));
    }

    #[test]
    fn every_action_has_a_table_row_and_a_unique_id() {
        let mut ids: Vec<&str> = Action::ALL.iter().map(|action| action.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), Action::ALL.len());
        for action in Action::ALL {
            assert!(!action.row().action.trim().is_empty());
        }
    }
}
