//! Keyboard path for the emote picker.
//!
//! The picker is a small dialog over the composer: its search field and grid
//! are the only two keyboard stops, and Tab wraps between them. Opening the
//! picker from a control puts the caret in the search field so typing filters
//! at once; Escape hands the keyboard back to the stop the viewer came from.

use gpui::{Context, KeyDownEvent, Window, point, px};
use spectate_chat::GridKey;

use super::{PICKER_SEARCH_MAX, SpectateApp, picker_scroll_top};

/// One Tab or Shift+Tab between the picker's two stops. The ends wrap, so Tab
/// can never reach the shell behind the picker.
pub(super) fn next_tab(current: Option<usize>, back: bool) -> usize {
    super::modals::step(2, current, back).unwrap_or(0)
}

/// Focus the open picker from a control click or key press. The search field
/// owns the typing keys, and Escape returns to the stop that opened it.
pub(super) fn open_focus(
    app: &mut SpectateApp,
    window: &mut Window,
    cx: &mut Context<SpectateApp>,
) {
    app.emote_picker_return = Some(app.current_focus_stop(window));
    app.emote_picker_hover = None;
    app.emote_picker_search_focus.focus(window);
    cx.notify();
}

/// Move the keyboard between the search field and the grid. Entering from the
/// composer records that stop so Escape can return to it.
pub(super) fn tab_focus(
    app: &mut SpectateApp,
    back: bool,
    window: &mut Window,
    cx: &mut Context<SpectateApp>,
) {
    let current = if app.emote_picker_search_focus.is_focused(window) {
        Some(0)
    } else if app.emote_picker_focus.is_focused(window) {
        Some(1)
    } else {
        app.emote_picker_return = Some(app.current_focus_stop(window));
        None
    };
    let next = next_tab(current, back);
    app.emote_picker_hover = None;
    if next == 0 {
        app.emote_picker_search_focus.focus(window);
    } else {
        keep_selected_visible(app);
        app.emote_picker_focus.focus(window);
    }
    cx.notify();
}

/// Scroll the grid the least distance that keeps the selected cell inside the
/// visible rows. The columns come from the last paint, which matches the row
/// the viewer sees.
fn keep_selected_visible(app: &mut SpectateApp) {
    let Some(query) = app.emote_picker_query() else {
        return;
    };
    let sections = app.emote_picker_sections(&query);
    let total: usize = sections.iter().map(|section| section.emotes.len()).sum();
    if total == 0 {
        return;
    }
    let columns = app.emote_picker_columns.get().max(1);
    let selected = app.emote_picker_selected.min(total - 1);
    let top = picker_scroll_top(
        sections.as_slice(),
        selected,
        columns,
        app.emote_picker_panel.get(),
        app.emote_picker_scroll.offset(),
    );
    app.emote_picker_selected = selected;
    app.emote_picker_scroll.set_offset(point(px(0.0), px(-top)));
}

/// The search field's keys. Text filters the grid, the arrows move its
/// selection, Enter picks, and Escape closes. Tab stays inside the picker.
pub(super) fn on_search_key(
    app: &mut SpectateApp,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<SpectateApp>,
) {
    let key = event.keystroke.key.as_str();
    let grid_key = match key {
        "left" => Some(GridKey::Left),
        "right" => Some(GridKey::Right),
        "up" => Some(GridKey::Up),
        "down" => Some(GridKey::Down),
        _ => None,
    };
    if let Some(grid_key) = grid_key {
        app.emote_picker_hover = None;
        app.move_emote_picker(grid_key, cx);
        cx.stop_propagation();
        return;
    }
    if key.eq_ignore_ascii_case("enter") {
        app.picker_enter_action(window, cx);
        cx.stop_propagation();
        return;
    }
    if key.eq_ignore_ascii_case("tab") {
        tab_focus(app, event.keystroke.modifiers.shift, window, cx);
        cx.stop_propagation();
        return;
    }
    if key.eq_ignore_ascii_case("escape") {
        app.emote_picker_escape(window, cx);
        cx.stop_propagation();
        return;
    }
    if key.eq_ignore_ascii_case("backspace") {
        if app.emote_picker_search.pop().is_some() {
            app.reset_emote_picker_view();
            cx.notify();
        }
        cx.stop_propagation();
        return;
    }
    if event.keystroke.modifiers.control
        || event.keystroke.modifiers.alt
        || event.keystroke.modifiers.platform
    {
        return;
    }
    if let Some(text) = event.keystroke.key_char.as_deref()
        && !text.chars().any(char::is_control)
        && app.emote_picker_search.chars().count() < PICKER_SEARCH_MAX
    {
        app.emote_picker_search.push_str(text);
        app.reset_emote_picker_view();
        cx.notify();
    }
    cx.stop_propagation();
}

/// The grid's keys. The arrows move its cells, Enter picks one, Escape closes
/// the row, and Tab wraps back to the search field.
pub(super) fn on_grid_key(
    app: &mut SpectateApp,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<SpectateApp>,
) {
    let key = event.keystroke.key.as_str();
    let grid_key = match key {
        "left" => Some(GridKey::Left),
        "right" => Some(GridKey::Right),
        "up" => Some(GridKey::Up),
        "down" => Some(GridKey::Down),
        _ => None,
    };
    if let Some(grid_key) = grid_key {
        app.emote_picker_hover = None;
        app.move_emote_picker(grid_key, cx);
        cx.stop_propagation();
        return;
    }
    if key.eq_ignore_ascii_case("enter") {
        if app.picker_enter_action(window, cx) {
            cx.stop_propagation();
        }
        return;
    }
    if key.eq_ignore_ascii_case("tab") {
        tab_focus(app, event.keystroke.modifiers.shift, window, cx);
        cx.stop_propagation();
        return;
    }
    if key.eq_ignore_ascii_case("escape") {
        app.emote_picker_escape(window, cx);
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, px};
    use spectate_chat::{PICKER_CELL, PICKER_GRID_MAX, grid_columns};

    use super::super::{
        COMPOSER_LINE_HEIGHT, COMPOSER_MAX_LINES, COMPOSER_PAD_Y, PICKER_FOOTER_HEIGHT, PICKER_GAP,
        PICKER_HEADER_HEIGHT, PICKER_INSET, PICKER_NAME_HEIGHT, PICKER_NOTICE_HEIGHT,
        PICKER_PADDING, PICKER_PANEL_HEIGHT, PICKER_RAIL_WIDTH, PICKER_ROWS, PICKER_ROWS_MAX,
        PICKER_SEARCH_HEIGHT, PickerSection, picker_rows,
    };
    use super::*;
    use crate::layout::TOP_BAR_HEIGHT;

    /// The popup's full height: search row, main padding, the grid at the rows
    /// this column gets, the selected name line, the optional notice line, and
    /// the footer hints.
    fn panel_height(chat_height: f32, composer_row_height: f32, notice: bool) -> f32 {
        PICKER_PADDING
            + PICKER_SEARCH_HEIGHT
            + PICKER_PADDING * 2.0
            + PICKER_CELL * picker_rows(chat_height, composer_row_height) as f32
            + PICKER_NAME_HEIGHT
            + if notice { PICKER_NOTICE_HEIGHT } else { 0.0 }
            + PICKER_FOOTER_HEIGHT
    }

    /// The top edge of the picker in a chat column of `chat_height`, relative
    /// to the column top. A negative value means the top of the popup is clipped.
    fn panel_top(chat_height: f32, composer_row_height: f32, notice: bool) -> f32 {
        chat_height
            - (composer_row_height + PICKER_INSET + PICKER_GAP)
            - panel_height(chat_height, composer_row_height, notice)
    }

    #[test]
    fn tab_wraps_between_the_two_picker_stops() {
        assert_eq!(next_tab(None, false), 0);
        assert_eq!(next_tab(None, true), 1);
        assert_eq!(next_tab(Some(0), false), 1);
        assert_eq!(next_tab(Some(1), false), 0);
        assert_eq!(next_tab(Some(0), true), 1);
        assert_eq!(next_tab(Some(1), true), 0);
        // A stale index clamps to the last stop before it moves.
        assert_eq!(next_tab(Some(9), false), 0);
        assert_eq!(next_tab(Some(9), true), 0);
    }

    fn worst_composer_row() -> f32 {
        let lines = COMPOSER_MAX_LINES as f32;
        let scroll_height = lines * COMPOSER_LINE_HEIGHT + 2.0;
        (scroll_height + COMPOSER_PAD_Y * 2.0 + 2.0).max(30.0)
    }

    #[test]
    fn the_picker_stays_on_screen_at_both_window_sizes() {
        let composer = worst_composer_row();
        for (width, height) in [(640.0, 480.0), (1280.0, 720.0)] {
            let chat_height = height - TOP_BAR_HEIGHT;
            let top = panel_top(chat_height, composer, true);
            assert!(
                top >= 0.0,
                "the picker clips at {width}x{height}: top {top}"
            );
        }
    }

    /// A taller column gets a taller grid, never fewer rows than the minimum
    /// and never more than the maximum.
    #[test]
    fn the_picker_grows_with_the_chat_column() {
        let composer = worst_composer_row();
        let small = picker_rows(480.0 - TOP_BAR_HEIGHT, composer);
        let large = picker_rows(720.0 - TOP_BAR_HEIGHT, composer);
        assert_eq!(picker_rows(100.0, composer), PICKER_ROWS);
        assert!(large > small, "{large} rows at 720 vs {small} at 480");
        assert_eq!(picker_rows(4000.0, composer), PICKER_ROWS_MAX);
    }

    #[test]
    fn the_selected_cell_stays_visible_in_the_narrow_picker() {
        let mut set = spectate_chat::EmoteSet::default();
        for index in 0..60 {
            set.insert(spectate_chat::Emote::twitch(
                &index.to_string(),
                &format!("Emote{index:02}"),
            ));
        }
        let sections: Vec<PickerSection> =
            spectate_chat::emote_sections("", &[], &[("Channel", &set)], PICKER_GRID_MAX)
                .into_iter()
                .map(|section| PickerSection {
                    label: section.label,
                    emotes: section.emotes.into_iter().cloned().collect(),
                })
                .collect();
        let chat_width = crate::layout::CHAT_COMPACT_WIDTH;
        let columns = grid_columns(
            (chat_width - PICKER_INSET * 2.0 - PICKER_RAIL_WIDTH - PICKER_PADDING * 2.0).max(1.0),
        );
        assert!(columns > 0);
        for selected in 0..60 {
            let top = picker_scroll_top(
                &sections,
                selected,
                columns,
                PICKER_PANEL_HEIGHT,
                point(px(0.0), px(0.0)),
            );
            let cell_top = PICKER_HEADER_HEIGHT + (selected / columns) as f32 * PICKER_CELL;
            assert!(
                cell_top >= top && cell_top + PICKER_CELL <= top + PICKER_PANEL_HEIGHT,
                "cell {selected} is outside the visible page at scroll {top}"
            );
        }
    }
}
