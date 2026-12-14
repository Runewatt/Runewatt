//! Pacing requests to a service that asks for a gentle rate: a token bucket shared by every
//! caller, where a caller that would wait too long is turned away instead of queued.

use parking_lot::Mutex;
use std::time::Duration;
use tokio::time::Instant;

/// At most `burst` requests at once, then one per `every`. A caller waits for its turn, unless
/// that turn is more than `max_wait` away: then [`RateLimit::wait`] says no and takes nothing.
pub struct RateLimit {
    burst: f64,
    every: Duration,
    max_wait: Duration,
    /// Tokens left (negative: turns already promised to waiting callers), as of the instant.
    state: Mutex<(f64, Instant)>,
}

impl RateLimit {
    pub fn new(burst: u32, every: Duration, max_wait: Duration) -> Self {
        let burst = f64::from(burst.max(1));
        Self { burst, every, max_wait, state: Mutex::new((burst, Instant::now())) }
    }

    /// Take a turn: right away, or after a wait. `None` when the wait would be over `max_wait`.
    pub fn reserve(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut g = self.state.lock();
        let (tokens, at) = *g;
        let refilled =
            (tokens + now.saturating_duration_since(at).as_secs_f64() / self.every.as_secs_f64()).min(self.burst);
        let left = refilled - 1.0;
        let wait = if left >= 0.0 { Duration::ZERO } else { self.every.mul_f64(-left) };
        if wait > self.max_wait {
            *g = (refilled, now);
            return None;
        }
        *g = (left, now);
        Some(wait)
    }

    /// Wait for a turn. `false` when it's too far off (nothing is taken).
    pub async fn wait(&self) -> bool {
        match self.reserve() {
            Some(d) if d.is_zero() => true,
            Some(d) => {
                tokio::time::sleep(d).await;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn one_a_second_with_a_short_queue() {
        let l = RateLimit::new(1, Duration::from_secs(1), Duration::from_secs(2));
        assert_eq!(l.reserve(), Some(Duration::ZERO));
        assert_eq!(l.reserve(), Some(Duration::from_secs(1)));
        assert_eq!(l.reserve(), Some(Duration::from_secs(2)));
        // A third waiting caller would wait 3 s: turned away, and it takes nothing.
        assert_eq!(l.reserve(), None);
        assert_eq!(l.reserve(), None);
        tokio::time::advance(Duration::from_secs(3)).await;
        // The promised turns are used up by now; the next is a second after the last.
        assert_eq!(l.reserve(), Some(Duration::ZERO));
        assert_eq!(l.reserve(), Some(Duration::from_secs(1)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_burst_then_the_steady_rate() {
        let l = RateLimit::new(4, Duration::from_millis(250), Duration::from_secs(1));
        for _ in 0..4 {
            assert_eq!(l.reserve(), Some(Duration::ZERO));
        }
        assert_eq!(l.reserve(), Some(Duration::from_millis(250)));
        tokio::time::advance(Duration::from_secs(10)).await;
        // Idle time refills the bucket, never past the burst.
        for _ in 0..4 {
            assert_eq!(l.reserve(), Some(Duration::ZERO));
        }
        assert!(l.reserve().unwrap() > Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_callers_go_one_per_interval() {
        let l = std::sync::Arc::new(RateLimit::new(1, Duration::from_secs(1), Duration::from_secs(5)));
        let start = Instant::now();
        let mut done = Vec::new();
        for _ in 0..3 {
            let l = l.clone();
            done.push(tokio::spawn(async move {
                assert!(l.wait().await);
                Instant::now()
            }));
        }
        let mut at: Vec<Duration> = Vec::new();
        for d in done {
            at.push(d.await.unwrap() - start);
        }
        at.sort();
        assert_eq!(at, [Duration::ZERO, Duration::from_secs(1), Duration::from_secs(2)]);
    }
}
