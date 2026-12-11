# Runewatt: status (2026-12-11)

Runewatt is at **v0.7.15**. Each change ships as its own patch release: [CHANGELOG.md](CHANGELOG.md)
has every one, and [docs/releasing.md](docs/releasing.md) says how a release is cut. v0.4.0
marks the v0.4 security gate passing: three independent reviews of v0.3.158, and every finding
fixed or accepted ([docs/reviews/v0.4-review.md](docs/reviews/v0.4-review.md)).

## What's built

The active completion work is tracked in [TODO.md](TODO.md): MQTT, finished integrations,
notifications, working setup, daily-use providers, cameras and managed Matter Server.

- **Shared setup (v0.7.15):** installation continues into settings; Hue and UniFi expose
  connection status and test actions in the panel, with Hue pairing/re-pairing. Saving keeps
  the panel open and hidden credentials intact. Server tests cover missing settings, denied
  access and ownership; UI tests cover handoff and recovery. MQTT, Matter, notifications and
  automated prerequisite checks still need to adopt this flow. [Setup contract](docs/plugin-setup.md).

- **Hue live updates and actions (v0.7.14):** bounded SSE updates for resources, button
  presses and rotary actions. Actions use the device/action picker and exact entity
  permissions. Snapshots never fire actions, replay suppression survives restart, and
  failed streams fall back to polling. Manual stream ports follow the configured address;
  discovered ports follow the discovery result. Protocol and production routing tests pass;
  live-bridge verification remains open.

- **Hue sensor readings (v0.7.13):** motion, temperature, illuminance, battery, contact
  and tamper, including camera/grouped motion and grouped light level. Modern and legacy
  reports are supported, invalid values stay unknown, and disabled/disconnected sensors
  are unavailable. Sensor controls and MotionAware areas
  remain open; these changes have protocol tests, not live-hardware verification.

- **Hue inventory and setup (v0.7.12):** individual lights, room/zone groups and scene
  recall use complete CLIP v2 resource snapshots. Pair bridge and Test connection recover
  from revoked keys and outages; cached devices remain unavailable until refreshed, and
  deleted resources are reconciled after restart. Pairing keys are bound to the bridge
  address. Protocol and production scene-routing tests pass; live-bridge verification remains open.

- **UniFi local API (v0.7.10):** device status, client presence and supported restart
  controls replace the scaffold. API-key setup includes route/site detection, connection
  testing and recovery from rejected keys. Complete paginated inventories determine presence;
  failures mark it unavailable. Known clients persist across restarts. Protocol fixtures
  cover UniFi OS/Network Server; live-controller verification and address discovery remain open.

- **Catalog audit (v0.7.9–10):** 71 integrations and two themes are in normal browsing.
  Alexa's status-only preview and Lutron's build without real pairing credentials are
  withheld from both bundled and online catalogs, including republished older archives.
  Development previews request no credentials or network access; existing installs keep
  their IDs and settings. [Audit and inventory](docs/catalog-audit.md).

- **MQTT completion (v0.7.2–11):** number/select/text discovery and validated
  commands; message and discovered-button events for Event automations; correct availability,
  route replacement/removal and bounded packet handling. Device envelopes add shared settings,
  child-device context and migration with stable entity IDs. Online/offline announcements
  request discovery after subscriptions are acknowledged; broker-held wills cover lost
  connections. Native MQTT triggers and waits add automatic subscriptions, payload matching,
  editor fields and HA import support. Discovered button actions now bind to persistent device
  registry IDs, with an editor picker, native device triggers/waits and exact entity read
  permissions. One event entity represents each remote, including button-only devices.
  Coverage and remaining gaps are
  explicit in [docs/mqtt-coverage.md](docs/mqtt-coverage.md). Tested against a fake broker;
  real-device verification remains outstanding.

- **Messaging notifications (v0.7.1–8):** Telegram bots, Discord and Slack bots or webhooks,
  Matrix room messages, and ntfy hosted/custom/local servers, with setup forms, send pages
  and automation actions. ntfy supports anonymous publishing or access tokens, topic
  overrides and priority; its internet permission follows the configured server. Matrix
  supports matrix.org and custom internet/local homeservers, with unencrypted rooms only.
  Protocol tests use fake HTTP services;
  live-account verification is outstanding. See [notification destinations](docs/notification-destinations.md).

- **Network organization and quieter news (v0.6.78–79):** devices grouped by purpose, one
  server row with all local addresses, evidence-based virtual network labels, and better
  Apple/Awair/Onkyo/Plex recognition. What's new has three highlights, quiet history and
  precise plugin/setting destinations. Scanner tests and the frontend suite pass.

- **Network device icons (v0.6.76–77):** offline MDI, Simple Icons and Lucide catalogs;
  model/name/service matching with brand badges; per-account icon overrides keyed by MAC or
  hostname. Matching and account/component tests pass; browser access was unavailable for a
  visual check. Details and licenses: [docs/device-icons.md](docs/device-icons.md).

- **v0.1 to v0.3:** the Home Assistant REST and WebSocket core, the wasm plugin host and its WIT
  contract, signed `.rwp` packages with Sigstore provenance and a signed index, scoped
  `runewatt_` tokens, OpenAPI and MCP, app themes, dashboards and theme packs.
- **The v0.3.x patches:**
  - Security: the v0.3 review fixes, fuzzing on cloud runners, wasm module-shape caps, the
    Pulley engine option and a hardened systemd unit.
  - The home: automations, scripts, scenes and helpers; history, statistics and the Energy
    page; cameras and share links; people.
  - Running it: backups (local and off-site, restored from the web app), accounts with
    passkeys, the installable app with notifications, Home Assistant's phone apps, the HA
    bridge and importer.
  - Plugins: the LAN, UDP, Bluetooth LE and serial extensions, about 40 integrations, a built-in
    MQTT broker, Zigbee2MQTT run by Runewatt, and plugin localization.
- **The v0.4 gate:** three reviews of v0.3.158 (plugins, accounts and network edges, data
  services and radios) found 5 High, 7 Medium and 17 Low issues. Fixed in v0.3.160 to v0.3.193,
  checked by one more review pass, and two Lows accepted as design.
- **Security reviews:** [docs/reviews/](docs/reviews/) (v0.1, the v0.2 gate and its rerun, v0.3,
  the v0.4 gate). An independent reviewer that never saw the code being written ran each one,
  with proofs of concept. Every finding is fixed, with a regression test, or accepted with the
  reason written down.

## State by area: what's been tried for real

**Plugin extensions and integrations**

| Item | State |
|---|---|
| `runewatt:lan@0.1.0` (`wit/lan/v0.1.0`, `crates/runewatt-lan`, host + server wiring) | Implemented; safety rules attacked by `crates/runewatt-plugin-harness/tests/plugins/lan_safety.rs`. **Not independently reviewed.** |
| `runewatt:udp@0.1.0` (`wit/udp/v0.1.0`, same session as runewatt:lan) | Implemented (v0.3.74); rules covered by `runewatt-lan` unit tests against fake devices. **Not independently reviewed, not tried on a real network.** |
| `runewatt:ble@0.1.0` (`wit/ble/v0.1.0`, `crates/runewatt-ble`, same session as runewatt:lan) | Implemented (v0.3.80); grants covered by `runewatt-lan` unit tests against fake devices. The BlueZ backend compiles but **has never run against a real adapter**. **Not independently reviewed.** |
| `runewatt:serial@0.1.0` (`wit/serial/v0.1.0`, `crates/runewatt-serial`, same session as runewatt:lan) | Implemented (v0.3.132); grants, port ownership and the radio sticks covered by `runewatt-lan` unit tests against fake ports. The `serial2` backend compiles for Linux, Windows and macOS but **has never opened a real port**. No plugin uses it yet. **Not independently reviewed.** |
| `runewatt:backup@0.1.0` (`wit/backup/v0.1.0`, `backups:store`) | Implemented (v0.4.36 extension, SDK and harness; v0.4.37 server): plugins with the grant are offered as a place for off-site copies; transfers per part, checked in `backup_store.rs` unit tests and an integration test against `plugins/backup-fixture`. v0.4.38: a **Dropbox** plugin (`plugins/dropbox`, your own app's refresh token), tested against a fake Dropbox in the harness. v0.5.13: a **OneDrive** plugin (`plugins/onedrive`, your own app registration, device code sign-in), tested against a fake OneDrive in the harness. v0.5.14: a **Google Drive** plugin (`plugins/google-drive`, your own OAuth client, device flow, `drive.file` only), tested against a fake Drive. None tried against the real service. v0.5.15: an **SFTP** plugin (`plugins/sftp`) with its own SSH client (curve25519, ed25519 host keys, chacha20-poly1305, strict key exchange; its own ed25519 sign-in key or a password), tested against a fake SSH server that was itself checked against the OpenSSH 9.9 `sftp` client. |
| About 40 integration plugins + `hello` | Build, pack and pass their harness tests against fakes. **Most not tried on real devices** (status per plugin in `docs/integrations.md`) |
| `crates/runewatt-plugin-harness` | All tests pass |
| Declarative plugin interfaces (`ui_pages`, `crates/runewatt-pkg/src/plugin_ui.rs`, `web/src/plugin-ui`, docs/plugin-ui.md) and the Samsung Frame gallery (docs/frame-gallery.md) | Implemented (v0.5.10); package, server integration and web tests, and Chromium checks against hostile definitions and the demo gallery. **Not tried on a physical Frame TV.** Runewatt's own text on these pages, the Performance page and plugin dashboard suggestions is translated into every app language (v0.5.11), and plugins translate their pages' titles, text and labels in their translation files, shown in the reader's browser language (v0.5.12) |
| Device discovery (manifest `discovery`, `crates/runewatt-pkg/src/discovery.rs`, `crates/runewatt-server/src/plugins/discovery.rs`, docs/plugins.md "Discovery") | Patterns checked and carried in catalogs (v0.6.0); the server listens over mDNS, SSDP and USB, reads Bluetooth (an 8-second scan of its own since v0.6.5), and matches against catalog plugins (v0.6.1); Plugins › Browse suggests plugins for what it found and installed cards name their devices (v0.6.2); 20 bundled plugins describe their devices (v0.6.3); built-in probes for LIFX, WiZ, Yeelight, Govee, Tuya, ONVIF, KNX and BACnet, named by those 8 plugins (v0.6.4); Z-Wave JS Server by mDNS (v0.6.6). Unit tests on matching; **not yet tried on a real network** |
| LAN agent sidecar, interface pinning (`docs/lan-deployment.md` option C) | Built (v0.4.43 to v0.4.47): agent in the Runewatt image, every `runewatt:lan` operation, the LAN agent setting; not yet tried with real devices |
| Web settings (`runewatt/settings/*`, Settings pages with search; flags are starting values) | Implemented; Rust and web unit tests. **Not yet looked at in a browser against a live server** |

**Plugin API**

| Item | State |
|---|---|
| `runewatt:plugin@0.2.0` (WIT, host `v0_2.rs`, SDK 0.2, harness, all plugins migrated) | Implemented; workspace and harness tests pass. Decisions in `docs/plugin-api.md` |
| 0.1 still loads (N-1) | `plugins/compat-v0-1` plus host test `previous_contract_still_runs` |
| `runewatt:plugin@0.3.0-draft` async prototype (host `draft_v0_3.rs`, `sdk/experimental`, `plugins/async-hello`) | Works end to end, loaded without a setting since v0.5.8 (the manifest's `api` selects it; embedders can turn it off): concurrent calls, run loop, live reconfigure, context propagation across overlapping calls (`call-scope`). Plan: `docs/wasi-0.3-plan.md` |
| `runewatt:lan@0.2.0-draft` async LAN (host `lan_draft.rs`, SDK `lan`, `plugins/async-lan`) | Works on the fake network; reads and accepts wait without holding the plugin's LAN session. **Not tried on a real device yet.** Connect/HTTP/discovery still hold the session |
| Harness hosted mode (`runewatt_harness::Hosted`) | Runs 0.1 and draft plugins in the production host; the contract test loads every non-0.2 plugin this way. The deterministic harness (virtual clock, fake devices) stays 0.2-only |

**Plugin localization** (`docs/localization.md`)

| Item | State |
|---|---|
| Translation files per language (`translations` in the manifest), checked at pack and install (`runewatt-pkg/src/i18n.rs`) | Implemented; unit tests. `rwp inspect` lists untranslated keys |
| Common dictionary (`@common.*`, 24 languages since v0.5.17: Hungarian, Romanian and Russian added) | Implemented; tests keep every language's keys, placeholders and plural forms in step with English |
| Server: store, consent sheet and settings form in the viewer's language (`language` on `runewatt/plugins/*`, since v0.5.16; the server's when left out); entity names by `translation_key`; service text; HA `frontend/get_translations` (scope-filtered) | Implemented; unit tests, e2e test with the server in French and a viewer in German. `plugins/virtual-thermostat` ships six languages |
| `runewatt:locale@0.1.0`: plugins read the language and translate their own messages (host, SDK `t!`, harness) | Implemented; host gate test, harness tests in six languages. The thermostat's range error uses it |
| Web app translation: `web/src/i18n` (typed keys, fallback chain, plurals), a Language picker in Settings › Appearance, 21 languages | Implemented: every page, in all 21 languages (v0.4.40 to v0.4.112); `scripts/check-words.py` checks the English display text |
| More dictionary languages (Arabic, Hebrew, …); Hungarian, Romanian and Russian in the web app | Not started |

**Dashboards: Lovelace parity**

| Item | State |
|---|---|
| 9 new card types, tap/hold, visibility, badges, section layout (`docs/dashboards.md`) | Implemented in both validators and the web UI; shared `parity.json`; showcase screenshots in demo mode |
| Card editor for the new options | Implemented. Badges and section visibility are JSON-only (export, edit, import) |
| Against a live server and real HA data (weather forecasts, history for logbook/statistic) | **Not tried**: demo mode only. The weather card takes forecasts from `weather/subscribe_forecast`, which reads a weather entity's `forecast` attributes or asks `weather.get_forecasts` (a bridged Home Assistant's) |

**Cameras** (`docs/cameras.md`)

| Item | State |
|---|---|
| Core relay: one RTSP connection per camera, WebRTC (str0m, ICE-lite), WebSocket stream, snapshots, signed camera tokens | Implemented; unit tests against an in-tree RTSP camera, integration tests (`tests/integration/cameras.rs`), revocation ends streams |
| `plugins/rtsp-camera`, LAN grant checks on the camera address | Implemented; harness tests and the wasm plugin end to end (`plugins_e2e.rs`) |
| Web player (WebRTC, then WebCodecs, then snapshots), Image card `camera_view`, camera tile and drawer | Implemented; vitest; **played in Chromium** over WebRTC and the WebSocket stream against the test camera |
| Physical cameras, Safari/Firefox, H.265, a remote browser through a proxy | **Not tried** |
| ONVIF cameras (`plugins/onvif`): discovery, streams, PTZ, presets and events | Implemented; harness tests against fake cameras |
| Audio, recording, HLS, MJPEG, `camera.snapshot` services | Not started |

**Share links** (`docs/sharing.md`)

| Item | State |
|---|---|
| `kind: share` tokens, 1-16 `dashboard:<id>[:control]` scopes, expansion from the saved dashboards, PIN with lockout, maker cap, "never" expiry | Implemented; `tests/integration/share_links.rs` (reads, controls, PIN, edits, maker cap, revoke, several dashboards, never ending with the maker) |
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
| Clients that connect and misbehave: stalled sockets closed, connections capped below the open-file limit | Implemented (v0.3.14): `serve.rs`, `tests/integration/connections.rs`, `tests/file_limit.rs` (256 handles, 400 clients) |
| Two servers on one config directory; losing the machine: encrypted backups and restore, daily by default | Implemented (v0.3.19, v0.3.20): `dir_lock.rs`, `backup.rs`, `backups.rs` (docs/backups.md), `tests/integration/backup.rs` |
| WebSocket clients that vanish without closing (a phone out of range): pinged every 30 s, closed after 90 s silent | Implemented (v0.3.16): `ws.rs`, a test in `tests/integration/connections.rs` that failed before the fix |
| The clock jumping (a Raspberry Pi corrected at boot, the clock set by hand): skipped triggers don't all fire, `for` timers keep their time | Implemented (v0.3.14): `ClockWatch` in the automation engine, three tests that failed before the fix |

## Decided: out-of-process plugins, as an option

**Out-of-process plugins** (decided 2026-11-29, built through v0.3.158): a setting to turn on for
more security. In-process stays the default.

- **The workers:** a locked-down plugin process per trust tier on Linux, not one per plugin: seccomp,
  Landlock, a cgroup memory cap where the cgroup is delegated, no config directory, no network.
- **In-process mode** stays the default, and the only mode on other platforms.
- **Why:** a wasmtime sandbox escape (there were several in 2026, two at CVSS 9.9) would otherwise land
  inside the process holding every token and plugin secret. A worker also gives kernel-enforced memory limits.
- **How:** the boundary is at the guest, not at `HostBridge`: every host call crosses as a
  message, and the capability checks stay in the server.
- **State:** Settings › Plugins › Runtime › Separate plugin process, `--plugin-isolation` or
  `RUNEWATT_PLUGIN_ISOLATION=1`, with its status on the Plugins page. Experimental and off by
  default. CI runs the sandbox tests in a worker and the packaged systemd unit with it on amd64
  and arm64.
- **Async plugins** run in the worker too (v0.4.13).
- **A worker per trust tier** (v0.4.14): verified and signed, community, and sideloaded plugins
  never share a process.

How it works: [docs/process-isolation.md](docs/process-isolation.md). The user's side:
[docs/systemd.md](docs/systemd.md#separate-plugin-process).

## Next steps, in order

1. **Code cards** (JS/TS in a worker inside an opaque-origin iframe, server-enforced `card`
   tokens), now that the v0.4 gate has passed. The design and its seven steps:
   [docs/code-cards.md](docs/code-cards.md). All seven steps are done (v0.4.1–v0.4.7), and the
   independent review's fixes are in (v0.4.8–v0.4.12). Code cards stay an opt-in preview
   until it's decided to turn them on by default.
2. **Out-of-process plugins:** done as an experimental option: the option itself (v0.3.158),
   the hardened systemd unit (v0.3.13, docs/systemd.md), async plugins in the worker (v0.4.13)
   and a worker per trust tier (v0.4.14). Turning it on by default is a later decision.
3. **From the Home Assistant comparison** (docs/home-assistant-comparison.md), in rough order:
   - **The installed app (PWA):** done. Screen wake lock and full screen for wall tablets,
     shortcuts and install screenshots, v0.3.131; buttons on notifications, v0.3.136; a count
     on the app's icon, v0.3.141; the last-known state while the server can't be reached,
     v0.3.142; a share target, v0.3.145; NFC tags and the `tag` trigger, v0.3.146–147.
   - **A map card:** done in v0.3.148, drawn without tiles. Map tiles through the server (cached,
     opt-in) could come later.
   - **Voice (Assist)** over the Wyoming protocol, so existing speech-to-text, text-to-speech,
     wake-word servers and voice satellites work. The design and its eight steps:
     [docs/voice.md](docs/voice.md) (step 1, v0.4.15). Step 2, the conversation agent: its API in
     v0.4.16; Say in quick actions and the voice switch and aliases in entity settings, v0.4.17;
     toggle, colors and stopping covers, v0.4.18. Step 3: the `conversation` trigger and
     `set_conversation_response`, v0.4.19; confirmations ("are you sure?" before unlocking,
     disarming, opening a garage door or changing over 20 things), with lock, unlock, arm and
     disarm, v0.4.20. Step 4, Wyoming services: the client, v0.4.21;
     Settings › Voice, adding, discovering and trying services, v0.4.22; real faster-whisper and
     Piper in CI, v0.4.23. Step 5, pipelines: stored and edited, with HA's commands, v0.4.23;
     running them from typed text, and spoken answers in quick actions, v0.4.24; `tts.speak` to
     media players, v0.4.25. Step 6, satellites: speech in, ended by Runewatt, v0.4.26;
     satellites connected, heard and answered, with Mute and Assistant, v0.4.27; timers on
     satellites, v0.4.28; who did it, in the activity log, v0.4.29. Step 7, push-to-talk: speech
     over the WebSocket, v0.4.30; the button in quick actions, v0.4.31. Step 8: the independent
     review, all eleven findings fixed, v0.4.32; the user guide, v0.4.33. Voice is done;
     the list of what voice can use in Settings › Voice, v0.4.34.
   - **Persistent notifications:** `persistent_notification.create`, `dismiss` and
     `dismiss_all`, HA's subscription, and the bell and its tray in the web app, kept across
     restarts, v0.6.7; the `persistent_notification` trigger, v0.6.8 (docs/notifications.md,
     "Notifications in the app").
   - **Remote access stays bring-your-own** (Tailscale, Cloudflare Tunnel, Pangolin;
     docs/remote-access.md): no relay or subscription is planned.
   - **Hardware video decoding** isn't needed while the server relays cameras untouched. If
     H.265-to-H.264 transcoding or snapshots from the stream are added, find the GPU in the container
     and say in Settings why it isn't used when it isn't.
4. **Smaller open items:**
   - Backup destinations from plugins: the interface and server side are done (v0.4.36,
     v0.4.37), and Dropbox (v0.4.38), OneDrive (v0.5.13), Google Drive (v0.5.14) and SFTP (v0.5.15) have plugins.
     Signing in to a cloud service from the web app (an OAuth redirect to the
     plugin) would save pasting a code.
   - For AI agents: done in v0.4.35. An MCP `run_api` call that would touch more than 10
     entities, or any lock, alarm, cover or token, returns a preview and a one-time code to
     confirm (docs/api.md, "Asking first"), and Settings › Access tokens has presets for AI
     assistants. The review sheet for proposed automations and replay against history were built
     before.
   - The LAN agent sidecar with interface pinning (docs/lan-deployment.md, option C): built in
     v0.4.43 to v0.4.47 (every `runewatt:lan` operation, including listening, announcements and
     UDP; the agent is in the Runewatt image). Still to do: try it with real devices across two
     containers.
   - More languages in the common dictionary (24 since v0.5.17). The web app is translated into
     21 of them (v0.4.40 to v0.4.112; docs/localization.md, "The web app"), and plugin text follows
     the browser's language since v0.5.16, the server settings form since v0.5.29 and its
     refusals since v0.5.30 and plugin entity names since v0.5.36; service text still follows the
     server's.
   - Reading HA backup archives isn't planned: the importer already reads the config folder
     inside one.

## Open questions

- Should other automation engines (flows, rule languages) plug in as a privileged plugin type
  that runs with an automation's scopes?
- When Python, Go and JS guests support WASI 0.3, does `runewatt:plugin` move to async exports,
  or stay on 0.2 with 0.3 opt-in? (docs/wasi-0.3-plan.md)
- Who reviews pull requests to the curated plugin index, and what earns a plugin the *Verified*
  tier?

## Where to look

| Path | What |
|---|---|
| `README.md`, `docs/i18n/` | The overview, and its translations |
| `CHANGELOG.md` | Every release |
| `docs/development.md` | Repository layout, building from source, the test suites |
| `docs/releasing.md` | Cutting a release |
| `docs/home-assistant-comparison.md` | Feature by feature against Home Assistant |
| `docs/security.md`, `docs/process-isolation.md`, `docs/reviews/` | The security model; the separate plugin process; the independent reviews with their "Fixed in" tables |
| `docs/plugins.md`, `docs/plugin-api.md`, `docs/wasi-0.3-plan.md`, `wit/README.md` | Writing plugins; why the contract looks as it does; the async plan |
| `docs/distribution.md`, `docs/localization.md` | Publishing and trusting plugins; translating them |
| `docs/integrations.md`, `docs/standards.md`, `docs/lan-deployment.md`, `docs/radios.md` | Integration status and protocols; standards coverage; running without host networking; radio sticks |
| `docs/core.md`, `docs/api.md`, `docs/contracts/v0.3-api.md` | The core and its HA-compatible API; the design behind tokens, OpenAPI and MCP |
| `docs/ui.md`, `docs/dashboards.md`, `docs/automations.md`, `docs/cameras.md`, `docs/energy.md`, ... | Per-area guides |
| `docs/images/README.md` | How the README's screenshots are made |
