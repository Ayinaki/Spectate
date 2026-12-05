pub const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

/// Move to the next playback speed, wrapping back to 0.5x after 2x.
pub fn next_speed(current: f64) -> f64 {
    if !current.is_finite() {
        return 1.0;
    }
    SPEEDS
        .iter()
        .copied()
        .find(|speed| *speed > current + 0.001)
        .unwrap_or(SPEEDS[0])
}

/// Short label for a player-bar button: 0.5x, 0.75x, 1x, 1.25x, 1.5x, 2x.
pub fn compact_label(speed: f64) -> String {
    let mut value = format!("{speed:.2}");
    while value.ends_with('0') {
        value.pop();
    }
    if value.ends_with('.') {
        value.pop();
    }
    format!("{value}x")
}

#[cfg(test)]
mod tests {
    use super::{SPEEDS, compact_label, next_speed};

    #[test]
    fn cycles_through_every_speed_and_wraps() {
        assert_eq!(SPEEDS, [0.5, 0.75, 1.0, 1.25, 1.5, 2.0]);
        assert_eq!(next_speed(0.5), 0.75);
        assert_eq!(next_speed(0.75), 1.0);
        assert_eq!(next_speed(1.0), 1.25);
        assert_eq!(next_speed(1.25), 1.5);
        assert_eq!(next_speed(1.5), 2.0);
        assert_eq!(next_speed(2.0), 0.5);
    }

    #[test]
    fn an_unknown_or_invalid_speed_recovers_to_a_known_step() {
        assert_eq!(next_speed(0.8), 1.0);
        assert_eq!(next_speed(3.0), 0.5);
        assert_eq!(next_speed(f64::NAN), 1.0);
    }

    #[test]
    fn labels_stay_compact() {
        assert_eq!(compact_label(0.5), "0.5x");
        assert_eq!(compact_label(0.75), "0.75x");
        assert_eq!(compact_label(1.0), "1x");
        assert_eq!(compact_label(1.25), "1.25x");
        assert_eq!(compact_label(1.5), "1.5x");
        assert_eq!(compact_label(2.0), "2x");
    }
}
