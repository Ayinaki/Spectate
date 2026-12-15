//! The shared retry line for a failed image.
//!
//! Chat emotes, picker cells, and avatars draw the same cause line and Retry
//! action when a download fails instead of falling back to text or an initial
//! with no action. Small slots keep the full line in the tooltip and show the
//! Retry word; surfaces with room show the line over the action.

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Div, FontWeight, SharedString, Stateful, StatefulInteractiveElement, Window,
    div, px, rgb,
};

use super::{ACCENT_ON_DARK, EDGE, HOVER, RAISED, TEXT, TitleTooltip};
use crate::empty_states::{Action, State};

/// What an image slot draws for the cache state. A cached image wins; a
/// settled key with no image failed; a key that has not settled is loading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImageFace {
    Image,
    Loading,
    Retry,
}

/// Decide what an emote or picker cell draws.
pub(super) fn face(has_image: bool, settled: bool) -> ImageFace {
    if has_image {
        ImageFace::Image
    } else if settled {
        ImageFace::Retry
    } else {
        ImageFace::Loading
    }
}

/// Decide what an avatar draws. A missing or loading avatar keeps the normal
/// placeholder; only a failed one becomes a retry control.
pub(super) fn avatar_face(has_image: bool, failed: bool) -> ImageFace {
    if has_image {
        ImageFace::Image
    } else if failed {
        ImageFace::Retry
    } else {
        ImageFace::Loading
    }
}

/// The plain cause line shared by every failed image surface.
pub(super) fn cause_line() -> String {
    State::ImageFailed.line()
}

/// The plain action label shared by every failed image surface.
pub(super) fn retry_label() -> &'static str {
    Action::RetryImage.label()
}

/// The width a failed inline emote slot needs to show its Retry action in
/// full. A loaded emote keeps its own aspect width.
pub(super) const RETRY_MIN_WIDTH: f32 = 34.0;

/// Widen a failed inline emote slot just enough for the Retry word to fit.
pub(super) fn retry_slot_width(width: f32) -> f32 {
    width.max(RETRY_MIN_WIDTH)
}

fn image_tooltip() -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = SharedString::from(cause_line());
    move |_, cx| cx.new(|_| TitleTooltip { text: text.clone() }).into()
}

/// A compact Retry action for a tiny slot, such as a chat emote, a picker
/// cell, or a small control. It fills the slot and carries the full cause
/// line in its tooltip. A caller that sits inside a clickable row stops
/// propagation in its click listener.
pub(super) fn retry_chip(
    id: SharedString,
    font_size: f32,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = retry_label();
    div()
        .id(id)
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(3.0))
        .cursor_pointer()
        .text_size(px(font_size))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(ACCENT_ON_DARK))
        .hover(|style| style.bg(rgb(HOVER)).text_color(rgb(TEXT)))
        .on_click(on_click)
        .tooltip(image_tooltip())
        .child(SharedString::from(label))
}

/// A round failed avatar. It keeps the avatar's size and circle, shows Retry
/// inside it, and carries the cause line in its tooltip. Sizes at the shell's
/// call sites run from 24 to 46 px.
pub(super) fn retry_avatar(
    id: SharedString,
    size: f32,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = retry_label();
    div()
        .id(id)
        .flex_none()
        .w(px(size))
        .h(px(size))
        .rounded(px(size / 2.0))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(RAISED))
        .border_1()
        .border_color(rgb(EDGE))
        .cursor_pointer()
        .text_size(px((size * 0.23).clamp(6.0, 9.0)))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(TEXT))
        .hover(|style| style.bg(rgb(HOVER)))
        .on_click(on_click)
        .tooltip(image_tooltip())
        .child(SharedString::from(label))
}

#[cfg(test)]
mod tests {
    use super::{
        ImageFace, RETRY_MIN_WIDTH, avatar_face, cause_line, face, retry_label, retry_slot_width,
    };

    #[test]
    fn a_slot_keeps_its_image_until_the_load_settles() {
        assert_eq!(face(true, false), ImageFace::Image);
        assert_eq!(face(true, true), ImageFace::Image);
        assert_eq!(face(false, false), ImageFace::Loading);
        assert_eq!(face(false, true), ImageFace::Retry);
    }

    #[test]
    fn an_avatar_only_offers_retry_after_a_failure() {
        assert_eq!(avatar_face(true, false), ImageFace::Image);
        assert_eq!(avatar_face(true, true), ImageFace::Image);
        assert_eq!(avatar_face(false, false), ImageFace::Loading);
        assert_eq!(avatar_face(false, true), ImageFace::Retry);
    }

    #[test]
    fn every_failed_image_uses_the_plain_empty_state_words() {
        assert_eq!(cause_line(), "The image did not load.");
        assert_eq!(retry_label(), "Retry");
        assert!(!cause_line().contains('!'));
        assert!(!cause_line().contains('\u{2014}'));
        assert!(!retry_label().contains('!'));
    }

    #[test]
    fn a_failed_emote_slot_widens_enough_for_its_retry_action() {
        assert_eq!(retry_slot_width(10.0), RETRY_MIN_WIDTH);
        assert_eq!(retry_slot_width(28.0), RETRY_MIN_WIDTH);
        assert_eq!(retry_slot_width(48.0), 48.0);
    }
}
