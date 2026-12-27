use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Exponential backoff: `base * 2^(attempt-1)`, capped at `max_delay`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_secs(30),
            max_delay: Duration::from_secs(3600),
        }
    }
}

impl RetryPolicy {
    /// Delay before the run that follows failed attempt number `attempt` (1-based).
    pub fn delay_after(&self, attempt: u32) -> Duration {
        let exp = attempt.saturating_sub(1).min(32);
        let factor = 1u64.checked_shl(exp).unwrap_or(u64::MAX);
        let millis = (self.base_delay.as_millis() as u64).saturating_mul(factor);
        Duration::from_millis(millis).min(self.max_delay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn doubles_then_caps() {
        let p = RetryPolicy {
            max_attempts: 9,
            base_delay: Duration::from_secs(10),
            max_delay: Duration::from_secs(60),
        };
        assert_eq!(p.delay_after(1), Duration::from_secs(10));
        assert_eq!(p.delay_after(2), Duration::from_secs(20));
        assert_eq!(p.delay_after(3), Duration::from_secs(40));
        assert_eq!(p.delay_after(4), Duration::from_secs(60));
    }

    proptest! {
        #[test]
        fn delay_is_monotonic_and_bounded(a in 1u32..200, base in 1u64..10_000, cap in 1u64..100_000) {
            let p = RetryPolicy { max_attempts: 5, base_delay: Duration::from_millis(base), max_delay: Duration::from_millis(cap) };
            prop_assert!(p.delay_after(a) <= p.delay_after(a + 1));
            prop_assert!(p.delay_after(a) <= p.max_delay);
        }
    }
}
