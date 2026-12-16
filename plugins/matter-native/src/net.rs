//! rs-matter's `NetworkSend`/`NetworkReceive` over scoped IPv6 UDP.
//!
//! Receives come from the SDK's bounded [`Inbox`]: the stack waits on it
//! without consuming a datagram, and a dropped receive future loses nothing.
//! The plugin pumps the inbox at the start of each callback and then runs the
//! stack's task for a bounded number of polls, so the stack never blocks a
//! callback and a flood is spread over callbacks.
//!
//! Only `Address::Udp` with an IPv6 socket address is sent; the interface scope
//! travels both ways, so identical link-local addresses on different
//! interfaces stay distinct. rs-matter ends its whole transport loop on a
//! receive error, so a datagram that cannot be delivered (larger than the
//! stack's buffer, or from an endpoint that does not parse) is dropped and
//! counted here instead.
use core::net::{Ipv6Addr, SocketAddr, SocketAddrV6};
use rs_matter::error::{Error, ErrorCode};
use rs_matter::transport::network::{Address, NetworkReceive, NetworkSend};
use runewatt_plugin_sdk::udp_ipv6::{Endpoint, Inbox, Receive, UdpSocket};
use std::cell::Cell;
use std::rc::Rc;

/// A socket that can also send; [`UdpSocket`] in the plugin.
pub trait Datagrams: Receive {
    fn send(&self, to: &Endpoint, data: &[u8]) -> runewatt_plugin_sdk::Result<()>;
}

impl Datagrams for UdpSocket {
    fn send(&self, to: &Endpoint, data: &[u8]) -> runewatt_plugin_sdk::Result<()> {
        self.send_to(to, data)
    }
}

#[derive(Default)]
pub struct Counters {
    pub sent: Cell<u64>,
    pub send_failed: Cell<u64>,
    pub received: Cell<u64>,
    pub dropped: Cell<u64>,
}

/// One handle to a shared inbox; clone it for the send and receive halves.
pub struct MatterUdp<S> {
    inbox: Rc<Inbox<S>>,
    counters: Rc<Counters>,
}

impl<S> Clone for MatterUdp<S> {
    fn clone(&self) -> Self {
        Self { inbox: self.inbox.clone(), counters: self.counters.clone() }
    }
}

impl<S: Datagrams> MatterUdp<S> {
    pub fn new(inbox: Rc<Inbox<S>>) -> Self {
        Self { inbox, counters: Rc::default() }
    }
    pub fn inbox(&self) -> &Inbox<S> {
        &self.inbox
    }
    pub fn counters(&self) -> &Counters {
        &self.counters
    }
}

/// The scoped endpoint for a Matter address, or `None` for anything other than
/// UDP over IPv6 (IPv4, TCP and BLE are not carried by this transport).
pub fn endpoint(addr: &Address) -> Option<Endpoint> {
    match addr {
        Address::Udp(SocketAddr::V6(v6)) if v6.ip().to_ipv4_mapped().is_none() => {
            Some(Endpoint { address: v6.ip().to_string(), port: v6.port(), scope_id: v6.scope_id() })
        }
        _ => None,
    }
}

/// The Matter address for a scoped endpoint.
pub fn address(ep: &Endpoint) -> Option<Address> {
    let ip: Ipv6Addr = ep.address.parse().ok()?;
    Some(Address::Udp(SocketAddr::V6(SocketAddrV6::new(ip, ep.port, 0, ep.scope_id))))
}

impl<S: Datagrams> NetworkSend for MatterUdp<S> {
    async fn send_to(&mut self, data: &[u8], addr: Address) -> Result<(), Error> {
        let Some(to) = endpoint(&addr) else {
            self.counters.send_failed.set(self.counters.send_failed.get() + 1);
            return Err(ErrorCode::InvalidPeerAddr.into());
        };
        match self.inbox.socket().send(&to, data) {
            Ok(()) => {
                self.counters.sent.set(self.counters.sent.get() + 1);
                Ok(())
            }
            // Denied, rate-limited or unreachable: the exchange retransmits
            // or times out. The packet itself is never logged.
            Err(_) => {
                self.counters.send_failed.set(self.counters.send_failed.get() + 1);
                Err(ErrorCode::NoNetworkInterface.into())
            }
        }
    }
}

impl<S: Datagrams> NetworkReceive for MatterUdp<S> {
    async fn wait_available(&mut self) -> Result<(), Error> {
        self.inbox.wait_available().await;
        Ok(())
    }

    async fn recv_from(&mut self, buffer: &mut [u8]) -> Result<(usize, Address), Error> {
        loop {
            if let Ok((len, from)) = self.inbox.recv_from(buffer).await
                && let Some(addr) = address(&from)
            {
                self.counters.received.set(self.counters.received.get() + 1);
                return Ok((len, addr));
            }
            self.counters.dropped.set(self.counters.dropped.get() + 1);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use runewatt_plugin_sdk::task::Task;
    use runewatt_plugin_sdk::udp_ipv6::{Datagram, Limits};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Waker};

    /// An in-memory socket: what the host holds for us, and what we sent.
    #[derive(Default)]
    pub struct Fake {
        pub waiting: RefCell<VecDeque<Datagram>>,
        pub sent: RefCell<Vec<(Endpoint, Vec<u8>)>>,
        pub refuse: Cell<bool>,
    }

    /// A shared handle to a [`Fake`], so a test keeps one while the inbox owns another.
    #[derive(Clone)]
    pub struct FakeSocket(pub Rc<Fake>);

    impl std::ops::Deref for FakeSocket {
        type Target = Fake;
        fn deref(&self) -> &Fake {
            &self.0
        }
    }

    impl Receive for FakeSocket {
        fn try_receive(&self, _max: u32) -> runewatt_plugin_sdk::Result<Option<Datagram>> {
            Ok(self.waiting.borrow_mut().pop_front())
        }
    }

    impl Datagrams for FakeSocket {
        fn send(&self, to: &Endpoint, data: &[u8]) -> runewatt_plugin_sdk::Result<()> {
            if self.refuse.get() {
                return Err(runewatt_plugin_sdk::Error::invalid("denied"));
            }
            self.sent.borrow_mut().push((to.clone(), data.to_vec()));
            Ok(())
        }
    }

    pub fn ep(address: &str, port: u16, scope_id: u32) -> Endpoint {
        Endpoint { address: address.into(), port, scope_id }
    }

    fn make(limits: Limits) -> (FakeSocket, MatterUdp<FakeSocket>) {
        let fake = FakeSocket(Rc::default());
        (fake.clone(), MatterUdp::new(Rc::new(Inbox::new(fake, limits))))
    }

    fn queue(fake: &Fake, from: Endpoint, data: &[u8]) {
        fake.waiting.borrow_mut().push_back(Datagram { source: from, data: data.to_vec() });
    }

    #[test]
    fn scope_survives_both_directions_and_only_ipv6_udp_is_sent() {
        let (fake, mut udp) = make(Limits::default());
        let a = Address::Udp(SocketAddr::V6(SocketAddrV6::new("fe80::1".parse().unwrap(), 5540, 0, 12)));
        let b = Address::Udp(SocketAddr::V6(SocketAddrV6::new("fe80::1".parse().unwrap(), 5540, 0, 13)));
        let mut cx = Context::from_waker(Waker::noop());
        for addr in [a, b] {
            assert!(pin!(udp.send_to(b"x", addr)).poll(&mut cx).is_ready());
        }
        let sent = fake.sent.borrow().iter().map(|(e, _)| e.scope_id).collect::<Vec<_>>();
        assert_eq!(sent, [12, 13], "same address, two interfaces");
        for addr in [
            Address::Udp("192.168.1.2:5540".parse().unwrap()),
            Address::Udp("[::ffff:192.168.1.2]:5540".parse().unwrap()),
            Address::Tcp("[fe80::1%12]:5540".parse().unwrap()),
        ] {
            let r = pin!(udp.send_to(b"x", addr)).poll(&mut cx);
            assert!(matches!(r, std::task::Poll::Ready(Err(_))), "{addr}");
        }
        assert_eq!(fake.sent.borrow().len(), 2);
        assert_eq!(udp.counters().send_failed.get(), 3);

        queue(&fake, ep("fe80::1", 5540, 13), b"reply");
        udp.inbox().pump().unwrap();
        let mut buf = [0u8; 64];
        let std::task::Poll::Ready(Ok((n, from))) = pin!(udp.recv_from(&mut buf)).poll(&mut cx) else {
            panic!("a queued datagram is delivered at once")
        };
        assert_eq!((&buf[..n], from), (&b"reply"[..], b));
    }

    #[test]
    fn a_refused_send_is_an_error_for_the_exchange_not_a_panic() {
        let (fake, mut udp) = make(Limits::default());
        fake.refuse.set(true);
        let mut cx = Context::from_waker(Waker::noop());
        let addr = address(&ep("fd00::5", 5540, 0)).unwrap();
        assert!(matches!(pin!(udp.send_to(b"x", addr)).poll(&mut cx), std::task::Poll::Ready(Err(_))));
    }

    #[test]
    fn undeliverable_datagrams_are_dropped_without_ending_the_stack() {
        let (fake, mut udp) = make(Limits::default());
        queue(&fake, ep("fe80::1", 5540, 1), &[1; 100]);
        queue(&fake, ep("not an address", 5540, 1), b"bad source");
        queue(&fake, ep("fe80::2", 5540, 1), b"ok");
        udp.inbox().pump().unwrap();
        let mut buf = [0u8; 10];
        let mut cx = Context::from_waker(Waker::noop());
        let std::task::Poll::Ready(Ok((n, from))) = pin!(udp.recv_from(&mut buf)).poll(&mut cx) else {
            panic!("the good datagram still arrives")
        };
        assert_eq!(&buf[..n], b"ok");
        assert_eq!(endpoint(&from).unwrap().address, "fe80::2");
        assert_eq!(udp.counters().dropped.get(), 2);
    }

    #[test]
    fn waiting_and_cancelled_receives_lose_nothing() {
        let (fake, udp) = make(Limits::default());
        let mut cx = Context::from_waker(Waker::noop());
        let mut buf = [0u8; 64];
        {
            let mut r = udp.clone();
            let recv = pin!(r.recv_from(&mut buf));
            assert!(recv.poll(&mut cx).is_pending(), "an empty inbox yields");
        }
        queue(&fake, ep("fe80::1", 5540, 1), b"one");
        udp.inbox().pump().unwrap();
        for _ in 0..3 {
            let mut r = udp.clone();
            assert!(pin!(r.wait_available()).poll(&mut cx).is_ready());
        }
        {
            // Cancelled after waiting: still queued.
            let mut r = udp.clone();
            let _ = pin!(r.wait_available()).poll(&mut cx);
        }
        assert_eq!(udp.inbox().len(), 1);
        let mut r = udp.clone();
        assert!(pin!(r.recv_from(&mut buf)).poll(&mut cx).is_ready());
        assert!(udp.inbox().is_empty());
    }

    #[test]
    fn a_flood_is_spread_over_callbacks_by_the_pump_budget() {
        let (fake, udp) = make(Limits { packets: 16, bytes: usize::MAX, per_pump: 4 });
        for i in 0..40u8 {
            queue(&fake, ep("fe80::1", 5540, 1), &[i]);
        }
        let got = Rc::new(Cell::new(0u32));
        let (mut r, g) = (udp.clone(), got.clone());
        let mut task = Task::new(async move {
            let mut buf = [0u8; 8];
            loop {
                r.wait_available().await.unwrap();
                r.recv_from(&mut buf).await.unwrap();
                g.set(g.get() + 1);
            }
        });
        let mut callbacks = 0;
        while got.get() < 40 {
            udp.inbox().pump().unwrap();
            let before = got.get();
            let _: Option<()> = task.run(64);
            assert!(got.get() - before <= 4, "one callback handles at most the budget");
            callbacks += 1;
            assert!(callbacks < 100);
        }
        assert_eq!(callbacks, 10);
        assert!(fake.waiting.borrow().is_empty());
    }
}
