# Security model

Every minor release through v0.4.0 had an independent security review. The reviewer never saw
the code being written, and wrote proofs of concept that pass while a bug reproduces. Every
finding is fixed with a regression test, or accepted with the reason written down, and each
review ends with a table of fixes:
- [`v0.1-review.md`](reviews/v0.1-review.md);
- [`v0.2-review.md`](reviews/v0.2-review.md) and its [re-run](reviews/v0.2-rerun-review.md);
- [`v0.3-review.md`](reviews/v0.3-review.md). Its proofs were rerun against v0.3.6 and now fail;
- [`v0.4-review.md`](reviews/v0.4-review.md): three reviews of v0.3.158 (plugins, accounts and
  network edges, data services and radios), the fixes in v0.3.160 to v0.3.193, and a pass that
  checked them.

Patch releases since v0.4.0 haven't been independently reviewed yet. v0.5 is tagged only when
the next review passes (STATUS.md).

See also [resilience](resilience.md): what happens when the disk, a database or a bug breaks
something.

- **Server:** binds to loopback by default, but both shipped setups (Docker and systemd) open
  it to the network: the web app and API on 9288, and the MQTT broker on 1883. The broker asks
  for its password at CONNECT, and before then gives a connection little (a small packet, ten
  seconds, a few such connections at once). Everything under `/api` needs a bearer token.
  Tokens are 256-bit and stored as SHA-256 only.
- **Accounts** ([accounts.md](accounts.md)): people sign in with a username and password through
  Home Assistant's login flow. Passwords are hashed with Argon2id, and wrong ones count towards
  the same IP ban as wrong tokens. A sign-in's code only goes back to the site that asked for
  it. Access tokens last 30 minutes and stop when their session is revoked, its account is
  turned off or its password changes. Members can't change how the home is set up, and nobody
  can lock out the owner or themselves. Revoking a token, including with the CLI
  while the server runs, closes the WebSocket sessions that use it within 10 s. Repeated
  failures ban the IP (behind a reverse proxy listed under Trusted proxies, the visitor's own address from `X-Forwarded-For`; the header is ignored from anyone else), and the ban table is bounded. CORS is off except to the home's own addresses and origins set for other web apps. Requests
  carry body limits, a strict CSP (`connect-src 'self'`) and hardening headers.
- **Tokens are scoped** ([api.md](api.md)). Every REST route and WebSocket command declares the
  scope it needs, and anything undeclared is refused. Entity scopes such as
  `states:read:light.*` filter states, history, registries, events and dashboards. A call
  aimed at an area or device is judged by every entity it resolves to. Further rules:
  - A token can only mint tokens within its own scopes and lifetime.
  - Revoking a token revokes everything it minted.
  - `plugins:manage` can only grant a plugin access the token itself has.
  - MCP agents run every call through the same checks, as the same token. Batches are capped
    and each tool call is audited.
- **Plugins get nothing by default:** no files, environment, arguments or sockets. WASI clocks
  exist but are coarsened to 1 ms; sleeping is bounded by the call deadlines below.
  - **Baseline:** their own entities, services and events in their own domain, private
    storage, timers and logs.
  - **Entity types must be declared** in the manifest (`entity_domains`) and are shown at
    consent. Locks, alarm panels, covers, cameras, sirens, valves and device trackers are
    flagged as sensitive. A plugin can't create entities of a type it didn't declare.
  - **Everything else must be requested with a reason** and approved: `entities:read:<glob>`,
    `services:call:<domain>[.<service>]`, `events:subscribe:<glob>`, `events:fire:<glob>`, and
    `network:http` plus a host allowlist. Risk is assessed by the server. Plugins hear events
    under the same rules as a limited token: `state_changed` only for entities the plugin owns or
    may read, `call_service` only when it may read every entity the call reached and never with
    codes or PINs, and other events only when it subscribed to them by name or reads every
    entity. So hearing changes and actions is low risk: it shows nothing reading those entities
    doesn't, and the reading is rated on its own.
  - **Re-consent on upgrade:** an upgrade that widens anything the user approved stops for
    re-consent on every path (UI, WS, CLI). That covers capabilities, hosts, plain HTTP,
    namespaces, entity types and limits.
- **Isolation between plugins and the house:**
  - **Namespaces:** HA core namespaces, entity-platform names and well-known integration
    domains (`tag`, `zha`, `mqtt`, `system_log`, …) are reserved at pack, install and load.
    So a plugin can't fire `call_service`, `*_registry_updated`, `tag_scanned` or other
    trusted events, or add services like `light.foo`.
  - **Sensitive entities:** these always get IDs prefixed with the plugin's last label plus 64
    bits of a hash of its full id (`lock.front_1ead2c9b07f43e15_front_door`). The publisher
    can't line the prefix up with `lock.front_door` or with another plugin's prefix. If another
    integration already holds a sensitive ID, registration is refused and the plugin shows a
    warning, instead of quietly becoming `_2`. They are never put into rooms automatically,
    and a device that gains one leaves its room.
  - **Codes:** secret fields such as `code` only reach a plugin whose entity the caller named
    explicitly, never through `all`, area or device targeting.
  - **House-wide calls:** these fan out concurrently with a per-plugin deadline and succeed if
    any owner succeeded. A slow plugin can hold a caller for at most one deadline, and an
    owner that is slow *on average* gets a quarter of the deadline and is then restarted.
    Calls whose caller gave up are skipped, at most 4 calls per plugin can be in flight, and 3
    missed deadlines in a row restart the plugin.
  - **Re-entrancy:** a plugin's calls are resolved like core resolves them (typed ids,
    `entity_id` in data, `all`, areas, devices), and its own entities are taken out.
    Cross-plugin cycles are refused by call-chain tracking instead of deadlocking.
- **Host resources are budgeted, not just guest memory:**
  - **CPU:** fuel per call, plus a wall-clock timeout.
  - **Memory:** the cap covers all linear memories together.
  - **Entity state:** budgets charge the estimated *parsed* heap of attributes, not their
    JSON length. A `[0,0,…]` array costs about 40× its text, which the v0.2 gate showed
    could take 2.6 GiB with every counter green. Limits:
    - up to 16 KiB of JSON, 2048 values and about 128 KiB of heap per attributes object;
    - 4 MiB per plugin and 32 MiB for all plugins together;
    - 20 writes per second (burst 200).
  - **History:** the recorder stores attributes as compact JSON and charges bytes, not points.
    It drops attributes over 16 KiB, shares identical ones, and keeps at most 1 MiB per
    entity and 64 MiB in total in memory, evicting from the largest series. On disk
    (`history.db`) it collapses attribute chatter, caps each entity at 120 rows a minute, and
    purges by age and size (Settings → Server → History).
  - **Events:** a fired event carries at most 16 KiB, and each plugin may fire 10 per second
    (burst 50). Every WebSocket's send queue is capped at 16 MiB, and a slower client is
    disconnected.
  - **Registries:** a device has at most 16 identifiers, and a plugin at most 64 devices and
    8 created areas. Orphaned devices are pruned, and registry saves are debounced.
  - **Config schemas:** only a flat, `$ref`-free JSON-Schema subset is accepted (capped size,
    depth and nodes). Validation runs off the runtime with a time budget, and a plugin that
    fails to load at boot is marked crashed while the server comes up.
  - **Logs:** rate-limited per plugin, with control characters escaped.
  - **Storage:** quotas charge per-key overhead, and writes are serialized off the async
    runtime.
  - **Other caps:** entities, timers, subscriptions, description strings and JSON sizes.
- **Outbound HTTP:**
  - Redirects are never followed, and the allowlist is checked both by the host and by the
    bridge, which uses its own copy of the *granted* (not requested) policy.
  - Hosts that resolve to non-public addresses are refused, including NAT64, 6to4,
    IPv4-compatible and other embedded-IPv4 forms.
  - `HTTP(S)_PROXY` from the environment is ignored, so the filter can't be bypassed. The
    catalog fetcher works the same way: it checks addresses at connect time and ignores
    proxies unless Settings › Plugins › Use the system proxy is on.
  - Response bodies are capped.
- **Outbound WebSockets** (`runewatt:websocket`) add no new reach. A plugin can open one only
  under its `network:http` grant, to a host in its approved allowlist, over `wss://`
  (`ws://` only with the plain-HTTP approval, as for `http://`). The opening request goes
  through the same checks as an HTTP request: the same resolver and non-public address
  refusal, a connection pinned to the address that passed, the platform's TLS verification, no
  proxy and no redirects. So a socket reaches exactly the servers a plain request could, and
  carries nothing a series of requests couldn't. What changes is duration, which consent now
  states ("may keep connections open"). Sockets are budgeted: 4 per plugin, 1 MiB per
  message, and a bounded receive queue whose overflow closes the connection. They live in the
  server, not in a separate plugin process, and close when the plugin stops, restarts, is
  reconfigured, disabled or uninstalled.
- **Email** (`runewatt:smtp`) adds no new reach either. The host speaks SMTP, not the plugin.
  An internet mail server needs the `network:http` grant and a host in the allowlist, and is
  reached like an HTTP host: resolved by the server, non-public addresses refused, the
  connection pinned, the certificate verified by the platform, TLS always. A LAN mail server
  needs a `lan:tcp` grant and goes through the plugin's LAN session, with its checks and
  audit. Plain SMTP is possible only to a LAN server, and never with a password. The host
  writes every header from checked parts (no CR, LF or other control characters, ASCII
  addresses, at most 10 recipients), so a plugin can't inject headers, recipients or a second
  message, and errors never repeat the server's text, the password or the message. Each
  plugin runs one session at a time, at most 60 an hour.
- **Media for speakers** (`runewatt:media-relay`) adds no new reach. The server fetches a
  published source only under the plugin's own grants, checked again on every fetch (LAN
  sources through the plugin's LAN checks and audit, pinned to the address that passed and
  to the certificate the plugin pinned; internet sources through the plugin's own client,
  public addresses only), and never follows redirects. What it adds is an unauthenticated
  route, `/api/media_relay/<token>.<suffix>`: the token is 128 random bits, compared in
  constant time, living at most a day and revoked when the plugin stops, is reconfigured or
  is removed. Only `audio/*` and `image/*` answers come back (not SVG or playlists), with
  `nosniff` and a sandbox CSP, and only their type, length and range headers. The source's
  address and credential headers stay on the server, out of logs and errors. 64 addresses
  and 8 streams per plugin.
- **Tesla's public key** is served without a sign-in at `GET
  /.well-known/appspecific/com.tesla.3p.public-key.pem`, which Tesla fetches to check an
  owner's Fleet API domain. The route is fixed in the server to the `runewatt.tesla` plugin
  and its one `fleet_public_point` storage value, answers only while that plugin is enabled,
  and serves the value only if it has the shape of an uncompressed P-256 point (65 bytes,
  starting `04`), wrapped in PEM. The private key stays
  in the plugin's storage; no other plugin or key can be served there.
- **No way out through the browser.** Nothing a plugin supplies makes a browser reach a host
  on its own, so a plugin can't carry data out in a request it gets the web app to make:
  - Plugins supply data and bounded component JSON, never HTML, CSS, scripts or URLs to load
    ([plugin-ui.md](plugin-ui.md)). Theme packs' colors, fonts and images are validated, and
    their images and fonts come from the pack itself.
  - The CSP allows pictures, fonts, media, frames and connections only from the server itself
    (`data:` and `blob:` for pictures and fonts), so a plugin's picture address on the internet
    is never fetched by the browser.
  - The server fetches a player's cover art or a camera's snapshot for the browser only from an
    address the owning plugin may reach under its own LAN grants, or (cover art) an HTTPS
    address on the plugin's granted `network:http` allowlist, through the plugin's own internet
    client (public addresses only). It pins the address that passed and never follows
    redirects, so this can't reach anywhere the plugin couldn't.
  - `X-DNS-Prefetch-Control: off` (and the same in the page) stops browsers from resolving link
    hosts before a click, which they otherwise do on plain-HTTP pages. A plugin-supplied link
    (a sign-in address, release notes) is followed only when someone clicks it, and opens with
    no referrer. Sign-in links must be HTTPS and are dropped if they carry a configured secret.
  - Setup links in a manifest ([plugin-setup.md](plugin-setup.md#steps-and-links)) are fixed
    when the package is signed. A fixed one must be `https` to a host the plugin already
    declares in `network.allow`, or another host of the same registered name (never a
    neighbor on shared hosting), so a link brings in no party the person hasn't approved.
    The only part filled in at run time is a whole host, from a non-secret setting the
    plugin's capabilities already reach (`lan:http:{config.host}`); the browser checks it is
    a plain host name or address before the link works. A secret can never go into a link or
    its QR code. Links open in a new tab with `noopener noreferrer`, show their destination
    host, and are followed only on a click or scan. QR codes are drawn in the page as SVG by
    Runewatt's own encoder, never by a QR service, so the CSP needs no new source.
- **Supply chain:**
  - Every file in a package is pinned by SHA-256, and the manifest digest is the package
    identity. Packages are signed with ed25519 and checked against a trust store scoped by
    plugin-id globs. `trust add` derives the file name from the key, and broad scopes need a
    flag. Broad means anything without two literal labels before a `*`, or three under
    `io.github`. Packages are re-verified on every load.
  - Trust is shown by tier:
    - *Verified build*: Sigstore build provenance pinned by a signed catalog, showing repo,
      commit, workflow and the transparency-log entry.
    - *Signed by \<key\>*.
    - *Community*.
    - *Sideloaded*.

    The manifest's author and repository only appear as unverified claims.
  - **Network catalog:** a signed, expiring `index.json`, with the last good copy cached and
    used if a fetched copy fails to verify. Packages are pulled by digest from OCI registries
    or https. The catalog's revocation list stops revoked plugins and is remembered, so a
    revoked release can't come back through a sideload. Installs are bound to the digest the
    consent sheet showed. Every upgrade path re-asks consent when access widens, including
    `rwp install` (`--accept-changes`).
- **Restore state:** registered entities come back as `unavailable` (`restored: true`) after a
  restart, until their integration re-asserts them (HA's `restore_state`).
- wasmtime had critical sandbox-escape CVEs in 2026, so Runewatt tracks current wasmtime (51) and
  should be run as an unprivileged user (the systemd unit and the Docker image do).
- **Separate plugin process** (Linux, experimental, off by default): Settings › Plugins ›
  Runtime › Separate plugin process runs plugins in locked-down processes with no files, no
  network, a seccomp allowlist and a memory cap, so a plugin that escapes wasmtime still holds
  no tokens or secrets. Verified and signed, community and sideloaded plugins each get a process
  of their own, so it reaches no more trusted plugin either
  ([process-isolation.md](process-isolation.md)).

## What the server reaches on the internet

Runewatt runs without the internet, and the browser only ever talks to the Runewatt server
(`connect-src 'self'`). What reaches out is the server, for one of these reasons, each of which
can be turned off:

| What | Where | When | Off |
|---|---|---|---|
| Plugin catalog, plugin and server updates | the catalog address (GitHub by default) | each catalog refresh, installs and updates | Settings › Plugins › Catalog |
| Places and street maps | OpenStreetMap: `nominatim.openstreetmap.org` (searches and the address at the pin) and `tile.openstreetmap.org` (map tiles) | only while an admin uses Settings › Home › Pick on a map | Settings › Home › Maps and places |
| Elevation around the home | Terrain Tiles on AWS: `elevation-tiles-prod.s3.amazonaws.com` (the elevation tiles within 80 km of the home, each about 30 km across) | once, when the Skyscape theme is first shown, and again only if the home moves | Settings › Home › Maps and places |
| Radio packs | Runewatt's GitHub releases | when you install a Zigbee or Z-Wave pack | don't install one |
| Notifications | the push service each browser or app registered | when a notification is sent | don't turn on notifications |
| Off-site backup copies | the storage you set | after each backup | Settings › Backups › Off-site copies |
| Plugins | the hosts in each plugin's `network.allow` | as the plugin works | the plugin's permissions |

OpenStreetMap is sent what's searched for, the point that's pinned and the map area that's
looked at, from the server's address, with `User-Agent: Runewatt/<version>
(+https://github.com/Runewatt/Runewatt)` and nothing about the person. Lookups are limited to
one a second, tiles to two at a time, and both are cached ([api.md](api.md#maps-and-places)).

## Plugin code: module caps and engines

Measured on GitHub's cloud runners (`.github/workflows/measure.yml`, ubuntu-24.04, release
build, 2026-11-28).

**Module-shape caps.** Every component is checked against fixed caps before wasmtime sees it
(`runewatt-pkg/src/wasm_shape.rs`). The caps bound what the compiler has to handle: function
count and size, operators, `br_table` targets, nesting, locals, imports and exports, data
segments and so on. All 25 example plugins pass with wide margins:

| Measure | Largest example plugin | Cap |
|---|---|---|
| Component size | 456 KB (`homekit-bridge`) | 48 MiB |
| Functions | 721 | 60,000 |
| Largest function body | 28.6 KB | 2 MiB |
| Operators in one function | 11,669 | 1,000,000 |
| Locals in one function | 96 | 8,192 |
| `br_table` targets | 40 | 16,384 |
| Nesting depth | 91 | 4,096 |
| Imports / exports | 51 / 29 | 4,096 / 8,192 |
| Data | 47 KB in 2 segments | 32 MiB, 32,768 segments |

The examples are all written in Rust. The caps leave room for components that carry a
JavaScript or Python runtime, which are far larger. They'll be revisited once such plugins
exist and have been measured. Rerun the measurement with
`cargo run -p runewatt-pkg --example wasm_shape -- plugins/dist/*.rwp`.

**Engines.** Plugins run on Cranelift (native code, the default) or on Pulley, wasmtime's
interpreter (`--plugin-engine pulley`, or Settings › Plugins › Runtime). Pulley never turns
plugin input into native code, which is an extra layer against compiler bugs. The sandbox and
plugin end-to-end suites pass on both engines. Results from the engine benchmark
(`sandbox.rs`, `engine_benchmark`):

| | Cranelift | Pulley | Pulley is |
|---|---|---|---|
| Loading the thermostat plugin | 110 ms | 110 ms | the same |
| A minimal call (`ping`) | 11.6 µs | 56.6 µs | 4.9× slower |
| A real service call (`set_temperature`) | 57 µs | 215 µs | 3.8× slower |
| CPU-bound work (300 M fuel) | 84 ms | 1.32 s | 15.8× slower |

Integrations mostly wait on the network, so a service call is still well under a millisecond
on Pulley. Plugins that compute heavily, such as image or audio processing, feel the
difference. The fuel budget per call is the same on both engines, but a runaway call takes
longer to burn through it on Pulley. The default budget of 4 billion fuel takes about 1.1 s on
Cranelift and about 18 s on Pulley. A runaway service call on Pulley therefore hits the 10 s
service-call deadline first: the caller gets an error, and three missed deadlines in a row
restart the plugin. The 30 s call timeout still bounds everything else.

## Fuzzing

Every parser that takes outside input has a coverage-guided fuzzer (`fuzz/`, cargo-fuzz and
libFuzzer):
- packages, manifests and config schemas;
- dashboards and dashboard themes;
- the catalog index and Sigstore bundles;
- images and wasm module shapes;
- WebSocket frames and MCP JSON-RPC, which drive the real API.

The package parsers build with AddressSanitizer. `.github/workflows/fuzz.yml` runs each target
for 15 minutes on a cloud runner, by hand and weekly. A crash fails the job, and its input is
uploaded. Fixed crashes are kept in `fuzz/regressions/<target>/` and replayed first on every
run. CI checks that every target still compiles.

The first full run was on 2026-11-28. One finding: theme `contrast()` panicked on a malformed
color. Theme files couldn't reach it, because the validator normalizes colors first. It's fixed,
with a unit test and a regression input. The other targets ran clean:

| Target | Inputs run | Coverage | Peak memory |
|---|---|---|---|
| `dashboard` | 13.8 M | 3,615 | 642 MB |
| `sigstore_bundle` | 11.3 M | 9,822 | 518 MB |
| `index` | 8.9 M | 3,701 | 546 MB |
| `mcp_jsonrpc` | 8.7 M | 6,146 | 55 MB |
| `manifest` | 6.3 M | 10,301 | 530 MB |
| `config_schema` | 3.3 M | 13,923 | 565 MB |
| `rwp_package` | 1.1 M | 11,335 | 650 MB |
| `image` | 1.0 M | 4,273 | 446 MB |
| `wasm_shape` | 260 k | 2,325 | 619 MB |
| `ws_frames` | 1.8 M | n/a | 62 MB |

`ws_frames` runs a whole WebSocket session per input, so it's the slowest. Its first 15-minute
run reached 28 k inputs (coverage 5,988). A 90-minute run on 2026-11-28 ran 1.8 M inputs at about
340 a second, also clean. Its summary didn't record coverage.

## Upgrading to v0.2

v0.2 validates plugin packages much more strictly than v0.1, and every package is re-checked
each time it loads. A plugin installed under an earlier build may now be refused, for example
if it:

- uses a reserved domain (`tag`, `mqtt`, `zha`, an entity platform such as `light`, …);
- has a `config_schema` outside the flat safe subset (`$ref`, `allOf`, nested objects,
  `patternProperties`), a `pattern` that needs lookaround or backreferences, or an
  unsupported `format`;
- creates entity types it doesn't declare in `entity_domains`.

The server still starts. Such a plugin is marked **invalid** on the Plugins page with the
reason and a **Remove** button (`runewatt-server plugin remove <id>` on the CLI). Reinstall a
current version of it from the catalog.
