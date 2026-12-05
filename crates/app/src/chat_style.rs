use spectate_store::{DEFAULT_CHAT_SCALE, MAX_CHAT_SCALE, MIN_CHAT_SCALE};

/// Chat typography scale in logical pixels. The header slider persists this
/// value, and the text and emotes grow together with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChatDensity {
    scale: f32,
}

impl Default for ChatDensity {
    fn default() -> Self {
        Self {
            scale: DEFAULT_CHAT_SCALE,
        }
    }
}

impl ChatDensity {
    /// A persisted value outside the slider range, or a non-finite one, falls
    /// back to the nearest usable edge rather than breaking layout.
    pub fn new(scale: f32) -> Self {
        Self {
            scale: if scale.is_finite() {
                scale.clamp(MIN_CHAT_SCALE, MAX_CHAT_SCALE)
            } else {
                DEFAULT_CHAT_SCALE
            },
        }
    }

    pub const fn scale(self) -> f32 {
        self.scale
    }

    /// A slider position from 0 to 1 across the supported text range.
    pub fn fraction(self) -> f32 {
        ((self.scale - MIN_CHAT_SCALE) / (MAX_CHAT_SCALE - MIN_CHAT_SCALE)).clamp(0.0, 1.0)
    }

    pub fn from_fraction(fraction: f32) -> Self {
        if !fraction.is_finite() {
            return Self::default();
        }
        Self::new(MIN_CHAT_SCALE + fraction.clamp(0.0, 1.0) * (MAX_CHAT_SCALE - MIN_CHAT_SCALE))
    }

    pub const fn font_size(self) -> f32 {
        self.scale
    }

    pub const fn line_height(self) -> f32 {
        self.scale * 1.4
    }

    pub const fn row_padding(self) -> f32 {
        1.0 + (self.scale - MIN_CHAT_SCALE) * 0.35
    }

    pub const fn emote_size(self) -> f32 {
        self.scale * 2.0 - 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::ChatDensity;

    #[test]
    fn default_sits_in_the_supported_range() {
        let density = ChatDensity::default();

        assert_eq!(density.scale(), 12.0);
        assert_eq!(density.font_size(), 12.0);
        assert!((density.line_height() - 16.8).abs() < 0.001);
        assert_eq!(density.emote_size(), 22.0);
        assert!((density.fraction() - 1.0 / 3.0).abs() < 0.001);
    }

    #[test]
    fn clamps_saved_and_non_finite_scales() {
        assert_eq!(ChatDensity::new(1.0).scale(), 10.0);
        assert_eq!(ChatDensity::new(99.0).scale(), 16.0);
        assert_eq!(ChatDensity::new(f32::NAN).scale(), 12.0);
        assert_eq!(ChatDensity::new(f32::INFINITY).scale(), 12.0);
    }

    #[test]
    fn slider_fractions_round_trip() {
        for scale in [10.0, 11.0, 12.0, 13.0, 14.5, 16.0] {
            let density = ChatDensity::new(scale);
            let round_trip = ChatDensity::from_fraction(density.fraction());

            assert!((round_trip.scale() - scale).abs() < 0.001);
        }

        assert_eq!(ChatDensity::from_fraction(-1.0).scale(), 10.0);
        assert_eq!(ChatDensity::from_fraction(2.0).scale(), 16.0);
        assert_eq!(ChatDensity::from_fraction(f32::NAN).scale(), 12.0);
    }

    #[test]
    fn text_and_emotes_grow_with_the_scale() {
        let tiers = [
            ChatDensity::new(10.0),
            ChatDensity::new(13.0),
            ChatDensity::new(16.0),
        ];

        for pair in tiers.windows(2) {
            assert!(pair[0].font_size() < pair[1].font_size());
            assert!(pair[0].line_height() < pair[1].line_height());
            assert!(pair[0].row_padding() < pair[1].row_padding());
            assert!(pair[0].emote_size() < pair[1].emote_size());
        }
    }
}
