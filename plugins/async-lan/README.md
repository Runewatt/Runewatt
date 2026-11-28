# async-lan (experimental test fixture)

Exercises the draft async LAN extension, `runewatt:lan@0.2.0-draft`, from a
`runewatt:plugin@0.3.0-draft` plugin built with `runewatt-plugin-sdk-experimental`.

- `run` opens the `control` listener and serves each client in its own task. Every line
  `X` gets `ok X` back and bumps `sensor.async_lan_lines`.
- `async_lan.ask` (`{"line": "PING"}`) sends a line to the device at `{config.host}:4998`
  and returns its reply.
- `async_lan.port` returns the listener's port.

The point: a server task waiting on a quiet client holds neither the instance nor the
plugin's LAN session, so `ask` (another LAN call) goes straight through.

The manifest declares `"extensions": ["runewatt:lan@0.1.0"]`: the draft has the same
extension, grants and safety rules as 0.1, only async. Tested by
`experimental_async_lan_waits_without_blocking` in
`crates/runewatt-plugin-host/tests/sandbox.rs`, on a fake network whose inbound
connections wait like sockets. Loads only with **Settings → Plugins → Experimental async
plugins** on.
