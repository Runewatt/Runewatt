//! The plugin worker protocol (docs/process-isolation.md): an opt-in mode on Linux
//! where plugins run in separate worker processes, one per [`WorkerTier`], and every
//! `runewatt:*` import crosses a socket as a [`HostCall`](crate::host_call::HostCall).
//!
//! - [`frame`]: length-prefixed postcard frames, capped at 1 MiB (`LoadComponent` at the
//!   component size cap, `HostReply` at the largest HTTP response). An oversize or undecodable
//!   frame ends the connection.
//! - [`messages`]: what crosses, as `{req_id, instance}` frames both ways.
//! - [`flow`]: the backpressure rules the server holds the worker to.
//! - [`server`]: the server's end; a `RemoteInstance` stands in for the in-process instance.
//! - [`remote_async`]: the server's end of an async plugin's instance.
//! - [`worker`]: the worker's end (`runewatt plugin-worker`): engines, components, stores.
//!
//! Worker mode is chosen once, when a `PluginManager` is created: only on Linux, through
//! `PluginManager::with_worker` (the server's `plugin_isolation` setting) or with
//! [`WORKER_ENV`] set to `1`. Everywhere else plugins run in-process, as before.
#![cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "worker mode runs only on Linux; the protocol is built and unit-tested everywhere")
)]

mod cgroup;
mod flow;
mod frame;
#[cfg(target_os = "linux")]
mod lockdown;
mod messages;
mod remote_async;
#[cfg(target_os = "linux")]
mod seccomp;
mod server;
#[cfg(target_os = "linux")]
mod spawn;
mod worker;

pub use cgroup::{DEFAULT_MEMORY_BYTES, MEMORY_ENV};
pub use messages::Lockdown;
pub(crate) use messages::{Api, UndeclaredExtension};
pub(crate) use remote_async::run_instance as run_async;
pub use server::WorkerStatus;

/// Which worker a plugin runs in. Plugins share a worker only with plugins trusted as much, so
/// a plugin that escapes its sandbox reaches no more trusted plugin's grants or secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum WorkerTier {
    /// Verified builds, and packages signed by a key in the trust store.
    Trusted,
    /// Listed in a signed catalog without a verified build, or built by a repository the admin
    /// named.
    Community,
    /// Everything else: a file or link the admin supplied.
    Sideloaded,
}

impl WorkerTier {
    pub const ALL: [WorkerTier; 3] = [WorkerTier::Trusted, WorkerTier::Community, WorkerTier::Sideloaded];

    pub fn name(self) -> &'static str {
        match self {
            WorkerTier::Trusted => "trusted",
            WorkerTier::Community => "community",
            WorkerTier::Sideloaded => "sideloaded",
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// The worker for a package's trust tier. `github_build`: its build was checked against
    /// the repository the admin installed it from.
    pub fn of(tier: runewatt_pkg::provenance::TrustTier, github_build: bool) -> Self {
        use runewatt_pkg::provenance::TrustTier as T;
        match tier {
            T::Verified | T::Signed => WorkerTier::Trusted,
            T::Community => WorkerTier::Community,
            T::Sideloaded if github_build => WorkerTier::Community,
            T::Sideloaded => WorkerTier::Sideloaded,
        }
    }
}
pub(crate) use server::{LoadError, RemoteInstance, WorkerPlan, WorkerPools};
pub use worker::worker_main;
pub use worker::worker_self_test;

use std::ffi::OsString;
use std::path::PathBuf;

/// The environment variable that turns worker mode on (`1`), on Linux only. The server's
/// `plugin_isolation` setting (`RUNEWATT_PLUGIN_ISOLATION`) is the documented way.
#[doc(hidden)]
pub const WORKER_ENV: &str = "RUNEWATT_PLUGIN_WORKER_EXPERIMENTAL";

/// How to start the worker process. It gets a cleared environment plus `env`, and its end of
/// the socket as fd 3.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct WorkerCommand {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

impl WorkerCommand {
    /// This executable's hidden `plugin-worker` subcommand (the server binary). On Linux it
    /// starts `/proc/self/exe`, which in the child is still the binary the server is running,
    /// even after an upgrade replaced or removed the file: a worker never speaks a newer
    /// protocol than its server.
    pub fn plugin_worker() -> std::io::Result<Self> {
        let program =
            if cfg!(target_os = "linux") { PathBuf::from("/proc/self/exe") } else { std::env::current_exe()? };
        Ok(WorkerCommand { program, args: vec!["plugin-worker".into()], env: vec![] })
    }
}

/// The worker to use, from the environment: `Some` only on Linux with [`WORKER_ENV`] set to `1`.
pub(crate) fn from_env() -> Option<WorkerCommand> {
    if !cfg!(target_os = "linux") || std::env::var(WORKER_ENV).ok().as_deref() != Some("1") {
        return None;
    }
    match WorkerCommand::plugin_worker() {
        Ok(cmd) => {
            tracing::warn!("{WORKER_ENV}=1: plugins run in a separate worker process (experimental)");
            Some(cmd)
        }
        Err(e) => {
            tracing::error!("{WORKER_ENV}=1, but this executable can't be found ({e}); plugins run in-process");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::messages::{Frame, FromWorker, ToWorker};
    use super::*;

    /// The whole protocol in memory: a real worker serving a real server connection over a
    /// duplex stream. The component is empty, so it compiles but fails the type check.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_worker_serves_a_server_over_a_stream() {
        let (server_end, worker_end) = tokio::io::duplex(1 << 16);
        let worker = tokio::spawn(worker::serve(worker_end, Lockdown::default()));
        let conn = server::WorkerConn::start(server_end, None, None).await.expect("handshake");

        let wasm = b"(component)".to_vec();
        let engine = crate::policy::EngineKind::Pulley;
        let err = conn.ensure_loaded("sha256:empty", &wasm, engine, Api::V0_2, &[]).await.unwrap_err();
        assert!(
            matches!(&err, LoadError::Link(e) if e.contains("runewatt:plugin")),
            "an empty component lacks the plugin exports: {err}"
        );
        let err = conn.ensure_loaded("sha256:junk", b"not wasm", engine, Api::V0_1, &[]).await.unwrap_err();
        assert!(matches!(err, LoadError::Compile(_)), "{err}");
        assert!(err.to_string().contains("failed to compile"), "{err}");

        // A component that failed its type check isn't kept.
        let err = conn.instantiate_for_test("sha256:empty", engine, Api::V0_2).await.unwrap_err();
        assert!(err.contains("not loaded"), "{err}");
        assert!(!conn.is_dead());

        // The last user lets go: the worker is asked to exit, and does.
        drop(conn);
        assert_eq!(worker.await.unwrap(), Ok(()));
    }

    /// The worker exits on a frame it can't accept.
    #[tokio::test]
    async fn a_worker_exits_on_a_bad_frame() {
        use tokio::io::AsyncWriteExt;
        let (mut server_end, worker_end) = tokio::io::duplex(1 << 16);
        let worker = tokio::spawn(worker::serve(worker_end, Lockdown::default()));
        let hello = Frame { req_id: 1, instance: 0, msg: ToWorker::Hello { version: messages::PROTOCOL_VERSION } };
        server_end.write_all(&frame::encode(&hello, frame::MAX_FRAME).unwrap()).await.unwrap();
        let (reply, _): (Frame<FromWorker>, _) = frame::read_frame(&mut server_end, frame::MAX_FRAME).await.unwrap();
        assert_eq!(reply.msg, FromWorker::Hello { version: messages::PROTOCOL_VERSION, lockdown: Lockdown::default() });
        // A host reply nobody waits for.
        let stray = Frame { req_id: 5, instance: 1, msg: ToWorker::HostReply(crate::host_call::HostReply::Done) };
        server_end.write_all(&frame::encode(&stray, frame::MAX_FRAME).unwrap()).await.unwrap();
        let err = worker.await.unwrap().unwrap_err();
        assert!(err.contains("not waiting"), "{err}");

        let (mut server_end, worker_end) = tokio::io::duplex(1 << 16);
        let worker = tokio::spawn(worker::serve(worker_end, Lockdown::default()));
        server_end.write_all(&[1, 0, 0, 0, 0xff]).await.unwrap();
        let err = worker.await.unwrap().unwrap_err();
        assert!(err.contains("undecodable"), "{err}");
    }
}
