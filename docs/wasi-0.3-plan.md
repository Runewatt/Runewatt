# WASI 0.3 (async) plan

WASI 0.3 adds native async to the component model: `async func`, `stream<T>` and
`future<T>`. A plugin can then wait on the network, sleep, and serve several calls at
once without the host's one-call-at-a-time mailbox. This plan covers how Runewatt gets
there without breaking 0.2 plugins, what the prototype already does, and what must be
true before the async contract is frozen as `runewatt:plugin@0.3.0`.

Decisions behind the current contract are in [plugin-api.md](plugin-api.md).

## Where things stand

| Piece | State |
|---|---|
| Draft contract `runewatt:plugin@0.3.0-draft` | [`wit/experimental/v0.3.0-draft`](../wit/experimental/v0.3.0-draft/runewatt-plugin.wit) |
| Draft LAN extension `runewatt:lan@0.2.0-draft` | [`wit/lan/experimental/v0.2.0-draft`](../wit/lan/experimental/v0.2.0-draft/runewatt-lan.wit) |
| Host | `crates/runewatt-plugin-host/src/draft_v0_3.rs` and `lan_draft.rs`, enabled by default and selected by the plugin contract |
| Guest SDK | `runewatt-plugin-sdk-experimental` (`sdk/experimental`, wit-bindgen 0.63 async), with an async `lan` module |
| Examples | `plugins/async-hello` (run loop, concurrent calls, relaying to another service, live reconfigure), `plugins/async-lan` (a LAN line server and device client) |
| Tests | `crates/runewatt-plugin-host/tests/sandbox.rs`: `experimental_async_*` (embedder restriction, default support, concurrency, context propagation, async LAN); `stable_engine_has_no_component_async` in `manager.rs`; `crates/runewatt-plugin-harness/tests/plugins/hosted.rs` |

### The draft contract

It reuses 0.2's synchronous interfaces (`types`, `host`, `entities`, `storage`, `log`,
`config`) and redefines only the ones async improves:

- `services.call`: `async func`. The plugin awaits another service without blocking its
  other work.
- `events.subscribe`: `async func(...) -> result<stream<event>, error>`. It replaces
  `on-event`, so each subscription is a stream the plugin reads at its own pace. The
  subscription is registered before the call returns, so no event is missed.
- `timers.sleep`: `async func(ms)`. It replaces `on-timer`; a loop with `sleep` is a
  timer.
- `http.fetch`: `async func`.
- `call-scope`: `enter(id)` / `leave()`, so the host can attribute what a plugin does to
  the call that caused it while several calls overlap (see "Context propagation"). The
  SDK calls it; authors don't.
- Exports: `lifecycle.init` and `lifecycle.run` (a long-lived task; returning `Ok` ends
  it while the plugin keeps serving calls), `handlers.on-service-call` and
  `handlers.on-config-changed`, all `async`.

`on-event` and `on-timer` are gone because streams and `sleep` cover them with less host
machinery. A draft plugin that needs periodic work writes a loop.

### How the host runs it

- **Two engines.** The stable engine has component-model async and concurrency support
  turned **off**, so a 0.2 component that somehow carries async lifts fails to load.
  A test enforces this. A second engine with them on is created only for draft plugins.
- **One store per instance, driven by `Store::run_concurrent`.** The actor loop selects
  over:
  - the `run` task;
  - finished service calls;
  - a refuel tick;
  - the abort signal;
  - the mailbox.

  Service calls run concurrently up to `max_inflight_calls` (default 4). Further calls
  wait in the mailbox.
- **Fuel as a rate.** A sync plugin gets a fuel budget per call. An async plugin runs
  continuously, so every 100 ms the host tops its fuel up to `async_fuel_per_sec / 10`.
  The setting is **Work per second (async plugins)**, 1000 million instructions by
  default. A plugin that burns through it traps and is restarted like any other crash.
  Each call still has the wall-clock `call_timeout`; `init` has `init_timeout`.
- **Event streams** are fed by the same bus subscription code as 0.2, with the same
  capability check and entity filter, into a channel the size of the mailbox. When it is
  full, new events are dropped. A stream counts against `max_subscriptions`, and dropping
  it ends the host task.
- **Lifecycle.** Stop, reload and crash backoff are shared with sync plugins.
  `set_config` calls `on-config-changed`: `Ok` continues, a plugin error reloads, and a
  trap counts as a crash.
- **The separate plugin process.** With it on ([process-isolation.md](process-isolation.md)),
  draft plugins run in the worker (v0.4.13). The worker runs the whole instance; the server
  keeps every capability check and relays event streams.

### Version gate

`ApiVersion::select` accepts the exact string `0.3.0-draft` by default. Catalogs,
installation and execution use the same host policy. Component linking checks the
actual imports and exports against the declared contract; it never silently falls
back to another runtime. The old server toggle is retired, including saved false
values. Embedders may still disable draft support explicitly through host policy.

## Phases

### Phase 0: prototype (done)

The draft world, host, experimental SDK and example are listed above. The goal was to
prove the shape against wasmtime 51 and wit-bindgen 0.63, not to support anyone in
production.

### Phase 1: harden the draft (in progress)

- **Context propagation** (done, see below): the draft's `call-scope` interface, driven
  by the experimental SDK.
- **Async `runewatt:lan`** (done): `runewatt:lan@0.2.0-draft` (`wit/lan/experimental/`) makes
  connect, read, read-until, write, accept, LAN HTTP and discovery `async func`s and
  reuses 0.1's types and its non-waiting interfaces. The manifest declares the same
  extension (`runewatt:lan@0.1.0`), with the same grammar and safety rules. The host waits
  for reads and accepts in 25 ms steps with the plugin's LAN session released in between,
  so a task waiting on a quiet device doesn't hold up the plugin's other LAN calls.
  Connect, HTTP and discovery still hold the session for their duration.
  `plugins/async-lan` is the fixture; `experimental_async_lan_waits_without_blocking` is
  the test.
- **Cancellation.** Define what happens to an in-flight `on-service-call` when the caller
  goes away or the call times out. Today the host drops the future, which wasmtime turns
  into guest task cancellation. Plugins need a documented guarantee. The likely rule:
  drop is a cancel, and no partial-write rollback is promised.
- **Back-pressure semantics for streams.** Document the drop policy in the WIT (done for
  `subscribe`). Decide whether to surface a "dropped N" marker event.
- **Harness support** (done, partly): `runewatt_harness::Hosted` runs any plugin the
  production host can (0.1, 0.2, the draft) over the in-memory bridge, with the
  harness's convenience API. It runs in real time, so the virtual clock and fake LAN
  devices of the deterministic harness remain 0.2-only.

### Phase 2: freeze `runewatt:plugin@0.3.0`

Freeze only when all of these hold:

1. wasmtime's component-model async is stable (no longer gated as experimental) in the
   release Runewatt pins, and WASI 0.3 is released.
2. At least two guest toolchains build working draft plugins: Rust (wit-bindgen) plus one
   of jco (JS) or componentize-py.
3. Context propagation has held up in a real integration. It is solved in the draft by
   `call-scope`; the open question is whether wasmtime's own per-task data should
   replace it.
4. One real LAN integration has been ported to async `runewatt:lan` (Sonos or ESPHome are
   good candidates: long-lived connections plus polling).
5. The fuel-rate model has run a real integration for weeks without false restarts.

Freezing copies the draft to `wit/v0.3.0/`, renames the package, moves the host module
from `draft_v0_3.rs` to `v0_3.rs`, and widens `SUPPORTED_API` to `<0.4.0`. 0.2 stays
supported as N-1. The experimental SDK becomes `runewatt-plugin-sdk` 0.3, and the sync
`Plugin` trait remains available for authors who do not want async.

### Phase 3: retire 0.1

0.1 drops out of the supported range once 0.3 is current (N-2). `plugins/compat-v0-1`
then moves to testing 0.2.

## Context propagation

Every Runewatt state change and service call carries a context (`id`, `parent_id`,
`user_id`). The logbook uses it ("turned on by the Kitchen automation"), and call-chain
tracking uses it to refuse loops (A calls B calls A).

A sync plugin handles one call at a time, so while it runs the host knows the incoming
call, and every host call the plugin makes is attributed to it. An async plugin
interleaves calls, and wasmtime does not tell the host which guest task made an import
call. Without help, an outgoing call from a draft plugin had no parent. The logbook lost
"caused by", and worse, the call chain restarted, so a loop through an async plugin was
not refused.

**What the draft does: `call-scope`.** The guest tells the host which call it is working
on:

- `call-scope.enter(id)` and `leave()` bracket every poll of a call's future. The
  experimental SDK does this in `export_async_plugin!`, and `spawn` carries the scope
  into tasks a call starts (until that call returns). Authors never call it.
- The host accepts `enter` only for a call currently in flight for that plugin, so a
  plugin can't claim a context it was never given (a user's, another call's). Calls
  that arrive without a context get one at dispatch.
- The guest is single-threaded and host calls happen inside polls, so sync imports made
  inside the window (state writes, events) use the call's context through the same
  per-plugin state as sync plugins (`HostBridge::call_started`).
- An async import (`services.call`) captures the scope when it starts and carries it in
  a tokio task-local (`bridge::call_context_override`). The server prefers that over the
  per-plugin state, so the outgoing call stays linked even though the guest has moved on
  to another call by the time it is routed.

`experimental_async_calls_keep_their_context` runs two overlapping calls that each make
an outgoing call and fire an event after a sleep; each is linked to its own call. Code
outside any scope (`run`, and tasks spawned from it) acts as the plugin itself.

**Alternative kept open.** If wasmtime later lets the host attach data to a guest task,
the host could track the scope itself, and `call-scope` would become a no-op the SDK
stops calling. That is one reason it lives in the draft and is not frozen yet.

## Risks

- **Toolchain churn.** wit-bindgen's async API has changed in most releases. The
  experimental SDK pins one version and absorbs the churn so plugin code does not see it.
- **Fuel accounting across tasks.** One store's fuel is shared by all of a plugin's
  tasks. A busy service call can starve the `run` loop. This is acceptable because it is
  one plugin hurting only itself, but it should show in the plugin's stats.
- **Draft plugins in the wild.** Draft plugins may stop loading after an update;
  automatic support does not freeze the contract. The exact-match version gate ensures an incompatible draft plugin
  fails at install or load with a clear message, never at runtime.
