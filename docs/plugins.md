# Runewatt plugins

Runewatt integrations are **WebAssembly components** that run inside wasmtime with
no ambient authority. A plugin can only affect your home through a small,
versioned API (`runewatt:plugin`), and every call is checked against the
capabilities you approved. A buggy or hostile plugin can't read your files,
your environment or the network, can't touch devices it doesn't own, and can't
take the server down: if it spins, leaks memory or crashes, only that plugin is
restarted.

Contents: [WIT API](#the-wit-api) · [Capabilities](#capability-model) ·
[Sandbox](#sandbox--resource-limits) · [LAN access](#lan-access-runewattlan) · [Package format](#package-format-rwp) ·
[Signing & trust](#signing--trust) · [Registry](#registry--discovery) ·
[Writing a plugin](#author-workflow) · [Testing](#testing-plugins-with-the-harness) · [Host integration](#host-integration)

---

## The WIT API

Source: [`wit/v0.2.0/runewatt-plugin.wit`](../wit/v0.2.0/runewatt-plugin.wit), package
`runewatt:plugin@0.2.0`, world `plugin`. 0.1 plugins still load (N-1). Why the API looks the
way it does, and the rules for changing it, are in [plugin-api.md](plugin-api.md).

It mirrors Home Assistant's core model so plugins and HA clients speak the same
language: **entities** (state string + attributes), the **event bus**, and
**services** (actions) addressed as `domain.service`.

| Import (host → plugin) | What it does |
|---|---|
| `host` | `info()` (contract version, host build, feature names) and `capabilities()` (what the user granted) |
| `entities` | `register(description, initial) -> entity_id` (re-registering updates the description), `update`, `update-many` (up to 256 per call), `remove`, `get-state` |
| `events` | `fire`, `subscribe({event-type, entity-ids})` with an optional entity filter, `unsubscribe` (deliveries arrive via `handlers.on-event`) |
| `services` | `register` a service under your domain; `call` other services (`outgoing-call`; the host sets the context) |
| `storage` | private per-plugin key/value store (quota-limited) |
| `timers` | `now-ms`, `schedule(name, delay-ms, repeat-ms)`, `cancel(name)`; scheduling a name again replaces it (fires `handlers.on-timer(name)`) |
| `http` | `fetch`: outbound HTTPS filtered by the manifest allowlist |
| `config` | the user's validated config |
| `log` | structured logs tagged with the plugin id |

| Export (plugin → host) | When it's called |
|---|---|
| `lifecycle.init(config)` | once per instance; register entities/services here |
| `lifecycle.shutdown()` | before stop/reload (best effort, time-limited) |
| `handlers.on-event(event)` | an event you subscribed to (`origin` is `local` or `remote`) |
| `handlers.on-service-call(call) -> option<json>` | a call to your service **or an entity service on an entity you own** (e.g. `climate.set_temperature` targeting your thermostat) |
| `handlers.on-timer(name)` | a timer you scheduled fired |
| `handlers.on-config-changed(config)` | the user saved a new, validated config. Return `ok` once applied, or `unsupported` (the SDK default) to be restarted with it |

Design choices:

- **Typed structure, JSON payloads.** Records describe entities, devices,
  services and calls; open-ended data (attributes, event data, service data,
  responses, config) crosses as JSON text, exactly the shape HA uses. Hosts
  validate it (must be an object, size-capped).
- **Errors are values, not traps, in both directions.** Host calls and plugin handlers
  return the same `error` variant (`denied`, `not-found`, `invalid`, `conflict`,
  `limit-exceeded`, `unavailable`, `timeout`, `unsupported`, `internal`), so plugins can
  degrade gracefully. For example, the thermostat keeps working if you didn't grant its
  optional event subscription. A handler's `invalid` reaches HA clients as a
  `service_validation_error`, not a server error.
- **Ask, don't guess.** New behavior inside a version is announced as a feature name in
  `host.info().features` (today `config-reload`, `entity-extra` and `camera-stream`). Plugins check
  features, not version numbers.
- **Room to grow without a new version.** HA vocabularies (domains, device classes,
  units) are strings, not enums. `entity-description.extra` carries newer HA entity
  fields; the host applies the keys it knows (`translation_key`) and ignores the rest.
- **No re-entrancy.** Calls into a plugin are serialized through one mailbox.
  A plugin calling its own service, or targeting its own entities by any route (typed
  ids, `entity_id` in the data, `all`, an area or a device), has those targets taken
  out. If nothing is left, the call is refused rather than deadlocking. Cycles through
  other plugins are refused by call-chain tracking.
- **WASI 0.2 compatible.** No `async`/`stream`/`future` in the stable world,
  so guests in any language with p2 tooling (Rust, C/C++, Go, Python via
  componentize-py, JS via jco, C#) can target it. The host side is fully async.

### Versioning

- Each released WIT version lives in its own frozen directory
  (`wit/v0.1.0/`, `wit/v0.2.0/`). **Released WIT is never edited.**
- The host generates bindings per version (`crates/runewatt-plugin-host/src/v0_1.rs`,
  `v0_2.rs`) and dispatches on the manifest's `api` field (`manager::ApiVersion`).
  Version-independent host logic (capability checks, limits) lives in one place
  (`runtime.rs`) so every version enforces the same rules.
- The host supports the current version **N and N-1** (`>=0.1.0, <0.3.0` today).
  `plugins/compat-v0-1` is built from the frozen 0.1 WIT, not the SDK, and a host test
  keeps it running.
- Migrating an SDK plugin from 0.1 to 0.2 is mostly mechanical: named timers, a typed
  `on_timer(&str)` and filtered subscriptions. See the table in
  [plugin-api.md](plugin-api.md#migrating-a-plugin-from-01-to-02-sdk-users).

### Manifest format

Manifests are parsed strictly: a field a build doesn't know makes it refuse the package. Rather
than loosening that, the manifest has a format version of its own, alongside the wasm `api`:

- `MANIFEST_FORMAT` (`crates/runewatt-pkg/src/manifest.rs`) is the newest format a build reads.
  It covers the manifest and the files it names (app themes, themes, templates). Each revision
  that adds a field or a choice gets a new minor version, recorded there: 1.0 is the format as
  first released, 1.1 adds `by_area` on dashboard suggestion sections, 1.2 the `skyscape`
  backdrop pattern in app themes, 1.3 the `todo` dashboard card, 1.4 the `people` card in templates and themes' card
  styles, 1.5 `{config.<list>.<field>}` in `network.allow` (a field of each entry in a list of objects),
  1.6 `x-enum-labels` on a choice field of a list's entries, and up to 24 fields in each
  entry, 1.7 the `floorplan` card in templates and themes' card styles, 1.8 `setup.oauth`, and
  1.9 the `device` and `power-flow` cards in templates and themes' card styles, and a floor plan's 3D
  view. A major
  bump would mean
  manifests older builds can't tell apart; none has happened.
- Authors don't write it. `Package::required_format()` works out the oldest format that has
  everything a package uses, and `rwp index` lists it as `format` on each release.
- A build skips releases whose `format` (or `api`) it doesn't support, the same way for both, and
  an installed plugin whose newer release it skips shows that release as waiting for a newer
  Runewatt (`held: "newer_runewatt"`) instead of failing to update. Catalogs written before
  formats were listed read as 1.0. Builds older than this groundwork ignore `format` and still
  refuse such packages when they read them.

### Experimental: async plugins (`runewatt:plugin@0.3.0-draft`)

A draft of the WASI 0.3 contract lives in
[`wit/experimental/v0.3.0-draft`](../wit/experimental/v0.3.0-draft/runewatt-plugin.wit). In it,
`services.call`, `http.fetch` and `timers.sleep` are `async`, `events.subscribe` returns a
`stream<event>`, and the plugin exports a long-running `lifecycle.run` and async
handlers that the host runs concurrently. The host loads such plugins without a setting: the
manifest's `api` picks the contract and loading checks the component implements it. Their CPU budget is a rate
(**Work per second (async plugins)**), not a per-call allowance. Write them with
`runewatt-plugin-sdk-experimental` (`sdk/experimental`):

```rust
use runewatt_plugin_sdk_experimental::prelude::*;

struct Hello { ticks: Cell<u64> }

impl AsyncPlugin for Hello {
    async fn init(_config: Config) -> Result<Self> { Ok(Hello { ticks: Cell::new(0) }) }
    async fn run(&self) -> Result<()> {
        loop {
            time::sleep(Duration::from_secs(1)).await;   // other calls keep being served
            self.ticks.set(self.ticks.get() + 1);
        }
    }
}
export_async_plugin!(Hello);
```

Service calls run concurrently, and the SDK keeps track of which call each piece of
work belongs to (`spawn` included). The state writes, events and service calls a handler
makes after an `.await` are still linked to the call that caused them in the logbook, and
a service-call loop through an async plugin is refused like any other.

LAN access is async too: `lan::TcpConn::connect(..).await`, `read_line`, `read_until`,
`lan::Server::accept`, `lan::fetch`, discovery. It is the draft extension
`runewatt:lan@0.2.0-draft` ([`wit/lan/experimental`](../wit/lan/experimental/v0.2.0-draft/runewatt-lan.wit)),
with the same manifest entry (`"extensions": ["runewatt:lan@0.1.0"]`), grants and safety
rules as 0.1. A task waiting on a quiet device doesn't hold up the plugin's other work.

The draft changes without notice, and a draft plugin may stop loading after a Runewatt
update. `plugins/async-hello` and `plugins/async-lan` are the working examples. The road
to a frozen 0.3 is in [wasi-0.3-plan.md](wasi-0.3-plan.md).

### Why not raw `wasi:http`?

The contract exposes outbound HTTP through `runewatt:plugin/http` so the host can enforce
the allowlist, scheme policy, header rules, timeouts, body caps and "no
redirects" in one place. `wasi:http/outgoing-handler` is **not linked**, so a
component importing it fails at load time with a clear link error.
When it's added (with WASI 0.3), it will be gated by the same allowlist inside
`WasiHttpView::send_request`.

---

## Capability model

Every plugin gets a **baseline** without asking:

- log, clock and timers;
- its own storage namespace (quota from `limits.storage_kb`, capped by host);
- its config, validated against `config_schema` (a flat JSON-Schema subset) before `init`;
- registering, updating and removing **its own** entities, **in the entity domains it
  declared** (`entity_domains`, shown on the consent sheet);
- registering services under **its own** declared `domains`;
- firing events named `<domain>` or `<domain>_*`, **except core event types**
  (`call_service`, `*_registry_updated`, `homeassistant_*`, `state_*`, ...).

`domains` may not be HA core namespaces or entity platforms (`call`, `entity`, `light`,
`lock`, ...), so the own-domain rule can never be used to spoof core events or add
`light.foo` services.

Each domain belongs to one plugin, decided at install rather than by load order. A
domain equal to the plugin's id (dots and dashes as underscores) is always its own.
Domains Runewatt's official plugins declare (`plugins/official-domains.json`) are
reserved for those plugins, signed by Runewatt's keys. Any other domain goes to the
first installed plugin that claims it, recorded in `runewatt-plugins.lock` and freed
on uninstall. A later plugin declaring a held domain is refused at install with the
reason; one that loads anyway gets no services or events there, with a warning.

**Entity domains.** A plugin can only create entities of the types listed in
`entity_domains`. Sensitive types are `lock`, `alarm_control_panel`, `cover`, `camera`,
`device_tracker`, `siren` and `valve`. They are listed with the other entity types on the
consent sheet without a separate acknowledgment for declaring them, and get IDs
namespaced by the plugin (`lock.<plugin>_front_door`), so nothing can squat on canonical
names. They are never placed into an existing room on the plugin's say-so. Secret service
fields (`code`) are only forwarded to a plugin when the caller named its entity
explicitly, never through `all`, area or device targets.

Everything else must be requested in the manifest **with a reason**, shown to
the user, and approved:

| Capability | Grants | Risk shown |
|---|---|---|
| `entities:read:<glob>` | read state of matching entities you don't own | high for `*` or sensitive domains, else review |
| `services:call:<domain>` | call any service in a domain | high for `*`, `lock`, `alarm_control_panel`, `cover`, `camera`, `valve`, `siren` |
| `services:call:<domain>.<service>` | call one service | as above |
| `events:subscribe:<glob>` | receive matching events. `state_changed`/`state_reported` are filtered to entities you own or may read; `call_service` to calls whose every target you may read, with codes and PINs removed; other events with `*` only if you read every entity | low for `state_changed`, `state_reported` and `call_service`; review otherwise |
| `events:fire:<glob>` | fire event types outside your own domains | high for globs and core events |
| `network:http` | outbound HTTP to hosts listed in `network.allow` | review |
| `lan:*` | LAN devices through the `runewatt:lan` extension; see [LAN capabilities](#lan-capabilities) | low to high |
| `backups:store` | keep Runewatt's off-site backup copies through the `runewatt:backup` extension; see [Backup storage](#backup-storage-runewattbackup) | review |

Risk comes from `runewatt_pkg::Capability::risk()` and the server sends it to the UI, so the
two can't disagree.

From v0.7.7, `network.allow` can include `{config.server}` (or another string property
declared in `config_schema`). Its value is a host name or HTTP(S) server URL entered by
the user. The host extracts one exact host; config values cannot introduce wildcard
patterns. Defaults apply, and changing settings replaces the permitted host in both the
plugin host and the server's independent HTTP policy. This still requires `network:http`.
HTTPS rules, public-address checks, response limits and redirect refusal remain enforced;
private servers use a separate `lan:http:{config.server}` grant.

From v0.9.8 the selected property may also be a list of strings (`"type": "array"` with
string items), and each entry grants its own exact host, at most 64 per list. Calendar
subscription addresses (`webcal://`, `webcals://`) count as HTTPS URLs. Entries that aren't
an HTTP(S) URL or host name, or that carry a user name or a wildcard, grant nothing.

From v0.9.77 (manifest format 1.5) it may name a string field of a list of objects,
`{config.<list>.<field>}`, as `lan:` targets already could: the field of each entry grants
its host, on the same terms. The calendars plugin uses `{config.calendars.address}` so each
calendar entry carries its own address and login.

There is intentionally **no** capability to write other plugins' entities. To
change something you don't own, call a service — the same path a user or
automation takes, with the same context/audit trail.

**How it's enforced.** All `runewatt:plugin` interfaces are always linked;
capability-gated calls return `host-error.denied` at runtime with a message
naming the missing capability. We chose runtime denial over "don't link
ungranted interfaces" because capabilities are finer-grained than interfaces
(globs over entity ids, per-service grants), and because it lets one component
run under different user choices and degrade gracefully instead of failing to
instantiate. Approvals are stored in the lockfile; **updates that request new
capabilities stop for re-consent** (the installer checks the real manifest, not
the index's claim).

---

## Sandbox & resource limits

| Threat | Defense |
|---|---|
| Read host files / env / args | WASI context has no preopens, no env, no args |
| Open sockets | `allow_tcp/udp/ip_name_lookup(false)`; HTTP only via allowlisted `http.fetch`; LAN only via host-mediated, capability-checked [`runewatt:lan`](#lan-access-runewattlan) calls |
| Infinite loop | fuel per call (default 4e9) → trap; plus wall-clock `call_timeout` |
| Slow / sleeping plugin | Service calls have a deadline (`service_call_deadline`, 10 s), and at most 4 can be in flight per plugin. Calls whose caller gave up are skipped. 3 missed deadlines in a row restart the instance. Answer latency is tracked as a moving average: a plugin slow on average gets a quarter of the deadline, and its slow answers don't reset the miss count. House-wide calls fan out concurrently and succeed partially. WASI clocks are coarsened to 1 ms |
| Starving other plugins | async fuel yielding (every 1e7 units) |
| Memory bomb | memory cap on the **sum** of all linear memories (manifest request, clamped by host; trap on grow failure) |
| Host memory via state | Writes are charged the **estimated parsed heap** (`memcost.rs`), not JSON length. Per attributes object: ≤ 16 KiB of JSON, ≤ 2048 values, ≤ 128 KiB of heap. Budgets: 4 MiB per plugin, 32 MiB for all plugins, 20 state writes/s (burst 200). The recorder stores compact JSON and is byte-bounded (16 KiB attributes, 1 MiB per entity, 64 MiB total). Regression tests measure real RSS |
| Host memory via events | Event data ≤ 16 KiB, at most 10 fires/s per plugin (burst 50). WebSocket send queues are capped at 16 MiB per client, and slower clients are disconnected |
| Host memory via registries | ≤ 16 identifiers per device, ≤ 64 devices and ≤ 8 created areas per plugin. Failed registrations and removed entities leave no orphan devices. Saves are debounced |
| Config-schema bombs | `config_schema` must be a flat, `$ref`-free subset (see the manifest section), checked at pack, install and load. Validation runs on a blocking thread with a 2 s budget, and a plugin that fails to load at boot doesn't stop the server |
| Log forging / flooding | 20 lines/s per plugin (burst 200, drops counted); control characters escaped |
| Stack overflow | wasm stack cap; guest shadow-stack overflow traps as OOB access |
| Crash | instance discarded, entities → `unavailable`, restart with exponential backoff; `Disabled` after N consecutive failures |
| A service that can't be reached at start-up | `init` returning an error (for example a cloud API that didn't answer) is not a crash: no crash is counted, the plugin shows as **Retrying** with the error, and it tries again with exponential backoff (up to 5 min) for as long as it keeps failing. It is never disabled for this. A trap or timeout inside `init` is still a crash |
| A plugin that can't work until its owner does something (signs in, enters a token) | `init` returns `Error::needs_setup(reason)` (an `invalid` error starting "not set up yet: "). The plugin shows as **Needs setup** with the reason, not as failing; it isn't logged as a failure, and it starts again when its settings are saved (or after an hour), not on a backoff. A plugin that can finish setup itself (a sign-in code it polls for) should instead start and report `needs_setup` or `needs_pairing` on its setup status entity ([plugin-setup.md](plugin-setup.md)); a running plugin whose key or password is refused later does the same, with `Error::setup_reason()` as the `error` attribute |
| Flooding | caps on entities (500), timers (and min interval), subscriptions, storage (per-key overhead charged), description strings, JSON size, state length, log length, HTTP bodies/headers; bounded mailboxes drop events for slow plugins |
| Event spoofing | core event types can't be fired via own domains; core namespaces, entity platforms and well-known integration domains (`tag`, `zha`, `mqtt`, …) are refused as plugin domains at pack, install and load; a domain belongs to one plugin, kept from install to uninstall, and official plugins' domains are reserved for them |
| SSRF | no redirects; public addresses only (one strict check shared with the package fetcher, enforced in the resolver at connect time), including embedded-IPv4 forms (NAT64, 6to4, IPv4-compatible); environment proxies ignored |
| Entity-id squatting | sensitive entities always get `<domain>.<last label>_<16 hex of sha256(plugin id)>_<name>`; if another integration holds that id, registration is refused with an owner-visible warning (never silently `_2`); codes reach only explicitly named entities |
| Tampered package | sha256 of every file pinned in manifest; zip-slip/symlink/bomb checks |
| Untrusted publisher | ed25519 signatures + scoped trust store, and Sigstore build provenance ([distribution.md](distribution.md)) |
| A wasmtime sandbox escape | opt-in on Linux: plugins run in a separate process with no files, no network, a seccomp allowlist and a memory cap, while the server keeps every check and secret ([process-isolation.md](process-isolation.md)) |

Guest stdout/stderr is captured (last 8 KiB) and appended to failure reasons,
so a Rust panic message shows up in the UI instead of just "unreachable".

All of this is exercised by `plugins/malicious-test` and
`crates/runewatt-plugin-host/tests/sandbox.rs`.

---

## LAN access (`runewatt:lan`)

Source: [`wit/lan/v0.1.0/`](../wit/lan/v0.1.0/), package `runewatt:lan@0.1.0`, world
`imports`. Implementation: `crates/runewatt-lan` (`LanSession`), shared by the server's
plugin host and the test harness, so both enforce the same rules.

Most home devices live on the LAN and speak plain HTTP (PowerView, Sonos), HTTPS with a
self-signed certificate (Hue, UniFi), raw TCP (JVC, ESPHome, MQTT) or TLS with client
certificates (Lutron). `runewatt:plugin/http` deliberately reaches only public HTTPS hosts,
so LAN access is a separate, opt-in extension:

- **Import-only and self-contained.** `world imports` holds the interfaces below and
  `runewatt:lan`'s own `types`; it adds no exports, so the handler surface is unchanged. It
  combines with any core version (`include runewatt:plugin/plugin@0.2.0;
  include runewatt:lan/imports@0.1.0;`), so the two version independently.
- **Opt-in per plugin.** The SDK compiles every plugin against that combined world, and
  wit-component drops imports a plugin never calls, so a cloud-only plugin has no
  `runewatt:lan` imports and loads on a host without the extension. A component that does import
  `runewatt:lan/*` must declare `"extensions": ["runewatt:lan@0.1.0"]`, or it is refused at
  load. Raw `wasi:sockets` stays unavailable either way.
- **Host-mediated.** The plugin never holds a socket. Every operation is a host call,
  checked against a `lan:*` grant and then against the [safety rules](#lan-safety).
- **Sync with explicit timeouts**, clamped by the host (≤ 15 s per I/O). Connections and
  listeners are resources: they close when the plugin drops them, traps or restarts.

| Interface | What it does |
|---|---|
| `http-local` | `fetch` over `http://` or `https://` with explicit TLS trust |
| `tcp` | `connection.connect` (plain or TLS), `read`/`write`/`close` |
| `discovery` | `browse-mdns(type)`, `search-ssdp(st)`; answers filtered to LAN addresses |
| `keystore` | host-held keys (ECDSA P-256, RSA-2048, Ed25519): generate, CSR, attach a device-issued certificate, use as a TLS client identity, Ed25519 `sign`. Private keys never enter guest memory |
| `wake` | Wake-on-LAN magic packet to a configured MAC |
| `listener` | a host-owned listening socket; the plugin gets only accepted LAN connections, as ordinary `tcp` connections |
| `advertise` | mDNS announcement of one of the plugin's own listeners; the host fills in hostname and address |

**TLS trust is data:** `public-roots | ca-pem(pem) | cert-sha256(hex) |
trust-on-first-use`, plus optional `server-name`, `verify-hostname` (Lutron bridges and TVs
present certificates that don't name their IP; chain and pin checks still apply) and
`client-identity` (a keystore entry). Pins are checked by the host before any request
bytes are sent, and survive restarts. A trust-on-first-use pin is permanent: a device that
later presents another certificate is refused (`denied`, "certificate changed"). For devices
that replace their self-signed certificate on their own (Google Cast does every few days), a
plugin may also ask for `lan:tls:repin:<target>` (v0.9.31): with it the host replaces the pin
for a matching host with the new certificate, logs `<target> presented a new certificate;
re-pinned <fingerprint>...` at info level and lets the connection go ahead. It changes nothing
for `public-roots`, `ca-pem` or `cert-sha256` trust, reaches no host the plugin's other grants
and the LAN rules don't already allow, and is rated review: a machine on the LAN that takes
over the device's address would be accepted in its place. Hosts before v0.9.31 cannot install
packages requesting it.

**Listeners and push.** A listener's port is chosen by the host (stable per plugin and
name, from 21070 up, so paired clients find it again). While a plugin has a listener, the
host delivers a `runewatt.lan_ready` event to its existing `on-event` export whenever a client
is waiting or an accepted connection has data, so servers can answer immediately
(timers can't go below one second, and a HomeKit pairing is six round trips).

### UDP (`runewatt:udp`)

Source: [`wit/udp/v0.1.0/`](../wit/udp/v0.1.0/), package `runewatt:udp@0.1.0`, world
`imports`. For devices that speak UDP: LIFX, WiZ, Govee, KNX, CoAP, Yeelight discovery. It is
a separate extension, declared as `"extensions": ["runewatt:udp@0.1.0"]`, so plugins that
don't use it don't depend on a host that has it. It is served by the same `LanSession`, so
it follows the [safety rules](#lan-safety) and shares runewatt:lan's new-targets budget,
`{discovered}` addresses and audit log.

`udp.open()` gives a `socket` the host bound on a port of its choosing; `udp.open-on(port)`
one on a fixed local port, for devices that always answer to a port of their own choosing
(Govee answers to 4002). `send-to(host, port, data)` sends one datagram, `broadcast(port,
data)` sends one to every device on the local segment (255.255.255.255, which routers don't
forward), `multicast(group, port, data)` sends one to an IPv4 multicast group with a TTL of
1, so it stays on the local segment, and `receive(max, timeout-ms)` returns the next datagram
the plugin may see. The host drops everything else. A socket receives:

- datagrams from an address it sent to, from any of its ports (some devices answer from
  another port than the one they listen on);
- for 10 seconds after a broadcast or multicast, datagrams from any LAN address. Each such
  sender (address and source port) becomes `{discovered}`, as discovery answers do, so a
  plugin granted `lan:udp:{discovered}:<port>` can then talk to it directly.

Unicast targets are never loopback, multicast, cloud metadata or this machine, as for TCP.
Multicast is a grant of its own, for one literal group and port, never mDNS's port 5353 (the
host's own `discover` covers mDNS). Fixed ports are 1024 or above, never SSDP's 1900 or mDNS's
5353. Limits per plugin: 4 open sockets, 600 datagrams sent a minute, 6 broadcasts and
multicasts a minute, 1472 bytes a datagram sent. IPv4 only for now, and a plugin can't join a
multicast group to hear what's sent to it. In Rust, `runewatt_plugin_sdk::udp::UdpSocket`
wraps it, with `collect` (everything within a window, for discovery) and `request` (send and
wait for that device's answer).

### Bluetooth (`runewatt:ble`)

Source: [`wit/ble/v0.1.0/`](../wit/ble/v0.1.0/), package `runewatt:ble@0.1.0`, world
`imports`. For Bluetooth LE devices near the host: BTHome sensors, thermometers, plugs, locks,
anything that advertises or offers GATT. Declared as `"extensions": ["runewatt:ble@0.1.0"]`,
and served by the same `LanSession` as runewatt:lan, so it has the same audit log and the
session's limits.

The host scans all the time, with one scan for every plugin. `ble.advertisements(max,
timeout-ms)` returns the advertisements heard since the last call, at most `max`, waiting up
to `timeout-ms` for the first when none are waiting. A plugin gets only the advertisements its
scan grants admit (a service UUID, a manufacturer's company id, or a name prefix), so it can't
see the phones, watches and headphones around the house. Each device it's given becomes
`{discovered}`.

`ble.connect(address, timeout-ms)` opens a GATT connection, a `peripheral` with `services`,
`read`, `write` (with or without response), `subscribe` and `notification(timeout-ms)`.
Service and characteristic UUIDs are 16-bit (`fff0`) or 128-bit. A plugin may connect only to
devices a `ble:connect` grant names: ones it was given (`{discovered}`), or the addresses the
user typed in a config field (`{config.<key>}`, one address or a list). Dropping the
`peripheral` disconnects. Limits per plugin: 2 connections at once, 600 Bluetooth operations a
minute, 512 bytes a write, 256 advertisements waiting (older ones are dropped). Every new
connection is logged as `BLUETOOTH CONNECT <address>`. In Rust,
`runewatt_plugin_sdk::ble` wraps it, with `Advertisement::service_data_for` and
`manufacturer_data_for` for parsing and `Peripheral::request` (write, then wait for the
device's answer on a notify characteristic).

The host needs Linux with BlueZ and a Bluetooth adapter; it talks to BlueZ over the system
D-Bus (in Docker, see [docker.md](docker.md#bluetooth)). Elsewhere every call returns
`unsupported`. The harness simulates devices with `FakeBle` and `FakePeripheral`.

### Serial ports (`runewatt:serial`)

Source: [`wit/serial/v0.1.0/`](../wit/serial/v0.1.0/), package `runewatt:serial@0.1.0`, world
`imports`. For devices on a serial port of the host: EnOcean and Insteon sticks, RS-485
adapters for Modbus RTU, smart meters read through an optical head, anything behind a USB
serial chip. Declared as `"extensions": ["runewatt:serial@0.1.0"]`, and served by the same
`LanSession` as runewatt:lan, so it has the same audit log and per-call time budget.

A plugin may use only the ports its grants name: `dev:serial:usb:<vid>:<pid>` admits any port
on a USB device with those vendor and product ids (four hex digits each, `0403:6001`), and
`dev:serial:{config.<key>}` the port the user entered in that config field (one path or a
list; a `/dev/serial/by-id` link and the tty it points at are the same port).
`serial.list-ports()` returns the plugged-in ports its grants admit, with their USB ids, serial
number and product name where the host knows them.

`port.open(device, settings)` opens one: `device` is a path (`/dev/ttyUSB0`, a by-id link,
`COM3`) or `usb:<vid>:<pid>` for the first port on such a device; `settings` are the baud rate
(50 to 4000000), data bits (5 to 8), parity, stop bits (1 or 2) and RTS/CTS flow control. The
`port` has `write`, `read(max, timeout-ms)` (what's waiting, or the first bytes within the
timeout; empty when nothing came), `set-signals(dtr, rts)` and `clear-input`. Dropping it
closes the port, and so does the plugin stopping.

One plugin has a port open at a time: another plugin opening it gets `conflict`, and so does a
port another program holds. The sticks Runewatt runs Zigbee2MQTT and Z-Wave JS on (Settings ›
Radios) are never handed out (`denied`). Limits per plugin: 4 ports at once, 4096 bytes a write
and a read; waits are cut to the per-call budget. Every port opened is logged as
`SERIAL OPEN <path> (USB <vid>:<pid>) at <settings>`. In Rust, `runewatt_plugin_sdk::serial`
wraps it: `SerialPort::open(device, Settings::baud(9600))`, `read` with a `Duration`, and
`read_exact` (exactly n bytes, or a `timeout` error).

On Linux the host finds ports and their USB ids in sysfs (no libudev), in `/dev` and in
`/host/dev` (in Docker, see [docker.md](docker.md#serial-ports)); on Windows it opens `COM`
ports, without USB ids. It refuses anything that isn't a serial port: files, terminals,
pseudo-terminals. The harness simulates ports with `FakeSerial` and `FakeSerialPort`
(`Harness::new(..).serial(&ports)`), which answer writes, take injected bytes and record what
was written and how each port was opened.

### LAN capabilities

| Capability | Grants | Risk shown |
|---|---|---|
| `lan:http:<target>` | `http-local.fetch` to `<target>` | review; high for wide CIDRs (shorter than /24, IPv6 /64) |
| `lan:tcp:<target>:<port>` | `tcp` connections to `<target>:<port>` | as above |
| `lan:discover:mdns:<type>` | browse one service type (`_hue._tcp.local.`) | low |
| `lan:discover:ssdp:<st>` | search one SSDP target | low |
| `lan:discover:hosts` | `runewatt:scan`: the hosts Runewatt's own scan matched to the plugin's `discovery` patterns (no argument) | low |
| `lan:tls:repin:<target>` | a trust-on-first-use pin for `<target>` follows a new certificate instead of refusing it (v0.9.31) | review; high for wide CIDRs |
| `lan:wol:{config.<key>}` | magic packets to the MAC in that config field (one MAC, or a list of them) | low |
| `lan:listen:<name>` | one host-owned listener | review |
| `lan:advertise:mdns:<type>` | announce the plugin's own listeners under one type | review |
| `lan:udp:<target>:<port>` | `runewatt:udp` datagrams to `<target>:<port>`, and its answers | review; high for wide CIDRs |
| `lan:udp-broadcast:<port>` | `runewatt:udp` broadcasts to `<port>` on the local segment, and answers for 10 s | low |
| `lan:udp-multicast:<group>:<port>` | `runewatt:udp` datagrams to one IPv4 multicast group (a literal) at `<port>`, TTL 1, and answers for 10 s | low |
| `lan:udp-bind:<port>` | a `runewatt:udp` socket on that fixed local port (1024 or above) | low |
| `ble:scan:service:<uuid>` | `runewatt:ble` advertisements that list or carry data for that service (`fcd2`, or 128-bit) | low |
| `ble:scan:manufacturer:<company>` | advertisements with manufacturer data from that company id (`0x0969` or `2409`) | low |
| `ble:scan:name:<prefix>` | advertisements whose device name starts with `<prefix>` (1 to 32 characters) | low |
| `ble:connect:{discovered}` | GATT connections to the devices its scan grants found | review |
| `ble:connect:{config.<key>}` | GATT connections to the addresses the user typed in that config field | review |
| `dev:serial:usb:<vid>:<pid>` | `runewatt:serial` access to the ports of USB devices with those ids (4 hex digits each, `10c4:ea60`) | review |
| `dev:serial:{config.<key>}` | `runewatt:serial` access to the port (or ports) the user entered in that config field | review |

`<target>` is `{config.<key>}` (the host, or list of hosts, the user typed into that config
field), `{config.<key>.<field>}` (that field of each entry in a list of objects; v0.9.44),
`{discovered}` (addresses this plugin's own discovery calls returned) or a CIDR.
`<port>` is a number, `{config.<key>}` or `{discovered}`, meaning only the port a discovery
answer advertised for that same address (HomeKit accessories and Matter devices pick their
own ports). A `{discovered}` port requires a `{discovered}` target, so one device's
advertisement can't be used to open arbitrary ports on another. A `{config.<key>}` the user
left empty takes the default from the plugin's config schema, so `lan:tcp:{config.host}:{config.port}`
with `"port": {"default": 554}` grants port 554 until the user changes it.

For a single address field containing `host[:port]`, use
`lan:tcp:{config.host}:{endpoint.host.443}`. It grants the port in that address, or 443
when omitted. The target and endpoint must name the same field. Lists keep each host
bound to its own port; an entry cannot borrow another entry's port. Hostnames, IPv4,
bare IPv6 and bracketed IPv6 with a port are accepted; URLs, paths and credentials are not.
This syntax also works for `lan:udp` and does not change the host's LAN safety checks.

The same grants cover a camera's video: when the core connects to a camera on a plugin's behalf
(docs/cameras.md), it checks the address with these rules first.

### LAN safety

For installation, pairing and connection tests in the standard plugin panel, see the
[shared setup contract](plugin-setup.md). Its declared actions use the same approved grants.

Plugin code is untrusted, and the LAN is where that matters most. These rules apply on
every call, on top of the grants (`crates/runewatt-lan/src/policy.rs`,
`LanSession::check_lan_target`). `crates/runewatt-plugin-harness/tests/plugins/lan_safety.rs`
attacks each one with the `sandbox-probe` fixture.

| Rule | Stops |
|---|---|
| Targets must be private / link-local / ULA addresses or `.local`/`.lan`/`.home.arpa`/single-label names (plus operator-declared `--lan-extra-host`) | using LAN grants to reach the internet |
| The host resolves names; **every** answer must pass; the connection goes to that exact IP | DNS rebinding (`printer.local` → 8.8.8.8 or 127.0.0.1) |
| Never: loopback, unspecified, multicast/broadcast | reaching Runewatt's own API and other services on the host |
| Never: cloud metadata (`169.254.169.254`, `169.254.170.2`, `fd00:ec2::254`) | stealing cloud credentials on a cloud VM |
| This machine's own addresses only through `{config.*}` (typed by the user, for a media server on the same machine; v0.8.16), never via CIDR or `{discovered}`; loopback never | reaching Runewatt's own API and other services on the host via its LAN IP |
| Default gateway only through `{config.*}` (typed by the user), never via CIDR or `{discovered}` | attacking the router admin page |
| Discovery returns only LAN addresses, only for the declared type | using mDNS/SSDP to map the network |
| ≤ 8 open sockets, ≤ 30 connects/min, ≤ 32 *new* targets/hour, ≤ 6 discovery calls/min, ≤ 300 LAN HTTP/min, ≤ 4 WoL/min | scanning, socket floods |
| Trust-on-first-use and `cert-sha256` pins enforced by the host, persisted, removed with the plugin; at most 1024 first-use pins per plugin, never evicted: past that a new, unpinned target is refused with a log line. Only a `lan:tls:repin` grant for the host moves a first-use pin, logged at info level | a swapped device or man in the middle |
| Every new (kind, address, port) audited and logged | silent lateral movement |
| Listeners: host-chosen ports, LAN clients only (no loopback, public or metadata peers), ≤ 4 listeners, ≤ 16 inbound connections, ≤ 120 accepts/min, new clients audited | a backdoor to the internet or to local programs |
| Announcements: only the plugin's own listener ports, only declared types, host-filled addresses, bounded TXT, ≤ 4 records, ≤ 20 updates/min; closing a listener withdraws them | spoofing other devices or services, mDNS floods |
| UDP: answers only from addresses and ports the socket sent to, or from LAN addresses for 10 s after a broadcast; ≤ 4 sockets, ≤ 600 datagrams/min, ≤ 6 broadcasts/min, ≤ 1472 bytes | spoofed datagrams, amplification, floods |
| Bluetooth: only the advertisements the scan grants admit; connections only to devices found that way or typed by the user; ≤ 2 connections, ≤ 600 operations/min, ≤ 512 bytes a write | tracking the household's phones and watches, pairing with devices nobody chose |
| Serial: only the ports the grants name (USB ids, or the path the user typed), never files or terminals; one plugin per port; Runewatt's Zigbee and Z-Wave sticks refused; ≤ 4 ports, ≤ 4096 bytes a read or write; every open audited | reading other devices' traffic, taking the radio sticks from under Zigbee2MQTT and Z-Wave JS, opening arbitrary files through a config default |
| Keystore: ≤ 16 keys per plugin, kept under the host-reserved storage prefix (the plugin's `storage` calls can't read it); `set-certificate` refuses a certificate for a different key | key exfiltration, confused pairings |

Server settings: `--lan-advertise-ip` (the address put in announcements when Runewatt can't
see its own, e.g. on a Docker bridge), `--lan-extra-host` (extra names/IPs to treat as
LAN) and `--lan-agent` (reach the LAN through a separate LAN agent). Running Runewatt without host networking, on a macvlan/IoT VLAN, or with a separate LAN
agent is covered in [lan-deployment.md](lan-deployment.md).

### Gaps and open questions

| Gap | Examples | Direction |
|---|---|---|
| Long-lived streams | Hue SSE, Lutron LEAP, UniFi websocket, ESPHome, MQTT | drain `read(…, 0)` on a fast timer today; reads that wait in the async draft (`runewatt:lan@0.2.0-draft`, above) |
| Inbound HTTP callbacks | Sonos UPnP GENA, webhooks | possible on `listener` today; a host-side HTTP router with per-path grants would be lighter |
| Internet-reachable endpoints | Alexa Smart Home skill, SmartThings webhooks | not `listener` (LAN-only by design): a host-managed relay with its own consent |
| Joining multicast groups, IPv6 | WS-Discovery listeners, CoAP observe, Matter | `runewatt:udp` sends unicast, broadcast and multicast over IPv4 today, but can't join a group to hear what's sent to it |
| Shared brokers | several plugins on one MQTT broker | host `runewatt:mqtt` with subscriptions as events |
| Secrets | OAuth refresh tokens (keys are in `keystore`) | a host secret store for tokens |
| USB beyond serial | HID devices, USB-only gadgets | `runewatt:serial` covers serial ports (USB serial adapters included); other USB classes have no capability |
| Bluetooth beyond Linux, pairing | BLE on macOS and Windows hosts, devices that need bonding | `runewatt:ble` works through BlueZ only, and doesn't pair; ESPHome Bluetooth proxies cover the rest |
| IPv6 link-local | native Matter/Thread | `fe80::/10` with interface scoping |

Open questions: should `{discovered}` expire or need the user's confirmation; how does a
user re-pin after replacing a bridge (TOFU in the consent sheet); and should vendor pairing
credentials (Lutron's LAP certificate) ship signed inside the package rather than in plugin
code? [standards.md](standards.md) maps which ecosystems each gap blocks, and
[integrations.md](integrations.md) records how each integration uses the extension.

---

## Complete inventories (`runewatt:inventory`)

Source: [`wit/inventory/v0.1.0/`](../wit/inventory/v0.1.0/), package
`runewatt:inventory@0.1.0`, world `imports`. Declare it in `extensions`; it needs no additional
capability. Hosts before 0.7.21 cannot install packages requiring it.

After a **complete successful** inventory refresh, register all current entities and call
`runewatt_plugin_sdk::inventory::reconcile(&keep)` with their returned entity IDs. Include
connection diagnostics, known offline devices and any other entities to retain. The host
removes the calling plugin's other registry entries, including entries from older packages
or previous server sessions. Never call after a partial or failed fetch. An empty list
explicitly removes all the plugin's entities.

Every retained ID must have been registered by the current instance. Duplicate, unknown or
foreign IDs, and lists over 4096 entries, fail before any removal. Retained registry entries
keep their user names, IDs, disabled flags and other customizations. Removal clears states,
service ownership and cached native values; only orphan devices are removed. Other plugins'
entities and shared devices remain. The operation is also supported by the process worker
and the deterministic harness. Plugins must serialize refresh/registration with reconciliation.

## Media for speakers (`runewatt:media-relay`)

Source: [`wit/media-relay/v0.1.0/`](../wit/media-relay/v0.1.0/), package
`runewatt:media-relay@0.1.0`, world `imports`. Declare it in `extensions` and check
`host_info::has_feature("media-relay")`; it needs no additional capability. Hosts before 0.9.68
cannot install packages requiring it.

A plugin whose media addresses carry credentials (a music server's stream address with its
sign-in in the query) must never hand them to a speaker. `media_relay::publish(&source, ttl,
suffix)` returns `{base}/api/media_relay/<token>.<suffix>` instead, where `base` is the address
players fetch from (Settings › General, as for spoken messages) and the token is 128 random
bits, the only credential (the route needs no sign-in). The source is an `http://` or
`https://` address without a login, plus at most 8 `Authorization`, `Cookie` or `X-API-Key`
headers, reached through the plugin's `lan:http` grants (`local`) or its `network:http`
allowlist; both are checked when publishing and again on every fetch. `ttl` is 1 to 86400
seconds; `suffix` is 1 to 8 lowercase letters or digits.

The server passes the player's `Range` on, follows no redirects, and serves only `audio/*` and
`image/*` answers (not SVG or playlists), with only their `Content-Type`, `Content-Length`,
`Content-Range` and `Accept-Ranges`. The source's address and headers never reach a log or an
error. A plugin holds at most 64 addresses (publishing another drops its oldest) and 8 streams
at once; `media_relay::revoke(&address)` stops one, and all of them stop, streams in progress
included, when the plugin stops, is reconfigured or is removed. The harness records each
publish in `host().relay` and each revoke in `host().relay_revoked`.

## Hosts Runewatt's scan matched (`runewatt:scan`)

Source: [`wit/scan/v0.1.0/`](../wit/scan/v0.1.0/), package `runewatt:scan@0.1.0`, world
`imports`. Some devices answer no search a plugin can send, yet the server's own network scan
knows them by name or maker (the [`discovery.host`](#discovery) patterns). This extension
hands a plugin what that scan matched to **its own** manifest's `discovery` patterns, so it can
reach those devices without the user typing in an address. Hosts before v0.9.28 cannot
install packages requiring it.

```jsonc
"extensions": ["runewatt:lan@0.1.0", "runewatt:scan@0.1.0"],
"capabilities": [
  { "capability": "lan:discover:hosts", "reason": "Finds the TVs Runewatt's own scan recognized." },
  { "capability": "lan:http:{discovered}", "reason": "Asks each one whether it's a TV." }
]
```

`runewatt_plugin_sdk::scan::matched_hosts()` returns at most 32 entries, each with the
`address` and, when known, the `name` the device announced, its `hostname`, the `maker` of its
network card and its `model`, plus `via`: `host` for a `discovery.host` pattern, `mdns` for one
of the manifest's mDNS service types. The list comes from the server's most recent scan (about
45 seconds after start, then every half hour), so a call sends nothing and spends no discovery
budget; it is empty until the first scan finishes. Only private LAN addresses are returned,
never another plugin's matches, and only patterns from the installed package's own manifest
count.

`lan:discover:hosts` takes no argument and is rated low: the plugin learns only the devices
its published patterns describe, which anyone could find by reading the catalog. Without the
grant the call fails. Each address returned joins `{discovered}`, like an mDNS or SSDP answer,
so the plugin's `lan:*:{discovered}` grants reach it; a match is a hint, not proof, and the
plugin should confirm the device before adding it. The process worker and the deterministic
harness (`HostState::scan_matches`) both support it.

## Backup storage (`runewatt:backup`)

Source: [`wit/backup/v0.1.0/`](../wit/backup/v0.1.0/), package `runewatt:backup@0.1.0`, world
`imports`. For plugins that keep Runewatt's [off-site backup copies](backups.md#off-site-copies)
somewhere the server has no built-in kind for: Dropbox, Google Drive, OneDrive, an SFTP server.
Declared as `"extensions": ["runewatt:backup@0.1.0"]`, with the `backups:store` capability
(shown as **Keep copies of your backups**).

The server asks through the plugin's own `on-service-call` handler, in the reserved domain
`runewatt_backup`: a plugin can't register services there, and nothing else can call them. Each
call is one short step, so a backup of any size goes up and comes back in parts, and no step
needs more than one request to the storage service:

| step (`service`) | data | answer |
|---|---|---|
| `list` | `{}` | `{"names": [...]}` |
| `put_start` | `{name, size}` | `{"part_size", "upload"?}` |
| `put_part` | `{name, size, transfer, offset, len, upload?}` | `{"upload"?}` |
| `put_finish` | `{name, size, upload?}` | `{}` |
| `get_start` | `{name}` | `{"size", "part_size", "download"?}` |
| `get_part` | `{name, size, transfer, offset, len, download?}` | `{"download"?}` |
| `delete` | `{name}` | `{}` |

`part_size` is the plugin's choice, 64 KiB to 1 MiB (the largest request body a plugin may
send): what its service takes in one request, such as a multiple of 256 KiB for Google Drive.
`upload` and `download` are the plugin's own state between steps, such as an upload session's
address, at most 4 KiB of JSON, handed back on the next step. During `put_part` the plugin reads
the part with `transfer.read(transfer, offset, len)` and sends it; during `get_part` it fetches
the part and hands all of it over with `transfer.write(transfer, offset, data)`, in order.
A transfer id is good only during the step that names it. Names are Runewatt's backup file
names (`runewatt-<yyyymmdd-hhmmss>.rwbackup`); `list` may return other files, which are ignored. Each
step has the whole call budget (30 seconds), not a service call's deadline.

Backups are encrypted before they reach the plugin, and the backup key never does, so the
plugin and the storage behind it hold files they can't open.

A plugin with the grant is offered under **Settings › Backups › Copy each backup to** (the
setting's value is `plugin:<id>`). The server drives it from `offsite.rs` through
`plugins/backup_store.rs`, which opens a fresh transfer id for each part and checks every answer
(the part size, the state, that a `get_part` handed over exactly the part asked for) and that
`list` names only backups. `plugins/backup-fixture` keeps backups in memory, for the tests.

In Rust, `runewatt_plugin_sdk::backup` reads a step with `Step::from_call(&call)` (`None` when
the call isn't one), moves a part with `Transfer::read` and `Transfer::write`, and builds the
answers with `listed`, `put_started`, `get_started`, `next` and `done`. The harness drives a
plugin through the steps the way the server does: `h.backup_put(name, &bytes)`,
`h.backup_get(name)`, `h.backup_list()` and `h.backup_delete(name)`, which fail when the
plugin answers out of turn, hands over the wrong number of bytes or keeps too much state.

---

## Bundled integrations

Official Docker images and native archives include a local catalog of first-party integrations
and theme packs. Use **Plugins → Browse → Review permissions → Install**; no catalog address,
network download, or GitHub account is needed for these packages. Installation and permission
approval remain explicit. Upgrading the server refreshes the available bundle, without replacing
installed plugin configuration or automatically granting new permissions.

`plugins/release-plugins.json` is the explicit release list. `plugins/release.py` builds only those
integrations, packs and verifies their signatures, and produces `index.json` with relative local
package paths. Development examples, contract fixtures, attack fixtures and the entries
listed under `withheld` are excluded. The same admission rules filter the online catalog,
even when it is republished from an older release archive. Withdrawing an entry does not
uninstall it or remove its saved settings; legacy ID aliases and trust scopes remain.
See the [catalog audit](catalog-audit.md) for current exclusions and their requirements.
The build's signing secret is temporary and never shipped. Its public key is scoped to the exact
bundled plugin IDs and travels with the release; the server registers it in the config trust store.
Prior release keys remain there so installed packages continue to verify after upgrades.
This is trust from the application distribution, not an independent publisher attestation.

## Package format (`.rwp`)

A zip archive:

```text
runewatt-plugin.json        manifest (pins sha256 of every other file)
plugin.wasm               the component (path set by "entry")
assets/icon.svg           optional icon, UI assets
translations/<lang>.json  optional translations (docs/localization.md)
signatures/<key-id>.json  zero or more detached signatures (not part of the digest)
```

### Manifest

```jsonc
{
  "manifest_version": 1,
  "id": "io.github.alice.virtual_thermostat",   // reverse-DNS, lowercase
  "name": "Virtual Thermostat",
  "version": "0.1.0",                            // semver
  "api": "0.2.0",                                // runewatt:plugin version built against
  "extensions": ["runewatt:lan@0.1.0"],            // optional: only if it imports runewatt:lan
                                                 // (or runewatt:locale@0.1.0, docs/localization.md)
  "description": "…", "authors": ["…"], "license": "MIT-0",
  "homepage": "https://…", "repository": "https://github.com/…", "keywords": ["climate"],
  "entry": "plugin.wasm",
  "domains": ["virtual_thermostat"],             // services/events namespace
  "entity_domains": ["climate", "sensor"],       // entity types it creates (consented)
  "capabilities": [
    { "capability": "events:subscribe:state_changed",
      "reason": "Be told when the outdoor sensor you pick changes." },
    { "capability": "entities:read:sensor.*",
      "reason": "Read that sensor (state changes are only delivered for readable entities)." }
  ],
  "network": { "allow": ["api.weather.gov", "*.example.com"], "allow_insecure_http": false },
  "limits": { "memory_mb": 16, "storage_kb": 64 },
  "config_schema": { "type": "object", "properties": { … } },   // JSON Schema → config UI
  "icon": "assets/icon.svg",
  "translations": { "en": "translations/en.json", "fr": "translations/fr.json" },  // docs/localization.md
  "files": { "plugin.wasm": "sha256:…", "assets/icon.svg": "sha256:…" }   // filled by `rwp pack`
}
```

`config_schema` is a **flat** JSON-Schema subset, the shape the settings form renders:
`{"type":"object","properties":{"<name>":{"type":"string|number|integer|boolean|array",…}},
"required":[…],"additionalProperties":false}`. Rules:
- no `$ref`, `$defs`, `allOf`/`anyOf`/`oneOf`/`not`, `if`/`then`/`else` or nested objects;
- arrays of primitives, or (v0.9.44) of flat objects: `items` with `type: object`, 1 to 24
  primitive `properties` (more than 16 need manifest format 1.6), an optional `required` naming some of them, and
  `additionalProperties`; the form shows one entry per item with Add and Remove (a list of
  devices, each with its own address and login). Titles inside `items` aren't translated, so
  write them in plain English. A field with an `enum` may carry `"x-enum-labels"`, the text
  shown for each value (`{"garage": "Garage door"}`; manifest format 1.6): settings get theirs
  from the translation files instead, which don't reach entry fields;
- `"deprecated": true` marks a setting kept only so settings saved by an older version still
  validate: the form hides it unless it holds a value, and saves it back unchanged;
- caps: 16 KiB, depth 8, 1024 nodes, 64 settings, 24 fields in each entry of a list (16 before
  manifest format 1.6);
- `pattern` (≤ 256 chars) must compile with the linear-time `regex` engine within a 1 MiB
  automaton budget, so lookaround and backreferences are refused;
- `format` must be one of `entity-id`, `area-id`, `device-id`, `service`, `password`, `color`,
  `multiline`, `date`, `time`, `date-time`, `duration`, `email`, `hostname`, `ipv4`, `ipv6`,
  `uri`, `uuid` (not `regex`).

**The form follows the schema.** Settings appear in the order `properties` lists them, so put
what a person enters first (account, address) before passwords and tokens, and tuning last.
Give each a `title` in plain words ("Poll every (seconds)"); an untitled one is labeled from its
key. Optional numbers that tune how often or how long (`poll_seconds`, `timeout_ms`: a key with
`poll`, `refresh`, `interval`, `timeout`, `retry` or a unit suffix, and a `default`) go under a
collapsed **Advanced** group; `"x-advanced": true` puts any optional setting there and `false`
keeps one out. Older servers refuse `x-advanced`, so official plugins rely on the rule.

**Secrets are write-only.** A setting is a secret if it's `format: password`, or its `items`
are, or its name has `password`, `passwd`, `secret`, `token`, `key` or `credential` in it
(`encryption_keys`, `bindkeys`). The server never sends a secret back, admins included: it says
only whether each is set. A save that leaves one out keeps the stored value, so a list of keys
is changed by typing all of it again. In a list of objects, each entry's secret fields are
hidden the same way and reported per entry (`config_secrets.<key>` is then an array of
`{"<field>": true|false}`). An entry saved with a secret left empty keeps the stored one only
from the stored entry that matches it in every non-secret field the items' `required` lists,
so a password never follows an entry to a new address or user.

Recursive schemas made general validators allocate without bound (v0.2 gate finding N1), and
backtracking patterns cost seconds of CPU per validation (v0.2-rerun L-A). With these rules the
worst schema the subset allows validates a 64 KiB config in about 33 ms (debug build), so the
2 s timeout is only a backstop.

Text in other languages goes in the `translations` files, and any string can point into the
server's already-translated common dictionary (`"title": "@common.config.password"`): see
[localization.md](localization.md).

Validation is strict (`deny_unknown_fields`): reserved domains are refused,
every capability must parse and have a reason, `network.allow` requires
`network:http` (and vice versa), host patterns can't contain schemes/ports.

### Discovery

`discovery` says what the plugin's devices look like when they announce themselves, so the
server can tell someone "this plugin is for something on your network" before anything is
installed. It is data, never code: the server does the listening itself and compares what it
heard with these patterns, taken from the catalog it already has. No plugin runs and nothing
is sent anywhere, so nothing needs consent.

```jsonc
"discovery": {
  "mdns": ["_hue._tcp.local.", { "type": "_hap._tcp.local.", "name": "ecobee*" }],
  "ssdp": [{ "st": "urn:schemas-upnp-org:device:ZonePlayer:1" },
           { "st": "upnp:rootdevice", "manufacturer": "Signify*", "model": "*bridge*" }],
  "usb":  [{ "vid": "10c4", "pid": "ea60", "description": "*zigbee*" }],
  "ble":  [{ "service_uuid": "fcd2" }, { "manufacturer_id": 2409, "name": "WoHand*" }],
  "mqtt": ["tasmota/discovery/+/config"],
  "host": [{ "hostname": "Miele-*" }, { "maker": "JVC KENWOOD*" }],
  "http": [{ "port": 9123, "path": "/elgato/accessory-info", "key": "productName", "value": "Elgato*" }]
}
```

- **mdns:** a service type, optionally with a pattern for the instance name.
- **ssdp:** a search target (`ST`). It can also have patterns for the device description's
  `manufacturer` and `modelName` (`model`), and for the answer's `SERVER` header (`server`).
  `ssdp:all` is refused. An answer whose `ST` is the target followed by `:` and a number also
  matches, since some services append their minor version (Redfish answers a search for
  `urn:dmtf-org:service:redfish-rest:1` with `urn:dmtf-org:service:redfish-rest:1:21`).
- **usb:** the vendor id, plus optionally the product id (4 hex digits each), and a pattern for
  the product or manufacturer string. The string pattern is for ids shared by many sticks, such
  as USB serial chips.
- **ble:** a service UUID, a company id from the manufacturer data, and/or a pattern for the
  local name. Each entry needs at least one of the three.
- **probe** (v0.6.4): for devices that answer only a protocol of their own, the names of
  probes the server has built in: `lifx`, `wiz`, `yeelight`, `govee`, `tuya`, `onvif`, `knx`,
  `bacnet`, (v0.6.15) `tasmota`, (v0.6.24) `consoles`, (v0.6.26) `broadlink`, (v0.6.33) `kasa`, (v0.6.61) `jellyfin` and (v0.8.124) `twinkly`. The server owns each packet; a catalog never supplies bytes to send. A server
  skips probe names it doesn't know yet, so new probes can be added without breaking older
  servers. Any other name fails the manifest check.
- **mqtt** (v0.6.12): MQTT topic filters for devices that announce themselves to a broker
  with a retained message, such as Tasmota's `tasmota/discovery/<mac>/config`. They are matched
  against the messages Runewatt's built-in broker keeps, so only devices pointed at that broker
  are found. MQTT rules apply here, not the glob rules: `+` matches one level and `#` the
  rest, matching is case-sensitive, and the first level must be plain text (not a wildcard or
  `$SYS`). Servers before v0.6.12 refuse manifests that have this field.
- **host** (v0.8.14): for devices that announce nothing, patterns for what the network scan
  learned about a host: its name on the network (`hostname`, from mDNS or DNS, without
  `.local`), the maker of its network card from its MAC address (`maker`), and its model as it
  said it (`model`). Each entry needs at least one; all it gives have to match. This machine
  and hosts on container or VPN interfaces never match. A plugin can read the hosts its own
  patterns matched through [`runewatt:scan`](#hosts-runewatts-scan-matched-runewattscan).
- **http** (v0.8.124): for devices with a web API of their own that announce nothing, or not
  always: a `GET` over plain http to a `port` and `path` (letters, digits, `/-._~`, no query),
  and a `key` (letters, digits, `_` or `-`) the JSON object answered has at its top level. With
  `value`, a pattern, the key's text has to match it too. At most 4 entries.
- **generic** (v0.8.110): `true` for a plugin whose patterns match many makers' devices, which it
  reaches through a protocol they share, as HomeKit and ONVIF do. Where a plugin without the flag
  matches a device at the same address, that plugin is the one suggested for it (see "One plugin
  per device" below). It isn't a pattern: a block with only the flag describes nothing. Servers
  from v0.8.14 skip it until they know it; servers from v0.6.0 to v0.8.13 refuse it, as they do
  any field they don't know.

Patterns are case-insensitive, with `*` as the only wildcard, and a bare `*` is refused. Each
kind takes at most 16 entries. Theme packs can't have a `discovery` section. The catalog
carries the block in each version (`IndexVersion.discovery`, filled in when `rwp` builds the
catalog). A server ignores a block it can't read or won't accept instead of rejecting the
catalog. Since v0.8.14 a server also skips the kinds of pattern it doesn't know in a
manifest, as it does probe names, so a plugin can add a new kind and still install on it;
servers from v0.6.0 to v0.8.13 refuse a manifest with a kind they don't know. Servers older
than v0.6.0 refuse manifests that have the field.

**What the server does with them (v0.6.1).** About 45 seconds after start, and then every half
hour, the server takes the patterns from each catalog plugin's newest release and:

- browses each mDNS service type they name for 3 seconds, at most 48 types;
- sends an SSDP search per target, waiting 2 seconds, at most 16 targets. Since v0.6.10 each
  search is sent three times, 250 ms apart, from every IPv4 interface rather than only the one
  the default route picks, so one lost datagram or a second network doesn't hide a device; an
  answer heard more than once counts once. For patterns about
  `manufacturer` or `model` it then fetches the device description from the answer's
  `LOCATION`. It does this only over plain http, only from the address that answered,
  without following redirects, and reads at most 64 KiB;
- lists the USB serial devices plugged in;
- reads Bluetooth advertisements. While a Bluetooth plugin has the shared scanner running, it
  reads what that hears; otherwise (since v0.6.5) it scans for 8 seconds on its own D-Bus
  connection and stops. BlueZ keeps a discovery session per client, so this doesn't touch the
  plugins' scanner, which once started scans until Runewatt stops. Before v0.6.5 Bluetooth
  patterns matched only while a Bluetooth plugin was running;
- reads the retained messages on the built-in MQTT broker under the `mqtt` filters (v0.6.12),
  at most 256, each at most 16 KiB, leaving out topics reserved for Runewatt's own radio
  programs. The device's name comes from the JSON payload: Tasmota's `dn` or `hn`, or Home
  Assistant discovery's `device.name` or `name`, else the topic level a `+` matched; its
  address from `ip` when that is an IP address;
- runs each probe named (v0.6.4), waiting 2 seconds for answers. LIFX gets a `GetService`
  broadcast, WiZ a `registration` broadcast, Yeelight a `wifi_bulb` search on
  239.255.255.250:1982, Govee a `scan` on 239.255.255.250:4001, ONVIF cameras a WS-Discovery
  `Probe`, KNX a KNXnet/IP `SEARCH_REQUEST`, BACnet a global `Who-Is`, and (v0.6.24) game
  consoles PlayStation, Xbox and Steam discovery requests on 987, 9302, 5050 and 27036, and
  (v0.6.26) Broadlink the hello its app broadcasts to UDP 80, keeping only the RM IR blasters
  among the Broadlink devices that answer, and (v0.6.33) TP-Link Kasa and Tapo a scrambled
  `get_sysinfo` broadcast to UDP 9999 and the 16-byte discovery query to UDP 20002, and
  (v0.8.124) Twinkly lights `\x01discover` broadcast to UDP 5555, which each answers with its
  name. For Tuya it only
  listens for 6 seconds on ports 6666 and 6667, where devices announce themselves, and reads
  just the start of each frame, so nothing is decrypted. Only a name and an address are taken
  from an answer. Govee, Tuya and BACnet need a fixed local port (4002, 6666/6667, 47808), so
  those probes are skipped while a plugin that names them is installed: that plugin needs the
  port and finds those devices itself;
- for the `tasmota` probe (v0.6.15), asks hosts for `GET /cm?cmnd=Status%200` over plain http,
  without redirects, 32 at a time, each given 1.5 seconds. Tasmota answers nothing broadcast,
  so the hosts are the ones in this machine's neighbor (ARP) table, which Linux keeps in
  /proc/net/arp (none elsewhere), and, when someone asks for a scan (`runewatt/plugins/discover`,
  **Look again**), every other address on the private IPv4 networks the machine is on, at most
  the 254 around each of its addresses, leaving out container and VPN interfaces (at most 512
  hosts in all). Only a JSON answer of Tasmota's shape counts: its name (`DeviceName`, the first
  `FriendlyName`, or the host name) and the broker it uses now (`StatusMQT`). A device with a web
  password answers only that it needs one, and is listed as Tasmota. Firmware that answers alike
  but isn't Tasmota (OpenBeken) is listed with its page but can't be set up. In Docker, this
  needs host networking, as the other probes do;
- for `http` patterns (v0.8.124), asks each host in the neighbor table, after the `tasmota`
  pass so a sweep has filled it, for each port and path named, at most 8 of them in all, once
  per scan: `GET` over plain http, without redirects, 32 hosts at a time, each request given
  1.5 seconds. Only private and link-local addresses are asked. Only a `200` answer of at most
  16 KiB that is a JSON object counts. The device is listed `via` `http`, by the text at the
  pattern's key (else the plugin's name), at its address.

Broadcast probes go to 255.255.255.255 and, since v0.8.13, to the broadcast address of every
private network the machine is on (not container or VPN interfaces), since the OS sends the
first out one interface of its choosing. The `consoles` and `kasa` probes also ask each host
in the neighbor table directly.

**Hosts (v0.8.14).** `host` patterns are matched against the hosts of the last network scan
(`runewatt/plugins/scan_network`, the Network tab), which the server also runs on its own
with the first discovery scan and every fourth hour after. A host matched this way is listed
as found `via` `host`, by the name it calls itself, else its host name, model or address.
Since v0.8.124 the `mdns` patterns are matched against those hosts too, against the services
the network scan heard from each: it browses every service type that answers, for longer, so
a device the discovery scan's own browse missed is still found (listed `via` `mdns`, by the
service's instance name).

**Installed plugins no catalog lists (v0.8.124).** A plugin installed from a file, or taken out
of the catalogs after it was installed, brings the patterns of its own installed manifest, so
its devices are still found. Patterns come only from catalogs otherwise: a plugin a catalog
withholds is never suggested for a device.

A device heard more than one way (mDNS and SSDP, say) is listed once per plugin, by its
address, with the SSDP description's name when there is one (since v0.6.10). A device that
announces itself on the broker and answers the `tasmota` probe is listed as heard over MQTT: it
already uses the broker (v0.6.15).

**One plugin per device (v0.8.114).** `runewatt/plugins/discovered` suggests one plugin for a
device, by its address. A plugin that isn't installed isn't suggested for a device that an
installed plugin found, unless the installed one is `generic` and it isn't: a plugin made for
the device is still worth knowing about when only the HomeKit controller has it. A `generic`
plugin isn't suggested for a device that a plugin without the flag found, installed or not. A
plugin left with no devices is left out, an installed plugin's entry is kept whole (its card
lists what it found), and devices without an address are left alone. The Network tab lists the
same plugins for each host.

**The network map.** The Network tab's Map view draws the last scan's hosts and joins them, by MAC
address, with what plugins say. A device with a `mac` connection puts its host in the device's
area, and devices registered `via` it that have no MAC address of their own are drawn behind it. A
router plugin says what connects through what in its entities' attributes, as UniFi Network does:
each switch, access point and router has an entity with `device_id`, `mac_address`, `site_id`,
`model` and `ip_address`, and each client a tracker with `mac`, `uplink_device_id` (one of those
`device_id`s) and `connection_type` (`WIRED` or `WIRELESS`). What nothing reports is drawn as not
known.

**Device pages and setup (v0.6.15).** A found device can carry `page`, its own web page: the
`tasmota` probe's devices, devices announced over MQTT with an `ip`, and mDNS devices
advertising `_http._tcp` (at its port) or `_shelly._tcp`. A Tasmota device found by the probe
also carries `setup` (`kind` `tasmota`, the `broker` it uses now, and `locked` when it has a web
password). `runewatt/plugins/setup_device` with its `address` (and `web_password`, user
`admin`, when it has one) points it at the built-in broker: one `GET /cm` with
`Backlog SetOption3 1; SetOption19 0; MqttUser …; MqttPassword …; MqttPort …; MqttHost …`, the
host being this machine's address on the way to the device, and the port, user name and
password the broker's (Settings › Local network › MQTT broker). The device restarts and
announces itself with Tasmota's own discovery. Only an address the last scan found with
`setup` is accepted, and only while the broker is listening; the web password is used for that
request and not kept. A wrong or missing web password answers `needs_password`. Afterward the
device is marked `set_up` until the next scan. It needs plugin management rights.

`runewatt/plugins/discovered` returns the last scan's results: for each plugin, its devices with
how each was heard, its name as the device gave it, and its address. `runewatt/plugins/discover`
scans now, at most once a minute, and returns the same. Both need plugin management rights.
The **Suggest plugins for your devices** setting (Settings › Network › Finding devices) turns
scanning off and forgets what was found.

**In the web app (v0.6.2).** Plugins › Browse has a **Found on your network** section listing
the catalog plugins for devices it found that aren't installed yet, each with the devices and a
Review button that opens the usual install review. **Look again** scans now. An installed
plugin's card says which of its devices were found. Turning the setting off hides the section.
Since v0.6.15 devices with a page have **Open its page**, which opens it in a new tab, and
Tasmota devices have **Use Runewatt's broker**, which asks to confirm (naming the broker the
device uses now, and asking for its web password when it has one) and sets it up.

**The bundled plugins (v0.6.3).** These describe their devices: Hue, ESPHome, Shelly, WLED,
Nanoleaf, HomeKit, Awair, Lutron, PowerView, MQTT and Google Cast by mDNS; Sonos, HEOS, MusicCast, Roku,
webOS, Bravia and Samsung TV by SSDP; BTHome, SwitchBot and the Bluetooth sensors plugin by
Bluetooth (the last with exactly the advertisements its grants let it hear). Plugins that talk to
a cloud or a server you run don't have one, except Z-Wave JS, which looks for Z-Wave JS Server's
own `_zwave-js-server._tcp` announcement (v0.6.6). Since v0.6.4, LIFX, WiZ, Yeelight, Govee, Tuya,
ONVIF, KNX and BACnet name their probe. Since v0.6.10 Sonos also looks for its players' own
`_sonos._tcp` announcement, in case its SSDP search goes unanswered. Server management (Redfish)
finds BMCs by SSDP, including their versioned answer. A test checks every bundled manifest, so a bad
pattern fails CI.

#### The network list (v0.6.16)

Plugins › **Network** lists every host Runewatt can see, plugin or not, so a device can be found
by anything about it. It scans only when asked (**Scan network**, about fifteen seconds), after a
discovery scan so each host carries the plugins found for it:

- every other address on the private IPv4 networks this machine is on (the /24 around each of its
  addresses) gets one empty UDP datagram to the discard port, so the kernel resolves it and the
  neighbor table (`/proc/net/arp`; `arp -a` on Windows and macOS) lists the hosts that are on;
- mDNS is asked which service types answer (the DNS-SD meta-query) and every one of them, plus a
  fixed list of the common ones, is browsed for three seconds, at most 64 types;
- SSDP is searched for `ssdp:all`, and the device description each answer points at is read from
  the device that answered (at most 64);
- each address's name is looked up in DNS (on Linux and macOS; routers usually know the names
  devices asked DHCP for);
- game consoles and Steam are asked, with one datagram to each address and the broadcast
  address (v0.6.18): PlayStation 4 and 5 by their device discovery protocol (`SRCH`, UDP 987
  and 9302; a console in rest mode answers too, with `620 Server Standby`), Xbox One and Series
  by the SmartGlass discovery request (UDP 5050; it answers while on, with its name and Live ID)
  and Steam by in-home streaming discovery (UDP 27036, also listening there for the status
  Steam clients broadcast when the port is free).

Each host has its address, its MAC address and the maker that MAC address is registered to (the
IEEE registry's public MA-L listing, kept in `crates/runewatt-lan/data/oui.txt` and rebuilt by
`scripts/oui.py`), whether the MAC address is a private one the device made up, its own name
(SSDP friendly name, Chromecast name, mDNS instance or the name a plugin's scan found), its host
name, its model, what it advertises, the plugins found for it, its web page and a guess at what
it is (router, printer, TV, speaker, hub and so on). A console or Steam client also has
`console`: `platform` (`playstation`, `xbox`, `steam`), `model` (`PS5`, `Xbox`, `Steam Deck`,
`Steam on Windows`), `name`, `state` (`on` or `standby`), `playing` (the game a PlayStation is
running), `version`, `id` (PlayStation host id, Xbox Live ID, Steam instance id), and for Steam
`users`, `in_game` and `locked`. PlayStations, Xboxes and Steam Decks are `game`; a PC running
Steam is `computer`. Nothing is sent to the devices beyond those questions, and nothing leaves
the network.

`runewatt/plugins/network` returns the last network scan (`scanning`, `scanned_at`, `hosts`) and
`runewatt/plugins/scan_network` scans now and returns it. Both need plugin management rights.
The web app sorts hosts by address, finds them by any word (name, address, MAC address, maker,
model, kind, service or plugin), filters them by kind, links each page, and offers to review a
catalog plugin found for a host that isn't installed. mDNS services carry their TXT records (at
most 16 entries), which often hold a model id or firmware version.

#### Inspecting a device, with an AI agent (v0.6.17)

Inspect on a host (not this machine) looks closer, for working out how to talk to a device no
plugin covers yet. It tries 44 common ports with a TCP connect (600 ms each, all at once): web
ports (80, 443, 8080, 8123, …), TV and media remotes (Samsung 8001, webOS 3000, Roku 8060, Android
TV 6466, Chromecast 8008), smart-home local APIs (ESPHome 6053, Tuya 6668, Yeelight 55443, MQTT
1883), Global Caché iTach 4998, printers, cameras (RTSP 554) and so on. For each port that
accepts, it reads what a line-based service greets with (FTP, SSH, Telnet; iTach is asked
`getversion`), and asks a web port for `GET /` (plain or TLS, self-signed certificates accepted,
redirects not followed): status, `Server`, page title, `WWW-Authenticate` and `Location`.

Copy for an AI agent copies a Markdown brief: the device's facts, what it announces, its open
ports, and the Runewatt operations an agent can use through [MCP](api.md#mcp) to try the
device's protocol out. Nothing is sent anywhere by copying it.

| WebSocket | REST (and MCP `operation_id`) | |
|---|---|---|
| `runewatt/plugins/network` | `GET /api/runewatt/network` (`list_network_hosts`) | the last network scan |
| `runewatt/plugins/scan_network` | `POST /api/runewatt/network/scan` (`scan_network`) | scan now |
| `runewatt/plugins/inspect_device` `{address}` | `POST /api/runewatt/network/inspect` (`inspect_network_host`) | `{host, ports: [{port, usually, greeting?, http?}]}` |
| `runewatt/plugins/probe_device` `{address, …}` | `POST /api/runewatt/network/probe` (`probe_network_host`) | one request, its answer |

A probe is one request of the asker's own:

- `kind: "http"` (the default): `method`, `path`, `headers` (at most 32), `body`, `tls`, `port`
  (80, or 443 with `tls`). Answers `{status, headers, body}`; a body that isn't text comes back
  as hex.
- `kind: "tcp"`: `port` and `send`, as text with `
`, `
`, `	` escapes or as hex digits with
  `hex: true`. Answers what came back before the device went quiet, as `{length, text}` or
  `{length, hex}`.
- `kind: "udp"`: the same, and every datagram the device sent back (at most 16).

`wait_ms` sets how long to wait for an answer (at most 8000). At most 16 KB goes out and 64 KB
comes back. Every one of these needs `plugins:manage`, accepts only an address the last network
scan listed (never this machine's own), and is written to the `runewatt::audit` log with the
address, kind and port. MCP clients that ask before each `run_api` call show the person every
probe before it's sent.

```json
{"address": "192.168.1.20", "kind": "tcp", "port": 4998, "send": "getdevices
"}
```

### Archive rules

- Relative `/`-separated paths only; no `..`, empty segments, backslashes,
  drive letters or odd characters; no symlinks; no duplicates.
- Every file except the manifest and `signatures/*.json` must be pinned in
  `files` with a matching sha256, and every pinned file must be present.
- Size caps (archive 64 MiB, total uncompressed 128 MiB, 1024 entries) are
  enforced while reading, never trusting declared sizes (zip bombs).
- `entry` must be a **component** (component-model header), not a core module.
- `rwp pack` is deterministic (sorted entries, fixed timestamps), so the same
  inputs always give the same package digest.

**Identity.** The *manifest digest* (`sha256:` of the manifest bytes) is the
package's content address. Since the manifest pins every file, signing the
manifest digest signs the whole package, and signatures can be added later
without changing its identity.

---

## Signing & trust

```
signature = ed25519( "runewatt-rwp-signature-v1\n" || manifest_digest )
```

stored as `signatures/<key_id>.json` (`key_id` = first 16 hex of sha256(pubkey)).

The **trust store** is a directory of `*.pub.json` keys, each with **scopes**
— plugin-id globs the key may vouch for (`io.github.alice.*`). A valid
signature from a trusted key that is out of scope does not count. Installs
default to `RequireTrusted`; `--allow-unsigned` is a dev mode that still
rejects *invalid* signatures.

**Keyless provenance.** CI (GitHub Actions OIDC) attests the package digest, Rekor logs
it, and the bundle travels inside the `.rwp` (docs/distribution.md). A catalog pins which
repository and workflow may build each plugin ("Verified build"); a plugin installed from
GitHub is checked against the repository the admin typed (below). ed25519 stays for
self-hosted and air-gapped use.

## Install from GitHub

Private OCI registries use separate credentials from GitHub release downloads. In **Plugins →
Browse → Sources → Private plugin registries**, press **Add a registry** and save the registry host, username and access token. For
`ghcr.io`, use a GitHub classic personal access token with `read:packages` and permission to
read the package. These credentials are shared by the server, available only to admins,
never returned by the API, and excluded from backups. Removing them affects subsequent
downloads; an already-running download may finish. Saving does not validate access until a
package is fetched.

The catalog still supplies the digest-pinned OCI package address. This setting does not
discover private packages or install arbitrary Docker images: registry artifacts must
contain Runewatt `.rwp` packages, and the normal signature and capability checks still apply.
Credentials are sent only to that registry's token endpoint on the same origin, except for
Docker Hub's explicit `registry-1.docker.io` → `auth.docker.io` authentication service.
Other registries with separate authentication hosts are not supported for private pulls yet.

For a plugin that isn't in the catalog: your own, one your AI wrote for a device nobody
supports, or one someone shared. Under **Plugins › Browse › Sources**, paste the repository
(`owner/repo`, its link, or a link to one release) into **Install from GitHub**. The same
sheet lists the plugins already installed from GitHub, each linking to its repository. Runewatt:

1. reads the release from GitHub's API (the latest, or the one the link names; drafts are
   refused) and downloads its one `.rwp` file, which must be a release file of that
   repository;
2. checks the build attestation inside the package, if it has one, against that repository:
   built by a GitHub Actions workflow in it, from a tag, recorded in Sigstore's public log.
   A package whose attestation names another repository is refused;
3. asks GitHub about the repository once (`GET /repos/owner/repo`) and shows the usual
   consent sheet. An attested package is **Built by github.com/owner/repo**; one without an
   attestation is **From github.com/owner/repo, not verified**, and must be acknowledged as
   such. The sheet also says when the repository is a fork (and of what) or archived, and
   when a catalog plugin already has the same id, which this one would take the place of. A
   package with one of Runewatt's own ids (`runewatt.*`, or an id a first-party plugin had
   before) is refused unless one of Runewatt's own keys signed it;
4. installs it with the capabilities you approve. No trusted key or dev mode is needed:
   typing the repository is the trust decision, and only admins can make it.

Runewatt remembers each plugin's repository and workflow in `plugins/github.json`. A release
of the same plugin from another repository is refused until the plugin is removed. Once a
plugin came with an attestation, a release without one, or built by another workflow, is
refused too.

### Updates

When the repository of a plugin installed from GitHub has a newer release, **Plugins ›
Installed** says so on the plugin (`v1.1.0 is out on github.com/owner/repo`) with **Update to
v1.1.0**. That looks the release up exactly as Install from GitHub does: the same attestation
check and workflow pin, then the consent sheet, with what changes if it asks for more.

Runewatt asks GitHub for each repository's latest release (`/releases/latest`, so drafts and
pre-releases don't count) when an admin opens the Plugins page, at most once an hour per
repository, with the GitHub sign-in if there is one. A tag that's a version (`v1.2.0` or
`1.2.0`) counts as newer only if it's a higher version; any other tag counts as newer when it
differs from the one installed. Nothing updates by itself.

Over the WebSocket API (admin): `runewatt/plugins/github_updates` returns
`{plugin id: {repo, installed, latest}}` for the plugins with a newer release.

### A repository for your own plugin

`templates/plugin` is a whole plugin repository to start from: a switch for a device with a
local HTTP API, a release workflow that publishes what Install from GitHub needs, CI, and
`AGENTS.md`, a guide for an AI coding assistant on finding out what a device speaks
(official APIs, existing open-source integrations, mDNS, captures of the vendor app) and
turning that into a plugin. Copy it into a new repository, for example with
`npx degit Runewatt/Runewatt/templates/plugin my-plugin`, then push a `v0.1.0` tag. Runewatt's
CI builds the template against the current SDK so it keeps working.

Packages made by the template's release workflow, or by
`.github/workflow-templates/runewatt-plugin-publish.yml`, carry an attestation. GitHub only attests builds in public repositories (or with GitHub Enterprise
Cloud), so a private repository's release installs as not verified (the template skips the
step there).

### Getting listed

Plugins don't need anyone's approval to show up in **Plugins › Browse**. Once a day Runewatt's
own GitHub workflow searches for public repositories with the **`runewatt-plugin`** topic and
lists, in the community catalog, those whose latest release passes its checks
([distribution.md](distribution.md#community-catalog)). To be listed:

- add the `runewatt-plugin` topic to the repository;
- publish releases with the template's release workflow (or
  `.github/workflow-templates/runewatt-plugin-publish.yml`): exactly one `.rwp` per release,
  with its build attestation embedded, built on a GitHub-hosted runner from the release's tag;
- use an id of your own. `io.github.<your account>.<name>` is always yours. The first
  repository listed with an id keeps it, by repository id, through renames and transfers; ids
  starting `runewatt.` and the ids of Runewatt's own plugins are never accepted;
- a fork needs at least one commit of its own and an id other than its parent's.

The listing shows the repository's stars, forks, package downloads and latest release date,
as GitHub reports them, and notes a fork, an archived repository, or a name or id that looks
like one listed before it. Listed plugins install exactly as Install from GitHub does and
never update by themselves. Why a repository was left out is in the log of the workflow's
latest crawl (the "Demo and plugin catalog" run's step summary).

### Private repositories

Under **Install from GitHub**, **In a private repository?** takes a GitHub token. Make a
[fine-grained token](https://github.com/settings/personal-access-tokens/new) for the
repositories with read-only **Contents** access (no other permissions). Runewatt asks GitHub
whose it is before keeping it, then:

- keeps it in `plugins/github-auth.json`, readable by Runewatt only and left out of backups
  (sign in again after a restore);
- sends it to GitHub's API only: release lookups, and package downloads through the API's
  asset address, whose redirect to GitHub's download servers is followed without it;
- never shows it back. Settings shows the account it belongs to, and **Sign out** forgets it.
  Plugins already installed keep running.

Signed in, public repositories are read with the token too, which lifts GitHub's limit of 60
anonymous API calls an hour. A token that expires or is revoked gets a clear "sign in again".
Signing in with a GitHub device code instead of a token is planned.

Over the WebSocket API (admin): `runewatt/plugins/github_account`,
`runewatt/plugins/github_set_token {token}` and `runewatt/plugins/github_sign_out`; each
returns `{signed_in, login?}`.

Over the WebSocket API: `runewatt/plugins/from_github {source}` (admin) returns the package
as `inspect` does, with a `ref` of `github:owner/repo@version` for `plan` and `install`.

---

## Registry & discovery

An **index** is a JSON document (served from GitHub Pages or any static host) that
*points to* immutable packages:

```jsonc
{
  "index_version": 1,
  "name": "runewatt-community",
  "plugins": [{
    "id": "io.github.alice.virtual_thermostat", "name": "Virtual Thermostat",
    "description": "…", "repository": "https://github.com/alice/…", "keywords": ["climate"],
    "versions": [{
      "version": "0.1.0", "api": "0.2.0",
      "format": "1.0.0",                  // manifest format it needs (see "Manifest format")
      "source": { "type": "oci", "reference": "ghcr.io/alice/virtual-thermostat@sha256:…" },
      "package_sha256": "sha256:…",       // bytes of the .rwp
      "manifest_digest": "sha256:…",      // package identity
      "capabilities": ["events:subscribe:state_changed"],   // consent before download
      "yanked": false
    }],
    // Optional, set by the community crawl (distribution.md, "Community catalog"):
    "source": { "repo": "alice/virtual-thermostat", "repo_id": 123456789, "fork_of": "bob/thermostat", "archived": false },
    "stats": { "stars": 12, "forks": 1, "downloads": 340, "latest_release_at": "2026-12-01T10:00:00Z",
               "pushed_at": "2026-12-02T08:00:00Z", "as_of": "2026-12-13" },
    "similar_to": ["io.github.carol.thermostat"]
  }]
}
```

First-party entries carry only `stats.latest_release_at` and `stats.as_of`. `rwp index build`
refuses to merge entries for one id whose `source.repo_id` differ.

- Sources: `oci` (must be **digest-pinned**), `https` (e.g. a GitHub release
  asset), `file` (dev / air-gapped).
- **OCI layout.** A package is also a CNCF wasm OCI artifact: config
  `application/vnd.wasm.config.v0+json`, layer 0 `application/wasm` (the
  component, so generic wasm tooling works), layer 1
  `application/vnd.runewatt.package.v1+zip` (the `.rwp` Runewatt installs). Free
  hosting on ghcr.io for any GitHub user, pushed with `oras` from CI.
- The index is **discovery only, never trusted for integrity**: downloads are
  checked against `package_sha256` and `manifest_digest`, then the signature
  policy is applied. An index that understates capabilities is caught when the
  real manifest is read.

**Installer layout** (`crates/runewatt-pkg/src/install.rs`):

```text
<plugins>/store/<sha256>.rwp     content-addressed, immutable
<plugins>/runewatt-plugins.lock    id → version, digests, source, approved capabilities, signers, enabled
```

Writes are atomic (temp + rename); unreferenced store files are garbage
collected; packages are re-validated every time they're loaded.

---

## Author workflow

```bash
# 1. Write the plugin (Rust)
cargo new --lib my-plugin && cd my-plugin
# Cargo.toml: [lib] crate-type = ["cdylib"]; runewatt-plugin-sdk = { path = "…/sdk" }
```

```rust
use runewatt_plugin_sdk::prelude::*;

struct Hello { sensor: Entity }

impl Plugin for Hello {
    fn init(_config: Config) -> Result<Self> {
        let desc = EntityDescription::new("sensor", "greeting").name("Greeting");
        let sensor = Entity::register(desc, "hello", json!({}))?;
        timers::every("refresh", Duration::from_secs(60))?;
        Ok(Hello { sensor })
    }
    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.sensor.set("still here", json!({}))?;   // no host call if unchanged
        Ok(())
    }
}

export_plugin!(Hello);
```

The SDK wraps the WIT: `Entity` (register/set/remove; skips unchanged writes),
`Request`/`Response` (`send()` for public HTTPS, `send_lan(trust)` for `runewatt:lan`),
`lan::{TcpConn, Server, browse_mdns, search_ssdp, wake_on_lan, keystore, advertise_mdns}`,
`ws` (a WebSocket client over `TcpConn`), `services`, `events` (`subscribe_entities` for a
filtered subscription), `storage`, `timers` (named: `every`, `after`, `cancel`), `host_info`
(`has_feature`, `capabilities`) and `log`. Errors are `runewatt_plugin_sdk::Error`
(`is_denied()`, `is_limited()`, `is_unsupported()`); return `invalid!("...")` for a caller's
mistake, and implement `on_config_changed` to apply config changes without a restart.

When an entity belongs to a device, its `name` is the part after the device name (Home
Assistant's rule). The SDK strips a leading device name for you, so on device
"Main Floor", `.name("Main Floor")` gives `climate.main_floor` and
`.name("Main Floor Temperature")` gives `sensor.main_floor_temperature`, not a doubled id.

```bash
# 2. Build — plain cargo, no cargo-component needed
cargo build --release --target wasm32-wasip2

# 3. Package and sign
mkdir pkg && cp target/wasm32-wasip2/release/my_plugin.wasm pkg/plugin.wasm
$EDITOR pkg/runewatt-plugin.json          # see manifest above
rwp keygen me --scope 'io.github.me.*'   # once; keep me.key.json secret
rwp pack pkg -o my-plugin.rwp --key me.key.json
rwp inspect my-plugin.rwp               # shows capabilities as users will see them
rwp verify my-plugin.rwp --trust .

# 4. Try it locally
rwp install my-plugin.rwp --trust . --plugins-dir ./plugins --approve-all
# upgrading to a version that asks for more (capabilities, hosts, entity domains, limits)
# stops and lists the changes; accept them explicitly:
rwp install my-plugin-1.1.rwp --trust . --plugins-dir ./plugins --approve-all --accept-changes
```

The examples in `plugins/` are built, packed, signed and indexed by
`plugins/build.sh`:

- `virtual-thermostat`: climate + temperature sensor on one device, entity
  services, a domain service with a response, named timers, storage, an optional
  capability-gated subscription filtered to one entity, and live reconfiguration.
- `malicious-test`: tries every forbidden thing; used by the test suite.
- `attack-fixture`: the v0.1 security review's proof-of-concept attacks under a legal
  domain; `crates/runewatt-server/tests/integration/review_regressions.rs` proves each one fails.
- `hello`: the minimal example above.
- `compat-v0-1` (test fixture): built from the frozen `runewatt:plugin@0.1.0` WIT without the
  SDK, to prove N-1 plugins keep loading.
- `async-hello` (experimental): the `runewatt:plugin@0.3.0-draft` example. A run loop, service
  calls that overlap, relaying to another service, and live reconfigure. Loads only with
  the experimental setting on.
- `async-lan` (experimental fixture): async `runewatt:lan`. A line server that serves each
  client in its own task, and a device client, waiting without blocking each other.
- Integrations, 19 plugins: Alexa, ecobee, ESPHome, HomeKit controller and bridge, Hue,
  iAqualink, JVC, Lutron Caséta, Matter, MQTT, PowerView, SmartThings, Samsung TV, Sonos,
  UniFi, Z-Wave JS. Status, protocols and how each fits the contract are in
  [integrations.md](integrations.md); each has a `README.md`, and some have a
  `config.example.json`. Official shipped package IDs use `runewatt.<name>`; SDK examples
  and test fixtures keep their development IDs. Alternative integrations use their own namespace.

Official IDs formerly starting with `dev.runewatt.examples.` are listed individually in
`plugins/id-migrations.json`. On startup the trusted bundled replacement is installed only
when it preserves the existing consent and accepts the saved config. Otherwise the old
install stays in place until the owner reviews the replacement. The rename keeps disabled
state, declined grants, entity/device IDs, customizations and private storage. Migrated
installs retain their original private-storage directory through `state_id` in the lockfile;
new installs use the new ID throughout. Signed manifests are never rewritten in place.
- `sandbox-probe` (test fixture): tries everything `runewatt:lan` must stop.

`scripts/new-plugin.sh <name> [domain]` scaffolds a LAN plugin (crate, manifest, workspace
entry) with a harness test that passes. For Caséta, run `scripts/fetch-lutron-lap.sh` once
before building, or pairing with a real Smart Bridge fails.

`rwp` subcommands: `keygen`, `pack`, `sign`, `inspect`, `verify`, `install`,
`list`, `remove`, `search`, `index`.

### Testing plugins with the harness

`crates/runewatt-plugin-harness` (`runewatt-harness`) runs one plugin **in isolation through
its WIT interface**, with no server. It is a second, synchronous host built from the same
parts as the real one: `Grants` and `validate_config` from `runewatt-plugin-host`, manifest
validation from `runewatt-pkg`, and `runewatt-lan`'s `LanSession` for every LAN call. The
capability checks run for real, so a plugin that reaches a host it didn't declare fails
its test with `denied`.

Each test loads the plugin's wasm with an empty WASI context, a virtual clock, in-memory
entities and storage, and a network backed by fake devices (`src/fakes/`: JVC TCP protocol,
Zodiac cloud, Hue bridge, HomeKit accessory, ...). It drives the exports and asserts on
entity states, the bytes sent to the fake device, and the calls made:

```rust
let p = fakes::jvc::Projector::new();
let mut h = Harness::new("jvc-projector")
    .config(json!({ "host": "192.168.1.50" }))
    .net(FakeNet::new().tcp("192.168.1.50", 20554, p.factory()))
    .build()?;
h.init()?;
h.call("remote.turn_on", &[&h.find("remote", "E0DADC0A1B2C-remote")], json!({}))?;
h.advance(Duration::from_secs(15))?;            // fires the poll timer
assert_eq!(p.state().ops, vec!["PW1"]);
```

```bash
cargo test -p runewatt-plugin-harness                     # builds the plugins it needs, then tests
cargo test -p runewatt-plugin-harness --test plugins hue::   # one plugin
```

A plugin is rebuilt only when its crate, the SDK, the WIT files or `plugins/Cargo.lock`
changed since its wasm was built.

`tests/plugins/contract.rs` holds every plugin to the rules: valid manifest, usable config schema,
imports matching the declared extensions, and plugins without `runewatt:lan` loadable on a
host without the extension.

The deterministic harness hosts `runewatt:plugin@0.2.0`. For the others (the 0.1 compat
fixture, async draft plugins) use **hosted mode**, `Hosted`: the plugin runs in the
production host over the in-memory bridge, in real time, with the same kind of API
(`call`, `state`, `wait_for`, `events`, `logs`, `outbound_calls`, `reconfigure`). The
contract test loads every non-0.2 plugin this way.

```rust
let h = Hosted::new("async-hello").build()?;
h.wait_for("sensor.async_ticks", |s| s.state != "0", Duration::from_secs(2))?;
assert_eq!(h.call("async_hello.echo", &[], json!({"hi": 1}))?, Some(json!({"hi": 1})));
```
 `Harness::reconfigure` exercises
`on-config-changed` the way the server does, and `tests/plugins/virtual_thermostat.rs` covers named
timers, filtered subscriptions and live reconfiguration. `tests/plugins/lan_safety.rs` attacks the [LAN safety](#lan-safety) rules.

The CLI drives a plugin against its built-in fake or a **real device**:

```bash
cp plugins/jvc-projector/config.example.json plugins/jvc-projector/config.json  # fill in
cargo run -p runewatt-plugin-harness -- run jvc-projector --config plugins/jvc-projector/config.json
> states
> call remote.turn_on remote.jvc_projector
> tcp 20          # exact bytes on the wire
> audit           # every LAN address and port the plugin touched
cargo run -p runewatt-plugin-harness -- run jvc-projector --demo   # fake device, virtual clock
```

Plugin storage (tokens, app keys), certificate pins and keystore entries persist in
`.runewatt-harness/` between runs. That folder and `plugins/*/config.json` are git-ignored
because they hold secrets.

Live runs have network settings that match the server's
[Local network settings](#server-settings-for-lan-plugins). Save them once with
`runewatt-harness settings set`, or give one to a single run as a flag:

| Setting | Flag for one run | Use |
|---|---|---|
| `advertise_ip` | `--advertise-ip 192.168.1.20` | address announced over mDNS instead of this machine's own |
| `extra_lan` | `--extra-lan vpn-bridge,10.8.0.5` | hosts to treat as LAN although they aren't private |
| `gateways` | `--gateways 192.168.1.1` | your router, besides the detected one |
| `self_ips` | `--self-ips 192.168.1.2` | this machine's addresses, besides the detected ones |
| `listen_base` | `--listen-base 21170` | first port plugin listeners get |
| `allow_self` | `--allow-self` | let plugins reach stand-in devices on this machine (the real host never does) |

```bash
cargo run -p runewatt-plugin-harness -- settings                          # show them
cargo run -p runewatt-plugin-harness -- settings set advertise_ip 192.168.1.20
cargo run -p runewatt-plugin-harness -- settings reset advertise_ip
```

In tests, use the builder: `Harness::new("homekit").advertise_ip("192.168.1.20").extra_lan("vpn-bridge")`.

### Server settings for LAN plugins

The server's settings for `runewatt:lan` are under **Settings › Local network** in the web
app: the announce address, extra LAN hosts, this machine's addresses, gateways and the
first listener port. Changing one restarts the running plugins under the new value.
**Settings › Plugin limits** holds the per-plugin ceilings (memory, work per call, timers,
storage, rates, request sizes). See [Settings](core.md#settings).

---

## Host integration

`runewatt-plugin-host` doesn't depend on `runewatt-core`. The server implements
`HostBridge` (state machine, registry, bus, services, storage, HTTP client) and
routes service calls to plugins through the `PluginHandler` it receives in
`plugin_started`:

```rust
#[async_trait]
pub trait HostBridge: Send + Sync + 'static {
    async fn plugin_started(&self, plugin_id: &str, handler: Arc<dyn PluginHandler>) -> BridgeResult<()>;
    async fn plugin_stopped(&self, plugin_id: &str, reason: StopReason);
    async fn register_entity(&self, plugin_id: &str, desc: EntityDescription, initial: StateUpdate) -> BridgeResult<String>;
    async fn set_state(&self, plugin_id: &str, entity_id: &str, update: StateUpdate) -> BridgeResult<()>;
    async fn remove_entity(&self, plugin_id: &str, entity_id: &str) -> BridgeResult<()>;
    async fn get_state(&self, entity_id: &str) -> BridgeResult<Option<EntityState>>;
    async fn fire_event(&self, plugin_id: &str, event_type: &str, data: Value) -> BridgeResult<()>;
    async fn subscribe_events(&self, plugin_id: &str, event_type: &str) -> BridgeResult<mpsc::Receiver<Event>>;
    async fn register_service(&self, plugin_id: &str, desc: ServiceDescription) -> BridgeResult<()>;
    async fn call_service(&self, plugin_id: &str, call: ServiceCall) -> BridgeResult<Option<Value>>;
    async fn storage_get(&self, plugin_id: &str, key: &str) -> BridgeResult<Option<Vec<u8>>>;
    async fn storage_set(&self, plugin_id: &str, key: &str, value: Vec<u8>) -> BridgeResult<()>;
    async fn storage_delete(&self, plugin_id: &str, key: &str) -> BridgeResult<()>;
    async fn storage_list(&self, plugin_id: &str, prefix: &str) -> BridgeResult<Vec<String>>;
    async fn storage_usage(&self, plugin_id: &str) -> BridgeResult<u64>;
    async fn http_fetch(&self, plugin_id: &str, req: HttpRequest) -> BridgeResult<HttpResponse>;
    fn log(&self, plugin_id: &str, level: LogLevel, message: &str) { /* tracing */ }
}

#[async_trait]
pub trait PluginHandler: Send + Sync {
    async fn handle_service_call(&self, call: ServiceCall) -> BridgeResult<Option<Value>>;
}
```

Bridge obligations: keep (plugin, unique_id) → entity_id stable across
restarts; refuse `set_state` for entities the plugin doesn't own (defense in
depth); route both domain services and entity services on owned entities to the
handler; mark entities `unavailable` on `plugin_stopped`; use bounded channels
for subscriptions; **never follow HTTP redirects** and cap response bodies.

`testing::MemoryBridge` is a complete in-memory reference implementation.

### The server's bridge (`runewatt-server/src/plugins/bridge.rs`)

Discovered device actions use the existing event API (no WIT extension). Register an
`event` entity attached to a device, with a `device_triggers` attribute containing at most
256 `{ "domain": "mqtt", "type": "action", "subtype": "left" }` definitions. Each field
must be nonempty, at most 255 UTF-8 bytes, and contain no control characters. Fire the
plugin's permitted event with `device_trigger: true`, `entity_id` and those three fields.
CoreBridge verifies ownership, enabled status and the exact declared definition, resolves
the registry `device_id`, overwrites any supplied device/plugin IDs, and emits
`runewatt_device_trigger` as well as the original event. Plugins and external clients cannot
fire that host event directly. Device automations and waits require read permission for
the event entity. The MQTT plugin uses one event entity per remote; a button press does
not need to change state to fire again. `testing::MemoryBridge` records the plugin event;
registry resolution is tested through CoreBridge.

| Concern | How `CoreBridge` does it |
|---|---|
| Entity identity | Registered in the entity registry with **platform = plugin id**, so `(plugin, domain, unique_id)` → the same `entity_id` across restarts and reinstalls. Devices get identifiers `(plugin id, identifier)`; `suggested_area` creates/assigns the area. |
| Attributes | `friendly_name` (device name + entity name), `unit_of_measurement`, `device_class`, `state_class`, `icon`, `supported_features` are derived from the description and merged under the plugin's own attributes. |
| Entity services | Owned entities are claimed in the `EntityServiceRouter`; e.g. `climate.set_temperature` targeting the plugin's thermostat reaches `on-service-call` with `target_entity_ids` filtered to that plugin's entities. Target keys are stripped from `data`. |
| Temperature units | Report temperatures in the device's own unit (`unit_of_measurement`, or `temperature_unit` on climate, water heaters and weather). The host shows them in the home's unit, and converts `set_temperature` back to yours, on your `target_temp_step` (docs/core.md, Temperature units). |
| Domain services | Registered in core with fields derived from the plugin's JSON Schema; entity-service names (`light.turn_on`, …) and services owned by others are refused with `conflict`. |
| Contexts | While a plugin serves a call, its state writes carry the **caller's context** (so `POST /api/services/...` returns the states the plugin changed); events it fires and calls it makes get child contexts. |
| Re-entrancy | Calling its own service, or an entity service on its own entity, is refused (`denied`): the plugin's mailbox is busy serving the current call. Cross-plugin cycles are bounded by the call timeout. |
| Stop / crash | Handlers dropped, subscriptions aborted, services unregistered, entities set to `unavailable` (registry entries kept). |
| Storage | `<config>/plugins/data/<id>/kv.json`, atomic writes, 0600/0700; quota enforced by the host via `storage_usage`. |
| HTTP | reqwest with **redirects disabled**, allowlist re-checked on the final URL, scheme policy, DNS resolver that refuses non-public addresses (loopback, RFC 1918, link-local, CGNAT, ULA), IP-literal check, body streamed with a hard cap, hop-by-hop headers dropped. |
| Uninstall | `purge`: states, registry entries, devices, storage and config removed. |

### Server lifecycle and API

`PluginSystem` (in `runewatt-server/src/plugins/mod.rs`) loads every enabled plugin from the
lockfile at startup, **re-verifying digests and signatures on each load**, and exposes (admin
only) `runewatt/plugins/list`, `search`, `inspect`, `install {ref, grants[]}`, `uninstall`,
`set_enabled`, `set_grants` and `subscribe` (status + CPU/memory every 2 s). `ref` is
`<id>@<version>` resolved against `--plugin-index` catalogs and `<config>/plugins/index.json`.
Grants are fixed for an instance's lifetime, so changing them restarts the plugin.

The installed plugin's **Logs** button opens a full-screen viewer (v0.7.65) with
monospace messages, severity colors, literal text search and level filters. Live mode
refreshes every five seconds; Pause freezes the view, Refresh requests one snapshot,
and Copy filtered preserves original timestamps and message text. Scrolling up stops
automatic following; Jump to latest resumes it. Errors pause polling until an explicit
retry. The existing admin-only endpoint supplies the latest 200 messages since server
startup; this viewer does not add historical storage or expand access.

Resource stats come from the host: memory via a tracking `ResourceLimiter`, CPU % as wall time
spent inside plugin calls over the sampling window, restarts as crash count.

CLI (offline; takes effect on next start):

```sh
runewatt-server trust add plugins/dev-keys/dev.pub.json
runewatt-server plugin install my.rwp --grant events:subscribe:state_changed   # or --grant-all
runewatt-server plugin list
runewatt-server plugin remove io.github.me.my_plugin
```

Plugin config lives in `<config>/plugins/config/<id>.json`, merged over the schema defaults.

```rust
let mgr = PluginManager::new(bridge, HostPolicy::default())?;
mgr.load(&package, &approved_capabilities, config_json).await?;  // returns once running and routable
mgr.status(id); mgr.list(); mgr.reload(id).await?; mgr.unload(id).await?;
```

### Required permissions and catalog presentation

A capability request can declare `"optional": false` when the integration cannot work
without it. The install sheet keeps that grant selected; installation and later grant
changes reject omission of a required permission. Disable or uninstall the plugin to
withdraw all access. Older manifests that omit `optional` retain their existing optional
permission behavior and signature representation. ecobee declares its cloud API access
required, as do the Alexa, Dropbox, iAqualink and SmartThings cloud integrations. Tuya cloud access remains optional because local keys can be supplied directly. Optional permissions must describe functionality that can actually be declined.

`keywords` appear as catalog tags and inform the category. Declare useful device types,
protocols and purposes. Themes have their own catalog tab and locally rendered palette
previews. No preview content executes plugin code. The resource limits shown during
installation come from the manifest's `limits`. Bundled integrations explicitly declare their existing memory and storage budgets; requests above 64 MiB memory or 16 MiB
storage receive a large-request callout, without granting extra resources automatically.

Administrators can open **Logs** on an installed plugin. The server retains the latest
200 host-log messages per plugin, up to 4096 characters each, in memory. They clear on
server reinitialization or uninstall. Logs can contain plugin-supplied private data and
are not available to read-only plugin-list tokens. Existing host log rate limits apply.
