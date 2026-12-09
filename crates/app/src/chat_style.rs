use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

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

/// WCAG AA for normal text. An author name is small, so the stricter
/// normal-text floor is the one it has to meet.
pub(crate) const MIN_CONTRAST: f32 = 4.5;

/// Twitch sends any hex as an author colour, so a name can land on a value
/// that disappears into the surface it is painted on. Keep the hue and the
/// saturation, move only the lightness away from the background until the
/// name clears the contrast floor: a dark chat lightens it, a light chat
/// darkens it.
///
/// `None` means the tag was not `#RRGGBB`, and the caller keeps its normal
/// text colour.
///
/// This walks up to 100 lightness steps, so a paint reuses the answer through
/// `AuthorColors` instead of calling it for every message.
pub fn author_color(color: &str, background: u32) -> Option<u32> {
    let start = parse_hex(color)?;
    let backdrop = unpack(background);
    if contrast(start, backdrop) >= MIN_CONTRAST {
        return Some(pack(start));
    }

    let (hue, saturation, start_lightness) = to_hsl(start);
    let step = if luminance(backdrop) < 0.5 {
        0.01
    } else {
        -0.01
    };
    let mut lightness = start_lightness;
    for _ in 0..100 {
        lightness = (lightness + step).clamp(0.0, 1.0);
        let candidate = from_hsl(hue, saturation, lightness);
        if contrast(candidate, backdrop) >= MIN_CONTRAST {
            return Some(pack(candidate));
        }
        if lightness == 0.0 || lightness == 1.0 {
            break;
        }
    }

    // The end of the ramp: white on a dark chat, black on a light one. Only a
    // mid-grey backdrop leaves the floor out of reach from both ends.
    Some(if step > 0.0 { 0xffffff } else { 0x000000 })
}

/// The adjusted author colours, keyed by colour and background. A busy chat
/// repeats the same handful of colours on every paint.
#[derive(Default)]
pub struct AuthorColors {
    cache: RefCell<HashMap<u32, HashMap<String, Option<u32>>>>,
    #[cfg(test)]
    computed: std::cell::Cell<usize>,
}

impl AuthorColors {
    pub fn get(&self, color: &str, background: u32) -> Option<u32> {
        if let Some(value) = self
            .cache
            .borrow()
            .get(&background)
            .and_then(|by_color| by_color.get(color))
            .copied()
        {
            return value;
        }

        let value = author_color(color, background);
        #[cfg(test)]
        self.computed.set(self.computed.get() + 1);
        self.cache
            .borrow_mut()
            .entry(background)
            .or_default()
            .insert(color.to_string(), value);
        value
    }

    #[cfg(test)]
    fn computed(&self) -> usize {
        self.computed.get()
    }
}

/// Whether a chat row's author is the signed-in viewer. A missing login
/// matches nobody.
pub fn is_own_author(author: &str, login: &str) -> bool {
    let author = author.trim();
    !author.is_empty() && author.eq_ignore_ascii_case(login.trim())
}

/// The byte ranges in `text` where `name` appears as a whole word, ignoring
/// case. A letter, digit, or underscore next to it makes it part of a longer
/// word, so `buffy` is not found in `buffyfan` or `its_buffy`.
pub fn mention_ranges(text: &str, name: &str) -> Vec<Range<usize>> {
    let name = name.trim();
    let mut ranges = Vec::new();
    if name.is_empty() {
        return ranges;
    }
    let mut from = 0;
    while let Some((start, end)) = next_mention(text, from, name) {
        ranges.push(start..end);
        from = end;
    }
    ranges
}

fn next_mention(text: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    for (start, _) in text.char_indices() {
        if start < from {
            continue;
        }
        let Some(end) = name_end(text, start, name) else {
            continue;
        };
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        if !joins_word(before) && !joins_word(after) {
            return Some((start, end));
        }
    }
    None
}

fn joins_word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// The end of `name` at `start`, matched without case, or None when the text
/// does not spell it there.
fn name_end(text: &str, start: usize, name: &str) -> Option<usize> {
    let mut chars = text[start..].char_indices();
    let mut end = start;
    for expected in name.chars() {
        let (offset, actual) = chars.next()?;
        if !actual.eq_ignore_ascii_case(&expected) {
            return None;
        }
        end = start + offset + actual.len_utf8();
    }
    Some(end)
}

fn parse_hex(color: &str) -> Option<(u8, u8, u8)> {
    let hex = color.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(unpack)
}

pub(crate) fn unpack(color: u32) -> (u8, u8, u8) {
    (
        ((color >> 16) & 0xff) as u8,
        ((color >> 8) & 0xff) as u8,
        (color & 0xff) as u8,
    )
}

fn pack((r, g, b): (u8, u8, u8)) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

pub(crate) fn contrast(color: (u8, u8, u8), background: (u8, u8, u8)) -> f32 {
    let color = luminance(color);
    let background = luminance(background);
    (color.max(background) + 0.05) / (color.min(background) + 0.05)
}

fn luminance((r, g, b): (u8, u8, u8)) -> f32 {
    0.2126 * linear_channel(r) + 0.7152 * linear_channel(g) + 0.0722 * linear_channel(b)
}

fn linear_channel(channel: u8) -> f32 {
    let channel = channel as f32 / 255.0;
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn to_hsl((r, g, b): (u8, u8, u8)) -> (f32, f32, f32) {
    let r = r as f32 / 255.0;
    let g = g as f32 / 255.0;
    let b = b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let lightness = (max + min) / 2.0;
    let delta = max - min;
    if delta <= f32::EPSILON {
        return (0.0, 0.0, lightness);
    }

    let saturation = if lightness > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let hue = if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    (hue * 60.0, saturation, lightness)
}

fn from_hsl(hue: f32, saturation: f32, lightness: f32) -> (u8, u8, u8) {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue.rem_euclid(360.0) / 60.0;
    let second = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let base = lightness - chroma / 2.0;
    (
        channel((r + base) * 255.0),
        channel((g + base) * 255.0),
        channel((b + base) * 255.0),
    )
}

fn channel(value: f32) -> u8 {
    value.clamp(0.0, 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::{
        ChatDensity, MIN_CONTRAST, author_color, contrast, is_own_author, mention_ranges,
        parse_hex, to_hsl, unpack,
    };

    /// The chat panel and the stripe the list paints on alternate rows.
    const DARK: u32 = 0x121213;
    /// The stripe on odd rows.
    const ALT: u32 = 0x161618;
    /// A highlighted row's fill.
    const HIGHLIGHT: u32 = 0x2a2926;
    /// A light chat surface this clamp must also survive, should one ship.
    const LIGHT: u32 = 0xf4f1ea;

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

    #[test]
    fn awkward_author_colors_clear_the_floor_on_both_backgrounds() {
        let colors = [
            "#000000", "#000005", "#00008b", "#191970", "#2b2b2b", "#0b0b0c", "#121213", "#1a1a1c",
            "#2a2926", "#3a3a3a", "#808080", "#8b0000", "#006400", "#2f4f4f", "#ffffff", "#f4f1ea",
            "#ffffe0", "#eee8aa", "#ffefd5", "#e0e0e0",
        ];

        for background in [DARK, ALT, HIGHLIGHT, LIGHT] {
            let backdrop = unpack(background);
            for color in colors {
                let adjusted = author_color(color, background)
                    .unwrap_or_else(|| panic!("{color} should parse"));
                let ratio = contrast(unpack(adjusted), backdrop);
                assert!(
                    ratio >= MIN_CONTRAST,
                    "{color} on {background:06x} became {adjusted:06x} at {ratio:.2}:1"
                );
            }
        }
    }

    #[test]
    fn the_clamp_moves_lightness_and_keeps_the_hue() {
        let colors = [
            "#00008b", "#191970", "#8b0000", "#006400", "#2f4f4f", "#ffefd5", "#ffffff",
        ];

        for color in colors {
            let original = parse_hex(color).expect("test colour parses");
            let (hue, saturation, _) = to_hsl(original);

            for background in [DARK, LIGHT] {
                let adjusted = author_color(color, background).expect("test colour parses");
                // Only a colour under the floor moves; a readable one keeps
                // its exact value.
                let needs_change = contrast(original, unpack(background)) < MIN_CONTRAST;
                assert_eq!(
                    adjusted != super::pack(original),
                    needs_change,
                    "{color} on {background:06x} became {adjusted:06x}"
                );
                let (adjusted_hue, adjusted_saturation, _) = to_hsl(unpack(adjusted));

                let drift = (adjusted_hue - hue).rem_euclid(360.0);
                let drift = drift.min(360.0 - drift);
                assert!(drift < 6.0, "{color} hue moved {drift:.1} degrees");
                assert!(
                    (adjusted_saturation - saturation).abs() < 0.06,
                    "{color} saturation moved {saturation:.2} to {adjusted_saturation:.2}"
                );
            }
        }
    }

    #[test]
    fn readable_colors_and_invalid_tags_are_handled() {
        assert_eq!(author_color("#ffffff", DARK), Some(0xffffff));
        assert_eq!(author_color("#ff0000", DARK), Some(0xff0000));
        assert_eq!(author_color("#000000", LIGHT), Some(0x000000));

        assert_eq!(author_color("not-a-color", DARK), None);
        assert_eq!(author_color("#12345", DARK), None);
        assert_eq!(author_color("", DARK), None);
    }

    #[test]
    fn your_own_row_is_marked_by_the_name_not_the_case() {
        assert!(is_own_author("buffy", "buffy"));
        assert!(is_own_author("BUFFY", "buffy"));
        assert!(!is_own_author("buffyfan", "buffy"));
    }

    #[test]
    fn signed_out_marks_nothing() {
        assert!(!is_own_author("buffy", ""));
        assert!(mention_ranges("hello buffy", "").is_empty());
    }

    #[test]
    fn another_user_naming_you_is_found_as_a_whole_word() {
        assert_eq!(
            mention_ranges("hello buffy, how are you", "buffy"),
            vec![6..11]
        );
        assert_eq!(mention_ranges("hey BUFFY", "buffy"), vec![4..9]);
        assert!(mention_ranges("buffystream and its_buffy", "buffy").is_empty());
        assert_eq!(mention_ranges("buffy buffy", "buffy"), vec![0..5, 6..11]);
    }

    #[test]
    fn an_author_colour_is_computed_once_per_background() {
        let colors = super::AuthorColors::default();
        let first = colors.get("#ff0000", DARK);
        assert_eq!(colors.computed(), 1);

        assert_eq!(colors.get("#ff0000", DARK), first);
        assert_eq!(colors.computed(), 1, "the second paint recomputed it");

        assert_eq!(colors.get("#ff0000", LIGHT), author_color("#ff0000", LIGHT));
        assert_eq!(
            colors.computed(),
            2,
            "a different background is a new answer"
        );
    }
}
