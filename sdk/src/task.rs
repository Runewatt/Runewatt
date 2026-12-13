//! Drive one future across callbacks, for async protocol stacks.
//!
//! The host calls a plugin only from callbacks, and each must return promptly. A
//! [`Task`] keeps an unfinished future between callbacks and polls it a bounded
//! number of times per callback, usually from [`Plugin::on_timer`](crate::Plugin::on_timer)
//! after new input was queued (see [`udp_ipv6::Inbox`](crate::udp_ipv6::Inbox)).
//! Nothing blocks: a future waiting for input returns `Pending` and is polled
//! again on the next callback. Waiting for time means checking a clock when
//! polled, so schedule a timer at least as often as the finest deadline (timers
//! repeat at most every 100 ms).
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};

/// An unfinished future that survives between callbacks.
pub struct Task<T> {
    future: Option<Pin<Box<dyn Future<Output = T>>>>,
    woken: Arc<Woken>,
    waker: Waker,
}

struct Woken(AtomicBool);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Relaxed);
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl<T> Task<T> {
    pub fn new(future: impl Future<Output = T> + 'static) -> Self {
        let woken = Arc::new(Woken(AtomicBool::new(false)));
        Self { future: Some(Box::pin(future)), waker: Waker::from(woken.clone()), woken }
    }

    /// Polls the future, again while it wakes itself during a poll (one part of it
    /// signalling another), at most `max_polls` times. Returns the output once,
    /// when the future finishes; afterwards the task is [finished](Self::is_finished)
    /// and running it does nothing. An idle future costs one poll.
    pub fn run(&mut self, max_polls: usize) -> Option<T> {
        let future = self.future.as_mut()?;
        let mut cx = Context::from_waker(&self.waker);
        for _ in 0..max_polls.max(1) {
            self.woken.0.store(false, Ordering::Relaxed);
            if let Poll::Ready(out) = future.as_mut().poll(&mut cx) {
                self.future = None;
                return Some(out);
            }
            if !self.woken.0.load(Ordering::Relaxed) {
                break;
            }
        }
        None
    }

    pub fn is_finished(&self) -> bool {
        self.future.is_none()
    }
}

/// Returns `Pending` once, so a long computation can give the rest of the
/// callback back. It wakes itself, so the same [`Task::run`] resumes it while
/// polls remain.
pub async fn yield_now() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn an_idle_future_costs_one_poll_and_keeps_its_state() {
        let polls = Rc::new(Cell::new(0));
        let ready = Rc::new(Cell::new(false));
        let (p, r) = (polls.clone(), ready.clone());
        let mut task = Task::new(async move {
            let before = 7;
            std::future::poll_fn(|_| {
                p.set(p.get() + 1);
                if r.get() { Poll::Ready(()) } else { Poll::Pending }
            })
            .await;
            before * 6
        });
        assert_eq!(task.run(100), None);
        assert_eq!(task.run(100), None);
        assert_eq!(polls.get(), 2, "no spinning on an idle future");
        ready.set(true);
        assert_eq!(task.run(100), Some(42));
        assert!(task.is_finished());
        assert_eq!(task.run(100), None);
        assert_eq!(polls.get(), 3);
    }

    #[test]
    fn self_wakes_are_followed_up_to_the_poll_budget() {
        let polls = Rc::new(Cell::new(0));
        let p = polls.clone();
        let mut task = Task::new(async move {
            loop {
                p.set(p.get() + 1);
                yield_now().await;
            }
        });
        assert_eq!(task.run(5), None::<()>);
        assert_eq!(polls.get(), 5, "bounded by max_polls");
        assert_eq!(task.run(0), None);
        assert_eq!(polls.get(), 6, "always polls at least once");
    }

    #[test]
    fn yield_now_resumes_in_the_same_run() {
        let mut task = Task::new(async {
            yield_now().await;
            yield_now().await;
            1
        });
        assert_eq!(task.run(3), Some(1));
    }
}
