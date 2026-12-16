//! The clock behind rs-matter's timers (embassy-time).
//!
//! A plugin cannot block or be woken by the host at an arbitrary instant: its
//! futures run from callbacks (see `runewatt_plugin_sdk::task::Task`). So the
//! driver only answers "what time is it" and remembers the earliest deadline a
//! timer asked for. A timer future that is not due yet returns `Pending` and is
//! polled again on the next callback; the driver wakes it at once only when its
//! deadline has already passed, so that one `Task::run` finishes it.
//!
//! In the plugin the clock is the host's (`timers::now_ms`), which the test
//! harness virtualizes. Native unit tests drive a virtual clock instead.
use core::task::Waker;
use std::sync::atomic::{AtomicU64, Ordering};

const TICKS_PER_MS: u64 = embassy_time_driver::TICK_HZ / 1000;

/// The latest time handed out, so the clock never runs backwards even if the
/// host's wall clock is adjusted.
static LAST_MS: AtomicU64 = AtomicU64::new(0);
/// The earliest deadline (in ms) a pending timer is waiting for; `u64::MAX` when none.
static NEXT_DEADLINE_MS: AtomicU64 = AtomicU64::new(u64::MAX);

#[cfg(target_arch = "wasm32")]
fn source_ms() -> u64 {
    runewatt_plugin_sdk::timers::now_ms()
}

#[cfg(not(target_arch = "wasm32"))]
static VIRTUAL_MS: AtomicU64 = AtomicU64::new(1_000);

#[cfg(not(target_arch = "wasm32"))]
fn source_ms() -> u64 {
    VIRTUAL_MS.load(Ordering::SeqCst)
}

/// Native tests: move the virtual clock forward.
#[cfg(not(target_arch = "wasm32"))]
pub fn advance(ms: u64) {
    VIRTUAL_MS.fetch_add(ms, Ordering::SeqCst);
}

/// Monotonic milliseconds.
pub fn now_ms() -> u64 {
    let now = source_ms();
    LAST_MS.fetch_max(now, Ordering::SeqCst).max(now)
}

/// The earliest timer deadline still waited for, in [`now_ms`] terms, and
/// forgets it. Callers re-poll their futures, which re-register what they still
/// wait for.
pub fn take_next_deadline() -> Option<u64> {
    let at = NEXT_DEADLINE_MS.swap(u64::MAX, Ordering::SeqCst);
    (at != u64::MAX).then_some(at)
}

struct Driver;

impl embassy_time_driver::Driver for Driver {
    fn now(&self) -> u64 {
        now_ms().saturating_mul(TICKS_PER_MS)
    }

    fn schedule_wake(&self, at: u64, waker: &Waker) {
        let at_ms = at.div_ceil(TICKS_PER_MS);
        if at_ms <= now_ms() {
            waker.wake_by_ref();
        } else {
            NEXT_DEADLINE_MS.fetch_min(at_ms, Ordering::SeqCst);
        }
    }
}

embassy_time_driver::time_driver_impl!(static DRIVER: Driver = Driver);

/// Native tests that move the shared virtual clock hold this, so that one
/// test's advance cannot make another's timer due early.
#[cfg(test)]
pub(crate) fn clock_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_matter::utils::timers::{Duration, Timer};
    use runewatt_plugin_sdk::task::Task;

    #[test]
    fn a_timer_waits_for_the_clock_without_spinning() {
        let _clock = clock_lock();
        let mut task = Task::new(async { Timer::after(Duration::from_millis(250)).await });
        assert!(task.run(100).is_none());
        assert!(take_next_deadline().is_some_and(|at| at > now_ms()));
        advance(100);
        assert!(task.run(100).is_none(), "not due yet");
        advance(200);
        assert!(task.run(100).is_some());
    }

    #[test]
    fn the_clock_never_runs_backwards() {
        let _clock = clock_lock();
        let a = now_ms();
        advance(5);
        assert!(now_ms() >= a + 5);
    }
}
