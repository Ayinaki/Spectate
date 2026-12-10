//! The one keyboard focus indicator.
//!
//! A ring that only changes colour is easy to miss on the graphite chrome and
//! impossible to read for a viewer who cannot separate the accent from the
//! panels. Every focusable control gets the same mark: the accent border plus a
//! 2px bar inside the bottom edge. The bar is the shape cue, so the mark does
//! not depend on colour alone.

use gpui::{StyleRefinement, Styled, rgb};

use super::ACCENT_RING;

/// The style refinement for a control that takes keyboard focus. It goes
/// through gpui's `.focus()` hook, so it costs no layout and no extra element.
pub(super) fn style(style: StyleRefinement) -> StyleRefinement {
    style.border_color(rgb(ACCENT_RING)).border_b_2()
}

#[cfg(test)]
mod tests {
    use super::super::{
        ACCENT_ACTIVE, ACCENT_HOVER, ACCENT_MUTED, BG, CHAT_ALT, HOVER, PANEL, RAISED, SELECTED,
        TRACK,
    };
    use super::*;

    fn luminance(color: u32) -> f32 {
        let channel = |shift: u32| {
            let value = ((color >> shift) & 0xff) as f32 / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        let (light, dark) = if a > b { (a, b) } else { (b, a) };
        (light + 0.05) / (dark + 0.05)
    }

    #[test]
    fn the_focus_ring_reads_on_every_chrome_surface() {
        // The player bar, the drawer, the chat rows, the sidebar and the dialogs
        // draw the ring on all of these, the accent washes of a current or a
        // pressed chip included, so the mark clears the non-text floor on each.
        for surface in [
            BG,
            PANEL,
            RAISED,
            HOVER,
            SELECTED,
            CHAT_ALT,
            TRACK,
            ACCENT_MUTED,
            ACCENT_HOVER,
            ACCENT_ACTIVE,
        ] {
            assert!(
                contrast(ACCENT_RING, surface) >= 3.0,
                "the ring is lost on {surface:#06x}"
            );
        }
    }
}
