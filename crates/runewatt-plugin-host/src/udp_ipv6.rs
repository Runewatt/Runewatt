//! Instance-owned IPv6 calls with cancellation and post-await lifecycle guards.
use crate::bridge::{BridgeError, BridgeResult};
use crate::lan_ops::{self, LanOp, LanReply};
use crate::runtime::{HostSide, Shared, flush_lan, lan_err, lock_lan};
use runewatt_lan::{LanSession, Udp6Datagram};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(crate) struct Owner {
    closed: bool,
    generation: u64,
    handles: HashMap<u32, u64>,
}
fn stale() -> BridgeError {
    BridgeError::Denied("IPv6 socket owner, permissions or configuration changed".into())
}
fn missing() -> BridgeError {
    BridgeError::NotFound("IPv6 socket is not owned by this instance".into())
}
fn background(work: impl FnOnce() + Send + 'static) {
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn_blocking(work);
    } else {
        std::thread::spawn(work);
    }
}
fn close_owner(owner: &Arc<Mutex<Owner>>, lan: Option<Arc<Mutex<LanSession>>>, terminal: bool) {
    let handles = {
        let mut o = owner.lock().unwrap();
        o.closed |= terminal;
        o.generation = o.generation.wrapping_add(1);
        std::mem::take(&mut o.handles)
    };
    if let Some(lan) = lan
        && !handles.is_empty()
    {
        background(move || {
            let mut session = lock_lan(&lan);
            for handle in handles.keys() {
                session.udp6_close(*handle);
            }
        });
    }
}
impl Shared {
    /// Called before publishing configuration changes, reload or unload requests.
    pub(crate) fn invalidate_udp6_owner(&self, terminal: bool) {
        if let Some(owner) = self.udp6_owner.lock().unwrap().upgrade() {
            close_owner(&owner, self.lan.clone(), terminal);
        }
    }
}
impl HostSide {
    pub(crate) fn close_udp6(&self) {
        close_owner(&self.udp6, self.shared.lan.clone(), true);
    }
}

#[derive(Clone)]
enum Completion {
    Open(u32),
    Receive(u32, u64, Udp6Datagram),
}
#[derive(Default)]
struct Pending {
    cancelled: bool,
    completion: Option<Completion>,
}
fn lock_before<'a>(
    lan: &'a Mutex<LanSession>,
    pending: &Mutex<Pending>,
    deadline: std::time::Instant,
) -> BridgeResult<std::sync::MutexGuard<'a, LanSession>> {
    loop {
        if pending.lock().unwrap().cancelled || std::time::Instant::now() >= deadline {
            return Err(BridgeError::Timeout("IPv6 socket operation exceeded its 250 ms deadline".into()));
        }
        match lan.try_lock() {
            Ok(session) => return Ok(session),
            Err(std::sync::TryLockError::Poisoned(error)) => return Ok(error.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(1)),
        }
    }
}
struct CallGuard {
    pending: Arc<Mutex<Pending>>,
    owner: Arc<Mutex<Owner>>,
    shared: Arc<Shared>,
    lan: Arc<Mutex<LanSession>>,
    generation: u64,
    config: String,
    armed: bool,
}
fn current(owner: &Arc<Mutex<Owner>>, generation: u64, shared: &Shared, config: &str) -> bool {
    let owner = owner.lock().unwrap();
    !owner.closed && owner.generation == generation && *shared.config_json.lock().unwrap() == config
}
fn cleanup(
    completion: Completion,
    session: &mut LanSession,
    owner: &Arc<Mutex<Owner>>,
    generation: u64,
    shared: &Shared,
    config: &str,
) {
    match completion {
        Completion::Open(handle) => {
            owner.lock().unwrap().handles.remove(&handle);
            session.udp6_close(handle);
        }
        Completion::Receive(handle, epoch, packet) => {
            if current(owner, generation, shared, config) && session.udp6_socket_valid(handle, epoch) {
                // Invalidated/full queues cannot receive canceled results.
                let _ = session.udp6_requeue(handle, epoch, packet);
            }
        }
    }
}
impl Drop for CallGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let completion = {
            let mut p = self.pending.lock().unwrap();
            p.cancelled = true;
            p.completion.take()
        };
        if let Some(completion) = completion {
            let (owner, shared, lan, generation, config) =
                (self.owner.clone(), self.shared.clone(), self.lan.clone(), self.generation, self.config.clone());
            background(move || cleanup(completion, &mut lock_lan(&lan), &owner, generation, &shared, &config));
        }
    }
}
impl HostSide {
    pub(crate) async fn udp6_op(&self, op: LanOp) -> BridgeResult<LanReply> {
        tokio::time::timeout(std::time::Duration::from_millis(250), self.udp6_op_inner(op))
            .await
            .map_err(|_| BridgeError::Timeout("IPv6 socket operation exceeded its 250 ms deadline".into()))?
    }
    async fn udp6_op_inner(&self, op: LanOp) -> BridgeResult<LanReply> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
        let lan = self.shared.lan.clone().ok_or_else(|| {
            BridgeError::Denied("IPv6 UDP requires the declared UDP extensions and LAN capabilities".into())
        })?;
        let socket = op.udp6_socket();
        let closing = matches!(op, LanOp::Udp6Close { .. });
        let (generation, epoch) = {
            let owner = self.udp6.lock().unwrap();
            if owner.closed {
                return Err(stale());
            }
            let epoch = socket.map(|h| owner.handles.get(&h).copied().ok_or_else(missing)).transpose()?;
            (owner.generation, epoch)
        };
        let config = self.shared.config_json.lock().unwrap().clone();
        let pending = Arc::new(Mutex::new(Pending::default()));
        let mut guard = CallGuard {
            pending: pending.clone(),
            owner: self.udp6.clone(),
            shared: self.shared.clone(),
            lan: lan.clone(),
            generation,
            config: config.clone(),
            armed: true,
        };
        let (owner, shared, task_lan) = (self.udp6.clone(), self.shared.clone(), lan.clone());
        let task_config = config.clone();
        let task_pending = pending.clone();
        let (reply, logs, state, reply_epoch) = tokio::task::spawn_blocking(move || {
            let mut session = match lock_before(&task_lan, &task_pending, deadline) {
                Ok(session) => session,
                Err(error) => return (Err(error), vec![], None, 0),
            };
            let result = (|| -> BridgeResult<(LanReply, u64)> {
                if !current(&owner, generation, &shared, &task_config) || pending.lock().unwrap().cancelled {
                    return Err(stale());
                }
                if session.cfg.config != serde_json::from_str::<serde_json::Value>(&task_config).unwrap_or_default() {
                    return Err(stale());
                }
                if let Some(handle) = socket
                    && !closing
                    && !session.udp6_socket_valid(handle, epoch.unwrap())
                {
                    return Err(stale());
                }
                let before = session.udp6_epoch();
                let reply = lan_ops::apply(&mut session, op).map_err(lan_err)?;
                let completion = match &reply {
                    LanReply::Handle(handle) => Some(Completion::Open(*handle)),
                    LanReply::Udp6Datagram(Some(packet)) => {
                        Some(Completion::Receive(socket.unwrap(), before, packet.clone()))
                    }
                    _ => None,
                };
                let mut valid = current(&owner, generation, &shared, &task_config) && session.udp6_epoch() == before;
                if valid {
                    let mut owner = owner.lock().unwrap();
                    valid = !owner.closed && owner.generation == generation;
                    if valid && let LanReply::Handle(handle) = &reply {
                        owner.handles.insert(*handle, before);
                    }
                    if valid && closing {
                        owner.handles.remove(&socket.unwrap());
                    }
                }
                let cancelled = {
                    let mut pending = pending.lock().unwrap();
                    if valid && !pending.cancelled {
                        pending.completion = completion.clone();
                        false
                    } else {
                        true
                    }
                };
                if cancelled {
                    if let Some(completion) = completion {
                        cleanup(completion, &mut session, &owner, generation, &shared, &task_config);
                    }
                    return Err(stale());
                }
                Ok((reply, before))
            })();
            let logs = session.take_logs();
            let state = session.take_dirty().then(|| session.export_state());
            match result {
                Ok((reply, epoch)) => (Ok(reply), logs, state, epoch),
                Err(error) => (Err(error), logs, state, 0),
            }
        })
        .await
        .map_err(|_| BridgeError::Internal("IPv6 socket operation failed".into()))?;
        flush_lan(&self.shared, logs, state).await;
        let reply = reply?;
        if !closing {
            let handle = match &reply {
                LanReply::Handle(handle) => *handle,
                _ => socket.unwrap(),
            };
            let check_lan = lan.clone();
            let check_pending = guard.pending.clone();
            let valid = tokio::task::spawn_blocking(move || {
                let session = lock_before(&check_lan, &check_pending, deadline)?;
                Ok::<_, BridgeError>(session.udp6_socket_valid(handle, reply_epoch))
            })
            .await
            .map_err(|_| BridgeError::Internal("IPv6 socket validation failed".into()))??;
            if !valid || self.udp6.lock().unwrap().handles.get(&handle) != Some(&reply_epoch) {
                return Err(stale());
            }
        }
        if !current(&self.udp6, generation, &self.shared, &config) {
            return Err(stale());
        }
        guard.armed = false;
        guard.pending.lock().unwrap().completion.take();
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Grants, HostPolicy};
    use crate::runtime::TokenBucket;
    use runewatt_lan::{FakeNet, FakeUdp6, LanConfig, Udp6Endpoint};
    use serde_json::json;
    use std::time::Duration;

    fn peer(scope_id: u32) -> Udp6Endpoint {
        Udp6Endpoint { address: "fe80::1234".into(), port: 5540, scope_id }
    }
    fn host() -> (Arc<HostSide>, FakeUdp6) {
        let net = FakeNet::default().udp6("fe80::1234", 5540, 12, |_| vec![b"reply".to_vec()]);
        let fake = net.udp6_handle();
        let config = json!({"peer":"fe80::1234%12"});
        let caps = vec![runewatt_pkg::lan::LanCapability::parse("udp:{config.peer}:5540").unwrap()];
        let session = LanSession::new(LanConfig::new("test.udp6", caps, config.clone()), Box::new(net));
        let manifest = serde_json::from_value(json!({"manifest_version":1,"id":"test.udp6","name":"UDP6","version":"1.0.0","api":"0.2.0","domains":["udp6"]})).unwrap();
        let policy = Arc::new(HostPolicy::default());
        let shared = Shared {
            id: "test.udp6".into(),
            grants: Grants::from_manifest(&manifest, &[], &policy),
            policy,
            bridge: crate::testing::MemoryBridge::new(),
            config_json: Mutex::new(config.to_string()),
            owned: Mutex::default(),
            mailbox: tokio::sync::mpsc::channel(8).0,
            next_timer: 1.into(),
            stats: Default::default(),
            state_bytes: Mutex::default(),
            global_state_bytes: Default::default(),
            write_bucket: Mutex::new(TokenBucket::new(10., 10.)),
            event_bucket: Mutex::new(TokenBucket::new(10., 10.)),
            log_bucket: Mutex::new(TokenBucket::new(10., 10.)),
            logs_dropped: Default::default(),
            inflight: Default::default(),
            consecutive_timeouts: Default::default(),
            latency_ewma_ms: Default::default(),
            abort: Default::default(),
            lan: Some(Arc::new(Mutex::new(session))),
            udp6_owner: Default::default(),
            catalog: Default::default(),
            smtp: Default::default(),
        };
        (Arc::new(HostSide::new(Arc::new(shared))), fake)
    }
    async fn open(host: &HostSide) -> u32 {
        host.udp6_op(LanOp::Udp6Open { port: 0 }).await.unwrap().into_handle().unwrap()
    }
    async fn send(host: &HostSide, socket: u32) {
        host.udp6_op(LanOp::Udp6SendTo { socket, destination: peer(12), data: vec![1] }).await.unwrap();
    }
    async fn locked(host: &HostSide) {
        let end = tokio::time::Instant::now() + Duration::from_secs(1);
        loop {
            if host.shared.lan.as_ref().unwrap().try_lock().is_err() {
                break;
            }
            assert!(tokio::time::Instant::now() < end, "read did not enter backend");
            tokio::task::yield_now().await;
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn scoped_datagrams_are_owned_and_never_cross_instance_replacement() {
        let (host, fake) = host();
        let socket = open(&host).await;
        send(&host, socket).await;
        assert!(host.udp6_op(LanOp::Udp6SendTo { socket, destination: peer(13), data: vec![2] }).await.is_err());
        let got = host
            .udp6_op(LanOp::Udp6Receive { socket, max: 2048, timeout_ms: 0 })
            .await
            .unwrap()
            .into_udp6_datagram()
            .unwrap()
            .unwrap();
        assert_eq!(got.source, peer(12));
        assert_eq!(got.data, b"reply");
        assert_eq!(fake.sent().len(), 1);
        let replacement = HostSide::new(host.shared.clone());
        assert!(replacement.udp6_op(LanOp::Udp6LocalPort { socket }).await.is_err());
        assert!(host.udp6_op(LanOp::Udp6Open { port: 0 }).await.is_err());
        assert_ne!(open(&replacement).await, socket);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pending_read_is_not_delivered_after_configuration_or_terminal_revocation() {
        for terminal in [false, true] {
            let (host, fake) = host();
            let socket = open(&host).await;
            send(&host, socket).await;
            fake.receive_delay(Duration::from_millis(80));
            let read = {
                let host = host.clone();
                tokio::spawn(
                    async move { host.udp6_op(LanOp::Udp6Receive { socket, max: 2048, timeout_ms: 100 }).await },
                )
            };
            locked(&host).await;
            host.shared.invalidate_udp6_owner(terminal);
            if !terminal {
                *host.shared.config_json.lock().unwrap() = json!({"peer":"fe80::1234%13"}).to_string();
            }
            assert!(matches!(read.await.unwrap(), Err(BridgeError::Denied(_))));
            assert!(host.udp6_op(LanOp::Udp6LocalPort { socket }).await.is_err());
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_read_requeues_only_for_the_same_valid_instance() {
        let (host, fake) = host();
        let socket = open(&host).await;
        send(&host, socket).await;
        fake.receive_delay(Duration::from_millis(80));
        let read = {
            let host = host.clone();
            tokio::spawn(async move { host.udp6_op(LanOp::Udp6Receive { socket, max: 2048, timeout_ms: 100 }).await })
        };
        locked(&host).await;
        read.abort();
        assert!(read.await.unwrap_err().is_cancelled());
        fake.receive_delay(Duration::ZERO);
        let reply = host
            .udp6_op(LanOp::Udp6Receive { socket, max: 2048, timeout_ms: 0 })
            .await
            .unwrap()
            .into_udp6_datagram()
            .unwrap()
            .unwrap();
        assert_eq!(reply.data, b"reply");
        assert!(
            host.udp6_op(LanOp::Udp6Receive { socket, max: 2048, timeout_ms: 0 })
                .await
                .unwrap()
                .into_udp6_datagram()
                .unwrap()
                .is_none()
        );
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn idle_receive_waits_normally_but_mutex_contention_times_out_without_late_send_or_open() {
        let (host, fake) = host();
        let socket = open(&host).await;
        fake.receive_delay(Duration::from_millis(100));
        assert!(
            host.udp6_op(LanOp::Udp6Receive { socket, max: 2048, timeout_ms: 100 })
                .await
                .unwrap()
                .into_udp6_datagram()
                .unwrap()
                .is_none()
        );
        for op in [LanOp::Udp6SendTo { socket, destination: peer(12), data: vec![9] }, LanOp::Udp6Open { port: 0 }] {
            let (held, ready) = tokio::sync::oneshot::channel();
            let (release, wait) = std::sync::mpsc::channel();
            let lan = host.shared.lan.as_ref().unwrap().clone();
            let blocker = tokio::task::spawn_blocking(move || {
                let _guard = lock_lan(&lan);
                held.send(()).unwrap();
                wait.recv().unwrap();
            });
            ready.await.unwrap();
            let result = tokio::time::timeout(Duration::from_secs(1), host.udp6_op(op))
                .await
                .expect("host waited for unrelated blocking LAN I/O");
            assert!(matches!(result, Err(BridgeError::Timeout(_))));
            release.send(()).unwrap();
            blocker.await.unwrap();
            host.udp6_op(LanOp::Udp6LocalPort { socket }).await.unwrap();
            assert!(fake.sent().is_empty());
            assert_eq!(fake.bound_ports().len(), 1);
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn changed_lan_grants_and_config_invalidate_existing_handles() {
        let (host, _) = host();
        let socket = open(&host).await;
        send(&host, socket).await;
        lock_lan(host.shared.lan.as_ref().unwrap()).cfg.caps.clear();
        assert!(matches!(
            host.udp6_op(LanOp::Udp6Receive { socket, max: 2048, timeout_ms: 0 }).await,
            Err(BridgeError::Denied(_))
        ));
        assert!(host.udp6_op(LanOp::Udp6Open { port: 0 }).await.is_err());
    }
}
