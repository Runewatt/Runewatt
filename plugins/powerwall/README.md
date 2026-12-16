# Tesla Powerwall

Tesla Powerwall 2 and Powerwall+ systems through the Tesla Backup Gateway's local API: the Powerwalls' charge, solar, grid, home and battery power, whether the grid is up, the backup reserve and operating mode, and energy totals for the Energy page. No Tesla account or cloud.

- Package id: `runewatt.powerwall`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Tested only against a fake gateway, not a real one yet.
- **models**: Powerwall 2 and Powerwall+ with a Backup Gateway 2. **Powerwall 3 has no local API on the home network**, so it can't be read by this plugin; the status says so when the gateway answers 404. Tesla's cloud Fleet API isn't used.
- **address**: the gateway's address, like `192.168.1.40`. Your router lists it, often with a name starting with TEG or 1232100. The gateway answers over HTTPS with a self-signed certificate, trusted the first time and pinned after that.
- **password**: the gateway's customer password. On a Powerwall 2 or Powerwall+ it starts as the last five characters of the gateway's serial number (on the sticker inside the gateway's door); the Tesla app can reset it. Runewatt signs in as `customer` and signs in again when the gateway ends the session. A refused password isn't tried again until the settings change or Test connection is chosen, because wrong tries lock sign-ins for a while. When the gateway is refusing sign-ins (HTTP 429), Runewatt waits five minutes.
- **entities**:
  - `sensor` Solar power, Grid power (positive while drawing from the grid, negative while sending to it), Home power, Battery power (positive while discharging), Battery (%), Energy in the batteries, Battery capacity and Backup reserve (%).
  - Battery and Backup reserve are shown the way the Tesla app shows them; the gateway's own figure (which keeps a 5% hidden reserve) is in their `gateway_percent` attribute.
  - `sensor` Grid status (connected, off the grid, ready to go off the grid, switching) and Operating mode (self-powered, backup only, time-based control and others), and a `binary_sensor` Grid that is on while the grid is up.
  - `sensor` the kWh totals Solar energy, Energy from the grid, Energy to the grid, Home energy, Energy into the batteries and Energy from the batteries. Pick them under Energy › Choose meters.
  - `sensor` Connection (diagnostic).
- **reserve and mode are read-only**: the local API only takes changes to them from an installer sign-in, so change them in the Tesla app.
- **services**: `powerwall.test_connection`.
- **unavailable**: after three polls in a row the gateway doesn't answer.
- **discovery**: none. The gateway doesn't announce itself by mDNS, so enter its address by hand.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `password`, `email` (optional; the gateway asks for one but doesn't check it), `poll_seconds` (10).
- **not yet**: Powerwall 3, setting the reserve or mode, per-Powerwall readings.

## Protocol references

- [tesla_powerwall](https://github.com/jrester/tesla_powerwall), an open source Python client for the gateway's local API.
- [pypowerwall](https://github.com/jasonacox/pypowerwall) and the community notes in [vloschiavo/powerwall2](https://github.com/vloschiavo/powerwall2) on `/api/login/Basic`, `/api/meters/aggregates`, `/api/system_status/soe`, `/api/system_status/grid_status` and `/api/operation`.

## Testing

Deterministic tests against a fake gateway, covering an ended session, a wrong password, locked-out sign-ins, a Powerwall 3, a grid outage and a gateway that stops answering: `cargo test -p runewatt-plugin-harness --test plugins powerwall::`
