# Shelly

Shelly Gen2 and later devices (Plus, Pro, Mini, Gen3, Gen4) over their local RPC, with no MQTT setup: relays, shutters with their position, dimmers, switch inputs, power and energy meters, and temperature, humidity, illuminance and battery sensors. Changes show as they happen, and button presses come as events. Finds devices on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.shelly`
- Domain: `shelly_devices` (service `shelly_devices.discover` looks for new devices)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Nothing to do for devices without a password. If you turned one on (Settings › Authentication in the device's web page), enter it in the plugin's settings; one password is used for every device. A device with a password the plugin doesn't have says so in the log.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: `GET /shelly` for what the device is (never needs the password), then JSON-RPC posted to `/rpc`: `Shelly.GetConfig` for channel names, `Shelly.GetStatus` polled every 10 seconds, and `Switch.Set`, `Switch.Toggle`, `Cover.Open`, `Cover.Close`, `Cover.Stop`, `Cover.GoToPosition`, `Light.Set` and `Light.Toggle`. With a password on, requests are signed with HTTP digest authentication (SHA-256, user `admin`). Three missed polls and the device's entities show as unavailable. Alongside, a WebSocket on `/rpc` (port 80): after a first call with a `src` of its own, the device sends `NotifyStatus` (only what changed, laid over the last full status), `NotifyFullStatus` and `NotifyEvent`. With a password on, the device refuses that first call with a digest challenge in the error's message, and the next carries an `auth` object (the same sums over `dummy_method:dummy_uri`). A socket that closes is opened again after 10 seconds; one that can't be opened is tried again every minute, and polling carries on meanwhile. Found by mDNS every 10 minutes (`_shelly._tcp`, which only Gen2 and later announce).
- **entities**: keyed by device id (`shellyplus1pm-a8032ab12345`), so a device that gets a new address keeps them. A `switch` per relay, a `cover` per shutter (position once it's calibrated), a `light` per dimmer channel, a `binary_sensor` per input set to switch mode, and sensors for power, energy (kWh), voltage and current (relays, shutters, dimmers, PM Mini, Pro EM and 3EM) and temperature, humidity, illuminance and battery (H&T and other sensors). Channels use the names set on the device, or the device's name, numbered when there are several. A device with no name of its own and one named channel goes by that channel's name.
- **button presses**: inputs in button mode fire `shelly_devices_click` with `device_id`, `device`, `input` (its name), `channel` (from 1) and `click_type`: `single`, `double`, `triple`, `long`, `down` or `up`. An automation can trigger on it:

  ```yaml
  trigger:
    - platform: event
      event_type: shelly_devices_click
      event_data: { device_id: shellyplus2pm-a8032ab12345, channel: 1, click_type: double }
  ```
- **contract**: `lan:discover:mdns:_shelly._tcp.local.`, `lan:http:{discovered}`, `lan:http:{config.hosts}`, and `lan:tcp:{discovered}:80` and `lan:tcp:{config.hosts}:80` for the WebSocket.
- **not yet**: `event` entities for buttons, RGB and RGBW channels, first-generation devices (use MQTT for them), BLU devices through a gateway. Battery sensors like the H&T sleep most of the time, so they're only read when they're awake.
- **reference**: Shelly, "Gen2+ Device API" (shelly-api-docs.shelly.cloud)

## Testing

Unit tests: `cargo test --target <host triple> -p shelly` in `plugins/`. Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins shelly::`
