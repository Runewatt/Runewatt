# Runewatt: status and handoff (2026-11-28)

This snapshot is **v0.4 work in progress**, built on the v0.3.0 release. It builds, and
`cargo test --workspace` passes **171 of 171** (v0.3.0 had 158). The web app is unchanged since
v0.3.0 (157 unit tests). The v0.4 security work is partly done and **not yet verified**: see
"In flight" below. Last fully verified release: `runewatt-v0.3.0.tar.gz`.

- **Design spec:** `SPEC.md` (the design source of truth; its diagrams are Mermaid, inline)
- **Changes per release:** the GitHub releases (docs/releasing.md)
- **Security reviews:** `docs/reviews/`, with their proof-of-concept code in `notes/`

## Where we are

| Version | State | What it delivered |
|---|---|---|
| v0.1.0 | shipped | HA REST/WS core, wasm plugin host (WIT `runewatt:plugin@0.1.0`), `.rwp` + signing, Vue UI |
| v0.2.0 | shipped | Fixes from 2 review rounds; OCI/https fetch by digest; signed index; Sigstore provenance; config forms |
| v0.2.1 | shipped | Patch: `core.*` registries shared one temp file name (failed saves, cross-written files) |
| v0.3.0 | shipped | Scoped `runewatt_` tokens, OpenAPI + MCP, 5+5 app themes, dashboards, dashboard themes, theme packs |
| v0.4 | **in flight** | Security pass: v0.3 review fixes, fuzzing, wasm module-shape caps, Pulley option, process isolation |

Every release up to v0.3 went through an independent review run as a separate agent that never saw the
code being written. Each review had proofs of concept and a pass/fail gate, and each finding got a
regression test.

## In flight (v0.4): what's done, what's unverified, what's not started

The two workstreams were interrupted when the cloud session ended. Their code is in this tree.
`notes/v0.4-wip-vs-v0.3.0.diff` shows everything that changed since v0.3.0.

**v0.3 review fixes** (findings: `notes/review3/REVIEW-v0.3.md`; PoCs: `notes/review3/poc/tests/`)

| Finding | State in this tree |
|---|---|
| M1: `call_service` events leaked data (a lock code) to limited tokens via area/device targets | Implemented: `runewatt-api/src/event_filter.rs` |
| M2: `plugins:read` exposed plugin config, including secrets | Implemented: secret fields are write-only, `redact_config` in `runewatt-server/src/plugins/mod.rs` |
| M3: `plugins:manage` could grant capabilities beyond its own scopes | Implemented: grants must be covered by the caller's scopes; sensitive domains need admin |
| M4: dashboard confused deputy (targets hidden in `action.data`; garage/valve/button not confirmed) | Implemented: target keys refused in data, sensitive-action rules, provenance notice ("added by …") |
| M5: MCP batch amplification | Implemented: `MAX_BATCH = 8`, 1 MiB batch output cap |
| L1: audit log injection | Implemented: Debug-escaped fields |
| L2: revoking a token left the tokens it minted working | Implemented: `parent_id` stored, revoke cascades to descendants and closes their sessions; unit test |
| L3: a filtered `dashboards:write` token could delete dashboards and overwrite themes; `import` wrote themes before refusing | Implemented: every dashboard and theme write needs `states:read:*`; `import` checks everything first |
| L4: every themes/templates/asset call re-read and re-verified every theme pack | Implemented: verified packs cached until the lockfile, trust store or package store changes (or 5 minutes pass); test counts verifications |
| L5: Rust and TS validators disagreed (U+FEFF, `16.0`, BOM in colors) | Implemented: one definition of blank (JS `trim`) and of whole numbers; shared fixtures run by both |
| L6: area registry unfiltered for limited tokens | Implemented: areas with no readable entity are hidden (unless `registry:read`). The area-target oracle in `check_service_call` stays, documented |
| L7: `ButtonRowCard` trusted the stored `confirm` flag | Implemented: the card also asks for any sensitive service or target; component tests |
| L8: any `mcp` token could churn the session table | Implemented: 8 sessions per token; unit test |
| L9: image `resize` intermediates outside `image::Limits` | Implemented: `thumbnail` (no f32 intermediate); a counting-allocator test holds the 4096² peak under 112 MiB (was 198) |
| PoC rerun and `docs/reviews/v0.3-review.md` ("Fixed after the review" table) | Done in v0.3.6: every finding's PoC now fails, and the validators report 0 disagreements (output in `notes/review3/poc-rerun.txt`). The two timing PoCs ran on a cloud runner: L4 is 227 µs per call (4.7× a ping, was 80×); the M5 batch is refused in 6.6 ms |
| Screenshots of the new UI (provenance notice, secret fields, token lineage) | Done in v0.3.10: in `docs/reviews/v0.3-review.md`, taken on a cloud runner (`screenshots.yml`). The tokens page now shows lineage, and revoking a parent says what else it revokes |

**Fuzzing, module caps, Pulley**

| Item | State |
|---|---|
| 12 cargo-fuzz harnesses in `fuzz/`, `scripts/fuzz.sh` | Run on cloud runners (`.github/workflows/fuzz.yml`, 15 min per target, weekly). First run: one panic, in theme `contrast()`, fixed with a regression input; the rest clean. Results in `docs/security.md` |
| Wasm module-shape caps (`runewatt-pkg/src/wasm_shape.rs`, enforced at load) | Measured (`measure.yml`): all 25 examples use under 2% of every cap. Left as they are until polyglot (JS/Python) components can be measured |
| `--plugin-engine cranelift\|pulley` | Measured: both suites pass on both engines; Pulley is 3.8–4.9× slower per call and 15.8× on CPU-bound work |
| `docs/security.md` (single security overview) | Updated: reviews, scoped tokens, module caps, engines, fuzzing |

**LAN extension and integrations** (merged from the `proto-runewatt-plugins` prototype)

| Item | State |
|---|---|
| `runewatt:lan@0.1.0` (`wit/lan/v0.1.0`, `crates/runewatt-lan`, host + server wiring) | Implemented; safety rules attacked by `tests/lan_safety.rs`. **Not independently reviewed.** |
| `runewatt:udp@0.1.0` (`wit/udp/v0.1.0`, same session as runewatt:lan) | Implemented (v0.3.74); rules covered by `runewatt-lan` unit tests against fake devices. **Not independently reviewed, not tried on a real network.** |
| `runewatt:ble@0.1.0` (`wit/ble/v0.1.0`, `crates/runewatt-ble`, same session as runewatt:lan) | Implemented (v0.3.80); grants covered by `runewatt-lan` unit tests against fake devices. The BlueZ backend compiles but **has never run against a real adapter**. **Not independently reviewed.** |
| `runewatt:serial@0.1.0` (`wit/serial/v0.1.0`, `crates/runewatt-serial`, same session as runewatt:lan) | Implemented (v0.3.132); grants, port ownership and the radio sticks covered by `runewatt-lan` unit tests against fake ports. The `serial2` backend compiles for Linux, Windows and macOS but **has never opened a real port**. No plugin uses it yet. **Not independently reviewed.** |
| 39 integration plugins + `hello` | Build, pack and pass their harness tests against fakes. **Most not tried on real devices** (status per plugin in `docs/integrations.md`) |
| `crates/runewatt-plugin-harness` | All tests pass |
| LAN agent sidecar, interface pinning (`docs/lan-deployment.md` option C) | Designed, not built |
| Web settings (`runewatt/settings/*`, Settings pages with search; flags are starting values) | Implemented; Rust and web unit tests. **Not yet looked at in a browser against a live server** |

**Plugin API**

| Item | State |
|---|---|
| `runewatt:plugin@0.2.0` (WIT, host `v0_2.rs`, SDK 0.2, harness, all plugins migrated) | Implemented; workspace and harness tests pass. Decisions in `docs/plugin-api.md` |
| 0.1 still loads (N-1) | `plugins/compat-v0-1` plus host test `previous_contract_still_runs` |
| `runewatt:plugin@0.3.0-draft` async prototype (host `draft_v0_3.rs`, `sdk/experimental`, `plugins/async-hello`) | Works end to end behind the experimental setting: concurrent calls, run loop, live reconfigure, context propagation across overlapping calls (`call-scope`). Plan: `docs/wasi-0.3-plan.md` |
| `runewatt:lan@0.2.0-draft` async LAN (host `lan_draft.rs`, SDK `lan`, `plugins/async-lan`) | Works on the fake network; reads and accepts wait without holding the plugin's LAN session. **Not tried on a real device yet.** Connect/HTTP/discovery still hold the session |
| Harness hosted mode (`runewatt_harness::Hosted`) | Runs 0.1 and draft plugins in the production host; the contract test loads every non-0.2 plugin this way. The deterministic harness (virtual clock, fake devices) stays 0.2-only |

**Plugin localization** (`docs/localization.md`)

| Item | State |
|---|---|
| Translation files per language (`translations` in the manifest), checked at pack and install (`runewatt-pkg/src/i18n.rs`) | Implemented; unit tests. `rwp inspect` lists untranslated keys |
| Common dictionary (`@common.*`: English, German, French, Japanese, Korean, Simplified Chinese) | Implemented; tests keep every language's keys, placeholders and plural forms in step with English |
| Server: store, consent sheet and settings form in the server language; entity names by `translation_key`; service text; HA `frontend/get_translations` (scope-filtered) | Implemented; unit tests. `plugins/virtual-thermostat` ships all six dictionary languages |
| `runewatt:locale@0.1.0`: plugins read the language and translate their own messages (host, SDK `t!`, harness) | Implemented; host gate test, harness tests in all six languages. The thermostat's range error uses it |
| More dictionary languages; translating the web app itself | Not started |

**Dashboards: Lovelace parity**

| Item | State |
|---|---|
| 9 new card types, tap/hold, visibility, badges, section layout (`docs/dashboards.md`) | Implemented in both validators and the web UI; shared `parity.json`; showcase screenshots in demo mode |
| Card editor for the new options | Implemented. Badges and section visibility are JSON-only (export, edit, import) |
| Against a live server and real HA data (weather forecasts, history for logbook/statistic) | **Not tried**: demo mode only. Real HA weather entities need `weather.get_forecasts`, not the `forecast` attribute |

**Cameras** (`docs/cameras.md`)

| Item | State |
|---|---|
| Core relay: one RTSP connection per camera, WebRTC (str0m, ICE-lite), WebSocket stream, snapshots, signed camera tokens | Implemented; unit tests against an in-tree RTSP camera, integration tests (`tests/cameras.rs`), revocation ends streams |
| `plugins/rtsp-camera`, LAN grant checks on the camera address | Implemented; harness tests and the wasm plugin end to end (`plugins_e2e.rs`) |
| Web player (WebRTC, then WebCodecs, then snapshots), Image card `camera_view`, camera tile and drawer | Implemented; vitest; **played in Chromium** over WebRTC and the WebSocket stream against the test camera |
| Physical cameras, Safari/Firefox, H.265, a remote browser through a proxy | **Not tried** |
| ONVIF cameras (`plugins/onvif`): discovery, streams, PTZ, presets and events | Implemented; harness tests against fake cameras |
| Audio, recording, HLS, MJPEG, `camera.snapshot` services | Not started |

**Share links** (`docs/sharing.md`)

| Item | State |
|---|---|
| `kind: share` tokens, 1-16 `dashboard:<id>[:control]` scopes, expansion from the saved dashboards, PIN with lockout, maker cap, "never" expiry | Implemented; `tests/share_links.rs` (reads, controls, PIN, edits, maker cap, revoke, several dashboards, never ending with the maker) |
| Web: `/share#k=…` view, `/share/<id>` with a guest menu for several dashboards, PIN sheet, Share sheet (dashboard picker, expiry) in the dashboard menu, "isn't available" screen | Implemented; vitest; **checked at phone size and desktop against a live server** (create, open, switch pages, PIN, revoke) |
| Home-network access with no secret, links open to the internet | Not started (deliberately: option 1 only) |

**Resilience** (`docs/resilience.md`)

| Item | State |
|---|---|
| Storage: backup of every store file; recovery from interrupted saves and damaged files; temp files swept; auth fails closed | Implemented; crash-at-every-step, damage, random-fault and real-server tests |
| `history.db` / `traces.db`: a damaged database is moved aside and replaced, at startup or when a read or write finds damage mid-run | Implemented; real-server test (startup), real-damage unit tests (mid-run) |
| Background loops (automations, recorder, zone, save thread) survive a panic in one event | Implemented (`runewatt_core::guard`); unit tests |
| Writer threads survive a panic in a batch; HTTP handlers answer 500 on a panic | Implemented (v0.3.7); unit tests |
| Soak runs and fault injection under load, on cloud runners | Implemented (v0.3.9): `tests/soak.rs`, weekly `soak.yml` |
| Racing changes to tokens, home settings and automations: both land, or the engine runs what's stored | Implemented (v0.3.11, v0.3.12): two lost updates fixed, each with a test that failed before the fix |
| Killing the process under load: nothing damaged, nothing confirmed lost | Implemented (v0.3.11): `tests/crash.rs`, 5 kills in CI, 200 weekly in `soak.yml`. Found and fixed an auth store race that could lose a just-created token |
| Clients that connect and misbehave: stalled sockets closed, connections capped below the open-file limit | Implemented (v0.3.14): `serve.rs`, `tests/connections.rs`, `tests/file_limit.rs` (256 handles, 400 clients) |
| Two servers on one config directory; losing the machine: encrypted backups and restore, daily by default | Implemented (v0.3.19, v0.3.20): `dir_lock.rs`, `backup.rs`, `backups.rs` (docs/backups.md), `tests/backup.rs` |
| WebSocket clients that vanish without closing (a phone out of range): pinged every 30 s, closed after 90 s silent | Implemented (v0.3.16): `ws.rs`, a test in `tests/connections.rs` that failed before the fix |
| The clock jumping (a Raspberry Pi corrected at boot, the clock set by hand): skipped triggers don't all fire, `for` timers keep their time | Implemented (v0.3.14): `ClockWatch` in the automation engine, three tests that failed before the fix |

**Not started:** out-of-process plugins, OS confinement, code cards (see below).

## Decided: out-of-process plugins, as an option

**Out-of-process plugins** (decided 2026-11-29): built, but as a setting to turn on for more
security. In-process stays the default.

- **The worker:** one locked-down plugin worker process on Linux, not one process per plugin:
  seccomp, Landlock, a cgroup memory cap, no config directory, no network.
- **Later:** separate workers per trust tier (Verified / Community / Sideloaded).
- **In-process mode** stays the default, and the only mode on non-Linux platforms.
- **Why:** a wasmtime sandbox escape (there were several in 2026, two at CVSS 9.9) would otherwise land
  inside the process holding every token and plugin secret. A worker also gives kernel-enforced memory limits.
- **Cost:** an IPC layer behind the existing `HostBridge` trait. The capability checks stay on the host side.

## Next steps, in order

1. **Finish and verify the v0.3 review fixes.**
   - ~~Complete L2–L9 and add regression tests.~~ Done in v0.3.4.
   - ~~Rerun the PoCs and write `docs/reviews/v0.3-review.md`.~~ Done in v0.3.6.
   - ~~Take UI screenshots.~~ Done in v0.3.10.
2. ~~**Run the fuzzers.**~~ Done in v0.3.7 on cloud runners (`fuzz.yml`). A 90-minute `ws_frames` run (1.8 M
   inputs) was clean too.
3. ~~**Measure module caps and Pulley.**~~ Done in v0.3.7 (`measure.yml`, `docs/security.md`).
4. **Process isolation**, as an option (above). Then OS confinement. (~~A hardened systemd unit~~: done in v0.3.13, `packaging/runewatt.service`, docs/systemd.md, tested on amd64 and arm64 by `systemd.yml`.)
5. **v0.4 gate.** A fresh independent reviewer covers everything since v0.3.0. Tag v0.4.0 only on PASS.
6. **Code cards** (JS/TS in a worker inside an opaque-origin iframe, server-enforced `card` tokens), only after the gate.
7. **v0.5 "daily driver":** automations with traces, save-time checks and dry runs;
   `automations:propose`; OAuth + `mobile_app` (phone apps), history on disk, backups,
   HA migration import (phase 1 done), mDNS/UDP/serial capabilities. Design: SPEC.md "Automations",
   "AI agents", "Migrating from Home Assistant". (Done: HA bridge mode (docs/ha-bridge.md); MCP `read_api`/`run_api` split; in-memory activity log with
   agent attribution, `GET /api/runewatt/activity`, per-token Activity in Settings; the automation
   engine with save-time checks, dry runs against current state, traces, versions, least-privilege
   scopes and `automations:propose` drafts; templates, webhook triggers, the home mode; history on
   disk (`history.db`) and replay against it; the web editor and review sheet (docs/automations.md);
   runs kept on disk (`traces.db`), "needs attention" for automations whose entities are gone,
   `zone`/`device`/`calendar` triggers, `zone`/`device` conditions, `parallel`/`scene`/`device`
   actions and `zone.home`; searching runs across automations by entity (`search_automation_runs`
   and the "Why didn't it happen?" panel, v0.3.15); replays that simulate its own effects
   (v0.3.17); calendar triggers that see every event the calendar lists (`calendar.get_events`,
   v0.3.18); encrypted backups and restore from the command line (docs/backups.md, v0.3.19);
   daily backups and a Backups page in Settings (v0.3.20); restoring and uploading from the
   web app (v0.3.56). Not yet: backup destinations from plugins. The durable logbook: the activity log kept in
   `history.db`, and "changed by" in the entity view and the logbook card (v0.3.21). The HA
   importer, phase 1: `runewatt import-ha` brings areas, devices and entities over from HA's
   `.storage`, with placeholder states (v0.3.22). Helpers: `input_boolean`, `input_number`,
   `input_select`, `input_text`, `input_button` and `counter`, with HA's services, storage and
   WebSocket commands, and imported from HA (v0.3.23). Editing areas, devices and entities over
   HA's registry commands, with names, icons and disabled flags applied to every state
   (v0.3.24). In the web app: Areas and Helpers pages in Settings, settings in each entity's
   panel (name, icon, area, shown, disabled, a new id where it can change), and disabled
   entities listed under Entities (v0.3.25). `timer` and `input_datetime` helpers, with HA's
   services and timer events; timers that restore carry on through a restart (v0.3.26).
   Scripts, in HA's syntax, run by `script.<id>` and `script.turn_on`, with automation-style
   least-privilege scopes (v0.3.32), and a Scripts page to run and edit them (v0.3.33).
   Scenes in HA's syntax, with `scene.turn_on`, `apply`, `create` (snapshots), `delete` and
   `reload`, capture, and least-privilege checks on all of them (v0.3.34), and a Scenes page
   to activate and edit them (v0.3.35). The importer reads HA's `automations.yaml` (turned
   off, drafts for ones with problems), `scripts.yaml` and `scenes.yaml`, keeping their ids
   (v0.3.36). `sun.sun`, and setting the home's location and time zone from the browser, with
   a reminder while it's still the default (v0.3.39). Importing from HA in the web app (v0.3.43).
   Localization for plugins and a common dictionary of phrases (v0.3.44, docs/localization.md).
   Accounts with usernames and passwords, member permissions and Settings › Accounts
   (v0.3.46–v0.3.50); passkeys (v0.3.51), offered in the username field's autofill (v0.3.55).
   HTTPS guides: Tailscale (v0.3.52) and docs/remote-access.md (v0.3.55). The web app installs
   as an app (v0.3.53) and gets Web Push notifications from `notify.runewatt` (v0.3.54).
   Temperatures in the home's units (v0.3.58). Home Assistant's phone apps (`mobile_app`):
   registration, sensors, location, templates, actions and events (v0.3.59, docs/mobile-app.md),
   and notifications to them over the app's connection or Home Assistant's push relay (v0.3.60).
   People (`person.*`): one per account, following their trackers, counted by `zone.home`
   (v0.3.61, docs/people.md).
   The phone apps show Runewatt's screens with the app's own sign-in (v0.3.62).
   A running HA as an import source, by address and token or the bridge's (v0.3.63).
   `schedule` helpers: on at the week's times, with HA's storage, commands and `get_schedule`,
   made on the Helpers page and imported from HA (v0.3.64). Template sensors, a value or on
   and off, following what they read (v0.3.65). Groups of lights, switches, fans and sensors,
   on the Helpers page (v0.3.67). Off-site copies of backups, to S3-compatible storage or
   WebDAV, brought back to restore (v0.3.68). Long-term statistics of sensors, with HA's
   `recorder/statistics_during_period` (v0.3.69, docs/statistics.md). The Energy page:
   grid, solar, battery, gas, water, devices and cost, with HA's energy settings (v0.3.70,
   docs/energy.md), brought over by the importer (v0.3.71). HA's `render_template` and
   `/api/template` (v0.3.72), `execute_script` and `subscribe_trigger` (v0.3.73). UDP for
   plugins, `runewatt:udp@0.1.0` (v0.3.74), with WiZ (v0.3.75), LIFX (v0.3.76), Govee
   (v0.3.77) and Yeelight (v0.3.78) lights on it, and KNX (v0.3.79). Bluetooth LE for
   plugins, `runewatt:ble@0.1.0` (v0.3.80), with BTHome sensors (v0.3.81) and SwitchBot
   (v0.3.82) on it. WLED (v0.3.83), Roku (v0.3.84), Yamaha MusicCast (v0.3.85), Awair (v0.3.86), SofaBaton X2 (v0.3.87), a built-in MQTT broker (v0.3.88), USB radio sticks found in Settings › Radios (v0.3.89), Zigbee2MQTT downloaded and run by Runewatt (v0.3.90). Plugins install straight from a GitHub repository's releases (v0.3.92), and `templates/plugin` (with a guide for AI coding assistants) starts one (v0.3.93), from private repositories with a GitHub token (v0.3.94). Z-Wave JS UI downloaded and run by Runewatt, with S2 pairing on the Radios page (v0.3.95), and its own page shown through Runewatt (v0.3.96). Plugins from GitHub say when there's a newer release, and update in one press (v0.3.97). Z-Wave devices added by their QR code, S2 or SmartStart (v0.3.98). Zigbee2MQTT's own page through Runewatt too (v0.3.99). Shelly Gen2+ devices over their local RPC (v0.3.100). Plugin settings take lists one per line and keep passwords hidden (v0.3.101). Modbus TCP, with SunSpec inverters and meters read by themselves (v0.3.102). Nanoleaf panels, paired by holding the power button (v0.3.103). Xiaomi and Govee Bluetooth sensors (v0.3.104), through ESPHome Bluetooth proxies too (v0.3.105). Qingping and Inkbird sensors (v0.3.106). Sony BRAVIA TVs (v0.3.107). Denon and Marantz HEOS players (v0.3.108). LG webOS TVs (v0.3.109). Tuya Wi-Fi devices over their local protocol, versions 3.3 to 3.5 (v0.3.110), with their keys and data point meanings fetched once from the Tuya cloud (v0.3.111). ThermoBeacon and SensorPush thermometers and Inkbird barbecue probes over Bluetooth (v0.3.112). Shelly changes as they happen and button presses as events, over the devices' WebSocket (v0.3.113). Tuya bulbs, curtains, fans, thermostats and air conditioners as one light, cover, fan or climate entity each (v0.3.114). ONVIF cameras, their streams found by asking them, with pan, tilt and presets (v0.3.115), and their motion, people and tamper events as sensors (v0.3.116), found on the network by themselves (v0.3.117). Tuya devices found by what they broadcast, and followed when they move (v0.3.118). Yeelight Bluetooth remotes and dimmers, with Xiaomi's older encryption, as events (v0.3.119). Encrypted BTHome sensors through ESPHome Bluetooth proxies (v0.3.120). Modbus RTU devices through RS-485 gateways (v0.3.121), with neighboring registers read in one request (v0.3.122). Hybrid inverters' batteries over SunSpec (v0.3.123). BACnet building controllers, MS/TP ones through routers too (v0.3.124), their changes pushed as they happen (v0.3.125), and polled a device at a time (v0.3.126). KNX gateways found on the network by themselves (v0.3.127). SunSpec battery banks (v0.3.128). Wall tablets keep their screen on, and the installed app has shortcuts and install screenshots (v0.3.131). Serial ports for plugins (v0.3.132). Next: signing in to GitHub with a device code.
   Reading HA backup archives isn't planned: too many versions and odd cases, and the importer
   already reads the config folder inside one.)
8. **From the Home Assistant comparison** (docs/home-assistant-comparison.md), in rough order:
   - **The installed app (PWA):** action buttons on notifications that run a service without
     opening the app; the open-alert count as the app's badge; the last-known state shown while
     reconnecting; NFC tags (Android) that fire a tag event; a share target. (Done: screen wake
     lock and full screen for wall tablets, shortcuts and install screenshots, v0.3.131.)
   - **A map card** for people, phones and zones.
   - **Voice (Assist)** over the Wyoming protocol, so existing speech-to-text, text-to-speech,
     wake-word servers and voice satellites work. Several releases.
   - **Remote access stays bring-your-own** (Tailscale, Cloudflare Tunnel, Pangolin;
     docs/remote-access.md): no relay or subscription is planned.
   - **Hardware video decoding** isn't needed while the server relays cameras untouched. If
     H.265-to-H.264 transcoding or snapshots from the stream are added, find the GPU in the container
     and say in Settings why it isn't used when it isn't.

## Resuming on a local machine

```sh
tar xzf runewatt-handoff-2026-11-25.tar.gz && cd runewatt
rustup target add wasm32-wasip2           # plugin guests
./plugins/build.sh                         # REQUIRED before tests: builds wasm fixtures, example + theme packs, dev key
cargo test --workspace                     # expect 171 passed
(cd web && npm ci && npm test && npm run build)
./scripts/e2e.sh
cargo run -p runewatt-server -- -c ./runewatt-config --web-dir web/dist --plugin-index plugins/dist/index.json
# or the UI with no backend: cd web && npm run dev, then open /?demo
```

**Notes:**
- `plugins/build.sh` generates a fresh local dev signing key (`plugins/dev-keys/dev.key.json`). It is
  deliberately never shipped. Trust it with `runewatt-server -c ./runewatt-config trust add plugins/dev-keys/dev.pub.json`.
- The PoC crates in `notes/review*/poc*` and `notes/review3/ts/` use absolute paths to
  `/home/claude/runewatt`. Change them to your checkout before running.
- Memory regression tests (`gate_regressions.rs`) measure real RSS in child processes. Set `GATE_DUR=60`
  to get the reviewers' full durations.
- The cloud machine had 2 CPUs and 7 GB of RAM: `CARGO_INCREMENTAL=0`, `-j2`, and regular deletion of
  stale test binaries in `target/debug/deps` kept the disk from filling. A bigger machine won't need this.
- **Placeholders to set:**
  - the `.rwp` extension;
  - the GitHub owner `Runewatt/Runewatt` in `.github/` workflow templates;
  - the index repo name.
- Nothing has been committed to git. Run `git init && git add -A && git commit` to start history from this snapshot.

## How this was built (worked well; worth keeping)

- **Parallel builders with clear ownership.** Each one owned specific paths and they coordinated through
  `docs/CONTRACT.md`, `docs/contracts/v0.3-api.md` and `docs/HANDOFF.md`.
- **Independent review gates.** The reviewers never saw the code being written and wrote PoCs that pass
  when the bug reproduces. Their findings were fixed with regression tests ported from those PoCs, and
  the reviewers were then re-run against their own new variants, not the developers' tests.
- **Measure real effects.** Memory budget counters hid an amplification bug until the tests measured
  process RSS.
- **Verify before releasing.** Every release had a full test run, the e2e script and a tarball check
  for secrets.

## Map of notes and docs

| Path | What |
|---|---|
| `SPEC.md` | Design spec: vision, architecture, HA compatibility, tokens, OpenAPI/MCP, plugin model, sandbox, packages, distribution, dashboards, theming, automations, operations, migration, roadmap |
| `docs/CONTRACT.md`, `docs/contracts/v0.3-api.md` | Ownership contract; token/OpenAPI/MCP/theme API contract |
| `docs/core.md`, `docs/api.md`, `docs/plugins.md`, `docs/distribution.md`, `docs/dashboards.md`, `docs/sharing.md`, `docs/ui.md` | Per-area docs |
| `docs/backups.md` | Backups: the key, what's in one, restoring, the format |
| `docs/localization.md` | Translating plugins: file format, the common dictionary, fallback |
| `docs/integrations.md`, `docs/standards.md`, `docs/lan-deployment.md` | Integration status and protocols; standards coverage map; running without host networking |
| `docs/HANDOFF.md` | Cross-workstream wiring notes (scope API usage, etc.) |
| `docs/reviews/v0.1-review.md`, `v0.2-review.md`, `v0.3-review.md` | Reviews with "Fixed in …" tables |
| `research/ecosystem.md` | Research: wasmtime/WASI status, distribution options, HA API surface, prior art (sourced) |
| `notes/review-scratch/` | v0.1 review PoCs (evil plugin, tests) |
| `notes/review2/` | v0.2 gate reviews (`REVIEW-v0.2.md`, `REVIEW-v0.2-rerun.md`) and PoCs |
| `notes/review3/` | v0.3 review (`REVIEW-v0.3.md`) and PoCs: the input for next step 1 |
| `notes/fix-scratch/` | Fix-round logs: PoC reruns, loaded-suite runs |
| `notes/v0.4-wip-vs-v0.3.0.diff` | Everything changed since the v0.3.0 release |
| `web/screenshots/` | Local UI captures from `web/scripts/*screenshots*.py` (not committed; the README's images are `docs/images/`) |
