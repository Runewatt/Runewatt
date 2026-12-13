//! A bounded receive queue that async protocol stacks can wait on.
//!
//! [`Inbox::pump`] moves datagrams the host already holds into a queue without
//! waiting, up to its packet and byte bounds; call it at the start of each
//! callback, then run the protocol's [`Task`](crate::task::Task). The futures
//! from [`Inbox::wait_available`] and [`Inbox::recv_from`] never wait on the
//! host: on an empty queue they return `Pending`, and they take a datagram only
//! when they complete, so dropping either loses nothing. Each pump also renews
//! a per-callback delivery budget, so a flood of datagrams cannot keep one
//! callback busy; what is left waits for the next callback.
use super::{Datagram, Endpoint, UdpSocket};
use crate::{Error, Result};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::{Future, poll_fn};
use std::task::Poll;
use std::time::Duration;

/// The largest datagram the host returns.
pub const MAX_DATAGRAM: usize = 2048;

/// Where an [`Inbox`] takes datagrams from; [`UdpSocket`] in a plugin.
pub trait Receive {
    /// One whole datagram of at most `max` bytes, if one is waiting now.
    fn try_receive(&self, max: u32) -> Result<Option<Datagram>>;
}

impl Receive for UdpSocket {
    fn try_receive(&self, max: u32) -> Result<Option<Datagram>> {
        self.receive(max, Duration::ZERO)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Datagrams held at once.
    pub packets: usize,
    /// Payload bytes held at once; a pump stops while a largest datagram would
    /// not fit, leaving the rest with the host.
    pub bytes: usize,
    /// Datagrams handed out between two pumps.
    pub per_pump: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { packets: 16, bytes: 16 * MAX_DATAGRAM, per_pump: 8 }
    }
}

pub struct Inbox<S = UdpSocket> {
    socket: S,
    limits: Limits,
    state: RefCell<State>,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Datagram>,
    bytes: usize,
    left: usize,
}

impl<S: Receive> Inbox<S> {
    pub fn new(socket: S, limits: Limits) -> Self {
        Self { socket, limits, state: RefCell::default() }
    }

    pub fn socket(&self) -> &S {
        &self.socket
    }

    /// Queues datagrams the host holds now, within the bounds, and renews the
    /// delivery budget. Returns how many were queued.
    pub fn pump(&self) -> Result<usize> {
        let mut st = self.state.borrow_mut();
        st.left = self.limits.per_pump;
        let mut queued = 0;
        while st.queue.len() < self.limits.packets && st.bytes + MAX_DATAGRAM <= self.limits.bytes {
            let Some(d) = self.socket.try_receive(MAX_DATAGRAM as u32)? else { break };
            st.bytes += d.data.len();
            st.queue.push_back(d);
            queued += 1;
        }
        Ok(queued)
    }

    pub fn len(&self) -> usize {
        self.state.borrow().queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Completes when a datagram can be received in this callback. Takes nothing.
    pub fn wait_available(&self) -> impl Future<Output = ()> + '_ {
        poll_fn(|_| if self.deliverable() { Poll::Ready(()) } else { Poll::Pending })
    }

    /// Copies the oldest datagram into `buf` and returns its length and source.
    /// A datagram larger than `buf` is discarded with an error, so it cannot block
    /// the queue.
    pub fn recv_from<'a>(&'a self, buf: &'a mut [u8]) -> impl Future<Output = Result<(usize, Endpoint)>> + 'a {
        poll_fn(move |_| match self.try_recv(buf) {
            Some(r) => Poll::Ready(r),
            None => Poll::Pending,
        })
    }

    /// [`recv_from`](Self::recv_from) without waiting: `None` when nothing is deliverable.
    pub fn try_recv(&self, buf: &mut [u8]) -> Option<Result<(usize, Endpoint)>> {
        if !self.deliverable() {
            return None;
        }
        let mut st = self.state.borrow_mut();
        let d = st.queue.pop_front()?;
        st.bytes -= d.data.len();
        st.left -= 1;
        Some(if d.data.len() > buf.len() {
            Err(Error::invalid(format!("{}-byte datagram exceeds the {}-byte buffer", d.data.len(), buf.len())))
        } else {
            buf[..d.data.len()].copy_from_slice(&d.data);
            Ok((d.data.len(), d.source))
        })
    }

    fn deliverable(&self) -> bool {
        let st = self.state.borrow();
        st.left > 0 && !st.queue.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::Task;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[derive(Default)]
    struct Fake {
        waiting: RefCell<VecDeque<Datagram>>,
        fail: Cell<bool>,
    }

    impl Receive for Rc<Fake> {
        fn try_receive(&self, max: u32) -> Result<Option<Datagram>> {
            assert_eq!(max as usize, MAX_DATAGRAM);
            if self.fail.get() {
                return Err(Error::invalid("socket closed"));
            }
            Ok(self.waiting.borrow_mut().pop_front())
        }
    }

    fn dgram(n: u8, len: usize) -> Datagram {
        Datagram { source: Endpoint { address: "fe80::1".into(), port: 5540, scope_id: n as u32 }, data: vec![n; len] }
    }

    fn make(limits: Limits, n: u8, len: usize) -> (Rc<Fake>, Rc<Inbox<Rc<Fake>>>) {
        let fake = Rc::new(Fake::default());
        fake.waiting.borrow_mut().extend((0..n).map(|i| dgram(i, len)));
        (fake.clone(), Rc::new(Inbox::new(fake, limits)))
    }

    #[test]
    fn pumps_within_the_packet_and_byte_bounds() {
        let (fake, inbox) = make(Limits { packets: 3, ..Limits::default() }, 5, 10);
        assert_eq!(inbox.pump().unwrap(), 3);
        assert_eq!(fake.waiting.borrow().len(), 2, "the rest stays with the host");
        let (fake, inbox) = make(Limits { packets: 10, bytes: MAX_DATAGRAM + 1100, per_pump: 10 }, 5, 1000);
        assert_eq!(inbox.pump().unwrap(), 2, "room is kept for a largest datagram");
        assert_eq!(fake.waiting.borrow().len(), 3);
        let mut buf = [0; MAX_DATAGRAM];
        inbox.try_recv(&mut buf).unwrap().unwrap();
        assert_eq!(inbox.pump().unwrap(), 1);
    }

    #[test]
    fn waiting_takes_nothing_and_dropped_futures_lose_nothing() {
        let (_, inbox) = make(Limits::default(), 0, 0);
        let mut buf = [0u8; 64];
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        {
            let mut recv = std::pin::pin!(inbox.recv_from(&mut buf));
            assert!(recv.as_mut().poll(&mut cx).is_pending(), "an empty queue yields");
        }
        inbox.socket().waiting.borrow_mut().push_back(dgram(4, 3));
        inbox.pump().unwrap();
        for _ in 0..3 {
            let mut wait = std::pin::pin!(inbox.wait_available());
            assert!(wait.as_mut().poll(&mut cx).is_ready());
        }
        assert_eq!(inbox.len(), 1, "wait_available takes nothing");
        let (n, from) = inbox.try_recv(&mut buf).unwrap().unwrap();
        assert_eq!((n, from.scope_id, &buf[..n]), (3, 4, &[4u8, 4, 4][..]));
        assert!(inbox.is_empty());
    }

    #[test]
    fn a_flood_is_handed_out_a_budget_per_pump_in_order() {
        let (_, inbox) = make(Limits { packets: 16, bytes: usize::MAX, per_pump: 3 }, 10, 1);
        let got = Rc::new(RefCell::new(vec![]));
        let (ib, g) = (inbox.clone(), got.clone());
        let mut task = Task::new(async move {
            let mut buf = [0u8; 8];
            loop {
                ib.wait_available().await;
                let (_, from) = ib.recv_from(&mut buf).await.unwrap();
                g.borrow_mut().push(from.scope_id);
            }
        });
        inbox.pump().unwrap();
        task.run(100);
        assert_eq!(*got.borrow(), [0, 1, 2]);
        task.run(100);
        assert_eq!(got.borrow().len(), 3, "no more until the next pump");
        inbox.pump().unwrap();
        task.run(100);
        assert_eq!(*got.borrow(), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn an_oversized_datagram_is_dropped_with_an_error() {
        let (_, inbox) = make(Limits::default(), 2, 20);
        inbox.pump().unwrap();
        let mut small = [0u8; 10];
        assert!(inbox.try_recv(&mut small).unwrap().is_err());
        assert_eq!(inbox.len(), 1);
        let mut buf = [0u8; 20];
        assert_eq!(inbox.try_recv(&mut buf).unwrap().unwrap().0, 20);
    }

    #[test]
    fn host_errors_reach_the_pump_caller() {
        let (fake, inbox) = make(Limits::default(), 1, 1);
        fake.fail.set(true);
        assert!(inbox.pump().is_err());
        assert!(inbox.try_recv(&mut [0u8; 4]).is_none());
    }
}
