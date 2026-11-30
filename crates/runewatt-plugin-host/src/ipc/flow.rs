//! The server's view of what each instance in the worker may send, which is how it holds the
//! worker to the backpressure rules. A sync instance runs one export at a time, and makes a
//! host call only while the server has an export in flight for it, one at a time. An async
//! instance runs several exports and makes host calls from any of its tasks, up to
//! [`MAX_ASYNC_HOST_CALLS`] at once, and enters only the scope of a call the server sent it.
//! Anything else is a [`Violation`], and the server kills the worker.

use super::messages::PROTOCOL_VERSION;
use crate::bridge::Context;
use crate::host_call::{CallScope, HostCall};
use std::collections::HashMap;

/// Host calls one async instance may have unanswered at once. The worker holds its own
/// instances to it (a call over it fails in the guest); only a worker that doesn't sends more.
pub(crate) const MAX_ASYNC_HOST_CALLS: usize = 256;

/// Something a well-behaved worker never sends.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Violation {
    #[error("frame for unknown instance {0}")]
    UnknownInstance(u64),
    #[error("host call from instance {0}, which has no export running")]
    HostCallWhileIdle(u64),
    #[error("second host call from instance {0} before the first was answered")]
    HostCallInFlight(u64),
    #[error("more than {MAX_ASYNC_HOST_CALLS} host calls at once from instance {0}")]
    TooManyHostCalls(u64),
    #[error("{1} from instance {0}: only async plugins use it")]
    AsyncOnly(u64, &'static str),
    #[error("instance {0} named a call context it wasn't given")]
    UnknownContext(u64),
    #[error("export result from instance {0}, which has no export running")]
    DoneWhileIdle(u64),
    #[error("export result for request {1} from instance {0}, which is running request {2}")]
    WrongExport(u64, u64, u64),
    #[error("export result from instance {0} while its host call is unanswered")]
    DoneDuringHostCall(u64),
    #[error("reply to request {0}, which is not waiting for one")]
    UnexpectedReply(u64),
    #[error("protocol version {0}, expected {PROTOCOL_VERSION}")]
    Version(u32),
}

/// What to do with a frame that broke no rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Accept,
    /// The instance is being dropped: a late result or host call is expected, and discarded.
    Ignore,
}

#[derive(Debug, Default)]
struct Slot {
    /// An async instance: exports and host calls overlap.
    concurrent: bool,
    /// The exports in flight, by `req_id`, with a service call's context (the scopes an async
    /// instance may enter). A sync instance has one at most.
    exports: HashMap<u64, Option<Context>>,
    /// Host calls waiting for their reply. A sync instance has one at most.
    host_calls: usize,
    /// `DropInstance` was sent; the worker hasn't confirmed yet.
    dropping: bool,
}

impl Slot {
    /// One of the instance's service calls in flight has exactly this context.
    fn given(&self, ctx: &Context) -> bool {
        self.exports.values().any(|c| c.as_ref() == Some(ctx))
    }
}

#[derive(Debug, Default)]
pub(crate) struct Flow {
    instances: HashMap<u64, Slot>,
}

impl Flow {
    pub(crate) fn add(&mut self, instance: u64, concurrent: bool) {
        self.instances.insert(instance, Slot { concurrent, ..Slot::default() });
    }

    fn live(&mut self, instance: u64) -> Result<Option<&mut Slot>, Violation> {
        let slot = self.instances.get_mut(&instance).ok_or(Violation::UnknownInstance(instance))?;
        Ok(if slot.dropping { None } else { Some(slot) })
    }

    /// The server is about to send `CallExport`, with the service call's context if it is one.
    /// A second one while a sync instance runs the first is refused (a host bug: the actor
    /// runs one call at a time).
    pub(crate) fn start_export(&mut self, instance: u64, req_id: u64, context: Option<Context>) -> Result<(), String> {
        let slot = self.instances.get_mut(&instance).filter(|s| !s.dropping);
        let slot = slot.ok_or_else(|| format!("instance {instance} is gone"))?;
        if !slot.concurrent
            && let Some(running) = slot.exports.keys().next()
        {
            return Err(format!("instance {instance} is already running request {running}"));
        }
        slot.exports.insert(req_id, context);
        Ok(())
    }

    /// The worker sent a host call for `instance`.
    pub(crate) fn host_call(&mut self, instance: u64, call: &HostCall) -> Result<Verdict, Violation> {
        let Some(slot) = self.live(instance)? else { return Ok(Verdict::Ignore) };
        if slot.concurrent {
            // The scopes it enters and pins are the server's calls, unchanged: a context of its
            // own would choose what its calls look caused by, and hide a cycle from the guard.
            let named = match call {
                HostCall::CallStarted { context } => Some(context),
                HostCall::ServiceCall { scope: CallScope::Pinned(Some(context)), .. } => Some(context),
                _ => None,
            };
            if named.is_some_and(|c| !slot.given(c)) {
                return Err(Violation::UnknownContext(instance));
            }
            if slot.host_calls >= MAX_ASYNC_HOST_CALLS {
                return Err(Violation::TooManyHostCalls(instance));
            }
            slot.host_calls += 1;
            return Ok(Verdict::Accept);
        }
        match call {
            HostCall::CallStarted { .. } => return Err(Violation::AsyncOnly(instance, "CallStarted")),
            HostCall::CallFinished => return Err(Violation::AsyncOnly(instance, "CallFinished")),
            HostCall::EventStream { .. } => return Err(Violation::AsyncOnly(instance, "EventStream")),
            // Only the async world pins a call's parent context (v0.4 review).
            HostCall::ServiceCall { scope: CallScope::Pinned(_), .. } => {
                return Err(Violation::AsyncOnly(instance, "ServiceCall with a pinned context"));
            }
            _ => {}
        }
        if slot.exports.is_empty() {
            return Err(Violation::HostCallWhileIdle(instance));
        }
        if slot.host_calls > 0 {
            return Err(Violation::HostCallInFlight(instance));
        }
        slot.host_calls = 1;
        Ok(Verdict::Accept)
    }

    /// The server is about to answer a host call (before sending, so the worker's next call
    /// can't arrive first).
    pub(crate) fn host_replied(&mut self, instance: u64) {
        if let Some(slot) = self.instances.get_mut(&instance) {
            slot.host_calls = slot.host_calls.saturating_sub(1);
        }
    }

    /// The worker sent `Done` for request `req_id` on `instance`.
    pub(crate) fn done(&mut self, instance: u64, req_id: u64) -> Result<Verdict, Violation> {
        let Some(slot) = self.live(instance)? else { return Ok(Verdict::Ignore) };
        if slot.concurrent {
            return match slot.exports.remove(&req_id) {
                Some(_) => Ok(Verdict::Accept),
                None => Err(Violation::DoneWhileIdle(instance)),
            };
        }
        match slot.exports.keys().next().copied() {
            None => Err(Violation::DoneWhileIdle(instance)),
            Some(running) if running != req_id => Err(Violation::WrongExport(instance, req_id, running)),
            Some(_) if slot.host_calls > 0 => Err(Violation::DoneDuringHostCall(instance)),
            Some(_) => {
                slot.exports.clear();
                Ok(Verdict::Accept)
            }
        }
    }

    /// The worker sent a message only async instances send (`Crashed`, `StreamClosed`).
    pub(crate) fn async_only(&mut self, instance: u64, what: &'static str) -> Result<Verdict, Violation> {
        match self.live(instance)? {
            None => Ok(Verdict::Ignore),
            Some(slot) if slot.concurrent => Ok(Verdict::Accept),
            Some(_) => Err(Violation::AsyncOnly(instance, what)),
        }
    }

    /// `DropInstance` is about to be sent: from now on its frames are discarded.
    pub(crate) fn dropping(&mut self, instance: u64) {
        if let Some(slot) = self.instances.get_mut(&instance) {
            slot.dropping = true;
        }
    }

    /// The worker confirmed the drop: frames for it are violations again.
    pub(crate) fn dropped(&mut self, instance: u64) {
        self.instances.remove(&instance);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(scope: CallScope) -> HostCall {
        HostCall::ServiceCall {
            domain: "light".into(),
            service: "turn_on".into(),
            target_entity_ids: vec![],
            return_response: false,
            data: "{}".into(),
            scope,
        }
    }

    fn ctx(id: &str) -> Context {
        Context { id: id.into(), parent_id: None, user_id: Some("u1".into()) }
    }

    #[test]
    fn a_host_call_needs_an_export_in_flight() {
        let mut f = Flow::default();
        f.add(1, false);
        assert_eq!(f.host_call(1, &HostCall::Config), Err(Violation::HostCallWhileIdle(1)));
        assert_eq!(f.host_call(2, &HostCall::Config), Err(Violation::UnknownInstance(2)));
        f.start_export(1, 10, None).unwrap();
        assert_eq!(f.host_call(1, &HostCall::Config), Ok(Verdict::Accept));
        // One at a time.
        assert_eq!(f.host_call(1, &HostCall::Capabilities), Err(Violation::HostCallInFlight(1)));
        f.host_replied(1);
        assert_eq!(f.host_call(1, &HostCall::Capabilities), Ok(Verdict::Accept));
        // The export can't finish while its host call is unanswered.
        assert_eq!(f.done(1, 10), Err(Violation::DoneDuringHostCall(1)));
        f.host_replied(1);
        assert_eq!(f.done(1, 10), Ok(Verdict::Accept));
        // Idle again.
        assert_eq!(f.host_call(1, &HostCall::Config), Err(Violation::HostCallWhileIdle(1)));
        assert_eq!(f.done(1, 10), Err(Violation::DoneWhileIdle(1)));
    }

    #[test]
    fn one_export_at_a_time_per_instance() {
        let mut f = Flow::default();
        f.add(1, false);
        f.add(2, false);
        f.start_export(1, 10, None).unwrap();
        assert!(f.start_export(1, 11, None).unwrap_err().contains("already running request 10"));
        // Other instances are independent.
        f.start_export(2, 12, None).unwrap();
        assert_eq!(f.done(1, 12), Err(Violation::WrongExport(1, 12, 10)));
        assert_eq!(f.done(1, 10), Ok(Verdict::Accept));
        f.start_export(1, 13, None).unwrap();
    }

    #[test]
    fn async_only_calls_are_refused_from_sync_instances() {
        let mut f = Flow::default();
        f.add(1, false);
        f.start_export(1, 10, Some(ctx("a"))).unwrap();
        let started = HostCall::CallStarted { context: ctx("a") };
        assert_eq!(f.host_call(1, &started), Err(Violation::AsyncOnly(1, "CallStarted")));
        assert_eq!(f.host_call(1, &HostCall::CallFinished), Err(Violation::AsyncOnly(1, "CallFinished")));
        let stream = HostCall::EventStream { stream: 1, event_type: "state_changed".into(), entity_ids: vec![] };
        assert_eq!(f.host_call(1, &stream), Err(Violation::AsyncOnly(1, "EventStream")));
        assert_eq!(f.async_only(1, "Crashed"), Err(Violation::AsyncOnly(1, "Crashed")));
        assert_eq!(f.async_only(1, "StreamClosed"), Err(Violation::AsyncOnly(1, "StreamClosed")));
        // Nor may it choose a call's parent context; the ambient one is what sync plugins send.
        assert!(f.host_call(1, &call(CallScope::Pinned(Some(ctx("a"))))).is_err());
        assert!(f.host_call(1, &call(CallScope::Pinned(None))).is_err());
        assert_eq!(f.host_call(1, &call(CallScope::Ambient)), Ok(Verdict::Accept));
    }

    #[test]
    fn an_async_instance_overlaps_exports_and_host_calls() {
        let mut f = Flow::default();
        f.add(1, true);
        // `run` makes host calls with no export in flight.
        assert_eq!(f.host_call(1, &HostCall::Config), Ok(Verdict::Accept));
        assert_eq!(f.host_call(1, &HostCall::Capabilities), Ok(Verdict::Accept));
        f.start_export(1, 10, Some(ctx("a"))).unwrap();
        f.start_export(1, 11, Some(ctx("b"))).unwrap();
        // An export finishes while host calls are unanswered, in any order.
        assert_eq!(f.done(1, 11), Ok(Verdict::Accept));
        assert_eq!(f.done(1, 11), Err(Violation::DoneWhileIdle(1)));
        assert_eq!(f.async_only(1, "Crashed"), Ok(Verdict::Accept));
        assert_eq!(f.async_only(1, "StreamClosed"), Ok(Verdict::Accept));
        let stream = HostCall::EventStream { stream: 1, event_type: "state_changed".into(), entity_ids: vec![] };
        assert_eq!(f.host_call(1, &stream), Ok(Verdict::Accept));
        // So many at once is a worker that doesn't hold its instances to the cap.
        for _ in 3..MAX_ASYNC_HOST_CALLS {
            assert_eq!(f.host_call(1, &HostCall::Config), Ok(Verdict::Accept));
        }
        assert_eq!(f.host_call(1, &HostCall::Config), Err(Violation::TooManyHostCalls(1)));
        f.host_replied(1);
        assert_eq!(f.host_call(1, &HostCall::Config), Ok(Verdict::Accept));
    }

    #[test]
    fn an_async_instance_enters_only_the_scopes_it_was_given() {
        let mut f = Flow::default();
        f.add(1, true);
        f.start_export(1, 10, Some(ctx("a"))).unwrap();
        let enter = |c: Context| HostCall::CallStarted { context: c };
        assert_eq!(f.host_call(1, &enter(ctx("a"))), Ok(Verdict::Accept));
        assert_eq!(f.host_call(1, &call(CallScope::Pinned(Some(ctx("a"))))), Ok(Verdict::Accept));
        // Unpinned or ambient, as a guest outside any scope makes them.
        assert_eq!(f.host_call(1, &call(CallScope::Pinned(None))), Ok(Verdict::Accept));
        assert_eq!(f.host_call(1, &HostCall::CallFinished), Ok(Verdict::Accept));
        // Another id, or the same id with another user or parent, wasn't given.
        assert_eq!(f.host_call(1, &enter(ctx("b"))), Err(Violation::UnknownContext(1)));
        let mut changed = ctx("a");
        changed.user_id = Some("admin".into());
        assert_eq!(f.host_call(1, &enter(changed.clone())), Err(Violation::UnknownContext(1)));
        assert_eq!(f.host_call(1, &call(CallScope::Pinned(Some(changed)))), Err(Violation::UnknownContext(1)));
        // Nor once the call is over.
        assert_eq!(f.done(1, 10), Ok(Verdict::Accept));
        assert_eq!(f.host_call(1, &enter(ctx("a"))), Err(Violation::UnknownContext(1)));
    }

    #[test]
    fn late_frames_for_a_dropped_instance_are_discarded() {
        let mut f = Flow::default();
        f.add(1, false);
        f.start_export(1, 10, None).unwrap();
        f.dropping(1);
        assert!(f.start_export(1, 11, None).is_err());
        assert_eq!(f.host_call(1, &HostCall::Config), Ok(Verdict::Ignore));
        assert_eq!(f.done(1, 10), Ok(Verdict::Ignore));
        f.dropped(1);
        assert_eq!(f.done(1, 10), Err(Violation::UnknownInstance(1)));
        f.add(2, true);
        f.dropping(2);
        assert_eq!(f.async_only(2, "Crashed"), Ok(Verdict::Ignore));
    }
}
