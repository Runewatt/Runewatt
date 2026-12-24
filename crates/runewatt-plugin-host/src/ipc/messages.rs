//! What crosses the socket. Every frame is a [`Frame`]: the request it belongs to, the instance
//! it is about, and the message. The server numbers its requests and the worker answers with
//! the same `req_id`; the worker numbers its host calls and the server answers those the same
//! way. Instance handles are the server's.

use super::frame::{MAX_FRAME, MAX_REPLY_FRAME, max_load_frame};
use crate::bridge::{BridgeError, Context, Event, ServiceCall};
use crate::host_call::{HostCall, HostReply};
use crate::policy::EngineKind;
use serde::{Deserialize, Serialize};

/// Bumped on any change to these types; the handshake refuses a mismatch.
pub(crate) const PROTOCOL_VERSION: u32 = 7;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Frame<M> {
    pub req_id: u64,
    /// 0 for messages about no instance (`Hello`, `LoadComponent`, `Shutdown`).
    pub instance: u64,
    pub msg: M,
}

/// Server → worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum ToWorker {
    Hello {
        version: u32,
    },
    /// Compile a component (already verified and shape-checked by the server), type-check it
    /// against `api`, and keep it under `digest`. The server compiles no plugin wasm itself.
    /// Recompiled after a worker restart: nothing is cached on disk.
    LoadComponent {
        digest: String,
        wasm: Vec<u8>,
        engine: EngineKind,
        api: Api,
        /// Extensions the manifest doesn't declare: importing one fails the type check.
        undeclared: Vec<UndeclaredExtension>,
    },
    /// Make a store and instance of a loaded component as the frame's `instance`. An async
    /// instance ([`Api::Draft0_3`]) starts `run` itself once `init` has returned ok, and its
    /// `fuel_per_call` is topped up every 100 ms instead of at each call.
    Instantiate {
        digest: String,
        engine: EngineKind,
        api: Api,
        memory_bytes: u64,
        fuel_per_call: u64,
        fuel_yield_interval: u64,
        /// Events an async instance's `stream<event>` holds before more are dropped.
        stream_buffer: u32,
    },
    /// Run one export on the frame's `instance`. Answered with [`FromWorker::Done`]. An async
    /// instance runs several at once.
    CallExport {
        kind: ExportKind,
    },
    /// Drop the instance, even mid-call. Answered with [`FromWorker::Ok`] once it is gone.
    DropInstance,
    /// The answer to the worker's host call with the same `req_id`.
    HostReply(HostReply),
    /// An event for the async instance's stream numbered `req_id` (the worker numbers its
    /// streams in [`HostCall::EventStream`]).
    StreamEvent(EventText),
    /// The stream numbered `req_id` has ended: its subscription is gone.
    StreamEnded,
    Shutdown,
}

impl ToWorker {
    /// The largest frame this message may be.
    pub(crate) fn max_frame(&self) -> usize {
        match self {
            ToWorker::LoadComponent { .. } => max_load_frame(),
            ToWorker::HostReply(_) => MAX_REPLY_FRAME,
            _ => MAX_FRAME,
        }
    }
}

/// Worker → server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum FromWorker {
    /// The worker's protocol version, and how it locked itself down before reading anything.
    Hello { version: u32, lockdown: Lockdown },
    /// `LoadComponent`, `Instantiate` or `DropInstance` succeeded.
    Ok,
    /// `LoadComponent` or `Instantiate` failed: a compile error, or a trap in the component's
    /// start functions.
    Failed(String),
    /// `LoadComponent` compiled the component, but it doesn't match the contract or imports an
    /// extension its manifest doesn't declare.
    LinkFailed(String),
    /// A `CallExport` finished. `mem_bytes` is the instance's linear memory, all memories
    /// together. `output` is the tail of the guest's stdout and stderr, sent with a crash
    /// (the only time anyone sees it), else empty.
    Done { result: ExportResult, mem_bytes: u64, output: String },
    /// A host call from the frame's `instance`: from the export it runs, or, async, from any
    /// of its tasks.
    HostCall(HostCall),
    /// An async instance died outside an export: `run` failed or trapped.
    Crashed { message: String, mem_bytes: u64, output: String },
    /// The async instance dropped its stream numbered `req_id`.
    StreamClosed,
}

/// How the worker locked itself down (`ipc/lockdown.rs`), as it reports in `Hello`. Shown on
/// the Plugins page; the server trusts it only as far as a worker that hasn't been taken over
/// yet can be trusted, which is the moment it sends it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(rename = "WorkerLockdown"))]
pub struct Lockdown {
    pub no_new_privs: bool,
    pub not_dumpable: bool,
    /// The kernel's Landlock ABI, 0 without Landlock.
    pub landlock_abi: u32,
    /// No file can be opened.
    pub landlock_fs: bool,
    /// No TCP port can be bound or connected to (ABI 4).
    pub landlock_net: bool,
    /// No abstract Unix socket or process outside the worker can be reached (ABI 6).
    pub landlock_scoped: bool,
    /// Why there's no Landlock, when there isn't.
    pub landlock_error: Option<String>,
    /// The seccomp allowlist is installed (the worker doesn't run without it).
    pub seccomp: bool,
    /// It logs instead of killing (`RUNEWATT_PLUGIN_WORKER_SECCOMP=log`).
    pub seccomp_log_only: bool,
}

/// An extension's WIT package, which a component may import only when its manifest declares
/// the extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UndeclaredExtension {
    pub extension: String,
    pub package: String,
}

/// The contract an instance is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Api {
    V0_1,
    V0_2,
    /// The experimental async contract (WASI 0.3 draft), on the async engine. Its exports
    /// overlap and its tasks make host calls between them.
    Draft0_3,
}

impl Api {
    /// Exports and host calls overlap.
    pub(crate) fn concurrent(self) -> bool {
        self == Api::Draft0_3
    }
}

/// One export call, with its arguments. JSON travels as text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum ExportKind {
    Init {
        config: String,
    },
    Shutdown,
    OnEvent(EventText),
    OnServiceCall(ServiceCallText),
    /// Contract 0.1 timers are numbered.
    OnTimer {
        id: u64,
    },
    /// Contract 0.2 timers are named.
    OnTimerKey {
        key: String,
    },
    OnConfigChanged {
        config: String,
    },
}

/// How an export call ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum ExportResult {
    /// It returned, with a service call's response (JSON) where there is one.
    Ok(Option<String>),
    /// It returned an error; the instance is healthy.
    Plugin(BridgeError),
    /// It trapped, ran out of fuel or memory: the instance is dead. Described as the user
    /// sees it, without the output tail.
    Crash(String),
}

/// [`Event`] with its data as JSON text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EventText {
    pub event_type: String,
    pub data: String,
    pub origin: String,
    pub time_fired: String,
    pub context: Context,
}

impl From<Event> for EventText {
    fn from(e: Event) -> Self {
        EventText {
            event_type: e.event_type,
            data: e.data.to_string(),
            origin: e.origin,
            time_fired: e.time_fired,
            context: e.context,
        }
    }
}

impl EventText {
    pub(crate) fn into_event(self) -> Event {
        Event {
            event_type: self.event_type,
            data: serde_json::from_str(&self.data).unwrap_or_default(),
            origin: self.origin,
            time_fired: self.time_fired,
            context: self.context,
        }
    }
}

/// [`ServiceCall`] with its data as JSON text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ServiceCallText {
    pub domain: String,
    pub service: String,
    pub data: String,
    pub target_entity_ids: Vec<String>,
    pub return_response: bool,
    pub context: Option<Context>,
}

impl From<ServiceCall> for ServiceCallText {
    fn from(c: ServiceCall) -> Self {
        ServiceCallText {
            domain: c.domain,
            service: c.service,
            data: c.data.to_string(),
            target_entity_ids: c.target_entity_ids,
            return_response: c.return_response,
            context: c.context,
        }
    }
}

impl ServiceCallText {
    pub(crate) fn into_call(self) -> ServiceCall {
        ServiceCall {
            domain: self.domain,
            service: self.service,
            data: serde_json::from_str(&self.data).unwrap_or_default(),
            target_entity_ids: self.target_entity_ids,
            return_response: self.return_response,
            context: self.context,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;

    fn ctx() -> Context {
        Context { id: "01JDCTX".into(), parent_id: None, user_id: Some("u1".into()) }
    }

    fn event() -> EventText {
        EventText {
            event_type: "state_changed".into(),
            data: r#"{"entity_id":"light.kitchen","new_state":{"state":"on"}}"#.into(),
            origin: "LOCAL".into(),
            time_fired: "2026-11-29T10:00:00Z".into(),
            context: ctx(),
        }
    }

    fn service_call() -> ServiceCallText {
        ServiceCallText {
            domain: "climate".into(),
            service: "set_temperature".into(),
            data: r#"{"temperature":21.5}"#.into(),
            target_entity_ids: vec!["climate.den".into()],
            return_response: true,
            context: Some(ctx()),
        }
    }

    /// One of every message, kind and result. The matches have no wildcard, so a new variant
    /// fails to compile here until it gets a sample.
    fn every_to_worker() -> Vec<ToWorker> {
        let kinds = vec![
            ExportKind::Init { config: r#"{"name":"Den"}"#.into() },
            ExportKind::Shutdown,
            ExportKind::OnEvent(event()),
            ExportKind::OnServiceCall(service_call()),
            ExportKind::OnTimer { id: 3 },
            ExportKind::OnTimerKey { key: "poll".into() },
            ExportKind::OnConfigChanged { config: "{}".into() },
        ];
        let mut seen = [false; 7];
        for k in &kinds {
            seen[match k {
                ExportKind::Init { .. } => 0,
                ExportKind::Shutdown => 1,
                ExportKind::OnEvent(_) => 2,
                ExportKind::OnServiceCall(_) => 3,
                ExportKind::OnTimer { .. } => 4,
                ExportKind::OnTimerKey { .. } => 5,
                ExportKind::OnConfigChanged { .. } => 6,
            }] = true;
        }
        assert!(seen.iter().all(|s| *s), "every ExportKind needs a sample");
        let mut v = vec![
            ToWorker::Hello { version: PROTOCOL_VERSION },
            ToWorker::LoadComponent {
                digest: "sha256:ab".into(),
                wasm: vec![0, 0x61, 0x73, 0x6d],
                engine: EngineKind::Pulley,
                api: Api::V0_2,
                undeclared: vec![UndeclaredExtension {
                    extension: "runewatt:lan".into(),
                    package: "runewatt:lan/".into(),
                }],
            },
            ToWorker::Instantiate {
                digest: "sha256:ab".into(),
                engine: EngineKind::Cranelift,
                api: Api::V0_1,
                memory_bytes: 64 << 20,
                fuel_per_call: 4_000_000_000,
                fuel_yield_interval: 10_000_000,
                stream_buffer: 64,
            },
            ToWorker::DropInstance,
            ToWorker::HostReply(HostReply::Text("sensor.den".into())),
            ToWorker::StreamEvent(event()),
            ToWorker::StreamEnded,
            ToWorker::Shutdown,
        ];
        v.extend(kinds.into_iter().map(|kind| ToWorker::CallExport { kind }));
        let mut seen = [false; 9];
        for m in &v {
            seen[match m {
                ToWorker::Hello { .. } => 0,
                ToWorker::LoadComponent { .. } => 1,
                ToWorker::Instantiate { .. } => 2,
                ToWorker::CallExport { .. } => 3,
                ToWorker::DropInstance => 4,
                ToWorker::HostReply(_) => 5,
                ToWorker::Shutdown => 6,
                ToWorker::StreamEvent(_) => 7,
                ToWorker::StreamEnded => 8,
            }] = true;
        }
        assert!(seen.iter().all(|s| *s), "every ToWorker needs a sample");
        v
    }

    fn every_from_worker() -> Vec<FromWorker> {
        let results = vec![
            ExportResult::Ok(Some(r#"{"ok":true}"#.into())),
            ExportResult::Ok(None),
            ExportResult::Plugin(BridgeError::Invalid("out of range".into())),
            ExportResult::Crash("CPU budget exhausted (out of fuel)".into()),
        ];
        let mut v = vec![
            FromWorker::Hello {
                version: PROTOCOL_VERSION,
                lockdown: Lockdown { landlock_abi: 6, ..Default::default() },
            },
            FromWorker::Ok,
            FromWorker::Failed("not a component".into()),
            FromWorker::LinkFailed("component does not match".into()),
            FromWorker::HostCall(HostCall::StorageSet { key: "k".into(), value: vec![1, 2] }),
            FromWorker::HostCall(HostCall::Config),
            FromWorker::Crashed { message: "run failed: gone".into(), mem_bytes: 1 << 20, output: "tail".into() },
            FromWorker::StreamClosed,
        ];
        v.extend(results.into_iter().map(|result| FromWorker::Done {
            result,
            mem_bytes: 1 << 20,
            output: "thread 'main' panicked".into(),
        }));
        let mut seen = [false; 8];
        for m in &v {
            seen[match m {
                FromWorker::Hello { .. } => 0,
                FromWorker::Ok => 1,
                FromWorker::Failed(_) => 2,
                FromWorker::Done { .. } => 3,
                FromWorker::HostCall(_) => 4,
                FromWorker::LinkFailed(_) => 5,
                FromWorker::Crashed { .. } => 6,
                FromWorker::StreamClosed => 7,
            }] = true;
        }
        assert!(seen.iter().all(|s| *s), "every FromWorker needs a sample");
        v
    }

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(v: T) {
        let frame = Frame { req_id: 9, instance: 4, msg: v };
        let bytes = super::super::frame::encode(&frame, max_load_frame()).expect("encode");
        let back: Frame<T> = super::super::frame::decode(&bytes[4..]).expect("decode");
        assert_eq!(back, frame);
    }

    #[test]
    fn every_message_round_trips_through_postcard() {
        for m in every_to_worker() {
            round_trip(m);
        }
        for m in every_from_worker() {
            round_trip(m);
        }
    }

    #[test]
    fn only_components_and_host_replies_get_a_larger_frame_cap() {
        for m in every_to_worker() {
            let want = match m {
                ToWorker::LoadComponent { .. } => max_load_frame(),
                ToWorker::HostReply(_) => MAX_REPLY_FRAME,
                _ => MAX_FRAME,
            };
            assert_eq!(m.max_frame(), want, "{m:?}");
        }
    }

    /// An HTTP response well over 1 MiB reaches a plugin in the worker.
    #[test]
    fn a_large_http_response_fits_a_host_reply_frame() {
        let body = vec![7u8; 8 << 20];
        let reply = HostReply::Http(crate::bridge::HttpResponse {
            status: 200,
            headers: vec![("content-type".into(), "application/octet-stream".into())],
            body,
        });
        let msg = ToWorker::HostReply(reply);
        let bytes = super::super::frame::encode(&Frame { req_id: 1, instance: 1, msg: msg.clone() }, msg.max_frame())
            .expect("fits");
        assert!(bytes.len() - 4 > MAX_FRAME);
        assert!(bytes.len() - 4 <= super::super::frame::max_to_worker_frame(), "the worker reads it");
        // The largest response the settings allow, with room for its headers.
        let headroom = MAX_REPLY_FRAME - super::super::frame::MAX_HTTP_RESPONSE;
        assert!(headroom >= 1 << 20, "{headroom}");
    }

    #[test]
    fn event_and_call_text_keep_their_json() {
        let e = event().into_event();
        assert_eq!(e.data["new_state"]["state"], "on");
        assert_eq!(EventText::from(e), event());
        let c = service_call().into_call();
        assert_eq!(c.data["temperature"], 21.5);
        assert_eq!(ServiceCallText::from(c), service_call());
    }
}
