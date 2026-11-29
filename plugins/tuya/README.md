# Tuya (local)

Tuya Wi-Fi devices (plugs, switches, bulbs, fans, heaters and the rest sold under Smart Life and hundreds of other brands) over their local connection, without the cloud while running: each on/off data point as a switch, every other one as a sensor, and any data point set with `tuya_local.set_dp`.

- Package id: `dev.runewatt.examples.tuya`
- Domain: `tuya_local`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Each device needs its **device id** and **local key**, which only the Tuya cloud knows. Get them once: make a free project on the Tuya IoT developer platform, link your Smart Life app account to it, and read them from the device list (the tinytuya `wizard` does the same from a terminal). The local key changes whenever the device is paired in the app again.

Give each device a fixed address in your router, enter the addresses under **Device addresses**, and one line per device under **Devices**:

```
192.168.1.40 | bf1234567890abcdef | 0123456789abcdef | Desk lamp | 20=Light, 9=Timer
```

The protocol version (3.3, 3.4 or 3.5) is worked out the first time and remembered; put it in the options to skip that. Devices take only one or two local connections at a time, so close other local integrations of the same device if it won't connect.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: TCP port 6668. Versions 3.3 and 3.4 frame messages as `000055AA seq cmd len payload check 0000AA55` with AES-128-ECB under the local key (3.3, CRC-32 check) or a session key (3.4, HMAC-SHA256 check); 3.5 uses `00006699` frames with AES-128-GCM. 3.4 and 3.5 agree on the session key from two nonces first. The device sends a status frame whenever a data point changes; a heartbeat every 10 seconds keeps the connection open, and every data point is read again every 30 seconds.
- **entities**: one per data point (`tuya-<device id>-<dp>`): true/false ones as switches, numbers and text as sensors. Data point 1 on its own takes the device's name; it is the main switch on nearly every device. Data points not seen before appear when the device first reports them, and known ones stay (unavailable) while the device is away.
- **tuya_local.set_dp**: `dp` (the number) and `value` (true/false, a number or text), on the device behind the target entity.
- **not yet**: what each data point means (brightness, color, fan speed ...) from the device's schema in the Tuya cloud, fetching the keys from the cloud, finding devices by their broadcasts, gateways and their sub-devices, version 3.1, and 3.3 devices that need their data points listed to answer status queries.
- **reference**: the protocol as the tinytuya and tuya-local projects describe it.

## Testing

Unit tests: `cargo test --target <host triple> -p tuya` in `plugins/`. Deterministic tests against fake devices in each version: `cargo test -p runewatt-plugin-harness --test tuya`
