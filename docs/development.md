# Developing Runewatt

How the code is laid out, how to build it from source and how it's tested. For where things stand, see [STATUS.md](../STATUS.md); each area's design is in its own page in `docs/`.

## Architecture

```
           Home Assistant clients (dashboards, libraries, Node-RED)    Runewatt web UI (Vue 3)
                         │  REST /api/*      WebSocket /api/websocket  │  + runewatt/plugins/*
┌────────────────────────▼────────────────────────────────────────────▼──────────────────────┐
│ runewatt-api      HA-compatible REST + WS, token auth, bans, CSP │ WsExtension hook           │
├─────────────────────────────────────────────────────────────────┴───────────────────────────┤
│ runewatt-core     StateMachine · EventBus · ServiceRegistry · entity/device/area registries   │
├──────────────────────────────┬────────────────────────────┬─────────────────────────────────┤
│ runewatt-server                │ EntityServiceRouter        │ Recorder (memory + SQLite)      │
│  demo integration            │ light.turn_on → owner      │                                 │
│  PluginSystem ───────────────┴─► CoreBridge (HostBridge) ◄─ storage · HTTP (no redirects)   │
├─────────────────────────────────────────────▲───────────────────────────────────────────────┤
│ runewatt-plugin-host   wasmtime 51 · component model · fuel + wall-clock limits · memory caps │
│                      capability checks on every call · crash → restart with backoff        │
├─────────────────────────────────────────────┴───────────────────────────────────────────────┤
│ runewatt-pkg      .rwp format · manifest · ed25519 signatures + scoped trust · index · lockfile│
└──────────────────────────────────────────────────────────────────────────────────────────────┘
           ▲ plugin.wasm (wasm32-wasip2 component, any language) built against wit/v0.2.0
```

## Building from source

Requirements: Rust 1.97+, the `wasm32-wasip2` target (`rustup target add wasm32-wasip2`),
and Node 20+ for the UI.

```sh
# 1. Build the example plugins: compile to wasm, pack, sign with a local dev key, index
./plugins/build.sh

# 2. Build the web UI
(cd web && npm ci && npm run build)

# 3. Trust the dev key (nothing is trusted implicitly) and install the thermostat plugin
cargo run -p runewatt-server -- -c ./runewatt-config trust add plugins/dev-keys/dev.pub.json
cargo run -p runewatt-server -- -c ./runewatt-config plugin install plugins/dist/virtual-thermostat.rwp --grant-all

# 4. Run. First start prints an owner access token (also saved to runewatt-config/initial_token)
cargo run -p runewatt-server -- -c ./runewatt-config --web-dir web/dist --plugin-index plugins/dist/index.json
```

Open <http://127.0.0.1:9288>, paste the token, and you'll see the demo devices plus the
plugin's thermostat in the Living Room. The **Plugins** page lists running plugins with live
CPU and memory, and **Browse** installs from the catalog with a permission review.

- **No backend?** Try the [demo site](https://runewatt.github.io/Runewatt/) (built by
  `.github/workflows/pages.yml` whenever `web/` changes), or run `npm run dev` in `web/` and
  open it with `?demo` for an in-browser mock house.
- **Already have Home Assistant?** Turn on bridge mode (Settings → Home Assistant) and Runewatt
  mirrors its entities and controls them through it, so you can switch over a piece at a time
  (docs/ha-bridge.md). The UI also speaks HA's protocol, so you can point it at a real HA
  instance with a long-lived token, and HA clients can point at Runewatt.

```sh
TOKEN=$(cat runewatt-config/initial_token)
curl -H "Authorization: Bearer $TOKEN" localhost:9288/api/states
curl -H "Authorization: Bearer $TOKEN" -X POST localhost:9288/api/services/climate/set_temperature \
     -d '{"entity_id": "climate.living_room_thermostat", "temperature": 22}'
```

## Repository map

| Path | What |
|---|---|
| `crates/runewatt-core` | HA-faithful data model and runtime: states (exact JSON, `last_changed`/`last_updated`/`last_reported` rules), event bus, services with target expansion, registries |
| `crates/runewatt-api` | REST `/api/*` and WebSocket `/api/websocket` (HA protocol incl. compressed `subscribe_entities`), auth, `WsExtension` hook |
| `crates/runewatt-plugin-host` | wasmtime embedding: per-plugin store, capability checks, fuel, memory limiter, crash isolation and restart, stats, and the optional plugin worker process (`src/ipc/`, docs/process-isolation.md) |
| `crates/runewatt-pkg` | `.rwp` packages, manifest validation, signing and trust store, catalog index, installer + lockfile, `rwp` CLI |
| `crates/runewatt-lan` | the `runewatt:lan` and `runewatt:udp` implementation: LAN target rules, rate limits, TLS pinning, keystore, discovery, listeners, UDP sockets, Bluetooth and serial grants |
| `crates/runewatt-ble` | Bluetooth LE radios for `runewatt:ble`: BlueZ over D-Bus on Linux, and fake devices for tests |
| `crates/runewatt-serial` | serial ports for `runewatt:serial`: the host's ports through `serial2` (USB ids from sysfs on Linux), and fake ports for tests |
| `crates/runewatt-automation` | the automation engine: HA-syntax parsing and save-time checks, triggers, conditions, actions, run modes, dry runs, traces, sun times |
| `crates/runewatt-plugin-harness` | test host that runs one plugin against fake (or real) devices; per-plugin tests |
| `crates/runewatt-server` | the binary: wiring, demo integration, entity-service router, recorder and statistics, `CoreBridge`, plugin lifecycle and `runewatt/plugins/*` API, settings, and everything else built in: automations, scripts, scenes, helpers, people, dashboards, energy, cameras, phone apps and notifications, backups, the HA bridge and importer, the MQTT broker and the radios (docs/core.md) |
| `wit/v0.2.0`, `wit/v0.1.0` | the frozen plugin contracts (`runewatt:plugin@0.2.0` current, `@0.1.0` still loads) |
| `wit/experimental/v0.3.0-draft` | the experimental async contract (WASI 0.3), behind a setting |
| `wit/lan/v0.1.0` | the optional LAN extension (`runewatt:lan@0.1.0`) |
| `wit/udp/v0.1.0` | the optional UDP extension (`runewatt:udp@0.1.0`) |
| `wit/ble/v0.1.0` | the optional Bluetooth LE extension (`runewatt:ble@0.1.0`) |
| `wit/serial/v0.1.0` | the optional serial port extension (`runewatt:serial@0.1.0`) |
| `wit/locale/v0.1.0` | the optional locale extension (`runewatt:locale@0.1.0`) |
| `wit/lan/experimental/v0.2.0-draft` | the async LAN extension for draft plugins (`runewatt:lan@0.2.0-draft`) |
| `sdk/` | Rust guest SDK (`impl Plugin` + `export_plugin!`); `sdk/experimental` is the async SDK for the draft contract |
| `plugins/` | example plugins: `virtual-thermostat`, `hello`, `async-hello` and `async-lan` (the draft contract), `compat-v0-1` (built from the 0.1 WIT), the integrations in `docs/integrations.md`, `ble-formats` (a library the Bluetooth plugins share), example theme packs in `themes/`, and security fixtures `malicious-test` (attacks the sandbox), `attack-fixture` (the v0.1 review's PoCs), `gate-fixture` (the v0.2 gate review's PoCs) and `sandbox-probe` (attacks `runewatt:lan`) |
| `web/` | Vue 3 + TypeScript UI: dashboards, entities, automations, scripts, scenes, energy, plugins, settings, 17 built-in themes, command palette (docs/ui.md) |
| `docs/` | one page per area (start with `core.md`, `plugins.md`, `api.md` and `ui.md`), `reviews/` (the security reviews), `contracts/`, `i18n/` (translated READMEs) |
| `templates/plugin` | a repository to start a plugin of your own from (docs/plugins.md) |
| `fuzz/` | cargo-fuzz targets for every parser that takes outside input (`scripts/fuzz.sh`) |
| `packaging/` | the systemd unit (docs/systemd.md) |
| `scripts/e2e.sh` | black-box end-to-end check against the real binary |

## Testing

```sh
./plugins/build.sh                       # REQUIRED first: tests load the wasm fixtures and signed packages it builds
cargo test --workspace -j2               # Rust tests: core, API, scopes, MCP, dashboards, sandbox, plugin e2e, review + gate regressions
cargo fmt --all                          # rustfmt.toml: 120 columns
cargo clippy --workspace --all-targets -- -D warnings   # lint levels: [workspace.lints] in Cargo.toml
(cd web && npm test && npm run build)    # unit tests + type-checked production build
./scripts/e2e.sh                         # black-box: CLI install → binary → REST
python3 scripts/check-words.py           # US spelling in the English localization files (en.json) only
```

`.cargo/config.toml` sets `RUNEWATT_LAN_LOOPBACK=1` for `cargo test` and `cargo run`. Plugin
listeners then bind 127.0.0.1, and mDNS, SSDP and Wake-on-LAN are off, so a test run never opens a
port on the network. On Windows, that would ask to let each freshly built test binary through the
firewall. To use the real network (discovery against your own devices, or the e2e camera test's LAN
half), set `RUNEWATT_LAN_LOOPBACK=0` in your shell. CI does this.

Integration tests are gathered into one test binary per crate, because linking dozens of them
(each with wasmtime) was most of the build: `runewatt-server`'s are in `tests/integration/` and
the plugin harness's in `tests/plugins/`, one module per file. Run one file with a module filter:
`cargo test -p runewatt-server --test integration accounts::` or
`cargo test -p runewatt-plugin-harness --test plugins hue::`. A test that changes the whole process
(`http_proxy`, `file_limit`), crashes the server (`crash`) or runs by name in a workflow (`soak`,
`plugins_e2e`) stays a file of its own in `tests/`.

CI (`.github/workflows/ci.yml`) runs the spelling check, the format check, clippy with `-D warnings`, the Rust
tests and the web checks on every push and pull request. Files use LF line endings
(`.gitattributes`, `.editorconfig`), whatever `core.autocrlf` says. Releases come from the
version number in `Cargo.toml` (docs/releasing.md). A release that adds something people will see
in the web app also adds it to What's new (`web/src/news.ts`, docs/ui.md#whats-new).

- `crates/runewatt-server/tests/plugins_e2e.rs` starts the real server with the real thermostat
  and malicious plugins:
  - An entity service round-trips through wasm.
  - Twelve capability attacks are refused.
  - An infinite loop, a memory bomb and a stack overflow each trap and restart while the
    server carries on.
- `crates/runewatt-server/tests/integration/review_regressions.rs` ports every proof of concept from the
  v0.1 security review against `plugins/attack-fixture`, plus the M3 re-consent, L6
  trust-add, L9 revocation, config schema, restore-state and network-catalog checks.
- `crates/runewatt-server/tests/integration/gate_regressions.rs` ports the v0.2 release-gate review's PoCs
  (`plugins/gate-fixture`). Every memory test measures **real process RSS** in its own child
  process, not Runewatt's counters. Set `GATE_DUR=60` for the reviewer's full durations.
  Results are in [`docs/reviews/v0.2-review.md`](reviews/v0.2-review.md) ("Fixed after gate").

### Rules the server and the web app share

The server and the web app both check dashboards, themes and code cards: the app as you edit, the
server on every save. The limits and lists they check with (the most cards, the card types, each
card's option keys, the services that need a confirmation) are Rust constants in
`crates/runewatt-pkg`. `src/web_rules.rs` writes them to `web/src/generated/*.ts`, and the app uses
those. To change one, change the constant and run `cargo test -p runewatt-pkg web_rules`: it
rewrites the files and fails once. Check them in. CI fails while they're out of date. To share a
new one, add its name to the lists in `web_rules.rs`.

The checks themselves are still written twice, and shared cases in
`crates/runewatt-pkg/tests/fixtures` run on both sides (docs/dashboards.md).

What the server sends for automations, scripts, scenes, plugins and dashboards is typed once too:
the replies are Rust structs (`replies.rs` in `crates/runewatt-server/src/automations` and
`.../plugins`, `dashboard_replies.rs`, and the engine's, the packages' and the plugin host's own),
and `cargo test -p runewatt-server web_types` writes the `*-replies.ts` files in
`web/src/generated` from them, the same way. After changing one, `npm run typecheck` in `web` says
what no longer fits. To share another reply, make it a struct instead of a `json!` and add it to
the list in `web_types.rs`. The other replies (`web/src/**/types.ts`) are still typed by hand, and
so are the dashboard and theme documents themselves.

### Continuous lists

Use infinite scrolling for long lists, never page numbers or manual “Load more” controls.
Server-backed lists continue with stable cursors, not numeric page offsets. Keep earlier rows
in place, prevent concurrent fetches and duplicates, reset cursors when filters change, and
stop when exhausted. `InfiniteScroll.vue` observes the end of a list, including inside
settings scroll panes. Automation runs use the last run ID. The complete bundled dependency list renders all
compact rows immediately and filters locally, keeping its scrollbar stable; only expanded
license texts are rendered lazily. Errors must stop automatic retries and remain visible.
