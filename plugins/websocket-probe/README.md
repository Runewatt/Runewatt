# WebSocket test component

This test-only Rust/Wasm component exercises `runewatt:websocket@0.1.0` through
the public SDK. It is not an integration and is left out of release and catalog
packaging.

Its `websocket_probe` services return `{ok,value}` or `{ok:false,error}`.
`connect` opens a socket to `url` (offering `protocols`) and returns its ID and
the chosen subprotocol; `send` (`text` or `binary`), `receive` (`timeout` in
ms), `drain`, `close` (`code`, `reason`) and `drop` act on that ID.

The harness test (`cargo test -p runewatt-plugin-harness --test plugins
websocket::`) runs it against the harness's fake WebSocket server; the
production host test in `crates/runewatt-plugin-host/tests/sandbox.rs` runs it
through the real host, in-process and behind the plugin worker protocol.
