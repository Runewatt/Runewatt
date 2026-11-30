# async-hello (experimental)

The example for the draft async contract, `runewatt:plugin@0.3.0-draft` (WASI 0.3). It is
built with `runewatt-plugin-sdk-experimental` (`sdk/experimental`).

- `run` is a loop that sleeps 100 ms and bumps `sensor.async_ticks`. There are no timer
  callbacks.
- `async_hello.slow` (`{"ms": 500}`) waits before answering. Two slow calls overlap
  instead of queueing (the reply's `concurrent` shows how many were in flight), and the
  tick loop keeps running meanwhile.
- `async_hello.echo` returns its data.
- `async_hello.relay` (`{"service": "phone", "message": "...", "ms": 200}`) waits, calls
  `notify.<service>` and fires `async_hello_relayed`. Both are linked to the relay call
  (logbook "caused by"), even when relays overlap: the SDK tells the host which call each
  piece of work belongs to (`call-scope`). Needs the `services:call:notify` grant.
- `async_hello.watch` (`{"entity_id": "sensor.async_ticks", "count": 3}`) subscribes to
  `state_changed` for that entity and answers with its next `count` states. The
  subscription is an event stream the plugin reads with `next().await`; it ends when the
  call returns. Needs the `events:subscribe:state_changed` grant, and sees only entities
  the plugin owns or may read.
- `on_config_changed` accepts any config without a restart.

Runewatt loads it only when **Settings → Plugins → Experimental async plugins** is on. The
draft changes without notice. `crates/runewatt-plugin-host/tests/sandbox.rs`
(`experimental_async_*`) and `crates/runewatt-plugin-harness/tests/plugins/hosted.rs` (hosted mode)
are its tests. See
[docs/wasi-0.3-plan.md](../../docs/wasi-0.3-plan.md).
