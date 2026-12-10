# Jellyfin

What each app on your Jellyfin (or Emby) server is playing, as a media player you can pause, seek, skip, stop and turn up or down; how many movies, shows and songs your library holds; and a message on a TV with `jellyfin.message`.

- Package id: `dev.runewatt.examples.jellyfin`
- Domain: `jellyfin` (service `jellyfin.message` with `message`, optional `title` and `seconds`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real server yet.
- **address**: `192.168.1.5` (port 8096 is assumed), `media.lan:8920`, or a URL like `https://jellyfin.home`. HTTPS is trusted the first time it's seen.
- **API key**: make one for Runewatt in Dashboard › API Keys. It's write-only, and pictures load without it, so it never shows up in an attribute.
- **entities**:
  - `media_player` per app device (a TV app, a phone, a browser): playing, paused or idle while the app is open, off once it's gone, with title, series, season and episode or artist and album, position and length, volume, the poster, the app and the user. Apps that can't be controlled from elsewhere show no controls.
  - `sensor` Playing now (streams), and Movies, Shows, Episodes, Songs, Albums, Books (empty ones are left out).
- **unavailable**: after three polls in a row the server doesn't answer.
- **found on the network**: Runewatt asks for Jellyfin servers the way Jellyfin's apps do (UDP 7359), suggests this plugin, and offers the address in its settings. Emby servers aren't found this way yet.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `api_key`, `poll_seconds` (10).
- **not yet**: finding the server by itself, browsing and starting media.

## Testing

Deterministic tests against a fake server: `cargo test -p runewatt-plugin-harness --test plugins jellyfin::`
