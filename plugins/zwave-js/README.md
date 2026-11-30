# Z-Wave (via Z-Wave JS)

Z-Wave devices through Z-Wave JS Server (built into Z-Wave JS UI and the Home Assistant add-on): switches, dimmers, shades, locks, garage doors, thermostats, sensors, meters and scene controllers, with S2 inclusion.

- Package id: `dev.runewatt.examples.zwave_js`
- Domain: `zwave_js_server` (was `zwave_js` in the prototype; `zwave_js` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype
- **protocol**: zwave-js-server WebSocket API: version banner, initialize (schema up to 44; falls back to set_api_schema), start_listening, node value events, node.set_value, controller inclusion/exclusion with server-side S2 callbacks (grant security classes, validate dsk and enter pin)
- **command_classes**: Binary Switch 37, Multilevel Switch 38 (dimmer, or shade for motor-control devices), Binary Sensor 48, Multilevel Sensor 49, Meter 50, Thermostat Mode 64 + Operating State 66 + Setpoint 67, Central Scene 91 (events), Door Lock 98, Barrier Operator 102 (garage doors), Notification 113 (motion, door, leak, smoke; other states as text), Battery 128
- **events**: zwave_js_central_scene (scene controller buttons), zwave_js_notification, zwave_js_inclusion (stages, including pin_needed)
- **deploy**: Z-Wave JS UI (enable 'WS Server' in its settings, port 3000) or the standalone zwave-js-server, with the USB stick (Zooz ZST39, Aeotec Z-Stick 7) or a network controller
- **reference**: github.com/zwave-js/zwave-js-server (README: API, events); zwave-js.github.io/node-zwave-js (Command Classes, S2)

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins zwave_js::`
