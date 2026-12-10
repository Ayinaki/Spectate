//! The queue of in-app cards that say a followed channel just came up.
//!
//! The caller feeds this from `live_notice::newly_live` only, so the first good
//! refresh after launch is the baseline and the channels already live then
//! never reach the queue. The queue is a pure state machine: no window, no
//! timer of its own, and no setting. The caller passes the moment in, which
//! keeps the hover and the expiry rules testable without a screen.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How many cards the stack holds. A new card at the limit drops the oldest.
pub const MAX_SHOWN: usize = 3;

/// How long a card rests before it dismisses itself, when no pointer holds it.
pub const LINGER: Duration = Duration::from_secs(8);

/// One card on screen.
#[derive(Clone, Debug)]
struct Shown {
    login: String,
    /// When the card dismisses itself. A hover pushes it back by its length.
    deadline: Instant,
    /// When the pointer arrived, or None when it is away.
    hovered_at: Option<Instant>,
}

/// The cards on screen, oldest first.
#[derive(Default, Debug)]
pub struct Toasts {
    shown: VecDeque<Shown>,
}

impl Toasts {
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    /// The logins on screen, oldest first.
    pub fn logins(&self) -> impl Iterator<Item = &str> {
        self.shown.iter().map(|shown| shown.login.as_str())
    }

    /// Queue a card for a channel that just came up, and say whether it landed.
    /// A login already on screen is left as it is, so a repeated report neither
    /// stacks a second card nor gives the first one more time. At the limit the
    /// oldest card goes to make room.
    pub fn push(&mut self, login: &str, now: Instant) -> bool {
        if self.shown.iter().any(|shown| shown.login == login) {
            return false;
        }
        if self.shown.len() >= MAX_SHOWN {
            self.shown.pop_front();
        }
        self.shown.push_back(Shown {
            login: login.to_string(),
            deadline: now + LINGER,
            hovered_at: None,
        });
        true
    }

    /// Drop a card the viewer closed. False when the login was not on screen.
    pub fn dismiss(&mut self, login: &str) -> bool {
        let before = self.shown.len();
        self.shown.retain(|shown| shown.login != login);
        self.shown.len() != before
    }

    /// Tell the queue that a pointer entered or left a card. A card under the
    /// pointer never expires, and the deadline moves by the time it rested
    /// there. A repeated value changes nothing, which keeps a pointer that
    /// twitches inside the card from moving the deadline twice.
    pub fn hover(&mut self, login: &str, hovered: bool, now: Instant) {
        let Some(shown) = self.shown.iter_mut().find(|shown| shown.login == login) else {
            return;
        };
        match (hovered, shown.hovered_at) {
            (true, None) => shown.hovered_at = Some(now),
            (false, Some(arrived)) => {
                shown.deadline += now.saturating_duration_since(arrived);
                shown.hovered_at = None;
            }
            _ => {}
        }
    }

    /// Drop every card whose time is up and that no pointer holds. True when
    /// the stack changed, so the caller only repaints on a real change.
    pub fn tick(&mut self, now: Instant) -> bool {
        let before = self.shown.len();
        self.shown
            .retain(|shown| shown.deadline > now || shown.hovered_at.is_some());
        self.shown.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::{LINGER, MAX_SHOWN, Toasts};
    use crate::live_notice::newly_live;
    use std::collections::BTreeSet;
    use std::time::{Duration, Instant};

    fn at(seconds: u64) -> Instant {
        Instant::now() + Duration::from_secs(seconds)
    }

    fn logins(toasts: &Toasts) -> Vec<String> {
        toasts.logins().map(str::to_string).collect()
    }

    /// Feed the queue the way the follow refresh does: only the logins that
    /// crossed from offline to live.
    fn feed(
        toasts: &mut Toasts,
        known: &mut Option<BTreeSet<String>>,
        live: &[&str],
        now: Instant,
    ) {
        let live: BTreeSet<String> = live.iter().map(|login| login.to_string()).collect();
        for login in newly_live(known, live) {
            toasts.push(&login, now);
        }
    }

    #[test]
    fn three_cards_stack_oldest_first() {
        let mut toasts = Toasts::default();
        for (index, login) in ["alpha", "bravo", "charlie"].iter().enumerate() {
            assert!(toasts.push(login, at(0)));
            assert_eq!(toasts.len(), index + 1);
        }
        assert_eq!(toasts.len(), MAX_SHOWN);
        assert_eq!(logins(&toasts), ["alpha", "bravo", "charlie"]);
    }

    #[test]
    fn a_fourth_card_drops_the_oldest() {
        let mut toasts = Toasts::default();
        for login in ["alpha", "bravo", "charlie"] {
            toasts.push(login, at(0));
        }

        assert!(toasts.push("delta", at(0)));

        assert_eq!(toasts.len(), MAX_SHOWN);
        assert_eq!(logins(&toasts), ["bravo", "charlie", "delta"]);
    }

    #[test]
    fn the_same_channel_does_not_stack_twice_and_keeps_its_time() {
        let mut toasts = Toasts::default();
        assert!(toasts.push("alpha", at(0)));

        assert!(!toasts.push("alpha", at(5)));
        assert_eq!(toasts.len(), 1);
        // The first card keeps its own deadline, so it still expires at 8 s.
        assert!(toasts.tick(at(8)));
        assert!(toasts.is_empty());
    }

    #[test]
    fn the_launch_refresh_feeds_no_card() {
        let mut toasts = Toasts::default();
        let mut known = None;

        // The first good refresh is the baseline, so the channels that were
        // already live then queue nothing.
        feed(&mut toasts, &mut known, &["alpha", "bravo"], at(0));
        assert!(toasts.is_empty());

        // The next one is the first that can report a change.
        feed(
            &mut toasts,
            &mut known,
            &["alpha", "bravo", "charlie"],
            at(1),
        );
        assert_eq!(logins(&toasts), ["charlie"]);
    }

    #[test]
    fn a_refresh_that_reports_nothing_adds_nothing() {
        let mut toasts = Toasts::default();
        let mut known = Some(BTreeSet::new());

        feed(&mut toasts, &mut known, &[], at(0));
        assert!(toasts.is_empty());
        assert_eq!(toasts.len(), 0);
    }

    #[test]
    fn a_card_expires_at_linger() {
        let mut toasts = Toasts::default();
        toasts.push("alpha", at(0));

        assert!(!toasts.tick(at(7)));
        assert!(toasts.tick(at(8)));
        assert!(toasts.is_empty());
    }

    #[test]
    fn hovering_pauses_the_timer_and_leaving_pushes_the_deadline_back() {
        let mut toasts = Toasts::default();
        toasts.push("alpha", at(0));

        // The pointer arrives two seconds in and rests for ten seconds.
        toasts.hover("alpha", true, at(2));
        assert!(!toasts.tick(at(20)));
        assert_eq!(toasts.len(), 1);

        // Leaving at 12 s pushes the 8 s deadline out by the 10 s hover, so the
        // card now rests until 18 s.
        toasts.hover("alpha", false, at(12));
        assert!(!toasts.tick(at(17)));
        assert!(toasts.tick(at(18)));
    }

    #[test]
    fn a_repeated_hover_does_not_move_the_deadline_twice() {
        let mut toasts = Toasts::default();
        toasts.push("alpha", at(0));

        toasts.hover("alpha", true, at(2));
        toasts.hover("alpha", true, at(5));
        toasts.hover("alpha", false, at(7));

        assert!(!toasts.tick(at(12)));
        assert!(toasts.tick(at(13)));
    }

    #[test]
    fn dismiss_removes_the_card() {
        let mut toasts = Toasts::default();
        toasts.push("alpha", at(0));
        toasts.push("bravo", at(0));

        assert!(toasts.dismiss("alpha"));
        assert_eq!(logins(&toasts), ["bravo"]);
        assert!(!toasts.dismiss("alpha"));
    }

    #[test]
    fn a_pointer_report_for_a_card_that_is_gone_is_ignored() {
        let mut toasts = Toasts::default();
        toasts.push("alpha", at(0));

        toasts.hover("bravo", true, at(1));
        toasts.hover("bravo", false, at(1));

        assert_eq!(toasts.len(), 1);
        assert!(toasts.tick(at(0) + LINGER));
    }
}
