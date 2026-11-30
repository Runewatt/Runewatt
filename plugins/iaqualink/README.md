# Jandy iAqualink

Jandy/Zodiac iAqualink pool and spa controllers via the iAqualink cloud: temperatures, pumps, heaters with set points, and auxiliary circuits (lights, cleaners, features).

- Package id: `dev.runewatt.examples.iaqualink`
- Domain: `iaqualink`

## Notes

- **status**: functional prototype (iAqua systems; eXO/i2d robots not yet)
- **protocol**: Zodiac login + HMAC-SHA1 signed device list + iAqua session.json commands; on/off commands are toggles
- **contract**: fits frozen v0.1 (HTTPS to allowlisted hosts)
- **reference**: github.com/flz/iaqualink-py

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins iaqualink::`
