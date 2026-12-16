# Matter inside a Wasm plugin

Runewatt's native Matter integration must compile its protocol code into a Wasm
plugin. It must not download or bundle Node.js, a native Matter daemon, or another
runtime. The existing `runewatt.matter` external-server client remains compatible
with user-managed servers while this work proceeds.

## Rust implementation

The first candidate is [Project CHIP's rs-matter](https://github.com/project-chip/rs-matter),
Apache-2.0. Version 0.5.1 contains platform-independent secure-channel, transport,
interaction-model, certificate and commissioner components. Its
[`rs-matter-onboard` commissioner](https://docs.rs/rs-matter-onboard/0.5.1/rs_matter_onboard/)
drives the on-wire commissioning sequence; the caller supplies discovery, fabric
creation, node IDs, storage and I/O. This is more than a device-only responder, but
it is not a finished Runewatt integration.

A standalone build of the complete umbrella crate succeeded for Runewatt's actual
`wasm32-wasip2` target on 2026-12-12, with this dependency selection:

```toml
rs-matter = { version = "=0.5.1", default-features = false, features = ["std", "rustcrypto"] }
```

The `os` feature is deliberately disabled. RustCrypto supplies the cryptographic
implementation without OpenSSL or another native library. This compile check
proves target compatibility; it does not prove commissioning, I/O interoperability,
resource limits or household device support. Those remain explicit gates below.

A second probe linked `rs-matter` with the Runewatt SDK, packaged the resulting
Wasm component as an unsigned research fixture, and loaded it in the production
Runewatt host with **zero granted capabilities**. The host reported the plugin
running and its log confirmed two successful known-answer checks: the upstream
manual pairing-code vector (passcode 123456, discriminator 250, code 00876800071)
and RustCrypto SHA-256 of `abc`. The isolated host was stopped after the check.
The upstream test crypto constructor was used only for this deterministic hash
probe; it is not suitable for production keys or randomness. No device was paired.

The alternative [`matter-controller` 0.19.0](https://docs.rs/matter-controller/0.19.0/matter_controller/)
has a higher-level controller API and pluggable storage, but its published manifest
unconditionally enables Tokio's multithread runtime and the native commissioning
driver. It is not a drop-in guest for the current host. Its lower-level components
are another possible source, but rs-matter exposes the platform seams we need.

## Integration gates

1. Basic pairing-code and crypto vectors execute in the production Wasm host. Test PASE,
   CASE, attestation, commissioning and subscriptions against an independent device
   implementation, including malformed packets and failed handshakes.
2. Implement scoped IPv6 UDP and discovery through Runewatt's host capabilities.
   Link-local addresses require an interface scope. Preserve destination grants,
   packet/socket bounds, timeouts, cancellation, revocation and instance ownership.
   Raw WASI networking must remain unavailable as a bypass. The host supplies I/O;
   Matter protocol state and decisions stay inside Wasm.
3. Adapt the stack's asynchronous I/O to bounded plugin scheduling. Verify that
   idle subscriptions, retries and commissioning cannot monopolize callbacks or
   exhaust fuel/memory. Never restart an in-progress command as a retry strategy.
4. Persist fabric credentials, allocated node IDs and replay counters atomically
   through private plugin storage. Validate restart, failed writes, account/fabric
   changes and encrypted backup restoration. Never generate replacement fabric
   credentials merely because a read failed.
5. Supply production attestation trust material with source/integrity records.
   Do not substitute test certificates, disable attestation or use a permissive
   fake peer to establish compatibility.
6. Provide ordinary setup for discovery, explicit device pairing, multi-admin,
   controls, health and recovery. Verify already-networked IP commissioning and
   BLE network provisioning separately. Thread needs a real border router; the
   plugin does not replace it.

The native plugin should enter the normal catalog only after its implemented
setup and protocol paths work. Record physical Matter/Thread verification
separately from fixtures. Track remaining work in [TODO](../TODO.md).

### Gate status (2026-12-16)

The work lives in `plugins/matter-native` (id `dev.runewatt.matter_native`,
version 0.1.0). It is not built by `build.sh`, not in the catalog and not an
official domain. Every check below ran as a native lib test, with rs-matter's own
device stack in-process as the peer: an On/Off light with coupled Level Control on
endpoint 1, built from rs-matter's test handlers and test attestation data. The
plugin's UDP adapter talks to that device over an in-memory datagram testbed that
keeps scopes and packet boundaries. Nothing below ran against a physical device.

Met against that independent device:

- **Async I/O adapter.** rs-matter's `NetworkSend`/`NetworkReceive` sit on the
  SDK's bounded `udp_ipv6::Inbox`, with a timer-driven `Task`. Tests cover
  scope in both directions, IPv6-only sends, refused sends failing one exchange,
  dropped and undeliverable datagrams, `wait_available` and cancelled receives
  losing nothing, and a flood spread across callbacks by the pump budget. Fairness
  is bounded by work per callback (`run(64)`, a datagram budget per pump). Wasm
  fuel per callback has not been measured.
- **PASE from a setup code.** QR (`MT:`) and manual codes are parsed with
  rs-matter's own decoders, checked against upstream vectors. Only devices whose
  `_matterc._udp` TXT `D` matches and whose window is open (`CM` not `0`) are
  candidates. A silent device fails at PASE within 60 virtual seconds.
- **Attestation.** The DAC, PAI and PAA chain, the certification declaration and
  the attestation signature over the nonce are verified, and so is the CSR
  signature by the attested DAC. Tests tamper with each input. Production trust
  holds the 72 PAA roots from connectedhomeip
  `credentials/production/paa-root-certs` at commit
  `94a754b8a8329a6526690afacc40e19e526cb9c0`, with SHA-256 sums and the
  source recorded in `paa.rs`. Production trust refuses the test device, both
  for its untrusted root and for its test vendor ids, and the refused device is
  left without a fabric. The successful commissioning tests use rs-matter's
  test PAAs, because the only independent device available carries test
  credentials. The shipped plugin uses production trust only. Attestation cannot
  be turned off. Revocation is not checked.
- **Fabric persistence.** The root, ICAC, keys, IPK, next node id and nodes are
  one record, written to private plugin storage in one put. A fabric is created
  once, before use. An unreadable, unparsable or newer-format record is never
  replaced, and the plugin stops instead. Node ids are reserved durably before
  issue. A failed write does not hand out the id. After a restart, the stack
  resumes CASE with the stored identity. Operational sessions use rs-matter's
  per-session counters, so there is no persisted counter state. Account and
  fabric changes and encrypted backup restore are not tested.
- **CASE.** Operational sessions are established to the commissioned node,
  including after a full controller restart.
- **Reading and control.** On/Off is read and set. Current Level is read and set
  with MoveToLevelWithOnOff. Basic Information (vendor, product, label, serial)
  and Descriptor (parts and server lists) are read. Lights are exposed as `light`
  entities through the plugin glue. That glue's harness test
  (`crates/runewatt-plugin-harness/tests/plugins/matter_native.rs`) compiles
  locally, and runs only in CI.

Not met:

- **Subscriptions.** Lights are re-read every 30 seconds.
- **The Wasm host path.** Nothing has run in the production host or the plugin
  harness locally. Fuel and stack for PASE/CASE crypto inside a callback are
  unmeasured.
- **Ordinary setup.** Multi-admin, BLE network provisioning, Thread, fabric
  removal, and recovery beyond retrying are all missing. Health is a `status`
  service only.
- **Malformed packets.** rs-matter's own parser handles them. The plugin does not
  fuzz them.
- **Physical devices.** Compatibility with any physical Matter device is unverified.

## Scoped UDP transport plan

Phase 1 below is implemented as `runewatt:udp@0.3.0` (see
[plugin API](plugin-api.md)) and exercised by the `udp-ipv6-probe` test fixture.
Phase 2's scoped discovery (`ipv6.browse-mdns`) is implemented too, as are its
generic scheduling pieces: the SDK's bounded `udp_ipv6::Inbox` and the
callback-driven `task::Task`, exercised by the probe's echo task. The
`matter-native` plugin adapts rs-matter's `NetworkSend`/`NetworkReceive` and
timers onto them (see the gate status above).

The published `rs-matter-transport` 0.5.1 source records commit
[`55c1a9059a438b1f520ac62ba17c573bce337328`](https://github.com/project-chip/rs-matter/tree/55c1a9059a438b1f520ac62ba17c573bce337328).
Its [network contract](https://github.com/project-chip/rs-matter/blob/55c1a9059a438b1f520ac62ba17c573bce337328/rs-matter-transport/src/network.rs)
uses `Address::Udp(SocketAddr)`, including IPv6 interface scope. Outgoing UDP
packets are at most 1232 bytes; its receive buffer accepts 1583 bytes. Both
`wait_available` and `recv_from` must be cancellation-safe: dropping an unfinished
future must not lose a packet. The
[discovery adapter](https://github.com/project-chip/rs-matter/blob/55c1a9059a438b1f520ac62ba17c573bce337328/rs-matter-transport/src/network/mdns.rs)
also carries the receiving interface's scope ID. Its
[higher-level network stack](https://github.com/project-chip/rs-matter/blob/55c1a9059a438b1f520ac62ba17c573bce337328/rs-matter-stack/src/net.rs)
expects split send/receive halves and optional multicast support; the controller
does not need to use that stack's native OS implementation.

Current Runewatt UDP contracts are deliberately IPv4-only. The underlying
`Received = (IpAddr, u16, Vec<u8>)` loses scope, as do `LiveDatagrams::recv`
and the LAN agent's address/port frames. The current mDNS backend calls
`to_ip_addr()` when producing discovery addresses and loses scope there too.
Removing the IPv6 rejection from `udp_send_to` would therefore be insufficient
and could confuse identical link-local addresses on different interfaces.

### Phase 1: bounded IPv6 unicast

Add an import-only `runewatt:udp@0.3.0` extension with an `ipv6` interface.
Keep released v0.1/v0.2 WIT files, helpers and behavior unchanged. Proposed API:

- An endpoint record with IPv6 `address`, `port` and numeric `scope-id`.
- A socket opened on local port zero (ephemeral) or an explicitly granted fixed
  port, with `local-port`, `send-to`, bounded `receive`, and drop/close semantics.
- A received datagram containing the complete scoped source endpoint. Reject
  oversized packets explicitly rather than return a truncated encrypted message.

Use a separate `ScopedDatagrams` backend trait and `Network::udp_bind_ipv6`
entry point instead of changing the released IPv4 backend's tuple semantics.
Open IPv6-only sockets; do not silently accept IPv4-mapped destinations or depend
on platform-specific dual-stack defaults. Native IPv4 can continue through v0.1.
An initial manual-address fixture can exercise the new API without pretending
that discovery already supplies usable link-local endpoints.

Permission and lifecycle requirements:

- Reuse `lan:udp:<target>:<port>` and `lan:udp-bind:<port>`; the new extension does
  not grant network access. As with v0.2, manifests also declare the base UDP
  extension that owns those capabilities. Validate imports against the exact new
  interface/version, including out-of-process workers.
- Require a nonzero interface scope for link-local addresses and validate it on
  the executing network backend. Bind authorization to the complete scoped
  identity, for example configured `[fe80::1234%12]:5540`. Never strip `%12` and
  then authorize through the bare address. Normalize IPv6 spellings before exact
  comparisons. Endpoint-port grants must support this scoped authority format.
- Initially accept link-local destinations only through exact configured or
  properly scoped discovered identities; a bare link-local CIDR is not authority
  to choose arbitrary interfaces. Unscoped unique-local addresses can use the
  existing configured/discovered/CIDR rules. Do not guess missing scopes.
- Preserve hard blocks, self/gateway rules, LAN-only ranges, new-target limits
  and auditing. No new public IPv6 exception, multicast, broadcast or raw port-5353
  access is part of this phase. Gate receives by an authorized peer's complete
  address, scope and port after a successful send, not by address alone.
- Share the existing four-socket and 600-sends-per-minute budgets across UDP
  versions. A proposed IPv6 send cap of 1232 bytes and receive cap of 2048 bytes
  accommodate the upstream packet sizes without increasing the old send limit.
  Bound queues and receive/drop work; reject invalid size/timeout arguments.
- Keep receives short and interruptible, with zero-timeout polling available.
  Do not inherit the existing 15-second maximum as a guest scheduling strategy.
  Bound open/send work too; a congested socket must not block indefinitely.
  Recheck ownership, current authorization and generation after awaited work
  before delivering a packet. Reconfiguration, grant revocation, restart and
  unload invalidate sockets and queued packets; blocked work must release them
  within the documented short timeout. Old handles must not address a new socket.
- Preserve packet boundaries and avoid logging packet payloads or commissioning
  material. Scope IDs belong to the backend's machine, not necessarily the server.

The LAN agent needs a distinct IPv6 bind request and scoped send/receive frame
format. Keep existing request variants and frames unchanged. An older agent must
reject the new request explicitly; never fall back to an IPv4 socket or discard
scope. Apply the agent's existing subnet/port ceiling as well as the plugin's
host-side grants. Unsupported backends should return `unsupported` without I/O.

Expected phase-1 file boundaries, to agree before implementation:

- New `wit/udp/v0.3.0/runewatt-udp.wit`, `sdk/src/udp_ipv6.rs`, and
  `crates/runewatt-plugin-host/src/udp_v0_3.rs`.
- Registrations in `sdk/src/lib.rs`, `sdk/wit/world.wit`,
  `crates/runewatt-plugin-host/src/{lib.rs,manager.rs}`, and
  `crates/runewatt-pkg/src/{lan.rs,manifest.rs}`. The scoped endpoint matcher is
  additive; existing config/CIDR and extension behavior gets regression tests.
- Scoped backend/session types and policy in
  `crates/runewatt-lan/src/{net.rs,types.rs,session.rs,policy.rs,live.rs,fake.rs,agent.rs}`;
  a new `session/udp_ipv6.rs` can isolate the new session operations.
- Append-only operation/reply variants and serialization tests in
  `crates/runewatt-plugin-host/src/lan_ops.rs`, with lifecycle checks in
  `runtime.rs` and `manager.rs`. Do not reorder existing IPC variants.
- Harness bindings in `crates/runewatt-plugin-harness/src/{lib.rs,host.rs}` and
  `crates/runewatt-plugin-harness/wit/world.wit`, plus a small Wasm transport probe
  in `plugins/udp-ipv6-probe` and its test in
  `crates/runewatt-plugin-harness/tests/plugins/udp_ipv6.rs`. The probe is a test
  fixture, excluded from normal release/catalog lists; workspace/module additions
  require coordination. Update `wit/README.md` and `docs/plugin-api.md` only when
  the contract is implemented.

Validation must include exact config/port grants; distinct identical link-local
addresses on two interfaces; missing/invalid scopes; wrong source scope/port;
public, loopback, self, gateway and mapped-address rejection; oversized packets;
socket/rate limits shared with old versions; floods and idle deadlines; canceled
reads; config/revocation during a pending read; restart/stale handles; and remote
agent scope round trips and old-agent rejection. Exercise LiveNet IPv6 sockets on
Windows and Linux without weakening production loopback restrictions for tests.
Run the existing UDP v0.1/v0.2 and agent suites unchanged, the new fake/session and
production-host Wasm probes, IPC serialization checks, and strict native/Wasm
clippy. A fixture that merely forwards bytes is not Matter interoperability.

### Phase 2: scoped discovery and guest scheduling

Add a separately versioned host-mediated discovery result that preserves each
IPv6 address's backend interface scope, SRV port and TXT data. Keep mDNS owned by
the host and reuse exact service-type discovery grants for `_matterc._udp.local.`
and `_matter._tcp.local.`. Do not send raw mDNS through the UDP extension. Existing
bare-address discovery results must not become implicit authority to supply an
arbitrary interface. Remember discovered identities and ports with scope, and
preserve that information across the LAN-agent boundary. Existing discovery WIT
and plugins retain their current behavior.

Adapt `NetworkSend`/`NetworkReceive` inside Wasm with a persistent, bounded packet
queue and timer-driven executor. `wait_available` must not consume a packet;
dropping either future must leave queued data available. Polling an empty queue
must yield rather than spin or block a callback. Preserve in-progress protocol
futures across callbacks, and test fairness, fuel, memory, timeout and cancellation
with simultaneous replies, retries and idle subscriptions. This adapter is a
separate proof from compiling the protocol crate.

IPv6 groupcast membership, operational advertisements, BLE provisioning and TCP
are separate additions when required by the chosen controller path. They must
not be smuggled into the initial unicast grant or claimed by the transport probe.
The adapter's fairness and cancellation tests run natively. Fuel, memory and
timeouts under the production host have not been measured, and subscriptions are
not implemented.
