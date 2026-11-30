# Matter (via the Open Home Foundation Matter Server)

Matter devices over Wi-Fi, Ethernet and Thread, through the open-source Open Home Foundation Matter Server (matter.js; the same WebSocket API as the older python-matter-server): lights, plugs, switches, locks, blinds, thermostats and sensors, including Matter bridges (Hue, Aqara, SwitchBot, IKEA DIRIGERA ...).

- Package id: `dev.runewatt.examples.matter`
- Domain: `matter_server` (was `matter` in the prototype; `matter` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype
- **protocol**: OHF Matter Server WebSocket API (schema 9+; matterjs-server is a drop-in replacement for python-matter-server, which was archived in June 2026): start_listening, attribute_updated / node_added / node_updated / node_removed / node_event, device_command, write_attribute, commission_with_code, remove_node, set_wifi_credentials, set_thread_dataset
- **clusters**: OnOff 0x6, LevelControl 0x8, ColorControl 0x300 (color temperature), DoorLock 0x101 (timed invokes), WindowCovering 0x102, Thermostat 0x201, TemperatureMeasurement 0x402, RelativeHumidity 0x405, OccupancySensing 0x406, BooleanState 0x45 (contact/leak), IlluminanceMeasurement 0x400, PowerSource 0x2F (battery), BridgedDeviceBasicInformation 0x39
- **deploy**: run the Matter Server (github.com/matter-js/matterjs-server) with host networking: Matter needs IPv6 link-local and mDNS on the LAN. Its WebSocket has no authentication and listens on all interfaces by default, so bind it (--listen-address) to an address only Runewatt can reach. Thread devices also need a Thread border router (Apple TV/HomePod, Nest Hub, or an OpenThread Border Router).
- **multi-admin**: a device already in Apple Home / Google Home can join this fabric too: open pairing mode in that app to get a fresh code, then matter.commission
- **reference**: github.com/matter-js/matterjs-server; github.com/matter-js/python-matter-server (archived); Matter 1.4/1.5 Application Cluster Specification

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins matter::`
