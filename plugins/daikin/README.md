# Daikin

Daikin air conditioners and heat pumps with a Daikin Wi-Fi adapter that has the local HTTP API (BRP069A and BRP069B adapters, and units with one built in): on and off, mode, target temperature, fan speed and swing, the room and outdoor temperatures, and today's energy use.

- Package id: `dev.runewatt.examples.daikin`
- Domain: `daikin` (service `daikin.discover`)
- Needs the `runewatt:lan@0.1.0` and `runewatt:udp@0.1.0` extensions (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Written from the adapter's local API as others have documented it; not tried with a real unit yet.
- **finding units**: Daikin's own discovery broadcast (UDP 30050, answered on port 30000) at start and every 10 minutes, plus any addresses typed in `hosts`. A unit that doesn't answer is tried again every minute.
- **changes**: each change sends the whole state back (`set_control_info` refuses anything less). Switching mode uses the target that mode last had, like the remote does.
- **entities** (per unit, keyed by its MAC):
  - `climate`: off, heat_cool, cool, heat, dry, fan_only; target temperature in 0.5° steps (10–32 °C); fan auto, quiet and 1–5; swing off, vertical, horizontal and both (as the model allows); heating, cooling or idle from the compressor.
  - `sensor`: inside and outside temperature, humidity (units that measure it), energy today (kWh, heating plus cooling), compressor frequency (diagnostic).
- **unavailable**: after three polls in a row the unit doesn't answer.
- **contract**: `lan:udp-broadcast:30050`, `lan:udp-bind:30000`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **settings**: `hosts`, `discover` (on), `poll_seconds` (30).
- **not covered**: units on Daikin's cloud-only adapters (Onecta app, BRP069C), BRP072C adapters that need a key over HTTPS, and Airbase ducted units.

## Testing

Deterministic tests against a fake adapter: `cargo test -p runewatt-plugin-harness --test plugins daikin::`
