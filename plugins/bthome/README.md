# BTHome

Bluetooth sensors that speak BTHome v2, heard by this machine's own Bluetooth adapter: Shelly BLU (door and window, motion, button, H&T), Xiaomi and other thermometers flashed with PVVX or ATC firmware, b-parasite, and DIY ESP32 sensors.

- Package id: `runewatt.bthome`
- Domain: `bthome` (button presses and dimmer turns fire `bthome_ble_event`)
- Needs the `runewatt:ble@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#bluetooth-runewattble)), so a Linux host with BlueZ and an adapter. In Docker, share `/run/dbus` ([docs/docker.md](../../docs/docker.md#bluetooth)).

## Setting up

Nothing to set up for most devices: each one shows up with its sensors the first time it's heard. Encrypted devices (Shelly BLU with encryption on) need their bindkey: add each under **Encrypted devices** (`encrypted_devices`) with its Bluetooth address and its 32-digit bindkey, and a name if you like, to tell the entries apart. Shelly shows the key in its app.

```json
{ "encrypted_devices": [{ "address": "54:48:E6:8F:80:A5", "bindkey": "231d39c1d7cc1ab1aee224cd096db932", "name": "Hallway H&T" }] }
```

Versions before 0.2.0 took the bindkeys as text, a Bluetooth address, a space and the key on each line (`keys`). Settings saved that way still work, and the form shows that setting while it holds anything; a device in both uses the bindkey in the list.

Sensors that send on a schedule go unavailable after `unavailable_minutes` (60) without a reading. Devices that send only when something happens (door sensors, buttons) don't.

## Notes

- **status**: functional prototype. Not tried with real devices or a real adapter yet, only against fakes.
- **protocol**: BTHome v2 service data for UUID 0xFCD2: a device-info byte, then `object id | value` pairs in little-endian. Sensors (temperature, humidity, pressure, illuminance, battery, CO2, PM, power, energy, voltage, current, gas, water and more) and binary sensors (door, window, motion, occupancy, moisture, smoke, lock and more); a reading id it doesn't know ends that packet. Encrypted packets are AES-CCM with the bindkey, and ones with an older counter are dropped as replays. A repeated packet id within a minute is the same packet.
- **contract**: `ble:scan:service:fcd2` only. It never connects to a device, and hears no Bluetooth device that doesn't announce BTHome.
- **not yet**: BTHome v1, text and raw objects, firmware versions.
- **reference**: bthome.io (format and encryption)

## Testing

Unit tests for the decoder (the spec's examples), which lives in `plugins/ble-formats` and is shared with the ESPHome plugin's Bluetooth proxies: `cargo test -p ble-formats --target x86_64-unknown-linux-gnu` in `plugins/` (your host's target). Deterministic tests against fake sensors: `cargo test -p runewatt-plugin-harness --test plugins bthome::`
