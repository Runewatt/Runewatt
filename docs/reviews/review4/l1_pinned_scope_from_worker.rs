//! Proof for L1 in review4/plugin-host.md: the worker can send a `ServiceCall` with
//! `CallScope::Pinned(ctx)`, choosing the parent context of the call (the async-world-only
//! scope, which sync plugins in the worker never produce).
//!
//! Belongs in: crates/runewatt-plugin-host/src/ipc/flow.rs, inside the existing
//! `#[cfg(test)] mod tests` (it uses the crate-private `Flow`).
//! Run: `cargo test -p runewatt-plugin-host --lib pinned_scope`.
//!
//! Today: FAILS (`Flow::host_call` accepts it). After the fix: passes.

#[test]
fn pinned_scope_is_refused_in_worker_mode() {
    use crate::host_call::CallScope;
    let mut f = Flow::default();
    f.add(1);
    f.start_export(1, 10).unwrap();
    let forged = Context {
        id: "01JFORGEDPARENTCONTEXT0000".into(),
        parent_id: None,
        user_id: Some("an-admin-user-id".into()),
    };
    let call = HostCall::ServiceCall {
        domain: "light".into(),
        service: "turn_on".into(),
        target_entity_ids: vec![],
        return_response: false,
        data: "{}".into(),
        scope: CallScope::Pinned(Some(forged)),
    };
    assert!(f.host_call(1, &call).is_err(), "the worker chose the parent context of a service call");
    // The ambient scope is what sync plugins send, and stays accepted.
    let mut f = Flow::default();
    f.add(1);
    f.start_export(1, 10).unwrap();
    let ambient = HostCall::ServiceCall {
        domain: "light".into(),
        service: "turn_on".into(),
        target_entity_ids: vec![],
        return_response: false,
        data: "{}".into(),
        scope: CallScope::Ambient,
    };
    assert_eq!(f.host_call(1, &ambient), Ok(Verdict::Accept));
}
