//! Keyboard highlight for the channel search dropdown.
//!
//! The field keeps the keyboard while a search runs, so the popup itself never
//! takes keys. The arrows step from the field into the result list: Down enters
//! on the first row, Up on the last, and both stop at the ends instead of
//! wrapping. The mark is only painted once the list is entered, so typing never
//! looks like a chosen row.

/// The row the keyboard is on in the dropdown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Highlight {
    /// False while the field owns the keyboard, which is every moment the
    /// viewer is typing. Down or Up turns it on.
    active: bool,
    index: usize,
}

impl Highlight {
    pub(super) fn active(&self) -> bool {
        self.active
    }

    pub(super) fn index(&self) -> usize {
        self.index
    }

    /// Down (back = false) enters on the first row; Up (back = true) enters on
    /// the last. Once inside, each press moves one row and stops at the end. A
    /// list that shrank under a stale index clamps before it moves.
    pub(super) fn step(&mut self, back: bool, rows: usize) {
        if rows == 0 {
            self.clear();
            return;
        }
        if !self.active {
            self.active = true;
            self.index = if back { rows - 1 } else { 0 };
            return;
        }
        let current = self.index.min(rows - 1);
        self.index = if back {
            current.saturating_sub(1)
        } else {
            (current + 1).min(rows - 1)
        };
    }

    /// Drop the highlight. A new query or Escape does this; the rows stay, and
    /// Enter goes back to opening the first result the way it did while typing.
    pub(super) fn clear(&mut self) {
        self.active = false;
        self.index = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn down_steps_into_the_list_on_the_first_row() {
        let mut highlight = Highlight::default();
        highlight.step(false, 3);
        assert!(highlight.active());
        assert_eq!(highlight.index(), 0);
    }

    #[test]
    fn up_steps_into_the_list_on_the_last_row() {
        let mut highlight = Highlight::default();
        highlight.step(true, 3);
        assert!(highlight.active());
        assert_eq!(highlight.index(), 2);
    }

    #[test]
    fn the_arrows_walk_one_row_and_stop_at_both_ends() {
        let mut highlight = Highlight::default();
        highlight.step(false, 3);
        highlight.step(false, 3);
        assert_eq!(highlight.index(), 1);
        highlight.step(false, 3);
        highlight.step(false, 3);
        assert_eq!(highlight.index(), 2);
        highlight.step(true, 3);
        highlight.step(true, 3);
        highlight.step(true, 3);
        assert_eq!(highlight.index(), 0);
    }

    #[test]
    fn escape_clears_the_highlight_and_keeps_the_rows() {
        let mut highlight = Highlight::default();
        highlight.step(false, 3);
        highlight.step(false, 3);
        highlight.clear();
        assert!(!highlight.active());
        assert_eq!(highlight.index(), 0);
        // The list stays usable: the next Down enters it again.
        highlight.step(false, 3);
        assert!(highlight.active());
        assert_eq!(highlight.index(), 0);
    }

    #[test]
    fn a_new_query_clears_the_highlight() {
        let mut highlight = Highlight::default();
        highlight.step(true, 4);
        highlight.clear();
        assert!(!highlight.active());
        assert_eq!(highlight.index(), 0);
    }

    #[test]
    fn an_empty_list_cannot_be_entered() {
        let mut highlight = Highlight::default();
        highlight.step(false, 0);
        assert!(!highlight.active());
        assert_eq!(highlight.index(), 0);
        highlight.step(true, 0);
        assert!(!highlight.active());
    }

    #[test]
    fn a_list_that_shrank_clamps_before_it_moves() {
        let mut highlight = Highlight::default();
        highlight.step(true, 6);
        assert_eq!(highlight.index(), 5);
        highlight.step(false, 2);
        assert_eq!(highlight.index(), 1);
    }
}
