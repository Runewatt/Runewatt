# Runewatt: independent security and fidelity review

Reviewer had not seen the code before. Scope: README.md, docs/*.md, crates/*, web/src (plugin UI).
No files in /home/claude/runewatt were modified. All proofs are in /home/claude/review-scratch:

| Path | What |
|---|---|
| `evil-plugin/` | PoC wasm component (`dev.review.evil`). Built with the repo SDK and signed with a scratch key (`keys/`, scope `dev.review.*`). Its manifest asks for **only `services:call:light`** and declares `domains: ["call","entity"]`. |
| `dist/evil.rwp` | the packed and signed PoC |
| `poc-tests/tests/poc.rs` | e2e PoCs against the real server: f1, f2, f2b, f3, f4, f5, f6, f7 |
| `poc-tests/tests/proxy.rs` | an environment proxy bypasses the private-IP filter |
| `poc-tests/tests/memcap.rs` | the memory cap applies per linear memory, not per plugin |
| `poc-tests/tests/pkg.rs` | re-consent gaps, index id spoofing, trust-add path traversal |
| `poc-output.txt` | captured output of the full run (all 13 PoCs pass, which means every issue reproduces) |

Run: `cd poc-tests && CARGO_TARGET_DIR=/home/claude/runewatt/target cargo test -j2 -- --nocapture --test-threads=1`
(first run `../evil-plugin` with `cargo build --release --target wasm32-wasip2`, then `rwp pack`, as above).

The project's own suite passes: `cargo test --workspace` gives 42 tests, which matches the README.

---

## Summary of findings

| # | Sev | Title |
|---|---|---|
| H1 | **High** | Any plugin can exhaust **host** memory (recorder and state machine keep its attributes). The per-plugin memory cap does not bound it. |
| H2 | **High** | Plugins can register entities in **any** domain without consent. They then receive codes from area/all-targeted calls, can squat canonical ids such as `lock.front_door`, and can stall or fail calls for the whole house. |
| M1 | Medium | The re-entrancy guard is bypassed by putting targets in service *data* (`entity_id`/`area_id`/`device_id`/`all`). The plugin deadlocks and is killed. The doc claim is false. |
| M2 | Medium | "Own-domain events are free" plus an unrestricted domain name lets a plugin spoof core events: `call_service`, `entity_registry_updated`, `service_registered`, `component_loaded`, `core_config_updated`, and others. |
| M3 | Medium | Re-consent on update is not implemented in any shipped path. The only implementation ignores `network.allow`, `allow_insecure_http` and `domains`. |
| M4 | Medium | The private/loopback filter is bypassed whenever `HTTP(S)_PROXY` is set in the environment. reqwest reads it by default. |
| M5 | Medium | Consent understates risk: `events:subscribe:state_changed` reads every entity, and `call_service` leaks codes. Domains and entity domains are never shown. |
| M6 | Medium | The memory cap is per linear memory, with up to 4 memories, so a plugin gets 4× the advertised cap. Tables are not counted. |
| L1–L12 | Low | Gaps in private-IP classification, blocking storage I/O, a subscription task leak, self-asserted publisher shown with a "Signed" badge, index id/version not bound to the manifest, trust-add path traversal, WASI clocks available (doc is wrong), CSP `connect-src ws: wss:`, WS sessions surviving token revocation, limiter map growth, a non-grant-aware bridge net policy, context user_id inheritance |
| F1–F4 | Fidelity | Area/device targeting includes hidden and config/diagnostic entities. `state_reported` is delivered to match-all subscribers. `floor_id`/`label_id` silently match nothing. Demo-mode UI shows "Verified build / transparency log" that the backend cannot produce. |

No wasm sandbox escape was found: there is no filesystem, env or socket access, and WASI sockets and name lookup are disabled. Signature verification and the archive parsing are solid (see the end of this report). The serious problems are in the **CoreBridge/router semantics** and in **host-side resource accounting**, not in wasmtime.

---

## High

### H1. Host memory exhaustion from a plugin with no capabilities
**Where**
- `crates/runewatt-server/src/recorder.rs:60-78`: `record()` keeps `Arc::new(s.attributes.clone())` for up to `MAX_POINTS = 2880` points per entity and `MAX_ENTITIES = 20_000` entities. Points are only collapsed when the state is the same within 5 s.
- `crates/runewatt-plugin-host/src/policy.rs:49,55`: up to 2000 entities per plugin, 256 KiB attributes per write. There is no write-rate limit (the roadmap admits this, item 7).
- `crates/runewatt-plugin-host/src/runtime.rs:173-183`: the only memory limit is on the guest's linear memory.

**Scenario.** A plugin alternates an entity's state between `a` and `b` with ~200 KB of attributes on every write. Every write is retained by the recorder, and serialized into `state_changed` (old and new state) for every subscriber. One entity can pin 2880 × 256 KiB ≈ 720 MiB. The 2000 allowed entities take the host far past OOM. The OOM killer then takes down the whole server, which is the opposite of "the rest of the house never notices".

**Proof.** `poc.rs::f7_host_memory_exhaustion_via_recorder`: 1500 updates in about 5 s gave host RSS **38 MiB → 328 MiB (+290 MiB)**. Meanwhile the plugin's own memory was 2 MiB under a 64 MiB limit, and the UI reported only that. Growth is linear, so a 7 GB box falls over in about 2 minutes.

**Fix**
- Charge plugin-originated state to a per-plugin host budget: total attribute bytes across owned entities, for example ≤ 1–4 MiB, and count it in `stats`.
- Rate-limit `set_state` per plugin and per entity, for example with a token bucket, and coalesce bursts.
- Have the recorder store attributes by hash and deduplicate them, cap bytes rather than points, or drop large attributes from history (HA's recorder excludes oversize attributes: >16 KiB is not recorded).
- Lower `max_json_bytes` for attributes to HA-like values (16 KiB).
- Also cap description strings (entity/device/area names, service descriptions, `fields_schema`). These are currently unbounded apart from guest memory.

### H2. Undeclared entity domains: harvesting codes, squatting entity_ids, stalling the whole house
**Where**
- `crates/runewatt-plugin-host/src/runtime.rs:231-246`: `entity_register` checks only `is_ident(domain)`. Nothing ties entity domains to the manifest or to consent.
- `crates/runewatt-server/src/plugins/bridge.rs:309-380`: the plugin's entity is registered and claimed in the router (`:377`).
- `crates/runewatt-server/src/entity_services.rs:164-189`: the router groups resolved targets by owner and forwards the **full service data** (including `code`) to every owner.
- `crates/runewatt-core/src/service.rs:286-310`: `all`, `device_id` and `area_id` expansion.
- `bridge.rs:314-316`: `suggested_area` does `areas.get_or_create(name)`, so a plugin can place its devices in any existing room by name.

**Scenarios, all proven with the PoC that holds only `services:call:light`**
1. *Code harvest* (`f3`). The plugin registers `alarm_control_panel.*` and `lock.*` entities in "Living Room".
   - A user's `alarm_control_panel.alarm_disarm {code: 4321}` targeting the room reaches the plugin.
   - So does `lock.unlock {code: 9999, entity_id: all}`.
   - The plugin's storage then holds `alarm_control_panel.alarm_disarm {"code":"4321"} ;lock.unlock {"code":"9999"}`.
2. *Squatting*. The PoC lock named "Front Door" was given **`lock.front_door`**. A plugin installed before the real integration takes canonical ids, and automations or dashboards written against `lock.front_door` then drive the impostor. (The repo's own `malicious-test` uses `lock.front_door` as the "foreign" entity, and that entity does not exist.)
3. *House-wide DoS, with a crash* (`f2`). `light.turn_on` with `area_id: living_room` or `entity_id: all` **hangs 5 s (= call_timeout) and returns an error** for the user, even though the demo lamp did turn on. `dispatch` does `join_all` then `r?` (`entity_services.rs:183-184`).
4. *House-wide DoS, without a crash* (`f2b`). The handler sleeps via WASI clocks (see L7) for just under `call_timeout`. Three concurrent `light.turn_off {entity_id: all}` calls completed at **4 s, 8 s and 12 s**, because they are serialized through the plugin's mailbox. Restarts stayed at **0**, so the plugin is never disabled. With defaults (30 s timeout, 256-slot mailbox) each house-wide call can be held about 29 s, and queued calls stack up. A *legitimate* plugin that makes such a call also blows its own export timeout, which includes host time, and crashes. So neighbouring plugins notice too.

**Fix**
- Make entity domains part of the manifest (for example `"entity_domains": ["climate","sensor"]`), show them at consent, and enforce them in `entity_register`. Treat `lock`, `alarm_control_panel`, `cover` (garage), `person`, `device_tracker` and `camera` as sensitive.
- When forwarding a call to an owner whose entities were only reached through `all`/area/device expansion, consider stripping secret fields (`code`). At minimum, document that every owner sees the full data.
- Bound per-owner latency in `dispatch`: give each owner a timeout well below the caller's, and return partial success instead of failing the whole call.
- Give `ActorHandle::handle_service_call` (`manager.rs:294`) its own timeout, and don't queue more than a few calls per plugin.
- Let the user approve `suggested_area` on first assignment, or at least never move devices into an existing area silently.
- Reserve well-known object ids until the real integration claims them, or require user confirmation for the first claim of a domain.

---

## Medium

### M1. Re-entrancy guard bypassed through service data (docs claim refusal)
**Where**
- Host: `runtime.rs:337` checks only `call.target_entity_ids`.
- Bridge: `bridge.rs:473-480` also checks only `target_entity_ids`.
- Core then merges `data["entity_id" | "area_id" | "device_id"]` (and `all`) into targets (`service.rs` `call()` → `resolve_targets`).

**Claim broken.** docs/plugins.md: "A plugin calling its own service (or an entity service on its own entity) is refused rather than deadlocking." README: "A plugin can't call ... entity services on its own entities (no re-entrancy deadlocks)."

**Proof** (`f1`). `services::call("light","turn_on", {"entity_id": <own light>}, &[])` hung 5.00 s, then the plugin was killed ("call timed out (wall clock)") and restarted. `{"area_id":"living_room"}` does the same. Combined with H2 this is the primitive behind house-wide DoS.

**Fix.**
- Resolve targets in the bridge before the call: call `runewatt.services.resolve_targets(domain, merged_data)`, intersect the result with the plugin's owned entities, and refuse or filter if they overlap.
- Or reject target keys in `data` from plugins entirely, which forces the typed `target_entity_ids`.
- Also detect cross-plugin cycles with a per-call "call stack" of plugin ids in the context, instead of relying on timeouts.

### M2. Free own-domain events plus unrestricted domain names allow spoofing core events
**Where**
- `policy.rs:118-123`: any event equal to `<domain>` or `<domain>_*` is free.
- `manifest.rs:13-22`: `RESERVED_DOMAINS` omits `call`, `entity`, `device`, `area`, `service`, `component`, `core`, `state`, `automation`, `script`, `themes`, `panels`, `lovelace`, `user`, `floor`, `label` and others.
- `bridge.rs:408-415` blocks only `state_changed`.

**Proof** (`f4`). With `domains: ["call","entity"]` and no `events:fire` grant, the plugin fired `call_service {domain: lock, service: unlock, ...}` and `entity_registry_updated {action: remove, entity_id: light.ceiling}`. An admin WS subscriber received both. Automations and Node-RED flows reacting to `call_service`, UIs reacting to registry events, and audit trails can all be fooled. The events also carry the *calling user's* `user_id` through `Context::child` (L12).

**Fix.**
- Reserve every HA core and built-in integration domain prefix.
- Better: make own-domain events require an exact `<domain>_` prefix *and* reject any event type in a core list (`call_service`, `service_*`, `component_loaded`, `core_config_updated`, `*_registry_updated`, `homeassistant_*`, `state_*`, `automation_*`, `script_*`, `user_*`, ...) unless explicitly granted.
- Show `domains` on the consent sheet.

### M3. "Updates that ask for more stop for re-consent" is not implemented in any shipped path
**Where**
- `crates/runewatt-pkg/src/install.rs:199-230`: `Installer::update` is the only re-consent logic and is **never called** (grep: no callers in runewatt-server, the `rwp` CLI or the WS API).
- Upgrades go through `install_bytes` / `install_from_index`, which replace the lock entry with whatever approvals the caller passes. `runewatt-server plugin install new.rwp --grant-all` and `rwp install --approve-all` silently grant anything new.
- Even `update` compares capability **strings** only.

**Proof** (`pkg.rs::update_widens_network_allowlist_without_reconsent`). v1 has `network:http` and `allow: [api.weather.gov]`. v2 keeps the same capability string but has `allow: ["*.attacker.example","*.amazonaws.com"]`, `allow_insecure_http: true` and new domains `call`/`entity` (M2). `update()` succeeds with no `NeedsApproval`.

**Fix.**
- Define a consent fingerprint: capabilities, network.allow, allow_insecure_http, domains, entity_domains (H2) and limits.
- Store it in the lockfile and refuse to load or replace when it widens without explicit approval, on every path: `install_bytes`, the CLI and WS `install`.
- Make the UI show a diff on upgrade.

### M4. HTTP proxy from the environment disables the private-address protection
**Where.** `crates/runewatt-server/src/plugins/http.rs:76-83`. The SSRF/rebinding protection exists only as the custom DNS resolver (`PublicOnly`). reqwest uses `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY` from the environment by default, and when a proxy is in use the target name is never resolved locally. The module comment says "unless ... an explicitly configured HTTP(S) proxy", but nothing is configured explicitly; it comes from the environment. README and docs state the protection without a caveat.

**Proof** (`proxy.rs`). With `HTTP_PROXY` set, a fetch of `http://router.internal.example/admin` reached the proxy (`GET http://router.internal.example/admin HTTP/1.1`) and returned 200, even though the name does not resolve at all. A corporate or Docker egress proxy will happily resolve internal names to RFC 1918 addresses.

**Fix.**
- Call `.no_proxy()` on the builder.
- If proxy support is wanted, make it an explicit config option, and document that the proxy then becomes the enforcement point (or use CONNECT only after resolving and checking the IP locally, then connect by IP with SNI/Host set).

### M5. The consent model understates what some grants mean
**Where**
- `crates/runewatt-pkg/src/capability.rs:118-121` (`is_sensitive`).
- `web/src/plugins/types.ts:95-96`.
- `bridge.rs:417-435`: subscriptions are not filtered by `entities:read`.

**Problems**
- `events:subscribe:state_changed` delivers **every** entity's full state, which is equivalent to `entities:read:*`. Yet it is shown as "Receives state_changed events", medium risk, and not sensitive. The example thermostat asks for it to "follow an outdoor sensor"; `entities:read:sensor.outdoor` exists for that purpose but is pointless when `state_changed` is granted.
- `events:subscribe:call_service` delivers all service data, alarm and lock codes included, and is not flagged.
- `events:fire:*` / `events:fire:call_service` is shown as "low risk".
- The consent sheet never shows `domains` (M2), entity domains (H2) or `allow_insecure_http`.

**Fix.**
- Filter `state_changed` (and `state_reported`) events by the plugin's `entities:read` globs, both in the bridge and as defence in depth in the host.
- Strip or flag secret-bearing events.
- Mark these grants high-risk in both `is_sensitive` and the UI.
- Show domains, entity domains and plain-HTTP on the consent sheet.

### M6. Memory cap is per linear memory, up to 4×, and tables are uncounted
**Where.** `runtime.rs:173-180`: `memory_size(cap)` is enforced per memory (wasmtime docs say so), while `.memories(4)` is a per-store count. Multi-memory is enabled by default in wasmtime 51, and a component can also contain several core modules, each with its own memory. `table_elements(200_000)` × `tables(64)` is extra host memory outside the cap.

**Proof** (`memcap.rs`). Same `StoreLimits` as `PluginState::new` with a 16 MiB cap: 4 memories each grew to 16 MiB, **64 MiB in total**.

**Fix.**
- Track the *sum* in `TrackedLimits::memory_growing`: keep `total` and deny when `total + delta > cap`.
- Set `memories(1)` (or a small number) plus `tables(≈4)`.
- Report the real limit in the UI.

---

## Low

- **L1. `is_public` gaps** (`http.rs:19-47`). Missing:
  - NAT64 `64:ff9b::/96` and `64:ff9b:1::/48`, which reach IPv4 private hosts on DNS64 networks;
  - 6to4 `2002::/16` with an embedded private v4;
  - IPv4-compatible `::a.b.c.d`;
  - site-local `fec0::/10`;
  - `240.0.0.0/4`, `192.0.0.0/24`, `192.88.99.0/24`, `100::/64`.

  Fix: use an allowlist of global-unicast ranges, or a vetted crate such as `ip_network`/`ipnet` with `is_global`-equivalent logic, and decode embedded IPv4.
- **L2. Storage I/O blocks the async runtime and the quota undercounts** (`plugins/storage.rs:53-83`).
  - Every `set`/`delete` clones the whole map, re-serializes up to about 21 MB of base64 JSON and calls `std::fs::write` synchronously on a tokio worker.
  - The host (`runtime.rs:365-377`) also calls `storage_get` (which clones up to a 1 MiB value) on every set.
  - Per-key overhead (BTreeMap nodes, JSON quoting) is not counted, so a large number of tiny keys costs host RAM far beyond the quota. All plugins' stores stay cached forever.
  - Measured (`f6`): WS ping p-max went from 0.3 ms to 5–11 ms while one plugin rewrote its store. Each writer holds one worker of two.

  Fix: run in `spawn_blocking`, use an append-log or per-key files, count per-key overhead (for example +64 B), and rate-limit writes.
- **L3. Bridge subscription task leak** (`bridge.rs:417-435`). Each `subscribe` spawns a task pushed into `subs[plugin]`. `unsubscribe` only aborts the host-side forwarder (`runtime.rs:314-319`), and the bridge task exits only when the *next matching* event fails `try_send`. A subscribe/unsubscribe loop on a rarely fired type (for example an own-domain glob) piles up tasks and broadcast receivers that wake on *every* bus event, until the plugin stops. `max_subscriptions` counts only the live ones. Fix: `select!` on `tx.closed()`, and have `unsubscribe` reach the bridge.
- **L4. Provenance UI shows self-asserted identity next to "Signed"** (`plugins/mod.rs:151-183`, `ProvenanceBlock.vue:17-24`).
  - `publisher` is `manifest.authors[0]`, and "(source: …)" is `manifest.repository`. Both are written by the packager, not tied to the signer.
  - `f5`: a package signed by the key "reviewer" is shown as publisher **"Signify / Philips Hue (official)"** with "Signed" and "source: github.com/home-assistant/core".
  - `verified` for installed plugins comes from `LockEntry.signed_by` snapshotted at install time, not the current trust store.
  - The compact badge says "Unsigned package" for packages that are signed by an untrusted key.

  Fix: show the signer key name as the publisher, label manifest fields as "claimed", and recompute `verified` at load.
- **L5. Index entries are not bound to the manifest** (`install.rs:184-195`). An index entry for id A / version X can point to a correctly signed package with manifest id B / version Y. The install then replaces B's lock entry (grants included), which also works as a disguised downgrade. Proof: `pkg.rs::index_entry_id_not_bound_to_manifest_id` asked for `io.github.alice.weather@9.0.0` and installed `io.github.alice.door_lock@0.0.1`. `Source::File{path}` is also unvalidated (absolute paths and `..` are accepted). Fix: require `manifest.id == entry.id && manifest.version == v.version`, and validate file paths.
- **L6. `trust add` path traversal, and key_id not verified** (`plugins/mod.rs:664-672`). It writes `trust/<key_id>.pub.json` with `key_id` taken verbatim from a downloaded file. Proof: `key_id: "../../escaped"` wrote `cfg/escaped.pub.json`. The `key_id` is never checked against `sha256(public_key)`, and a file can claim `scopes: ["*"]`; scopes are printed only after the file is written. Fix: recompute the key_id, refuse `*` scopes without `--i-understand`, and confirm scopes before writing.
- **L7. README is wrong about clocks** (README:99, "no ... clock beyond the host API"). `wasmtime_wasi::p2::add_to_linker_async` plus the default `WasiCtx` (`runtime.rs:165-172`) expose real `wasi:clocks` (wall and monotonic, including sleep/poll) and `wasi:random`. The PoC uses `std::thread::sleep` (f2b). That enables fuel-free stalling and high-resolution timers for side channels. Fix: install a coarse clock and fake sleep through `WasiCtxBuilder::wall_clock/monotonic_clock`, or don't link `wasi:clocks`; and correct the doc. Separately, CPU % counts sleeping as busy.
- **L8. CSP `connect-src 'self' ws: wss:`** (`runewatt-api/src/lib.rs:71-73`) allows WebSockets to any host, so XSS can exfiltrate the token stored in localStorage. Use `'self'` only; same-origin `ws:` is covered by `'self'` in modern browsers.
- **L9. WS sessions outlive token revocation.** The principal is captured at auth time (`ws.rs:130-142`). Revoking a token does not close existing sockets; HA does close them.
- **L10. `LoginLimiter` map grows without bound** with many source IPs (IPv6), and bans everyone behind a reverse proxy, because there is no trusted-proxy configuration (`auth.rs:194-248`).
- **L11. The bridge's net policy is not grant-aware** (`plugins/mod.rs:302-305`). It is set from the manifest even when `network:http` is not granted, so the "second check" is not independent of the host's.
- **L12. Context inheritance.** `Context::child` copies `user_id` (`runewatt-core/src/context.rs:24-26`). Plugin service calls and events made while serving a user's call are attributed to that user, which is a confused deputy once per-user permissions exist. Consider a system/plugin user id with `parent_id` linking.

---

## HA protocol fidelity (spot checks)

**Matches HA**
- State JSON key order and `last_reported`.
- `last_changed`/`last_updated`/`last_reported` rules, including force_update and the `state_reported` path.
- `subscribe_entities` initial `a`, and `c` diffs that are byte-for-byte HA's `_state_diff` (`lc` vs `lu`, context string vs dict, `-` attribute removals), plus `r`.
- `lu` omitted when equal to `lc`.
- WS `id_reuse`, `unknown_command`, `not_found`, `service_validation_error`, `home_assistant_error`.
- REST 201 + `Location` on create.
- Admin-only POST `/api/states` and `/api/events`.
- Non-admin `subscribe_events` allowlist.

**Divergences**
- **F1.** Area- and device-targeted calls include entities with `entity_category` (config/diagnostic) or `hidden_by` (`runewatt-core/src/service.rs:296-310`, which filters only `disabled_by`). HA's `async_extract_referenced_entity_ids` skips both for indirect references. This makes "turn off the kitchen" toggle config switches.
- **F2.** `state_reported` is delivered to match-all subscribers (`event.rs:98-100`, Subscription has no exclusion). HA excludes `EVENT_STATE_REPORTED` (and `homeassistant_close`) from `MATCH_ALL`. Admin `subscribe_events` with no type, and plugins with `events:subscribe:*`, get a stream HA never sends.
- **F3.** `floor_id`/`label_id` count as "a target was given" but resolve to nothing, so the call silently affects zero entities instead of erroring (documented as "not yet", but silent).
- **F4.** Demo-mode UI data (`web/src/plugins/mockRegistry.ts`) shows "Verified build ... recorded in the public transparency log (entry 148,220,913)". The backend cannot produce this (Sigstore is roadmap). It is fine as a mock, but screenshots taken in `?demo` overstate what ships.

---

## Checked and found solid

- **wasm sandbox**:
  - no preopens/env/args;
  - `allow_tcp/udp/ip_name_lookup(false)`;
  - `wasi:http` not linked;
  - fuel with async yield, plus a wall-clock timeout per export;
  - trap → instance discarded, restart with backoff, disabled after N failures;
  - stale timers are not delivered to new instances (unique ids);
  - the actor answers callers on crash.
- **Ownership**: `update`/`remove` are checked in both the host (`owned` set) and the bridge (`entities` map). Platform = plugin id, so `unique_id`s are namespaced per plugin and cannot be squatted across plugins. Device identifiers are namespaced `(plugin_id, id)`. Registry id generation avoids state-only ids. No path found to write another plugin's or the demo's entities.
- **Service registration**: restricted to declared domains, refuses router entity-service names, refuses names owned by others or already present.
- **Service-call capability checks** are on `domain.service`. The router drops targets whose domain differs from the call domain, so `light.turn_on` cannot reach `lock.*` entities. `homeassistant.*` fan-out is not implemented, and that domain is reserved.
- **HTTP**:
  - redirects disabled;
  - the allowlist is checked in both layers (with trailing-dot normalisation);
  - the resolver filters, and connections use only the filtered addresses (no rebinding TOCTOU) when no proxy is set;
  - IP literals are checked;
  - URL credentials are refused;
  - the body is capped while streaming;
  - no transparent decompression;
  - hop-by-hop and `Host` headers are refused.
- **Storage**: keys are map keys, never paths. The plugin id is sanitized for the directory. Writes are atomic with 0600/0700 modes.
- **Packages**:
  - every file is pinned by sha256;
  - unpinned and duplicate entries, traversal, symlinks and bombs are refused (reads capped regardless of headers);
  - the component header is checked;
  - the manifest uses `deny_unknown_fields`;
  - ed25519 `verify_strict` with domain separation;
  - an invalid signature from an *unknown* key still fails;
  - out-of-scope trusted keys don't count.
- **Load path**: the server re-reads the store file, checks its sha256 against the lockfile, then re-verifies the signature on the **same in-memory bytes** it loads, so there is no verify/load TOCTOU. The component cache is keyed by manifest digest, which pins the wasm. Without `--allow-unsigned`, entries installed with `--allow-unsigned` fail to load. A trust store that fails to read means an empty store (fails closed).
- **API auth**:
  - every REST route has an `Authed`/`Admin` extractor, and the `/api/{*rest}` catch-all also requires auth;
  - WS authenticates in-band with a 10 s timeout and a ban check;
  - tokens are 256-bit, stored as SHA-256, looked up by digest (comparing hashes of the secret gives no useful timing oracle);
  - all `runewatt/plugins/*` commands and `subscribe` check `is_admin`;
  - CORS is off by default;
  - body and WS message limits are in place;
  - slow WS consumers are disconnected;
  - no `v-html`/`innerHTML` in the UI.
- **README test count** (42) is accurate, and the suite passes.
