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
}
