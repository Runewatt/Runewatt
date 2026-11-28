//! Keep long-lived loops alive through a panic in the work they do for one event.
//!
//! A background loop (the automation engine, the history recorder, the registries' save
//! thread) is a single task. A bug that panics while handling one event would otherwise end
//! the loop for good, silently, while the server looks healthy: automations stop firing, or
//! nothing is saved again. [`guard`] runs one unit of work, and on a panic logs it and lets
//! the loop carry on with the next event.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

static PANICS: AtomicU64 = AtomicU64::new(0);

/// Run `f`. If it panics, log the panic (the first ten, then every thousandth, so a panic on
/// every event can't flood the log) and return `None`.
///
/// Locks don't poison (`parking_lot`), and shared state is left as the panic left it, as Home
/// Assistant does after an exception in a callback.
pub fn guard<R>(what: &str, f: impl FnOnce() -> R) -> Option<R> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => Some(r),
        Err(p) => {
            record(what, &*p);
            None
        }
    }
}

/// Count and log a panic caught elsewhere (an HTTP handler, a task's `JoinError`), with the
/// same rate limit as [`guard`].
pub fn record(what: &str, payload: &(dyn std::any::Any + Send)) {
    let n = PANICS.fetch_add(1, Relaxed) + 1;
    if n <= 10 || n.is_multiple_of(1000) {
        let msg = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        tracing::error!(panics = n, "{what} panicked: {msg}");
    }
}

/// Panics caught by [`guard`] or passed to [`record`] since the process started (for diagnostics).
pub fn panics() -> u64 {
    PANICS.load(Relaxed)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_panic_is_contained_and_counted() {
        let before = super::panics();
        assert_eq!(super::guard("ok", || 7), Some(7));
        assert_eq!(super::guard("boom", || -> i32 { panic!("bad event") }), None);
        assert!(super::panics() > before);
    }
}
