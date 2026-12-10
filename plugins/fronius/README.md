# Fronius

Fronius solar inverters through their local Solar API: what the panels make, what the home uses, what goes to and comes from the grid, the battery's charge, and energy totals for the Energy page. No cloud account.

- Package id: `dev.runewatt.examples.fronius`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real inverter yet.
- **models**: Gen24 (Primo and Symo Gen24, Tauro), and Symo, Primo, Galvo and Eco with a Datamanager card.
- **address**: the inverter's or Datamanager's address, like `192.168.1.40`. Turn the Solar API on first: Communication › Solar API in its web page.
- **entities** (only the ones your system has):
  - `sensor` Solar power, Grid power (positive while drawing from the grid, negative while sending to it), Home power, Battery power (positive while discharging) and Battery (%).
  - `sensor` Solar used at home and Self-sufficiency (%).
  - `sensor` Solar today, and the kWh totals Solar energy, Energy from the grid and Energy to the grid. The grid totals need a Fronius Smart Meter at the grid connection. Pick them under Energy › Choose meters.
- **unavailable**: after four polls in a row the inverter doesn't answer (some Datamanagers sleep at night).
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `poll_seconds` (10).
- **not yet**: finding inverters by themselves, per-phase readings, Ohmpilot.

## Testing

Deterministic tests against a fake inverter: `cargo test -p runewatt-plugin-harness --test plugins fronius::`
