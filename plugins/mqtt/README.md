# MQTT (with device discovery)

Estimated valve state and position recover from v0.7.78 (package 0.53.0), preserving
normalized positions and toggle direction without sending movement commands.
See [valve recovery](../../docs/mqtt-coverage.md#valve-state-and-position-recovery-v0778).

Estimated humidifier power, target humidity and modes recover independently from
v0.7.77 (package 0.52.0), without replaying commands or restoring old measurements.
See [humidifier recovery](../../docs/mqtt-coverage.md#humidifier-field-recovery-v0777).

Estimated water-heater modes and temperature targets recover from v0.7.76 (package
0.51.0), without replaying commands or restoring old tank measurements.
See [water-heater recovery](../../docs/mqtt-coverage.md#water-heater-field-recovery-v0776).

Estimated thermostat targets, modes and fan/swing settings recover from v0.7.75
(package 0.50.0), without sending HVAC commands. Measured readings still require device
evidence. See [climate recovery](../../docs/mqtt-coverage.md#climate-field-recovery-v0775).

Estimated cover positions and tilt recover from v0.7.74 (package 0.49.0), without
sending movement commands. Combined tilt-report capability also survives restart.
See [cover recovery](../../docs/mqtt-coverage.md#cover-field-recovery-v0774).

Estimated lock states recover from v0.7.73 (package 0.48.0), without replaying lock,
unlock or latch commands or saving entered codes. Reported locks still require fresh
or retained evidence. See [lock recovery](../../docs/mqtt-coverage.md#lock-state-recovery-v0773).

Estimated fan power, speed, direction, oscillation and presets recover independently
from v0.7.72 (package 0.47.0). Restarting sends no device commands; reported fields
still require evidence, and availability remains separate. See [fan recovery](../../docs/mqtt-coverage.md#fan-field-recovery-v0772).

Estimated light settings recover field by field from v0.7.71 (package 0.46.0), across
basic, JSON and template schemas, without sending commands. See [light recovery](../../docs/mqtt-coverage.md#light-field-recovery-v0771).

Optimistic switches, numbers, selections and text controls recover their last accepted
state from v0.7.70 (package 0.45.0), without resending commands. See [recovery and report validation](../../docs/mqtt-coverage.md#optimistic-switchvalue-recovery-v0770).

Timed motion/door sensors preserve their expiry and delayed-OFF deadlines across restart
from v0.7.69 (package 0.44.0). See [recovery behavior and limits](../../docs/mqtt-coverage.md#timed-binary-sensor-recovery-v0769).

Z-Wave JS UI RGB+CCT templates are supported from v0.7.68 (package 0.43.0), including
shared RGB/white reports, warm/cold white commands and bounded local expressions.
See [template support and limits](../../docs/mqtt-coverage.md#device-templates-and-compatibility-fixtures).

MQTT cameras are supported from v0.7.61 (package 0.38.0). Raw or base64 still frames use
Runewatt's camera cards and signed snapshot endpoint. See [camera behavior and limits](../../docs/mqtt-coverage.md#camera-snapshots-v0761).

Images are supported from v0.7.60 (package 0.37.0): binary/base64 pictures and local URL
sources appear in entity cards and drawers. Configure **Image hosts** for URL sources.
See [the image contract and limits](../../docs/mqtt-coverage.md#images-v0760).

Infrared emitters and receivers are supported from v0.7.59 (package 0.36.0), including
code sending, live signal capture and restart-safe timestamps. See [the infrared contract](../../docs/mqtt-coverage.md#infrared-emitters-and-receivers-v0759).

Firmware/software update entities are supported from v0.7.58 (package 0.35.0), including
version/progress reports, release notes, explicit installation and persistent skip
preferences. See [the update contract and limits](../../docs/mqtt-coverage.md#firmware-and-software-updates-v0758).

Devices that announce themselves over MQTT using the Home Assistant discovery convention: Zigbee (Zigbee2MQTT), Z-Wave (Z-Wave JS UI), ESPHome, Shelly, Tasmota (HA mode), OpenMQTTGateway (BLE/433 MHz), rtl_433, Frigate and more.

- Package id: `runewatt.mqtt`
- Domain: `mqtt_client` (was `mqtt` in the prototype; `mqtt` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **Added in v0.7.52 (package 0.29.0):** state-schema vacuums with cleaning controls,
  fan speeds, custom commands, partial status reports and a device panel. Protocol, UI
  and production-host checks cover invalid batches, capability handling and delivery
  failures. Room-to-segment mapping/room cleaning remains explicitly unsupported;
  physical vacuums remain unverified.

- **Added in v0.7.51 (package 0.28.0):** sirens and chimes with numeric/named tones,
  duration/volume, plain and JSON reports, on/off templates and acknowledged estimates.
  The device panel stages options before an explicit action. Protocol, UI and production
  checks cover invalid requests, partial reports, zero values and delivery failure;
  physical sirens remain unverified.

- **Added in v0.7.50 (package 0.27.0):** water heaters with current/target temperature,
  operating modes, separate power commands, native Celsius/Fahrenheit units, templates
  and per-field command estimates. Read-only heaters expose readings without writable
  capabilities. Protocol, device-panel and production-host checks cover validation,
  report ordering and delivery failure; physical heaters remain unverified.

- **Added in v0.7.49 (package 0.26.0):** binary and position-reporting valves with
  scaled open/close/position commands, optional stop, reversed ranges, templates and
  read-only capabilities. Device-panel controls and service fields expose these actions.
  Protocol, UI and production-host checks cover report ordering and failure recovery;
  physical valves remain unverified.

- **Added in v0.7.48 (package 0.25.0):** humidifiers and dehumidifiers with current/target
  humidity, modes, action reports, templates and per-field command estimates. The device
  panel adds humidity and mode controls; protocol, UI and production-host tests cover
  invalid requests, report ordering and failed delivery. Physical devices remain unverified.

- **Added in v0.7.47 (package 0.24.0):** device trackers with home/away/custom reports,
  GPS and explicit zone membership, fresh presence timestamps, and person/automation
  propagation. Enable optional zone access for location resolution; basic state reports
  work without it. Physical trackers remain unverified. See
  [tracker coverage](../../docs/mqtt-coverage.md#device-trackers-v0747).

- **Added in v0.7.46 (package 0.23.0):** alarm-panel discovery with reported states,
  supported modes, code-aware arm/disarm/trigger actions, templates and QoS/retention.
  Commands wait for panel reports; failed delivery is not retried. Alarm cards support
  text/long numeric codes and filter unsupported modes. Protocol, production-host and
  card tests cover failure/recovery; physical panels remain unverified.

- **Added in v0.7.45 (package 0.22.1):** restore the last event timestamp/details across
  reconnects and restarts, scoped to broker/account and event configuration. Metadata
  edits and discovery migration preserve history; topic/template/type changes clear it.
  Corrupt/full storage cannot stop live events and produces a recoverable diagnostic.
  Use the coverage guide's recovery filters in state automations to ignore restoration.

- **Added in v0.7.44 (package 0.22.0):** event discovery with declared event types,
  JSON details, templates and distinct receipt timestamps for repeated presses.
  Retained events do not replay on subscription/reconnect. Protocol and real-server
  tests cover automations, history, lifecycle changes and invalid messages. Last-event
  restoration follows in v0.7.45; physical-device verification remains open.

- **Added in v0.7.43 (package 0.21.0):** all device identifiers, normalized network
  connections, connection-only devices and model IDs. Readings and remote actions share
  registry devices through their aliases; remote aliases keep one action entity while
  running. Invalid metadata and duplicate child/action identities preserve discovery.
  The coverage guide records bounds, ownership behavior and remaining metadata gaps.

- **Added in v0.7.42 (package 0.20.0):** sensor `force_update` / `frc_upd` and implicit
  forcing for JSON attribute topics. Accepted repeated reports reach state events and
  history; invalid input, idle timers and unchanged discovery do not add samples.
  Requires the v0.7.42 host's `entity-force-update` feature. Older hosts still accept
  ordinary readings but do not preserve identical reports as history samples.

- **Added in v0.7.41 (package 0.19.0):** validated numeric, text, enum and temporal
  sensor reports, explicit null/reset handling, and total-meter reset timestamps.
  Invalid readings preserve the last value without extending expiry. Options and
  metadata are bounded, and discovery edits/reconnects clear old readings and reset
  metadata. Persisted reading age and full unit validation remain open.

- **Fixed in v0.7.40 (package 0.18.1):** number/select/text commands honor retention
  and validate every target before sending. Invalid ranges, choices, text constraints,
  templates or extra fields cannot partially change a batch. Discovery replacement
  stops old plans, and failed delivery never triggers an automatic command retry.

- **Added in v0.7.39 (package 0.18.0):** command-only/optimistic switches, toggles,
  separate command/report payloads and reset handling. Switch/button commands honor
  retention (including `ret`), validate all targets before sending and never retry
  after failed delivery. Buttons record successful press-request timestamps. Discovery
  edits and reconnects clear cached readings; persisted state and switch groups remain open.

- **Fixed in v0.7.38 (package 0.17.1):** device reports received while a command awaits
  acknowledgment take priority over optimistic estimates, even when the reported
  value is unchanged. Partial reports affect only their fields. Removing or changing
  discovery invalidates the old command plan, including when the same config returns.

- **Added in v0.7.37 (package 0.17.0):** lock code formats and command templates,
  optional latch opening, all movement states and reset reports. Invalid reports
  preserve state; commands validate all targets before publishing and never retry
  automatically. The device panel accepts codes, clears them after each attempt,
  and shows latch opening only when supported. Physical-lock checks remain outstanding.

- **Added in v0.7.36 (package 0.16.0):** fan increase/decrease-speed actions with an
  optional percentage step. Omit it to move one supported speed, including discrete
  three- or six-speed fans. Unknown speeds require a report or an explicit speed;
  failed commands are not retried. Automation data accepts `{"percentage_step":10}`
  for a ten-point change or `{}` for one supported speed.

- **Added in v0.7.35 (package 0.15.0):** climate presets, fan/swing/horizontal swing
  modes, target/current humidity, temperature ranges and power commands. Discovery
  controls which actions appear. Requests validate all targets and templates before
  publishing; reports remain authoritative unless that field is optimistic. Native
  Celsius/Fahrenheit units convert through the host. The thermostat panel handles
  unknown readings and cancels delayed commands when closed or switched.

- **Added in v0.7.34 (package 0.14.0):** cover tilt, legacy and angle-based tilt settings,
  validated positions and disabled movement commands. The device panel exposes position
  and tilt controls only when supported. Stopped reports reconcile with later positions;
  invalid readings preserve known state. Command templates distinguish percentages from
  raw device values, and commands honor QoS/retention without automatic retries.

- **Added in v0.7.33 (package 0.13.0):** fan direction, oscillation and presets,
  per-field reports/reset payloads, validated speed ranges, command templates and
  retention. The fan panel exposes these capabilities; numbered speed selection
  no longer rounds up into the next speed. Failed commands are not retried, and
  closing or switching a fan card cancels pending slider sends.
- **Added in v0.7.32 (package 0.12.0):** basic/JSON RGB, RGBW, RGBWW, HS and XY
  lights, white channels, effects, Kelvin/mired temperature settings and JSON
  transitions/flash. The details panel offers color, temperature, white-channel and
  effect controls only when supported. Brightness percentages now work, including
  lights that encode intensity in color channels. Partial reports keep known fields;
  failed commands are never repeated automatically. See the coverage guide for limits.
- **Added in v0.7.26 (package 0.11.0):** Zigbee2MQTT presence guards, nested if/else
  and defined checks; unsupported templates are visible in entity attributes. Partial
  messages preserve readings and expiry. Command-template failures no longer send raw
  fallback values; cover `position` and additional command-template abbreviations work.
- **Added in v0.7.25 (package 0.10.0):** JSON attribute topics/templates and `tojson`,
  sensor/binary-sensor `expire_after`, and binary-sensor `off_delay`. Malformed details
  keep the previous snapshot. Repeated valid readings refresh timers; attributes and
  availability do not. See the coverage guide for payload limits and retained-state age.
- **Added in v0.7.23 (package 0.9.0):** native automation and script subscriptions accept
  QoS 0, 1 or 2, including imported triggers and nested waits. Shared filters use the highest
  requested level across automation, script and discovery consumers; edits and reconnects
  keep it current. Older hosts with topic-only snapshots remain supported at QoS 0.
- **Added in v0.7.22:** discovery `qos` supports 0, 1 and 2, including device-envelope defaults
  and component overrides. Commands at QoS 1/2 wait for broker acknowledgment, with one
  five-second deadline per service call and no automatic replay after a failure. Acknowledgment
  confirms broker receipt, not device execution. Retained history stays out of automations;
  QoS 2 duplicate suppression lasts for its handshake within the current clean session.
  The broker may grant a lower subscription QoS (the built-in broker supports all three
  levels from v0.7.24). Manually
  entered message-topic filters still request QoS 0.

- **Coverage and automation examples:** [MQTT coverage](../../docs/mqtt-coverage.md).
- **Added in v0.7.11:** discovered remotes have a device registry entry and one event entity
  listing their actions. The automation editor's **A discovered button action** picker saves
  native device triggers; waits and repeated presses work too. Updating the plugin adds the
  `event` entity domain. Existing Event automations remain supported.
- **Added in v0.7.6:** native MQTT triggers and waits subscribe automatically from enabled
  automations/scripts. The plugin update needs its new automation-topic event permission.
- **Added in v0.7.5:** online/offline status announcements and broker-held last wills.
  The default topic is `homeassistant/status`; use a separate topic when Home Assistant
  shares the broker, or leave the status topic empty to disable announcements.
- **Added in v0.7.4:** multi-component device discovery, child-device context, shared
  settings and migration from/to individual discovery topics. Invalid envelopes keep
  the prior configuration and explain the rejection in the plugin log.
- **Added in v0.7.2:** number/select/text controls, discovered button/remote events and
  optional topic filters for message events. Both event types work with the automation
  editor's Event trigger; native MQTT triggers are also available from v0.7.6.
- **status**: see the coverage guide for implemented behavior and remaining gaps
- **protocol**: MQTT 3.1.1 (CONNECT/SUBSCRIBE/PUBLISH/PINGREQ; QoS 0/1/2 commands and discovery subscriptions). Discovery: <prefix>/<component>/[<node>/]<object>/config, retained JSON with HA's abbreviations (~, stat_t, cmd_t, val_tpl, avty, dev ...). Components: sensor, binary_sensor, switch, light (default and json schema), cover, lock, fan, climate, button, number, select, text, event, alarm_control_panel, device_automation.
- **templates**: a bounded Jinja subset: value/JSON paths, simple if/else and presence checks, and float/int/round(n)/lower/upper/default(x)/string/tojson filters. Unsupported syntax is reported in `mqtt_template_errors` attributes and logs. Missing data preserves readings; failed numeric conversion needs an explicit fallback to produce a value. See the coverage guide for syntax and size limits.
- **covers**: Zigbee (Zigbee2MQTT, homeassistant: true), Z-Wave (Z-Wave JS UI gateway with HA discovery), ESPHome (mqtt: component), Shelly (with HA discovery firmware/scripts), Tasmota (SetOption19 1), OpenMQTTGateway (BLE sensors, 433 MHz), rtl_433 (with its HA discovery script), Frigate, Valetudo, Teslamate ...
- **broker**: Runewatt's own by default (`runewatt`, no login: docs/mqtt-broker.md), or your broker's address.
- **contract**: works today over runewatt:lan tcp. A host-provided runewatt:mqtt (shared broker connection, messages as events) would be better once several plugins use MQTT.
- **reference**: home-assistant.io/integrations/mqtt (discovery and abbreviations); mqtt.org MQTT 3.1.1 spec

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins mqtt::`


## Setup and connection health

Package 0.7.0 (Runewatt 0.7.16) uses the shared setup panel. Keep `broker` as
`runewatt` for the built-in broker; it needs no credentials. External brokers use
port 1883 or TLS port 8883 and their configured username/password. Save changes
and choose **Test connection**. Saving can correct authentication and address
failures without leaving the panel; omitted passwords remain saved.

The diagnostic sensor reports `installed` while waiting for subscriptions,
`connected` after successful authentication and subscription acknowledgments,
`needs_setup` for refused credentials, and `unavailable` for transport, permission
or protocol failures. Its reserved unique ID is `__runewatt_mqtt_connection`;
discovery cannot replace it. A healthy connection test sends a ping on the existing
session and waits up to five seconds for replies. It does not send device commands
or reconnect a healthy session. A disconnected test reconnects normally, including
discovery subscriptions and the configured birth message.

Keepalive pings run every 30 seconds; a missing reply after 10 seconds disconnects
and enters the existing 15-second reconnect cycle. Malformed acknowledgments are
rejected. This follows the [MQTT 3.1.1 keepalive contract](https://docs.oasis-open.org/mqtt/mqtt/v3.1.1/os/mqtt-v3.1.1-os.html).
Protocol fixtures cover authentication/configuration recovery, missing/denied
subscriptions, missing/malformed ping replies and malformed connection replies.
A real-server test verifies default built-in broker setup, independent grants and
recovery. Live external-broker/device verification remains outstanding.
