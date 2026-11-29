# Tuya (local)

Tuya Wi-Fi devices (plugs, switches, bulbs, fans, heaters and the rest sold under Smart Life and hundreds of other brands) over their local connection, without the cloud while running. With a Tuya cloud project set up, each device's local key and what its data points are come from the cloud once: bulbs become lights, curtains covers, fans fans, and thermostats and air conditioners climate entities; the other data points switches, numbers with their ranges and units, choices from a list and readings. Without one, each on/off data point becomes a switch and every other one a sensor. `tuya_local.set_dp` sets any data point.

- Package id: `dev.runewatt.examples.tuya`
- Domain: `tuya_local`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Each device needs its **device id** and **local key**. The id is in the app (the device's information, "Virtual ID"); the key only the Tuya cloud knows.

**With a Tuya cloud project** (recommended): make a free cloud project on the Tuya developer platform, link your Smart Life (or Tuya Smart) app account to it under its devices, and enter the project's access id and secret and its data center in the settings. The plugin then fetches each device's local key, name and data point meanings once, keeps them, and fetches a new key by itself when a device is paired in the app again. `tuya_local.cloud_devices` lists the devices on the account with their ids. Nothing goes to the cloud while running.

Give each device a fixed address in your router, enter the addresses under **Device addresses**, and one line per device under **Devices**. With the cloud project, the address and id are enough:

```
192.168.1.40 | bf1234567890abcdef
```

Without it, add the local key (from the cloud project's device list by hand, or the tinytuya `wizard`), a name, and names for data points if you like:

```
192.168.1.40 | bf1234567890abcdef | 0123456789abcdef | Desk lamp | 20=Light, 9=Timer
```

The protocol version (3.3, 3.4 or 3.5) is worked out the first time and remembered; put it in the options to skip that. A curtain that says 100 when it's closed takes `inverted` in its options. Devices take only one or two local connections at a time, so close other local integrations of the same device if it won't connect.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: TCP port 6668. Versions 3.3 and 3.4 frame messages as `000055AA seq cmd len payload check 0000AA55` with AES-128-ECB under the local key (3.3, CRC-32 check) or a session key (3.4, HMAC-SHA256 check); 3.5 uses `00006699` frames with AES-128-GCM. 3.4 and 3.5 agree on the session key from two nonces first. The device sends a status frame whenever a data point changes; a heartbeat every 10 seconds keeps the connection open, and every data point is read again every 30 seconds.
- **cloud**: signed requests to the project's data center (`/v1.0/token`, `/v1.0/devices/<id>` for the key and name, `/v2.0/cloud/thing/<id>/model` for the data points, `/v1.0/users/<uid>/devices` for the list). Only when a device is new, its key stops working (at most every 10 minutes), or `tuya_local.refresh_cloud` is called.
- **entities**: one per data point (`tuya-<device id>-<dp>`). With the thing model: writable true/false data points as switches, read-only ones as binary sensors, writable numbers as numbers (range, step and scale from the model), read-only numbers as sensors with their unit, writable lists as selects, text as sensors; binary data points (schedules, IR codes) aren't shown. Without it: true/false ones as switches, the rest as sensors. Data point 1, when it's a switch, takes the device's name; it is the main switch on nearly every device. Data points not seen before appear when the device first reports them, and known ones stay (unavailable) while the device is away.
- **lights, fans, covers, climate** (with the thing model): data points with Tuya's standard codes become one entity together, keyed `tuya-<device id>-light` (`-cover`, `-fan`, `-climate`; `-light_2` for a dimmer's second channel), and leave their own entities out.
  - **light**: `switch_led`, `bright_value` or `bright_value_v2` (brightness over its range), `temp_value` or `temp_value_v2` (2700 to 6500 K), `colour_data` or `colour_data_v2` (hue, saturation and value, written back in the form the device sent: JSON, or 12 or 14 hex digits) and `work_mode` (`white` or `colour`). Dimming in color mode turns down the color's value.
  - **cover**: `control` (`open`, `close`, `stop`), `percent_control` and `percent_state` (where it is, shown when the device has it). Open is 100 unless the line says `inverted`.
  - **fan** (categories `fs`, `fsd` and `fskg`, or any device with a `fan_switch`): `switch` or `fan_switch`, `fan_speed_percent` or `fan_speed` (steps or a list, as percentages), `fan_direction`, `switch_horizontal` (oscillation) and `mode` (presets).
  - **climate**: `temp_set` (scaled, with its range and step), `switch` (off), `temp_current`, `humidity_current`, `mode`, `fan_speed_enum`, `work_state` (what it's doing) and `temp_unit_convert`. A `mode` offering `cold`, `hot`, `wet` or `wind` is the HVAC mode (cool, heat, dry, fan only, and `auto` as heat/cool); any other (`auto`, `manual`, `eco`) is a preset, and the device heats (air conditioners, category `kt`, cool).
- **tuya_local.set_dp**: `dp` (the number) and `value` (true/false, a number or text), on the device behind the target entity.
- **not yet**: grouping without a cloud project, water heaters and humidifiers as their own kinds, scenes and music modes as light effects, finding devices by their broadcasts, gateways and their sub-devices, version 3.1, and 3.3 devices that need their data points listed to answer status queries.
- **reference**: the protocol as the tinytuya and tuya-local projects describe it.

## Testing

Unit tests: `cargo test --target <host triple> -p tuya` in `plugins/`. Deterministic tests against fake devices in each version and a fake Tuya cloud: `cargo test -p runewatt-plugin-harness --test tuya`
