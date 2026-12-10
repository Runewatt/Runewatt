# Denon and Marantz receivers

Denon and Marantz AV receivers over their network control port: power, volume, mute, inputs, surround mode, and Zone 2 and 3, plus a service that sends any command from the receiver's control protocol.

- Package id: `dev.runewatt.examples.denon-avr`
- Domain: `denonavr` (service `denonavr.send_command`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real receiver yet.
- **protocol**: plain-text commands on TCP port 23, each ending in a carriage return (`ZM?`, `MV?`, `SISAT/CBL`, `Z2ON`). Turn on network control in the receiver's settings ("Network Control: Always On") so it answers in standby too.
- **one connection at a time**: many receivers take a single control connection, so the plugin connects for each poll or command and lets go straight after. Another app that holds the port open will block it.
- **entities**: a `media_player` for the main zone (volume, mute, input, surround mode) and one for Zone 2 and Zone 3 when the receiver has them.
- **inputs**: newer receivers list the names you gave the inputs and hide the ones you marked unused (`SSFUN ?`, `SSSOD ?`); older ones get a list of the common inputs.
- **surround modes**: the list has the modes every receiver takes as a command (Direct, Stereo, Movie, Music, Game and so on). What shows is what the receiver says is playing, which may be more specific, like DOLBY ATMOS.
- **unavailable**: after three polls in a row the receiver doesn't answer.
- **found on the network**: Runewatt hears Denon AV receivers and Marantz receivers over SSDP (as UPnP media renderers), suggests this plugin, and offers their addresses in its settings.
- **contract**: `lan:tcp:{config.hosts}:23`.
- **settings**: `hosts`, `poll_seconds` (10).
- **not yet**: finding receivers on the network, tone and audio settings as their own controls (use `denonavr.send_command`).

## Testing

Deterministic tests against fake receivers: `cargo test -p runewatt-plugin-harness --test plugins denon_avr::`
