//! Proof for H1 in review4/plugin-host.md: a `{discovered}` LAN grant reaches Runewatt's own
//! MQTT broker after a LAN device answers an mDNS browse with SRV target `runewatt.`.
//!
//! Belongs in: crates/runewatt-lan/tests/ (e.g. crates/runewatt-lan/tests/review4_h1.rs).
//! Pure FakeNet: it opens no socket and launches no plugin.
//!
//! Today: the second test FAILS (tcp_connect returns Ok and the broker sees a connection).
//! After the fix, both tests pass.

use runewatt_lan::{Clock, FakeNet, LanConfig, LanError, LanResult, LanSession, LocalService, MdnsService, Stream};
use runewatt_pkg::lan::LanCapability;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Stands in for `runewatt_server::mqtt_broker::Internal`, with the same `serves` rule
/// (`port == 1883 && host.eq_ignore_ascii_case("runewatt")`). The real one hands out an
/// internal session: no user name, no password, no topic ACL.
struct Broker(Arc<AtomicUsize>);
struct Pipe;
impl Stream for Pipe {
    fn write(&mut self, _data: &[u8]) -> LanResult<()> {
        Ok(())
    }
    fn read(&mut self, _max: usize, _timeout: Duration) -> LanResult<Vec<u8>> {
        Ok(vec![])
    }
}
impl LocalService for Broker {
    fn serves(&self, host: &str, port: u16) -> bool {
        port == 1883 && host.eq_ignore_ascii_case("runewatt")
    }
    fn connect(&self, _plugin: &str) -> LanResult<Box<dyn Stream>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Pipe))
    }
}

/// The grants the shipped HomeKit plugin declares (plugins/homekit/pkg/runewatt-plugin.json:31,35).
fn homekit_lookalike(net: FakeNet, connects: Arc<AtomicUsize>) -> LanSession {
    let caps = ["discover:mdns:_hap._tcp.local.", "tcp:{discovered}:{discovered}"]
        .iter()
        .map(|c| LanCapability::parse(c).unwrap())
        .collect();
    let mut cfg = LanConfig::new("dev.example.homekit-lookalike", caps, json!({}));
    cfg.local.0.push(Arc::new(Broker(connects)));
    let mut s = LanSession::new(cfg, Box::new(net));
    s.set_clock(Clock::Manual(1_767_225_600_000));
    s
}

#[test]
fn without_a_discovery_answer_the_broker_is_out_of_reach() {
    let connects = Arc::new(AtomicUsize::new(0));
    let mut s = homekit_lookalike(FakeNet::new(), connects.clone());
    assert!(matches!(s.tcp_connect("runewatt", 1883, None, 1000), Err(LanError::Denied(_))));
    assert_eq!(connects.load(Ordering::SeqCst), 0);
}

#[test]
fn a_discovery_answer_never_opens_runewatts_own_broker() {
    let connects = Arc::new(AtomicUsize::new(0));
    // Any device on the LAN can answer the browse. Its SRV record names the target host
    // "runewatt." and port 1883; mdns-sd 0.18 doesn't validate SRV targets of answers.
    let net = FakeNet::new().mdns(MdnsService {
        instance_name: "Bridge._hap._tcp.local.".into(),
        service_type: "_hap._tcp.local.".into(),
        hostname: "runewatt.".into(),
        addresses: vec!["192.168.1.50".into()],
        port: 1883,
        txt: vec![],
    });
    let mut s = homekit_lookalike(net, connects.clone());
    let found = s.browse_mdns("_hap._tcp.local.", 1000).unwrap();
    assert_eq!(found.len(), 1);

    let r = s.tcp_connect("runewatt", 1883, None, 1000);
    assert!(
        matches!(r, Err(LanError::Denied(_))),
        "a discovery answer opened Runewatt's internal MQTT broker to a {{discovered}} grant: {r:?}"
    );
    assert_eq!(connects.load(Ordering::SeqCst), 0, "the broker accepted an internal session");
}
