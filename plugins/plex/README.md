# Plex

What each app is playing from your Plex Media Server, as a media player you can pause, seek, skip and stop when the app takes commands; how many people are watching; how many items each library holds; and a button that scans the libraries for new files.

- Package id: `dev.runewatt.examples.plex`
- Domain: `plex` (services `plex.scan_libraries` with an optional `library` title, and `plex.discover`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real server yet.
- **finding servers**: GDM, Plex's own discovery (UDP multicast to 239.0.0.250:32414), every few minutes, plus any addresses typed in `hosts` (`192.168.1.5`, port 32400 assumed, or a URL). A server that's down at start is added once it answers.
- **token**: most servers want one. In Plex Web, open any item's ⋯ › Get Info › View XML and copy the `X-Plex-Token=…` value from the address bar. A server set to let devices on your network in without signing in works without it. The token is write-only and never shows up in an attribute or a picture address: posters show only when the server lets them load without it.
- **entities**:
  - `media_player` per app playing (a TV app, a phone, a browser): playing, paused, or idle once it stops, with title, series, season and episode or artist and album, position and length, the poster, the app and the user. Apps Plex can't control from elsewhere (web players, most phones) show no controls. No volume: Plex's remote volume is unreliable across apps.
  - `sensor` Watching (streams, with what each is playing), and one per library (items).
  - `button` Scan libraries.
- **unavailable**: after three polls in a row the server doesn't answer.
- **found on the network**: Runewatt sends the same GDM question, suggests this plugin and names the server.
- **contract**: `lan:udp-multicast:239.0.0.250:32414`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **settings**: `token`, `hosts`, `discover` (on), `poll_seconds` (5).
- **not yet**: browsing and starting media, signing in with a plex.tv PIN instead of copying the token.

## Testing

Deterministic tests against a fake server: `cargo test -p runewatt-plugin-harness --test plugins plex::`
