# Pi-hole

Your Pi-hole: how many queries it answered today and how many it blocked, how many domains its blocklists hold, how many clients use it, and a switch that pauses blocking (for a few minutes with `pihole.disable`, or until it's turned back on). Works with Pi-hole 6 and Pi-hole 5.

- Package id: `dev.runewatt.examples.pihole`
- Domain: `pihole` (services `pihole.disable` with an optional `duration` in minutes, and `pihole.enable`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real Pi-hole yet.
- **password**: on Pi-hole 6, the web interface password, or better an app password made for Runewatt (Settings › Web interface / API › Configure app password), which also works when two-factor sign-in is on. On Pi-hole 5, the API token (Settings › API / Web interface › Show API token). Leave it empty if Pi-hole has none. It's write-only.
- **sessions**: Pi-hole 6 allows only a few API sessions at once (16 by default), so the plugin keeps one session for as long as it's valid, signs in again only when it runs out, and gives it back when it stops.
- **address**: `pi.hole`, `192.168.1.3`, `192.168.1.3:8080`, or a URL such as `https://pi.hole/admin/`. HTTPS uses Pi-hole's own certificate, trusted the first time it's seen.
- **entities**, as one Pi-hole device:
  - `switch` Blocking, with `resumes_in_seconds` while paused for a while.
  - `sensor` Queries today, Blocked today, Blocked share (%), Domains on blocklists, Clients.
  - `binary_sensor` Update available (diagnostic), with the installed version.
- **unavailable**: after three polls in a row Pi-hole doesn't answer.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `password`, `poll_seconds` (30).
- **not yet**: per-client numbers, top domains, updating the blocklists.

## Testing

Deterministic tests against a fake Pi-hole 6 and 5: `cargo test -p runewatt-plugin-harness --test plugins pihole::`
