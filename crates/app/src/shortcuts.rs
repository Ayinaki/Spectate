#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransportAction {
    TogglePause,
    Seek(f64),
    Volume(f32),
    ToggleMute,
}

/// Map a key press to a playback action. Modifier chords belong to the
/// channel field, not the player, so callers only pass the Shift modifier.
pub fn transport_action(key: &str, shift: bool) -> Option<TransportAction> {
    let seek = if shift { 60.0 } else { 10.0 };
    if key == " " || key.eq_ignore_ascii_case("space") || key.eq_ignore_ascii_case("k") {
        Some(TransportAction::TogglePause)
    } else if key.eq_ignore_ascii_case("left") || key.eq_ignore_ascii_case("arrowleft") {
        Some(TransportAction::Seek(-seek))
    } else if key.eq_ignore_ascii_case("right") || key.eq_ignore_ascii_case("arrowright") {
        Some(TransportAction::Seek(seek))
    } else if key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("arrowup") {
        Some(TransportAction::Volume(5.0))
    } else if key.eq_ignore_ascii_case("down") || key.eq_ignore_ascii_case("arrowdown") {
        Some(TransportAction::Volume(-5.0))
    } else if key.eq_ignore_ascii_case("m") {
        Some(TransportAction::ToggleMute)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PanelAction {
    Chat,
    Fill,
    Stats,
}

/// Map a bare key press to the panel its button toggles. The shell checks
/// that no text field has focus before it runs one, and no letter is shared
/// with the transport keys.
pub fn panel_action(key: &str) -> Option<PanelAction> {
    if key.eq_ignore_ascii_case("c") {
        Some(PanelAction::Chat)
    } else if key.eq_ignore_ascii_case("f") {
        Some(PanelAction::Fill)
    } else if key.eq_ignore_ascii_case("s") {
        Some(PanelAction::Stats)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_keys_map_to_playback_actions() {
        assert_eq!(
            transport_action("space", false),
            Some(TransportAction::TogglePause)
        );
        assert_eq!(
            transport_action("K", false),
            Some(TransportAction::TogglePause)
        );
        assert_eq!(
            transport_action("left", false),
            Some(TransportAction::Seek(-10.0))
        );
        assert_eq!(
            transport_action("right", true),
            Some(TransportAction::Seek(60.0))
        );
        assert_eq!(
            transport_action("up", false),
            Some(TransportAction::Volume(5.0))
        );
        assert_eq!(
            transport_action("down", false),
            Some(TransportAction::Volume(-5.0))
        );
        assert_eq!(
            transport_action("m", false),
            Some(TransportAction::ToggleMute)
        );
    }

    #[test]
    fn unrelated_keys_do_not_move_playback() {
        assert_eq!(transport_action("f11", false), None);
        assert_eq!(transport_action("j", false), None);
        assert_eq!(transport_action("a", false), None);
        assert_eq!(transport_action("enter", false), None);
    }

    #[test]
    fn panel_keys_toggle_their_panel() {
        assert_eq!(panel_action("c"), Some(PanelAction::Chat));
        assert_eq!(panel_action("C"), Some(PanelAction::Chat));
        assert_eq!(panel_action("f"), Some(PanelAction::Fill));
        assert_eq!(panel_action("s"), Some(PanelAction::Stats));
    }

    #[test]
    fn panel_and_transport_keys_never_share_a_letter() {
        for key in ["c", "f", "s"] {
            assert_eq!(transport_action(key, false), None);
        }
        for key in [
            "space", "k", "up", "down", "left", "right", "m", "f11", "f12",
        ] {
            assert_eq!(panel_action(key), None);
        }
    }
}
