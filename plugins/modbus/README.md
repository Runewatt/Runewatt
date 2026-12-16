# Modbus TCP

Solar inverters, batteries, meters, heat pumps and EV chargers over Modbus TCP, or over Modbus RTU through an RS-485 gateway. SunSpec inverters and meters (SMA, Fronius, SolarEdge and many more) are read by themselves: power, energy, voltages, currents, frequency, DC side, temperature and operating state, and the battery of a hybrid inverter (charge, voltage, charging or discharging). Anything else is described register by register, as a sensor, binary sensor, switch or number.

- Package id: `runewatt.modbus`
- Domain: `modbus`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

1. Turn on Modbus TCP in the device (on many inverters it's off by default). On a Fronius, pick the "int + SF" SunSpec model type so its meter is read too.
2. Enter its address under **Device addresses**. Modbus has no discovery, so every device is typed in. All of them use the same **Port** (502 unless you change it).
   - A device with only an RS-485 port (Modbus RTU) is reached through an RS-485 to Ethernet or Wi-Fi adapter such as an Elfin EW11 or a Waveshare box. Set the adapter to pass frames through unchanged (transparent mode, not its own "Modbus TCP gateway" mode, which works as a device address instead) with the device's baud rate, and enter its address under **RTU-over-TCP gateways**, and its port under **Gateway port** (8899 on Elfin adapters, 4196 on Waveshare's). Registers name the gateway as their device address, with each device's own unit id.
3. A SunSpec device needs nothing else. It's looked for at unit id 1; add more under **SunSpec unit ids** for inverters that answer on others: SMA inverters use 126, and several behind one gateway each have their own.
4. For anything else, add an entry per register under **Registers**:

| Field | Used by | What it is |
|---|---|---|
| Entity type | all | Sensor, binary sensor, switch or number |
| Name | all | What the entity is called |
| Device address | all | One of the device addresses or RTU-over-TCP gateways |
| Unit id | all | 1 (the default) for most; each device behind a gateway has its own |
| Table | all | Holding register (the default), input register, coil or discrete input |
| Register | all | The register number as the device's manual gives it, starting at 0 |
| Data type | registers | `uint16` (the default), `int16`, `uint32`, `int32`, `uint64`, `int64`, `float32` or `float64` |
| Low word first | registers | For devices that send 32 and 64-bit values with the least significant word first |
| Scale, Offset | registers | The raw number is multiplied by the scale (1 by default, 0.1 for tenths), then the offset is added |
| Decimals | sensors, numbers | Decimals shown; empty shows none for a whole scale and up to 3 otherwise |
| Unit | sensors, numbers | Like `°C`, `kWh` or `W` |
| Class | sensors, numbers, binary sensors | What it measures, or what on means |
| State class | sensors | Measurement, total, or total only increasing (meters), for history and statistics |
| On value, Off value | switches on registers | The values written for on (1) and off (0); the register reads as on when it holds the on value |
| Minimum, Maximum, Step | numbers | Limits for setting it; the step is the scale when left empty |

Fields an entity type or table doesn't use are ignored. Coils and discrete inputs are on or off: they make binary sensors and switches (discrete inputs only binary sensors). Switches and numbers need something writable: a holding register or a coil. For example, a heat pump:

| Entity type | Name | Table | Register | Other fields |
|---|---|---|---|---|
| Sensor | Flow temperature | holding | 100 | `int16`, scale 0.1, unit °C, class temperature, state class measurement |
| Sensor | Energy | input | 30 | `uint32`, low word first, scale 0.001, unit kWh, class energy, state class total, only increasing |
| Binary sensor | Defrosting | discrete | 5 | |
| Switch | Circulation pump | coil | 1 | |
| Switch | Heating | holding | 200 | on value 2, off value 0 |
| Number | Setpoint | holding | 300 | scale 0.5, minimum 10, maximum 30, unit °C |
| Sensor | Room temperature | input | 7 | unit id 3, `int16`, scale 0.1, unit °C |

Manuals that number registers from 1, or as 40001 for holding register 0 and 30001 for input register 0, need the number changed to start from 0. A register the plugin can't use stops it with the register's number and name, and what's wrong.

### Settings from 0.1

Version 0.1 took each register as one line of text, which still works: the lines under **Registers, one per line (older setting)** (shown only while there are some) are read along with the entries, and keep their entity ids. To move one to the list, add an entry with the same entity type, address, unit id, table and register; the line is then passed over (and noted in the log), so it can be deleted at leisure.

```
entity | name | address[/unit] | table register | options
```

The table and register are written together (`holding 100`, `0x` for hex), and the options, separated by spaces, are the fields above: a data type, `little` (low word first), `scale=`, `offset=`, `precision=`, `unit=`, `class=`, `state_class=`, `on=`, `off=`, `min=`, `max=` and `step=`.

```
sensor | Flow temperature | 192.168.1.60 | holding 100 | int16 scale=0.1 unit=°C class=temperature state_class=measurement
switch | Heating | 192.168.1.60 | holding 200 | on=2 off=0
sensor | Room temperature | 192.168.1.60/3 | input 7 | int16 scale=0.1 unit=°C
```

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: Modbus TCP: functions 3 and 4 (read holding and input registers), 1 and 2 (read coils and discrete inputs), 5 (write a coil), 6 and 16 (write one or several holding registers). One connection per address, kept open between polls (every 15 seconds) and opened again if the device closed it. A device's exception ("illegal data address", "no answer from the device behind the gateway", ...) is logged with the unit it came from. Three missed polls and that unit's entities show as unavailable; the others at the same address carry on.
- **batched reads**: registers in the same table and unit that are 8 registers apart or closer are read with one request (up to 120 registers, the ones between included), which matters on slow RS-485 buses. A device that refuses such a range (some answer "illegal data address" when it covers a register they don't have) is noted in the log and has those registers read one at a time from then on.
- **RTU over TCP**: gateways get Modbus RTU frames (unit id, PDU, CRC-16 low byte first) with no header; an answer's length follows from its function code and its CRC is checked. With no transaction id to match answers by, an answer that's late, garbled or for another unit closes the connection, so it can't be taken for the next one. A device that isn't on the bus doesn't answer at all, so the log says "no answer from unit N" and suggests checking its unit id and the gateway's serial settings.
- **SunSpec**: the `SunS` marker is looked for at registers 40000, 0 and 50000, then the chain of models is read. Each common model (1) starts a device, named by its maker and model, so an inverter and the meter after it in the chain are separate devices. Inverter models 101–103 (with scale factors) and 111–113 (floating point), meter models 201–204, and basic storage (124: battery charge in percent, battery voltage, stored amp-hours, maximum charge power, minimum reserve, and a battery status of off, empty, discharging, charging, full, holding or testing), and battery banks (802, the battery base model: charge, health, voltage, current, power, capacity in kWh, cycle count, highest and lowest cell voltage, and the same battery status; current and power keep the sign the battery gives them) are read; others are skipped. Storage belongs to the inverter whose common model comes before it. Values the device marks as not implemented show as unknown.
- **entities**: SunSpec ones are keyed by maker and serial number (`fronius_34119102-103-power`), so they survive an address change. Mapped registers are keyed by address, unit, table and register (from entries and 0.1 lines alike) (`192_168_1_60-1-holding-100`); the device is "Modbus 192.168.1.60" (with "unit 3" for other unit ids).
- **contract**: `lan:tcp:{config.hosts}:{config.port}` and `lan:tcp:{config.rtu_gateways}:{config.rtu_port}`.
- **not yet**: Modbus RTU over a serial port on the Runewatt machine itself, the battery models beyond 802 (lithium-ion string and module details, 803 to 805), writing SunSpec controls (power limits, charge and discharge rates), bundled register maps for popular devices.
- **reference**: Modbus Organization, "Modbus Application Protocol Specification V1.1b3" and "Modbus Messaging on TCP/IP Implementation Guide V1.0b"; SunSpec Alliance, "SunSpec Information Model Specification".

## Testing

Unit tests: `cargo test --target <host triple> -p modbus` in `plugins/`. Deterministic tests against a fake Modbus TCP server and RTU gateway: `cargo test -p runewatt-plugin-harness --test plugins modbus::`
