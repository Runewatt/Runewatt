# AdGuard Home

Your AdGuard Home: how many DNS queries it answered and how many it blocked, the rules on its blocklists and how fast it answers, and switches for protection, filtering, safe browsing, parental control and safe search. Pause protection for a few minutes with `adguard.disable`.

- Package id: `dev.runewatt.examples.adguard`
- Domain: `adguard` (services `adguard.disable` with an optional `duration` in minutes, `adguard.enable`, `adguard.refresh_filters`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real AdGuard Home yet.
- **address**: the address of its web interface: `192.168.1.2`, `adguard.lan:3000`, or `https://dns.home`. HTTPS is trusted the first time it's seen.
- **sign-in**: the user name and password for AdGuard Home's web interface; the password is write-only.
- **entities**, as one AdGuard Home device:
  - `switch` Protection (with `resumes_in_seconds` while paused), Filtering, Safe browsing, Parental control, Safe search.
  - `sensor` Queries, Blocked, Blocked share (%), Blocked by safe browsing, Blocked by parental control, Safe searches enforced: over AdGuard Home's stats period (the `period` attribute). Average answer time (ms), Blocklist rules.
  - `binary_sensor` Update available (diagnostic), unless AdGuard Home's update check is turned off (as in its Docker image).
- **unavailable**: after three polls in a row AdGuard Home doesn't answer.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `username`, `password`, `poll_seconds` (30).
- **not yet**: per-client numbers, DHCP leases, the query log switch.

## Testing

Deterministic tests against a fake AdGuard Home: `cargo test -p runewatt-plugin-harness --test plugins adguard::`
