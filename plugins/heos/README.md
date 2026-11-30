# Denon HEOS

Denon and Marantz HEOS speakers, soundbars and AV receivers over the HEOS control protocol: play, pause and skip, volume and mute, shuffle and repeat, what's playing, and your HEOS favorites as sources.

- Package id: `dev.runewatt.examples.heos`
- Domain: `heos`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Nothing to set up on the devices: HEOS devices are found on the network, and one connection to any of them reaches every HEOS player in the house. Enter an address under **HEOS device addresses** if discovery can't see them. To get your HEOS favorites as sources, enter your HEOS account's email and password; the plugin signs the devices in.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: the HEOS CLI on TCP port 1255. Commands are lines like `heos://player/get_volume?pid=1`; answers are JSON lines with the details in `heos.message` as `key=value&...`. After `system/register_for_change_events?enable=on` the device sends `event/...` lines for play state, volume, what's playing and its progress, shuffle and repeat, and the list of players, so nothing is polled. A heartbeat every 30 seconds keeps the connection open. Devices answer SSDP searches for `urn:schemas-denon-com:device:ACT-Denon:1`.
- **entities**: one media player per HEOS player (`heos-<pid>`): playing, paused or idle, volume and mute, title, artist, album, cover art, station, position and length, shuffle and repeat.
- **sources**: the HEOS favorites (`browse/browse?sid=1028`), played with `browse/play_preset`. They need a signed-in HEOS account.
- **play_media**: an http(s) URL, played with `browse/play_stream`.
- **not yet**: groups (joining and leaving), the inputs on receivers (HDMI, optical, AUX), queue and browsing music services.
- **reference**: Denon's HEOS CLI Protocol Specification.

## Testing

Unit tests: `cargo test --target <host triple> -p heos` in `plugins/`. Deterministic tests against a fake HEOS network: `cargo test -p runewatt-plugin-harness --test plugins heos::`
