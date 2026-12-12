# Out-of-process plugins

An option, off by default, that runs plugins in locked-down worker processes on Linux instead of
inside the server, one per trust tier. In-process stays the default, and the only mode on Windows
and macOS. It's experimental.

Turn it on with **Settings › Plugins › Runtime › Separate plugin process** (`plugin_isolation`),
`--plugin-isolation` or `RUNEWATT_PLUGIN_ISOLATION=1`. It applies from the next start. On another
platform the server logs a warning and runs plugins in-process. docs/systemd.md has the user's
side, with the drop-in that adds the memory cap.

**Why:** a wasmtime sandbox escape (there were several in 2026, two at CVSS 9.9) would otherwise
land inside the process that holds every token and plugin secret. The worker holds none of them,
and the kernel enforces its memory limit.

## A worker per trust tier

Plugins share a worker only with plugins trusted as much (`WorkerTier`), so an escape from one
reaches only the grants of plugins at its own tier:

| Worker | Plugins |
|---|---|
| `trusted` | Verified builds, and packages signed by a key in the trust store |
| `community` | Listed in a signed catalog without a verified build, or installed from a GitHub repository whose build was checked against it |
| `sideloaded` | Everything else: a file or link the admin supplied |

The tier is the one the Plugins page shows, worked out again at each load against the current
trust store and catalog (`worker_tier` in `runewatt-server/src/plugins/mod.rs`). A plugin whose
tier changes moves at its next load. A tier's worker starts when its first plugin loads, and each
is supervised on its own: one dying, or being killed over the memory cap, leaves the others
running. `PluginManager::load` without a tier uses `sideloaded`; the server always names one
(`load_in`).

## Where the process boundary goes

Not at `HostBridge`. Most capability checks live in `runewatt-plugin-host/src/runtime.rs`
(`HostSide`): grants for service calls and events, rate limits, state budgets, timer and
subscription limits, the storage quota, the reserved `__runewatt` storage keys (the LAN keystore's
private keys live under `__runewatt_lan/state`), log sanitizing. Run those in the worker and an
escaped plugin skips them. `CoreBridge` also repeats the checks a worker could otherwise skip
(`the_bridge_refuses_what_the_plugin_was_not_granted` in `runewatt-server/src/plugins/bridge.rs`).

So the boundary goes at the guest. The worker holds only the wasmtime `Engine`, `Component`s,
`Store`s (`PluginState`, with an empty WASI context), the memory limiter, fuel and the guest
output tail. Every `runewatt:*` import is a `HostCall` the server answers with a `HostReply`
(`runewatt-plugin-host/src/host_call.rs`). The server keeps the actor, mailbox, `HostSide`, timers,
subscriptions, `LanSession` (sockets, keystore, TLS pins, BlueZ, serial ports) and `HostBridge`.
Capability checks don't move. In-process, the same calls go through a direct `HostLink`.

| Piece | Process | What crosses |
|---|---|---|
| `HostBridge` / `CoreBridge` (entities, events, services, storage, HTTP) | server | nothing new |
| `ActorHandle`: deadlines, in-flight cap, latency | server | `CallExport{instance, kind, args}` → `Done{result, mem_bytes}` |
| Supervision: backoff, `StopReason`, disabling | server | worker death → `Outcome::Crashed` or `Outcome::WorkerLost` |
| Timers, event subscriptions | server | firing → `CallExport(on_timer / on_event)` |
| `runewatt:lan`, `runewatt:udp`, `runewatt:ble`, `runewatt:serial`, keystore signing | server (`LanSession`) | `LanOp` → `LanReply` (`lan_ops.rs`), bytes copied |
| `runewatt:locale` | server | request and reply |
| Fuel, memory cap, WASI clocks and random, output tail | worker | `mem_bytes` and output ride back |
| Wall-clock timeout | server | `DropInstance`, SIGKILL after 2 s |
| Compiling (Cranelift or Pulley), the load-time type check, in-memory cache | worker | `LoadComponent{digest, wasm, engine, api, undeclared}`; recompiled after a worker restart |
| On-disk compiled cache | none | not added: an escaped worker could poison what the next one loads |
| Signature checks, shape caps, config schemas | server | only verified wasm is sent |

**No file descriptors are passed.** An unconnected UDP socket would let escaped code send
anywhere, a connected TCP socket allows raw I/O past the pin check, and a listener accepts anyone.
Everything is brokered as bytes.

## The protocol

The code is in `runewatt-plugin-host/src/ipc/`: `frame.rs` (frames), `messages.rs` (the
messages), `flow.rs` (backpressure), `server.rs` (`WorkerConn`, `RemoteInstance`, supervision),
`remote_async.rs` (the server's end of an async plugin), `worker.rs` (the worker's end and its
`WorkerLink`).

- `socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC)`, the child's end as fd 3. The worker is
  `runewatt-server plugin-worker` (a hidden subcommand), started from `/proc/self/exe`, so after
  an upgrade replaces the binary on disk a new worker is still the server's own version. It gets
  a cleared environment, null stdin and stdout, stderr rate-limited into the log, `kill_on_drop`
  and `PR_SET_PDEATHSIG`.
- A handshake (`Hello`) checks the protocol version (6) and carries the worker's lockdown.
- Frames: a u32 length, then postcard, with JSON carried as strings (postcard can't do
  `serde_json::Value`). A frame is at most 1 MiB plus 64 KiB, so a full-size storage value fits.
  `LoadComponent` goes up to the component size cap. `HostReply`, which only the server sends,
  goes up to the largest HTTP response the settings allow (256 MiB) plus 1 MiB. An oversize
  frame or a decode error kills the worker.
- Multiplexed `{req_id, instance}` frames both ways. Server → worker: `Hello`, `LoadComponent`,
  `Instantiate`, `CallExport`, `DropInstance`, `Shutdown`, and for async plugins `StreamEvent`
  and `StreamEnded`. Worker → server: `HostCall` while an export runs, and for async plugins
  `Crashed` and `StreamClosed`.
- Backpressure for sync plugins: one export in flight per instance; a host call only while the
  server has an export in flight for that instance, one at a time. Anything else kills the
  worker.
- Experimental async plugins (WASI 0.3 draft) run in the worker too. The worker runs the whole
  instance: `init`, then `run` and every export together, refueled every 100 ms (in worker mode
  the fuel setting is per tick). The server sends exports without waiting for earlier ones, and
  answers host calls concurrently, each in the scope the guest was in when it made it. An
  instance may have at most 256 host calls in flight; the worker enforces this first, so a guest
  sees `LimitExceeded`. A call scope the guest enters must be one of its exports in flight,
  unchanged, or the worker is killed. The wall-clock deadline stays per call, on the server.
- An async plugin's event subscription is a stream. The worker numbers it and registers it
  before asking (`HostCall::EventStream`), so no event arrives for a stream it doesn't know. The
  server forwards events as `StreamEvent` frames, after the same capability checks and filters
  as in-process, and drops them once 8 MiB of event frames are queued for a worker that isn't
  reading. The worker drops events when the stream's buffer (the mailbox size) is full, and
  sends `StreamClosed` when the guest drops the stream.
- The server assigns instance handles, per worker. An escaped plugin can forge any handle in its
  own worker: its worst case is the union of its tier's plugins' grants, never another tier's,
  and never tokens, private keys, files or raw network.
- A request body over 1 MiB (the Request size setting's default) fails in worker mode, since
  the worker's own frames stay at 1 MiB.

## Supervision

- A worker that doesn't confirm `DropInstance` within 2 s is killed. Frames for a dropping
  instance are discarded meanwhile, so a worker can't keep the server busy with them.
- When the worker dies, the plugin that was running a call there crashes and counts it. Idle
  plugins aren't blamed: they start again in the next worker with a clean record
  (`Outcome::WorkerLost`). An async plugin is idle when no service call is in flight; its `run`
  loop doesn't count.
- The next worker starts after a backoff: 250 ms after a worker that died quickly, doubling with
  each quick death in a row, up to 15 s. A worker that lived a minute starts the count over.
  Plugins wait it out in `Starting`, so a crashing worker can't disable them.

## Lockdown

Before it reads anything from the server or starts a thread, the worker locks itself down
(`ipc/lockdown.rs`, then `ipc/seccomp.rs`):

- **Required:** cwd `/`, no core files, every fd above 3 closed, `no_new_privs`, not dumpable,
  and the seccomp allowlist. If one fails, the worker refuses to run plugins.
- **Best effort, reported:** Landlock with no rules, so the worker opens no file. From ABI 4 it
  also binds and connects no TCP port. From ABI 6 it reaches no abstract Unix socket and signals
  no process outside itself. The server logs a warning when there's no Landlock.
- **Seccomp:** about 60 syscalls get through: reading and writing, memory, threads, the async
  runtime's polling, signals, time and randomness. Anything else kills the worker: `socket`,
  `connect`, `bind`, `listen`, `execve`, `ptrace`, `kill`, and the rest. Some get through only
  with the right arguments:
  - `clone` only with `CLONE_THREAD`, so no new processes. `clone3` answers `ENOSYS`, so the C
    library falls back to `clone`.
  - `tgkill` only on the worker itself.
  - `prctl` only `PR_SET_NAME`.
  - `fcntl` without `F_SETOWN`, `F_SETOWN_EX` or `F_SETSIG`, which would point a socket's
    signals at the server (`EPERM`).
  - `prlimit64` only on the worker itself.
  - `socketpair` only for Unix sockets, which the runtime's signal handling makes.
  - `openat` and `open` fail with `EACCES` instead of killing. Libraries probe cgroup files for
    the CPU count and carry on without them.
- The architecture is checked first, and x32 numbers are refused. x86-64 and arm64 only.
- With `RUNEWATT_PLUGIN_WORKER_SECCOMP=log` in the server's environment, the filter logs instead
  of killing (`dmesg | grep type=1326`). That finds what another kernel or C library needs.
- `runewatt-server plugin-worker --self-test` locks down, then tries what the lockdown forbids.
  It forks two locked-down children: one makes a forbidden call and must die of `SIGSYS`, the
  other starts threads and an async runtime and must exit cleanly.
- The load-time type check runs in the worker too, so no plugin wasm is compiled outside the
  lockdown. `LoadComponent` carries the contract (`api`) and the extensions the manifest doesn't
  declare. The worker compiles the component, checks its imports and exports, and refuses imports
  from an undeclared extension. A mismatch comes back as `LinkFailed` and fails the load.

## Memory cap

`ipc/cgroup.rs` sets up a cgroup v2 memory cap where the server's cgroup is delegated to it.
Otherwise there's no cap, and the worker status says why.

- Before the first worker starts, under the server's own cgroup:
  - The server moves itself into a `runewatt-server` leaf, because a cgroup can hand the memory
    controller to its children only while it holds no processes itself.
  - It turns on `+memory` for the children.
  - It creates `runewatt-plugin-workers` with `memory.max` and `memory.swap.max` 0, turns on
    `+memory` for its children, and creates a leaf in it for each tier (`trusted`, `community`,
    `sideloaded`) with `memory.oom.group` 1.
  - Where the pids controller is delegated too, it turns on `+pids` the same way and sets each
    leaf's `pids.max` to 512, so a worker can't start threads until the server, or the machine,
    can't start any more.
  - It removes `runewatt-plugin-worker`, where versions before v0.4.14 put their one worker,
    when that is empty.
- The cap is 1 GiB for all plugins together, in every worker: four plugins at the 256 MiB a
  plugin may be given. `RUNEWATT_PLUGIN_WORKER_MEMORY_MB` changes it (at least 32), and `0`
  turns it off.
- A worker moves itself into its tier's leaf between fork and exec, by writing `0` to
  `cgroup.procs`, so all its memory is charged there. The server then checks the leaf's
  `cgroup.procs`.
- When the workers together go over, the kernel kills one of them, whole, and a new one starts
  as after any worker death. The exit reason says it went over the cap (`oom_kill` in the leaf's
  `memory.events`).
- Running as root, the server uses only a cgroup systemd delegated (marked `trusted.delegate`)
  or a container's own cgroup namespace. Root can write any cgroup, but systemd owns the ones it
  didn't delegate.
- The packaged unit's `ProtectControlGroups=yes` makes every cgroup read-only, the delegated one
  included. The drop-in in docs/systemd.md sets `Delegate=memory pids` and
  `ProtectControlGroups=no` (or `private` on systemd 257 and later).

## Status

The Plugins page shows the process: how long it has run, how often it started again, its memory
against the cap, its lockdown, and why it last ended. It reads `runewatt/plugins/worker`, which
returns whether it's on and `PluginManager::worker_status()`: running, pid, uptime, restarts, the
last exit, resident memory (`/proc/<pid>/status`), the lockdown, `memory_cap_bytes`,
`memory_used_bytes` (the cgroup's `memory.current`), `memory_cap_error` and `oom_kills`. Each
plugin's own memory rides back with every call.

## Environment variables

| Variable | Effect |
|---|---|
| `RUNEWATT_PLUGIN_ISOLATION=1` | Turns the separate plugin process on, as the setting does |
| `RUNEWATT_PLUGIN_WORKER_MEMORY_MB` | The memory cap in MiB (default 1024, at least 32); `0` turns it off |
| `RUNEWATT_PLUGIN_WORKER_SECCOMP=log` | The seccomp filter logs instead of killing |
| `RUNEWATT_PLUGIN_WORKER_EXPERIMENTAL=1` | The older switch, read by the plugin host itself; still works |

## Tests

- Unit tests over in-memory streams (so they run on every platform) cover frames, every message,
  the backpressure rules, supervision with fake workers, the backoff steps, and a worker serving
  a server. A test round-trips every `HostCall`, `HostReply`, `LanOp` and `LanReply` through
  postcard and JSON. A unit test runs the seccomp BPF program the way the kernel does, call by
  call, and another runs the cgroup setup on a directory standing in for the cgroup tree.
- The sandbox tests run through `PluginManager::with_wire_loopback`, which pushes every call
  through postcard. CI runs them a second time with plugins in a real worker
  (`RUNEWATT_TEST_PLUGIN_WORKER=1`). `RUNEWATT_TEST_PLUGIN_WORKER=memory` runs them through the
  whole protocol on any platform, with the worker serving in the test process (no lockdown).
- `plugins_run_in_a_worker_process` in `crates/runewatt-plugin-host/tests/sandbox.rs` runs real
  plugins in a worker, kills it with SIGKILL, and checks an idle plugin comes back with no crash
  counted. CI runs it again as a `systemd-run -p Delegate=yes` service and checks the worker is
  in its capped cgroup. `the_worker_locks_itself_down` runs the self-test. When CI fails, it
  prints the syscalls the filter refused.
- `.github/workflows/systemd.yml` runs the packaged unit with the drop-in on amd64 and arm64. It
  checks the plugin process stays up with its seccomp filter and in its capped cgroup.

## Open risks

- An escape gets the grants of every plugin in its tier's worker, keystore signing included
  where one of them was granted it. Signed and verified plugins share a worker, so a trusted
  publisher's compromised plugin reaches the others.
- The syscall set wasmtime needs differs by architecture, kernel and C library (signal traps,
  `mprotect`, `membarrier` on aarch64, `clone3`). CI covers x86-64 and arm64 on Ubuntu 24.04;
  elsewhere, try `RUNEWATT_PLUGIN_WORKER_SECCOMP=log` first.
- Docker's seccomp profile and old Raspberry Pi kernels may lack Landlock, which the worker then
  goes without.
- Without a delegated cgroup there's no kernel memory cap (`RLIMIT_AS` is useless with wasmtime's
  reservations).
- Every host call is a round trip, and bytes are copied. Chatty and listener-heavy plugins
  haven't been measured in worker mode.
- Blame after a worker crash is guesswork: only the plugin with a call in flight counts it.

## History

Built in eight releases: the server repeats the plugin host's checks (v0.3.134), LAN calls as
messages (v0.3.138), every host call through one link (v0.3.149), the worker protocol (v0.3.150),
supervision (v0.3.152), the lockdown and seccomp (v0.3.153, v0.3.154), the type check in the
worker (v0.3.155), the memory cap (v0.3.156), large HTTP replies (v0.3.157), and the setting with
its status on the Plugins page (v0.3.158). CHANGELOG.md has the details.
