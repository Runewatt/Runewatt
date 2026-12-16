# Enphase

Enphase IQ Gateway (formerly Envoy) solar and battery systems through the gateway's local API: what the panels make, what the home uses, what goes to and comes from the grid, each microinverter, the IQ Batteries' charge and power, and energy totals for the Energy page.

- Package id: `runewatt.enphase`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Tested only against a fake gateway and a fake Enlighten account, not a real system yet.
- **models**: IQ Gateway and Envoy-S (metered or not), and older Envoys that answer `/production.json`. IQ Batteries are read from the gateway's Ensemble API.
- **address**: leave it empty to find the gateway by mDNS (`_enphase-envoy._tcp`), or enter it, like `192.168.1.50` or `envoy.local`.
- **certificate**: the gateway answers over HTTPS with a self-signed certificate. It is trusted the first time and pinned after that; if it changes (a replaced gateway, or another device on its address), the plugin says so and stops until the plugin is added again.
- **token** (firmware 7 and later): every request needs a token from the Enlighten account that owns the system. Either:
  - enter the account's email and password, and Runewatt gets a token from Enphase (`enlighten.enphaseenergy.com`, then `entrez.enphaseenergy.com`), renews it a week before it runs out, and gets a new one when the gateway stops taking it. The password goes only to Enphase. Needs the optional `network:http` permission. Accounts with two-step sign-in can't be used this way.
  - or paste a token made at entrez.enphaseenergy.com. When it runs out (a homeowner's token lasts about a year), the status says to paste a new one.
  - firmware before 7 needs neither.
- **entities** (only the ones your system has):
  - `sensor` Solar power, Grid power (positive while drawing from the grid, negative while sending to it), Home power, Battery power (positive while discharging), Battery (%) and Energy in the batteries (kWh).
  - `sensor` one power sensor per microinverter (they report about every five minutes; turn them off with `microinverters`), and a charge and power sensor per IQ Battery.
  - `sensor` the kWh totals Solar today, Solar energy, Energy from the grid, Energy to the grid, Home energy, Energy into the batteries and Energy from the batteries. The grid and home totals need the gateway's consumption CTs. Pick them under Energy › Choose meters.
  - `sensor` Connection (diagnostic).
- **services**: `enphase.test_connection`.
- **unavailable**: after three polls in a row the gateway doesn't answer.
- **contract**: `lan:http:{config.host}`, `lan:discover:mdns:_enphase-envoy._tcp.local.`, `lan:http:{discovered}`, and optional `network:http` limited to the two Enphase hosts.
- **settings**: `host`, `username`, `password`, `token`, `microinverters` (on), `poll_seconds` (30).
- **not yet**: per-phase readings, IQ System Controller relay state, changing battery modes or reserve.

## Protocol references

- Enphase, *Accessing IQ Gateway local APIs or local UI with token-based authentication* (technical brief).
- Enphase, *IQ Gateway local API* documentation for `/production.json`, `/ivp/meters` and `/api/v1/production/inverters`.
- [pyenphase](https://github.com/pyenphase/pyenphase), an open source Python client, for the Enlighten token flow and the Ensemble endpoints.

## Testing

Deterministic tests against a fake gateway and Enlighten account, covering token renewal, refused and expired tokens, old firmware and an unreachable gateway: `cargo test -p runewatt-plugin-harness --test plugins enphase::`
