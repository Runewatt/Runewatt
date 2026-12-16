# Bluetooth thermometers and sensors

Bluetooth thermometers and sensors that announce their readings in their own formats, heard by this machine's own Bluetooth adapter: Xiaomi's MiBeacon (Mi thermometers, Flower Care, door and motion sensors), Qingping's own format (thermometers, barometers, CO2 and air monitors, door and motion sensors), Govee thermometers (H5072, H5074, H5075, H5179, H5101, H5102, H5177 and others), Inkbird thermometers (IBS-TH, IBS-TH2, ITH-11-B, ITH-13-B, IBS-P02B) and barbecue probes (iBBQ, xBBQ), ThermoBeacon hygrometers, and SensorPush thermometers (HT1, HT.w, HTP.xw, TC.x). Temperature, humidity, battery, pressure, CO2 and particulates, plant moisture, conductivity and light, doors and motion. Yeelight Bluetooth remotes, dimmers and buttons fire events. Thermometers flashed with PVVX or ATC firmware send BTHome: use the BTHome plugin for those.

- Package id: `runewatt.ble-sensors`
- Domain: `ble_sensors`
- Needs the `runewatt:ble@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md))

## Setup

Nothing to do for sensors that send their readings in the clear: they show up when they're next heard. Newer Xiaomi devices (the LYWSD03MMC with stock firmware, for one) encrypt them with a bindkey that's set when the device is added to the Mi Home app. Add each such device under **Encrypted Xiaomi devices** (`encrypted_devices`): its Bluetooth address and its bindkey, 32 hex digits (24 for older devices: Yeelight remotes and dimmers), and a name if you like, to tell the entries apart. A device whose readings can't be opened says so in the log.

Versions before 0.2.0 took the bindkeys as text, a Bluetooth address, a space and the key on each line (`keys`). Settings saved that way still work, and the form shows that setting while it holds anything; a device in both uses the bindkey in the list. To move a device over, add it to the list and delete its line.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **MiBeacon**: service data for UUID 0xFE95. Objects read: temperature, humidity and both together, battery, illuminance, moisture, conductivity, light, door (open, closed, left open), motion (with illuminance, and "no motion for a while"), water leak, and the newer float temperature, humidity and battery objects. Version 4 and 5 encryption (AES-CCM with the bindkey) is opened, and the older version 2 and 3 encryption too (AES-CCM's counter mode with the 24-digit bindkey and `8d3d3c97` in its middle; no tag, so a wrong key shows only as objects that don't fit). A packet heard again with the same packet id is skipped.
- **buttons**: object 0x1001 fires `ble_sensors_button` with the device's `address` and `name`, the `button` and the `event` (`press`, `double_press`, `long_press`). The Yeelight remote (YLYK01YL) names its buttons `on`, `off`, `brightness`, `plus`, `m` and `minus`; the fan, ventilator and bathroom heater remotes theirs. The dimmer (YLKG07YL, YLKG08YL) sends `press` with `presses`, `long_press` with `seconds`, and `rotate_left`, `rotate_right`, `rotate_left_pressed` and `rotate_right_pressed` with `steps`. Remotes make no entities, and their silence isn't trouble.
- **Govee**: manufacturer data from company 0xEC88 (H5072, H5075: temperature and humidity packed into 24 bits; H5074: hundredths), 0x8801 (H5179) and 0x0001 with a name starting `GVH51` (H5101, H5102, H5177 and others like them).
- **Qingping**: service data for UUID 0xFDCD. Objects read: temperature and humidity, battery, door, pressure, motion and light, illuminance, PM2.5 and PM10, CO2, VOC index and noise. Devices it doesn't know by id are skipped. Qingping devices that send MiBeacon instead are read as Xiaomi ones.
- **Inkbird**: known by name (`sps`, `tps`, `ITH-...`, `IBS-P02B`). They put the readings in manufacturer data starting where the company id belongs, so the "company" changes with the temperature. Their barbecue thermometers (`iBBQ`, `xBBQ`) send up to six probes the same way, in tenths of a degree; a probe that isn't plugged in goes unavailable rather than keeping its last temperature.
- **ThermoBeacon**: known by name (`ThermoBeacon`) or the 0xFFF0 service it lists; manufacturer data whose company id is the device type, with the battery in millivolts (shown as a percentage) and temperature and humidity in sixteenths. The packets with the day's highs and lows are skipped.
- **SensorPush**: known by the services they list (`ef090000-...-0aa9` for the HT1, `...-0ab0` for the HT.w, HTP.xw and TC.x) or a `SensorPush` name. The HT1 packs Sensirion's raw temperature and humidity; the others pack temperature, humidity and (HTP.xw) pressure as the digits of one number, in steps of 0.0025 (pressure in pascals, shown in hPa).
- **entities**: keyed by Bluetooth address (`ble-a4c1381a2b3c-temperature`), named after the model and the address's last four digits. Battery is a diagnostic sensor. Thermometers go unavailable after an hour without a reading (configurable); door and motion sensors, which only send when something happens, don't.
- **contract**: `ble:scan:service:fe95`, `ble:scan:service:fdcd`, SensorPush's two services, `ble:scan:manufacturer:0xec88`, `ble:scan:manufacturer:0x8801`, and the names `GVH5`, `sps`, `tps`, `ITH-`, `IBS-P02B`, `iBBQ`, `xBBQ` and `ThermoBeacon` (`ble:scan:name:...`). It hears nothing else, and never connects to a device.
- **ESPHome proxies**: the [ESPHome](../esphome/README.md) plugin reads the same formats from what its Bluetooth proxies hear, with the decoders shared (`plugins/ble-formats`), for hosts without an adapter or sensors out of its range.
- **not yet**: ThermoBeacon's button, and buttons of the newer Xiaomi switches (K9B), which need their own button numbering.

## Testing

Unit tests of the decoders: `cargo test --target <host triple> -p ble-formats` in `plugins/`. Deterministic tests against fake advertisements: `cargo test -p runewatt-plugin-harness --test plugins ble_sensors::`
