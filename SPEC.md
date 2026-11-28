# Runewatt — Design Spec

Last updated Nov 25, 2026 (v0.3.0 shipped, v0.4 in progress). This file is the source of truth for the design: edit it here, alongside the code.

## Vision

Runewatt is a home automation server written in Rust that speaks Home Assistant's API. Every integration runs as a sandboxed WebAssembly component that can be downloaded from the internet and run safely.

The bet: keep everything people love about Home Assistant's model (entities, states, events, services, the WebSocket and REST protocols, the existing companion apps and dashboards). Replace the part that hurts, which is integrations running as arbitrary in-process Python.

**The plugin pitch, in one line:** an integration is a signed `.rwp` file containing a wasm component and a manifest. It can only do what its manifest declares and the user approved. A plugin that crashes, hangs or misbehaves takes down only itself, never the house.

- **Safe to download.** Plugins get no filesystem, no environment and no network by default. Every capability (an outbound host, reading other entities, calling another domain's services) is declared up front, explained, and approved by the user.
- **No dependency hell.** Each plugin is a self-contained binary built against a versioned WIT contract (`runewatt:plugin@0.1.0`), with no shared runtime packages to conflict on an upgrade.
- **Any language.** The component model lets authors write plugins in Rust, Go, JavaScript, Python or C#.
- **Compatible on the outside.** Existing Home Assistant clients connect to Runewatt with no changes.
- **Secure by default, a joy to use.** Authenticated everything, hashed tokens at rest, a fast Vue 3 UI with a real theming system.

## Architecture overview

Runewatt is one Rust binary built from five crates, with the wasm plugin host walled off from the core: plugins can affect the home only through the `HostBridge` trait, which the server implements on top of the core.

```mermaid
flowchart TB
    clients["<b>Clients</b><br/>HA companion apps, dashboards, Node-RED<br/>Runewatt web UI (Vue 3, themes)"]
    api["<b>runewatt-api</b><br/>REST /api/* and WebSocket /api/websocket<br/>scoped tokens, OpenAPI, MCP, serves the web UI"]
    core["<b>runewatt-core</b><br/>state machine, event bus, service registry<br/>entity, device and area registries<br/>persisted to .storage (atomic, 0600)"]
    pkg["<b>runewatt-pkg</b><br/>.rwp validation<br/>signatures, trust store<br/>lockfile, index client"]
    host["<b>runewatt-plugin-host</b><br/>wasmtime 51, one Store each<br/>capability check on every call<br/>fuel, memory caps, restarts"]
    subgraph sandboxes["Plugin sandboxes"]
        p1["thermostat"]
        p2["your plugin"]
    end
    clients -- "HA protocol" --> api --> core
    pkg -- "verified packages" --> host
    core <-- "HostBridge (CoreBridge)" --> host
    host --> sandboxes
```

The host crate has no dependency on the core, so the sandbox can be tested on its own against an in-memory bridge.

| Crate | Responsibility |
| --- | --- |
| `runewatt-core` | HA data model, state machine with HA timestamp semantics, event bus (tokio broadcast), service registry with target expansion, entity/device/area registries persisted to `.storage` |
| `runewatt-api` | axum REST and WebSocket endpoints matching HA's protocol, long-lived tokens hashed with SHA-256, login rate limiting, strict security headers |
| `runewatt-server` | binary and CLI, `CoreBridge` (implements `HostBridge` on the core), plugin lifecycle, demo entities, static UI serving |
| `runewatt-plugin-host` | wasmtime 51 embedding, per-version WIT bindings, capability checks, resource limits, crash isolation and restart |
| `runewatt-pkg` | `.rwp` format, manifest validation, ed25519 signatures and trust store, lockfile installer, index client, `rwp` CLI |

Guest-side code (the Rust plugin SDK and example plugins) lives in its own cargo workspace targeting `wasm32-wasip2`, and the Vue UI lives in `web/`. Defaults are secure: the server binds to `127.0.0.1:9288`, first run mints an owner token written once with 0600 permissions, every `/api` route needs a bearer token, and CORS is off unless configured.

## Home Assistant API compatibility

Runewatt targets byte-level fidelity with Home Assistant's WebSocket core first, because that is what third-party dashboards, libraries and Node-RED use. The HA frontend itself (hundreds of `config/*`, `frontend/*`, `lovelace/*` commands) is out of scope; Runewatt ships its own UI.

| Tier | What it unlocks | Surface |
| --- | --- | --- |
| P0 | Dashboards, `home-assistant-js-websocket`, Node-RED, scripts | WS auth flow, `get_states`, `get_config`, `get_services`, `subscribe_events`, `subscribe_entities` (exact compressed format), `call_service` with target expansion and `return_response`, `fire_event`, ping/pong, `coalesce_messages`, HA error codes; REST `/api/states`, `/api/services`, `/api/events`, `/api/config`; long-lived tokens |
| P1 | Full admin clients | OAuth2/IndieAuth login flow (`/auth/authorize`, `/auth/login_flow`, `/auth/token`); entity, device, area, floor, label registry list/update; `render_template` (Jinja subset) |
| P2 | Official iOS/Android companion apps | `mobile_app` registration, `/api/webhook/<id>`, sensor and location updates, push |
| Out | The HA frontend | Runewatt's own Vue UI instead |

**Data model rules kept exactly:** state objects are `{entity_id, state, attributes, last_changed, last_reported, last_updated, context}`. `last_changed` moves only when the state string changes, `last_updated` when state or attributes change, `last_reported` on every write. Limits: entity\_id ≤ 255 characters, state ≤ 255, domain ≤ 64, event type ≤ 64; context ids are ULIDs.

**`subscribe_entities` quirks we must match:** keys `s`/`a`/`c`/`lc`/`lu` with float epoch seconds; `lu` omitted when equal to `lc`; diffs use `+` and `-`; `c` is a bare id string when only the context id changed. A conformance suite will replay recorded HA sessions against Runewatt.

**Registries use HA's 2026 shape natively:** one `config_entry_id` plus `config_subentry_id` per device and `parent_device_id` for child devices (HA 2026.8 and 2026.9); deprecated fields are emitted as derived values. Services are called "actions" in HA's UI, but the wire protocol still says `call_service`.

Sources: [WebSocket API](https://contributors.home-assistant.io/core/internals/websocket-api/), [REST API](https://contributors.home-assistant.io/core/internals/rest-api/), [device registry changes](https://contributors.home-assistant.io/blog/2026/08/19/device-registry-websocket-api-changes/), [native app setup](https://developers.home-assistant.io/docs/api/native-app-integration/setup).

## Access tokens and permissions

Every client authenticates with a `runewatt_` token that carries explicit scopes, whether it's a wall tablet, a script, an AI agent or a dashboard card. Scopes use the same grammar as plugin capabilities, so plugins, people and agents share one permission and risk vocabulary. (Planned for v0.3; v0.2 tokens are all-or-nothing.)

**Format:** `runewatt_` followed by 43 base64url characters (256 random bits). The secret is shown exactly once and stored only as a SHA-256 digest. The UI shows the last four characters as a hint.

| Scope | Grants | Risk shown |
| --- | --- | --- |
| `states:read:<glob>` | read states and `subscribe_entities` for matching entities | `*` review |
| `services:call:<domain>[.<service>]` | call services; targets must resolve to readable entities | `lock`, `alarm_control_panel`, `cover`, `valve`, `siren`, `camera`, `*` high |
| `events:subscribe:<glob>` / `events:fire:<glob>` | subscribe to or fire events | subscribe: low for `state_changed`, `state_reported`, `call_service` (filtered to what it may read), review otherwise; fire high |
| `history:read` | history and logbook for readable entities | review |
| `registry:read` / `registry:write` | entity, device and area registries | write high |
| `config:read` | server configuration | low |
| `plugins:read` / `plugins:manage` | view or install, configure and remove plugins | manage high |
| `dashboards:read` / `dashboards:write` | view or edit dashboards (`automations:read` / `automations:write` work the same way for automations) | write review |
| `tokens:manage` | create and revoke tokens | high |
| `mcp` | use the MCP endpoint (still limited by the other scopes) | low |
| `admin` | everything | high |

**Rules**

- A token can never mint a token with scopes it doesn't hold itself.
- Every REST route and WebSocket command declares the scope it needs; anything undeclared is denied.
- Expiry defaults to 90 days and is capped at 365 unless an admin explicitly chooses "never". `last_used_at` is tracked so stale tokens are easy to spot.
- Revoking a token immediately closes every live WebSocket session using it.
- Home Assistant compatibility: existing long-lived tokens behave as `admin`, and HA's `auth/long_lived_access_token` command creates a token with the caller's scopes.

**Token kinds:** `user` (made by a person in the UI or CLI), `mcp` (for AI agents, created from the Developer page), `card` (short-lived, minted automatically per dashboard session for a sandboxed card, scoped to exactly what that card was granted), `share` (a share link) and `session` (someone signed in with a password).

## Accounts

A home has several accounts: admins, who change how it's set up, and members, who use it. People sign in with a username and password through Home Assistant's login flow (`/auth/login_flow`, `/auth/token`), so HA's frontend and phone apps can sign in too. A sign-in is a session: a refresh token that the app trades for 30-minute access tokens. Accounts are managed with HA's `config/auth/*` and `config/auth_provider/homeassistant/*` commands. See [docs/accounts.md](docs/accounts.md).

**Presets in the token builder:** Read-only dashboard; Lights and switches control; MCP agent (read everything, call lights); Full admin; or custom with entity and domain glob pickers. Before confirming, the builder shows a risk summary in the same style as the plugin consent sheet.

## API description: OpenAPI and MCP

Runewatt describes its own API once, as an OpenAPI 3.1 document generated from the code. Everything else is derived from that single source: the Developer page in the UI, client generators, and a deliberately thin MCP layer for AI agents. (Planned for v0.3.)

**`GET /api/openapi.json`** covers every REST route. Each operation carries `x-runewatt-scope` (the token scope it needs), and tags group operations into areas: states, services, events, config, history, registries, plugins, dashboards, tokens. WebSocket commands are documented in the same file under `x-runewatt-websocket`, with their parameter and result schemas and required scope. Reading the document requires any valid token.

**`POST /api/mcp`** speaks MCP's Streamable HTTP transport (JSON-RPC 2.0), authenticated with a `runewatt_` token that has the `mcp` scope. It exposes five tools and nothing else:

| Tool | What the agent uses it for |
| --- | --- |
| `list_api_areas` | discover the areas, each with a one-line description and operation count |
| `describe_api {area?, operation_id?}` | list an area's operations, or get one operation's parameters, body, response schema and required scope |
| `read_api {operation_id, path_params?, query?}` | invoke a read-only (`GET`) REST operation as the token, scope-checked server-side |
| `run_api {operation_id, path_params?, query?, body?}` | invoke an operation that changes something, the same way |
| `find_entities {query, domain?, area?, limit?}` | search readable entities by name, domain or area (the one convenience tool, since nearly every task starts here) |

An agent learns the house the way a developer would: `list_api_areas`, then `describe_api`, then `read_api` or `run_api`. Reads and changes are separate tools so MCP clients can allow reads without asking and confirm each change. The MCP layer never re-implements endpoint logic, so every new REST route is automatically available to agents with no MCP changes. The token, not the MCP layer, decides what the agent may do: an agent holding "read everything, call lights" can see the lock but can't unlock it.

**Guardrails:** responses are size-capped and paginated; errors come back as MCP tool errors carrying Home Assistant-style error codes; every call is logged with the token's name and kind, so the owner can see what an agent did.

## Plugin model: the WIT contract

A plugin is a WebAssembly component targeting the world `plugin` in the WIT package `runewatt:plugin@0.1.0`. The contract mirrors Home Assistant's core model (entities, the event bus, `domain.service` actions), so plugins and HA clients speak the same language.

| Host provides (imports) | What it does |
| --- | --- |
| `entities` | `register(description, initial) -> entity_id`, `update`, `remove`, `get-state` |
| `events` | `fire`, `subscribe`, `unsubscribe`; deliveries arrive via `on-event` |
| `services` | `register` a service under the plugin's own domain; `call` other services |
| `storage` | private per-plugin key/value store, quota-limited |
| `timers` | `now-ms`, `set-timeout`, `set-interval`, `cancel`; fires `on-timer` |
| `http` | `fetch`, filtered by the manifest's host allowlist |
| `config` | the user's validated configuration |
| `log` | structured logs tagged with the plugin id |

| Plugin implements (exports) | When it's called |
| --- | --- |
| `lifecycle.init(config)` | once per instance; register entities and services here |
| `lifecycle.shutdown()` | before stop or reload, time-limited |
| `handlers.on-event(event)` | an event the plugin subscribed to |
| `handlers.on-service-call(call) -> option<json>` | a call to the plugin's service, or an entity service such as `climate.set_temperature` on an entity it owns |
| `handlers.on-timer(id)` | a timer it created fired |

**Design choices**

- **Typed structure, JSON payloads.** Records describe entities, devices, services and calls. Open-ended data (attributes, event data, service data, responses, config) crosses as JSON text in exactly HA's shape, validated and size-capped by the host.
- **Errors are values, not traps.** Every host call returns `result<_, host-error>` (`denied`, `not-found`, `invalid`, `conflict`, `limit-exceeded`, `unavailable`, `internal`), so a plugin missing an optional grant degrades instead of crashing.
- **No re-entrancy.** Calls into a plugin go through one mailbox. A plugin calling its own service is refused rather than deadlocking.
- **WASI 0.2 compatible.** No `async`, `stream` or `future` in the required world, so Rust, C/C++, Go, Python (componentize-py), JavaScript (jco) and C# guests can all target it today. The host is fully async.

**Versioning policy:** each released WIT version is frozen in its own directory (`wit/v0.1.0/`) and never edited, the pattern Zed uses for its extensions. The host generates bindings per version and dispatches on the manifest's `api` field; capability checks live in one shared module so every version enforces identical rules. The host supports versions N and N-1, so a host upgrade cannot break a plugin built against the previous contract. An async world on WASI 0.3 will be added as a new version once non-Rust guest toolchains support it.

**Writing a plugin in Rust** is a trait plus a macro, built with plain `cargo build --target wasm32-wasip2`:

```rust
use runewatt_plugin_sdk::prelude::*;

struct Hello { sensor: String }

impl Plugin for Hello {
    fn init(_config: Value) -> Result<Self, String> {
        let sensor = entities::register(
            EntityDescription::new("sensor", "greeting").name("Greeting"),
            "hello", json!({}),
        )?;
        timers::set_interval(std::time::Duration::from_secs(60))?;
        Ok(Hello { sensor })
    }
    fn on_timer(&mut self, _id: u64) -> Result<(), String> {
        entities::update(&self.sensor, "still here", json!({}))?;
        Ok(())
    }
}

export_plugin!(Hello);
```

## Sandboxing and capability security

A plugin starts with a small baseline and must ask, with a written reason, for anything that touches the rest of the home. There is deliberately no capability to write another plugin's entities: to change something it doesn't own, a plugin calls a service, the same path a user or automation takes, with the same audit context.

**Baseline (no prompt):** logging, clock and timers; its own storage namespace; its config; registering, updating and removing its own entities; registering services under its declared domains; firing events named after its own domain.

| Capability | Grants | Risk shown to user |
| --- | --- | --- |
| `entities:read:<glob>` | read state of matching entities it doesn't own | `*` is high |
| `services:call:<domain>` or `<domain>.<service>` | call services in a domain, or one service | `*`, `lock`, `alarm_control_panel` are high |
| `events:subscribe:<glob>` | receive matching events | low for `state_changed`, `state_reported`, `call_service` (filtered to what it may read), review otherwise |
| `events:fire:<glob>` | fire event types outside its own domains | reviewed |
| `network:http` | outbound HTTP to hosts listed in `network.allow` | reviewed |

**Enforcement:** all `runewatt:plugin` interfaces are linked, and gated calls return `denied` naming the missing capability. Runtime denial was chosen over "don't link ungranted interfaces" because grants are finer than interfaces (globs, single services) and one component can then run under different user choices. Raw `wasi:http`, sockets, filesystem preopens, environment and args are not linked at all, so a component that imports them fails at load.

| Threat | Defense in v0.1 |
| --- | --- |
| Reading host files, env, args | WASI context with no preopens, no env, no args |
| Opening sockets | TCP, UDP and DNS disabled; HTTP only via allowlisted `http.fetch`, HTTPS only, no redirects |
| Infinite loop | fuel budget per call (default 4×10⁹) plus a wall-clock call timeout |
| Starving other plugins | async fuel yielding every 10⁷ units |
| Memory bomb | per-store memory cap from the manifest, clamped by the host |
| Stack overflow | wasm stack cap; traps cleanly |
| Crash | instance discarded, entities go `unavailable`, restart with exponential backoff, disabled after repeated failures |
| Flooding | caps on entities, timers and minimum interval, subscriptions, storage, JSON size, logs and HTTP bodies; bounded mailboxes drop events for slow plugins |
| Tampered or untrusted package | sha256 of every file pinned in the manifest; signature from a scoped trusted key |

Wasmtime itself is defense-in-depth, not the only wall: it had critical sandbox-escape CVEs in October 2026. Runewatt therefore tracks a supported wasmtime line closely and should also run the server as an unprivileged user with seccomp or Landlock restrictions ([advisories](https://bytecodealliance.org/articles/wasmtime-security-advisories), [release policy](https://docs.wasmtime.dev/stability-release.html)).

## Package format (.rwp)

An `.rwp` is a deterministic zip whose manifest pins the sha256 of every other file, so the manifest's own digest is the package's identity. Signing that one digest signs the whole package, and signatures can be added later without changing it.

```text
runewatt-plugin.json        manifest (pins sha256 of every other file)
plugin.wasm               the component (path set by "entry")
assets/icon.svg           optional icon, translations, UI assets
signatures/<key-id>.json  detached signatures (not part of the digest)
```

**Manifest example**

```json
{
  "manifest_version": 1,
  "id": "io.github.alice.virtual_thermostat",
  "name": "Virtual Thermostat",
  "version": "0.1.0",
  "api": "0.1.0",
  "description": "A thermostat that runs entirely in software.",
  "authors": ["Alice"],
  "license": "MIT-0",
  "repository": "https://github.com/alice/virtual-thermostat",
  "entry": "plugin.wasm",
  "domains": ["virtual_thermostat"],
  "capabilities": [
    { "capability": "events:subscribe:state_changed",
      "reason": "Follow an outdoor sensor you pick in the config." }
  ],
  "network": { "allow": ["api.weather.gov"], "allow_insecure_http": false },
  "limits": { "memory_mb": 16, "storage_kb": 64 },
  "config_schema": { "type": "object", "properties": {} },
  "icon": "assets/icon.svg",
  "files": { "plugin.wasm": "sha256:…", "assets/icon.svg": "sha256:…" }
}
```

**Translations.** `"translations": {"fr": "translations/fr.json", …}` names one JSON file per language: the name, description, capability reasons, settings text, entity names (by `translation_key`), service text and free-form messages. A string may point into the server's common dictionary (`"@common.config.password"`), which is already translated, so a plugin gets many languages for free. Files are pinned and signed like any other; `rwp pack` refuses keys that don't match the manifest. The server shows the user's language with a `fr-CA` → `fr` → `en` → manifest fallback, and answers HA's `frontend/get_translations` from the same files. Details: docs/localization.md.

**Validation is strict.** Unknown fields are rejected; reserved domains are refused; every capability must parse and carry a reason; `network.allow` requires `network:http` and vice versa. Archive paths must be relative with no `..`, symlinks or duplicates. Size caps (64 MiB archive, 128 MiB uncompressed, 1,024 entries) are enforced while reading, never trusting declared sizes. `entry` must be a component, not a core module.

**Signing (v0.1):** ed25519 over `"runewatt-rwp-signature-v1\n" || manifest_digest`. The trust store holds public keys with scopes, which are plugin-id globs a key may vouch for (`io.github.alice.*`). A valid signature from a key used out of scope does not count. Installs require a trusted signature by default. A `Verifier` trait is the hook for Sigstore bundles (keyless CI provenance), with ed25519 kept for self-hosted and air-gapped use.

**OCI form:** the same package is published as a CNCF wasm OCI artifact. Layer 0 is the component (`application/wasm`, so generic wasm tooling works) and layer 1 is the `.rwp` (`application/vnd.runewatt.package.v1+zip`).

**On disk:** installed packages live content-addressed at `plugins/store/<sha256>.rwp`, and `runewatt-plugins.lock` records id, version, digests, source, approved capabilities, signers and enabled state. Writes are atomic and packages are re-validated on every load.

**Tooling:** the `rwp` CLI provides `keygen`, `pack`, `sign`, `inspect`, `verify`, `install`, `list`, `remove`, `search` and `index`.

## Discovery, distribution and trust

The plugin "package manager" is three layers: **OCI registries hold the bytes, a git index holds the trust and metadata, and Sigstore proves where each build came from.** Runewatt servers download one signed `index.json` and never call the GitHub API, which avoids the per-user rate limits that break HACS on fresh installs.

```mermaid
flowchart LR
    author["<b>Author repo</b><br/>runewatt-plugin.json<br/>topic runewatt-plugin"]
    action["<b>Publish Action</b><br/>build any language<br/>validate, pack .rwp"]
    oci["<b>ghcr.io (OCI)</b><br/>wasm artifact layout<br/>attestation alongside"]
    repo["<b>Index repo</b><br/>reviewed plugin IDs<br/>pinned workflow path"]
    svc["<b>Index service</b><br/>scheduled rebuild<br/>revocation list"]
    index["<b>index.json</b><br/>signed, with expiry<br/>served from a CDN"]
    home["<b>Runewatt server in your home</b><br/>consent sheet, verify digest and Sigstore bundle<br/>compile ahead of time, cache by digest, run sandboxed"]
    author -- "git tag" --> action -- "push, attest" --> oci
    author -- "one PR, ever" --> repo -- "pins repo" --> svc -- "signs" --> index
    svc -- "polls, verifies" --> oci
    index -- "fetch signed index" --> home
    oci -- "pull by digest" --> home
```

The author's only manual step after setup is one PR to the index; every later version flows from a git tag to the home server automatically.

**Options considered**

| Option | Role in Runewatt | Why |
| --- | --- | --- |
| OCI registries (ghcr.io) | Blob storage | Standard CNCF wasm artifact layout, free public hosting, content-addressed, attestations stored next to the image |
| Curated git index repo | Trust and metadata | Proven by HACS, Zed and Spin; one PR per plugin, ever |
| GitHub topic `runewatt-plugin` | Discovery of unlisted plugins | Crawled nightly by the index, never by clients (Search API: 30 requests/min) |
| Sigstore + GitHub build attestations | Provenance | Binds the artifact digest to repo, commit and workflow; verifiable offline in Rust |
| GitHub Releases | Mirror | Immutable releases since Oct 2025; fallback if ghcr is down |
| crates.io | SDK crate only | Prebuilt binaries break its source-only norm, and it would make plugins Rust-only |
| warg / wa.dev | Not used | Deprioritized upstream; the ecosystem moved to OCI |

**Author workflow (zero manual steps after setup)**

1. Add `runewatt-plugin.json` and the `runewatt-plugin` topic to the repo.
2. Push a tag such as `v1.2.3`. The reusable `publish-plugin` GitHub Action builds the component in any language and validates that the WIT world is supported and that the manifest's capabilities cover every import.
3. The action packs the `.rwp`, pushes it to `ghcr.io/<owner>/<plugin>:<version>` and attaches a build-provenance attestation.
4. Once per plugin, the author opens a PR to the index repo pinning the OCI repository, source repo and workflow path. Later versions are picked up automatically.

**Index service:** a scheduled job lists new tags, verifies each attestation against the pinned repo and workflow, extracts the manifest and records the digest. It publishes a signed `index.json` with an expiry time (blocks freeze and rollback attacks) and a revocation list (yanks compromised versions on the next refresh).

**User install:**

1. Browse the cached catalog, which shows a trust tier: *Verified* (listed and attested), *Community* (crawled and attested, not reviewed) or *Sideloaded* (a file or URL, with a strong warning).
2. Review a consent sheet generated from the manifest, for example "network: `api.example.com:443`, 10 MB storage, create `light` and `sensor` entities".
3. Runewatt pulls by digest, never by tag. It re-verifies the digest and Sigstore bundle locally against a trusted root pinned in the binary, compiles the component ahead of time, caches it by digest and starts it.
4. Updates that request new capabilities prompt again; others auto-update if the user opted in. Old digests stay cached, so rollback is one click.

**Failure modes covered:** ghcr outage (Release mirror, offline `.rwp` sideload); index outage (last good index until it expires, then a "stale catalog" banner); compromised author repo (the pinned workflow path limits damage, plus revocation); typosquatting (reviewed index IDs); air-gapped homes (`.rwp` plus a detached signature bundle).

Sources: [CNCF wasm OCI artifact](https://tag-runtime.cncf.io/wgs/wasm/deliverables/wasm-oci-artifact/), [wasm-pkg-tools](https://github.com/bytecodealliance/wasm-pkg-tools), [GitHub artifact attestations](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations), [GitHub Search API limits](https://docs.github.com/en/rest/search/search), [HACS rate limits](https://hacs.xyz/faq/github_account/), [Zed publishing guide](https://zed.dev/docs/extensions/publishing/publishing-guide), [immutable releases](https://github.blog/changelog/2025-10-28-immutable-releases-are-now-generally-available/).

## Web UI and theming

The UI is a hand-built Vue 3 + strict TypeScript + Vite app with Pinia and vue-router and no component kit (about 7,200 lines). It speaks Home Assistant's WebSocket protocol, so it can also point at a real Home Assistant instance.

- **Connection layer:** typed client with auth, id-tagged commands, keepalive, reconnect with backoff that resubscribes, batched messages and the compressed `subscribe_entities` format.
- **Demo mode:** an in-browser mock server speaking the same protocol; add `?demo` to any URL.
- **Screens:** a dashboard grouped by area (light cards glow in their own color, climate dial, media player, covers, sparklines), an entity list with keyboard navigation, an entity drawer with 24-hour history, a plugins page and settings.
- **Plugin install sheet:** each requested capability shows its risk level and the author's justification, with a provenance badge ("Verified build from github.com/… at commit …") or an unsigned warning. High-risk grants need an explicit acknowledgment.
- **Themes:** six built-ins (Dusk, Porcelain, Risograph, Sodium, Terrarium, Signal) plus automatic light/dark, an accent override, and importable theme JSON. Imports are validated for color syntax and WCAG AA text contrast.
- **Polish:** command palette (Ctrl/Cmd+K), optimistic toggles that roll back on error, toasts, reduced-motion support, keyboard focus rings and ARIA labels.

**Backend commands the UI expects beyond HA's core:** `runewatt/plugins/list`, `search`, `inspect`, `install {ref, grants[]}`, `uninstall`, `set_enabled`, `set_grants`, `subscribe` (live CPU and memory stats). For room grouping and sparklines it also uses HA's `config/entity_registry/list_for_display` and `history/history_during_period`. Without them it degrades gracefully, grouping by domain instead of area.

## Dashboards and UI plugins

Dashboards are data, and plugin code never runs on Runewatt's own origin or sees the user's token. In Home Assistant, a custom card is JavaScript running with your logged-in session, so a malicious "Away mode" card could unlock doors through an admin's browser. Runewatt's UI plugins get the same sandbox-and-consent treatment as server plugins.

**Dashboards** are JSON documents stored on the server and edited in the UI: sections, a responsive grid, cards bound to entities, and a per-dashboard theme. They're managed through `runewatt/dashboards/*` (scopes `dashboards:read` / `dashboards:write`) and can be exported, imported and shared. A plugin can ship dashboard templates as data; the user adopts a template and then owns and edits it.

**Tier 1: declarative cards (v0.3).** A plugin ships card definitions as data. Each definition binds entities and attributes, lays them out with Runewatt's fixed component set (tile, toggle, slider, gauge, chart, list, button row, value text, image from a camera or media entity) and maps actions to service calls. There is no code, so there's nothing to sandbox. Definitions are validated like manifests, and the actions a card can trigger are listed on the consent sheet. This is expected to cover most of what people install custom cards for.

**Tier 2: code cards (planned for v0.4).** For what data can't express, a card can ship a JavaScript or TypeScript bundle.

- **Isolation:** the bundle runs in a Web Worker inside an iframe with an opaque origin of its own (`sandbox="allow-scripts"` without `allow-same-origin`) and a strict CSP with `connect-src 'none'`. It can't read the page, cookies, browser storage or the token, and it can't reach the network.
- **Rendering:** the card never touches the real DOM. It describes its UI as a tree of Runewatt components, and the main app renders that tree, so a card can't overlay fake buttons or read neighboring cards.
- **Data and actions:** these flow only through messages to the main app, backed by a short-lived `card` token minted for that card. The server enforces that token's scopes, so even a bug in the browser glue can't hand a card admin power.
- **Lifecycle:** the main app can terminate a card that hangs. Code cards go through the same signing, provenance and consent sheet as wasm plugins.
- **Decision:** cards run JavaScript only for now. Running wasm components in the browser is deferred.

**Open question:** how large the fixed component set should be. Too small, and people demand code cards early; too large, and it becomes a framework to maintain forever.

## Theming

Runewatt has two theme systems, and both are pure data that Runewatt compiles into CSS custom properties itself. A theme can change how everything looks, but it can never run code, load a resource or read anything. That is what makes it safe for a dashboard theme to span every card.

**App theme (the owner's admin UI):** mode is light, dark or system (follows the OS setting live). The owner picks one light theme and one dark theme, and system mode switches between them. Runewatt ships 5 curated light and 5 curated dark themes. Tokens cover color roles, per-domain state colors (light on, heating, cooling, open, locked, alarm, motion), elevation, focus rings, radii, typography and motion. Imported themes must pass WCAG AA contrast.

**Dashboard themes** are per dashboard and much finer-grained. They include everything in the app tokens plus card surfaces and borders per card type, a type scale (sizes, weights, letter spacing within bounded ranges), spacing and density, structured shadows, backgrounds (solid, structured gradient, or an image from the pack's own assets), icon style from the built-in sets, and motion intensity. Overrides cascade: theme, then dashboard section, then individual card.

**Theme packs** are a second kind of plugin package: an `.rwp` with `"kind": "theme"`, no wasm, signed and distributed through the same index. They contain theme JSON plus optional raster images. The consent sheet says "changes appearance only, no permissions".

```mermaid
flowchart LR
    pack["<b>Theme pack</b><br/>.rwp, kind: theme<br/>JSON tokens<br/>raster images only"]
    compiler["<b>Runewatt compiler</b><br/>typed values only<br/>no CSS, no url()<br/>images re-encoded"]
    subgraph dash["Dashboard (Runewatt app origin)"]
        decl["<b>Declarative cards</b><br/>styled directly by CSS variables"]
        code1["<b>Code card sandbox</b><br/>opaque origin, values arrive by message"]
        code2["<b>Code card sandbox</b><br/>can't see other cards or the theme source"]
    end
    pack --> compiler --> dash
```

Consent sheets, token reveal, login and sensitive confirmations always use the app theme.

To the question of whether a theme becomes an attack vector because it isn't confined to one card's sandbox: it touches every card only in the sense that the trusted app resolves it to values and hands those values out. Declarative cards are styled directly through CSS variables. Code cards receive resolved values by message and apply them to their own components; they can't read the theme source or each other.

| Threat | Defense |
| --- | --- |
| CSS injection and data exfiltration (attribute selectors plus `url()`) | Packs contain no CSS text, selectors or URLs; Runewatt generates CSS only from typed, range-checked values |
| Tracking pixels, remote fonts, remote images | No remote resources at all; images come only from the pack and are served by Runewatt |
| Script via SVG, `javascript:` URLs or legacy CSS expressions | No SVG in packs; images re-encoded server-side to PNG or WebP with size and dimension caps; no theme string is ever emitted unescaped |
| Phishing by restyling (hiding warnings, making Deny look like Allow, invisible text) | Security-critical UI always renders in the app theme; enforced minimum contrast and font size in dashboard themes |
| Font and image parser bugs | Built-in fonts only for now (bundled fonts later, behind a sanitizer); images decoded by a memory-safe Rust decoder at install, never shipped raw |
| Resource exhaustion (extreme blur, thousands of gradient stops) | Bounded counts and ranges for shadows, blur radii and gradient stops |

## Automations (mostly built)

**Built.** The engine (`crates/runewatt-automation`), its API and the web editor are in place. Full reference: docs/automations.md.
- HA syntax, including older spellings. Triggers: state, numeric state, time, time pattern, sun, event, template, webhook, home mode, zone, calendar and device. Conditions: state, numeric state, time, sun, trigger, template, mode, zone, device and and/or/not. Actions: service call, delay, wait for trigger, wait for template, variables, condition, choose, if, repeat (including for_each), fire event, set mode, scene, device, parallel, stop and sequence. All four run modes. `zone.home` follows Settings.
- Templates: a sandboxed minijinja subset with an instruction budget and output cap; every state read goes through the automation's scopes.
- Checks when saved. Problems point at the field with a JSON pointer: unknown entities ("did you mean"), services, fields and domains are warnings; malformed values, template syntax, missing required service fields and unsupported features are errors.
- An error never blocks a save. That version is kept as the automation's pending version, and the live version keeps running until a save without errors replaces it, so a half-finished edit can wait while you do something else.
- Dry runs against the current state with pretend states and a chosen trigger. Traces of every run, step by step, kept on disk by age and size (`traces.db`) and paged back. The last 20 versions, with who saved each one.
- Automations that use entities, devices, areas or actions the house no longer has are flagged (`missing`) and marked "Needs attention" in the web app.
- Each automation runs with the least scopes worked out from what it touches. The saver must hold all of them, and every call is checked again when it runs.
- `automations:propose` drafts that stay off until someone with `automations:write` who also holds their scopes turns them on.
- Runs are attributed in the activity log. Loop protection.
- History on disk (SQLite, kept by age and size) and replay over up to 7 days of it on a simulated clock, with the automation's own effects played in.
- Searching runs across automations by time, outcome and entity ("why didn't the porch light come on last night?").
- The web editor: sentence cards with forms or JSON, checks as you type, save as pending, dry run and replay panels, traces, versions with compare and restore, and a review sheet for agent drafts and API changes.

The design below is the target.

Home Assistant's automation model (triggers, conditions, actions) is right; its experience is not. Everything is a string, so a typo in an entity id fails silently at 3 am; Jinja turns up everywhere; the run modes confuse people; there is no way to test an automation; only the last five traces are kept; and there is no history of edits. Many HA users move to Node-RED (a visual, flow-based tool where nodes are wired together and messages travel along the wires) to escape the YAML, and then find that large flows turn into spaghetti with the real logic hidden in JavaScript function nodes. Runewatt keeps HA's model, so knowledge and imported automations carry over, and fixes the experience.

**Model.** Triggers (state, numeric state, time and time pattern, sun, event, webhook, plus "home mode changed"), conditions (state, numeric, time window, sun, mode, and a template subset) and actions (service call, delay, wait for trigger, choose, repeat, fire event, set mode). An automation is one JSON document, stored on the server like a dashboard.

**Checked when saved, not when it fires.** The core knows every entity, every service's schema and every attribute's type (the same data behind OpenAPI). Saving an automation that names an unknown entity, a service the entity doesn't support, a wrong attribute or an out-of-range value is an error in the editor, pointing at the field. An entity that later disappears marks its automations as broken in the UI rather than failing silently.

**One document, two views.** A visual "When / And if / Then" editor that reads like a sentence, and a text view (YAML or JSON) of the same document. They round-trip exactly; neither is a second-class export. Run modes get plain words ("If it's already running: ignore the new trigger / restart / queue / run alongside").

**Dry run and replay.** "What would this have done?" runs an automation against recorded history on a virtual clock (the same idea as the plugin harness) and shows the trace it would have produced, without touching a device: "last night at 23:14 the hallway motion sensor would have turned on `light.hall` at 30%". A dry run can also take a made-up event ("pretend the front door opens now"). This is the feature HA lacks, and it is what makes automations written by people, or by AI agents, safe to switch on.

**Traces and history.** Every run records which trigger fired, which conditions passed and what each action did, with the context linking it to the state changes it caused (so the logbook says "turned on by *Porch at sunset*"). Traces are kept by age and size, not by a fixed count of five, and are searchable: "why didn't the porch light come on last night?" has an answer. Every edit is a version with who made it (person, or agent and token), and can be diffed and undone.

**Home modes.** Away, Night, Guests and Vacation are a first-class concept with their own triggers, conditions and a "set mode" action, instead of every user rebuilding them from helpers. People and presence plugins can set them.

**Every automation runs as a principal with scopes.** Each automation has its own scope set, using the token grammar. A "turn on the porch light at sunset" automation can't touch the lock. The editor works the scopes out from the actions and shows them like a plugin consent sheet; the owner approves them once.

**Templates are an escape hatch.** A sandboxed Jinja subset (minijinja) with execution and output limits, for values and conditions that the structured editor can't express, and so imported HA automations keep working. Never arbitrary code. Logic that outgrows the editor belongs in a wasm plugin (a "code automation" with its own scopes), which is testable with the harness.

**Through the API, like everything else.** Automations, dry runs, traces, versions and modes are REST routes declared once (`runewatt/automations/*`, scopes `automations:read`, `automations:propose`, `automations:write`; running one by hand is part of `automations:write`). OpenAPI, the web UI and MCP agents all get them from that one declaration, so agents can write, test and debug automations with no MCP changes (see "AI agents").

The open question in the roadmap remains: whether alternative automation engines (Node-RED-style flows, rule languages) should plug in as a privileged plugin type that receives an automation's scopes rather than its own. The plan is not to build a flow editor: a good structured editor with dry runs should make one unnecessary for most homes.

## Cameras (phase 1 built)

**Plugins describe cameras; the core moves the video.** Video is the one workload that doesn't fit a sandboxed plugin: it is high-bandwidth, long-lived and latency-sensitive, and a wasm guest relaying frames would cost a copy per frame per viewer. So a plugin owns the `camera` entity and answers `camera.stream_source` with where the stream is and its login. The core checks that address against the plugin's own `lan:*` grants (the same rules as its sockets), pins the IP and connects. Credentials stay on the server.

**One upstream connection, many viewers, no transcoding.** The core pulls RTSP over TCP once per camera and fans the camera's own H.264/H.265 out over WebRTC (ICE-lite, on the home network), a WebSocket stream decoded with WebCodecs (through proxies and remote access), or snapshots. No transcoding keeps a Raspberry Pi able to serve several cameras. It also means codecs the browser can't decode don't play (H.265 on some browsers), and there's no HLS for old browsers.

**Short-lived, narrow tokens.** Stream and snapshot URLs carry an HMAC token bound to one camera and the API token that asked for it, valid for 5 minutes. Revoking the API token ends its streams. Details: `docs/cameras.md`.

**Later phases:** audio and two-way talk, ONVIF discovery and PTZ, recording and events (likely by integrating an NVR like Frigate rather than building one), HomeKit Secure Video through `homekit-bridge`.

## AI agents (proposal)

The goal: hold a scoped token, connect Claude (or any MCP client) and say "when nobody's home after 10 pm, make sure the garage is shut and tell me if it wasn't". The design follows Hoard: every operation is declared once in a catalog that produces the router, the OpenAPI document and the MCP tools, and the MCP layer is a thin discovery and dispatch layer over the same API, authorized by the same token.

**Already in place.** `/api/mcp` exposes `list_api_areas`, `describe_api`, `read_api`, `run_api` and `find_entities`. `read_api` runs only `GET` operations and is marked read-only, so a client can allow it without asking; `run_api` runs everything that changes something, so a client can confirm each change. Both dispatch through the REST router as the token. Every new REST route is available to agents with no MCP changes.

Changes are attributed: every change made through the API is recorded in the activity log (`GET /api/runewatt/activity`, docs/api.md) with the person, token and transport (REST, WebSocket or MCP) behind it, and the state changes that follow from a call (a plugin handling it, a service it calls in turn) inherit its actor. Settings → Access tokens shows each token's recent activity, so an owner can see exactly what an agent did. The log is kept in `history.db` with state history, so it survives restarts, and the entity view and the logbook card say who made each change.

Agents can write automations. With `automations:propose`, an agent validates a draft, dry-runs it and saves it. The draft stays off, and it can only use devices and actions the agent's own token has. Turning it on needs `automations:write` and the draft's scopes. Traces (`search_automation_runs`, `list_automation_traces`, `get_automation_trace`) and the activity log (`via=automation`) let an agent answer "why did (or didn't) it run?". The MCP `instructions` string teaches this workflow.

**Next.**

| Piece | What it gives |
| --- | --- |
| Review sheet | The owner reviews a proposed draft, its dry-run results and its scopes in the web UI and turns it on (the API side is built) |
| Replay | Dry runs against recorded history ("what would this have done last week?"), so an agent can test against real days, not only the current state |
| Bulk-change guard | `run_api` calls that would touch more than a few entities, or any lock, alarm, cover or token, return a preview and need a confirmation step, unless the token has the matching `confirm-free` grant |
| Agent presets | Token presets in Settings → Access tokens for common agents: "house assistant" (read everything, control lights and climate, propose automations), "automation author" (read, propose, dry-run), "read only" |

Agents are principals like any other: a token can't do more through MCP than over REST, and revoking the token ends its sessions.

## Operations and deployment (proposal)

Runewatt should ship as one static binary that is boring to run, easy to back up, and fast to patch.

- **Deployment:** a single binary for x86-64 and ARM64 (Raspberry Pi class hardware), a minimal container image, and a hardened systemd unit (`DynamicUser`, `ProtectSystem=strict`, `NoNewPrivileges`, a `SystemCallFilter` allowlist, plus Landlock restricting the process to its config directory). The wasm sandbox stays the first wall; OS confinement means a wasmtime escape lands in a process with nothing worth stealing.
- **Plugin isolation, step two:** compile and run plugins in a separate, more tightly confined worker process, so a compiler or runtime bug can't reach the core's memory or tokens at all.
- **Compiler-bug blast radius:** reject unusual module shapes before compiling, with caps on function size, locals, `br_table` targets and imports far below what wasmtime allows. A Pulley interpreter mode will be offered for owners who prefer it, positioned as an extra layer, not immunity.
- **Updates:** signed releases with the same provenance checks as plugins; a fast patch channel because wasmtime fixes need a rebuild of every embedder; optional automatic updates.
- **Backups:** one encrypted archive of the config directory (registries, lockfile, plugin store, plugin data, dashboards, automations, token digests), plus restore. Scheduled backups to a local path or a plugin-provided destination.
- **Observability:** per-plugin CPU, memory, call latency, timeouts and restarts (already in v0.2); a scoped Prometheus endpoint; structured logs; and an audit log of security-relevant actions (token created, plugin installed, grant changed, agent call made).

## Migrating from Home Assistant

Switching should take an afternoon, not a weekend. Migration imports structure and leaves secrets and code behind. Phase 1 is built: the importer (Settings → Home Assistant in the web app, or `runewatt import-ha` with the server stopped) reads HA's `.storage` folder and YAML files and brings over areas, devices, entities, helpers, automations, scripts and scenes, with placeholder states (docs/migrating-from-home-assistant.md). The rest of the table is still a proposal.

| From HA | Into Runewatt | Notes |
| --- | --- | --- |
| Area, floor and label registries | Imported as-is | Same shape and ids. Areas are built; Runewatt has no floor or label registry yet |
| Device and entity registries | Imported, entities marked `unavailable` | Built. They come back to life when a Runewatt plugin claims the same `unique_id`. Names, icons, areas and disabled/hidden flags are kept |
| Automations and scripts | Converted for the supported subset into Runewatt automations, imported as **disabled drafts** | Each one gets a dry run against imported history before the owner enables it. Unsupported triggers or templates are flagged in a report, never silently dropped |
| Scenes, zones, people and helpers (`input_boolean`, `input_number`, `input_select`, `timer`, `counter`) | Imported | Helpers become Runewatt entities owned by the core. Built for the helpers Runewatt has, timers included (docs/helpers.md); not yet scenes, zones or people |
| History and long-term statistics | Imported, optional | Long-term statistics (energy above all) matter most; short-term history is optional because it is large |
| Core dashboard cards (Lovelace YAML/JSON) | Converted to declarative cards | Custom cards are listed for manual replacement |
| Long-lived tokens and users | Not imported | Tokens are re-issued with scopes; this is an opportunity to drop all-powerful tokens |
| Integration config, secrets, Python integrations and HACS components | Not imported | Need wasm plugins; the migration report lists which ones exist in the index |

**Two ways in.** A live import connects to a running HA over its WebSocket API with a long-lived token the owner pastes once (HA's `config/*_registry/list`, `config/automation/config`, `recorder/statistics_during_period` and similar return clean JSON), then forgets the token. An offline import reads an HA backup archive or `.storage` directory, for people who have already turned HA off. Both produce the same migration report before anything is written, and the import can be re-run.

**Bridge mode (built, docs/ha-bridge.md).** For a gradual switch, Runewatt connects to a running HA and mirrors its entities, with HA's state changes flowing in and service calls flowing back. People keep their HA integrations (a Zigbee stick, an integration Runewatt doesn't have yet) while using Runewatt's automations, dashboards and agents, then retire HA one integration at a time by leaving entities out of the bridge as Runewatt plugins take over. The bridge is a built-in (`runewatt-server/src/ha_bridge`), set up on Settings → Home Assistant. Mirrored entities are registry entries with platform `ha_bridge`, keep HA's entity ids when free, and bring their devices and rooms. HA actions Runewatt lacks (notify, scripts) are offered when they match the owner's list.

**Side-by-side mode:** because the UI speaks HA's protocol, the Runewatt UI can point at an existing HA instance during a trial, and HA clients can point at Runewatt, so people can switch one piece at a time.

## v0.1 prototype status

v0.1.0 runs end to end: a signed wasm plugin creates entities that Home Assistant protocol clients and the Vue UI can see and control. All 42 Rust tests and 25 web unit tests pass.

| Test | What it proves | Result |
| --- | --- | --- |
| `thermostat_plugin_end_to_end` | plugin entities appear over WS and REST; `climate.set_temperature` round-trips through wasm with the caller's context; service responses, stats, history; disable/enable keeps storage | pass (3 runs) |
| `malicious_plugin_is_contained` | 12 capability attacks refused; infinite loop, memory bomb and stack overflow each trap and restart while other plugins keep working; revoke and uninstall work | pass (3 runs) |
| Sandbox suite (6 tests) | 17 forbidden actions refused against real signed `.rwp` files; hard attacks trap in under 5 s; init failures back off then disable; tampered or unsupported-API packages rejected | pass (5 runs) |
| `runewatt-pkg` suite (13 tests) | manifest validation, deterministic packing, path traversal, zip bomb, tampering, signature scopes and forgery, re-consent on new capabilities | pass |
| Core and API suites | HA timestamp semantics, compressed `subscribe_entities` diffs, target expansion, hashed tokens, login bans, body limits, persistence across restart | pass |
| `scripts/e2e.sh` | CLI install, real binary, REST control | pass |
| Browser checks | 17-step demo-mode run; live backend login, dashboard control, plugins page | pass |

Integration found and fixed two real bugs: the UI had HA's `lc`/`lu` optionality backwards (the dashboard was empty against a real server), and plugin loading returned before the plugin could receive calls (two flaky tests).

**Run it:**

```bash
tar xzf runewatt-v0.1.0.tar.gz && cd runewatt
./plugins/build.sh                      # compile, pack, sign with a local dev key, index
(cd web && npm ci && npm run build)
cargo run -p runewatt-server -- -c ./runewatt-config trust add plugins/dev-keys/dev.pub.json
cargo run -p runewatt-server -- -c ./runewatt-config plugin install plugins/dist/virtual-thermostat.rwp --grant-all
cargo run -p runewatt-server -- -c ./runewatt-config --web-dir web/dist --plugin-index plugins/dist/index.json
```

First start prints an owner token (also saved to `runewatt-config/initial_token`); open http://127.0.0.1:9288 and paste it. The UI also runs with no backend at all: open it with `?demo`.

## Roadmap and open questions

v0.1 through v0.3 have shipped: v0.2 made internet installs genuinely safe (OCI fetch, signed index, Sigstore provenance, every review finding fixed), and v0.3 added scoped tokens, OpenAPI and MCP, themes and dashboards. v0.4, a dedicated security pass, is in progress. Later phases are a proposal; see STATUS.md for the current state.

```mermaid
flowchart LR
    v01["<b>v0.1 Prototype</b> · shipped<br/>HA REST and WebSocket core<br/>wasm plugin host, WIT 0.1<br/>.rwp packages and signing<br/>first independent review"]
    v02["<b>v0.2 Hardening</b> · shipped (v0.2.1)<br/>fixes from two review rounds<br/>OCI and https fetch by digest<br/>signed index, revocation<br/>Sigstore build provenance"]
    v03["<b>v0.3 Make it yours</b> · shipped<br/>scoped runewatt_ tokens<br/>OpenAPI and MCP<br/>5 light + 5 dark app themes<br/>dashboards, theme packs"]
    v04["<b>v0.4 Security pass</b> · in progress<br/>v0.3 review fixes<br/>fuzzing, module caps, Pulley<br/>process isolation<br/>ships when: gate PASS"]
    v05["<b>v0.5 Daily driver</b> · proposed<br/>OAuth and mobile_app<br/>backups, HA migration import<br/>mDNS, UDP, serial grants<br/>(automations, history on disk,<br/>HA bridge: already in)"]
    v10["<b>v1.0 Ecosystem</b> · proposed<br/>WASI 0.3 async world<br/>JS, Python, Go SDKs<br/>HA conformance suite<br/>public index, stable WIT 1.0"]
    v01 --> v02 --> v03 --> v04 --> v05 --> v10
    classDef now stroke:#2747D6,stroke-width:3px
    class v04 now
```

Each gate is a check, not a date: v0.2 ships only when a fresh reviewer re-runs the v0.1 exploits and they all fail.

**Gate status (Nov 25):** the first v0.2 gate **failed**. The fresh reviewer confirmed most v0.1 fixes, including entity-domain consent, re-entrancy, event spoofing and honest trust labels, and found no way to forge a "Verified build" badge. It found two new host-crash paths open to a plugin with no capabilities. One is a self-referencing `config_schema` that makes the validator allocate without bound (the server crash-loops at boot). The other is memory amplification: budgets counted JSON text length while the host held much larger in-memory trees (+2.6 GiB in 60 s), and the device registry grew without limit. Lesson recorded: memory regression tests must measure real process memory, not the code's own counters. A fix round is under way, and the gate will rerun.

**Gate rerun: PASS.** After the fix round, the same reviewer used its own new variants, not the developers' tests. It hand-built packages that skip the packer and tried them on every install path and at boot. Schema bombs were refused in under 3 ms, and the server boots with poisoned packages planted on disk. Memory stays bounded with 16 hostile plugins (worst case about +160 MiB and flat, down from +2.6 GiB). Three mediums are being fixed before v0.2.0 is tagged:

- a WebSocket byte-counter race introduced by the fix round, which can disconnect healthy clients and made the suite flaky under load;
- an entity-id hash prefix too short to stop deliberate collisions (4 hex characters, so it was found in 34 ms);
- one invalid package emptying the whole plugins list.

**v0.4 security pass:** v0.3 adds a lot of new attack surface: tokens, an MCP endpoint, dashboards, theme packs and image handling. So v0.4 is a dedicated pass rather than a feature release.

1. A fresh independent review of everything added since v0.2, run the same way as the v0.2 gate, with proofs of concept and a pass/fail verdict.
2. Fuzzing of every parser that takes outside input: `.rwp` archives, manifests, config schemas, theme JSON, images, index documents, and the WebSocket and MCP protocols.
3. Plugins moved into a separate confined worker process, with OS confinement (seccomp, Landlock) for the server.
4. Module-shape caps that block whole classes of wasm compiler bugs, and an optional Pulley interpreter mode.
5. Sandboxed code cards ship only after the review passes.

**v0.4 progress (Nov 25):** v0.2.1 and v0.3.0 have shipped. The independent review of the v0.3 surface passed with no critical or high findings: default-deny holds, MCP re-enters the same scope checks, minting can't escalate, and there is no theme injection path. It found five mediums that are being fixed now:

- `call_service` events leaked data (including a lock code) to limited tokens when calls targeted an area or device.
- `plugins:read` exposed plugin config, including secrets.
- `plugins:manage` could grant plugins capabilities its own token lacked.
- A dashboard button planted by a lesser token could widen targets or open a garage door without confirmation when an admin tapped it (a confused deputy).
- MCP batches had no size limit, so 93 KiB in produced 157 MiB out.

Fuzzing of every input parser, wasm module-shape caps and the Pulley option are running in parallel.

**What the v0.1 review found (being fixed in v0.2)**

| Severity | Finding | v0.2 fix |
| --- | --- | --- |
| High | A plugin could exhaust host memory through the history recorder (+290 MiB in 5 s) | Bounded recorder, per-plugin write rate limits and attribute budgets |
| High | A plugin could create entities in any domain (a fake `lock.front_door`), capture unlock codes from house-wide calls, and stall them | Entity domains need consent; sensitive domains flagged high-risk; per-plugin deadlines on fan-out calls |
| Medium | Re-entrancy guard bypass, core event spoofing, no re-consent on update, private-IP filter skipped under a proxy, consent understating `state_changed`, memory cap 4× advertised | One fix and regression test each |
| Low | "Verified build" badge overstated an ed25519 signature; claimed author shown as verified; `trust add` path traversal | Badge becomes "Signed by …" until Sigstore provenance exists |

The review found no wasm sandbox escape, and signatures, zip parsing, auth, admin checks and redirect handling held up.

**Open questions**

- [ ] Name: keep "Runewatt" or pick the real name before publishing anything?
- [ ] Automations: the proposal builds them into the core (see "Automations"). Should other engines (flows, rule languages) also plug in as a privileged plugin type that runs with an automation's scopes?
- [ ] Async world: when Python, Go and JS guests support WASI 0.3, should `runewatt:plugin@0.2` move to async exports, or stay on 0.2 with 0.3 opt-in?
- [ ] Local protocols: what is the right capability grammar for mDNS, raw UDP/TCP to LAN devices, Bluetooth and serial (Zigbee and Z-Wave sticks)? These are where most real integrations live.
- [ ] Index governance: who reviews PRs to the curated index, and what earns a plugin the *Verified* tier?
- [x] Home Assistant migration: bridge mode was built first (docs/ha-bridge.md), since it lets people switch with nothing to lose. The importer's first phase (areas, devices and entities from `.storage`) is built. Tokens are never imported (see "Migrating from Home Assistant").
