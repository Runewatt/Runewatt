# BACnet

Building controllers over BACnet/IP: thermostats, VAV boxes, air handlers, chillers, boilers, lighting panels and meters. Devices are found on the network by themselves, MS/TP devices behind a BACnet router too, or at the addresses you enter. Their inputs become sensors and their outputs become controls.

- Package id: `dev.runewatt.examples.bacnet`
- Domain: `bacnet` (service `bacnet.discover` looks for new devices)
- Needs the `runewatt:udp@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))

## Setup

Nothing, on most networks: devices answer the plugin's search. Enter addresses under **Device addresses** for devices on another subnet (BACnet broadcasts don't cross routers unless a BBMD forwards them), and turn off **Find devices on the network** to use only those.

| Setting | What it does |
|---|---|
| **Show values as controls** | Analog, binary and multi-state *values* (often set points, modes and schedules' overrides) become numbers, switches and selects instead of sensors. Off by default, since many are read-only; a write the device refuses fails with its reason. |
| **Write priority** | The priority outputs are written at, 1 (highest) to 16; 8 (manual operator) by default. A command at a higher priority, such as life safety or the building's own program, still wins. |
| **Ask devices to push changes** | On by default: each object is subscribed to (COV), so a change shows within a second instead of at the next poll. Devices that can't are polled. |
| **Most objects per device** | 200 by default; a device with more says so in the log. |
| **poll_seconds** | 30 by default. |

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **objects**: analog inputs become sensors with the unit and device class their engineering units give (°C, °F, %, kW, kWh, Pa, ppm, L/s, m³/h ...); analog outputs become numbers (written as REAL, between the object's minimum and maximum present values when it has them); binary inputs become binary sensors and binary outputs switches; multi-state inputs become enum sensors named by their state texts, and multi-state outputs selects. Values follow the inputs unless **Show values as controls** is on. Entities are named after the device and the object (`AHU-1 Supply air temperature`) and keyed by device instance, object type and instance (`1001-analog-input-1`), so they survive an address change.
- **protocol**: BACnet/IP on UDP 47808: a Who-Is broadcast to every network (I-Am answers, from routers for the MS/TP devices behind them, which are then addressed through the router with their network and MAC), ReadProperty for the device's name, vendor, model, firmware and object list (whole, or one entry at a time when a device can't send it in one answer) and each object's name, units and state texts, ReadPropertyMultiple for present values, 20 objects to a request (one at a time with ReadProperty for devices that refuse it), WriteProperty with a priority, and SubscribeCOV for unconfirmed change notifications (for 10 minutes, renewed every 5; notifications arriving while the plugin waits for an answer are kept for after it). Addresses typed in are asked for their own device object (instance 4194303). The plugin listens on port 47808, since devices may broadcast their answer there; if another program has it, devices that answer to the sender are still found.
- **availability**: a device that stops answering for three polls has its entities shown as unavailable; one that answers with an error for one object leaves that object unknown.
- **contract**: `lan:udp-bind:47808`, `lan:udp-broadcast:47808`, `lan:udp:{discovered}:47808` and `lan:udp:{config.hosts}:47808`.
- **availability with COV**: polling goes on alongside the subscriptions, so a device that goes quiet is still noticed.
- **not yet**: COV for single properties or with an increment of its own, segmented answers, registering with a BBMD as a foreign device, BACnet Secure Connect, schedules, trends and alarms.
- **reference**: ASHRAE 135 (BACnet), clauses 20 and 21 and Annex J; the open-source bacnet-stack project's enumerations.

## Testing

Unit tests: `cargo test --target <host triple> -p bacnet` in `plugins/`. Deterministic tests against fake devices (one behind a router): `cargo test -p runewatt-plugin-harness --test plugins bacnet::`
