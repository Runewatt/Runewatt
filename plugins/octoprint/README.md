# OctoPrint

3D printers run by OctoPrint: what the printer is doing, the file being printed, progress and time left, nozzle and bed temperatures, whether it's printing or stuck on an error, buttons to pause, resume and cancel, and a service that sends G-code.

- Package id: `dev.runewatt.examples.octoprint`
- Domain: `octoprint`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real OctoPrint yet.
- **sign-in**: an application key (OctoPrint: Settings › Application Keys) or the global API key, sent as `X-Api-Key`. HTTPS with OctoPi's own certificate is trusted on first use.
- **API**: `/api/version` checks the key, `/api/settings` gives the instance's name, `/api/printer` (409 while no printer is connected) has the state flags and temperatures, `/api/job` the file and progress. `POST /api/job` pauses, resumes and cancels; `POST /api/printer/command` sends G-code.
- **entities**: Status (`sensor`, enum: offline, ready, printing, pausing, paused, cancelling, error), Progress (%), Time left (min), Printing file, a temperature sensor per heater (Nozzle, Nozzle 2…, Bed, Chamber, with the target as an attribute), Printing and Printer error (`binary_sensor`), and Pause print, Resume print and Cancel print buttons.
- **service**: `octoprint.send_gcode` with `commands`, one string (one line per command) or a list, like `{"commands": "G28"}`.
- **unavailable**: after three polls in a row OctoPrint doesn't answer. A printer that's switched off but with OctoPrint still running shows as offline.
- **found on the network**: Runewatt hears `_octoprint._tcp` over mDNS, suggests this plugin, and offers the address in its settings.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `api_key`, `poll_seconds` (10).

## Testing

Deterministic tests against a fake OctoPrint: `cargo test -p runewatt-plugin-harness --test plugins octoprint::`
