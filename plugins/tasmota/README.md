# Tasmota

Plugs, switches, bulbs, shutters and energy monitors running Tasmota, or firmware that speaks its MQTT and discovery the same way (OpenBeken), over MQTT with Tasmota's own discovery. Runewatt's built-in broker is used by default, so the only setup is on the device. Devices that don't use MQTT can be listed by address and are read over their web API instead.

- Package id: `dev.runewatt.examples.tasmota`
- Domain: `tasmota_devices`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Runewatt can do this for you: Plugins › Browse lists the Tasmota devices it finds (it asks the
machines it already talks to, and every address on your network when you press **Look again**),
each with **Open its page** and **Use Runewatt's broker**, which sets the four MQTT settings
below over the device's web API. By hand instead:

On each Tasmota device, in its web page (Configuration › Configure MQTT) or its console:

1. Set **Host** to the address of the machine running Runewatt and **Port** to `1883` (console: `MqttHost 192.168.1.10` and `MqttPort 1883`).
2. Set **User** and **Password** to the ones in Settings › Local network › MQTT broker, if the broker asks for a login (console: `MqttUser` and `MqttPassword`).
3. Leave Tasmota's own discovery on: `SetOption19 0`, which is the default. (`SetOption19 1` switches to the other discovery convention, which the MQTT plugin reads instead.)

The device restarts, connects, and appears with its relays, lights, shutters and sensors.

On OpenBeken, under Config › MQTT set the host, port, user and password the same way, then turn on the Tasmota-compatible options it offers (Tasmota-style discovery and topics, under Config › General/Flags in recent builds) so it publishes `tasmota/discovery/<MAC>/config` and answers `cmnd/<topic>/...` like Tasmota. Builds without those options aren't found.

To use another broker, set `broker` to its address (and `tls` for port 8883, `username` and `password` if it asks). To read a device without MQTT, add its address to `hosts`, and its web password to `web_password` if it has one (user `admin`); it's polled every `poll_seconds` (10 by default). Set `broker` to an empty string to use only the addresses.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: MQTT 3.1.1, as the MQTT plugin (QoS 0 out, QoS 0/1 in). Subscribes to `tasmota/discovery/+/config` (what a device is: `mac`, `dn`, `fn`, `t`, `ft`, `tp`, `rl`, `lt_st`, `lk`, `so`, `sho`, `onln`/`ofln`, `state`) and `tasmota/discovery/+/sensors` (its readings, `sn`). Each device's topics are built from its full topic `ft` with `%prefix%` (from `tp`: `cmnd`, `stat`, `tele`), `%topic%` (`t`), `%hostname%` and `%id%` (the last six digits of the MAC) filled in; the plugin follows `stat/<topic>/RESULT`, `stat/<topic>/POWER<n>`, `stat/<topic>/STATUS10`, `tele/<topic>/STATE`, `tele/<topic>/SENSOR` and `tele/<topic>/LWT`. At startup, and when a device comes back online, it asks with `STATE` and `STATUS 10`. Commands: `POWER<n> ON/OFF/TOGGLE`, `Dimmer`, `CT`, `HSBColor`, `Color`, `ShutterOpen<n>`, `ShutterClose<n>`, `ShutterStop<n>` and `ShutterPosition<n>`. An empty retained config removes the device.
- **HTTP**: for addresses in `hosts`, `GET /cm?cmnd=Status%200` for what the device is and its state, polled, and `GET /cm?cmnd=Power1%20On` and the like for commands. Three missed polls and its entities show as unavailable. A device already found over MQTT is left to MQTT.
- **entities**: keyed by MAC (`A4CF12B3C4D5_relay_1`). A `switch` per relay, a `light` per light relay with the color modes its light type (`lt_st`) gives: on/off, brightness, color temperature, color (`hs`), or color temperature and color for RGBCW; RGB and white channels that aren't linked (`lk` 0) as two lights, and `SetOption68` channels as dimmable lights each. A `cover` per shutter (pairs of shutter relays), with position, stop and inverted shutters. Sensors for energy monitoring (power, energy total, today and yesterday, voltage, current, power factor, apparent and reactive power, frequency, per channel on multi-channel meters) and temperature, humidity, dew point, pressure, illuminance, CO2, TVOC, particulates and distance, with units (`TempUnit`, `PressureUnit`) and device classes. The LWT makes everything unavailable when a device drops off. Names come from the device's friendly names, or its device name.
- **contract**: `lan:tcp:{config.broker}:1883`, `lan:tcp:{config.broker}:8883`, `lan:http:{config.hosts}`, and an MQTT discovery entry for `tasmota/discovery/+/config`.
- **not yet**: buttons and switch inputs as binary sensors or events, shutters and color temperature ranges over HTTP, fans (`if`), battery and deep sleep devices.
- **reference**: tasmota.github.io/docs (MQTT, Commands, Lights, Blinds and Shutters, Power Monitoring), and Tasmota's `xdrv_12_discovery.ino` for the discovery message.

## Testing

Unit tests: `cargo test --target <host triple> -p tasmota` in `plugins/`. Deterministic tests against a fake broker and a fake device: `cargo test -p runewatt-plugin-harness --test plugins tasmota::`
