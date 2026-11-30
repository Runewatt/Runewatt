# Modbus TCP

Solar inverters, batteries, meters, heat pumps and EV chargers over Modbus TCP, or over Modbus RTU through an RS-485 gateway. SunSpec inverters and meters (SMA, Fronius, SolarEdge and many more) are read by themselves: power, energy, voltages, currents, frequency, DC side, temperature and operating state, and the battery of a hybrid inverter (charge, voltage, charging or discharging). Anything else is described one register per line, as a sensor, binary sensor, switch or number.

- Package id: `dev.runewatt.examples.modbus`
- Domain: `modbus`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

1. Turn on Modbus TCP in the device (on many inverters it's off by default). On a Fronius, pick the "int + SF" SunSpec model type so its meter is read too.
2. Enter its address under **Device addresses**. Modbus has no discovery, so every device is typed in. All of them use the same **Port** (502 unless you change it).
   - A device with only an RS-485 port (Modbus RTU) is reached through an RS-485 to Ethernet or Wi-Fi adapter such as an Elfin EW11 or a Waveshare box. Set the adapter to pass frames through unchanged (transparent mode, not its own "Modbus TCP gateway" mode, which works as a device address instead) with the device's baud rate, and enter its address under **RTU-over-TCP gateways**, and its port under **Gateway port** (8899 on Elfin adapters, 4196 on Waveshare's). Register lines name the gateway as their address, with `/unit` for each device on the bus.
3. A SunSpec device needs nothing else. It's looked for at unit id 1; add more under **SunSpec unit ids** for inverters that answer on others: SMA inverters use 126, and several behind one gateway each have their own.
4. For anything else, add a line per register under **Registers**:

```
entity | name | address[/unit] | table register | options
```

| Part | Values |
|---|---|
| entity | `sensor`, `binary_sensor`, `switch` or `number` |
| name | What the entity is called |
| address | One of the device addresses, then `/unit` for a unit id other than 1 (devices behind a gateway) |
| table register | `holding`, `input`, `coil` or `discrete`, then the register number as the device's manual gives it, starting at 0 (`0x` for hex) |
| options | Any of the below, separated by spaces |

Options: a data type (`uint16`, the default, `int16`, `uint32`, `int32`, `uint64`, `int64`, `float32`, `float64`); `little` for devices that send the low word first; `scale=0.1`, `offset=-40` and `precision=1` to turn the raw number into the value shown; `unit=°C`, `class=temperature` and `state_class=measurement` for how it's shown and kept in history; for a switch on a holding register, `on=2 off=0` for the values written; for a number, `min=`, `max=` and `step=`.

```
sensor | Flow temperature | 192.168.1.60 | holding 100 | int16 scale=0.1 unit=°C class=temperature state_class=measurement
sensor | Energy | 192.168.1.60 | input 30 | uint32 little scale=0.001 unit=kWh class=energy state_class=total_increasing
binary_sensor | Defrosting | 192.168.1.60 | discrete 5
switch | Circulation pump | 192.168.1.60 | coil 1
switch | Heating | 192.168.1.60 | holding 200 | on=2 off=0
number | Setpoint | 192.168.1.60 | holding 300 | scale=0.5 min=10 max=30 unit=°C
sensor | Room temperature | 192.168.1.60/3 | input 7 | int16 scale=0.1 unit=°C
```

Manuals that number registers from 1, or as 40001 for holding register 0 and 30001 for input register 0, need the number changed to start from 0. A line the plugin can't read stops it with the line number and what's wrong.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: Modbus TCP: functions 3 and 4 (read holding and input registers), 1 and 2 (read coils and discrete inputs), 5 (write a coil), 6 and 16 (write one or several holding registers). One connection per address, kept open between polls (every 15 seconds) and opened again if the device closed it. A device's exception ("illegal data address", "no answer from the device behind the gateway", ...) is logged with the unit it came from. Three missed polls and that unit's entities show as unavailable; the others at the same address carry on.
- **batched reads**: register lines in the same table and unit that are 8 registers apart or closer are read with one request (up to 120 registers, the ones between included), which matters on slow RS-485 buses. A device that refuses such a range (some answer "illegal data address" when it covers a register they don't have) is noted in the log and has those registers read one at a time from then on.
- **RTU over TCP**: gateways get Modbus RTU frames (unit id, PDU, CRC-16 low byte first) with no header; an answer's length follows from its function code and its CRC is checked. With no transaction id to match answers by, an answer that's late, garbled or for another unit closes the connection, so it can't be taken for the next one. A device that isn't on the bus doesn't answer at all, so the log says "no answer from unit N" and suggests checking its unit id and the gateway's serial settings.
- **SunSpec**: the `SunS` marker is looked for at registers 40000, 0 and 50000, then the chain of models is read. Each common model (1) starts a device, named by its maker and model, so an inverter and the meter after it in the chain are separate devices. Inverter models 101–103 (with scale factors) and 111–113 (floating point), meter models 201–204, and basic storage (124: battery charge in percent, battery voltage, stored amp-hours, maximum charge power, minimum reserve, and a battery status of off, empty, discharging, charging, full, holding or testing), and battery banks (802, the battery base model: charge, health, voltage, current, power, capacity in kWh, cycle count, highest and lowest cell voltage, and the same battery status; current and power keep the sign the battery gives them) are read; others are skipped. Storage belongs to the inverter whose common model comes before it. Values the device marks as not implemented show as unknown.
- **entities**: SunSpec ones are keyed by maker and serial number (`fronius_34119102-103-power`), so they survive an address change. Register lines are keyed by address, unit, table and register (`192_168_1_60-1-holding-100`); the device is "Modbus 192.168.1.60" (with "unit 3" for other unit ids).
- **contract**: `lan:tcp:{config.hosts}:{config.port}` and `lan:tcp:{config.rtu_gateways}:{config.rtu_port}`.
- **not yet**: Modbus RTU over a serial port on the Runewatt machine itself, the battery models beyond 802 (lithium-ion string and module details, 803 to 805), writing SunSpec controls (power limits, charge and discharge rates), bundled register maps for popular devices.
- **reference**: Modbus Organization, "Modbus Application Protocol Specification V1.1b3" and "Modbus Messaging on TCP/IP Implementation Guide V1.0b"; SunSpec Alliance, "SunSpec Information Model Specification".

## Testing

Unit tests: `cargo test --target <host triple> -p modbus` in `plugins/`. Deterministic tests against a fake Modbus TCP server and RTU gateway: `cargo test -p runewatt-plugin-harness --test plugins modbus::`
