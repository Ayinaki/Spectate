//! Keyboard path for chat search.
//!
//! The search field owns every key while the box is open, the same way the
//! sidebar filter does. Arrows move the highlighted row inside a fixed window
//! of results, Enter jumps to that row and closes the box, and Escape closes
//! it. The window keeps the highlighted row on screen without letting the
//! results panel grow past the smallest window.

use std::ops::Range;

use gpui::{Context, KeyDownEvent, Window};

use super::SpectateApp;

/// Rows the results panel paints at once. The full match count stays in the
/// header status; the panel slides this window over the hits.
pub(super) const VISIBLE_ROWS: usize = 6;

/// The tallest the results panel can be. It sits below the 56px chat header,
/// so the header plus this fits inside the 640x480 minimum window.
pub(super) const PANEL_MAX_HEIGHT: f32 = 132.0;

/// Up or Down moves one row and stops at each end. A list that shrank under a
/// stale index clamps before it moves, and an empty list stays at zero.
pub(super) fn step(selected: usize, total: usize, back: bool) -> usize {
    if total == 0 {
        return 0;
    }
    let current = selected.min(total - 1);
    if back {
        current.saturating_sub(1)
    } else {
        (current + 1).min(total - 1)
    }
}

/// First row of a `rows`-row window that keeps `selected` visible. The window
/// slides only as far as it must, and `selected` is clamped into `0..total`.
pub(super) fn window_start(selected: usize, total: usize, rows: usize) -> usize {
    if total == 0 {
        return 0;
    }
    let rows = rows.max(1);
    let selected = selected.min(total - 1);
    let max_start = total.saturating_sub(rows);
    selected
        .saturating_add(1)
        .saturating_sub(rows)
        .min(max_start)
}

/// The hit rows to paint around `selected`, with `selected` inside the range
/// whenever there is at least one hit.
pub(super) fn visible(selected: usize, total: usize) -> Range<usize> {
    let start = window_start(selected, total, VISIBLE_ROWS);
    let end = start.saturating_add(VISIBLE_ROWS).min(total);
    start..end
}

/// Open the chat search box, or close it when it is already open. The chat
/// column is brought on screen at once so the field and results never open
/// off screen, including at 640x480 where chat starts hidden.
pub(super) fn open(app: &mut SpectateApp, window: &mut Window, cx: &mut Context<SpectateApp>) {
    if app.chat_search_open {
        close(app, "toggle", Some(window), cx);
        return;
    }
    app.sidebar_search_editing = false;
    app.history_filter_editing = false;
    // The archive list replaces the chat column, so put it away first.
    if app.vods_open || app.vods_anim.is_some() {
        app.vods_open = false;
        app.vods_anim = None;
        app.vods_amount = 0.0;
    }
    // A VOD with replay off has no chat column to draw the box in.
    if !app.chat_available() {
        tracing::info!("chat search skipped: chat is not available");
        return;
    }
    let width = f32::from(app.window_bounds.size.width);
    if app.fullscreen {
        app.fullscreen_chat = true;
    }
    if !app.chat_visible_for(width) || app.chat_amount < 0.999 || app.chat_anim.is_some() {
        app.chat_forced_open = true;
        app.chat_collapsed = false;
        app.chat_open = true;
        app.chat_amount = 1.0;
        app.chat_anim = None;
    }
    app.chat_search_open = true;
    app.chat_search_query.clear();
    app.chat_search_hits.clear();
    app.chat_search_selected = 0;
    tracing::info!(
        rows = app.chat_rows.len(),
        unread = app.chat_unread,
        hidden = app.chat_hidden_recent.len(),
        logins = app.settings.chat_filters.logins.len(),
        "chat search opened"
    );
    app.chat_search_focus.focus(window);
    cx.notify();
}

/// Close the chat search box and drop its query and hits. The keyboard goes
/// back to the shell, so a typed letter cannot land in a field nobody asked
/// for.
pub(super) fn close(
    app: &mut SpectateApp,
    reason: &str,
    window: Option<&mut Window>,
    cx: &mut Context<SpectateApp>,
) {
    if !app.chat_search_open {
        return;
    }
    app.chat_search_open = false;
    app.chat_search_query.clear();
    app.chat_search_hits.clear();
    app.chat_search_selected = 0;
    if let Some(window) = window {
        app.screen_focus.focus(window);
    }
    tracing::info!(reason, "chat search closed");
    cx.notify();
}

/// Type into the search box, move the highlighted hit with Up and Down, and
/// jump to it on Enter, which also closes the box. Escape closes it at once.
pub(super) fn on_key(
    app: &mut SpectateApp,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<SpectateApp>,
) {
    let keystroke = &event.keystroke;
    let key = keystroke.key.to_ascii_lowercase();
    match key.as_str() {
        "escape" => {
            close(app, "escape", Some(window), cx);
            cx.stop_propagation();
            return;
        }
        "enter" => {
            if let Some(id) = app.chat_search_hits.get(app.chat_search_selected).cloned() {
                app.jump_to_chat_message(&id, cx);
                close(app, "enter", Some(window), cx);
            }
        }
        "down" => {
            if !app.chat_search_hits.is_empty() {
                app.chat_search_selected =
                    step(app.chat_search_selected, app.chat_search_hits.len(), false);
                cx.notify();
            }
        }
        "up" => {
            if !app.chat_search_hits.is_empty() {
                app.chat_search_selected =
                    step(app.chat_search_selected, app.chat_search_hits.len(), true);
                cx.notify();
            }
        }
        "backspace" => {
            app.chat_search_query.pop();
            app.chat_search_selected = 0;
            app.rebuild_chat_search(cx);
        }
        _ => {
            if keystroke.modifiers.control
                && !keystroke.modifiers.alt
                && !keystroke.modifiers.platform
                && key == "v"
            {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    app.chat_search_query.push_str(&text);
                    app.chat_search_selected = 0;
                    app.rebuild_chat_search(cx);
                }
            } else if !keystroke.modifiers.control
                && !keystroke.modifiers.alt
                && !keystroke.modifiers.platform
                && let Some(text) = keystroke.key_char.as_deref()
                && !text.chars().any(char::is_control)
            {
                app.chat_search_query.push_str(text);
                app.chat_search_selected = 0;
                app.rebuild_chat_search(cx);
            }
        }
    }
    cx.stop_propagation();
}

#[cfg(test)]
mod tests {
    use super::{PANEL_MAX_HEIGHT, VISIBLE_ROWS, step, visible, window_start};
    use crate::layout::TOP_BAR_HEIGHT;

    #[test]
    fn arrows_step_one_row_and_stop_at_both_ends() {
        assert_eq!(step(0, 5, false), 1);
        assert_eq!(step(1, 5, false), 2);
        assert_eq!(step(2, 5, false), 3);
        assert_eq!(step(3, 5, false), 4);
        assert_eq!(step(4, 5, false), 4);
        assert_eq!(step(4, 5, true), 3);
        assert_eq!(step(1, 5, true), 0);
        assert_eq!(step(0, 5, true), 0);
    }

    #[test]
    fn an_empty_or_shrunken_list_keeps_a_valid_row() {
        assert_eq!(step(0, 0, false), 0);
        assert_eq!(step(3, 0, true), 0);
        assert_eq!(step(0, 1, false), 0);
        assert_eq!(step(0, 1, true), 0);
        assert_eq!(step(9, 3, false), 2);
        assert_eq!(step(9, 3, true), 1);
    }

    #[test]
    fn the_window_keeps_the_selected_row_visible() {
        assert_eq!(window_start(0, 20, 6), 0);
        assert_eq!(window_start(5, 20, 6), 0);
        assert_eq!(window_start(6, 20, 6), 1);
        assert_eq!(window_start(19, 20, 6), 14);
        // A list shorter than one page starts at row zero.
        assert_eq!(window_start(2, 4, 6), 0);
        // No hits and no rows are both safe.
        assert_eq!(window_start(0, 0, 6), 0);
        assert_eq!(window_start(5, 10, 0), 5);
    }

    #[test]
    fn the_visible_range_always_holds_the_selected_row() {
        for total in 0..=100 {
            if total == 0 {
                assert_eq!(visible(0, 0), 0..0);
                continue;
            }
            for selected in 0..total {
                let range = visible(selected, total);
                assert!(range.len() <= VISIBLE_ROWS);
                assert!(range.contains(&selected), "{selected} not in {range:?}");
            }
        }
    }

    #[test]
    fn a_stale_selection_is_clamped_into_the_hits() {
        let range = visible(50, 7);
        assert_eq!(range, 1..7);
    }

    #[test]
    fn the_results_panel_fits_below_the_chat_header_at_both_sizes() {
        const CHAT_HEADER_HEIGHT: f32 = 56.0;
        for height in [480.0, 720.0] {
            let chat_height = height - TOP_BAR_HEIGHT;
            assert!(
                CHAT_HEADER_HEIGHT + PANEL_MAX_HEIGHT <= chat_height,
                "the results panel clips at height {height}"
            );
        }
        assert_eq!(VISIBLE_ROWS, 6);
    }
}
