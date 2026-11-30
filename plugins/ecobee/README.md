# ecobee

ecobee thermostats and room sensors via ecobee's cloud API. Signs in with your ecobee.com account (with MFA), no developer key needed: HVAC mode, set points, fan, resume schedule, remote sensor temperature and occupancy.

- Package id: `dev.runewatt.examples.ecobee`
- Domain: `ecobee_cloud` (was `ecobee` in the prototype; `ecobee` is a reserved domain)

## Notes

- **status**: functional prototype
- **protocol**: Auth0 universal login (PKCE, identifier-first, TOTP/SMS MFA) on auth.ecobee.com with the ecobee web client id, then api.ecobee.com/1/thermostat with Bearer tokens; refresh via auth.ecobee.com/oauth/token
- **contract**: fits frozen v0.1: the host never follows redirects, so the plugin walks Auth0's 302s itself and keeps its own cookie jar; the authCallback on www.ecobee.com is read from Location, never fetched
- **caveat**: ecobee closed new developer API keys in 2024; this mirrors Home Assistant 2026.3's username/password flow (pyecobee) and may break if ecobee changes its login pages
- **reference**: github.com/nkgilley/python-ecobee-api

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins ecobee::`
