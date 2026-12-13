# Philips Hue

Philips Hue lights, rooms, zones and scenes through the bridge's local CLIP v2 API.
Motion, temperature, illuminance, battery, contact and tamper sensors share the same setup.
Live updates and button/rotary actions use the bridge's SSE event stream.

- Package id: `runewatt.hue`
- Domain: `hue_bridge` (was `hue` in the prototype; `hue` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **Setup:** enter the bridge hostname or IP, optionally with a port, or leave it empty
  to discover one bridge via mDNS. Multiple bridges require an explicit address. Press
  its link button, then run **Pair bridge** within 30 seconds. An existing application key
  can be supplied instead. **Test connection** checks authentication and refreshes resources.
  Runewatt 0.7.15 and later keep these actions and settings together in the installation
  panel, with a live connection result. Saving settings does not close the panel.
- **Connection status:** `Hue connection` reports `connected`, `needs_setup`, `needs_pairing`
  or `unavailable`, with a short error. Revoked keys and network failures do not prevent the
  plugin from starting. Pairing again or changing settings recovers it. Failed polls back off
  for 30 seconds; an explicit connection test runs immediately.
- **Lights and groups:** on/off/toggle, brightness, color temperature, xy/RGB color and
  transitions when supported. Rooms, zones and the bridge's whole-home grouped light use
  their own `grouped_light` endpoint. Empty group capability objects enable controls without
  inventing a measured color. Brightness zero turns off; malformed commands are rejected
  before any target is changed. Room membership suggests an area for individual devices.
- **Scenes:** bridge scenes appear as `scene` entities; `scene.turn_on` recalls them with an
  optional transition. The state is the bridge's last-recall timestamp when supplied, and
  `active` carries its status. Creating/editing scenes and dynamic palettes are not implemented.
- **Sensors:** motion (including camera/grouped motion), temperature in °C, illuminance in
  lux (including grouped light level), battery percentage/status, contact openings and tamper
  reports. Modern report fields take precedence over legacy fields. Invalid or absent readings
  are unknown; disabled or disconnected sensors are unavailable. Sensor entities share their
  device's identity, metadata and suggested room.
- **Sensor controls:** configuration switches enable or disable motion, camera/grouped
  motion, temperature, individual/grouped illuminance and contact resources when the bridge
  reports an enabled field. Disabled sensing does not disable its configuration switch.
  Motion and camera-motion sensitivity use number controls with whole-number steps and
  the bridge's reported maximum; missing or invalid ranges do not create guessed controls.
  Battery and tamper stay read-only. These settings change sensing on the Hue Bridge and
  therefore also affect Hue automations that use those resources.
  Controls share the sensor's device, appear as configuration entities, follow push/poll
  updates and become unavailable when the device or bridge is unreachable. A command
  acknowledgment does not invent a new observed value; a later read/update supplies it.
- **MotionAware:** existing areas on supported Hue bridges expose separate convenience
  and security motion readings, area health and an area enable switch. Each motion
  service also gets enable/sensitivity controls when reported. The area name, associated room and configuration are refreshed through
  polling and live updates. No new permissions are required.
  Inactive services with missing/invalid readings remain unknown. Disabled, stopped,
  recovering or unhealthy areas make their motion readings unavailable; degraded areas
  retain valid readings with their health attached. Area controls stay usable for recovery.
  Area ownership and service references are reconciled together. Missing or conflicting
  area links leave only the affected services unavailable, without hiding other Hue devices.
  The normal Setup panel provides explicit **Create area**, **Update area**, and
  **Delete area** actions. Saving settings only saves a draft; it never mutates the bridge.
  After connection, choose a reported room/zone, enter a 1–32 character name and select
  three or four compatible participant lights, save, then choose Create area. To edit,
  select an existing area and save a new name and/or a complete replacement participant
  list, then choose Update area. A blank name or empty participant list keeps that setting.
  Delete area uses only the selected existing area; it retains lights and rooms and refuses
  deletion while a Hue behavior automation still references that area. Remove that automation
  in Hue first. Runewatt automations referring to deleted entities should also be updated.
  Choices include bridge, device-owner and area-group identities and are revalidated against
  a fresh inventory before each command. Candidate lights must be reachable and belong to
  the area's room or zone. A maximum of four areas is supported, as documented by Hue.
  Commands are sent once; even failed or partial acknowledgements trigger a fresh inventory
  read. A repeated Create with the same name and group is rejected to prevent duplicates
  after an uncertain reply. Existing entity IDs remain stable when an area is renamed or
  its participants change; deleted area's entities are removed after the bridge reports it.
  Creation does not invent motion readiness, create Hue schedules or enable subscription
  alerts. Enable the area's convenience/security service with its existing configuration
  switch when appropriate and leave the area empty during calibration. Reported health
  determines when readings become available. Physical Bridge Pro validation remains open.
- **Buttons and dials:** each button or rotary resource gets an event entity attached to its
  remote. Choose its action in the automation device/action picker. Button presses/releases
  and clockwise/counterclockwise start/repeat actions are supported; rotary events carry
  steps, duration and direction. Definitions and registry ownership are checked by the host.
  Actions are unavailable when streaming is unavailable; polling never invents button presses.
- **Live updates:** the pinned TLS stream uses `/eventstream/clip/v2`, with a separate TCP
  permission. Declining that permission preserves polling and controls. Manual addresses use
  their explicit port or 443; discovery uses the advertised port. Messages are drained every
  250 ms, with bounded lines/events, chunks and batch sizes. Invalid input or disconnects fall
  back to polling and retry after 30 seconds. A quiet stream is renewed immediately after
  90 seconds without bytes, without writing synthetic bridge resources. Full inventories
  reconcile on a polling tick once at least 60 seconds have elapsed since the last snapshot.
- **Action replay:** reconnecting opens a fresh stream and takes a snapshot before accepting
  actions. No Last-Event-ID is sent. Snapshots/additions never fire actions; recent event IDs
  and the highest valid per-resource report timestamp persist before firing. Old or duplicate
  reports are ignored. The bridge and server clocks should be synchronized: action envelopes
  must be within 30 seconds of server time and cannot predate this connection. Actions during
  outages are deliberately not replayed, and a crash after persistence can lose an action.
- **Inventory:** one complete `/clip/v2/resource` snapshot is validated before changing
  entities. Bad responses preserve inventory and mark it unavailable. Successful snapshots
  refresh names/device metadata and remove deleted lights/groups/scenes/sensors/actions. Cached resources
  are restored unavailable after restart, so deletion while Runewatt was stopped is reconciled.
  A bulb with disconnected Zigbee connectivity is unavailable individually.
- **Credentials:** saved pairing keys are bound to the bridge address. A new Pair bridge
  result supersedes the key that was configured at pairing time; editing the configured key
  takes precedence again. Legacy unbound keys bind to the current address on their first
  use after upgrade. An address change requires a new pairing or explicit key.
- **Transport:** local HTTPS with trust-on-first-use certificate pinning, no redirects and
  no automatic retries of commands. A successful write followed by a failed read still counts
  as accepted, while entities become unavailable. The host enforces LAN permissions.
- **Remaining:** live-bridge verification is tracked
  in [TODO](../../TODO.md). This version does not claim complete Hue API coverage.
- **Protocol references:** [CLIP v2](https://developers.meethue.com/develop/hue-api-v2/),
  [aiohue group models](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/models/grouped_light.py)
  [scene recall](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/controllers/scenes.py),
  [motion configuration](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/models/motion.py),
  [sensor sensitivity fields](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/models/feature.py),
  [MotionAware area configuration](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/models/motion_area_configuration.py),
  [convenience motion](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/models/convenience_area_motion.py),
  [security motion](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/models/security_area_motion.py),
  [sensor/button/rotary models](https://github.com/home-assistant-libs/aiohue/tree/main/aiohue/v2/models),
  and [SSE protocol handling](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/controllers/events.py).

MotionAware management protocol provenance (checked December 2026): Hue's public
[announcement](https://developers.meethue.com/) confirms creation/configuration APIs, and
[official setup guidance](https://www.philips-hue.com/en-gb/support/article/motionawaretm--transform-your-hue-lights-into-motion-sensors/000011)
specifies Bridge Pro, three or four compatible lights and four areas per bridge. The
[current API reference](https://developers.meethue.com/api-reference/clipv2/) redirects
unauthenticated readers to developer sign-in, so its write schemas were not directly
validated here. The explicit POST/PUT/DELETE contract comes from the
[pinned Huxel CLIP v2 documentation mirror](https://github.com/janigowski/huxel/blob/2fc8909eb5dfde74b0bf89d41bc5f7a5af366508/packages/client/docs/clip-v2/motion_area_configuration.md),
corroborated by [Hue Plus request payloads](https://github.com/bora-yarkin/hue-plus/blob/82e34f7f229e755202bd5e5cfbbe2ba22b49c32b/custom_components/hue_plus/bridge/payloads.py)
and [explicit area actions](https://github.com/bora-yarkin/hue-plus/blob/82e34f7f229e755202bd5e5cfbbe2ba22b49c32b/custom_components/hue_plus/bridge/actions.py).
These are secondary protocol sources, not official authenticated validation or proof of
household hardware compatibility. No upstream implementation code or dependency is bundled.

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins hue::`

Fixtures cover pairing and stored-key scope, revoked keys/rotation, room/zone controls,
scene recall, reconnects, cached deletion, malformed snapshots, invalid command values,
HTTP/API errors, manual ports, missing permissions and ambiguous discovery. Plugin scene
declaration and production service ownership are tested separately in the server bridge.
Sensor fixtures cover modern/legacy reports, units, invalid and absent values, disabled and
disconnected devices, renaming, shared device identity, cached outages and deletion after restart.
Control tests cover every writable sensor type, device-specific ranges, malformed or removed
capabilities, multi-target validation, enable/disable/toggle, exact request bodies, refused or
unacknowledged writes, push updates and cached recovery. Production routing tests preserve
the configuration category and route commands only to the owning plugin.
MotionAware fixtures additionally cover distinct active/inactive services, area health,
reported sensitivity limits, owner/service-list binding, orphaned/conflicting references,
renames, stream updates, cached outages and deletion. Management fixtures exercise normal
setup/save/action flow, exact POST/PUT/DELETE payloads, fresh bridge/candidate/group identity,
participant reachability and membership, dependency-safe deletion, and partial acknowledgements
without retries or duplicate creations after restart. They model public upstream resource
shapes; they do not represent verification against a live Bridge Pro.
Stream fixtures cover fragmented chunks/UTF-8/CRLF, multiline SSE, final events, malformed and
oversized frames, partial updates, additions/deletions, duplicate/stale reports, persisted
watermarks, repeat/legacy actions, reconnects, polling fallback, permissions and discovered ports.
Production device-routing tests also exercise Hue ownership, automation runs and waits,
forged IDs and exact entity permissions.
