# Scoped IPv6 UDP test component

This harness-only Rust/Wasm component exercises `runewatt:udp@0.3.0` through
the public SDK. It is not a device integration, is excluded from release/catalog
packaging, and provides no Matter interoperability claim.

Its `udp_ipv6_probe` services return `{ok,value}` or `{ok:false,error}`. `open`
returns a retained socket ID and local port; `send`, `receive`, `port`, and `drop`
operate on that ID. `browse` runs scoped mDNS for one service type. `serve` moves a socket into an
SDK `Inbox` and starts an async echo `Task` driven by a timer; `served` reports
its counters. `ipv4` and `receiver` retain sockets from the frozen UDP
v0.1 and v0.2 interfaces to test shared resource limits. Configured `hosts`
specify exact addresses, including numeric scope for link-local IPv6 addresses.

Run `cargo test -p runewatt-plugin-harness --test plugins udp_ipv6::` from the
repository root. The harness builds this component for `wasm32-wasip2` and tests
scoped routing, capability enforcement, packet boundaries and resource cleanup
against the same LAN session used by the production host.
