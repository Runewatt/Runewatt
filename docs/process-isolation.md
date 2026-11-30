# Out-of-process plugins

An option, off by default, that runs plugins in one locked-down worker process on Linux instead of
inside the server. Decided 2026-11-29 (STATUS.md). In-process stays the default and the only mode
on Windows and macOS. This page is the plan; each release below says when it shipped.

## Where the process boundary goes

Not at `HostBridge`. Most capability checks live in `runewatt-plugin-host/src/runtime.rs`
(`PluginState`, `Shared`): grants for service calls and events, rate limits, state budgets, timer
and subscription limits, the storage quota, the reserved `__runewatt` storage keys (the LAN
keystore's private keys live under `__runewatt_lan/state`), log sanitizing. Run that in the worker
and an escaped plugin skips them. Before v0.3.134 `CoreBridge` re-checked only some of them; release 1 below made it repeat the
ones a worker could otherwise skip.

The boundary goes at the guest: the worker holds only the wasmtime `Engine`, `Component`s,
`Store`s (an empty WASI context), the memory limiter, fuel and the guest output tail. Every
`runewatt:*` import becomes a request to the server, which keeps the actor, mailbox, `Shared`,
timers, subscriptions, `LanSession` (sockets, keystore, TLS pins, BlueZ) and `HostBridge` as they
are. Capability checks don't move.

| Piece | Process | What crosses |
|---|---|---|
| `HostBridge` / `CoreBridge` (entities, events, services, storage, HTTP) | server | nothing new |
| `ActorHandle`: deadlines, in-flight cap, latency | server | `CallExport{instance, kind, args}` → `Done{result, mem_bytes}` |
| Supervision: backoff, `StopReason`, disabling | server | worker death → `Outcome::Crashed` |
| Timers, event subscriptions | server | firing → `CallExport(on_timer / on_event)` |
| `runewatt:lan`, `runewatt:udp`, `runewatt:ble`, keystore signing | server (`LanSession`) | `LanOp` → `LanReply`, bytes copied |
| `runewatt:locale` | server | request and reply |
| Fuel, memory cap, WASI clocks and random, output tail | worker | `mem_bytes` and output ride back |
| Wall-clock timeout | server | `DropInstance`, SIGKILL after 2 s |
| Compiling (Cranelift or Pulley), the load-time type check, in-memory cache | worker | `LoadComponent{digest, wasm, engine, api, undeclared}`; recompiled after a worker restart |
| On-disk compiled cache | none | not added: an escaped worker could poison what the next one loads |
| Signature checks, shape caps, config schemas | server | only verified wasm is sent |

**No file descriptors are passed.** An unconnected UDP socket would let escaped code send
anywhere, a connected TCP socket allows raw I/O past the pin check, and a listener accepts anyone.
Everything is brokered as bytes; copying costs throughput (measure listener-heavy plugins).

## The protocol

- `socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC)`, the child's end as fd 3. The worker is
  `runewatt plugin-worker` (a hidden subcommand), spawned with a cleared environment, null stdin and
  stdout, stderr rate-limited into the log, `kill_on_drop` and `PR_SET_PDEATHSIG`. The executable
  is opened at startup so an upgrade can't swap it. A handshake checks the protocol version.
- Frames: a u32 length, at most 1 MiB (`LoadComponent` up to the component size cap, and
  `HostReply` up to the largest HTTP response plus 1 MiB). An oversize frame or a decode
  error kills the worker.
- postcard, with JSON carried as strings (postcard can't do `serde_json::Value`).
- Multiplexed `{req_id, instance}` frames both ways. Server → worker: `Hello`, `LoadComponent`,
  `Instantiate`, `CallExport`, `DropInstance`, `Shutdown`. Worker → server: `HostCall` while an
  export runs.
- Backpressure: one export in flight per sync instance; a host call only while the server has an
  export in flight for that instance, one at a time. Anything else kills the worker.
- Worker death: actors with a call in flight crash with "plugin worker exited"; idle ones restart
  without counting a failure, so innocent plugins aren't disabled. The worker respawns with its
  own backoff.
- The server assigns instance handles. With one worker, an escaped plugin can forge any handle:
  its worst case is the union of loaded plugins' grants, never tokens, private keys, files or raw
  network. Per-tier workers narrow it later.
- Experimental async plugins (WASI 0.3 draft) are refused in worker mode until a later release.

## Releases

1. **Done in v0.3.134.** Server-side defense in depth (no new process): `CoreBridge` refuses the
   reserved storage keys (the LAN state goes through the new `HostBridge::lan_state_get/set`),
   enforces the storage quota, `get_state` takes the plugin id and checks owned-or-readable, and
   `services:call` and event grants are checked server-side too. `PluginPolicy.grants` carries the
   plugin's full grants; the test is `the_bridge_refuses_what_the_plugin_was_not_granted` in
   `runewatt-server/src/plugins/bridge.rs`.
2. **Done in v0.3.138.** Serializable LAN ops: `Shared::lan_op(LanOp) -> LanReply` replaces the
   closures in the lan, udp, ble, serial and draft host impls. The ops, the replies and the
   executor are in `runewatt-plugin-host/src/lan_ops.rs`, with a test that round-trips every op
   through postcard and JSON.
3. **Done in v0.3.149.** `PluginState` is now only the store side; the checks, timers and
   subscriptions moved to `HostSide` in `runewatt-plugin-host/src/runtime.rs`, which the
   versioned impls reach only as `HostCall` → `HostReply` through a `HostLink` (direct in
   production). The calls, the replies and the links are in `runewatt-plugin-host/src/host_call.rs`,
   with a test that round-trips every call and reply through postcard and JSON; the sandbox tests
   run through `PluginManager::with_wire_loopback`, which pushes every call through postcard.
4. **Done in v0.3.150.** The worker protocol is in `runewatt-plugin-host/src/ipc/`:
   - `frame.rs`: length-prefixed postcard frames, each up to 1 MiB plus 64 KiB for the rest of
     the message, so a full-size storage value fits. `LoadComponent` goes up to the component
     size cap.
   - `messages.rs`: the messages.
   - `flow.rs`: the backpressure rules.
   - `server.rs`: `WorkerConn`, and a `RemoteInstance` that stands in for the in-process
     instance and answers each `HostCall` through its `HostSide`.
   - `worker.rs`: engines, components and stores, plus a `WorkerLink` that sends each
     `HostCall` over the socket.

   The hidden `runewatt plugin-worker` subcommand serves fd 3, on Linux only. The worker gets a
   cleared environment, null stdin and stdout, stderr rate-limited into the log, `kill_on_drop`
   and `PR_SET_PDEATHSIG`. Worker mode is chosen when a `PluginManager` is created: only on
   Linux, and only with the undocumented `RUNEWATT_PLUGIN_WORKER_EXPERIMENTAL=1`. Experimental
   async plugins are refused in it.

   Tests: unit tests over in-memory streams (so they run on every platform) cover frames,
   every message, the backpressure rules and a worker serving a server.
   `plugins_run_in_a_worker_process` in `tests/sandbox.rs` runs real plugins in a worker
   process. A CI step reruns the sandbox tests with sync plugins in a worker
   (`PluginManager::with_worker`, switched on by `RUNEWATT_TEST_PLUGIN_WORKER=1`).

   Deferred:
   - Done in v0.3.155: moving the load-time type check into the worker (release 6, below).
   - Done in v0.3.157: replies over the frame cap (HTTP response bodies above 1 MiB) failed
     with `limit exceeded` in worker mode. `HostReply` frames, which only the server sends,
     may now be as large as the largest HTTP response the settings allow (256 MiB) plus
     1 MiB. The worker's own frames stay at 1 MiB, so a request body over 1 MiB (the
     setting's default) still fails in worker mode.
5. **Done in v0.3.152.** Supervision, in `ipc/server.rs`:
   - A worker that doesn't confirm `DropInstance` within 2 s is killed (SIGKILL, through
     `kill_on_drop`). Frames for a dropping instance are discarded meanwhile, so a worker
     can't keep the server busy with them for longer.
   - When the worker dies, the plugin that was running a call there crashes and counts it, as
     before. Idle plugins aren't blamed: they start again in the next worker without a crash
     on their record (`Outcome::WorkerLost`).
   - The next worker starts after a backoff: 250 ms after a worker that died quickly, doubling
     with each quick death in a row, up to 15 s; a worker that lived a minute starts the count
     over. Plugins wait it out in `Starting`, so a crashing worker can't disable them.
   - `PluginManager::worker_status()`: running, pid, uptime, restarts, why the last worker
     ended, and its resident memory (`/proc/<pid>/status`). Each plugin's memory already rides
     back with every call. The Plugins page shows it in release 8.
   - The worker is started from `/proc/self/exe`, so after an upgrade replaces the binary on
     disk a new worker is still the server's own version.

   Tests: fake workers that ignore `DropInstance` (killed, even while flooding frames for it)
   and that confirm it (kept), the backoff steps, and in `plugins_run_in_a_worker_process` a
   real worker killed with SIGKILL: an idle plugin comes back in a new worker with no crash
   counted, and `worker_status` shows the restart and the new pid.
6. Lockdown before any wasm is read, in two steps.
   - **First step done in v0.3.153** (`ipc/lockdown.rs`). Before it reads from the server or
     starts a thread, `runewatt plugin-worker` locks itself down.
     - Required: cwd `/`, no core files, every fd above 3 closed, `no_new_privs`, not
       dumpable. If one fails, the worker refuses to run plugins.
     - Best effort, reported: Landlock with no rules, so the worker opens no file. From ABI 4
       it also binds and connects no TCP port. From ABI 6 it reaches no abstract Unix socket
       and signals no process outside itself.
     - The worker reports its lockdown in `Hello` (protocol version 2), and
       `PluginManager::worker_status()` shows it. The server logs a warning when there's no
       Landlock.
     - `runewatt plugin-worker --self-test` locks down, then tries what the lockdown forbids.
       `the_worker_locks_itself_down` in `tests/sandbox.rs` runs it in CI.
   - **Second step done in v0.3.154** (`ipc/seccomp.rs`): a seccomp allowlist, the last step
     of the lockdown, installed once the worker's socket is set up. It's required: a worker
     that can't install it doesn't run.
     - About 60 syscalls get through: reading and writing, memory, threads, the async
       runtime's polling, signals, time and randomness.
     - Anything else kills the worker: `socket`, `connect`, `bind`, `listen`, `execve`,
       `ptrace`, `kill`, and the rest.
     - Some calls get through only with the right arguments:
       - `clone` only with `CLONE_THREAD`, so no new processes. `clone3` answers `ENOSYS`, so
         the C library falls back to `clone`.
       - `tgkill` only on the worker itself.
       - `prctl` only `PR_SET_NAME`.
       - `socketpair` only for Unix sockets, which the runtime's signal handling makes.
     - `openat` and `open` fail with `EACCES` instead of killing. Libraries probe cgroup files
       for the CPU count and carry on without them.
     - The architecture is checked first, and x32 numbers are refused. x86-64 and arm64 only.
     - The set was learned in CI. With `RUNEWATT_PLUGIN_WORKER_SECCOMP=log` in the server's
       environment, the filter logs instead of killing (`dmesg | grep type=1326`). That finds
       what another kernel or C library needs.
     - A unit test runs the BPF program the way the kernel does, call by call. The self-test
       forks two locked-down children. One makes a forbidden call and must die of `SIGSYS`.
       The other starts threads and an async runtime and must exit cleanly. When CI fails,
       it prints the syscalls the filter refused.
   - **Done in v0.3.155**: the load-time type check runs in the worker, so in worker mode no
     plugin wasm is compiled outside the lockdown. `LoadComponent` carries the contract
     (`api`) and the extensions the manifest doesn't declare. The worker compiles the
     component, checks its imports and exports against the contract, and refuses imports
     from an undeclared extension. A mismatch comes back as `LinkFailed` and fails the load
     as before. The server still checks signatures and shape caps first.
7. **Done in v0.3.156** (`ipc/cgroup.rs`): a cgroup v2 memory cap where the server's cgroup
   is delegated to it. Otherwise there's no cap, and the worker status says why.
   - Set up before the first worker starts, under the server's own cgroup:
     - The server moves itself into a `runewatt-server` leaf, because a cgroup can hand the
       memory controller to its children only while it holds no processes itself.
     - It turns on `+memory` for the children.
     - It creates `runewatt-plugin-worker` with `memory.max`, `memory.swap.max` 0 and
       `memory.oom.group` 1.
   - The cap is 1 GiB for all plugins together: four plugins at the 256 MiB a plugin may be
     given. `RUNEWATT_PLUGIN_WORKER_MEMORY_MB` changes it (at least 32), and `0` turns it off.
   - The worker moves itself in between fork and exec, by writing `0` to `cgroup.procs`, so
     all its memory is charged there. The server then checks `/proc/<pid>/cgroup`.
   - The kernel kills a worker that goes over, and a new one starts as after any worker
     death. The exit reason says it went over the cap (`oom_kill` in `memory.events`).
   - `WorkerStatus` gains `memory_cap_bytes`, `memory_used_bytes` (the cgroup's
     `memory.current`), `memory_cap_error` and `oom_kills`.
   - Running as root, the server uses only a cgroup systemd delegated (marked
     `trusted.delegate`) or a container's own cgroup namespace. Root can write any cgroup,
     but systemd owns the ones it didn't delegate.
   - Unit tests run the setup on a directory standing in for the cgroup tree. A CI step runs
     the worker test as a `systemd-run -p Delegate=yes` service and checks the worker is in
     its capped cgroup.
   - The optional systemd drop-in (`sudo systemctl edit runewatt`). The packaged unit's
     `ProtectControlGroups=yes` makes every cgroup read-only, the delegated one included:

     ```ini
     [Service]
     Delegate=memory
     # systemd 257 and later: a cgroup namespace of its own, writable where delegated.
     ProtectControlGroups=private
     # Older systemd (Debian 12, Ubuntu 24.04, Raspberry Pi OS 12) instead:
     # ProtectControlGroups=no
     ```

     CI checks only `Delegate=yes`, not the drop-in under the packaged unit's other
     settings. The user docs will get the drop-in with release 8's setting.
8. **Done in v0.3.158**: the setting (`plugin_isolation`, Settings › Plugins › Runtime, applies
   on restart), the flag `--plugin-isolation` and `RUNEWATT_PLUGIN_ISOLATION`, and the status
   on the Plugins page (`runewatt/plugins/worker`): uptime, restarts, memory against the cap,
   the lockdown, and why the last process ended. docs/systemd.md has the user's side and the
   drop-in. `systemd.yml` runs the packaged unit with the drop-in on amd64 and arm64. It
   checks the plugin process stays up with its seccomp filter and in its capped cgroup.
   `RUNEWATT_PLUGIN_WORKER_EXPERIMENTAL=1` still works. The large-reply frame cap came first,
   in v0.3.157.
9. Later: async plugins in the worker; per-tier workers.

## Open risks

- One worker: an escape gets every loaded plugin's grants, keystore signing included.
- The syscall set wasmtime needs differs by architecture and engine (signal traps, `mprotect`,
  `membarrier` on aarch64, `clone3`). x86-64 was learned in CI with `SECCOMP_RET_LOG`. arm64
  isn't tested in CI yet: try `RUNEWATT_PLUGIN_WORKER_SECCOMP=log` there first.
- The hardened systemd unit's `SystemCallFilter`, `ProtectControlGroups` and `RestrictNamespaces`
  may block seccomp, Landlock or cgroups; Docker's seccomp profile and old Pi kernels may lack
  Landlock.
- Without a delegated cgroup there's no kernel memory cap (`RLIMIT_AS` is useless with wasmtime's
  reservations).
- Every host call becomes a round trip: measure chatty plugins with `measure.yml` before release 8.
- Blame after a worker crash is guesswork; avoid respawn storms.
- The call context (`call_started` / `call_finished`) must stay right across processes.
