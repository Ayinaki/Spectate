use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub struct SendBudget {
    max: usize,
    window: Duration,
    sent: VecDeque<Instant>,
}

impl SendBudget {
    pub fn new(max: usize, window: Duration) -> Self {
        Self {
            max,
            window,
            sent: VecDeque::new(),
        }
    }

    /// Drop sends that have left the window and report whether one more fits.
    pub fn ready(&mut self, now: Instant) -> bool {
        self.prune(now);
        self.max > 0 && self.sent.len() < self.max
    }

    /// How long until one more send fits. `None` means one fits now. A zero
    /// budget never fits and has no countdown; `ready` is the check for it.
    pub fn remaining(&mut self, now: Instant) -> Option<Duration> {
        self.prune(now);
        if self.sent.len() < self.max {
            return None;
        }
        let oldest = *self.sent.get(self.sent.len() - self.max)?;
        Some(
            self.window
                .saturating_sub(now.saturating_duration_since(oldest)),
        )
    }

    pub fn mark(&mut self, now: Instant) {
        self.prune(now);
        self.sent.push_back(now);
    }

    /// Give back the most recent slot. A send Twitch refuses never counted
    /// against the window, and the caller only refunds the send that was
    /// refused.
    pub fn refund(&mut self) {
        self.sent.pop_back();
    }

    pub fn reset(&mut self) {
        self.sent.clear();
    }

    fn prune(&mut self, now: Instant) {
        while self
            .sent
            .front()
            .is_some_and(|sent| now.saturating_duration_since(*sent) >= self.window)
        {
            self.sent.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_twenty_sends_in_a_window() {
        let start = Instant::now();
        let mut budget = SendBudget::new(20, Duration::from_secs(30));

        for index in 0..20 {
            let now = start + Duration::from_millis(index * 100);
            assert!(budget.ready(now));
            budget.mark(now);
        }

        assert!(!budget.ready(start + Duration::from_secs(2)));
    }

    #[test]
    fn a_send_returns_after_the_window() {
        let start = Instant::now();
        let mut budget = SendBudget::new(1, Duration::from_secs(30));

        assert!(budget.ready(start));
        budget.mark(start);
        assert!(!budget.ready(start + Duration::from_secs(29)));
        assert!(budget.ready(start + Duration::from_secs(30)));
    }

    #[test]
    fn remaining_counts_down_to_the_next_free_slot() {
        let start = Instant::now();
        let mut budget = SendBudget::new(1, Duration::from_secs(30));

        assert_eq!(budget.remaining(start), None);
        budget.mark(start);
        assert_eq!(
            budget.remaining(start + Duration::from_secs(10)),
            Some(Duration::from_secs(20))
        );
        assert_eq!(budget.remaining(start + Duration::from_secs(30)), None);
    }

    #[test]
    fn remaining_waits_for_the_oldest_send_once_the_window_is_full() {
        let start = Instant::now();
        let mut budget = SendBudget::new(2, Duration::from_secs(30));

        budget.mark(start);
        budget.mark(start + Duration::from_secs(5));
        assert_eq!(
            budget.remaining(start + Duration::from_secs(15)),
            Some(Duration::from_secs(15))
        );
    }

    #[test]
    fn a_refund_frees_the_last_slot() {
        let start = Instant::now();
        let mut budget = SendBudget::new(1, Duration::from_secs(30));

        budget.mark(start);
        assert!(!budget.ready(start));
        budget.refund();
        assert!(budget.ready(start));
    }

    #[test]
    fn a_refund_with_no_sends_is_harmless() {
        let start = Instant::now();
        let mut budget = SendBudget::new(1, Duration::from_secs(30));

        budget.refund();
        assert!(budget.ready(start));
        budget.mark(start);
        assert!(!budget.ready(start));
    }

    #[test]
    fn zero_never_allows_a_send_and_reset_restores_it() {
        let now = Instant::now();
        let mut budget = SendBudget::new(0, Duration::from_secs(30));

        assert!(!budget.ready(now));
        budget.mark(now);
        assert!(!budget.ready(now));

        let mut budget = SendBudget::new(1, Duration::from_secs(30));
        budget.mark(now);
        assert!(!budget.ready(now));
        budget.reset();
        assert!(budget.ready(now));
    }
}
