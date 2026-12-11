# Philips Hue

Philips Hue lights, rooms, zones and scenes through the bridge's local CLIP v2 API.
Motion, temperature, illuminance, battery, contact and tamper sensors share the same setup.

- Package id: `runewatt.hue`
- Domain: `hue_bridge` (was `hue` in the prototype; `hue` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **Setup:** enter the bridge hostname or IP, optionally with a port, or leave it empty
  to discover one bridge via mDNS. Multiple bridges require an explicit address. Press
  its link button, then run **Pair bridge** within 30 seconds. An existing application key
  can be supplied instead. **Test connection** checks authentication and refreshes resources.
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
  device's identity, metadata and suggested room. These are read-only observations; sensor
  enable/sensitivity controls and MotionAware security/convenience-area resources remain open.
- **Inventory:** one complete `/clip/v2/resource` snapshot is validated before changing
  entities. Bad responses preserve inventory and mark it unavailable. Successful snapshots
  refresh names/device metadata and remove deleted lights/groups/scenes/sensors. Cached resources
  are restored unavailable after restart, so deletion while Runewatt was stopped is reconciled.
  A bulb with disconnected Zigbee connectivity is unavailable individually.
- **Credentials:** saved pairing keys are bound to the bridge address. A new Pair bridge
  result supersedes the key that was configured at pairing time; editing the configured key
  takes precedence again. Legacy unbound keys bind to the current address on their first
  use after upgrade. An address change requires a new pairing or explicit key.
- **Transport:** local HTTPS with trust-on-first-use certificate pinning, no redirects and
  no automatic retries of commands. A successful write followed by a failed read still counts
  as accepted, while entities become unavailable. The host enforces LAN permissions.
- **Remaining:** button/rotary events, SSE push updates and live-bridge verification are tracked
  in [TODO](../../TODO.md). This version polls; it does not claim complete Hue API coverage.
- **Protocol references:** [CLIP v2](https://developers.meethue.com/develop/hue-api-v2/),
  [aiohue group models](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/models/grouped_light.py)
  [scene recall](https://github.com/home-assistant-libs/aiohue/blob/main/aiohue/v2/controllers/scenes.py),
  and [sensor models](https://github.com/home-assistant-libs/aiohue/tree/main/aiohue/v2/models).

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins hue::`

Fixtures cover pairing and stored-key scope, revoked keys/rotation, room/zone controls,
scene recall, reconnects, cached deletion, malformed snapshots, invalid command values,
HTTP/API errors, manual ports, missing permissions and ambiguous discovery. Plugin scene
declaration and production service ownership are tested separately in the server bridge.
Sensor fixtures cover modern/legacy reports, units, invalid and absent values, disabled and
disconnected devices, renaming, shared device identity, cached outages and deletion after restart.
