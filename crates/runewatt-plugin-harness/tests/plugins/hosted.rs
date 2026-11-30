//! Hosted mode: plugins on contracts the deterministic harness doesn't host, run through
//! the production host.

use runewatt_harness::*;
use runewatt_plugin_host::bridge::Context;
use std::time::{Duration, Instant};

#[test]
fn previous_contract_plugin_runs_hosted() {
    let h = Hosted::new("compat-v0-1").build().unwrap();
    assert_eq!(h.api(), "0.1.0");
    assert_eq!(h.status(), Some(PluginStatus::Running));
    // A 0.1 interval timer drives the counter.
    h.wait_for("sensor.compat_ticks", |s| s.state.parse::<u64>().is_ok_and(|n| n >= 2), Duration::from_secs(3))
        .unwrap();
    assert_eq!(h.call("compat_v0_1.echo", &[], json!({"x": 1})).unwrap(), Some(json!({"x": 1})));
    let err = h.call("compat_v0_1.fail", &[], json!({})).unwrap_err();
    assert!(err.contains("compat fixture failed on purpose"), "{err}");
    assert_eq!(h.entity_ids(), vec!["sensor.compat_ticks".to_string()]);
}

#[test]
fn async_draft_plugin_runs_hosted() {
    let h = Hosted::new("async-hello").policy(|p| p.max_inflight_calls = 4).build().unwrap();
    assert_eq!(h.api(), "0.3.0-draft");
    h.wait_for("sensor.async_ticks", |s| s.state != "0", Duration::from_secs(3)).unwrap();

    // Overlapping calls from two threads finish together, not one after the other.
    let t0 = Instant::now();
    std::thread::scope(|s| {
        let a = s.spawn(|| h.call("async_hello.slow", &[], json!({"ms": 400})));
        let b = s.spawn(|| h.call("async_hello.slow", &[], json!({"ms": 400})));
        a.join().unwrap().unwrap();
        b.join().unwrap().unwrap();
    });
    assert!(t0.elapsed() < Duration::from_millis(750), "calls were serialized: {:?}", t0.elapsed());

    // Live reconfigure: accepted without a restart.
    h.reconfigure(json!({})).unwrap();
    assert_eq!(h.status(), Some(PluginStatus::Running));
}

#[test]
fn hosted_mode_shows_what_a_call_caused() {
    // No notify service is registered, so the relay's outgoing call fails, but it is still
    // recorded with the call that caused it.
    let h = Hosted::new("async-hello").build().unwrap();
    let ctx = Context { id: "user-call".into(), parent_id: None, user_id: Some("u".into()) };
    let err =
        h.call_with("async_hello.relay", &[], json!({"service": "phone", "message": "hi"}), Some(ctx)).unwrap_err();
    assert!(!err.is_empty());
    let out = h.outbound_calls();
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].0, "notify.phone");
    assert_eq!(out[0].1.as_ref().map(|c| c.id.as_str()), Some("user-call"));
}

#[test]
fn hosted_mode_respects_revoked_capabilities() {
    let h = Hosted::new("async-hello").revoke("services:call:notify").build().unwrap();
    let err = h.call("async_hello.relay", &[], json!({"service": "phone"})).unwrap_err();
    assert!(err.contains("services:call:notify"), "{err}");
    assert!(h.outbound_calls().is_empty());
}
