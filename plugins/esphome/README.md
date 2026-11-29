# ESPHome

ESPHome devices over the native API (plaintext or encrypted), including ratgdo garage door controllers, and Bluetooth sensors (BTHome, Xiaomi, Qingping, Govee, Inkbird, ThermoBeacon and SensorPush) heard through ESPHome Bluetooth proxies.

- Package id: `dev.runewatt.examples.esphome`
- Domain: `esphome_native` (was `esphome` in the prototype; `esphome` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype
- **protocol**: ESPHome native API, TCP 6053. Plaintext frames (0x00, varint length, varint type, protobuf) or Noise_NNpsk0_25519_ChaChaPoly_SHA256 (prologue NoiseAPIInit\0\0, PSK = the base64 api encryption key). Hello + Authentication, DeviceInfo, ListEntities, SubscribeStates, commands, pings both ways, GetTime.
- **config**: `encryption_keys` is a list of `device-name-or-address=base64-key` strings; `encryption_key` applies to every device without its own entry
- **entities**: binary_sensor, sensor, text_sensor, switch, light (brightness, color temperature, RGB, effects), cover, fan, lock, button, number, climate
- **ratgdo**: ratgdo's ESPHome firmware exposes the garage door (cover), light, remote lock-out, obstruction/motion/button sensors, opening counters and sync buttons; this plugin replaces the MyQ slot
- **bluetooth**: devices with bluetooth_proxy: get SubscribeBluetoothLEAdvertisements(raw). BTHome v2 service data (UUID 0xFCD2) becomes sensors and binary sensors; button presses fire esphome_native_ble_button. Xiaomi MiBeacon (service data 0xFE95), Qingping (0xFDCD), Govee, Inkbird (barbecue probes too), ThermoBeacon and SensorPush thermometers (manufacturer data, with the listed service UUIDs) are read the way the [ble-sensors](../ble-sensors/README.md) plugin reads them, with the same entities (`ble-a4c1381a2b3c-temperature`); Xiaomi devices that encrypt their readings need their bindkey under **Bindkeys** (`bindkeys`: address, a space, the 32-digit key, or 24 digits for older ones, one per line). Yeelight remotes and dimmers fire esphome_native_ble_button too, with the `button`, `event` and, for the dimmer, `steps`, `presses` or `seconds`. Duplicate packets from several proxies are dropped by packet id. Encrypted BTHome (bindkey, AES-CCM) is not decoded yet.
- **reference**: esphome/esphome components/api/api.proto; github.com/esphome/aioesphomeapi (_frame_helper/noise.py); bthome.io/format

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test esphome`
