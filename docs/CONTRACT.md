# Runewatt — build contract (v0.1)

Runewatt is a Rust replacement for Home Assistant whose
integrations run as sandboxed WebAssembly components (wasmtime + component model + WIT),
while preserving Home Assistant's external API (entities/states, events, services/actions,
REST + WebSocket protocol) so existing clients keep working.

## Ownership (parallel builders — only edit what you own)

| Path | Owner | Notes |
|---|---|---|
| `crates/runewatt-core` | core builder | state machine, event bus, service registry, entity/device/area registries, HA data model |
| `crates/runewatt-api` | core builder | axum REST (`/api/...`) + WebSocket (`/api/websocket`) HA-compatible, auth |
| `crates/runewatt-server` | core builder (integrator later) | binary, config, wiring |
| `wit/` | plugin builder | `runewatt:plugin` WIT package |
| `crates/runewatt-plugin-host` | plugin builder | wasmtime embedding, capability enforcement |
| `crates/runewatt-pkg` | plugin builder | `.rwp` package format, manifest, signatures, registry/index client |
| `sdk/`, `plugins/` | plugin builder | guest SDK + example plugins (own cargo workspace, wasm32-wasip2) |
| `web/` | UI builder | Vue 3 + TypeScript + Vite |
| `docs/` | anyone, own files only | write `docs/<area>.md` for your area |
| root `Cargo.toml` | **nobody** (lead) | members are fixed; put deps in your crate's own Cargo.toml |

## Decoupling rule

`runewatt-plugin-host` must NOT depend on `runewatt-core`. It defines its own
`HostBridge` trait (async, serde_json-based values) describing what a plugin may ask
the host to do (set/remove entity state, fire events, register/handle services,
subscribe to events, KV storage, scoped HTTP, timers, logging). `runewatt-server`
implements `HostBridge` on top of `runewatt-core` during integration.

## Shared conventions

- Rust edition 2024, tokio runtime, `tracing` for logs, `thiserror` in libs, `anyhow` only in bins.
- Secure by default: no unauthenticated endpoints except `/api/` health-less onboarding
  flow; long-lived tokens hashed at rest (argon2/sha256 as appropriate); plugins get zero
  capabilities unless granted by manifest + user approval.
- State objects serialize exactly like Home Assistant:
  `{entity_id, state, attributes, last_changed, last_reported, last_updated, context:{id,parent_id,user_id}}`.
- Machine has 2 CPUs / 7 GB RAM: use `cargo build -j2`, avoid `--release` unless needed.
- Shared target dir: concurrent cargo runs will wait on a file lock — that's expected, be patient.
