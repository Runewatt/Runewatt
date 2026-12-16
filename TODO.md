# Completion backlog

Finish the integrations we ship before adding more unfinished catalog entries. Work in
small releases. A checked item needs protocol/error-path tests and a usable setup path;
record live-device/account verification separately instead of implying it happened.

## Device inventory and navigation fixes

- [x] v0.7.79 retains device registry names/models, groups entities by their devices,
  searches that context, and links empty generated Home dashboards to the real inventory.
  Diagnostic/configuration-only entities no longer produce a false “No devices” message.
  MQTT is named simply “MQTT”; device membership also survives offline snapshots.
  Device grouping, exact links, keyboard navigation, offline recovery and accessibility
  have automated coverage. Local demo screens also pass laptop browser checks;
  household data and live-device verification remain separate.
- [x] v0.7.79 confines the app shell to the viewport, scrolls the main content, and fits
  plugin pages inside the available space. Navigation resets the content scroll position;
  the phone navigation observes that scroll container.
- [x] Review laptop layouts at 1366×768 and 1280×768 with larger text. People and
  presence headings keep descriptions beside their actions, with secondary help collapsed.
  Token details use the available content width, navigation scales with text, area fields
  fit their rows, and energy totals fit their cards. All 24 reviewed screens pass horizontal
  overflow checks; account, presence, token and three catalog install panels also fit.
  Install actions remain visible while their content scrolls. Verified in local demo mode.

## 1. MQTT discovery and triggers — next

First slice implemented in v0.7.2: number/select/text controls, message and discovered button events
through Event triggers, availability correction and safe packet handling. Registry-bound
device actions followed in v0.7.11; full coverage remains open. See [MQTT coverage](docs/mqtt-coverage.md).

- [x] Inventory discovery coverage against Home Assistant's current MQTT contract and keep
  an explicit supported/unsupported matrix. Cover device discovery envelopes as well as
  individual components, updates, deletion, reconnects and birth/availability behavior
  (v0.7.4 inventory; unsupported behavior remains explicitly listed).
- [x] Add number/select/text discovery and validated commands (v0.7.2); remaining entity
  domains and advanced fields are still listed in the coverage inventory.
- [x] Message topic filters and discovered device triggers can start Event automations,
  with repeat presses, updates/removal and retained replay covered by tests (v0.7.2).
- [x] Native MQTT trigger syntax, editor controls and migration/import behavior, including
  automatic topic subscriptions and waits inside actions/scripts (v0.7.6).
- [x] Bind discovered MQTT device triggers to device registry IDs for `trigger: device`,
  with a device/action picker, repeat presses, waits and exact entity permissions (v0.7.11).
- [x] Device-discovery envelopes with shared settings, child-device context, updates,
  removal, reconnects and migration from/to single-component discovery (v0.7.4).
- [x] Add protocol tests for controls, retained replay, wildcard topics, fragmented QoS 1,
  malformed packets, reconnects, config changes, duplicate IDs and availability (v0.7.2).
- [x] Birth/will messages and queued-overload protocol coverage, including subscription
  acknowledgments, disconnects, shutdown, reconnects and configuration changes (v0.7.5).
- [ ] Extend protocol coverage to higher QoS and advanced fields as their implementation lands.
  Discovery subscriptions and commands support QoS 0/1/2 in v0.7.22, with acknowledgment,
  duplicate, failure/recovery and built-in-broker tests. Native automation/script subscription
  QoS follows in v0.7.23, including imports, editor controls, nested waits and shared-filter
  updates. The built-in broker adds QoS 1/2 delivery in v0.7.24, with retained bursts,
  queue limits, acknowledgment timeouts, legacy protocol flags and real-server coverage.
  JSON attributes, sensor expiry and binary-sensor off delays follow in v0.7.25, with
  bounded payloads, lifecycle tests and production-host verification. Other advanced
  fields remain open; persistent MQTT sessions are not implemented.
  v0.7.32 adds basic/JSON RGB/RGBW/RGBWW/HS/XY lights, white channels, effects,
  temperature units, transitions/flash, command retention and device-panel controls.
  Protocol and production-host coverage checks partial reports, invalid requests,
  discovery edits, reconnects and acknowledgment failures. Template-schema lights
  follow in v0.7.62 below; other advanced domain fields and physical-light checks remain open.
  v0.7.33 adds fan direction/oscillation/presets, per-field reports and resets,
  validated speed ranges and service-editor fields. Protocol, production-host and
  UI tests cover error paths, retained commands and discrete speed selection;
  physical-fan checks remain open; relative-speed actions follow in v0.7.36 below.
  v0.7.34 adds cover tilt controls, legacy/angle-based tilt ranges, validated movement,
  disabled capabilities and stopped/position reconciliation. Protocol, device-panel and
  production-host tests cover command failures, retained ordering and QoS 2 routing;
  live physical-cover checks and the other advanced domains remain open.
  v0.7.35 adds climate presets, fan/vertical/horizontal swing modes, humidity,
  temperature ranges, power commands and native temperature units. Protocol and
  production-host tests verify preflight validation, per-field reports, QoS, failure
  recovery and home/device unit conversion. The device panel adds the controls and
  cancels pending thermostat adjustments on navigation; live HVAC checks remain open.
  v0.7.36 adds MQTT fan increase/decrease-speed actions, optional percentage steps,
  discrete speed bands and action metadata. Protocol and production-host tests
  cover reported/optimistic state, invalid targets, unknown speed and delivery failures.
  v0.7.37 completes MQTT lock/open commands, code formats/templates, opening and reset
  reports, per-command validation and optimistic updates after acknowledgment. The
  device panel accepts codes and exposes supported latch controls. Protocol, UI and
  production-host checks cover failures and exact-target code routing; live locks remain open.
  v0.7.38 extends report ordering to lights, fans, covers, climate and value controls.
  Fresh reports override pending optimistic estimates even when values repeat;
  partial reports preserve unrelated updates. Discovery replacement invalidates old
  command plans. Protocol regressions cover acknowledgment interleavings and lifecycle changes.
  v0.7.39 adds switch optimism/toggle/reset handling and switch/button retained commands,
  including the abbreviated retention setting. Commands validate every target and preserve
  reports received during acknowledgment; buttons record successful press-request times.
  Protocol and production-host tests cover failure/recovery, discovery changes, scalar
  payloads and retained replay. Persisted state and live-device checks remain open; group membership follows in v0.7.63.
  v0.7.40 adds number/select/text command retention and validation of all targets before
  the first publish. All writable MQTT domains now share command execution, acknowledgment
  handling and discovery-lifetime guards. Protocol and production-broker tests cover
  invalid batches, retained replay, empty text, templates and delivery failure/recovery.
  v0.7.41 adds sensor numeric/enum/temporal validation, null/reset handling and total-meter
  reset metadata. Invalid readings cannot refresh expiry; metadata and Unicode states
  are bounded consistently with the production host. Protocol and production-host tests
  cover reports, reset metadata, attributes, discovery edits and reconnects.
  v0.7.42 connects sensor force updates through the SDK, host, state events and recorder.
  Accepted repeated readings/attributes retain history samples; invalid reports, idle
  timers and unchanged discovery do not. Protocol, production-host and recorder tests
  cover defaults, discovery edits/reconnects, history APIs and disk persistence.
  Expiring sensor reading age follows in v0.7.64 and timed binaries in v0.7.69; non-expiring recovery
  and complete unit compatibility remain open. Group membership follows in v0.7.63.
  v0.7.43 preserves all device identifiers, normalized connections and model IDs for
  readings and remote actions, including connection-only devices. Aliases share device
  and action identities; malformed metadata and conflicting child/action definitions
  are rejected before replacement. Wasm and production-host tests cover registry links,
  action routing, foreign-device isolation and persistence. Standalone device registration,
  component child devices, configuration URLs and registry consolidation remain open;
  see the coverage guide for cold-start event identity and parent-link limitations.
  v0.7.44 adds event discovery for buttons, doorbells and motion, with validated types,
  templates and distinct timestamps for repeated events. Wasm and production-host tests
  cover automation/history delivery, retained replay suppression, bounds, edits/removal,
  availability and restart. v0.7.45 restores event timestamps/details across reconnects
  and restarts, scoped to broker/account and event configuration. Tests cover migration,
  topic changes, corrupt/full storage and production automations ignoring recovery.
  Physical-device checks remain open.
  v0.7.46 adds alarm-panel discovery, reported states, all arm/disarm/trigger actions,
  supported modes and independent code requirements/templates. Protocol, production-host
  and card tests cover exact-target codes, batch validation, QoS, failure/recovery and
  text/long numeric code entry. Physical alarm-panel checks remain open.
  v0.7.47 adds device trackers with home/away/custom reports, GPS and explicit zone
  membership, optional zone access, fresh presence timestamps, and person/automation
  propagation. Protocol and production-host checks cover invalid locations, partial
  reports, zone edits, permissions and lifecycle. Physical tracker checks remain open.
  v0.7.48 adds humidifier/dehumidifier discovery, current/target humidity, modes,
  actions, templates and per-field optimism. Protocol, device-panel and production-host
  tests cover validation, report ordering, QoS/retention and failed delivery/recovery.
  Physical-device verification and the remaining MQTT domains stay open.
  v0.7.49 adds binary/position-reporting valves, native/inverted range conversion,
  supported movement controls, templates and report ordering. Protocol, device-panel
  and production-host checks cover read-only valves, invalid batches, QoS/retention,
  motion reports and failure recovery. Physical-valve verification remains open.
  v0.7.50 adds water-heater discovery, native temperature ranges, operating modes,
  separate power commands, templates and per-field estimates. Protocol, device-panel
  and production-host checks cover read-only devices, invalid combined requests,
  report ordering, edits and delivery failure. Physical heaters, persisted readings
  and the remaining MQTT domains stay open.
  v0.7.51 adds sirens/chimes with typed tones, volume/duration, plain/JSON reports,
  command/off templates and explicit device-panel actions. Protocol, panel and
  production-host tests cover zero values, invalid batches, partial reports and
  acknowledgment/failure handling. MQTT 0.55.0 adds persisted optimistic siren state,
  typed tones, volume and duration, with no sound replay on reconnect or restart.
  Six recovery tests and a real server/broker disk-restart test cover availability,
  corruption, discovery lifecycle, failed writes/delivery and explicit restored-state
  toggle. The complete 345-test MQTT Wasm suite passes. Physical sirens remain unverified.
  v0.7.52 adds state-schema vacuums: cleaning controls, fan speeds, custom commands,
  partial status reports and device-panel actions. Protocol, panel and production-host
  tests cover capability validation, report ordering and failed delivery. Physical
  vacuums and persisted readings remain open.
  v0.7.54 adds date/time/datetime discovery, ISO report validation, timezone-aware
  date/time actions, command templates and explicit device-panel editing. Protocol,
  panel and production-host tests cover leap dates, daylight-saving gaps/repeats,
  partial/null reports, precision, permissions and delivery/recovery. Physical-device
  checks, persisted readings and the remaining domains/advanced fields stay open.
  MQTT 0.56.0 restores optimistic date/time/datetime settings without replaying
  commands, preserving canonical UTC and microseconds. Seven recovery fixtures and
  a real server/broker disk-restart check cover all three domains, availability,
  ordering, storage failures and discovery/account isolation. All 353 MQTT harness
  tests pass. Report-only vacuum activity, fan settings and measurements intentionally
  wait for fresh device reports; countdowns and commands never invent activity.
  v0.7.55 adds scene and notification discovery, explicit activation/message controls,
  the device-scenes list and persistent last-action timestamps. Protocol, panel,
  server-routing and real-broker tests cover templates, target validation, partial
  delivery, QoS/retention, failed sends and recovery without replay. Physical-device
  verification and the remaining domains/advanced fields stay open.
  v0.7.56 adds lawn-mower activity reports, supported movement controls, command
  templates and persistent optimistic activity. Protocol, panel and production-host
  checks cover read-only devices, invalid batches, fresh reports during acknowledgment,
  delivery failures, discovery migration and restart without replay. Unrelated discovery
  edits now preserve unchanged availability across MQTT domains. Physical mowers
  and the remaining domains/advanced fields stay open.
  v0.7.57 adds MQTT tag readers, scan observers and native tag automation events bound
  to the reader's registry identity. Protocol and host tests cover repeated scans,
  retained replay suppression, templates, discovery edits/migration/removal and invalid
  reader references. Real-broker tests exercise native tag automations and restart.
  Physical readers and the remaining domains/advanced fields stay open.
  v0.7.58 adds MQTT update entities, version/progress reports, release notes, explicit
  installation and persistent skip preferences. Protocol, panel, routing and real-broker
  tests cover partial reports, invalid payloads, availability/capability preflight,
  permissions, partial delivery, persistence failures and restart without command replay.
  Physical firmware installations, broader version strategies and the remaining domains/
  advanced fields stay open; see the MQTT coverage contract.
  v0.7.59 adds MQTT infrared emitters/receivers, signed timing commands, code-format
  conversion, live capture events, receiver inspection and persistent action timestamps.
  Protocol, panel, routing and production-broker tests cover roles, permissions, templates,
  bounded captures, QoS, failures and restart without signal/command replay. Physical IR
  hardware and automatic protocol recognition of captured remote buttons remain open.
  The v0.7.58 CI fuzz check exposed a stale nested lockfile; v0.7.59 refreshes it.
  v0.7.60 adds MQTT image entities with binary/base64 payloads, local URL templates,
  bounded private image storage and scoped card/drawer viewing. Protocol, UI and real-server
  checks cover retained restart, discovery edits/migration, invalid captures, memory limits,
  chunk integrity and read permissions. Internet image URLs, authentication/self-signed
  image servers and physical verification remain open.
  v0.7.61 adds MQTT camera snapshots: binary/base64 frames, native signed snapshot
  delivery and snapshot-first cards/drawers. Real-frame protocol and server tests cover
  metadata protections, retained restart, migration, exact image delivery, scoped tokens,
  disabled plugins and revocation during a read. Physical MQTT cameras remain unverified.
  v0.7.62 adds template-schema lights: custom report and command templates, brightness,
  RGB/HS commands, temperature, effects, flash/transition, QoS and retained commands.
  Protocol and production-broker tests cover partial reports, invalid fields, bounded
  templates, batch preflight, discovery edits, reconnects and acknowledgment failures.
  Optimistic light-state persistence follows in v0.7.71 below; physical template-light checks remain open.
  v0.7.63 adds device-controlled group membership across MQTT discovery components.
  Member IDs resolve within the same plugin/domain and update after discovery changes;
  the drawer opens exact members. Group controls keep their own topics and permissions.
  Protocol, UI and production-broker tests cover late/removed members, invalid edits,
  cycles, migration, reconnects, scoped control and list bounds. Physical groups remain unverified.
  v0.7.64 restores expiring sensor readings and meter reset timestamps with their original
  deadline across restarts/reconnects. Availability still gates recovery; invalid reports,
  attributes and metadata edits cannot extend age. Protocol and production-broker tests
  cover disk restart, expiry, account isolation, corrupt/full storage and source changes.
  Timed binary sensors follow in v0.7.69: original expiry and delayed-OFF deadlines survive
  restarts/reconnects, with expired readings unavailable and elapsed OFF delays settled
  before recovery. Protocol and production-broker tests cover disk restart, availability,
  repeated/reset/invalid reports, metadata/source edits, migration/removal and storage failures.
  v0.7.70 restores optimistic switch/number/select/text states after successful commands
  or accepted reports, without publishing commands during recovery. Fresh reports win
  during acknowledgment; invalid values cannot replace usable state. Protocol and
  production-broker tests cover disk restart, no replay, availability, account isolation,
  discovery lifecycle, corrupt/full storage and text/reset bounds. Non-expiring ordinary
  readings, other optimistic control domains and physical checks remain open.
  v0.7.71 adds per-field light recovery across basic/JSON/template schemas. Estimated
  brightness, colors, temperature/effects and power survive restart without commands;
  reported fields still wait for device evidence. Protocol and production-broker tests
  cover mixed fields, resets, normalized values, hidden off-state settings, no replay,
  failures and discovery lifecycle. Other optimistic control domains remain open.
  v0.7.72 adds per-field fan recovery: power, speed, direction, oscillation and presets
  survive restart without device commands. Reported/read-only fields wait for evidence;
  normalized values, resets and hidden off-state settings survive. Protocol and
  production-broker tests cover full disk restart, relative commands after recovery,
  acknowledgment ordering, migration/removal, invalid storage and zero-step no-ops.
  Other optimistic domains and physical-fan verification remain open.
  v0.7.73 adds optimistic lock-state recovery without replaying lock/unlock/latch
  commands or storing entered codes. Reported locks still require evidence; assumed
  state remains explicit. Protocol and production-broker tests cover full disk restart,
  reset/report ordering, failed delivery, corrupt/full storage and discovery lifecycle.
  Other optimistic domains and physical-lock verification remain open.
  v0.7.74 adds cover state/position/tilt recovery, preserving normalized estimates and
  learned combined tilt-report behavior without replaying commands. Reported/read-only
  fields still require evidence. Protocol and production-broker tests cover full disk
  restart, slat endpoint selection, stops, resets, failures and discovery lifecycle.
  Other optimistic domains and physical-cover verification remain open.
  v0.7.75 adds per-field climate recovery for targets, modes, presets and fan/swing
  settings, including inactive setpoints and the last active mode. Measurements and
  reported/read-only fields still require evidence. Protocol and production-broker
  tests cover disk restart, no replay, native units, resets, corruption, failures and
  discovery lifecycle. Other optimistic domains and physical-HVAC checks remain open.
  v0.7.76 adds independent water-heater mode/target recovery without replaying commands
  or restoring tank measurements. Protocol and production-broker tests cover disk
  restart, mixed fields, native units, resets, power commands, failed delivery/storage
  and discovery lifecycle. Other optimistic domains and physical-heater checks remain open.
  v0.7.77 adds independent humidifier power/target/mode recovery without replaying
  commands or restoring measurements. Protocol and production-broker tests cover disk
  restart, explicit toggle, fractional targets, rounded reports, resets, disabled modes,
  mixed fields, failures and discovery lifecycle. Other optimistic domains and physical
  humidifier/dehumidifier checks remain open.
  v0.7.78 adds valve state/position/direction recovery without replaying movement.
  Protocol and production-broker tests cover disk restart, explicit toggle, reversed
  ranges, resets, stop behavior, reported/read-only controls, corruption, delivery and
  storage failures, and discovery lifecycle. Other optimistic domains and physical
  valve checks remain open.

- [ ] Reproduce the 2026-12-12 live MQTT compatibility warnings with the actual discovery
  payloads: Z-Wave `homeassistant/light/nodeID_8/rgb_dimmer/config` is rejected;
  number/switch availability templates report "Unexpected text after a quoted value";
  Zigbee2MQTT `bridge_network_map` reports "Unsupported expression or variable".
  v0.7.66 adds upstream-derived fixtures and bounded inline conditions/comparisons,
  JSON object commands and report-time clock formatting. Basic RGB mode hints no longer
  reject discovery. Protocol and production-broker tests cover availability gating,
  scaled brightness, RGB commands, reconnects and bounded error paths.
  v0.7.68 adds upstream RGB+CCT white-channel templates, bounded local assignments,
  arithmetic, boolean conditions, numeric min/max clamps and native-unit endpoint handling.
  Protocol and production-broker fixtures exercise white/RGB exclusivity, channel commands,
  errors, resource bounds and reconnects. Still obtain the exact live discovery payload
  and verify the physical device.
  Log messages alone do not contain the failing templates.
  An admin-only, read-only HTTPS endpoint now retrieves one bounded retained discovery
  payload from the built-in broker, without sharing broker credentials. Authentication,
  scope/revocation, reserved-topic isolation, malformed payloads and size limits are tested.
  Deploy v0.7.66 before using it to capture the reported device's announcement.

- [x] Persist the built-in broker's retained messages across server restarts (v0.7.67).
  Bounded SQLite storage commits updates/deletions before delivery or acknowledgment,
  preserves QoS and rejects failed writes without replacing the previous value. Radio
  restrictions persist before services start; private control payloads stay in memory.
  Protocol tests cover restart replay, retained commands/wills, limits, read-only/full
  storage, atomic reservation changes, stale handles and damaged/future databases.
  Production tests restore discovery and an expiring sensor without reannouncement,
  preserving its original reading deadline. Persistent MQTT sessions remain separate work.

- [x] Vacuum room cleaning (v0.7.53): persistent room-to-segment assignments,
  reviewed-map snapshots, `vacuum.clean_area`, typed segment command templates and
  a room picker. Full target/room preflight, stale maps, permissions, persisted
  assignments, missing reports after restart and partial delivery have regression
  coverage. Physical-device verification remains part of the MQTT follow-up above.

- [x] Verify representative Zigbee2MQTT, ESPHome, Tasmota and other discovery fixtures;
  keep unsupported templates visible instead of silently accepting them (v0.7.26).
  Synthetic fixtures record reviewed upstream revisions and exercise readings, commands,
  partial messages, reconnect replay and removal. Unsupported syntax appears in entity
  attributes and logs, including remote actions. The 65 MQTT Wasm tests and production-host
  expiry/diagnostic test pass; advanced domain features and live-device checks remain open.

## 2. Finish shipped integrations

- [x] Hue lights, room/zone groups and scenes; link-button pairing, connection tests,
  recoverable authentication, missing permissions, cached inventory and removed resources
  (v0.7.12; protocol fixtures, not a live-bridge verification).
- [x] Hue sensor readings: motion/camera/grouped motion, temperature, individual/grouped
  illuminance, battery, contact and tamper; modern/legacy report formats, invalid/disabled
  readings, disconnected devices and cached inventory recovery (v0.7.13; protocol fixtures).
- [x] Hue sensor enable/sensitivity controls with reported capabilities/ranges, configuration
  entities, multi-target validation, push updates and failure/recovery tests (v0.7.19).
- [x] Hue MotionAware security/convenience-area resources.
  Existing-area readings, health, enable/sensitivity controls, ownership recovery and
  live updates are implemented in v0.7.20 with protocol fixtures. Hue plugin 0.7.0 adds
  explicit area creation, updates and deletion with fresh bridge/participant validation,
  automation dependency checks and reconciliation without write retries. All 45 Hue
  harness tests pass, including five management cases; release Wasm and strict guest/host
  clippy pass. Management schemas are pinned to public secondary implementations;
  authenticated official schema and physical Bridge Pro verification remain open below.
- [x] Hue button/rotary events and push updates, with bounded event-stream parsing, reconnects,
  polling fallback and persisted replay suppression (v0.7.14; protocol and production routing tests).
- [ ] Verify Hue lights, sensors, button/rotary actions and reconnects with a real bridge.
- [x] UniFi local API: authentication, controller-route/site detection, devices/clients,
  persistent MAC-based presence, supported restart controls and connection testing (v0.7.10).
  Protocol tests cover controller variants, revoked keys/rotation, pagination and failures.
- [ ] UniFi: automatic controller-address discovery, push updates and additional documented
  controls (PoE/Wi-Fi), plus a real-controller check. Legacy expiring password sessions are
  not used by the API-key implementation; do not advertise unimplemented controls.
  UniFi 0.3.0 adds reported PoE port power-cycle buttons with incremental bounded discovery,
  fresh identity/capability checks before every command, unavailable recovery and no retry
  or replay. All 25 UniFi protocol tests and Wasm build/clippy pass. Controller discovery,
  push, Wi-Fi controls, PoE enable/disable and physical verification remain open.
- [x] UniFi legacy registry cleanup for upgrades from packages before 0.1.1 (v0.7.21).
  A complete successful inventory prunes this plugin's stale registry entries, including
  uncached devices from an old controller. Failed refreshes preserve unavailable entries;
  cold-start persistence, user customizations, shared devices and ownership are tested.
- [x] UniFi Protect 0.1.0 as its own plugin (`unifi-protect`): Integration API key setup,
  cameras with snapshots and RTSP video, motion and smart-detection sensors, detection and
  doorbell event entities with device triggers, floodlights, sensors, chimes and alarm mode,
  live events and device changes over two WebSockets. Discovery suggests it beside UniFi
  Network for one console (`discovery.alongside`). Ten protocol tests against a fake console.
- [ ] UniFi Protect: verify against a real console (the owner's runs Protect on its own
  console), including the unencrypted RTSP port 7447 and the event stream's shapes; then
  consider controls (light modes, chime rings, PTZ, alarm arming) and audio detections.
- [x] Audit all 73 bundled integrations and remove status-only Alexa/UniFi previews from
  normal bundled and online browsing (v0.7.9). Previews no longer request credentials or
  network access. The [catalog audit](docs/catalog-audit.md) records the Lutron build blocker too.
- [ ] Restore Lutron to the catalog with a reproducible, verified pairing-credential build
  or setup path. The default build currently embeds a placeholder that real bridges reject;
  fake-device tests alone must not qualify it for release.

## Home equipment: xTool and connected appliances

Inventory checked 2026-12-12: the xTool monitor is implemented but withheld pending
the integration work below. Miele cloud monitoring is implemented and admitted to the
catalog, alongside LG ThinQ laundry polling. Sub-Zero/Wolf/Cove monitoring is implemented
but withheld for remaining sign-in/model validation. SmartThings supports main
and named washer/dryer/dishwasher/oven components; actual household models remain unverified.

- [ ] Add a local xTool monitor, prioritizing P2/P2S. The owner's model is provisionally
  P2S (recalled as “PS2S”); determine model, serial and firmware from the device during
  setup rather than requiring a guess. Cover legacy REST and newer P2S TLS-WebSocket
  firmware, manual hosts and verified discovery, connection testing and re-pairing where
  required. Group machine status, running/paused state, job progress/completion, reported
  temperatures and accessory state under the machine. Expose only reported capabilities.
  Test offline/reconnect, malformed/partial reports, XCS/Studio connection contention,
  job event deduplication and exhaust-fan automations. An unreachable machine must not
  become “job finished.” Monitoring must not start jobs or alter machine settings.
  Keep real P2/P2S verification separate from fixtures; no catalog scaffold.
  - [x] Internal protocol foundation: legacy P2 push framing and REST snapshots,
    P2S V2 binary framing/checksums, response IDs, pairing replies and read-only
    request builders. Sixteen native tests cover independent reference vectors,
    all fragment boundaries, corruption/size limits, authentication replies and
    unknown/error states; native clippy and the Wasm release build pass. CI runs
    these tests explicitly. See `plugins/xtool-protocol/README.md` for the pinned
    reference and fixture limits. This library is not an installable monitor.
  - [x] Wire the protocol into manual-host LAN HTTP/TLS-WebSocket connections,
    shared setup/pairing, model/serial verification, grouped device/entities,
    reconnect/heartbeat handling and deduplicated job events. Seventeen Wasm
    harness tests cover both protocols, button confirmation/denial/expiry,
    contention, response correlation, bounded WebSocket frames, permissions,
    credential scoping, missing reports, outages and restart recovery. The SDK
    now sends masked binary frames and bounds frame/message reassembly.
  - [x] Legacy live updates on port 8081: bounded binary/text messages, fragmented
    frames, heartbeat timeout, optional permission and HTTP fallback; job, lid
    and baseplate reports. Cancellation suppresses completion even when reported
    during a poll. Polling alone cannot emit success after a missed live update.
    Twenty-three Wasm tests now include real automation-engine checks using the
    monitor's outputs and a fake exhaust-fan service for both firmware protocols:
    running starts the fan, confirmed completion runs the finish action, and
    outages, cancellation/failure and reconnect do not produce false completion.
  - [x] P2/P2S reported peripherals, temperatures and alarm monitoring, with bounded
    optional polling, literal-zero preservation, unknown/unavailable recovery and scoped
    live alarm events. Fix V2 CPU temperature units and queued WebSocket updates.
    Thirty-one Wasm harness tests and 23 native protocol tests pass; protocol/plugin
    clippy passes. External paired-accessory protocols and unrecognized alarm channels
    remain unsupported; reported alarms are never inferred from a missing field.
  - [x] Implement bounded V1/V2 UDP discovery with nonce/source validation and live
    model/serial checks. Setup offers named addresses, labels unconfirmed announcements,
    expires results after ten minutes and never selects or pairs automatically.
    Additive UDP v0.2 receivers preserve independent grants, reserved ports and socket
    budgets. All 39 xTool Wasm, 26 protocol, 47 LAN and two host IPC tests pass.
    Reserved mDNS port 5353 remains unavailable to raw plugin sockets; manual hosts
    remain supported when a discovery path is unavailable.
  - [ ] Verify discovery and monitoring against the household cutter before claiming
    physical P2/P2S compatibility or admitting the package to normal catalog browsing.
- [ ] LG laundry: add ThinQ account setup and appliance discovery, cycle/job state,
  remaining/completion time and notifications where supported. Cover credential expiry,
  region errors, rate limits, device grouping and unavailable/recovery behavior. Confirm
  whether the household washer/dryer use LG ThinQ or Samsung SmartThings.
  LG ThinQ 0.1.0 implements personal-token/country setup, model-profile-backed laundry
  readings, multi-section device grouping, reported errors and durations, persistent
  rate limits and unavailable/recovery behavior. Ten Wasm tests include real automation
  state transitions, two-device throttling, profile-shape identity changes and non-JSON
  auth failures; build/clippy pass.
  Admitted for polling monitoring. AWS IoT push, appliance control/energy history and
  household-model verification remain separate; countdowns do not imply completion.
- [ ] Samsung laundry: verify and complete the existing SmartThings appliance mappings
  against the household models, including named components, cycle transitions, timing,
  authentication/recovery and setup tests. The current generic mapping is not evidence
  that every Samsung appliance capability works.
  SmartThings 0.2.0 adds named appliance components with stable main IDs and shared
  physical devices, correct oven states/phases, validated reported timing/progress,
  health gating, rate-limit backoff and startup/outage recovery. Fourteen Wasm tests
  cover these paths and existing controls; build/clippy pass. Samsung-specific
  capabilities and physical household verification remain open; no completion event
  is inferred from a timer.
  SmartThings 0.3.0 adds normal sign-in/callback/connection-test setup, fixes the OAuth
  endpoint paths, removes the third-party redirect default, validates expiring random
  state and binds rotating tokens to configured credentials. Rejected credentials stop
  retrying across restarts; errors never echo token-response bodies. Twenty-three Wasm
  tests and a packaged-server setup smoke pass. Manual callback handoff and the explicit
  advanced code-completion service remain; live account verification is still separate.
  SmartThings 0.4.0 adds named multi-device selection and complete inventory refresh on
  connection, explicit testing and the first poll after five minutes. Valid snapshots
  reconcile device/component/capability changes while keeping stable IDs; partial or
  malformed pages preserve unavailable registry entries. Thirty-one Wasm tests, two
  packaged-server setup checks and strict guest/harness clippy pass.
- [ ] Miele dishwasher: add account/device selection and monitoring using the official
  Miele API; evaluate the local protocol as an alternative. Include program, phase,
  remaining time, door and alerts only where reported; test authentication, stale data,
  reconnects and cycle-completion automations. Confirm the dishwasher's connectivity.
  Miele 0.1.0 implements modern/legacy OAuth, normal setup with protected callback
  handoff, token rotation, selected/grouped appliances and reported-only monitoring.
  Seven Wasm tests, three server setup tests, ten UI tests and a real packaged-server
  setup smoke pass. Catalog packaging/publisher checks pass. Miele 0.2.0 adds bounded
  cloud SSE updates with partial inventory merge, heartbeat expiry, reconnect backoff
  and polling fallback. `miele_cycle_completed` fires only for observed running cycles
  ending in reported completion, preserving pauses and resetting after interruptions.
  Twelve Wasm tests include real automation-engine coverage; five host-stream and three
  production HTTP transport tests plus strict guest/host/server clippy pass. Automatic
  callback capture, household account/device verification and local implementation
  remain open; local pairing risks and requirements are assessed in the plugin README.
- [ ] Wolf appliances: identify connected models and add Sub-Zero Group Owner account
  setup, model-derived devices/entities, status, temperatures, preheat/timer events and
  alerts where available. Cover token refresh/re-authentication and cloud push recovery.
  Evaluate local BLE separately; do not claim all Wolf models are connected or supported.
  Source-only Sub-Zero 0.1.0 implements email/password and bounded SMS setup,
  PKCE/state/nonce validation, account-scoped rotating credentials, appliance selection
  and read-only reported snapshots. Ten Wasm tests verify setup, malformed responses,
  persistent-401 reauthentication, stale-data recovery and fixed read-only requests;
  build/clippy pass. CAPTCHA/additional challenges, actual owner login/SMS, household
  models and Celsius settings remain unverified or unsupported. SignalR/Firebase/BLE,
  guaranteed preheat/completion notifications and controls remain open. Keep withheld.

References: [maintained xTool integration](https://github.com/thecodingdad/ha-xtool)
([protocols](https://github.com/thecodingdad/ha-xtool/blob/main/docs/PROTOCOL.md));
[BassXT archive and successor](https://github.com/BassXT/xtool);
[LG ThinQ](https://www.home-assistant.io/integrations/lg_thinq/);
[Miele](https://www.home-assistant.io/integrations/miele/);
[Sub-Zero/Wolf/Cove integration](https://github.com/orienw/ha-subzero);
[manufacturer connectivity](https://www.subzero-wolf.com/owners/connected-appliances).

## 3. Notification destinations

- [x] Telegram, Discord and Slack text notifications, setup fields, send pages and
  automation actions (v0.7.1; fake-provider tests pass, live-account checks outstanding).
- [x] Discord bot and Slack incoming-webhook options, with explicit selection and
  backward-compatible defaults (v0.7.3).
- [x] Add ntfy with topic/server configuration, authentication, send action, useful
  errors and delivery tests; cover hosted and self-hosted setup explicitly (v0.7.7;
  protocol tests cover hosted, custom internet and local servers; live checks outstanding).
- [x] Pushover: app token and user/group key, `pushover.send` with title, priority -2..2
  (emergency retry/expire limits), sound, devices and links, connection check through
  user validation and a test message (fake-API tests pass; live-account checks outstanding).
- [x] Gotify: internet (HTTPS) or local (HTTP/HTTPS) servers with base paths, application
  token in a header, `gotify.send` with title and priority 0–10, a health check and a test
  message (fake-server tests pass; live-server checks outstanding).
- [x] Email over SMTP: `runewatt:smtp@0.1.0` (host-written messages that refuse header
  injection, implicit TLS/STARTTLS with no downgrade, AUTH PLAIN/LOGIN only over TLS,
  all-or-nothing recipients; internet servers at pinned public addresses with platform TLS,
  LAN servers through `lan:tcp` grants, plain only on the LAN without a login; one session at
  a time and 60 an hour per plugin) and the `runewatt.email` plugin (`email.send`, connection
  check, test email). Scripted-server tests pass; live providers outstanding. Self-signed
  LAN servers need a trusted CA or a plain relay without a login.
- [ ] Verify the existing destinations with live accounts when available. Add attachments,
  multiple named destinations and other features only with explicit supported behavior.
- [x] Matrix: custom internet and local homeservers, with exact server permissions,
  base paths/ports and reconfiguration tests (v0.7.8; live-account checks outstanding).
- [x] Shared setup for Telegram, Discord (bot/webhook), Slack (bot/webhook), Matrix and
  ntfy, with honest connection checks and an explicit test message (v0.7.18). Protocol
  fixtures and real-server tests cover failures, saved secrets and independent grants;
  live-account verification remains outstanding.
- [x] Matrix encrypted rooms: persistent device/session keys, recipient device tracking,
  key sharing/verification and rotation, with encrypted delivery and recovery tests.
  Matrix 0.4.0 uses vodozemac inside Wasm, with dedicated-device password sign-in or
  token setup, explicit fingerprint approval, durable Olm/Megolm state, membership/key
  rotation and no plaintext fallback. All 46 notification harness tests pass, including
  17 encrypted/password/recovery cases with an independent decrypting recipient; release
  Wasm and strict guest/harness clippy pass. Live homeserver/client checks remain open;
  SAS/QR cross-signing, SSO and chat/history/key-backup features are not implemented.

## 4. Installation should end in a working connection

- [x] Plugin logs (v0.7.65): full-screen viewer, monospace rows, severity/search
  highlighting, text and level filters, live/pause/refresh, exact filtered copying,
  and scroll preservation. Tests cover stale requests, errors, focus restoration,
  complete snapshots and polling. Browser visual verification remains outstanding
  because the browser inspection host was unavailable during this change.

The shared contract and panel landed for Hue and UniFi in v0.7.15, with real-server failure
and permission checks and component tests for pairing/recovery. Installation now hands off
to settings; it does not claim connectivity. [Contract and remaining adoption](docs/plugin-setup.md).

- [ ] Shared setup flow for authentication, pairing, prerequisites and a connection test.
  Distinguish installed, needs setup, connected and unavailable. Do not silently accept
  a dead endpoint or report that installation alone verified the connection.
  MQTT adopted it in v0.7.16 with authenticated connection/subscription/ping checks and
  real-server coverage for default setup, denied permissions and recovery. Matter follows in
  v0.7.17 with a server probe, snapshot validation and prerequisite guidance. Notification
  providers follow in v0.7.18 with read-only checks and explicit delivery tests. Add
  automated prerequisite checks; Matter radio/network
  readiness and commissioning from the setup panel remain unfinished.
- [ ] Make credential refresh, re-pairing, wrong accounts/addresses and prerequisite
  failures recoverable from the same panel. Preserve independent permission choices.
  Named setup choices now fill only a settings draft, with manual entry and explicit
  saving. Server checks exclude secrets and undeclared fields; changing suggestions
  preserves unsaved edits. Five server and 18 UI checks pass, and a 360px panel with
  enlarged laptop text has no overflow. Plugin-specific adoption continues below.
- [ ] Use MQTT, Hue, UniFi, Matter and notifications as end-to-end setup test cases.

## 5. Daily-use providers and migration

- [x] Read-only CalDAV calendar provider: account setup, event ranges, time zones, recurrence
  and triggers (v0.7.29).
  The shared read API lands in v0.7.28: bounded `calendar.get_events`, multi-provider merging,
  timezone validation and scoped calendar REST endpoints, with protocol/error-path and
  real-server permission tests. [Calendar contract and remaining work](docs/calendars.md).
  v0.7.29 adds read-only CalDAV account discovery, bounded expanded event reads, timezone
  handling, unavailable/recovery states and inventory cleanup. A live Radicale Wasm check
  verifies exclusions, moved occurrences and DST. Automation tests cover occurrence identity,
  all-day timezones and offset changes during in-flight reads. Provider-driven automation
  checks verify distinct same-title events and all-day times; a live Radicale check verifies
  actions for ordinary and moved occurrences, DST, and no action for excluded/originally
  scheduled moved occurrences. Other CalDAV services remain unverified; event writing is
  outside this read-only provider.
- [x] Calendar feed (iCal) subscriptions (v0.9.8; one [Calendars](plugins/calendars/README.md) plugin with CalDAV since v0.9.76):
  private iCal and `webcal://` addresses kept as secrets, local RFC 5545 recurrence and
  timezone expansion, conditional refreshes with backoff and day-long stale data, and the
  CalDAV event model shared through `caldav-common`. Fixture-feed unit tests and harness
  tests against a fake feed server pass; real hosted feeds remain unverified.
- [x] Weather provider: forecast APIs, location/units, refresh and stale/error states
  (v0.7.27, [Open-Meteo](plugins/open-meteo/README.md)). Includes seven daily / up to
  48 hourly forecasts, cached setup checks, home temperature units, selectable wind/rain
  units, restart-safe caching/backoff and visible stale/error states. Ten Wasm fixture
  tests, real-server API/permission checks and card tests pass. A live free-endpoint
  Wasm check passed using Berlin example coordinates; paid accounts remain unverified.
- [x] To-do provider: list/read/create/update/complete/delete, synchronization and conflicts.
  v0.7.30 adds CalDAV Tasks, standard actions and scoped subscriptions, entity-panel editing,
  conditional writes and refresh recovery. Wasm/API/setup/UI tests and live Radicale
  CRUD/external-edit verification pass; [limits and unverified servers](plugins/caldav-todo/README.md)
  are documented.
- [ ] Rank remaining migration blockers using actual imported homes: unsupported actions,
  templates, devices and dashboards should be listed with concrete remediation.

## Cameras: keep the server's work small

- [x] Existing path relays compressed RTSP video without re-encoding; the browser receives
  WebRTC or WebSocket frames and decodes locally (see [camera design](docs/cameras.md)).
- [ ] Measure CPU, memory and latency across multiple viewers and codec changes. Preserve
  one camera connection, bounded buffering and slow-viewer recovery.
- [ ] Evaluate a browser WASM decoder as a fallback for codecs that native WebCodecs/WebRTC
  cannot decode. Compare CPU/battery, worker isolation, licensing and download size before
  bundling it. WASM does not give a browser raw RTSP/TCP access; the relay is still needed.
- [ ] Audio, RTSPS, broader browser fallback and stream failure/reconnect coverage. Keep
  camera credentials server-side and retain per-camera access/revocation tests.

## Native Matter controller in a Wasm plugin

Architecture clarified by the owner: integration code must run as Wasm. Do not bundle
Node.js, another runtime or a native controller process. The proposed Node service pack
was removed, including its prerelease. The existing external-server client can remain
compatible, but a separate server must not be required by the native implementation.

- [ ] Evaluate and integrate a maintained Rust Matter controller into a Wasm plugin.
  Verify the actual `wasm32-wasip2` build and runtime, not just native Rust support.
  Project CHIP's Apache-2.0 `rs-matter` provides platform-independent protocol and
  commissioner components; compare its integration requirements with `matter-controller`.
  Preserve device attestation, fabric/session security and protocol interoperability.
  `rs-matter` 0.5.1 compiles for the actual target with its OS backend disabled and
  RustCrypto enabled. A research plugin ran pairing-code/SHA-256 vectors in the production
  host with zero capabilities. `plugins/matter-native` (`dev.runewatt.matter_native`
  0.1.0, outside the catalog) now commissions rs-matter's own light in native tests. It
  covers setup-code PASE, attestation with production PAA roots (refusal tests), a persisted
  fabric, and CASE after a restart. It reads and sets On/Off and Level, and reads Basic
  Information. Not yet run in the Wasm host or against a physical device. See
  [gate status](docs/matter-native.md#gate-status-2026-12-16).
- [x] Add permission-controlled host primitives for scoped IPv6, UDP and operational/
  commissioning discovery, with bounded resources and revocation. Matter protocol logic
  remains inside Wasm; do not bypass grants with unrestricted WASI sockets. Scoped IPv6
  unicast, scoped mDNS discovery (`runewatt:udp@0.3.0`) and the SDK's bounded `Inbox` +
  callback-driven `Task` are done, and `matter-native` binds rs-matter's network traits and
  timers onto them. Wasm fuel per callback under PASE/CASE crypto is still unmeasured.
- [ ] Complete named discovery, pairing, multi-admin, device control/subscriptions,
  reconnects, health/logs and plugin updates. Persist fabric keys and counters through
  protected plugin storage and verify encrypted backup/restart recovery without replay.
  Done in `matter-native`:
  - commissioning-window discovery and code pairing
  - On/Off and Level control, refreshed by polling
  - fabric persistence and recovery after a restart

  Missing: subscriptions, multi-admin, fabric removal, and encrypted backup restore.
- [ ] Detect IPv6 link-local/multicast, host/container networking and commissioning
  requirements before enabling it; cover supported operating systems explicitly.
- [ ] Thread still needs a border router. Detect/explain that prerequisite; the plugin
  does not supply Thread radio hardware or border routing. Verify IP commissioning and
  BLE provisioning separately, including real household Matter/Thread devices.

References checked 2026-12-11: [Matter Server OS requirements](https://github.com/matter-js/matterjs-server/blob/main/docs/os_requirements.md),
[container deployment](https://github.com/matter-js/matterjs-server/blob/main/docs/docker.md),
[MQTT discovery](https://www.home-assistant.io/integrations/mqtt/),
[MQTT device triggers](https://www.home-assistant.io/integrations/device_trigger.mqtt/).
