//! The server's view of what each instance in the worker may send, which is how it holds the
//! worker to the backpressure rules: one export in flight per instance, and a host call only
//! while the server has an export in flight for that instance, one at a time. Anything else is
//! a [`Violation`], and the server kills the worker.

use super::messages::PROTOCOL_VERSION;
use crate::host_call::HostCall;
use std::collections::HashMap;

/// Something a well-behaved worker never sends.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Violation {
    #[error("frame for unknown instance {0}")]
    UnknownInstance(u64),
    #[error("host call from instance {0}, which has no export running")]
    HostCallWhileIdle(u64),
    #[error("second host call from instance {0} before the first was answered")]
    HostCallInFlight(u64),
    #[error("{1} from instance {0}: only async plugins use it, and they don't run in the worker")]
    AsyncOnly(u64, &'static str),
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
    /// The `req_id` of the export in flight.
    export: Option<u64>,
    /// A host call waits for its reply.
    host_call: bool,
    /// `DropInstance` was sent; the worker hasn't confirmed yet.
    dropping: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Flow {
    instances: HashMap<u64, Slot>,
}

impl Flow {
    pub(crate) fn add(&mut self, instance: u64) {
        self.instances.insert(instance, Slot::default());
    }

    /// The server is about to send `CallExport`. A second one while the first runs is refused
    /// (a host bug: the actor runs one call at a time).
    pub(crate) fn start_export(&mut self, instance: u64, req_id: u64) -> Result<(), String> {
        let slot = self.instances.get_mut(&instance).filter(|s| !s.dropping);
        let slot = slot.ok_or_else(|| format!("instance {instance} is gone"))?;
        if let Some(running) = slot.export {
            return Err(format!("instance {instance} is already running request {running}"));
        }
        slot.export = Some(req_id);
        Ok(())
    }

    /// The worker sent a host call for `instance`.
    pub(crate) fn host_call(&mut self, instance: u64, call: &HostCall) -> Result<Verdict, Violation> {
        let slot = self.instances.get_mut(&instance).ok_or(Violation::UnknownInstance(instance))?;
        if slot.dropping {
            return Ok(Verdict::Ignore);
        }
        match call {
            HostCall::CallStarted { .. } => return Err(Violation::AsyncOnly(instance, "CallStarted")),
            HostCall::CallFinished => return Err(Violation::AsyncOnly(instance, "CallFinished")),
            // Only the async world pins a call's parent context. From the worker it would choose
            // what the call looks caused by, and hide a cycle from the guard (v0.4 review).
            HostCall::ServiceCall { scope: crate::host_call::CallScope::Pinned(_), .. } => {
                return Err(Violation::AsyncOnly(instance, "ServiceCall with a pinned context"));
            }
            _ => {}
        }
        if slot.export.is_none() {
            return Err(Violation::HostCallWhileIdle(instance));
        }
        if slot.host_call {
            return Err(Violation::HostCallInFlight(instance));
        }
        slot.host_call = true;
        Ok(Verdict::Accept)
    }

    /// The server is about to answer the host call (before sending, so the worker's next call
    /// can't arrive first).
    pub(crate) fn host_replied(&mut self, instance: u64) {
        if let Some(slot) = self.instances.get_mut(&instance) {
            slot.host_call = false;
        }
    }

    /// The worker sent `Done` for request `req_id` on `instance`.
    pub(crate) fn done(&mut self, instance: u64, req_id: u64) -> Result<Verdict, Violation> {
        let slot = self.instances.get_mut(&instance).ok_or(Violation::UnknownInstance(instance))?;
        if slot.dropping {
            return Ok(Verdict::Ignore);
        }
        match slot.export {
            None => Err(Violation::DoneWhileIdle(instance)),
            Some(running) if running != req_id => Err(Violation::WrongExport(instance, req_id, running)),
            Some(_) if slot.host_call => Err(Violation::DoneDuringHostCall(instance)),
            Some(_) => {
                slot.export = None;
                Ok(Verdict::Accept)
            }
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
    use crate::bridge::Context;

    #[test]
    fn a_host_call_needs_an_export_in_flight() {
        let mut f = Flow::default();
        f.add(1);
        assert_eq!(f.host_call(1, &HostCall::Config), Err(Violation::HostCallWhileIdle(1)));
        assert_eq!(f.host_call(2, &HostCall::Config), Err(Violation::UnknownInstance(2)));
        f.start_export(1, 10).unwrap();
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
        f.add(1);
        f.add(2);
        f.start_export(1, 10).unwrap();
        assert!(f.start_export(1, 11).unwrap_err().contains("already running request 10"));
        // Other instances are independent.
        f.start_export(2, 12).unwrap();
        assert_eq!(f.done(1, 12), Err(Violation::WrongExport(1, 12, 10)));
        assert_eq!(f.done(1, 10), Ok(Verdict::Accept));
        f.start_export(1, 13).unwrap();
    }

    #[test]
    fn async_only_calls_are_refused_in_worker_mode() {
        let mut f = Flow::default();
        f.add(1);
        f.start_export(1, 10).unwrap();
        let started = HostCall::CallStarted { context: Context::default() };
        assert_eq!(f.host_call(1, &started), Err(Violation::AsyncOnly(1, "CallStarted")));
        assert_eq!(f.host_call(1, &HostCall::CallFinished), Err(Violation::AsyncOnly(1, "CallFinished")));
        // Nor may it choose a call's parent context; the ambient one is what sync plugins send.
        let call = |scope| HostCall::ServiceCall {
            domain: "light".into(),
            service: "turn_on".into(),
            target_entity_ids: vec![],
            return_response: false,
            data: "{}".into(),
            scope,
        };
        let forged = Context { id: "01JFORGEDPARENTCONTEXT0000".into(), ..Context::default() };
        assert!(f.host_call(1, &call(crate::host_call::CallScope::Pinned(Some(forged)))).is_err());
        assert!(f.host_call(1, &call(crate::host_call::CallScope::Pinned(None))).is_err());
        assert_eq!(f.host_call(1, &call(crate::host_call::CallScope::Ambient)), Ok(Verdict::Accept));
    }

    #[test]
    fn late_frames_for_a_dropped_instance_are_discarded() {
        let mut f = Flow::default();
        f.add(1);
        f.start_export(1, 10).unwrap();
        f.dropping(1);
        assert!(f.start_export(1, 11).is_err());
        assert_eq!(f.host_call(1, &HostCall::Config), Ok(Verdict::Ignore));
        assert_eq!(f.done(1, 10), Ok(Verdict::Ignore));
        f.dropped(1);
        assert_eq!(f.done(1, 10), Err(Violation::UnknownInstance(1)));
    }
}
