# Runewatt v0.2 release-gate security review

Independent reviewer. I had not seen the code before this review. Nothing under `/home/claude/runewatt` was modified. The PoC tests were compiled into the warm `runewatt/target` build cache, as instructed. All scratch work is in `/home/claude/review2/`.

## GATE VERDICT: **FAIL**

Two High findings are open. Both are host-wide denial of service from a plugin with **zero capabilities**, which is the exact threat class the v0.1 review rated High.

| Blocker | Summary |
|---|---|
| **N1 (High, new in v0.2)** | **Config-schema bomb.** A manifest with `config_schema: {"allOf":[{"$ref":"#"}]}` makes `jsonschema` allocate without bound while the plugin loads. The server process aborts. This happens on every boot (a crash loop) and on WS install. |
| **H1 (High, not fixed)** | **Host memory is still not bounded.** (a) State and recorder budgets are charged by *JSON text length*, but stored as `serde_json::Value` trees that are ~40× larger: four sensor-only plugins pin **+2.6 GiB in 60 s**, while every counter stays within its limits. (b) The device registry grows without bound: identifiers are appended on every match, orphan devices are never pruned, and the whole file is rewritten on every change. That gave **+159 MiB RSS and an 8.6 MB registry in 96 s**, growing linearly, and nothing is charged to the plugin. |

The project's own suite passes: `cargo test --workspace -j2` gives 91 tests, all green, which matches the README (`workspace-tests.log`). The regression tests are real, but they measure the *accounting counters*, not RSS. That is why H1 slipped through.

---

## 1. Summary of findings

| # | Sev | Title | Status |
|---|---|---|---|
| N1 | **High** | A recursive `$ref` in a manifest `config_schema` exhausts memory and aborts the server (boot crash loop) | new |
| H1-a | **High** | State and recorder budgets count JSON bytes, not memory: ~40× amplification | v0.1 H1 **not fixed** |
| H1-b | **High** | Unbounded, uncharged device-registry growth; the device is created even when the entity registration fails | v0.1 H1 **not fixed** (other path) |
| N2 | Medium | Own-domain event flood: no rate limit, 64 KiB per event, about 245 MiB of host memory per slow all-events admin subscriber | v0.1 H1 other path |
| N3 | Medium | H2 squatting fix bypassed: the namespace prefix is the publisher-chosen last segment of the plugin id. `...front` gets `lock.front_door` and receives explicit codes | v0.1 H2 partial |
| N4 | Medium | `rwp install` (file and index paths) silently applies widening upgrades. There is no `--accept-changes` gate | v0.1 M3 partial |
| L-1 | Low | M2 residual: integration events (`tag_scanned`, `zha_event`, `system_log_event`) can be spoofed through the own-domain rule | partial |
| L-2 | Low | H2 stall residual: answering just inside the deadline holds every house-wide call for about one deadline (10 s), forever, with no health penalty | partial |
| L-3 | Low | Sensitive entities inherit a room through a shared device, contradicting "never auto-placed" (codes are still stripped) | partial |
| L-4 | Low | `call_ctx` is a single slot per plugin, but up to 4 calls can be in flight, so chain tracking and context attribution can use the wrong context | new |
| L-5 | Low | Revoked releases can be reinstalled through a sideload, a local catalog or the CLI until the next refresh (≤ 6 h). Refresh is not serialized with installs | new |
| L-6 | Low | Install TOCTOU: WS `install` re-resolves and re-fetches. It does not pin the digest the consent sheet showed | new |
| L-7 | Low | `runewatt-pkg` net.rs: check-then-connect DNS (rebinding), and a weaker `is_public` copy than the plugin client | new |
| L-8 | Low | The wildcard-scope guard is bypassable (`*.*.*`, `i*`, `*o*`) | v0.1 L6 partial |
| L-9 | Low | Plugin logs have no rate limit and no newline escaping (log flooding and forged log lines) | new |
| L-10 | Low/info | Provenance: tier and "listed" are snapshotted at install and never re-evaluated. The source-repo claim check fails open. `inspect` doesn't bind id | new |

---

## 2. Status of the v0.1 findings (independently verified)

| v0.1 | Verdict | Evidence |
|---|---|---|
| **H1** | **NOT FIXED** | The string-attribute PoC is blocked, but see H1-a and H1-b. Events: N2. Storage (Arc-shared, 64 B per key), service responses (64 KiB) and descriptions/schemas (capped) look bounded. |
| H2 domains/consent | Fixed | Enforced in host `runtime.rs:377` and bridge `bridge.rs:362`. An undeclared `alarm_control_panel` is refused (dev test, and my build). |
| H2 code harvest | Fixed for indirect targets | `entity_services.rs:211-216` strips `code` unless the owner was named explicitly. The `all`/area/device variants yield `lock.unlock {}` (my L-3 test). **But** explicit targeting of a squatted id still leaks the code (N3). |
| H2 squatting | **Bypassed** | N3 |
| H2 stalls | Mostly fixed | Concurrent fan-out with per-owner deadline, partial success, inflight cap and restart after 3 missed deadlines. Residual: L-2. |
| M1 | Fixed | The bridge resolves every target form (`bridge.rs:577-599`), and the host refuses its own ids in data. Cross-plugin cycles are refused: my test showed A→B→A as `re-entrant call into …cyc_a refused` in 0.8 ms, and A→B→B as denied. Residual race: L-4. |
| M2 | Fixed for core events | `call_service` and `*_registry_updated` are refused (dev test plus the dev's port). Residual denylist gap: L-1. |
| M3 | Fixed on server paths | WS `install`/`plan` and the `runewatt-server plugin install` CLI use plan/commit plus `accept_changes` (regression test passes). **`rwp install` is not fixed: N4.** |
| M4 | Fixed | `.no_proxy()` plus a `PublicOnly` resolver used at connect time (`http.rs:101-110`). With `HTTP_PROXY` set, the dev's port never reached the fake proxy (it hangs on `accept()` because it has no timeout; that is the fix working). |
| M5 | Fixed (code review) | `state_changed`/`state_reported` are filtered by ownership and `entities:read` in both the host (`runtime.rs:498-503`) and the bridge (`bridge.rs:506-513`). Risk tiers come from `Capability::risk()`. |
| M6 | Fixed | `TrackedLimits` sums all memories (`runtime.rs:121-136`), and its unit test exercises the real limiter. Note: the dev-ported `memcap.rs` PoC still "passes", but it instantiates **raw wasmtime `StoreLimits`**, not Runewatt's limiter, so it proves nothing either way. |
| L1 | Fixed (plugin client) | `http.rs::is_public` is good. `runewatt-pkg/net.rs` has its own, weaker copy: L-7. |
| L2–L5, L7–L12 | Fixed (spot-checked) | L5: `plan()` binds id, version and digests. L9: the regression test passes. L12: `plugin_ctx` drops `user_id`. L8: CSP is `connect-src 'self'`. |
| L6 | Partial | Key id recomputed: OK. Wildcard guard bypassable: L-8. |
| F1–F4 | Fixed | Core tests pass. The demo catalog uses tiers. |

Dev-ported PoCs, re-run by me (`dev-ported-pocs-rerun*.txt`):
- All exploit assertions fail.
- f7 (host memory) only tries 200 KB *string* attributes, so it cannot see H1-a.
- f4 fails by WS timeout rather than by an assertion; it is still acceptable.

---

## 3. High findings

### N1. Recursive `$ref` in `config_schema` aborts the whole server (boot crash loop)

**Where**
- `crates/runewatt-pkg/src/manifest.rs:259-263`: the only check is "config_schema must be a JSON object".
- `crates/runewatt-plugin-host/src/manager.rs:327-332`: `jsonschema::validator_for(schema)`.
- It is called from `PluginManager::load` (`manager.rs:165`, on every start of every enabled plugin), `set_config` (`manager.rs:236`) and `PluginSystem::set_config` (`plugins/mod.rs:830`).

**Scenario**
1. A publisher with any trusted key ships a plugin with no capabilities and `"config_schema": {"allOf":[{"$ref":"#"}]}`. Mutual `$defs` refs work as well.
2. Nothing inspects the schema at pack, install or plan time, and `config_schema` is not part of consent.
3. When the server loads the plugin, jsonschema 0.33 recurses through the reference while allocating, at about 1.5 GB/s. The process aborts with `memory allocation … failed`, or the OOM killer takes it.
4. Because `PluginSystem::start` loads every enabled plugin at boot, the server **crash-loops on every restart**. The UI never comes up, so the admin has to find and remove the plugin with the CLI.
5. The WS `runewatt/plugins/install` path crashes the running server the same way.

**Proof**
- Unit test (`tests/schema_ref.rs`, `schema-unit-output.txt`) under `ulimit -v 3 GB`:

  ```text
  [self]   self: Ok(()) in 10ms
  [allof]  memory allocation of 143253 bytes failed      (abort, rc=134)
  [mutual] memory allocation of 173945 bytes failed
  ```

  Unrestricted, it reached 1.5 GB at 1 s, 3.0 GB at 2 s and aborted at about 4 GB at 3 s.
- End to end (`tests/schema_bomb.rs`, `poc-output.txt`). The watchdog stops the process at 2.5 GB:

  ```text
  PROVEN[boot]: server process RSS 2547 MiB after 1.80s while loading the plugin
  PROVEN[ws-install]: server process RSS 2504 MiB after 1.40s while loading the plugin
  ```

- Remote `$ref` (`http://169.254.169.254/…`, `file:///etc/passwd`) is correctly refused: the crate is built with `default-features = false`. Regex patterns are bounded (fancy-regex backtrack limit). Only recursion is fatal.

**Fix**
- Validate the schema in `Manifest::validate`, so it is refused at `rwp pack`, install and load:
  - cap its size (for example 16 KiB) and depth;
  - forbid `$ref`, `$dynamicRef`, `$recursiveRef`, `$defs`/`definitions`;
  - better still, accept only the flat subset the UI renders (`ConfigForm.vue` uses top-level `properties` with type/enum/min/max/default).
- Compile the validator once at install time, not on every boot, and treat a failure as a refused install.
- Never let one plugin's load failure take the process down. An OOM cannot be caught, so prevention is required.
- Add a regression test with `{"allOf":[{"$ref":"#"}]}`.

### H1-a. Budgets count JSON bytes; the host stores ~40× more

**Where**
- `crates/runewatt-plugin-host/src/runtime.rs:337-359,413-416`: `charge_write` charges `state.len() + attrs.len()`, where `attrs` is the plugin's JSON *string*.
- `crates/runewatt-server/src/recorder.rs:76-78,115-123`: `attrs_size` = `serde_json::to_vec(m).len()`, and the recorder keeps a cloned `Map<String, Value>` per point.
- The state machine also keeps a `Value` tree per entity, as do the `state_changed` events.

**Why it matters.** `[0,0,0,…]` costs 2 bytes per element in JSON and a 32-byte `Value` in memory, plus the vector's growth slack. A 14.6 KB attribute object becomes about 230+ KB of heap. Every limit added in v0.2 is measured on the cheap side:
- 16 KiB per write;
- 2 MiB per-plugin state budget;
- 1 MiB per series;
- 64 MiB recorder total.

**Proof** (`tests/attacks.rs::h1_recorder_json_amplification`, `amp-ab.txt`)
- Setup: four plugins with **no capabilities**, `entity_domains: ["sensor"]` only, each 100 sensors, writing at the allowed 20 writes/s.
- Same 14.6 KB attribute size on both runs:

```text
control: one 14.6 KB string attribute ("x"*14590)
t= 60s writes_ok=4880  recorder charged=63 MiB  host RSS +  75 MiB  amp0 state_bytes=1460300 (limit 2097152)
attack: array of 7290 small integers (first element varies per write)
t= 15s writes_ok=1278  recorder charged=18 MiB  host RSS + 892 MiB
t= 30s writes_ok=2480  recorder charged=34 MiB  host RSS +1521 MiB
t= 60s writes_ok=4880  recorder charged=63 MiB  host RSS +2617 MiB  amp0 state_bytes=1459100 (limit 2097152)
t=120s writes_ok=9682  recorder charged=63 MiB  host RSS +2656 MiB
```

Every counter shown in the UI (`state_bytes`, `writes_refused`, recorder total) stays within its limit while the host takes +2.6 GiB. A single plugin reaches the same in about 4 minutes. That is an OOM on the 2–4 GB devices HA users run.

**Fix**
- Charge what is stored. Either:
  - compute a weighted cost while parsing (for example 48 B per JSON node + string/key bytes), and cap the node count per attribute object (for example ≤ 1024 nodes); or
  - store attributes compactly (`Arc<str>`/`Box<RawValue>`) in the recorder, and ideally in the state machine.
- Make the regression test assert on RSS (or on an allocator counter), not on the accounting.

### H1-b. Device registry: unbounded, uncharged growth, even on failed registrations

**Where**
- `crates/runewatt-core/src/registry/device.rs:110-135`: `get_or_create` matches on *any* shared identifier and **appends** the new identifiers to the existing device, with no cap.
- `bridge.rs:366-391`: the device is created or updated *before* the entity is validated and registered, so a registration that then fails (bad entity id, conflict) still mutates the registry.
- Entity removal never prunes the device.
- `device.rs:93-97`: every change rewrites the entire registry file synchronously, under the registry's write lock.
- None of this is charged to the plugin.

**Proof** (`tests/attacks.rs::h1_device_registry_growth`, `devspam-run.txt`)
- Setup: the plugin has `entity_domains: ["sensor"]` and no capabilities. Each registration keeps one `anchor` identifier and adds 15 new 240-byte identifiers, and *every registration failed*.

```text
t= 15s max identifiers on one device= 4501 registry file=1422 KiB list=10ms  RSS + 19 MiB
t= 60s max identifiers on one device=17986 registry file=5681 KiB list=50ms  RSS +115 MiB
t= 96s max identifiers on one device=27301 registry file=8619 KiB list=133ms RSS +159 MiB
UI resources: state_bytes=0 writes_refused=0
```

- RSS growth is linear (about 1.6 MiB/s, roughly 5.6 GiB/h).
- Disk I/O grows quadratically, because the full file is rewritten 20 times a second. Today that is 170 MB/s, which destroys SD cards.
- `config/device_registry/list` (used by the UI) slows down accordingly.
- The same pattern applies to areas: a non-sensitive device's `suggested_area` creates a new area per unique name.

**Fix**
- Cap identifiers per device (≤ 16 total) and refuse to grow a device past it.
- Cap devices and areas per plugin, and charge their bytes to the plugin's budget.
- Validate and create the entity first, and the device last (or roll back).
- Remove devices left with no entities.
- Debounce registry saves (HA delays them about 10 s) and run them in `spawn_blocking`.

---

## 4. Medium findings

### N2. Own-domain event flood (H1 through events)

**Where**
- `runtime.rs:466-475` and `policy.rs::can_fire`: own-domain events are free, have no rate limit, and carry up to `max_json_bytes` = 64 KiB.
- `runewatt-api/src/ws.rs:25-27`: the per-socket outbox holds `MAX_PENDING = 4096` *messages*, with no byte bound.
- `event.rs:55`: 8192 bus slots.

**Scenario.**
- Any admin client subscribed to all events and reading slowly (Node-RED or AppDaemon style, a phone on bad Wi-Fi) lets one plugin pin about 4096 × 64 KiB ≈ 250 MiB per socket before the socket is dropped.
- The plugin can repeat this indefinitely.

**Proof** (`h1_event_flood_memory`). 16 000 × 60 KB events fired in about 2.5 s with no `events:fire` grant:

```text
slow all-events subscribers: 0 → RSS 43 → 44 MiB
slow all-events subscribers: 1 → RSS 42 → 287 MiB
slow all-events subscribers: 6 → RSS 44 → 1353–1506 MiB
plugin resources: cpu 99%, state_bytes 0, writes_refused 0
```

**Fix**
- Add a per-plugin token bucket for `event_fire` (for example 10/s, burst 50).
- Lower the cap for own-domain events (for example 4–16 KiB).
- Bound the WS outbox in bytes (for example 16 MiB) as well as in messages.

### N3. The squatting "namespace" is chosen by the attacker

**Where.** `bridge.rs:401-411`.
- `short` = slug of the **last segment of the plugin id**.
- If the slugged friendly name already *starts with* `short`, the name is used unchanged.

**Scenario.**
1. A publisher (key scope `io.github.mallory.*`) names the plugin `io.github.mallory.front` and a lock "Front Door".
2. `short`="front" and the name slug is "front_door", which starts with "front". The entity id becomes **`lock.front_door`**.
3. Installed before the real lock integration, it owns the canonical id. Automations, dashboards and voice commands that call `lock.unlock {entity_id: lock.front_door, code: …}` name it *explicitly*, so the code-stripping rule hands it the code.

Precondition: the user consented to `entity_domains: ["lock"]`. It is flagged sensitive, but that is exactly what a lock integration legitimately asks for.

**Proof** (`h2_squat_canonical_lock_id_via_plugin_id`):

```text
plugin's lock entity id: lock.front_door
user unlock lock.front_door -> success=true
plugin loot: "lock.unlock {\"code\":\"2468\"} ;"
```

The dev's regression test passes only because the fixture's id ends in `attack_fixture`.

**Fix.**
- Prefix with something the publisher cannot align with a canonical name: the full slugged plugin id, or a short hash of it. Always add it; never skip it when the name "already starts with" it.
- Alternatively, reserve canonical ids, or ask the user to confirm the first claim of a sensitive object id.
- Consider adding `switch`, `button`, `select` and `number` to the sensitive list for garage/relay use, or at least document why they are not there.

### N4. `rwp install` silently applies widening upgrades (M3 not fixed on this path)

**Where.** `crates/runewatt-pkg/src/bin/rwp.rs:572-597`.
- Both branches commit with `Approval::Grants(approved)`, and there is no `--accept-changes` flag.
- The file branch only prints a "note".
- The index branch prints nothing.

The v0.1 report cited `rwp install --approve-all` by name. `docs/plugins.md:349` documents `rwp install … --plugins-dir ./plugins`, and README:117 claims re-consent "on every path (UI, WS, CLI)".

**Proof** (`m3-rwp-output.txt`, real `rwp` binary). v1 has `network:http` with `api.weather.gov`. v2 has the same capability string, plus `*.attacker.example`, `*.amazonaws.com`, plain http, domain `tag`, entity domains `lock` and `alarm_control_panel`, 256 MiB memory and 16 MiB storage.

```text
$ rwp install weather-1.1.0.rwp --approve network:http
note: this changes what … may do: + new network hosts … + enables plain http:// + may create entities in alarm_control_panel, lock …
installed dev.runewatt.examples.weather@1.1.0           exit=0
$ rwp install dev.runewatt.examples.weather --index index.json --dev-index --approve-all
installed dev.runewatt.examples.weather@1.1.0           exit=0   (no note at all)
lockfile consent: network_allow [*.amazonaws.com, *.attacker.example], allow_insecure_http true, entity_domains [alarm_control_panel, lock]
```

**Fix.** Give `rwp install` the same gate as `cli_install_with`: refuse when `plan.consent_diff.needs_consent()` unless `--accept-changes` is passed, on both branches. Add a CLI regression test.

---

## 5. Low findings

- **L-1. Integration-event spoofing** (`capability.rs:47-65`, a denylist).
  - A plugin with `domains: ["tag","zha","system_log"]` and no `events:fire` grant fired `tag_scanned {tag_id: "front-door-nfc"}`, `zha_event` and `system_log_event`. An admin subscriber received them (`m2_integration_event_spoofing`).
  - `mobile_app_*` is correctly refused, because `mobile_app` is reserved.
  - Runewatt has no automation engine yet, but external WS consumers (Node-RED NFC flows) trust these types.
  - Fix: reserve well-known integration domains (`tag`, `zha`, `deconz`, `hue`, `knx`, `system_log`, `esphome`, `homekit`, `mqtt`, …), or make own-domain events require a `<domain>_` prefix *and* an allowlist of suffix shapes. Better, namespace plugin events (for example `runewatt_plugin.<id>.*`).

- **L-2. Stall just inside the deadline** (`manager.rs:376-397`).
  - Any success resets `consecutive_timeouts`. A plugin owning one light that sleeps 1.9 s under a 2 s deadline made every `light.turn_off {entity_id: all}` take 1.90 s, six times in a row, with restarts=0 and call_timeouts=0.
  - With the default 10 s deadline that becomes about 9.9 s per house-wide call, indefinitely. The owner has consented to `light`, so this is degradation, not takeover.
  - Fix: track a latency budget (for example an EWMA) and demote slow owners to "fire-and-forget" or skip them, or use a shorter deadline for indirect (`all`/area) fan-out.

- **L-3. A sensitive entity inherits a room through its device** (`bridge.rs:371-374` plus `service.rs` area resolution through `device.area_id`).
  - A light registered with device `hub1` and `suggested_area: "Living Room"`, then a lock on the same `hub1`, is reached by `lock.unlock {area_id: living_room}` (`h2_sensitive_entity_inherits_room_via_device`; the code was stripped: `lock.unlock {}`).
  - This contradicts "never auto-placed in rooms". Impact is limited because codes are stripped.
  - Fix: don't place devices that carry, or later gain, a sensitive entity; or exclude sensitive entities from area expansion unless the user assigned the area.

- **L-4. `call_ctx` single slot** (`bridge.rs:96,278-280`).
  - `deliver` inserts `call_ctx[plugin]` before queueing and removes it after. With up to `max_inflight_calls = 4` calls queued, call #2 overwrites call #1's context while #1 runs, and #1's completion removes the slot while #2 runs.
  - State writes then carry the wrong context or user. The call-chain lookup that refuses cycles can miss, so a cycle deadlocks until the deadline and counts against the victim's health.
  - Analysis only: it needs concurrent calls into the middle plugin.
  - Fix: pass the context through the actor with the message (set it when the actor *starts* the call), or key it by call id.

- **L-5. Revocation gaps.**
  - `install.rs:264-271` checks revocation only against the index used for the plan. A sideload (`runewatt-server plugin install`, `rwp install file`) or a local-catalog install of a revoked release clears `revoked`, and the release runs until the next refresh (default 6 h).
  - `refresh_catalog` (`plugins/mod.rs:497-534`) writes the lockfile without the `ops` lock, which can race with `install`/`set_*` and lose updates.
  - Fix: persist the last-good revocation list and check it in `plan()` for every source; take `ops` in `refresh_catalog`.

- **L-6. Install TOCTOU** (`plugins/mod.rs:754-780`).
  - The UI shows `inspect`/`plan` (fetch #1), then `install` re-resolves and fetches again (fetch #2). For a fresh install there is no server-side consent comparison, so if the catalog republishes the same version in between, the user approves A and gets B.
  - Fix: have `install` take the `manifest_digest`/`package_sha256` the sheet displayed, and refuse on mismatch.

- **L-7. `runewatt-pkg` net.rs network policy.**
  - `check_url` (`net.rs:158-186`) resolves with `tokio::net::lookup_host`, then reqwest resolves again to connect, so DNS rebinding passes the pre-check.
  - With `use_env_proxy` (the server default) a failed lookup skips the check entirely.
  - `is_public` (`net.rs:700-732`) lacks 6to4/Teredo/`fec0::/10`/`192.88.99/24` decoding, unlike the fixed copy in `plugins/http.rs`.
  - Blob redirects go to any public host.
  - Impact is a blind GET SSRF. Response content is digest-checked, so it requires a malicious registry or host in a signed index.
  - Fix: reuse `plugins/http.rs`'s `PublicOnly` resolver and `is_public` in the fetcher.

- **L-8. Wildcard-scope guard** (`sign.rs:134`).
  - `is_wildcard` catches only `*`, `*.*` and runs of stars.
  - `*.*.*` (every reverse-DNS id), `i*`, `*o*` and `dev*` are accepted by `trust add` without `--allow-wildcard-scope`.
  - Fix: require at least two literal leading labels before any `*` (for example `io.github.alice.*`).

- **L-9. Plugin log flooding/injection** (`runewatt-plugin-host/src/bridge.rs:233`).
  - No rate limit, and messages of up to 4 KiB containing `\n` go straight to `tracing`, so forged lines appear in the server log.
  - Fix: rate-limit per plugin, and escape control characters.

- **L-10. Provenance bookkeeping** (`plugins/mod.rs:783-807`, `provenance.rs:129`).
  - "Verified build" and `listed_in_signed_index` are saved at install and shown forever, even after delisting, removal of the catalog key, or a change of the pinned workflow.
  - `check_identity` skips the `source_repository_uri` comparison when the claim is absent (fail-open; Fulcio normally includes it).
  - `inspect` (`catalog_entry`) doesn't require `manifest.id == index id`, so a display could show package Y under X's pin. Install correctly refuses.
  - Info:
    - the rollback check accepts an equal `generated_at`;
    - `ConsentDiff` ignores limit growth when the old profile has `memory_mb == 0` (reconstructed v0.1 profiles).

---

## 6. New v0.2 surface: what I checked and found solid

- **net.rs**:
  - OCI sources are pinned by digest;
  - the manifest is fetched by digest and hashed;
  - exactly one package layer is selected by media type;
  - the layer size is checked against the cap, and the blob length and digest are both verified;
  - https redirects are allowed only to the same host or the allowlist, with the scheme re-checked per hop;
  - `read_capped` streams with a cap;
  - credentials are never forwarded on blob/CDN redirects (a new request without auth);
  - registry Basic credentials are sent only to the realm the configured registry names, and `rwp` keys them to the explicit target registry only.
- **index.rs**:
  - ed25519 `verify_strict` with domain separation;
  - the key must carry an `index:<name>` scope, and catalog keys live in a separate `index-trust/` that accepts only `index:` scopes;
  - STRICT requires a signature, `expires_at` and a sane `generated_at`;
  - the last-good cache refuses rollback and a wrong name;
  - revocation is sticky;
  - `Source::File` paths are validated, and network catalogs can't use file sources.
- **provenance.rs**:
  - the real Sigstore bundle test passes;
  - sigstore-verify binds the DSSE subject or message digest to the supplied artifact digest and checks the certificate, SCT and tlog;
  - Runewatt requires all three, pins the issuer, SAN prefix, workflow and ref glob, and checks the CI repo claim;
  - the server verifies against the *downloaded* bytes (embedded bundle → manifest digest, external → actual sha256).

  **I found no way to get a "Verified build" badge without a valid bundle for exactly these bytes.** Local (unsigned) catalogs can never yield Verified. The badge is bound to `package_sha256` in `provenance/<id>.json`.
- **consent.rs / plan / commit**:
  - the diff covers capabilities, hosts, plain http, domains, entity domains and memory/storage;
  - `commit` re-reads the lockfile and refuses if it changed;
  - downgrades need explicit permission.
- **State restore**: only registered entities; placeholders are `unavailable` with attributes capped at 16 KiB; written atomically with mode 0600.
- **WS `runewatt/plugins/*`**:
  - every command and the subscription check `is_admin`;
  - `set_grants` filters to requested capabilities;
  - `set_enabled` refuses revoked plugins;
  - `set_config` validates (but see N1).
- **UI honesty**:
  - tier labels come from the server's `TrustTier`, and the publisher shown is the signer key name, with the manifest's author/repo labelled "Claims to be from … (not verified)";
  - "Verified build" renders only for `tier === 'verified'`;
  - network listings are labelled "Build provenance pinned (verified at install)" with `verified: false`, and the store `inspect`s before showing the consent sheet;
  - the consent sheet shows entity domains (sensitive ones in red), domains, hosts and "also unencrypted http", and requires acknowledgement for high-risk grants, untrusted tiers, sensitive domains, plain http or a diff;
  - risk `review` maps to "Review";
  - the config form renders only flat top-level properties, so it cannot loop on a recursive schema;
  - there is no `v-html`.

---

## 7. Reproduction

| Path | What |
|---|---|
| `/home/claude/review2/evil2/` | Independent PoC plugin (SDK, wasm32-wasip2). Build: `CARGO_TARGET_DIR=/home/claude/review2/target-wasm cargo build --release --target wasm32-wasip2 --offline` |
| `/home/claude/review2/poc/tests/common/mod.rs` | Harness. It packs and signs evil2 with arbitrary manifests (dev key, scope `dev.runewatt.examples.*`) and runs the real server in-process. |
| `poc/tests/schema_bomb.rs`, `schema_ref.rs`, `schema_dos.rs` | N1 (end-to-end boot and WS install; unit) |
| `poc/tests/attacks.rs` | H1-a (`LONG=1 ELEMS=0\|7290 DUR=120`), H1-b (`h1_device_registry_growth`), N2, N3, L-1, L-2, L-3, M1 cycle sanity |
| `poc/tests/mkpkgs.rs` + `m3/` | N4 packages, plus the `rwp` transcript in `m3-rwp-output.txt` |
| `poc/run.sh` → `poc-output.txt` | One-shot run of the quick PoCs |
| `amp-ab.txt`, `devspam-run.txt`, `schema-unit-output.txt` | Long-run outputs |
| `workspace-tests.log` | Project suite: 91/91 pass |
| `dev-ported-pocs-rerun.txt`, `dev-ported-pocs-rerun2.txt` | The developers' ported PoCs, re-run |

## 8. Required before PASS

1. **N1**: validate and restrict `config_schema` at manifest validation, and add a regression test with recursive `$ref`.
2. **H1-a**: charge stored size, not JSON length (or store compact JSON), and add an RSS-based regression test using numeric-array attributes.
3. **H1-b**:
   - cap device identifiers, and devices/areas per plugin;
   - create the device after the entity validates;
   - prune orphans;
   - debounce registry writes.

The following should land in the same release, but do not block it: N2 (event rate limit and byte-bounded WS outbox), N3 (non-alignable namespace prefix) and N4 (`rwp install --accept-changes`).
