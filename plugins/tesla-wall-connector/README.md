# Tesla Wall Connector

Tesla Wall Connector (Gen 3) over its local API: whether a car is plugged in and charging, power, current, the session's energy and the lifetime total for the Energy page, grid voltage and frequency, and the handle's temperature.

- Package id: `dev.runewatt.examples.tesla-wall-connector`
- Domain: `tesla_wall_connector`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real charger yet.
- **API**: plain HTTP with no sign-in: `/api/1/version` (serial number, part number, firmware), `/api/1/vitals` (live state, read every poll) and `/api/1/lifetime` (totals, read every sixth poll). Some firmware writes `nan` for a number it doesn't have; that reads as empty.
- **entities**: Status (`sensor`, enum: not_connected, connected, charging, charging_finished, and so on), Vehicle connected and Charging (`binary_sensor`), Power (W, from each phase's current and voltage), Current (A), Session energy and Energy (kWh, `total_increasing`, so they can be picked on the Energy page), Grid voltage, Grid frequency and Handle temperature.
- **reads only**: the Wall Connector's local API can't start or stop a charge or change the current; that goes through the car.
- **unavailable**: after three polls in a row the charger doesn't answer.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `poll_seconds` (10).

## Testing

Deterministic tests against a fake charger: `cargo test -p runewatt-plugin-harness --test plugins tesla_wall_connector::`
