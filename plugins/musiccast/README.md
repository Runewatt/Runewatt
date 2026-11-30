# Yamaha MusicCast

Yamaha MusicCast receivers, sound bars and speakers over their local API (Yamaha Extended Control): power, volume, mute, inputs, sound programs and what's playing, one media player per zone. Finds devices on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.musiccast`
- Domain: `musiccast` (service `musiccast.discover` looks for new devices)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: HTTP JSON on port 80 under `/YamahaExtendedControl/v1/`. `system/getDeviceInfo`, `system/getFeatures` (zones, inputs, sound programs, volume range), `system/getNameText` (the names set in the MusicCast app), `system/getNetworkStatus` (the device name), `<zone>/getStatus` and `netusb/getPlayInfo`. Commands are GETs: `<zone>/setPower`, `setVolume`, `setMute`, `setInput`, `setSoundProgram` and `netusb/setPlayback`. Every answer carries a `response_code`; anything but 0 becomes an error that says what it means. Polled every 10 seconds; three missed polls and the zones show as unavailable.
- **discovery**: an SSDP search for UPnP media renderers every 10 minutes; each one that answers is asked for `getDeviceInfo`, and the ones that answer like MusicCast are added. Other renderers (TVs, other speakers) get one request and are left alone.
- **entities**: one media player per zone (main, zone 2 ...), keyed by device id and zone. Volume is shown and set as a fraction of the zone's own range. Play, pause, stop, next and previous work when the zone is on a network or USB input (streaming services, net radio, servers, USB), which is also when title, artist, album, artwork and position show.
- **contract**: `lan:discover:ssdp:urn:schemas-upnp-org:device:MediaRenderer:1`, `lan:http:{discovered}` and `lan:http:{config.hosts}`.
- **not yet**: MusicCast link groups, the tuner and CD play info, presets and favorites, the UDP event stream for instant updates, dialog level and bass settings.
- **reference**: Yamaha, "Yamaha Extended Control API Specification (Basic)"

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins musiccast::`
