# SolarEdge

SolarEdge inverters, their meters and their batteries through Modbus TCP on the local network: what the panels make, what goes to and comes from the grid, what the home uses, the batteries' charge and power, and energy totals for the Energy page. No cloud account.

- Package id: `runewatt.solaredge`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))
- Shares its Modbus and SunSpec code with the Modbus plugin ([`modbus-protocol`](../modbus-protocol)).

## Notes

- **status**: functional prototype. Tested only against a fake inverter, not a real one yet. The signs of meter and battery power follow SolarEdge's documents and open source clients; they haven't been checked against a real system.
- **models**: SolarEdge single- and three-phase inverters with SetApp or a display (HD-Wave, StorEdge, Energy Hub), with up to three SolarEdge meters and two batteries (SolarEdge Home Battery, LG and others on a StorEdge inverter).
- **turn on Modbus TCP**: in SetApp, Commissioning › Site Communication › Modbus TCP, or on the inverter's display. The port is 1502 on newer inverters and 502 on some older ones. The inverter takes one Modbus TCP connection at a time, so another program reading it at the same time keeps Runewatt out.
- **address**: the inverter's address, like `192.168.1.60`. Routers often list it with a name starting with SE or SolarEdge, and Runewatt suggests it from the router's device list.
- **entities** (only the ones your system has):
  - `sensor` Solar power, Grid power (positive while drawing from the grid, negative while sending to it), Home power, Battery power (positive while discharging), Battery (%), Energy in the batteries, Inverter power, DC power, Inverter temperature and Inverter state.
  - `sensor` per extra meter (production, consumption): power and its two energy totals.
  - `sensor` per battery: charge, power, health, temperature and state.
  - `sensor` the kWh totals Solar energy, Inverter energy, Energy from the grid, Energy to the grid, Home energy, Energy into the batteries and Energy from the batteries. The grid totals need a SolarEdge meter at the grid connection. Pick them under Energy › Choose meters.
  - `sensor` Connection (diagnostic).
- **solar energy with a battery**: the inverter's own lifetime counter includes battery discharge on a StorEdge system, so with a battery Solar energy is counted by Runewatt from the solar power, saved across restarts. Without a battery it is the inverter's counter.
- **services**: `solaredge.test_connection`.
- **unavailable**: after three polls in a row the inverter doesn't answer.
- **contract**: `lan:tcp:{config.host}:{config.port}`.
- **settings**: `host`, `port` (1502), `unit` (Modbus device ID, 1), `poll_seconds` (10).
- **not yet**: leader and follower inverters (only the inverter at the address and device ID is read), controlling batteries or export limits, the SolarEdge cloud monitoring API (it only updates every 15 minutes and needs an API key, so it was left out).

## Protocol references

- SolarEdge, *SunSpec Implementation Technical Note* (Modbus TCP registers, common, inverter and meter models).
- SolarEdge, *StorEdge register map* for the battery block at 0xE100 and 0xE200.
- SunSpec Alliance, *SunSpec Information Model Specification* (models 1, 101–103, 201–204).
- [solaredge_modbus](https://github.com/nmakel/solaredge_modbus), an open source Python client, for battery register details.

## Testing

Deterministic tests against a fake inverter with a grid meter, a production meter and a battery, covering a closed Modbus port, a wrong device ID and an inverter that stops answering: `cargo test -p runewatt-plugin-harness --test plugins solaredge::`
