# SwitchBot

SwitchBot devices over Bluetooth, through this machine's own adapter and without a SwitchBot hub: Bots, Curtains, Meters (and Meter Plus), Contact Sensors and Motion Sensors.

- Package id: `dev.runewatt.examples.switchbot`
- Domain: `switchbot`
- Needs the `runewatt:ble@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#bluetooth-runewattble)), so a Linux host with BlueZ and an adapter. In Docker, share `/run/dbus` ([docs/docker.md](../../docs/docker.md#bluetooth)).

## Setting up

Nothing to set up: each device shows up the first time it's heard. A Bot in switch mode (set in the SwitchBot app) is a switch; in press mode it's a button. Curtains are covers (100 is open). Remove a Bot's password in the SwitchBot app, or it won't take commands.

## Notes

- **status**: functional prototype. Not tried with real devices or a real adapter yet, only against fakes.
- **protocol**: every device advertises its state in service data for UUID 0xFD3D (0x0D00 on older firmware), byte 0 being the model letter: `H` Bot, `c` Curtain, `T`/`i` Meter, `d` Contact Sensor, `s` Motion Sensor. Commands go to Bots and Curtains over GATT: a write to characteristic `cba20002-224d-11e6-9fb8-0002a5d5c51b`, answered by a notification on `cba20003-…` that starts with 1 when it worked. Each command opens a connection and closes it after.
- **contract**: `ble:scan:service:fd3d` and `ble:scan:service:0d00` to hear SwitchBot devices only, `ble:connect:{discovered}` to send commands to the ones it heard.
- **not yet**: Bots with a password, encrypted devices (locks, Meter Pro, plugs, the newer models that use manufacturer data), Curtain 3 and Blind Tilt specifics, light levels.

## Testing

Unit tests for the decoder: `cargo test -p switchbot --target x86_64-unknown-linux-gnu` in `plugins/` (your host's target). Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins switchbot::`
