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
