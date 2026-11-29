# Xiaomi, Govee and Inkbird Bluetooth sensors

Bluetooth thermometers and sensors that announce their readings in their own formats, heard by this machine's own Bluetooth adapter: Xiaomi's MiBeacon (Mi thermometers, Flower Care, door and motion sensors), Qingping's own format (thermometers, barometers, CO2 and air monitors, door and motion sensors), Govee thermometers (H5072, H5074, H5075, H5179, H5101, H5102, H5177 and others) and Inkbird thermometers (IBS-TH, IBS-TH2, ITH-11-B, ITH-13-B, IBS-P02B). Temperature, humidity, battery, pressure, CO2 and particulates, plant moisture, conductivity and light, doors and motion. Thermometers flashed with PVVX or ATC firmware send BTHome: use the BTHome plugin for those.

- Package id: `dev.runewatt.examples.ble-sensors`
- Domain: `ble_sensors`
- Needs the `runewatt:ble@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md))

## Setup

Nothing to do for sensors that send their readings in the clear: they show up when they're next heard. Newer Xiaomi devices (the LYWSD03MMC with stock firmware, for one) encrypt them with a bindkey that's set when the device is added to the Mi Home app. Enter it under **Bindkeys**, one device per line: its Bluetooth address, a space and the 32-digit key. A device whose readings can't be opened says so in the log.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **MiBeacon**: service data for UUID 0xFE95. Objects read: temperature, humidity and both together, battery, illuminance, moisture, conductivity, light, door (open, closed, left open), motion (with illuminance, and "no motion for a while"), water leak, and the newer float temperature, humidity and battery objects. Version 4 and 5 encryption (AES-CCM with the bindkey) is opened; the older version 2 and 3 encryption isn't, and the log says so. A packet heard again with the same packet id is skipped.
- **Govee**: manufacturer data from company 0xEC88 (H5072, H5075: temperature and humidity packed into 24 bits; H5074: hundredths), 0x8801 (H5179) and 0x0001 with a name starting `GVH51` (H5101, H5102, H5177 and others like them).
- **Qingping**: service data for UUID 0xFDCD. Objects read: temperature and humidity, battery, door, pressure, motion and light, illuminance, PM2.5 and PM10, CO2, VOC index and noise. Devices it doesn't know by id are skipped. Qingping devices that send MiBeacon instead are read as Xiaomi ones.
- **Inkbird**: known by name (`sps`, `tps`, `ITH-...`, `IBS-P02B`). They put the readings in manufacturer data starting where the company id belongs, so the "company" changes with the temperature.
- **entities**: keyed by Bluetooth address (`ble-a4c1381a2b3c-temperature`), named after the model and the address's last four digits. Battery is a diagnostic sensor. Thermometers go unavailable after an hour without a reading (configurable); door and motion sensors, which only send when something happens, don't.
- **contract**: `ble:scan:service:fe95`, `ble:scan:service:fdcd`, `ble:scan:manufacturer:0xec88`, `ble:scan:manufacturer:0x8801`, and the names `GVH5`, `sps`, `tps`, `ITH-` and `IBS-P02B` (`ble:scan:name:...`). It hears nothing else, and never connects to a device.
- **ESPHome proxies**: the [ESPHome](../esphome/README.md) plugin reads the same formats from what its Bluetooth proxies hear, with the decoders shared (`plugins/ble-formats`), for hosts without an adapter or sensors out of its range.
- **not yet**: Xiaomi's older encryption, buttons and remotes as events, Inkbird's iBBQ probes, ThermoBeacon and SensorPush.

## Testing

Unit tests of the decoders: `cargo test --target <host triple> -p ble-formats` in `plugins/`. Deterministic tests against fake advertisements: `cargo test -p runewatt-plugin-harness --test ble_sensors`
