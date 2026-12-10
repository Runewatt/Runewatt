# UPS (Network UPS Tools)

Your UPS through a Network UPS Tools server (`upsd`): whether it's on mains or battery, battery charge and runtime, load, power and voltages. With a user name and password from the server, runs battery tests and mutes the beeper.

- Package id: `dev.runewatt.examples.nut`
- Domain: `nut` (service `nut.command` runs any instant command the UPS lists)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real server yet.
- **where the server runs**: the machine the UPS's USB cable goes to. Synology DSM and QNAP have one built in (turn on "network UPS server" and allow Runewatt's address); on Linux or a Raspberry Pi it's the `nut-server` package with `LISTEN 0.0.0.0` in `upsd.conf`. Runewatt can't reach a server on its own machine at `localhost`; use that machine's network address.
- **protocol**: plain text on TCP 3493. Each poll connects, sends `LIST UPS` and `LIST VAR <ups>` for each, and logs out. Commands sign in with `USERNAME` and `PASSWORD` and send `INSTCMD`. Errors upsd gives (`ACCESS-DENIED`, `DATA-STALE`, `DRIVER-NOT-CONNECTED`...) are explained in words.
- **entities**, per UPS, as one device named from the server's description, else the model:
  - `sensor` Status: `online`, `charging`, `on_battery`, `low_battery`, `overloaded`, `bypass`, `calibrating`, `off`, `shutting_down` or `unknown`, with the raw `ups.status` flags as `flags`.
  - `binary_sensor` Power (on while on mains), Battery low, Replace battery (diagnostic).
  - `sensor` for each reading the UPS reports: battery charge, runtime (minutes), load, apparent power, input voltage; output and battery voltage, input frequency, temperatures and currents as diagnostics.
  - `sensor` Power in watts: `ups.realpower` where the UPS reports it, otherwise its load times its rated power (`ups.realpower.nominal`), with `estimated: true`. Many consumer UPSes only report load.
  - `button` for the battery test and beeper commands the UPS lists, when a user name is set.
- **unavailable**: a UPS the server can't read (stale data, driver stopped, or gone from the list) right away; everything after three polls in a row the server doesn't answer.
- **contract**: `lan:tcp:{config.host}:{config.port}`. The manifest names `_nut._tcp` for discovery, which servers announce when set up with Avahi.
- **settings**: `host`, `port` (3493), `username` and `password` (an `upsd.users` entry with `instcmds = ALL` or the commands wanted; the password is write-only), `poll_seconds` (15).
- **not yet**: TLS (`STARTTLS`), setting variables, several servers in one instance (add the plugin again for another server).

## Testing

Deterministic tests against a fake upsd: `cargo test -p runewatt-plugin-harness --test plugins nut::`
