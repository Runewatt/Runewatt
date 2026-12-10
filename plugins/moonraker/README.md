# Moonraker (Klipper)

Klipper 3D printers through Moonraker, the API behind Mainsail and Fluidd: what the printer is doing, the file being printed, progress and time left, nozzle and bed temperatures, whether it's printing or shut down on an error, buttons to pause, resume and cancel, and a service that sends G-code or runs macros.

- Package id: `dev.runewatt.examples.moonraker`
- Domain: `moonraker`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real Klipper printer yet.
- **address**: a bare host uses Moonraker's port, 7125. With a scheme or a port it's used as typed, so `http://mainsail.local` goes through Mainsail's or Fluidd's web server on port 80.
- **sign-in**: none on a default install, which trusts clients on the local network (`trusted_clients` in `moonraker.conf`). If Moonraker asks for a key, make one (Mainsail: Machine › Authorization, or `moonraker api key` on the printer) and it's sent as `X-Api-Key`.
- **API**: `/server/info` says whether Klipper is connected, `/printer/info` names the machine, and `/printer/objects/query?webhooks&print_stats&virtual_sdcard&extruder&heater_bed` has the rest. `POST /printer/print/{pause,resume,cancel}` controls the print; `POST /printer/gcode/script` sends G-code.
- **entities**: Status (`sensor`, enum: offline, ready, printing, paused, complete, cancelled, error), Progress (%), Time left (min, estimated from the time so far and the progress, like Mainsail's file estimate), Printing file, Nozzle and Bed temperature (target as an attribute), Printing and Printer error (`binary_sensor`), and Pause print, Resume print and Cancel print buttons.
- **service**: `moonraker.send_gcode` with `commands`, one string (one line per command) or a list, like `{"commands": "G28"}` or a macro's name.
- **offline and error**: a printer powered off with Moonraker still running shows as offline; Klipper shut down on a fault shows as error. Everything goes unavailable after three polls in a row Moonraker doesn't answer.
- **found on the network**: Runewatt hears `_moonraker._tcp` over mDNS (Moonraker announces itself only with `[zeroconf]` in `moonraker.conf`), suggests this plugin, and offers the address in its settings.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `api_key` (optional), `poll_seconds` (10).

## Testing

Deterministic tests against a fake Moonraker: `cargo test -p runewatt-plugin-harness --test plugins moonraker::`
