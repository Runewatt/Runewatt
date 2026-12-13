use super::*;
use crate::net::{ScopedDatagrams, ScopedReceived};
use crate::{Udp6Datagram, Udp6Endpoint};
use std::net::SocketAddrV6;

#[derive(Default)]
struct State {
    devices: BTreeMap<SocketAddrV6, UdpDevice>,
    sent: Vec<Udp6Datagram>,
    queues: HashMap<u16, VecDeque<ScopedReceived>>,
    next_port: u16,
    delay: Duration,
}
#[derive(Clone, Default)]
pub struct FakeUdp6(Arc<Mutex<State>>);
impl FakeUdp6 {
    /// Sent datagrams in order; `source` is the destination the plugin sent to.
    pub fn sent(&self) -> Vec<Udp6Datagram> {
        self.0.lock().unwrap().sent.clone()
    }
    pub fn inject(&self, local_port: u16, source: Udp6Endpoint, data: &[u8]) {
        if let Some(q) = self.0.lock().unwrap().queues.get_mut(&local_port)
            && q.len() < 256
        {
            q.push_back((source.socket_addr().expect("scoped IPv6 endpoint"), data.into()));
        }
    }
    /// Delay a read up to its requested timeout, allowing cancellation/lifecycle tests.
    pub fn receive_delay(&self, delay: Duration) {
        self.0.lock().unwrap().delay = delay;
    }
    pub fn bound_ports(&self) -> Vec<u16> {
        self.0.lock().unwrap().queues.keys().copied().collect()
    }
    pub(super) fn bind(&self, port: u16) -> Result<Box<dyn ScopedDatagrams>, LanError> {
        let mut st = self.0.lock().unwrap();
        let port = if port == 0 {
            st.next_port = st
                .next_port
                .max(49151)
                .checked_add(1)
                .ok_or_else(|| LanError::LimitExceeded("fake ports exhausted".into()))?;
            st.next_port
        } else {
            port
        };
        if st.queues.contains_key(&port) {
            return Err(LanError::Conflict("IPv6 UDP port is in use".into()));
        }
        st.queues.insert(port, VecDeque::new());
        Ok(Box::new(Datagrams6 { net: self.clone(), port }))
    }
}
impl FakeNet {
    pub fn udp6(
        self,
        address: &str,
        port: u16,
        scope_id: u32,
        f: impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static,
    ) -> Self {
        let address =
            Udp6Endpoint { address: address.into(), port, scope_id }.socket_addr().expect("scoped IPv6 endpoint");
        self.udp6.0.lock().unwrap().devices.insert(address, Box::new(f));
        self
    }
    pub fn udp6_handle(&self) -> FakeUdp6 {
        self.udp6.clone()
    }
}
struct Datagrams6 {
    net: FakeUdp6,
    port: u16,
}
impl Drop for Datagrams6 {
    fn drop(&mut self) {
        self.net.0.lock().unwrap().queues.remove(&self.port);
    }
}
impl ScopedDatagrams for Datagrams6 {
    fn local_port(&self) -> u16 {
        self.port
    }
    fn send_to(&mut self, destination: SocketAddrV6, data: &[u8]) -> Result<(), LanError> {
        let mut st = self.net.0.lock().unwrap();
        st.sent.push(Udp6Datagram { source: destination.into(), data: data.into() });
        if let Some(f) = st.devices.get_mut(&destination) {
            let replies = f(data);
            let q = st.queues.get_mut(&self.port).unwrap();
            let available = 256usize.saturating_sub(q.len());
            q.extend(replies.into_iter().take(available).map(|r| (destination, r)));
        }
        Ok(())
    }
    fn recv(&mut self, timeout: Duration) -> Result<Option<ScopedReceived>, LanError> {
        let delay = self.net.0.lock().unwrap().delay.min(timeout);
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        Ok(self.net.0.lock().unwrap().queues.get_mut(&self.port).unwrap().pop_front())
    }
}
