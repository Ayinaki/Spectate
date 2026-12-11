//! Retry budget for a local HLS proxy that failed to start or stopped.
//!
//! The retry runs from the ad-break detection edge only: `handle_ad_poll`
//! calls it when `session.in_break` turns from false to true, so one break
//! cannot spend two attempts. This budget caps the attempts across breaks,
//! and a working proxy restores it.

/// Failed starts one playback session may spend on proxy retries.
pub const RETRY_LIMIT: u8 = 3;

/// Counts failed proxy starts so a channel that always fails cannot loop.
#[derive(Debug, Default)]
pub struct ProxyRetry {
    failures: u8,
}

impl ProxyRetry {
    /// True while the session has retry attempts left.
    pub fn can_retry(&self) -> bool {
        self.failures < RETRY_LIMIT
    }

    /// Count one failed proxy start.
    pub fn failed(&mut self) {
        self.failures = self.failures.saturating_add(1);
    }

    /// A running proxy proves the channel works, so the budget is full again.
    pub fn succeeded(&mut self) {
        self.failures = 0;
    }

    /// A new channel or session starts with a full budget.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::{ProxyRetry, RETRY_LIMIT};

    #[test]
    fn three_failures_stop_retries() {
        let mut retry = ProxyRetry::default();
        for _ in 0..RETRY_LIMIT {
            assert!(retry.can_retry());
            retry.failed();
        }
        assert!(!retry.can_retry());
        assert_eq!(RETRY_LIMIT, 3);
    }

    #[test]
    fn a_working_proxy_restores_the_budget() {
        let mut retry = ProxyRetry::default();
        for _ in 0..RETRY_LIMIT {
            retry.failed();
        }
        retry.succeeded();
        assert!(retry.can_retry());
    }

    #[test]
    fn reset_clears_an_exhausted_budget() {
        let mut retry = ProxyRetry::default();
        for _ in 0..RETRY_LIMIT {
            retry.failed();
        }
        retry.reset();
        assert!(retry.can_retry());
    }
}
