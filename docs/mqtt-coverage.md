# MQTT coverage and automation events

The `runewatt.mqtt` plugin connects to Runewatt's built-in broker by default, or to a
configured external LAN broker. This is a supported-behavior inventory, not a claim of
complete Home Assistant MQTT parity. The remaining work is in [TODO.md](../TODO.md).

## Discovery and controls

Single-component discovery uses `<prefix>/<component>/[<node>/]<object>/config`.
Abbreviations and the `~` topic prefix are expanded. An empty retained config removes
the corresponding entity or device trigger. Updated state topics stop receiving data
from the old route; changing a unique ID replaces the entity. IDs are scoped by entity
domain; two config topics cannot take ownership of the same ID in the same domain.

Device discovery (`<prefix>/device/[<node>/]<object>/config`) is supported from
v0.7.4. A single message can describe up to 256 components across a device and its
child devices. It accepts `components`/`cmps`, `child_devices`/`cdevs`, `platform`/`p`
and the existing field abbreviations. Device identifiers or connections and an origin name
are required; parents with children still need an identifier for the parent link.
Shared state/command topics and availability are inherited; component settings can override
them. Device and origin context cannot be overridden inside a component. Child entities
use their own device context and reference the parent with `via_device`.

Updates refresh metadata and detach old state routes. Platform-only entries, omitted
components and removed child devices remove the corresponding entities/triggers. An empty
payload removes everything owned by that discovery topic. Validation happens before changes:
malformed envelopes, duplicate IDs, unsupported platforms, non-UTF-8 encoding and requested
QoS outside 0–2 are logged and leave the previous configuration in place.

For migration, publish `{"migrate_discovery":true}` to the old discovery topic(s), publish
the replacement configuration with the same domain and unique ID, then clear the old topics.
Entities remain unavailable during the handoff and retain their entity IDs. Clearing an old
topic after the handoff cannot delete entities now owned by the replacement. Migration works
in either direction; triggers are inactive during the handoff.

| Component | Implemented behavior |
|---|---|
| sensor | Numeric/text/enum/date/timestamp reports, resets, meter reset metadata, force updates, templates, units/classes, availability and expiry |
| binary_sensor | State topics, value templates, units/classes, availability, expiry and off delays |
| switch | On/off/toggle, custom command/state payloads, reset reports, optimism, QoS and retained commands |
| button | Press payloads/templates, QoS/retention and successful press timestamps |
| light | Basic/JSON color controls plus template-schema on/off, brightness, temperature, RGB/HS commands, effects, transition and flash |
| cover | Open/close/stop, validated position and tilt; stopped reports and disabled commands |
| lock | Lock/unlock/latch commands, code validation/templates, state/reset payloads and optimism |
| fan | On/off, ranged speeds, direction, oscillation and presets, with per-field state reporting |
| climate | HVAC mode/power, scalar/ranged temperatures, humidity, presets, fan and both swing modes |
| number | State, min/max/step, validated set-value, command template and retained commands |
| select | Options, state, validated select-option, command template and retained commands |
| text | State, length/pattern validation, command template and retained set-value; raw whitespace is preserved |
| device_automation | Discovered topic/payload/template matches emit button/remote events and registry-bound device actions |
| event | Validated JSON event types, distinct receipt timestamps, templates, availability and retained replay suppression |
| alarm_control_panel | Reported alarm states, all arm/disarm/trigger commands, supported modes, code checks/templates and QoS/retention |
| device_tracker | Home/away/custom reports, GPS and explicit zones, source types, templates, availability and fresh-report timestamps |
| camera | Raw/base64 still frames, retained restart, native signed snapshots, scoped playback and discovery lifecycle |
| date, time, datetime | ISO reports, set-value actions, report timezones, templates, per-field optimism and QoS/retention |
| humidifier | Power, current/target humidity, modes, action reports, templates, per-field optimism and retained commands |
| scene | Activate configured payloads, QoS/retention and persistent successful-request timestamps |
| notify | Send messages, command templates, QoS/retention and persistent successful-request timestamps |
| lawn_mower | Activity reports, start/pause/dock/stop, templates, QoS/retention and persistent optimistic activity |
| image | Raw/base64 pictures and local URL images, templates, retained reports, scoped viewer and bounded private content |
| infrared | Emitters/receivers, signed signal commands, live capture events, templates, QoS/retention and restored last-action timestamps |
| valve | Binary/position reports, scaled open/close/set-position, optional stop, templates, QoS/retention and read-only capabilities |
| water_heater | Current/target temperature, modes, power, native units, templates, per-field optimism and retained commands |
| siren | On/off/toggle, tones, volume/duration, JSON and plain reports, templates, QoS/retention and validated commands |
| vacuum | State-schema activity/attributes, cleaning controls, fan speeds, custom commands, persistent room mapping, segment templates and QoS/retention |
| tag | Reader discovery, scan templates, native tag triggers, registry device binding and retained replay suppression |
| update | Installed/latest versions, partial JSON reports, progress, release notes, explicit install, persistent skip and QoS/retention |

The domain inventory was compared with [Home Assistant's MQTT platform list and discovery
contract](https://www.home-assistant.io/integrations/mqtt/) on 2026-12-11. A supported domain
means the behavior named above, not every option on that platform. Complete device-class/unit compatibility validation,
persisted reading age, entity naming overrides and arbitrary Jinja remain open. Standalone devices
with no entities or actions do not create registry entries. Discovered actions create one
event entity per device, so button-only remotes receive a registry ID too.

### Device-controlled group membership (v0.7.63)

Discovery accepts `group` / `grp`: member unique IDs, as a list or a single string.
This describes an MQTT device-controlled group, not a locally aggregated helper.
The group keeps its own state/command topics, availability, capabilities and QoS.
An action sends the group's command once; it does not issue member commands or
combine member states. Runewatt's local helper groups remain a separate option.

Members resolve within this MQTT plugin and the same discovery component. The
published `entity_id` attribute contains actual registered IDs, including saved
custom names/collision suffixes. Duplicate and self references are omitted; nested
or cyclic declarations remain direct references and are never expanded recursively.
References are refreshed after complete discovery updates, including device envelopes,
late members, removal and migration. A membership-only edit preserves readings and
availability. The list survives a broker disconnect and is rebuilt from discovery
after restart. Live renaming of plugin-provided entity IDs is not supported by the
existing registry API; saved IDs are honored when entities register again.

The entity drawer lists visible members with their current states and opens the
exact member when selected. Undiscovered or unreadable members show an incomplete
list notice; the UI does not expose unknown IDs or offer controls for them. Membership
never grants read/control access to another entity. JSON attribute messages cannot
replace membership, its unresolved count, or its diagnostics.

A declaration is bounded to 256 entries, 255 bytes per unique ID and 4 KiB of JSON.
Invalid declarations reject the whole discovery update and preserve the last working
configuration. Resolved membership is also bounded to 4 KiB, leaving room for other
state attributes. An oversized resolved list shows `mqtt_group_error` with an empty
list, never a silently truncated list, and recovers after discovery is corrected.
`mqtt_group: true` distinguishes an explicitly empty group from an ordinary entity;
`mqtt_group_unresolved` counts declared, distinct members not discovered yet.

Wasm tests cover switches, lights, fans, covers, climate, locks, sensors and binary
sensors, as well as out-of-order discovery, invalid envelopes, cycles, metadata
protection, migration, reconnects and bounded-list recovery. Production-broker tests
cover registered IDs, group-only service permissions, QoS 2, restart and member
removal. UI tests cover exact navigation, live state/removal and complete local lists.
Physical device groups remain unverified. Contract checked against the
[MQTT switch documentation](https://www.home-assistant.io/integrations/switch.mqtt/)
and [integration-specific groups](https://github.com/home-assistant/core/blob/dev/homeassistant/helpers/group.py),
file revision `afcc89f6982e71426978de172157d85543e141fd`.

### Camera snapshots (v0.7.61)

MQTT camera discovery uses `topic` (`t`) for still-frame publications. Payloads are raw
image bytes by default, or base64 with `image_encoding: b64` (`img_e`). The camera
schema does not use `image_topic`, `url_topic`, a command topic or a video stream URL.
The file signature determines the PNG/JPEG/WebP/GIF content type; no re-encoding is done.
Single entities, device/child-device discovery, abbreviations, wildcard subscriptions,
QoS 0–2, retained frames, availability, metadata updates, removal and migration work.

Camera state is `unknown` before its first frame, `idle` with a frame, or `unavailable`
while its availability/broker connection is down. Reports update `image_last_updated`,
`has_image`, `content_type` and `image_revision`; image bytes remain outside entity state
and history. The camera advertises `snapshot_only: true`, `frontend_stream_type: snapshot`
and zero video/control features. JSON attributes cannot replace those fields or supply
an access token, brand/model override or motion-detection capability.

The existing camera card and drawer use `/api/camera_proxy/<entity_id>` with a short-lived
signed token obtained through `runewatt/camera/stream`. Only readers of that exact camera
can obtain or use its snapshot session; tokens cannot be reused for another camera.
The viewer skips WebRTC and WebSocket video attempts for snapshot-only cameras and
refreshes still frames every two seconds in the drawer (ten seconds on cards).
Revoked access clears the shown frame and stops polling. Removed entities clear the viewer;
returning entities resume playback. The server also rechecks access
when a read finishes, so revocation during a slow provider read prevents frame delivery.
Private `camera.stream_source`, `camera.content_source` and `camera.content_chunk`
responses are not publicly callable services.

Images and cameras share the plugin's 8 MiB picture budget and the same bounded,
revision-checked chunk transport. The 1 MiB MQTT packet cap includes framing; base64
has less usable space. Invalid frames preserve the previous picture and expose an error.
A topic/encoding change clears it; metadata-only edits and migration preserve it.
Restart depends on fresh or retained broker frames, with no local picture persistence.
A missing first frame yields a recoverable snapshot error until a frame arrives.
This is MQTT still-frame support; RTSP video/audio remain separate camera transports.

Wasm tests use real PNG/JPEG fixtures and cover both encodings, protected metadata,
availability, retained restart, invalid updates and migration. Real-server checks cover
exact snapshot bytes/types, entity-scoped tokens, inaccessible private source services,
disabled plugins, restart and revocation. Camera integration tests also revoke a token
while a provider frame is blocked in flight; browser tests cover snapshot-first playback,
revocation and responses arriving after switching cameras. Physical cameras remain unverified.

Reviewed against [MQTT camera](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/camera.py)
(blob `3e36188920e84f6f160cddfed25041cecaf2a64c`).

### Images (v0.7.60)

Image discovery accepts exactly one of `image_topic` (`img_t`) or `url_topic` (`url_t`).
Image-topic payloads are raw bytes by default; `image_encoding` (`img_e`) can be `raw`
or `b64`. Base64 is validated before decoding (ASCII whitespace is accepted).
`content_type` (`cont_type`) defaults to `image/jpeg`; PNG, JPEG, WebP and GIF are
supported, with the declared type checked against the file signature. URL-topic
configurations cannot set `content_type`. `url_template` (`url_tpl`) receives `value`,
`value_json` and `entity_id`. URLs must be HTTP(S), without embedded login or fragments.

Binary MQTT publications no longer depend on UTF-8 decoding. Availability, QoS 0–2,
wildcard subscriptions, retained images, device/child-device discovery, metadata edits,
removal and discovery migration apply. Images arriving before the availability report
are kept but not exposed while unavailable. Metadata edits preserve the picture;
changing its topic/encoding/type/template clears it. Invalid reports keep the previous
picture and timestamp, with an `image_error` diagnostic. Valid reports clear the error.

An image's state is its latest accepted receipt timestamp. Attributes contain only
`has_image`, `image_revision`, `content_type` and diagnostics. Image bytes and URL query
strings never enter entity state/history. Current pictures stay in memory across broker
reconnects; restart requires a new report (retained broker images are accepted).

The entity card and drawer show the picture through `runewatt/image/read`, requiring
state-read permission for that exact image. Private provider requests are not public
services. Source URLs stay server-side; URL fetching uses the owning plugin's LAN HTTP
permissions, a pinned resolved address, no redirects and normal HTTPS certificate
validation. Configure **Image hosts** and allow the corresponding optional network
permission for URL images. Topic images need no HTTP access. Internet URL sources,
image-server authentication and self-signed image certificates remain follow-ups.

The MQTT transport's existing 1 MiB packet limit includes the topic/header; base64
reduces the usable picture size further. The plugin keeps up to 8 MiB of image bytes
in total. On capacity exhaustion it keeps the previous picture and exposes a diagnostic;
removal or a smaller replacement releases capacity. The server accepts up to 2 MiB per
read, at most four concurrent reads, with a 20-second overall deadline. Browser decoding
handles corrupt image bodies; signatures are checked, but this is not a full image decoder.
SVG and other active document formats are not delivered.

Provider bytes cross the Wasm boundary in 32 KiB chunks tied to a SHA-256 revision.
Wrong offsets/lengths/revisions, owner changes and state changes during a read fail;
pictures from different reports cannot be combined. The viewer coalesces rapid reports,
loads at most once per second automatically, cancels stale display results on navigation,
and offers explicit refresh after errors. It does not retry failed loads in a loop.

Wasm tests cover raw/base64 payloads, private metadata, chunk boundaries, invalid reports,
aggregate memory, retained restart, URL templates, availability and migration. Native
and real-server tests cover chunk corruption, MIME mismatches, redirect rejection,
per-entity read scopes, hidden source services and disabled plugins. Panel tests cover
refresh coalescing, offline state, denied hosts and stale replies. Physical device
verification remains open.

Reviewed against [MQTT image](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/image.py)
(blob `155615343e1497eaba7add6f2e6223361710ad6f`).

### Infrared emitters and receivers (v0.7.59)

`infrared` is a native entity platform from v0.7.59. MQTT discovery requires
`schema: emitter` with `command_topic`, or `schema: receiver` with `state_topic`.
Single-component, device and child-device envelopes, availability, updates, removal
and discovery migration work. Entity device classes follow the schema; JSON attributes
cannot change the role or signal metadata. The MQTT package needs a v0.7.59 or newer
host to recognize this platform.

An emitter's panel accepts Pronto, Broadlink, Global Caché, protocol codes such as
`NEC:4:8`, signed raw timings, or JSON copied from a receiver. `infrared.send_command`
accepts either `code` or `timings` plus optional `modulation`, with `repeat_count`
0–32 (default 0). Timings use signed microseconds: positive pulses and negative gaps.
Code parsing uses Runewatt's existing IR formats; protocol repeat sections are expanded
when available. Raw/captured timings are forwarded exactly as supplied. The wire JSON
contains `timings`, `modulation` and `repeat_count`; the latter is also passed to the
emitter for its protocol-specific handling. A `command_template` receives these typed
variables plus `value` (the default JSON) and `entity_id`. For example:

```jinja
{{ modulation }};{{ repeat_count }};{{ timings | join(';') }}
```

`join` accepts flat arrays with an optional literal string separator and respects the
existing 16 KiB template output limit. Commands use discovery QoS 0/1/2 and `retain`.
Every target is checked before publishing; receivers and unavailable emitters fail.
Partial failures across providers are reported. IR `code` values are signal data, so
explicit, device and area targets forward them to the selected owners. They do not use
the lock/alarm access-code restriction. A successful request records a monotonic receipt
timestamp, not proof that the appliance reacted. Failed delivery is never automatically
retried. Retained commands can replay at the broker and should be configured only when
the device protocol calls for that.

Receivers accept JSON with a nonempty `timings` array and optional integer/null
`modulation`, after `value_template`. Extra JSON fields are ignored. A valid live message
records a distinct timestamp and fires `mqtt_client_infrared` with `entity_id`,
`received_at`, a stable SHA-256 `signal_id`, `timing_count`, `modulation`, and `timings`
for captures of at most 256 timings. Larger captures set `timings: null` to stay within
the host event budget; their fingerprint remains directly matchable in automations.
Retained signals, unavailable receivers,
missing template fields and malformed signals produce no capture event. Repeated
identical live signals still produce distinct events. Use an Event automation filtered
by the receiver's `entity_id`; subscribing requires the corresponding event permission.
Unlike Home Assistant's internal recognized-signal callbacks, Runewatt surfaces every
valid live capture; protocol recognition/decoding into remote-button actions remains
outside this MQTT receiver.

The panel's **View received signal** action calls `infrared.get_signal`, a response-only
service requiring exactly one available receiver with a live capture. The JSON includes
`received_at` and `signal_id`, and can be copied into an emitter's code field. The optional
`received_at` query field requires an exact capture timestamp, rejecting a superseded
capture instead of silently returning a different signal. Service permission is
required; permission to read entity states alone does not expose capture contents.
State attributes hold only `has_signal`, `signal_id`, `timing_count` and `modulation`, keeping large
captures out of state history. Captures and events are not persisted or replayed after
restart. Last send/receive timestamps are persisted using the scoped action cache;
metadata edits and migration preserve them, while command/report/schema changes and
discovery removal clear them. Storage failures are visible without retrying transmissions.

Signals are limited to 4,096 nonzero integer timings, each within ±10,000,000 µs and
30,000,000 µs total absolute duration. Modulation is null, 0 (unmodulated), or 10–500 kHz.
Incoming/code payloads are bounded to 56 KiB; rendered commands to 60 KiB (templates
retain their tighter bound). Physical IR hardware verification remains open. Protocol,
UI, service-routing and real-broker checks cover sign preservation, capture size,
repeats, role/permission checks, templates, invalid input, availability, migration,
failed acknowledgments and restart without replay.

Reviewed against [MQTT infrared](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/infrared.py)
(blob `cf447e0baa9b4434ae39b05da3c3b5f96e91dada`),
[infrared entities](https://github.com/home-assistant/core/blob/dev/homeassistant/components/infrared/entity.py)
(blob `8cf6f484bf4fb585aae65e41a6e474ad3072f9d2`) and
[signed NEC timings](https://github.com/home-assistant-libs/infrared-protocols/blob/main/infrared_protocols/commands/nec.py)
(blob `d7f6362b0ac143746ee534cfe9a83e0591308110`).

### Firmware and software updates (v0.7.58)

`update` discovery supports single entities and device/child-device envelopes.
`state_topic` / `stat_t` reports an installed version as plain text, or a JSON object
containing any of `installed_version`, `latest_version`, `title`, `release_summary`,
`release_url`, `entity_picture`, `in_progress` and `update_percentage`. JSON messages
are partial: omitted fields preserve the last report. `latest_version_topic` /
`l_ver_t` can report the offered version independently. Both topics support templates
(`value_template` / `val_tpl`, `latest_version_template` / `l_ver_tpl`) and wildcards.
Missing template fields and empty messages are ignored. Invalid JSON object fields,
types or progress ranges reject the entire report without changing prior readings.

Progress accepts 0–100, including fractions; `null` resets it and clears `in_progress`.
An explicit boolean `in_progress` overrides that inference. Discovery can supply
`title` / `tit`, `release_summary` / `rel_s`, `release_url` / `rel_u` and
`display_precision` / `dsp_prc` (0–10). Release summaries display at most 255 characters.
The panel displays text safely and only offers HTTP(S) release links. Version strings
are nonblank, at most 255 UTF-8 bytes and contain no control characters. Reports are
bounded to 16 KiB; title/summary fields to 8 KiB and URLs to 2 KiB. Only the optional
`firmware` device class is supported. JSON attributes cannot replace canonical update
fields, progress, capabilities or diagnostics.

The state is `unknown` until both versions are known, then `on` for an offered update
and `off` when current or skipped. Semver (including prereleases and build metadata)
and dotted numeric/calendar versions compare in order, avoiding known downgrades.
Opaque vendor labels fall back to inequality. This does not implement every version
strategy in Home Assistant's AwesomeVersion library.

`update.install` publishes the exact `payload_install` / `pl_inst` to `command_topic`
/ `cmd_t`, using discovery QoS 0/1/2 and `retain`. Install is enabled only when both
settings exist: a missing payload leaves the entity read-only with a visible diagnostic.
It requires an available, reported update with no installation already in progress.
A successful publish does not claim installation has started or finished; reports
remain authoritative. The panel blocks duplicate clicks while waiting for progress.
Specific-version installation and automatic backups are unsupported and rejected.
Provider capabilities and targets are checked before dispatch; delivery failures remain
visible even when another provider succeeded. No installation is automatically retried
by Runewatt. A retained install command can replay at the broker: set `retain` only
when that is the device protocol's intended behavior.

`update.skip` hides the current offered version; `update.clear_skipped` shows it again.
Skip works for read-only entities too. The preference is bounded, persisted and scoped
to broker/TLS/account, discovery prefix, entity ID and report configuration. Renaming,
command edits, migration and restart preserve it. A different latest version, installation
of the skipped version, report-topic/template changes or discovery deletion clear it.
A failed preference write fails a skip action; storage failure after a delivered install
instead shows a diagnostic and does not invite an automatic retry. Version/progress
reports themselves are not persisted, and reconnect requires reports again.

Protocol, panel, routing and real-broker tests cover partial reports, templates,
capabilities, progress resets, storage failures, skip expiry/restoration, account
isolation, migration, permissions, QoS, acknowledgment failures and recovery without
command replay. Physical firmware installations remain unverified.

Checked against Home Assistant's [MQTT update implementation](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/update.py)
(blob `b555a679405268df833ccc4f3b218576eb6571a2`),
[update entity](https://github.com/home-assistant/core/blob/dev/homeassistant/components/update/entity.py)
(blob `688446d2533fb8059fbfcf6a1dcb9ff6138e2758`) and
[MQTT update documentation](https://www.home-assistant.io/integrations/update.mqtt/).

### Tag readers (v0.7.57)

`tag` discovery accepts a required `topic` (`t`), optional `value_template`
(`val_tpl`), QoS 0/1/2 and optional device metadata. Individual discovery and device
or child-device envelopes work; tags do not require `unique_id`. A scan observer
appears as an event entity, showing the last tag ID and receipt time. Device metadata
attaches it to the reader's registry device. Readers without device metadata still
work, with no device restriction available for their native tag triggers.

Tag IDs are trimmed, nonempty UTF-8 strings up to 255 bytes without control characters.
Empty or missing template results, JSON null from a template, invalid/oversized IDs
and unsupported expressions produce no scan. Repeat scans each emit an event and get
distinct observer timestamps. Retained MQTT messages are deliberately ignored: reconnect
and restart must not rerun an old tag action. Reader availability, when configured,
also gates scans. This retained-message policy is stricter than Home Assistant's
MQTT tag implementation.

Native `tag_scanned` events include `tag_id`, the observer `entity_id`, the registry's
`device_id` (or null) and the owning plugin. The host derives identity from an owned,
available reader entity, rejecting forged, missing or removed reader references.
Use the existing **Tag** automation trigger, optionally restricted to the reader's
registry device ID:

```yaml
triggers:
  - trigger: tag
    tag_id: kitchen
    device_id: YOUR_READER_DEVICE_ID
```

Changing scan topics detaches the old route; clearing discovery removes the reader.
Migration pauses scans during the handoff. Runewatt also accepts an optional unique ID
for a stable observer identity when moving between individual and device discovery;
otherwise identity follows the discovery object. Observer IDs use a reserved namespace
so ordinary event discovery cannot replace them. Last-scan display history is not
restored across restart; restoring discovery never emits a scan.

The host advertises `tag-scans` from v0.7.57. Older hosts show an update diagnostic on
the observer and do not claim native tag automation support. Protocol fixtures and
host tests cover scan validation, repeated messages, templates, QoS subscriptions,
availability, discovery updates/removal, migration and registry ownership. Real-broker
Wasm tests exercise device-filtered native tag automations, readers without device
metadata and restart without replay. Physical-reader verification remains open.
The contract was reviewed on 2026-12-12 against Home Assistant's MQTT
[tag reader](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/tag.py)
(blob `ff29de78df460d47ac3dfb4efd92da039ab5999b`).

### Lawn mowers (v0.7.56)

Single-component and device-envelope discovery accepts `activity_state_topic`, an
optional activity template, and independent start-mowing, pause, dock and stop
command topics/templates. Abbreviations and topic prefixes are supported. Capabilities
come from the command topics; report-only mowers expose no movement controls.
Activity reports accept `mowing`, `paused`, `docked`, `returning`, `idle` and `error`.
Case-insensitive `None` and template JSON null reset activity to unknown; empty,
missing and invalid readings preserve the previous activity. Extra JSON attributes
cannot override capabilities, optimistic mode or restoration diagnostics.

Actions are `lawn_mower.start_mowing`, `pause`, `dock` and `stop`. Default wire payloads
are those action names. Each command template receives string `value` and `entity_id`.
Unsupported actions/fields, unsupported templates and empty/None template output
fail before publication. All selected MQTT targets are preflighted, with shared
configuration-lifetime guards, QoS 0/1/2 acknowledgments and optional retained commands.
Delivery failures are not retried automatically.

With `optimistic: true`, or without an activity topic, successful commands estimate
mowing, paused, docked or idle respectively. A fresh report received during the
acknowledgment wins, even if it repeats the previous reading or resets it. Otherwise,
commands leave activity unchanged until the mower reports. The panel shows only
supported explicit actions, labels estimates and blocks pending/disconnected actions.
An acknowledgment confirms MQTT delivery, not physical mower movement.

Optimistic activity uses a bounded, versioned cache scoped to broker, TLS, account,
discovery prefix and entity identity. Reconnects, restarts, metadata edits and discovery
migration preserve it without sending commands. Metadata edits also preserve unchanged
availability reports; changing availability settings requires a new report. Command/report configuration changes
or discovery removal clear it. Corrupt/full storage produces a diagnostic rather than
retrying an already-delivered movement command. Report-driven mowers wait for a fresh
or retained report after restart; saved estimates are not treated as fresh reports.

Protocol tests cover activity validation, templates, capabilities, invalid batches,
report ordering, acknowledgments, failed delivery, account/configuration changes,
storage recovery and migration. Panel and real broker/Wasm tests cover actions,
permissions and recovery without replay. Physical-mower verification remains open.
Contracts reviewed on 2026-12-12 against Home Assistant's MQTT
[lawn mower](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/lawn_mower.py)
(blob `141028c37e30872e60be4837c16036e82d0d8397`),
[activity and feature constants](https://github.com/home-assistant/core/blob/dev/homeassistant/components/lawn_mower/const.py)
(blob `4096d8bb11362360c4627b1357a1cf3841d31ef1`), and
[discovery abbreviations](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/abbreviations.py)
(blob `032dc64ac67f2f7532bc1133758dd3cb5024f5b9`).

### Scenes and notification targets (v0.7.55)

Individual and device-envelope discovery supports `scene` and `notify`, with a
required command topic, availability, JSON attributes, QoS 0/1/2 and retained
commands. They have no state subscription. `scene.turn_on` sends `payload_on`
(default `ON`); transition arguments and scene command templates are rejected.
`notify.send_message` sends the exact message, including whitespace and Unicode,
with an optional command template receiving string `value` and `entity_id`.
Messages are limited to 1–16384 UTF-8 bytes. Unsupported templates or empty/None
results fail before publishing. MQTT has no separate title field: a nonempty
`title` is rejected with guidance to include it in the message.

All selected MQTT targets are validated before any publish. The server routes
only each provider's own targets and rejects explicit non-notification entities
or missing providers. Device/area selection filters unrelated entity domains.
Any provider delivery failure is reported even if another provider succeeded;
there is no automatic retry. MQTT acknowledgments confirm protocol delivery,
not that a physical device displayed a message or completed a scene.

Successful requests record distinct timestamps. A bounded, versioned cache stores
only the timestamp and configuration signature, never the notification body.
It is scoped to broker, TLS, account, discovery prefix and entity identity.
Reconnects, restarts and metadata edits preserve it; command changes or discovery
removal clear it. Restoring a timestamp never resends an action. Invalid or full
storage produces a diagnostic; a cache write failure after delivery does not
report the already-sent command as a failed send.

The device panel offers explicit Activate and Send controls, blocks pending/offline
actions and preserves a failed message draft. Discovered scenes also appear on the
Scenes page; their names open exact entity details, and all local rows render
immediately. Protocol tests cover configuration changes, bounds, templates,
QoS/retention, failed delivery and storage recovery. UI, service-routing and real
broker/Wasm tests cover exact targets, permissions and restart without replay.
Physical-device verification remains outstanding.

Contracts reviewed on 2026-12-12 against Home Assistant's MQTT
[scene](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/scene.py)
(blob `b7b53ca38bf05ca1829fc2b35a995c3f4e04b295`) and
[notify](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/notify.py)
(blob `3f5975328d03ef333fcf55f8f9481ddd9c8b286c`) platforms, plus
[notification entities](https://github.com/home-assistant/core/blob/dev/homeassistant/components/notify/entity.py)
(blob `aa78a84a332a0f6c792a213d75f5b8b367f92d93`) and
[notification services](https://github.com/home-assistant/core/blob/dev/homeassistant/components/notify/services.py)
(blob `a210ee436c08b0330bf316486f128634a650fe01`).

### Date and time controls (v0.7.54)

`date`, `time` and `datetime` discovery works in individual and device envelopes.
A command topic is required; the state topic is optional. Value/command templates,
availability, JSON attributes, QoS 0/1/2, retained commands and optimistic mode use
the shared MQTT lifecycle. Missing state topics imply optimistic mode; estimates
are applied only after successful delivery, and a report received during the
acknowledgment wins. Failures do not trigger an automatic retry.

Dates use `YYYY-MM-DD`; times use `HH:MM[:SS[.ffffff]]`. Date/time values use an
ISO date and time separated by `T` or a space. Reports without a configured
`timezone` (`tz`) require an explicit RFC 3339 offset. With a valid IANA report
timezone, reports must be local times without an offset; they are converted to UTC.
Invalid dates, leap seconds, out-of-range years, conflicting offsets and ambiguous
or nonexistent local times are rejected without replacing the last reading. Empty
messages preserve it; `None` or a template's JSON null resets it to unknown. Dates
use years 1–9999 and fractional seconds support up to six digits. Locale-dependent
freeform expressions such as “tomorrow” or `12/31/2026` are not interpreted.

Actions are `date.set_value` with `date`, `time.set_value` with `time`, and
`datetime.set_value` with `datetime`. The server resolves offset-free date/time
commands in the home's timezone. A repeated or skipped daylight-saving time needs
an explicit offset. The wire command preserves the caller's offset independently
of the report timezone, matching the upstream command contract. Templates receive
`value` as the normalized ISO string plus `entity_id`; the bounded template language
applies, so Python datetime methods and arbitrary Jinja are not supported. All
MQTT targets are validated before sending any command.

The device panel uses explicit Set actions and the home timezone, preserves edits
across status reports, and resets drafts on navigation. Native date/time inputs
support ordinary values; exact-text editing preserves microseconds that native
browser inputs cannot represent. An optional UTC offset disambiguates repeated
local times. Non-optimistic controls wait for a device report before changing state.
Tests cover protocol and discovery changes, templates, metadata protection, QoS,
retention, acknowledgment interleavings, failure/recovery, panel behavior, permissions
and a real broker/Wasm round trip. Physical-device checks remain outstanding.

Contracts reviewed on 2026-12-12 against Home Assistant's MQTT
[date](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/date.py)
(blob `d1e8a8858a30d042064c2506a06699f52c14dcfd`),
[time](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/time.py)
(blob `8f498b695e2b28d864e70480b430a71e47fdce74`), and
[datetime](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/datetime.py)
(blob `c10508fd3d0c9d3bb35e4a7e8859300001fb20df`) platforms, plus
[datetime services](https://github.com/home-assistant/core/blob/dev/homeassistant/components/datetime/services.py)
(blob `479a44fdacb80e460b03ac5194659d1240652e65`).

#### Date/time setting recovery

Optimistic `date`, `time` and `datetime` controls persist the latest accepted
normalized setting after successful command delivery or a valid report. This is
additional Runewatt behavior, not a claim of upstream restore support. Recovery
never publishes a command. Non-optimistic controls still require a fresh or retained
device report; JSON attributes and measurements are not saved.

Dates and times retain their normalized calendar/time value and microsecond precision.
Datetimes are saved as UTC instants and validated as already-normalized values on
restore: the configured report timezone is not applied a second time. Explicit null
resets remain unknown. Invalid reports and partial JSON reports whose template
produces no setting preserve the previous saved value. Reports received during
command acknowledgment win over command estimates, including reset reports.

The shared control cache scopes records to broker, TLS mode, account username,
discovery prefix and entity identity. Date/time contracts also include the component,
command/state topics and templates, effective optimism and report timezone. Changes
to those contracts, replacement and removal invalidate prior settings; name edits and
supported discovery migration retain them. Password rotation for the same account
does not change the scope. Availability still gates restored state.

Corrupt, oversized, unsupported-version or noncanonical records restore unknown with
`mqtt_restore_error`. A failed write keeps the accepted live value, reports the error
and attempts to remove the older snapshot. Only a later accepted setting clears that
error; unrelated attribute reports do not. Failed delivery does not replace the saved
setting or cause automatic retries. Harness coverage includes these lifecycle and
failure paths; an isolated production-broker disk-restart test checks all three
domains, UTC/microsecond preservation, availability and absence of command replay.
Physical-device validation and persistence of non-optimistic readings remain open.

### Vacuums (v0.7.52)

State-schema vacuum discovery supports both individual and device envelopes, optional
command/state topics, independent fan/custom-command topics, configured action payloads,
availability and JSON attributes. Supported actions are start, stop, pause, return to dock,
spot clean, locate, set fan speed and send command. Advertised capabilities require the
corresponding command topic; read-only vacuums expose state without movement controls.
Default discovery features are start, stop, return-home and spot-clean. Fan lists and
feature lists accept a single string or array, with unique entries and bounded size.

Reports are JSON objects. Activity accepts cleaning, docked, idle, paused, returning and
error; JSON null resets it to unknown. Missing or invalid activity preserves the previous
state. Fan speed accepts strings or null. Partial status reports merge fields such as
battery, error and cleaning time; malformed/nonfinite or out-of-range battery values
cannot replace valid readings. Reports are bounded to 8 KiB, 256 values and 16 levels;
merged status attributes and segment maps are each limited to 2 KiB. Discovery-owned metadata and control lists
cannot be overwritten by status or extra-attribute messages.

Commands use configured payloads and shared retention/QoS 0/1/2 acknowledgment handling.
Every target and parameter is validated before publishing. Fan changes accept only an
advertised speed. Custom commands without parameters send the command string; object
parameters produce JSON containing `command` plus those fields. Parameters cannot override
`command`. Array parameters are rejected explicitly: Home Assistant's MQTT implementation
discards arrays, which would otherwise silently send a different request. Commands do not
estimate activity or fan speed; only reports update them. Failed delivery is not retried,
and reconnects wait for fresh or retained state.

This report-only contract is intentional: there is no optimistic vacuum setting to
persist, even if discovery supplies an `optimistic` field. Restart does not restore
activity, fan speed, battery readings or the device's segment map. A regression checks
that successful return-home/fan commands do not invent state and restart neither
replays commands nor turns a battery-only report into recovered activity. Persisting
old reported measurements would require a separate freshness contract; the existing
room assignments below already persist independently of those measurements.

The panel shows supported cleaning actions and all fan choices, plus custom commands in
an expandable section. It keeps reported fan speed authoritative, validates JSON parameters,
resets command drafts on navigation, and blocks commands while pending or disconnected.
Protocol, panel and production server/broker tests cover commands, read-only targets,
partial/reset reports, discovery changes, invalid batches and delivery failure.

Room cleaning (v0.7.53) requires `unique_id` and `clean_segments_command_topic`.
A report's `segments` object maps string IDs to names (up to 64 entries, 128 bytes
per ID/name and 2 KiB total). Missing segments preserve the last map; explicit
empty, null or malformed maps invalidate it. Extra JSON attributes cannot replace it.
The device panel assigns segments to existing rooms and saves `area_mapping` and
`last_seen_segments` under the entity registry's `vacuum` options. Saving requires
`registry:write` and the exact map displayed during review. Assignments survive
restart; a fresh/retained device report is still required before cleaning.

`vacuum.clean_area` takes `cleaning_area_id` (one room ID or a list). Every selected
vacuum and room is checked before dispatch; a room may span multiple vacuums.
Missing providers, unsupported/unavailable vacuums, deleted/unmapped rooms and changed
segment IDs or names reject the request. The plugin receives only its own segments
and the expected map, rechecks both, then publishes a JSON array of string IDs.
`clean_segments_command_template` can wrap that typed `value` array, for example
`{"rooms":{{ value | tojson }}}`. The bounded template language is unchanged;
unsupported expressions and empty/None output send nothing.

The MQTT path preflights all targets and stops later publishes if a map/configuration
changes during an earlier acknowledgment. Dispatch is not atomic across devices:
any owner failure is returned even if another succeeded, and no command is retried
automatically. Check device status after an uncertain result. Automated fixtures
cover these paths, registry permissions/persistence, the panel and a real broker/Wasm
round trip. Legacy vacuum schemas, physical-device verification and persisted readings
remain unsupported or unverified.
Contract reviewed on 2026-12-12 against
[MQTT vacuum](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/vacuum.py)
(blob `3450ff0f45a6dc94df3712759d23067583f2c773`) and
[vacuum services](https://github.com/home-assistant/core/blob/dev/homeassistant/components/vacuum/services.py)
(blob `0859363eb8163fd4f24d0316cdb741d213dd4333`).

### Sirens and chimes (v0.7.51)

Individual and device-envelope discovery support on/off/toggle, custom command/state
payloads, availability, JSON attributes and state templates. A command topic is required.
Duration and volume support default to enabled and can be disabled independently.
`available_tones` accepts a list or a single string/integer; lists are limited to 64 unique
entries and 4 KiB, with strings up to 128 bytes and integers within JavaScript's exact
integer range. Typed tones are preserved, including zero. Numeric text from automation
editors can select a numeric tone when no exact string match exists.

Turn-on accepts only advertised tones, finite volume from 0 to 1 and nonnegative whole
seconds within JavaScript's exact integer range. Zero volume and zero duration are valid.
Unsupported options and invalid targets reject the complete batch before publishing.
Off and toggle do not accept turn-on options. Toggle requires a known on/off state.
Default command payloads are JSON containing `state` and the supplied options. Custom
command templates receive `value`, `state`, `entity_id` and any supplied `tone`, `duration`
and `volume_level`; an off-specific template overrides the ordinary template. Missing
variables, unsupported syntax and output suppressed to empty/`None` send nothing and
cannot create a command estimate.

State reports accept configured on/off strings or `None`, and JSON with independent
`state`, `tone`, `duration` and `volume_level` fields. Missing fields preserve earlier
readings. Invalid parameter blocks preserve earlier parameters; a valid accompanying
state still updates. Unsupported parameters in reports are ignored. `None` resets state
to unknown without discarding tone/duration/volume. Extra JSON attributes cannot spoof
these readings or the tone list. Siren state payloads are bounded to 8 KiB.

Without a state topic (or with `optimistic` enabled), initial state is off and successful
commands update estimates after delivery. Fresh reports win independently for each
parameter during acknowledgment. Off leaves the last parameter values intact. Duration
is sent to the device; Runewatt does not invent an auto-off timer or assume the device has
stopped. Retention and QoS 0/1/2 use shared delivery handling; failed commands are not
retried. Reported-only sirens clear readings on reconnect until new reports arrive.
Optimistic sirens preserve accepted state and options across reconnects and restarts
without sending any command. Recovery keeps numeric and named tones distinct, preserves
zero values and explicit unknown-state resets, and remains gated by availability.
Metadata-only edits and discovery migration preserve the estimate; command/report
contract changes, capability changes, identity replacement and removal discard it.
Corrupt snapshots become unknown with a visible restore diagnostic. Failed storage
removes the older estimate; failed command delivery cannot replace accepted values.

The device panel stages tone, duration and percentage volume before an explicit On action.
Off stays separate from option validation. Unknown options remain blank, all advertised
tones appear immediately, and drafts reset on reports/navigation. Pending, unavailable
and disconnected states disable commands. Protocol, panel and real server/broker tests
cover zero values, templates, partial reports, invalid batches, report ordering and failed
delivery. Wasm recovery tests also cover saved-state corruption, storage quotas,
acknowledgment ordering and discovery lifecycle; production broker tests cover full
server restart without discovery reannouncement or sound replay and explicit toggle.
Physical sirens remain unverified.
Contract reviewed on 2026-12-12 against
[MQTT siren](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/siren.py)
(blob `5b030bc51798aa55ad8cb6ca8650c16030839dfe`) and
[siren services](https://github.com/home-assistant/core/blob/dev/homeassistant/components/siren/services.py)
(blob `345f8bdf06b14b553fed455ea86914ff84653a45`).

### Water heaters (v0.7.50)

Single-entity and device-envelope discovery accept temperature and operation-mode
reports, separate power commands, availability, JSON attributes, abbreviated keys and
per-field templates (falling back to `value_template`). Modes default to eco, electric,
gas, heat_pump, high_demand, performance and off. Custom mode lists and a single mode
string are supported; lists are bounded to 64 unique entries and 4 KiB total.

The plugin exchanges temperatures in the device's advertised Celsius/Fahrenheit unit.
Runewatt converts displayed readings, limits and service requests to/from the home's
chosen unit. That preference also supplies the default when discovery omits a unit. Default
command limits are 110–140°F (43⅓–60°C). Explicit finite bounds and an optional initial
target are validated. Reports may lie outside the command range, such as a cold tank,
but nonfinite, malformed or physically impossible values are ignored. `None` clears a
reading or mode, and empty/guarded reports preserve it. Precision metadata accepts
0.1, 0.5 or 1; it does not quantize commands or overwrite native readings.

Services provide set-temperature, set-operation-mode, turn-on and turn-off. Setting a
temperature can optionally include a mode; all fields, templates and target entities
are validated before any message is published. Combined requests send mode first and
temperature second. Delivery is not a transaction: if the second publish fails, the first
may already have reached the device. Commands share retention, QoS 0/1/2 acknowledgment
handling and configuration/lifetime guards. Failed delivery is not automatically retried.

Temperature and mode estimates update only after successful delivery when their own
report topic is absent or `optimistic` is enabled. Fresh reports and resets win during
acknowledgment. An optimistic temperature initially uses `initial` or the default minimum
(clamped to configured limits); an optimistic mode initially uses off only if advertised.
Power commands do not invent an operation mode. Read-only heaters advertise no writable
capabilities, keep missing readings unknown and still expose their reported temperatures.

The device panel presents the home's units, validated temperature controls, all advertised
modes and explicit power actions; it resets drafts on navigation and disables actions
while pending, unavailable or disconnected. Protocol, UI and production server/broker
tests cover report ordering, invalid requests, partial updates, edits, removal and failure
recovery, including a Fahrenheit device controlled from a Celsius home. Physical devices
remain unverified. Estimated-setting recovery follows below. Contract reviewed on 2026-12-12 against
[MQTT water heater](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/water_heater.py)
(blob `5e855c61b7132f692c24c5e8cc59ff5a074b5878`) and
[water-heater constants](https://github.com/home-assistant/core/blob/dev/homeassistant/components/water_heater/const.py)
(blob `066473c76c5c68dab35648b2ac9195b0d2185fab`).

### Water-heater field recovery (v0.7.76)

MQTT package 0.51.0 restores estimated operating mode and target temperature independently
across reconnects and plugin/server restarts. Each field must have a command topic and
either lack its report topic or have `optimistic: true`. Reported/read-only fields and measured
tank temperature still require fresh or retained evidence. Availability remains separate.
Recovery sends no mode, temperature or power commands.

Snapshots store normalized native temperatures, not rendered command payloads. Valid
reports outside the command range remain unchanged on recovery; explicit resets stay
unknown instead of falling back to the initial target. Newer reports during acknowledgment
win over pending estimates. Invalid saved fields reject the whole snapshot and suppress
initial-value fallbacks with a diagnostic. With no snapshot, configured initial values
still apply. Power commands neither invent an operating mode nor clear persistence errors.

The bounded, versioned cache is scoped to broker/account/discovery prefix and identity.
Metadata edits and discovery migration preserve it. Topic/template, unit, bounds, initial
value, precision, mode choices, payload and optimism changes invalidate it; removal or
identity replacement clears it. Failed writes keep live values, expose a diagnostic and
attempt to delete the older snapshot.

Seven protocol tests cover mixed fields, Fahrenheit values, resets, ordering, storage and
delivery failures, read-only/power-only devices and discovery lifecycle. The production-
broker test restores mode and target through a full server restart without recovery
commands, then confirms a separate power command does not invent a resulting mode.
Physical heaters remain unverified. Source contract rechecked at file revision
`5e855c61b7132f692c24c5e8cc59ff5a074b5878` on 2026-12-12; durable recovery described here
is additional Runewatt behavior.

### Valves (v0.7.49)

Both discovery forms accept binary and position-reporting valves, including water/gas
classes, availability, JSON attributes and templates. `reports_position` (`pos`) selects
position reporting. Positions use configurable integer closed/open endpoints (defaults
0/100, bounded to ±1,000,000); reversed ranges work. Equal endpoints are rejected.
Finite reports are scaled to whole percentages and clamped to 0–100. Position commands
accept whole percentages only and scale to the device range using nearest-even rounding.

Binary reports accept configured open/closed/opening/closing strings or a JSON object
containing `state`. Position reports accept a number, a movement state, or JSON containing
`position` and optional movement `state`. JSON missing the required field and malformed
or nonfinite values cannot replace a valid reading. Numeric reports clear movement unless
an explicit movement state accompanies them. `None` clears binary state or reported
position; a position reset preserves the last explicitly reported movement state.

Open/close default to `OPEN`/`CLOSE` for binary valves; null disables either action.
Position-reporting valves use scaled 100%/0% commands for open/close and prohibit binary
open/close payload/state overrides. Stop exists only when `payload_stop` is configured.
Without a command topic, valves advertise no writable capabilities. Toggle stops a move
when stop is supported; otherwise it uses the closed state and last reported direction.
Unknown state requires an explicit open/close choice.

Command/value templates receive `entity_id`, `position_open` and `position_closed`;
position commands also receive normalized `position`, with the native value in `value`.
Commands share preflight validation, retention and QoS 0/1/2 acknowledgment handling.
Without a state topic (or with `optimistic` enabled), successful movement commands update
estimates. Fresh position/movement reports override pending estimates. Stop never invents
a stopped position; failed sends are not retried automatically. Reported fields wait for
fresh or retained reports after reconnect; availability is required again.

The device panel exposes advertised movement controls and a validated position input,
keeps unknown positions unknown, and resets unfinished edits on navigation. Service-editor
metadata exposes position actions to automations. Protocol fixtures, UI tests and a real
server/broker test cover control routing, read-only valves, invalid batches, movement and
failure recovery. Physical valves remain unverified. Contract reviewed on 2026-12-12 against
[MQTT valve](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/valve.py)
(blob `d6315610573eb7c3f7f1fb544b4a123d75478cf1`) and the
[valve entity](https://github.com/home-assistant/core/blob/dev/homeassistant/components/valve/entity.py)
(blob `a434f98234127d3984ea81a20d513df7dffb0c03`).

#### Valve state and position recovery (v0.7.78)

Writable valves with no state topic or `optimistic` enabled recover accepted state,
normalized whole-percent position and the last reported movement direction. Restart
and reconnect send no commands. Reversed ranges are not applied a second time to
saved percentages. Zero, reset and movement states survive, and explicit toggle uses
the recovered state and direction. Stop waits for evidence rather than inventing a
stopped position or repairing a failed snapshot.

Reported, read-only and stop-only valves do not restore old reports as estimates.
Metadata edits and discovery-envelope migration preserve estimates; changes to source,
range, template, device class, payloads, identity or capabilities invalidate them.
Corrupt snapshots leave unknown state. Failed delivery preserves the last accepted
snapshot; failed storage attempts discard older snapshots. Fresh reports during
acknowledgment override command estimates.

Seven protocol tests cover these paths, custom payloads, range scaling, discovery
removal and availability. A production-server/broker test verifies full disk restart,
no replay and explicit toggle from a restored partial position. Persistence is
additional Runewatt behavior; physical-valve verification remains open.

### Humidifiers and dehumidifiers (v0.7.48)

Single-component and device-envelope discovery require power and target-humidity command
topics. Optional state, current/target humidity, mode and action topics support independent
value templates and `entity_id`; commands support templates, QoS 0/1/2 and retention.
`state_value_template` handles power; `target_humidity_state_template`,
`current_humidity_template`, `mode_state_template` and `action_template` handle the other
readings. Existing abbreviations and base-topic expansion apply.

Humidity reports round to the nearest integer, with ties going to the even integer,
then validate against 0–100 for current humidity or the configured target range
(default 0–100). Nonfinite/out-of-range readings preserve the last valid value. Target
commands accept finite numbers within that range, including fractions. Empty reports
are ignored; `None` clears power, and configurable `payload_reset_humidity` and
`payload_reset_mode` clear their readings. Actions accept humidifying, drying, idle and
off; an empty/reset/invalid action preserves the previous action.

Modes need a command topic and a list (or one string), bounded to 64 distinct nonempty
names of at most 128 bytes within 4 KiB of JSON; the reset payload cannot also be a mode.
State attributes cannot override capabilities, device class, ranges or live readings. Power, target
humidity and modes estimate successful commands only when their own state topic is
absent or `optimistic` is true. Fresh reports received during acknowledgment win over
those estimates. Failed sends do not fabricate a result or retry the command. Unknown
power cannot be toggled; explicit on/off remain available.

The device panel shows current humidity and action, accepts a target, lists every
advertised mode, and provides explicit power controls. It waits for reported values,
blocks overlapping/unavailable requests, and discards unfinished edits on navigation.
Service-editor fields expose humidity and mode actions to automations. Protocol fixtures,
UI checks and a production-server/broker test cover commands and error paths; physical
humidifiers/dehumidifiers remain unverified. Arbitrary Jinja remains unsupported.
Contract reviewed on 2026-12-12 against
[HA's MQTT humidifier implementation](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/humidifier.py)
(blob `5004124b0ba86c1cb1f39b6109217bab607ea54c`).

#### Humidifier field recovery (v0.7.77)

Power, target humidity and mode estimates recover independently when their field has
no state topic or `optimistic` is enabled. Restarting and reconnecting send no device
commands. Settings retained while off, fractional command targets, rounded reports,
zero targets and explicit reset values survive. Current humidity and action always
wait for device evidence; availability is still evaluated independently.

Only writable, enabled fields are stored. Fully reported controls and disabled modes
are excluded. Metadata edits and discovery-envelope migration preserve estimates;
changes to identity, source topics, templates, ranges, modes, device class or payloads
invalidate them. Corrupt snapshots leave fields unknown, failed delivery preserves
the previous accepted settings, and failed storage attempts discard older snapshots.
Reports arriving during command acknowledgment take precedence over estimates.

Seven protocol tests cover these paths, including reconnect, custom reset payloads,
rounding, mixed reported/estimated fields and discovery removal. A production-server
and broker test verifies complete disk restart, no command replay and an explicit
toggle based on recovered power. This persistence is additional Runewatt behavior;
physical humidifier/dehumidifier verification remains open.

### Device trackers (v0.7.47)

Both discovery forms accept `device_tracker` with a state topic, JSON attributes topic,
or both. Home/away/reset payloads default to `home`, `not_home`, and `None`; custom
location names and value templates are supported. Sources are `gps` (default), `router`,
`bluetooth`, or `bluetooth_le`. Accepted reports refresh presence timestamps even when
unchanged. Reconnects wait for retained or fresh reports instead of restoring stale presence.

JSON attributes can supply latitude/longitude and GPS accuracy, or an `in_zones` list
(up to 64 zone IDs within 2 KiB). Explicit lists replace previous coordinates;
invalid/incomplete location fields clear the location, while unrelated snapshots preserve
it. Malformed JSON preserves the previous snapshot. Discovery owns source and location
metadata; extra attributes cannot spoof them. A state-topic location overrides the
computed state until reset.

The host resolves locations against zones covered by the plugin's optional zone-read
permission. Without readable zones, coordinate-only reports show unknown with a diagnostic.
Basic home/away reports still work. Zone edits and permission changes re-evaluate cached
locations; stopped or removed trackers cannot be revived by a later zone event. Passive
zones appear in membership but do not choose the displayed location. GPS chooses the
nearest matching active zone, with the smallest radius breaking ties; explicit lists use
smallest radius. People inherit zone membership and zone automations honor it.

Older hosts retain basic state reports and show an update diagnostic for unresolved GPS
or zone reports. Physical trackers, experimental presence hysteresis, and persisted
tracker restoration remain unverified or unsupported. Contract reviewed against
[MQTT device trackers](https://www.home-assistant.io/integrations/device_tracker.mqtt/)
and HA's tracker implementation on 2026-12-12.

### Alarm panels (v0.7.46)

Single-component and device-envelope discovery accept `alarm_control_panel`, with
required state and command topics. Reports accept the ten standard lowercase states:
disarmed; armed home/away/night/vacation/custom bypass; pending; arming; disarming; and
triggered (multiword states use underscores). `None` resets to unknown. Empty, malformed
or unrecognized reports preserve the last state. Value templates, availability, JSON
attributes and QoS use the shared MQTT paths.

The seven standard services cover disarm, five arming modes and trigger. Optional
`supported_features` / `sup_feat` lists `arm_home`, `arm_away`, `arm_night`, `arm_vacation`,
`arm_custom_bypass` and `trigger`; omission enables all six, and an empty list leaves
disarm only. Feature edits replace the previous list. The matching `payload_*` fields
and abbreviations override uppercase command defaults such as `ARM_HOME` and `DISARM`.

An optional nonempty string `code` requires an exact match when that action requires
a code. `REMOTE_CODE` and `REMOTE_CODE_TEXT` instead require a nonempty supplied code
for validation by the device. The independent `code_arm_required`, `code_disarm_required`
and `code_trigger_required` flags default to true; with no configured code, actions do
not require one. Codes remain strings, preserving leading zeroes. Configured and supplied
codes and custom payloads are bounded to 1024 bytes. Code failures never include the code
in their error message, and configured codes are not included in entity state attributes.

The default command template is `{{ action }}`. A panel that validates codes remotely
needs a template that includes `code`, for example:

```json
{"command_template":"{\"action\":{{ action | tojson }},\"code\":{{ code | tojson }}}"}
```

Templates can also use `entity_id` and the documented bounded subset. Invalid templates,
unknown actions/fields, unsupported modes and code failures reject the entire target
batch before publishing. The host forwards codes only to explicitly named entity targets.
QoS 0/1/2 and command retention are supported; failed delivery is not retried. Commands
never predict an armed/disarmed state: the panel must report it, even after acknowledgment.
Reconnects clear readings until the panel supplies a retained or live report.

Alarm cards accept text and numeric codes, filter configured modes by device features,
offer custom bypass in card settings and allow disarming while arming or unknown.
Pending confirmations and codes clear on target/state/capability changes; pending or
unavailable controls cannot send again. Trigger remains available through service actions.
The existing alarm confirmation and host permission policies still apply.

Wasm tests cover all states/actions, codes and independent requirements, templates,
metadata protection, invalid batches, discovery edits/removal, envelopes, availability,
QoS, retained commands and failure/reconnect behavior. Production-host tests cover all
seven services, password field metadata, exact-target code routing and real broker reports.
Card tests cover text/long numeric codes, feature filtering, target changes and failures.
Physical alarm panels remain unverified. Contract reviewed against
[MQTT alarm panels](https://www.home-assistant.io/integrations/alarm_control_panel.mqtt/)
and source revision `404d5b635231f0702f27d411b8b8a3714e969fcf` on 2026-12-12.

### Event discovery (v0.7.44)

The separate `event` platform accepts a required `state_topic` and `event_types` /
`evt_typ` list (or one string). Device classes `button`, `doorbell` and `motion` are
accepted case-insensitively. Single-component and device-envelope discovery share
availability, QoS, JSON attributes and the documented value-template subset, including
presence guards and `entity_id`.

Publish a JSON object such as `{"event_type":"ring","press_count":1}`. The type must
match a declared value. Each accepted message records a UTC receipt timestamp and its
event details. Repeated events advance by at least one millisecond, even within the
same processing tick, so state-triggered automations and history see each event.
New events replace old event details. Invalid messages preserve the previous event;
attribute-only updates preserve its timestamp. Payloads cannot replace identity,
declared event types or device-action capabilities.

Messages received with the MQTT retained flag are ignored on the event state route.
This prevents an old press from firing when subscribing or reconnecting. Live reports
still follow the broker's delivery semantics; QoS 1 can redeliver a message. From
v0.7.45, reconnects retain the last event, and restarts restore its exact timestamp and
details from plugin storage. Restoration does not create a new event timestamp.
Availability and restoration can reveal a previous event, so state automations should
exclude recovery from unavailable:

```yaml
triggers:
  - trigger: state
    entity_id: event.doorbell
    not_from: [unavailable]
    not_to: [unknown, unavailable]
conditions:
  - condition: template
    value_template: "{{ trigger.to_state.attributes.event_type == 'ring' }}"
actions:
  - action: light.turn_on
    target:
      entity_id: light.porch
```

Event payloads are limited to 2 KiB in both received and normalized JSON form, plus
the shared JSON node/depth bounds. Up to 64 distinct nonempty event types fit within
1 KiB of JSON, each at most 128 bytes. Invalid
discovery edits preserve the existing routes and event. Reserved internal remote-action
IDs cannot be claimed by ordinary event discovery.

### Restoring the last event (v0.7.45)

Each accepted live event saves a bounded snapshot. Restarting restores it only when
the broker address, TLS mode, account name, discovery prefix, unique ID, state topic,
value template and declared event types still match. Password rotation preserves the
snapshot; passwords are never stored in cache keys. Renaming a device, updating its
metadata or migrating discovery with the same event configuration preserves history.
Changing event topics/templates/types clears the in-memory event and its saved data.
Removing an event deletes its snapshot. Changes made while stopped reject mismatched
snapshots on the next discovery announcement.

Restoration publishes the original timestamp after unavailable, without an intermediate
unknown state. The state-trigger example above therefore ignores recovery and still
accepts the first live event. Broad state triggers without recovery filters also observe
availability changes; restoration does not silently hide those changes from the state bus.
Separate attribute-topic snapshots and availability are refreshed from the broker.

Snapshots share the plugin's existing 1 MiB storage allowance. Each is limited to 4 KiB
when read, with event JSON and timestamps revalidated. Malformed snapshots are ignored.
Snapshot read/save failures appear in `mqtt_restore_error` and logs without blocking live events;
a successful event save clears the diagnostic. Previously saved history can be older if
a save failed. Old broker/account scopes remain isolated in storage and can be restored
when selected again; they still count toward the shared quota.

Wasm tests cover repeats, templates, malformed data, bounds, metadata protection,
edits/removal, envelopes, reconnects, restart/migration, scope changes and corrupt/full
storage recovery. A production broker/host test checks real
automation execution and history, large attribute snapshots, QoS 2 and restart replay
suppression, including reading snapshots back from disk after plugin restart.
Physical devices remain unverified. Contract reviewed against
[MQTT event](https://www.home-assistant.io/integrations/event.mqtt/) and the MQTT/event
entity source revisions `866e3a8a58ae92dffb8d6dbf5ee651260a45a3f5` /
`f118894bc209f0b3e533037019c4784bba85ee2c` on 2026-12-12.

### Device identity and metadata (v0.7.43)

Readings and remote actions pass all advertised identifiers to the registry, plus
`connections` / `cns` and `model_id` / `mdl_id`. A single identifier string or a list
is accepted. Duplicate entries are removed. MAC addresses in colon, hyphen, dotted
or compact hexadecimal form are normalized to lowercase colon form. Other connection
types and values follow the host's lowercase matching behavior.

Connection-only devices receive a stable plugin-owned identifier derived from their
first sorted, normalized connection. This lets sensors and actions share a registry
entry without claiming a different integration's device. A connection already owned
by another integration is ignored by the host; MQTT keeps a separate owned entry.
Discovery cannot rename or attach to the other integration's device.

Each declaration accepts at most 16 identifiers and 16 connection pairs. Identifiers
are nonempty strings up to 240 bytes; connection types and values are limited to
32 and 128 bytes. Descriptive fields are bounded to 255 characters. Invalid shapes,
control characters, malformed MAC addresses and oversized metadata are rejected
before replacing existing discovery. The registry also caps accumulated identities.
An entity's own identifiers cannot become its `via_device` parent.

Remote actions sharing an identifier or connection use one event entity. Alias reordering
and additional aliases retain its identity while running; duplicate action type/subtype
definitions are rejected across alias chains, and merged metadata must fit the bounds.
The registry retains advertised aliases across restarts. A remote's event-entity unique
ID on a cold start still derives from the first discovered identifier; changing that
identifier while stopped can replace that event entity, while the registry device
remains matched through its aliases. Explicit event-entity references need review then.

Device envelopes check every child identifier and normalized connection for overlap
with the parent and other children before applying changes. A parent with children
still requires an explicit identifier for parent links. Connection-only roots without
children are accepted. Standalone devices, `configuration_url`, individual-component
`child_device`, and consolidation of already separate registry devices remain open.

Wasm fixtures cover bounds, edits, reconnects, aliases and remote routing. A production
broker/host test checks shared registry IDs, model/serial metadata, alias-based parents,
device-action events, foreign-device isolation and persistence. Physical devices remain
unverified. Contract reviewed against [MQTT discovery](https://www.home-assistant.io/integrations/mqtt/)
and [its schema](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/schemas.py)
(file revision `85c85ef690e0b85419f10e708dd65ad4003ad4aa`, 2026-12-12).

### Sensor readings, resets and repeated reports (v0.7.41–42)

The literal `None` resets a sensor to unknown. A directly rendered JSON `null` in a
sensor value template does the same; missing values and unselected presence-guard
branches preserve the old reading. Other domains retain their existing null behavior.
Plain sensors accept text and empty values, preserving raw payload whitespace. States
longer than 255 Unicode characters are ignored before reaching the host.

Known numeric device classes, nonempty units, a state class or a suggested display
precision require finite numeric readings. Empty, nonnumeric and non-finite reports
preserve the last reading and do not refresh expiry. Numeric spelling and precision
are retained, with surrounding whitespace removed. A custom device class alone does
not require numbers. `suggested_display_precision` / `sug_dsp_prc` is exposed as a
metadata hint; this plugin does not round the raw reading to it.

Enum sensors expose and validate `options` / `ops` when provided. Lists must be
nonempty, distinct, at most 256 strings and 4 KiB of JSON; each option is bounded by
the state's 255-character limit. Options require device class `enum` and cannot be
combined with units or a state class. Unit and class metadata strings are bounded
to 128 bytes. Invalid discovery edits preserve the previous configuration.

Date sensors accept `YYYY-MM-DD` or RFC 3339 timestamps and retain the date in the
reported offset. Timestamp and uptime sensors accept RFC 3339 with an explicit
offset or `Z`, normalized to UTC. Invalid temporal reports preserve previous values;
naive datetimes, epoch conversion templates and uptime drift suppression are not
implemented by this path.

`last_reset_value_template` / `lrst_val_tpl` is supported for `state_class: total`.
It extracts an RFC 3339 timestamp from the same state topic and publishes UTC
`last_reset` metadata. Missing or invalid reset values preserve the previous reset.
Reset metadata can update independently of the measurement and never refreshes its
expiry. JSON attributes cannot override reset, options or precision metadata.
Configuration changes and reconnects clear readings, reset metadata and old routes.

From v0.7.42, boolean `force_update` / `frc_upd` records each accepted sensor report,
even when its value and attributes repeat. The default is false; configuring a JSON
attributes topic also enables forcing, including repeated attribute messages. Reports
still pass through state/template/attribute validation. Invalid input, empty presence
guards, identical discovery, repeated availability and idle ticks do not manufacture
samples. Expired or offline sensors remain unavailable; attributes and reset-only
reports do not extend measurement expiry. Discovery edits replace the option.

This requires host feature `entity-force-update` (v0.7.42). The existing plugin
contract carries the option as description metadata, retaining ownership and write
limits. The SDK sends fresh reports, the host fires `state_changed`, and history keeps
their timestamps instead of collapsing identical values within five seconds. Ordinary
attribute-only bursts can still be collapsed. Forced events also reach state-event
subscribers; this option is not a private chart setting.
Existing history bounds still apply, including disk retention and the limit of 120
rows per entity per minute. Forcing does not bypass those limits.

Wasm fixtures cover null/reset handling, finite numbers, expiry, options, temporal
values, bounds and lifecycle changes. Production-host tests cover these readings,
255-character Unicode states, reset metadata, attribute protection and invalid
messages failing to extend expiry. Repeated-report tests cover opt-in/default behavior,
attribute messages, invalid input, discovery edits/reconnects, production state events,
history API results and history persistence. Physical sensors remain unverified.
Persisted reading age and full unit compatibility validation remain open.
Contract reviewed against [MQTT sensor](https://www.home-assistant.io/integrations/sensor.mqtt/)
and source revision `306f8a036dedd723e218226537ee8aa95ae54875` on 2026-12-12.
Forced timestamp/event behavior was also checked against
[Home Assistant's state machine](https://github.com/home-assistant/core/blob/dev/homeassistant/core.py)
(file revision `e7d1f850f369256f2926926d2a2524d6cf4fc2c3`, 2026-12-12).

### Number, select and text commands (v0.7.40)

These controls validate every target before the first command is published, including
number range/step, select membership, text length/pattern and command templates. Unknown
fields, wrong value types and mixed entity domains reject the batch without sending.
`retain`/`ret` applies to commands and defaults to false; QoS 0/1/2 is supported. An empty
retained text command clears the broker's retained message and remains a valid empty
text state. Unicode length counts characters, and raw text whitespace is preserved.
Text patterns use Rust regex-lite syntax; unsupported patterns are rejected at discovery.
Availability waits for announcements and supports `all`, `any` and `latest` (the default);
old availability is discarded on reconnect.

Without a state topic, or with `optimistic: true`, successful commands update the
requested value after publication/acknowledgment. Templating changes the outgoing
payload without replacing that value with the rendered command. Otherwise controls
wait for reports. New reports during acknowledgment override estimates; failures stop
remaining targets without automatic retries. Already delivered commands cannot be
rolled back. Discovery changes or removal/recreation invalidate pending plans, even
if the configuration returns to identical JSON. Invalid topic or boolean settings
preserve the previous discovery configuration.

Protocol fixtures cover these paths, including failed acknowledgments and reconnects.
A production-server/broker test checks multi-target validation, state reports, QoS 2
and retained delivery to new subscribers for all three domains. Optimistic recovery
follows in v0.7.70 below. Physical-device checks, MQTT 5 message expiry and arbitrary
Jinja remain open.
Contract reviewed against [MQTT number](https://www.home-assistant.io/integrations/number.mqtt/),
[select](https://www.home-assistant.io/integrations/select.mqtt/) and
[text](https://www.home-assistant.io/integrations/text.mqtt/) on 2026-12-12.

### Optimistic switch/value recovery (v0.7.70)

Switches, numbers, selects and text controls with `optimistic: true`, or no state topic,
persist their latest accepted state after a report or successful command delivery.
Restart/reconnect restores the value without publishing any device commands. A switch
can toggle from its restored value. Fresh reports received during acknowledgment win
over command estimates, including repeated reports and explicit resets. A failed
command does not replace the previous successful estimate or retry automatically.
`assumed_state: true` identifies these values as estimates, including number/select/text
controls; this does not confirm that the physical device acted.

Availability still requires a fresh or retained online report. Metadata-only edits and
discovery migration preserve saved values; changes to command/state topics or templates,
payloads, validation settings, units or optimistic mode invalidate them. Removing or
replacing discovery clears the old snapshot. Non-optimistic controls wait for fresh or
retained reports and do not use this cache. JSON attributes are not persisted.

The cache is limited to 4 KiB per read and scoped to broker, TLS, account, discovery
prefix and unique ID. Password rotation preserves state. Invalid versions/values expose
`mqtt_restore_error` and recover as unknown; a storage-write failure leaves live control
working, reports the persistence error and attempts to remove the older snapshot.
Only a later accepted report or successful command clears that error after saving.

Number reports must be finite and within the configured range; command step alignment
does not constrain reported measurements. Invalid number/select reports preserve the
previous value. `None` resets numbers/selections to unknown. Text reports preserve empty
strings, whitespace and literal `None`/`unknown` text. Reported text is bounded to 255
Unicode characters; command length/pattern restrictions still apply only to commands.
Selection labels are also bounded to 255 characters and preserve surrounding spaces.
Values too long for the host after numeric normalization are rejected before storage or
command publication. Reset snapshots use a separate null marker, so they cannot collide
with literal text or option labels.

Wasm fixtures cover restart/reconnect, report/acknowledgment ordering, corruption and
write failures, availability, account/prefix isolation, password rotation, migration,
metadata/source/validation edits, replacement/removal, empty text and Unicode bounds.
A production-broker test restarts the server from disk, observes all command topics
before enabling the plugin, verifies restored values and confirms no command replay.
The next explicit switch toggle uses the restored state. Physical controls and persisted
optimistic state for other domains remain open.

Contract reviewed against the current Home Assistant MQTT
[switch](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/switch.py),
[number](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/number.py),
[select](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/select.py) and
[text](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/text.py) implementations
on 2026-12-12 (file revisions `b4ac6cc2f16ee7940f32be6dd62d58fe03db980a`,
`9edcb999da48b863d715394cea4075ab1bfb3eaf`, `36bc10dccb988b62ef03bf9e1766d5694826c923`,
`9cd40fd53aa9e344300ef634ebcfb3144566ea5c`). Text-state persistence is additional Runewatt
behavior; the reviewed upstream text platform does not restore it.

### Switches and buttons (v0.7.39)

Switches support `turn_on`, `turn_off` and `toggle`. Command-only switches, or those
with `optimistic: true`, start off with `assumed_state: true` and update after successful
publication/acknowledgment. Other switches start unknown and wait for state reports.
Toggle requires a known on/off state. `payload_on`/`payload_off` control outgoing
commands; `state_on`/`state_off` can define separate report values. String, boolean
and numeric payloads are accepted; raw state payload whitespace is preserved.
`None` resets to unknown, while empty and unrecognized reports preserve the previous
state. Fresh reports received during acknowledgment override optimistic estimates.

Buttons publish `payload_press` (default `PRESS`) on every explicit press. Their
state records the UTC time of the press request only after successful publication/
acknowledgment. This confirms sending, not the device's physical action. Button press
timestamps are not restored after a reconnect or restart. Optimistic switch state
recovers from v0.7.70 as described below.

Both domains support `command_template`, QoS 0/1/2 and `retain` (including `ret`).
Retention defaults to false. Every targeted control and template is validated before
publishing. Unknown fields, mixed domains and unsupported templates send nothing;
delivery failures never retry commands automatically. Invalid discovery edits retain
the working configuration. Removal/recreation during an acknowledgment stops commands
to the replaced target. Non-optimistic switch readings reset on configuration changes
and reconnects; old topics detach. Ambiguous, empty or reset-colliding state payloads
are rejected. MQTT 5 message expiry and arbitrary Jinja remain unsupported.

Wasm protocol fixtures cover commands, state/reset reports, templates, scalar payloads,
retention, preflight validation, failed acknowledgments and discovery changes. A
production-server/broker test checks the normal setup, commands, reports and retained
delivery to a new subscriber. Physical devices remain unverified. Contract reviewed
against [MQTT switches](https://www.home-assistant.io/integrations/switch.mqtt/) and
[MQTT buttons](https://www.home-assistant.io/integrations/button.mqtt/), plus upstream
switch/button sources (`b4ac6cc2f16ee7940f32be6dd62d58fe03db980a` /
`cdaa5ba4be70a3d8b406253263cf4cbf3b00550c`), on 2026-12-12.

### Reports received during commands (v0.7.38)

Lights, fans, covers, climate, locks, numbers, selects and text controls track writes
to each reading. A report received while a command awaits acknowledgment takes priority
over that field's optimistic estimate, even if the value repeats or changes and returns.
Partial reports leave unrelated optimistic fields eligible to update. Reports rejected
by the domain's validation do not advance its readings; attribute-only messages do not
override control fields. Climate reports also protect derived setpoint selection and
the last active mode used by `turn_on`.

Changing discovery, removing and recreating an entity, or clearing readings on reconnect
invalidates pending estimates and remaining messages in an existing command plan. Returning
to identical configuration does not revive that plan. Deterministic Wasm/broker regressions
cover QoS acknowledgment interleavings, repeated and partial reports, malformed light
reports and discovery replacement. Production-host tests exercise the same control paths;
these checks do not replace physical-device verification.

### Lock controls (v0.7.37)

Locks support `lock` and `unlock`, plus `open` when `payload_open` is configured.
Custom command and state payloads, discovery abbreviations, `value_template`,
`command_template`, `payload_reset`, QoS 0/1/2 and command retention are supported.
Reports recognize locked, unlocked, locking, unlocking, jammed, open and opening.
Invalid or empty reports preserve the previous state; reset reports clear it to
unknown. Missing readings start unknown, including command-only locks. Reconnects
clear reported readings; optimistic recovery follows below. Configuration changes
detach obsolete routes.

`code_format` accepts the bounded regex-lite subset (up to 1 KiB); unsupported regex
features reject the discovery update and preserve the previous configuration.
Supplied codes must be text up to 1 KiB. The format matches from the beginning;
use a trailing `$` to require the entire code. An omitted code is validated as empty
text. No default code is saved. Command templates receive `value` and `code`;
the latter is null when omitted. Use `{{ code | tojson }}` for JSON escaping or
`{{ code | default('') }}` for an empty fallback. Template failures send nothing.
Errors do not include the supplied code. JSON attributes cannot override the code
format, supported features or last operator (`changed_by`, currently unknown).

All targeted MQTT locks and templates are validated before the first publication.
Reported locks wait for the device; command-only or explicitly optimistic locks update
after successful publication/acknowledgment. A newer report during acknowledgment
wins, including a repeated report with the same value. Failures never claim success
or replay lock commands automatically. An explicit
`retain` setting applies to commands; it defaults to false. Broker acknowledgment
confirms receipt, not physical movement.

The device panel offers lock/unlock, optional latch opening and a masked code field.
Codes clear after each attempt and when switching locks. Dashboard tiles open that
panel for locks advertising a code format. Moving, unavailable and pending controls
are disabled; an armed dashboard unlock does not carry over to a different lock.
The host only forwards codes to explicitly targeted owners; broad-only targets do
not receive the code. Protocol fixtures, UI tests and a real-server/broker test cover
these behaviors, including device envelopes and QoS 2. Physical locks, MQTT 5 expiry and arbitrary Jinja remain unverified or unsupported.

Contract reviewed against [MQTT lock](https://www.home-assistant.io/integrations/lock.mqtt/)
and its source revision `5814b4f52664736ec7345fcb6891af86f16332f2` on 2026-12-12.
Runewatt keeps a missing initial state unknown instead of assuming unlocked.

### Lock state recovery (v0.7.73)

MQTT package 0.48.0 restores the last normalized state for command-only locks or locks
with `optimistic: true`, after an acknowledged command or valid report. This remains
an assumed state, not confirmation of the physical bolt. Reported locks require fresh
or retained evidence after restart. Broker/device availability still gates both kinds.
Recovery never publishes lock, unlock or latch commands, and stores no entered code
or rendered command payload. Missing saved state remains unknown.

Accepted reports can preserve locked/unlocked, moving, jammed, open/opening and explicit
unknown resets. Newer reports received during acknowledgment win over estimates.
Invalid reports and failed commands cannot replace the last accepted snapshot.
The bounded, versioned cache is scoped to broker/account/discovery prefix and identity.
Metadata edits and discovery migration preserve it; changes to topics, templates,
state/command payloads, code format or optimism invalidate it. Removal or identity
replacement clears it. Invalid stored lock states leave state unknown with a diagnostic;
failed writes keep the live value and attempt to delete the older snapshot.

Six protocol tests verify recovery, no command replay, code exclusion, all reported
states/resets, availability, migration, configuration changes, storage errors and
failed acknowledgments. The production-broker test recovers an unlocked estimate
through a full server restart with an observer subscribed before plugin startup.
Physical locks remain unverified. The source contract was rechecked at file revision
`5814b4f52664736ec7345fcb6891af86f16332f2` on 2026-12-12; this persistence is added
Runewatt behavior, not a claim of upstream lock-state restoration.

### Climate controls (v0.7.35)

Climate discovery supports operation mode, single/low/high target temperatures,
current temperature, target/current humidity, action, fan modes, presets, swing and
horizontal swing. Each field has its own report and command topics/templates, including
HA abbreviations; `value_template` is the fallback for fields without a specific report
template. Advertised lists are bounded to 64 distinct text values per list and 4 KiB
of serialized JSON across all mode lists, leaving room for readings and attributes.
Commands must use a
listed choice, while `None` reports clear fields; presets reset to `none`. Preset controls
include `none` alongside the configured choices. Unsupported templates remain visible
and prevent commands from falling back to raw payloads.

Celsius/Fahrenheit discovery units (`C`, `F`, `°C`, `°F`) are exposed to the host for
home-unit display and command conversion. An omitted unit uses the home unit at discovery. It is fixed for that configuration,
so a later display-unit change does not reinterpret native readings. Devices should
declare a unit explicitly to keep it stable across rediscovery/reconfiguration. Setpoint commands must be finite and within the
configured range. Scalar and ranged targets cannot be mixed in one request, and low
cannot exceed high when both endpoints are supplied or the other endpoint is known.
Either endpoint may be independently writable. Numeric reports must be finite and within
physical bounds; malformed or empty reports preserve readings. Humidity reports use
0–100%, while commands use the advertised target bounds (defaults 30–99%).

Per-field optimism applies when the report topic is absent or `optimistic` is enabled.
Unknown measured readings remain unknown. Optimistic target temperatures start at the
configured `initial`, or 21°C/69.8°F bounded to the advertised range. Explicit resets
stay cleared. Single/range setpoints are retained when inactive and switch on valid
reports or optimistic mode/target changes. The selected active setpoints are shown;
inactive ones do not masquerade as a second target. Power actions use the configured
power topic/payload/template when present, without inventing a new mode report. Otherwise
they use the mode topic: off, or the last active mode (falling back to a supported active
mode). Toggle requires a known mode. Capability flags and selectable lists advertise
writable controls; read-only fields remain readable without exposing unusable actions.

All target devices and command templates are validated before publishing. QoS/retention
and discovery-change guards match lights/fans/covers. Failed acknowledgments do not
produce optimistic success or automatically replay an HVAC command. The device panel
provides mode selectors, temperature ranges and humidity, including devices with just
one writable range endpoint. The thermostat card does not turn unknown readings into
zero and cancels delayed temperature sends on unmount, device changes or unavailability.
Horizontal swing also round-trips through scene actions and the service editor.

Protocol fixtures cover reports/resets, templates, choices/ranges, power, capabilities,
partial setpoints, retained commands, reconnects, discovery edits and acknowledgment
failures. A production-host test uses device discovery, real QoS 2 traffic and Fahrenheit
device/Celsius home conversion. UI/scene tests cover controls, invalid input, missing
readings, pending/failing sends and navigation. Live physical-HVAC verification and arbitrary Jinja remain open. Contract reviewed against
[Home Assistant MQTT climate](https://www.home-assistant.io/integrations/climate.mqtt/)
and source revision `b68558c4c454d0984e077b27f42df297f5c642b8` on 2026-12-12.

### Climate field recovery (v0.7.75)

MQTT package 0.50.0 preserves writable estimated HVAC modes, single/range temperature
targets, target humidity, fan/preset and vertical/horizontal swing choices across
reconnects and plugin/server restarts. Each field must have a command topic and
either lack its report topic or have `optimistic: true`. Measured temperature,
measured humidity, HVAC action and read-only/reported fields still need fresh or
retained device evidence. Availability remains a separate gate.

Snapshots retain native temperature units, inactive targets, the active single/range
selection and an estimated mode's last active mode for a later explicit turn-on.
Recovery sends no HVAC commands. Newer reports during acknowledgment win over pending
estimates. Accepted reports retain the report-validation bounds, which may differ from
command limits; recovery does not clamp them. Explicit resets remain cleared rather
than becoming the configured initial temperature. Invalid saved fields reject the
snapshot and suppress initial-value fallbacks until a valid report or command updates
them. With no snapshot, ordinary configured initial values still apply.

The bounded, versioned cache is scoped to broker/account/discovery prefix and identity.
Metadata edits and discovery migration preserve it. Topic/template, unit, range, choice,
initial-value, power-payload and optimism changes invalidate it; removal or identity
replacement clears it. Failed writes keep live values, expose a diagnostic and attempt
to remove the older snapshot. A separate power command neither invents an HVAC mode nor
clears unresolved persistence errors.

Eight protocol tests cover Fahrenheit settings, hidden targets, mixed fields,
measurements, resets, ordering, storage/delivery failures, read-only fields and discovery
lifecycle. The production-broker test restarts the full server from disk, observes no
recovery commands, and verifies explicit off/on resumes the restored active mode.
Physical HVAC equipment remains unverified. The MQTT climate implementation was
rechecked at file revision `b68558c4c454d0984e077b27f42df297f5c642b8` on 2026-12-12;
this durable recovery is additional Runewatt behavior.

### Cover movement and tilt (v0.7.34)

Covers expose only advertised commands. Null `payload_open`, `payload_close`,
`payload_stop` and `payload_stop_tilt` disable those controls. Position and tilt
services validate finite percentages from 0 to 100 before publishing to any target.
Position ranges may run in either direction; tilt ranges must increase. Raw endpoints
are bounded integers within -1,000,000 to 1,000,000 and cannot be equal. Invalid discovery
edits leave the previous configuration intact. Invalid reports preserve known readings;
missing readings stay unknown. A separate state topic owns movement state, while
`stopped` reconciles with position regardless of retained-message arrival order.

Tilt supports command/status topics and templates, `tilt_min`/`tilt_max`,
`tilt_optimistic`, legacy raw `tilt_opened_value`/`tilt_closed_value`, and modern
`open_tilt_position`/`closed_tilt_positions` or paired start/end angles. Legacy
command values must fit the advertised range, including their defaults of 100 and 0.
Legacy and modern tilt settings cannot be mixed. When both ends close the slats,
close chooses the flatter end, or the nearer end for equal angles. Tilt-only devices
can expose controls without pretending to know the cover's movement state.

Position reports may contain a JSON object with numeric `position` and optional
`tilt_position`. Both fields must be valid before either changes. Combined tilt reports
disable automatic tilt optimism; explicit `tilt_optimistic` still wins. Otherwise each
command waits for the configured report unless optimism is enabled or no applicable
report topic exists. Failed acknowledgments never produce optimistic success or retries.

Command templates receive the raw device value as `value`, the requested percentage
as `position` or `tilt_position`, and `position_open`, `position_closed`, `tilt_min`,
`tilt_max` and `entity_id`. Legacy tilt open/close templates receive the raw legacy
value as `tilt_position`. Report templates also receive the configured range variables
and entity ID. The bounded template subset still applies; arbitrary Jinja is unsupported. Existing templates that relied on the old raw `position`
variable should use `value` instead.

The device panel provides position and tilt forms plus open/close/stop slat controls;
unsupported controls are hidden, and unavailable or pending controls are disabled.
Protocol fixtures exercise ranges, templates, invalid requests/reports, config edits,
reconnects, retained ordering, QoS 0/1/2, retention and acknowledgment failures. The
production-host test covers device envelopes, service metadata and QoS 2 commands.
UI tests cover capability visibility, unknown readings and failed sends. Live physical
cover verification remains outstanding. Contract reviewed against
[Home Assistant MQTT cover](https://www.home-assistant.io/integrations/cover.mqtt/)
and its source revision `c12dc9d7c28ed6c3ad35ea2680b08cc12191e9b2` on 2026-12-12.

### Cover field recovery (v0.7.74)

MQTT package 0.49.0 preserves estimated cover state, lift position and tilt position
across reconnects and plugin/server restarts. Only writable estimated fields are
restored; reported fields require fresh or retained evidence. State/position use the
existing `optimistic` rules, while tilt uses its independent `tilt_optimistic` rule.
Restored positions remain normalized percentages, including reversed lift ranges,
and nearest-end slat closing uses the restored tilt position. Optimistic open/close
commands also set the position endpoint when only a position-command topic exists.
Availability remains
separate. Recovery publishes no movement or slat commands.

When a valid combined position report also contains tilt, Runewatt remembers that
reporting capability across restart. It removes the older tilt estimate and continues
waiting for tilt confirmation, even without a dedicated tilt topic. Explicit
`tilt_optimistic` still overrides this behavior. This capability marker is not a saved
reported position. Forced optimism preserves accepted state/position reports, reset
state and the stopped-state marker used to reconcile later position reports.

The bounded, versioned cache is scoped to broker/account/discovery prefix and identity.
Metadata edits and discovery migration preserve it. Topic/template, payload, capability,
range, tilt geometry and optimism changes invalidate it; removal or identity replacement
clears it. Invalid saved fields reject the snapshot, leave state unknown and expose a
diagnostic. Failed writes keep live values and attempt to remove the older snapshot.
Stop commands do not invent positions or clear an unresolved persistence error.

Seven protocol tests cover these cases, acknowledgment ordering, storage and delivery
failures, read-only fields and discovery lifecycle. The production-broker test restarts
the full server from disk, observes no recovery commands and checks that an explicit
slat-close action chooses the correct end from the restored position. Physical covers
remain unverified. The MQTT cover implementation was rechecked at file revision
`c12dc9d7c28ed6c3ad35ea2680b08cc12191e9b2` on 2026-12-12; the durable recovery described
here is additional Runewatt behavior.

## Fan controls

Runewatt v0.7.33 (MQTT package 0.13.0) adds direction, oscillation and presets,
including their command/state topics, templates and discovery abbreviations.
The fan details panel shows the reported capabilities and all advertised presets.
Standard fan actions include fields in the service editor. Selecting a preset
does not imply turning the fan on; `turn_on` accepts a preset or a percentage.

Speed ranges use integers from 1 to 1,000,000, with maximum greater than minimum.
The value just below the minimum represents zero; other readings map down to
whole percentages and commands round up into a numbered speed. For a three-speed
fan, speed 2 reports 66%, and choosing speed 2 sends 66% rather than accidentally
requesting speed 3 with 67%. A positive `set_percentage` sends ON before speed
when the fan is off or its power state is unknown; zero sends OFF. Both the
numbered picker and slider follow these bands. Closing or switching the fan card,
or losing availability, cancels a pending slider send.

Direction is `forward` or `reverse`. Oscillation accepts a boolean and maps to
`payload_oscillation_on` / `payload_oscillation_off`. Presets must match the
advertised list (at most 64 distinct names, each up to 128 bytes); the reset
payload cannot also name a preset. `payload_reset_percentage` and
`payload_reset_preset_mode` clear their respective readings. Malformed, empty
and out-of-range reports leave previous readings intact. Missing readings remain
unknown, including before the first report. Estimated-field recovery follows below.

Command-only fields update after publication, independently of the power-state
topic; `optimistic` can explicitly enable this for all fields. Otherwise, device
reports determine state. QoS 0/1/2 and explicit `retain` apply to all commands
(retention defaults to false). A fresh report during acknowledgment wins over an
optimistic estimate. All targets and templates are checked before the first
publication; network failure may leave an earlier command applied, without an
automatic retry. Edits, removal, reconnects and device envelopes share the same
discovery lifecycle as other domains.

From v0.7.36 (package 0.16.0), `fan.increase_speed` and `fan.decrease_speed` move
one advertised speed band by default. An optional integer `percentage_step` from
0 to 100 adds/subtracts that percentage instead, clamped to 0–100; zero is a no-op.
Discrete speeds use the same device mapping as `set_percentage`, so a small custom
step may remain within the current band. A decrease to zero turns the fan off;
increasing an off fan starts at zero even if an older speed report remains cached.
An unknown speed rejects the action unless the fan is known to be off. Set an
explicit percentage or wait for a report first. Reported fans do not accumulate
unconfirmed requests; each call uses the last report. Optimistic fields update only
after successful publication. All targets require speed control and pass validation
before any command is sent. Action metadata describes the optional step. In the
automation editor's data field, enter `{"percentage_step":10}` for a ten-point change
or `{}` for one supported speed.

Protocol fixtures cover these controls, invalid discovery and command data,
reset payloads, retention and failed acknowledgments. The production-host test
checks a fan device envelope, API field descriptions, QoS 2 commands and waiting
for actual reports, plus relative actions from off and reported speeds. Physical fans
remain unverified. Arbitrary Jinja remains unsupported. Contract reviewed:
[MQTT fan](https://www.home-assistant.io/integrations/fan.mqtt/) and the core fan
implementation, file revision `7cf298cee82454dfb619f827acea703299a053d8`.
Relative actions were reviewed against the [fan action contract](https://www.home-assistant.io/actions/fan.increase_speed/)
and core fan entity revision `cb5ee01919a9c7b6cf51afd8cfd3dabb56bbeaaa` on 2026-12-12.
Runewatt deliberately rejects an unknown starting speed instead of treating it as zero.

### Fan field recovery (v0.7.72)

MQTT package 0.47.0 preserves estimated fan power, speed, direction, oscillation and
presets across reconnects and plugin/server restarts. Each field must have a command
topic and either lack its report topic or have `optimistic: true`. Reported fields
still wait for fresh or retained evidence; read-only fields are never restored as
estimates. Availability remains a separate gate.

Snapshots contain normalized values, including percentage rather than the device's
raw speed range. False oscillation, zero speed and explicit reset markers survive.
Turning off preserves the hidden speed/preset/direction settings for a later explicit
turn-on. Relative actions on a running fan use the recovered speed; increasing an
off fan still starts from zero. Recovery itself never publishes device commands. Reports received during command acknowledgment win over
pending estimates, and malformed reports cannot replace a usable snapshot.

The bounded, versioned cache shares the broker/account/discovery-prefix/identity
isolation of other optimistic controls. Metadata edits and discovery-envelope
migration preserve settings. Changes to topics, templates, payloads, speed ranges,
presets or optimism invalidate them; removal or identity replacement clears them.
Invalid stored fields reject the entire snapshot and expose `mqtt_restore_error`.
A storage failure keeps the current live value, reports the error and attempts to
remove the older snapshot. A zero-step speed action neither writes storage nor
clears this diagnostic; a later successful state write can repair it.

Eight protocol tests cover mixed reported/estimated fields, normalized reports,
resets, failed acknowledgments, storage failures, migration and no replay. The
production-broker test shuts down and restarts the server using the same data
directory, checks every fan setting, observes no automatic device commands and
then verifies an explicit relative speed command uses the restored percentage.
Physical fans remain unverified. The per-field optimism contract was rechecked
against the MQTT fan implementation at file revision
`7cf298cee82454dfb619f827acea703299a053d8` on 2026-12-12; durable recovery described
here is Runewatt behavior, not a claim that upstream restores every fan field.

## Color lights

Runewatt v0.7.32 (MQTT package 0.12.0) supports basic and JSON lights with
RGB, RGBW, RGBWW, HS and XY modes. Open a light's details for a color picker,
temperature control, independent white channels and its advertised effect list.
Controls send the device's native mode; color previews are approximate sRGB and
can differ from the physical lamp's gamut. Brightness remains on the main card.

Basic discovery accepts separate command/state topics and bounded value/command
templates for each color mode, temperature and effects, plus explicit color-mode
reports. Color command templates expose `red`, `green`, `blue`, `white`,
`cold_white`, `warm_white`, `hue`, `sat`, `x` and `y` where applicable. CSV values
are the default wire format. JSON discovery uses `supported_color_modes` (or
legacy mode flags) and a `color` object: `r/g/b`, `r/g/b/w`, `r/g/b/c/w`, `h/s`
or `x/y`. RGB channels are integers from 0–255; hue is 0–360, saturation 0–100,
and XY channels 0–1. Unknown modes and malformed or out-of-range reports preserve
the prior readings. Valid partial JSON reports preserve omitted fields.

Both schemas support `brightness` (0–255), `brightness_pct` (0–100),
`color_temp_kelvin`, one of `rgb_color` / `rgbw_color` / `rgbww_color` /
`hs_color` / `xy_color`, `white` and `effect` on `light.turn_on` when advertised.
Choose one color mode per call. Brightness zero turns the light off; `white`
already includes its intensity, so a second brightness field is rejected.
Temperature commands honor discovery bounds and `color_temp_kelvin` wire units;
otherwise they convert to mireds. Defaults are 2000–6535 K. Effects must appear
in the advertised string array (up to 256 effects, 128 bytes each). Basic lights
honor `on_command_type`: style commands precede ON by default, `first` reverses
that order, and `brightness` omits ON. `retain` applies to every light command
at QoS 0, 1 or 2. JSON lights also support `transition` (0–3600 seconds, unless
disabled) and `flash` (`short` or `long`, using the configured durations).

For RGB-family lights without a separate brightness command, dimming scales the
color channels. Without a separate brightness report, basic RGB-family state
uses the largest channel as intensity and normalizes the channels to 255;
all-zero reports leave the previous color intact. State messages are limited to
64 KiB. Failed validation, including an invalid target in a multi-light request,
happens before publication. Later network failure can leave a partially applied
command: broker acknowledgment is not device confirmation, and commands are not
retried automatically. Lights with state reports wait for them unless explicitly
optimistic; command-only fields update after successful publication. A newer
device report during acknowledgment takes precedence over that estimate.

Source/capability edits clear cached colors and detach old topics; invalid edits
preserve the working configuration. From v0.7.71, metadata edits and reconnects keep
estimated fields as described below, while reported fields need fresh evidence. The same
rules apply to device-discovery envelopes. Template-schema support follows below;
arbitrary Jinja, device-gamut calibration and persistent MQTT sessions remain
unsupported. Protocol fixtures cover all five color modes, lifecycle changes,
templates, retention, ordering and failure paths. A production-host test exercises
discovery, API commands, QoS 2 and partial reports with the built-in broker; live
physical-light verification remains outstanding.

Contracts reviewed: [MQTT light](https://www.home-assistant.io/integrations/light.mqtt/)
and Home Assistant core's basic/JSON light implementations (file revisions
`e4dbe8beb851c07c93d1ccaec4725c7450792272` and
`8e65b820d21bb3b7e0bfe2e274880de7b0724651`).

### Template lights (v0.7.62)

MQTT package 0.39.0 accepts `schema: template`, with required `command_topic`,
`command_on_template` and `command_off_template`. Optional `state_topic` feeds
`state_template`, `brightness_template`, `color_temp_template`, `effect_template`
and the three `red_template` / `green_template` / `blue_template` fields.
Their standard abbreviated keys work too, including within device discovery.
All three RGB templates are needed to enable color controls. Capabilities come from these
fields; unrelated basic/JSON schema options do not add controls or command topics.

State templates return lowercase `on`, `off` or `None` (unknown). Brightness reports
accept 1–255; zero leaves the previous brightness intact. Color channels accept
0–255 and are normalized to full intensity as native `rgb_color`, preserving hue
and saturation without inferring brightness; commands accept both RGB and HS.
Temperature reports/commands use mireds unless `color_temp_kelvin` is true and
honor the declared temperature bounds. `None` clears a temperature report;
three `None` channels clear color. Effects must be listed in `effect_list`.
Empty, missing or invalid fields leave that field unchanged while other valid
fields in the same message apply. Payloads are bounded to 64 KiB.

Command templates receive typed `state` (boolean), and the requested `brightness`,
`color_temp`, `red` / `green` / `blue`, `hue` / `sat`, `effect`, `flash` (`short` or
`long`) and `transition` variables. Absent options remain undefined: use
`{% if brightness is defined %}` or a `default` filter. Without a brightness
template, dimming scales the RGB channels and brightness-only commands resend
the last color. Brightness zero uses the off template; off supports transition.
Each action publishes one custom payload. Template errors, missing variables,
empty output and invalid command fields fail before any target is published.
The existing bounded template subset applies; this is not a general Jinja runtime.

Without a state topic or state template, or with `optimistic: true`, successful
publication updates the estimated state. Otherwise reports confirm changes.
Fresh reports received while waiting for acknowledgment override estimates.
QoS 0–2, retained commands, availability, edits, removal and reconnects use the
shared MQTT lifecycle. Reported fields recover from fresh or retained device reports;
optimistic field persistence follows in v0.7.71 below.

Protocol tests cover partial/invalid reports, color conversion, command variables,
missing-variable failures, batch preflight, QoS/retention, edits, device envelopes,
reconnects and acknowledgment failures. A production-host test checks custom
payloads, retained recovery, API validation and QoS 2 with the built-in broker.
Physical template lights remain unverified. Contract reviewed against
[Home Assistant's template implementation](https://github.com/home-assistant/core/blob/dev/homeassistant/components/mqtt/light/schema_template.py),
file revision `60644eb09e62b3c99206e0c81883774d37f3d3c4`.

### Light field recovery (v0.7.71)

Basic, JSON and template lights persist their estimated power, brightness, color,
color temperature, active color mode and effect. Recovery uses the same per-field
optimism rules as command handling. A basic light with a reported power state but
command-only brightness restores the brightness estimate and waits for a power report.
Brightness derived from an RGB report remains reported state when there is no separate
brightness command; it is not restored as an estimate. Forced optimism applies to the
configured fields even when state topics exist. JSON and template lights use their
existing schema-wide optimism rules.

Saved values use native brightness (0–255), Kelvin and validated color arrays; recovery
does not rescale or reapply templates. Zero brightness is preserved. Turning a light off
keeps its remembered color/brightness/effect for a subsequent explicit turn-on. Recovery
never sends an ON, brightness, color, effect or other device command. Availability still
gates visibility; reports received during acknowledgment remain authoritative. Reset
reports clear the corresponding cached fields, and unknown power remains unknown.

Only supported estimated fields enter the cache. Full snapshots replace previous fields,
including removals. Metadata edits and discovery migration preserve estimates; changes to
sources, templates, payloads, schema, capabilities, scales or temperature/effect ranges
invalidate them. Removal/identity replacement clears the old cache. Non-optimistic fields
are cleared on reconnect and require a new or retained report. Invalid commands and failed
delivery do not replace prior successful estimates or retry; a multi-message command can
still have partially reached the device before failure.

Light snapshots share the control cache's broker/TLS/account/prefix/ID isolation, 4 KiB
read bound and visible `mqtt_restore_error` handling. Restore validates every field before
applying any of them. Unsupported roles, impossible colors, invalid temperatures/effects
or malformed storage yield unknown power until a report or command establishes it.
Write failures preserve live control and attempt to delete the older snapshot. The
v0.7.70 switch/number/select/text cache format and signatures remain compatible.

Wasm tests cover all three schemas, all supported color modes, scaled/zero brightness,
mired endpoints, hidden values while off, mixed report/estimate controls, resets,
acknowledgment ordering, failures, discovery lifecycle and corruption. The production
restart test restores brightness/RGB/effect attributes from disk while a broker observer
confirms that no device commands are emitted. Physical light verification remains open.
Reference: [MQTT light](https://www.home-assistant.io/integrations/light.mqtt/), and the
basic/JSON/template source revisions recorded above, rechecked on 2026-12-12.

## JSON details and reading lifetime

From v0.7.25 (MQTT package 0.10.0), supported entity domains accept
`json_attributes_topic` / `json_attr_t` and optional `json_attributes_template` /
`json_attr_tpl`. A valid JSON object replaces the previous extra attributes; `{}` clears
them. For nested data, use a template such as `{{ value_json.details | tojson }}`.
State and detail topics may be the same; each message renders the entity once after both
updates. Topic filters accept MQTT wildcards and the `~` shorthand. Attributes use the
entity's discovery QoS and can also be configured inside device-envelope components.

Objects are limited to 8 KiB of rendered JSON, 256 values including the root, and 16
levels below it. Invalid JSON, non-object values, unsupported templates and oversized
snapshots preserve previous details and log a bounded warning. Identity, metadata and
supported-feature fields are protected; computed platform attributes take precedence.
Config changes and disconnects clear cached details; retained details can restore them.

`expire_after` / `exp_aft` accepts a nonnegative integer number of seconds on sensors and
binary sensors (0 disables expiry). An expiring sensor starts unavailable and becomes
available after a valid reading, provided its normal availability conditions also pass.
Repeated readings refresh the deadline even when the value is unchanged. Missing template
values and invalid binary-sensor payloads do not refresh it. Detail and availability
messages never reset the reading's age. This deliberately requires a valid reading,
rather than treating every packet on a state topic as evidence of fresh state.

`off_delay` / `off_dly` resets a binary sensor to OFF after the specified seconds from
its latest ON. Repeated ON restarts the delay; OFF or the literal `None` (unknown) cancels
it. Zero resets on the same processing turn; omitting the field disables it. Automatic
OFF does not refresh expiry. Timers run on the plugin's one-second polling interval.
Identical discovery reannouncements preserve deadlines. From v0.7.69, timed binary
sensors also preserve readings and deadlines across metadata edits, reconnects and restarts.

### Expiring sensor recovery (v0.7.64)

Sensors with a positive `expire_after` persist their accepted, normalized reading,
meter reset timestamp and original deadline. Restart/reconnect recovery uses only the
remaining interval and still requires normal broker/device availability. Expired readings
and timestamps ahead of the current clock do not restore. Accepted repeated values renew
the deadline; availability, JSON attributes, invalid readings and restoration do not.
JSON attributes are not persisted. Sensors without expiry retain their existing behavior.

Caches are bounded to 4 KiB and scoped by broker, TLS mode, account, discovery prefix
and unique ID. Password rotation keeps history. Metadata-only edits and discovery
migration preserve age; changing the source, template, units, validation settings or
expiry invalidates it. Removing discovery clears its cache. Corruption/storage failures
leave live reports working and expose `mqtt_restore_error`; failed replacements attempt
to remove the older snapshot so it cannot masquerade as the latest measurement.

A retained reading has no trustworthy original age in MQTT 3.1.1, so receiving it starts
a new expiry period; avoid retained state when that would make an old measurement appear
fresh. This limitation is unchanged. Binary-sensor timers use the cache described below;
non-expiring ordinary sensor readings and optimistic controls remain outside this cache.

Wasm fixtures cover restart expiry, repeated/reset/invalid readings, metadata edits,
availability, reconnects, account isolation, password rotation, clock reversal, corrupt
storage, failed replacement, removal and recovery. A production-broker test restarts the
server on the same data directory and checks the restored value/reset timestamp and original
expiry without another measurement. From v0.7.67 it also requires discovery to recover from
the [durable broker store](mqtt-broker.md#what-it-does-and-doesnt), with no reannouncement.
Physical sensors remain unverified.
Contract reviewed against [MQTT sensor](https://www.home-assistant.io/integrations/sensor.mqtt/)
and [sensor.py](https://github.com/home-assistant/core/blob/306f8a036dedd723e218226537ee8aa95ae54875/homeassistant/components/mqtt/sensor.py).
Binary timing reference: [MQTT binary sensor](https://www.home-assistant.io/integrations/binary_sensor.mqtt/).

### Timed binary-sensor recovery (v0.7.69)

Binary sensors with positive `expire_after` or configured `off_delay` persist their
normalized ON/OFF/unknown state, report time and original deadlines. Restarting or
reconnecting preserves the remaining time. If the delayed OFF passed while Runewatt
was stopped, recovery starts OFF; if expiry passed, the reading stays unavailable.
An off-delay-only sensor can recover its OFF state without an expiry deadline.
Automatic OFF and restoration never refresh expiry or write a new reading snapshot.

Availability still gates recovered state. Accepted repeated ON reports renew both
deadlines; OFF or unknown reports cancel delayed OFF and renew expiry. Invalid or
empty reports, attributes and availability do not extend either timer. Untimed binary
sensors retain their existing behavior. JSON attributes are not persisted.

The separate binary cache has a 4 KiB read limit and uses the same broker/TLS/account/
prefix/ID isolation as the sensor cache. Metadata edits and discovery migration preserve
age. Changes to the state topic, template, payload mappings, device class or timers
invalidate recovery; removing or replacing discovery clears the old snapshot. Invalid
versions, states or deadlines expose `mqtt_restore_error`; clock reversal and expired
readings are ignored. Failed writes keep live reports working and attempt to remove the
previous snapshot. A later accepted report retries persistence and clears the diagnostic
on success. Retained state replay still starts fresh timers because MQTT 3.1.1 supplies
no original report timestamp.

Wasm fixtures cover both deadlines, custom payloads, reset/repeated/invalid reports,
zero and omitted delays, downtime, availability, reconnects, account changes, password
rotation, metadata/source edits, migration/removal, corrupt storage and write failures.
The production-broker test restarts the server on the same data directory and verifies
non-retained motion remains ON until its original delayed OFF, then expires at its
original deadline. Physical motion/door sensors remain unverified.

Reference: [Home Assistant MQTT binary sensor](https://www.home-assistant.io/integrations/binary_sensor.mqtt/).
Expiry recovery follows the remaining-time contract; preserving delayed OFF across
restart is an additional Runewatt behavior.

## Device templates and compatibility fixtures

Package 0.11.0 (v0.7.26) supports the presence guards emitted by current Zigbee2MQTT:

```jinja
{% if "temperature" in value_json %}{{ value_json["temperature"] }}{% endif %}
```

Missing fields produce no update. Zero and false remain valid readings; a present empty
text value can clear a text entity. Nested `if`/`else`/`endif`, truthiness of a value,
`is defined` / `is not defined`, and quoted-key membership in JSON objects are supported.
From v0.7.66, conditions also accept supported filters and `==` / `!=` comparisons,
and expressions accept `a if condition else b` (including chained alternatives).
Only the selected branch evaluates, but all branches are checked before any message or
command is handled. Missing values do not silently become numeric zero; integer equality
keeps adjacent large integers distinct. From v0.7.68, conditions also support numeric
`<`, `<=`, `>`, `>=`, grouped conditions, and short-circuit `and`, `or` and `not`.
Numeric expressions support parentheses, unary signs and `+`, `-`, `*`, `/`, `%` with
normal arithmetic precedence. Integer operations preserve precision and reject overflow;
division by zero, non-finite results and missing operands produce no update or command.
Numeric text inputs (such as a color-temperature command's `value`) are accepted.
String concatenation, powers, floor division, loops, macros, imports, HA state functions,
regex helpers and arbitrary Python/Jinja operations remain unsupported.

`{% set c = value_json.value %}` introduces a local variable, whose JSON fields can be
read with the same bounded paths as `value_json`. Locals may be reassigned and used after
conditional blocks; they reset for every report or command. Names must be simple ASCII
identifiers and cannot replace supplied command inputs, template keywords or clock functions.
Assignments do not emit text. All branches and assignments are checked before execution.

Expressions accept `value`, `value_json` paths, quoted strings, finite numbers and boolean/
null literals. Cover-position command templates additionally receive `position`. Supported
filters are `float`, `int`, `round`, `lower`, `upper`, `string`, `default`/`d`,
`tojson`/`to_json`, flat-array `join`, and numeric-array `min`/`max`.
Array expressions allow bounded clamps such as `[[value - 245, 0] | max, 255] | min`.
Bounded object expressions with quoted keys
can build JSON commands, for example `{{ {'red': red, 'green': green, 'blue': blue}|to_json }}`.
Duplicate keys and missing values reject the expression. Delimiters inside strings,
filter arguments or nested objects do not split the outer expression.
Numeric conversions require a valid value or an explicit numeric fallback, such as
`float(0)`; invalid input without a fallback leaves the previous reading alone. Integer
conversion preserves signed 64-bit integers and rejects overflow. `round` takes one
integer precision from -8 to 8. `default(x)` substitutes missing/null values;
`default(x, true)` also substitutes false, zero and empty values. Its optional second
argument must be a boolean. Other filter arguments are rejected. Quoted keys/defaults may contain delimiters and simple escaped
quotes, backslashes, tabs or newlines; Unicode escapes in template strings are not supported.

`now().strftime('format')` and `utcnow().strftime('format')` format the report-time clock.
`now()` uses the current home time zone; `utcnow()` uses UTC. A constant format is required
and validated before use. These are the only supported clock operations; they do not
schedule periodic updates. Format strings are limited to 128 bytes and use Chrono's
supported strftime directives; parsing-only and malformed directives are rejected.

Limits are 8 KiB of template source, 64 KiB of input, 16 KiB of rendered output, 8 nested
blocks, 256 template parts, 8 expression levels / 256 expression parts, 32 object/array entries,
32 locals with at most 64 KiB of names and serialized values, 16 filters per expression
and 32 JSON path levels. Unsupported syntax
appears under **mqtt_template_errors** in entity attributes before a state message arrives,
and in the plugin log. Remote event entities list affected action templates. Diagnostics
are bounded, omit payload/template contents, survive disconnects and clear after discovery
is corrected. Missing runtime data is distinct from unsupported syntax. A failed command
template returns an error without substituting a raw command value.

Brightness, color-temperature, fan-percentage, cover-position and climate-mode command
templates are applied where those controls are supported. The corresponding abbreviations
are expanded. Multi-part commands for one entity are validated before their first publish;
commands already sent to earlier entities in a multi-target service call are not rolled back.

[Synthetic compatibility fixtures](../crates/runewatt-plugin-harness/tests/plugins/fixtures/mqtt/README.md)
record the upstream revisions reviewed for Zigbee2MQTT, ESPHome and Tasmota. Tests cover
retained discovery, state/attributes, commands, partial updates, reconnect replay and deletion.
Tasmota fixtures use its legacy Home Assistant discovery firmware mode, not native Tasmota
discovery. Existing fixtures also exercise Z-Wave JS UI and Shelly shapes. Advanced
color/climate/event features and live-device verification remain separate work.

### Z-Wave JS UI and Zigbee2MQTT warning fixes (v0.7.66)

Upstream-derived fixtures reproduce the templates corresponding to the reported
availability and network-map warnings: Z-Wave JS UI emits conditional `true`/`false`
and `online`/`offline` availability; Zigbee2MQTT emits a report-time network-map timestamp
and JSON map attributes. Those templates now evaluate without unsupported-syntax warnings.

Z-Wave JS UI's basic RGB discovery advertises `rgb` alongside `brightness` or `onoff`.
Basic lights derive their actual modes from command topics and now accept these redundant
hints; JSON-schema lights retain their stricter mode contract. State comparisons,
brightness scaling and dictionary-based RGB commands work together in protocol and
production-broker tests, including offline state and reconnects.

These fixtures are derived from upstream source, not captured from the reported device.
The exact live payload and physical control remain unverified.

Package 0.43.0 (v0.7.68) also supports the upstream RGB+CCT white-channel templates.
The shared color report only updates its active RGB or white mode. Commands clear the
other mode's channels and clamp warm/cold white values to 0–255. Native mired endpoints
are validated before conversion, avoiding a one-kelvin rounding rejection at 245 mireds.
The [shared fixture](../plugins/mqtt/fixtures/zwave-rgb-cct.json) is used by the Wasm
protocol and production-broker tests; coverage includes endpoints, mixed/empty reports,
QoS 2 commands, invalid arithmetic, no partial publication, availability and reconnects.

An administrator can inspect one retained announcement on the built-in broker through
`GET /api/runewatt/mqtt/discovery?topic=homeassistant/light/nodeID_8/rgb_dimmer/config`,
using a Runewatt bearer token with the `admin` scope. The response contains `topic` and
the original UTF-8 `payload`, including malformed JSON. This read-only endpoint does
not publish MQTT messages or require disclosure of the MQTT password. It accepts exact
discovery topics, excludes reserved namespaces, caps payloads at 64 KiB and disables
response caching. Missing retained announcements return 404, oversized payloads 413,
and non-UTF-8 payloads 422. It does not inspect external brokers. From v0.7.67 the built-in
broker retains discovery across restarts, so those announcements remain inspectable.

Reviewed sources: [Z-Wave configuration templates](https://github.com/zwave-js/zwave-js-ui/blob/5cdea4259bd925ba84a09ceae69d13b8b0699ea7/api/hass/configurations.ts),
[Z-Wave discovery generation](https://github.com/zwave-js/zwave-js-ui/blob/5cdea4259bd925ba84a09ceae69d13b8b0699ea7/api/lib/Gateway.ts),
and [Zigbee2MQTT discovery](https://github.com/Koenkk/zigbee2mqtt/blob/11eb3b11ecf942e1668ffefa250dc039734e30c6/lib/extension/homeassistant.ts).

## Delivery quality

Discovery `qos` accepts the integers 0, 1 or 2 (default 0). This applies to state,
availability, JSON attributes and discovered-action subscriptions and commands. Device-envelope settings
are inherited unless a component overrides them. Invalid settings preserve the previous
configuration. Shared topics use the highest requested QoS and are resubscribed when it
changes. Broker grants may be lower than requested; grants above the request or refused,
malformed or missing acknowledgments cause a visible connection failure.

At QoS 1/2 a command waits for PUBACK or the PUBREC/PUBREL/PUBCOMP exchange, within a
single five-second deadline for the service call. A broker acknowledgment confirms receipt,
not device execution or authorization by a downstream device. Missing/wrong replies close
the connection and report failure; commands are never automatically replayed after an
uncertain outcome. Optimistic controls update only after acknowledgment at those levels.

QoS 2 input follows receiver method B: deliver once on PUBLISH, remember its ID until
PUBREL, and acknowledge duplicates without repeating actions. Repeated/unknown PUBRELs
receive PUBCOMP; a new PUBLISH may reuse the ID after release. At most 128 incomplete input
handshakes are held; exceeding this disconnects rather than growing memory. A clean
reconnect clears that state. Retained history never fires automation events. QoS 1 is
at-least-once and does not suppress repeated actions. These are connection-level guarantees;
there is no persistent-session recovery across reconnects or server restarts.

Protocol reference: [MQTT 3.1.1 delivery rules](https://docs.oasis-open.org/mqtt/mqtt/v3.1.1/os/mqtt-v3.1.1-os.html).

## Connection announcements

From v0.7.5, Runewatt publishes `online` to `homeassistant/status` after the broker
acknowledges the discovery and other startup subscriptions. Devices listening for that
message can resend discovery. Each successful reconnect announces again. A rejected,
malformed or missing subscription acknowledgment prevents the announcement; missing
acknowledgments time out after 10 seconds and enter the normal reconnect loop.

The MQTT CONNECT packet also registers `offline` on the same topic as a QoS 0 last will.
The broker publishes it if the connection is lost. Clean shutdown publishes `offline`
explicitly before DISCONNECT, so it does not cause a duplicate will. Both announcements
are retained by default. Broker failure itself can delay a will until the broker recovers;
delivery is not guaranteed while the broker is unavailable.

Plugin settings offer **Connection status topic**, **Online message**, **Offline message**
and **Keep the latest status on the broker**. An empty status topic disables both
announcements and the will. Use a separate topic if Home Assistant shares the broker,
and configure the device/bridge to listen to it. Status-topic changes close the old
connection, letting its old will mark the previous topic offline before the new connection
announces itself. Changing a retained status to non-retained does not erase history already
stored by the broker; clear that old retained topic explicitly if it is no longer needed.

The defaults follow [Home Assistant's discovery birth-message convention](https://www.home-assistant.io/integrations/mqtt/#birth-and-last-will-messages).

## Native MQTT triggers

From v0.7.6, choose **An MQTT message arrives** in the automation editor. Enter a topic
filter and optionally an exact payload or a `value_template` that extracts a value from
the message. No manual topic setting is needed: enabled automations and scripts tell the
MQTT plugin which topics they need, including MQTT waits inside their actions. Editing,
disabling and deleting an automation updates the subscriptions. Scripts and manual filters
share the connection; removing one consumer does not unsubscribe another.

From v0.7.23 with MQTT plugin 0.9.0, **Delivery quality (QoS)** accepts 0, 1 or 2
(default 0). Imports and nested waits preserve this setting. Automations, scripts and
discovery share the highest requested level for each filter; edits, disabling and removal
can lower it when no other consumer needs the higher level. Reconnects restore the latest
levels. Older plugin versions still request 0 for native triggers, so update the plugin too.
The broker can grant a lower level, and a publisher can send below that level. `trigger.qos`
reports the received message level; the requested level does not filter out lower deliveries.

```yaml
triggers:
  - trigger: mqtt
    topic: home/+/button
    qos: 1
    payload: press
    value_template: "{{ value_json.action }}"
actions:
  - action: light.turn_on
    target:
      entity_id: light.kitchen
```

Install/update the MQTT plugin. It uses the built-in broker by default. Existing plugin
installations need the new `events:subscribe:runewatt_mqtt_topics` permission when updating
to plugin version 0.5.0. The subscription list supports up to 256 unique filters each for
automations and scripts; invalid or oversized lists are rejected in the plugin log.
Subscribe/unsubscribe acknowledgments time out after 10 seconds and reconnect using the
latest desired topics.

Triggers expose `trigger.topic`, `trigger.payload`, `trigger.payload_json` and `trigger.qos`
to subsequent actions. `wait_for_trigger` exposes the same fields under `wait.trigger`.
Payload text preserves whitespace; omitting `payload` matches any live message, while
`payload: ""` in YAML/JSON matches an empty message. Repeated identical messages each match.
Retained replay is ignored, including after reconnect. This differs from applications
that trigger on retained history. Messages and template output are limited to 16 KiB.

Native `value_template` uses stateless MiniJinja with `value` and `value_json`, strict missing
values and a work limit. It has no house-state functions. Invalid JSON/missing fields or
render failures do not match. Discovery templates still use the smaller plugin subset below.
Topic/payload templates, non-UTF-8 payloads and invalid QoS values are rejected.
Legacy `platform: mqtt` imports normalize to the same trigger. Imported automations stay
disabled; unsupported options stay in a draft for correction. History replay cannot recreate
MQTT messages and says so.

## MQTT message events

In the MQTT plugin settings, add **Topics for automations**, such as `home/+/button`
or `doorbell/#`. Up to 64 filters are supported. `+` matches one level, `#` the remaining
levels. A leading wildcard does not match `$SYS` topics. Overlapping filters generate
one event per received message.

Live messages emit `mqtt_client_message` with `topic`, `qos`, `payload` (unchanged text) and
`payload_json` (parsed JSON or null). Use the existing Event trigger in the automation
editor, or this YAML:

```yaml
alias: Doorbell notification
triggers:
  - trigger: event
    event_type: mqtt_client_message
    event_data:
      topic: home/front/doorbell
      payload: pressed
actions:
  - action: notify.runewatt
    data:
      message: Someone rang the doorbell.
```

Messages must be UTF-8 text and at most 16 KiB to emit an automation event. This limit
does not truncate messages into different actions: larger or binary payloads are skipped.
Retained replay after subscription/reconnect never emits an automation event. A fresh
publish with the retain flag still fires normally when the broker delivers it live.

## Discovered button and remote events

From v0.7.11, choose **A discovered button action** in the automation editor, then select
the remote and its action. Each remote has one event entity listing its discovered actions;
its state is the last press time, with `event_type` and `subtype` attributes. Repeated identical
presses are separate events, even within the same millisecond. This native syntax also works
inside `wait_for_trigger`:

```yaml
triggers:
  - trigger: device
    domain: mqtt
    device_id: YOUR_RUNEWATT_DEVICE_ID
    type: button_short_press
    subtype: button_1
actions:
  - action: light.toggle
    target:
      entity_id: light.kitchen
```

Use the picker for Runewatt's device ID; an imported Home Assistant device ID needs remapping.
The server supplies this ID from registry ownership, not the MQTT message. Trigger variables
include `device_id`, `domain`, `type`, `subtype`, `topic`, `payload`, `payload_json` and `qos`.
Automations receive read permission for that device's event entities; runtime checks also
apply to waits and generic event subscriptions. Missing definitions remain visible and flag
the automation for attention. Device actions do not support `for` or history replay.

The type/subtype pair must be unique per device. Duplicate declarations are rejected with a
plugin-log warning; invalid device envelopes preserve the previous configuration. Device
identity follows the first MQTT device identifier and survives discovery migration. Removing
the last action removes its event entity; rediscovering a completely deleted device may require
selecting it again. Broker disconnect marks action entities unavailable; reannouncement or
the next live press restores them.

Single-component `device_automation` discovery subscribes automatically; no manual
topic filter is needed. A matching live message emits `mqtt_client_trigger` with the
same payload fields, plus `discovery_id` (the config topic), `device_identifier` (the
MQTT device identifier, not Runewatt's internal device registry ID), `type` and `subtype`.
These backward-compatible events now also include `entity_id`, `domain` and a host-resolved
`device_id`. Device-envelope triggers also include `component_id`; their `discovery_id` is the envelope
topic, so multiple triggers in the same message remain distinguishable.
Payload matching is exact after the optional value template is applied. Repeated presses
fire repeatedly even if their payload is identical. Removal stops the trigger.

```yaml
triggers:
  - trigger: event
    event_type: mqtt_client_trigger
    event_data:
      device_identifier: zigbee2mqtt_remote
      type: button_short_press
      subtype: button_1
actions:
  - action: light.toggle
    target:
      entity_id: light.kitchen
```

At most 256 discovered triggers are kept. Invalid trigger definitions are logged and
disabled. Unsupported/missing template values are reported once for that definition.

## Explicit gaps

- Additional entity domains and advanced fields on the existing domains remain incomplete.
- Templates use the documented subset above, not full Jinja. Unsupported syntax is
  reported in entity attributes and logs; advanced domain features remain separate gaps.
- Discovery subscriptions and commands support QoS 0/1/2 from v0.7.22; native automation
  subscriptions follow in v0.7.23. Manually configured message-topic filters request QoS 0.
  The built-in broker supports QoS 0/1/2 delivery from v0.7.24, with bounded queues,
  acknowledgments and timeouts; see [broker limits](mqtt-broker.md#what-it-does-and-doesnt).
  MQTT 5 and persistent sessions remain unimplemented. QoS 1 retransmissions can produce duplicate actions.
- Packets are capped at 1 MiB and processing per timer turn is bounded. Invalid packets
  disconnect cleanly and enter the normal reconnect loop.

The Wasm harness uses broker fixtures for controls, discovered triggers, wildcard message
events, retained replay, availability, reconnection, update/removal, domain-scoped IDs,
fragmented QoS 1 packets and malformed input. Envelope fixtures cover shared settings,
child devices, updates, removal, validation, ownership, reconnects and migration in both
directions. Lifecycle fixtures cover birth-triggered discovery, last wills, clean shutdown,
configuration changes, subscription failures/timeouts and a 1,500-message queue processed
in order across bounded timer turns. Real-device verification remains outstanding.
