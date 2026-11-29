# Shelly

Shelly Gen2 and later devices (Plus, Pro, Mini, Gen3, Gen4) over their local RPC, with no MQTT setup: relays, shutters with their position, dimmers, switch inputs, power and energy meters, and temperature, humidity, illuminance and battery sensors. Finds devices on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.shelly`
- Domain: `shelly_devices` (service `shelly_devices.discover` looks for new devices)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Nothing to do for devices without a password. If you turned one on (Settings › Authentication in the device's web page), enter it in the plugin's settings; one password is used for every device. A device with a password the plugin doesn't have says so in the log.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: `GET /shelly` for what the device is (never needs the password), then JSON-RPC posted to `/rpc`: `Shelly.GetConfig` for channel names, `Shelly.GetStatus` polled every 10 seconds, and `Switch.Set`, `Switch.Toggle`, `Cover.Open`, `Cover.Close`, `Cover.Stop`, `Cover.GoToPosition`, `Light.Set` and `Light.Toggle`. With a password on, requests are signed with HTTP digest authentication (SHA-256, user `admin`). Three missed polls and the device's entities show as unavailable. Found by mDNS every 10 minutes (`_shelly._tcp`, which only Gen2 and later announce).
- **entities**: keyed by device id (`shellyplus1pm-a8032ab12345`), so a device that gets a new address keeps them. A `switch` per relay, a `cover` per shutter (position once it's calibrated), a `light` per dimmer channel, a `binary_sensor` per input set to switch mode, and sensors for power, energy (kWh), voltage and current (relays, shutters, dimmers, PM Mini, Pro EM and 3EM) and temperature, humidity, illuminance and battery (H&T and other sensors). Channels use the names set on the device, or the device's name, numbered when there are several. A device with no name of its own and one named channel goes by that channel's name.
- **contract**: `lan:discover:mdns:_shelly._tcp.local.`, `lan:http:{discovered}` and `lan:http:{config.hosts}`.
- **not yet**: button presses as events (inputs in button mode; they need the device's WebSocket notifications), RGB and RGBW channels, first-generation devices (use MQTT for them), BLU devices through a gateway. Battery sensors like the H&T sleep most of the time, so they're only read when they're awake.
- **reference**: Shelly, "Gen2+ Device API" (shelly-api-docs.shelly.cloud)

## Testing

Unit tests: `cargo test --target <host triple> -p shelly` in `plugins/`. Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test shelly`
