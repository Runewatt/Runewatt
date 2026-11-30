# Roku

Roku TVs and streaming players over ECP, their local control protocol: power and volume on TVs, play and pause, the installed apps as sources, and any remote button. Finds devices on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.roku`
- Domain: `roku_ecp` (services `roku_ecp.discover` and `roku_ecp.send_key`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **setup**: newer Roku OS versions only take commands from the network when Settings › System › Advanced system settings › Control by mobile apps is set to allow them. Without that, commands fail with a message saying so.
- **protocol**: HTTP on port 8060. `GET /query/device-info` (name, model, serial, whether it's a TV and its power mode), `/query/active-app`, `/query/apps` and `/query/media-player`; commands are `POST /keypress/<key>` and `POST /launch/<app id>`. Polled every 5 seconds; three missed polls and it shows as unavailable. Found by SSDP (`roku:ecp`) every 10 minutes, when the app list is also refreshed.
- **entities**: one media player per device, keyed by serial number. TVs can be turned on and off and have volume steps and mute; players are always on. Sources are Home plus the installed apps. `media_play` and `media_pause` send Roku's Play toggle only when it would change something.
- **contract**: `lan:discover:ssdp:roku:ecp`, `lan:http:{discovered}` and `lan:http:{config.hosts}`.
- **not yet**: TV inputs and live TV channels as sources, app icons, text entry, the private listening and voice features (those aren't on ECP).
- **reference**: developer.roku.com, "External Control Protocol (ECP)"

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins roku::`
