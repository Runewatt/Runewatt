# Kodi

Kodi media centers (and LibreELEC, OSMC and CoreELEC boxes) over Kodi's JSON-RPC API: what's playing with its picture, play, pause, seek, skip, stop, volume, shuffle and repeat, opening a file, stream or TV channel, remote buttons, notifications on the screen, and any other JSON-RPC method.

- Package id: `dev.runewatt.examples.kodi`
- Domain: `kodi` (services `kodi.send_key`, `kodi.notify`, `kodi.call_method`, `kodi.discover`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setting Kodi up

In Kodi, Settings › Services › Control: turn on **Allow remote control via HTTP**. Kodi 19 and later also ask for a web server password there; put the same username and password in this plugin's settings. Kodi then advertises itself on the network, and this plugin finds it.

## Notes

- **status**: functional prototype. Not tried with a real Kodi yet.
- **finding Kodi**: by mDNS (`_xbmc-jsonrpc-h._tcp`) at start and every ten minutes, or the addresses you enter (port 8080 is assumed). An address that doesn't answer at start is tried again every minute.
- **entities**: a `media_player` per Kodi, named after Kodi's device name (Settings › Services › General). It shows the episode, movie, song or channel playing, position and length, volume and mute, shuffle and repeat. When Kodi is closed or the box is asleep it shows as off (after three polls without an answer).
- **pictures**: art scraped from the web is shown from where it came from. Art from the box's own disk comes through Kodi's web server, so it's only shown when no password is set (a browser can't send it).
- **play media**: `media_content_id` is a file path or URL Kodi can open (`smb://…`, `http://…/stream.m3u8`, `plugin://…`); with `media_content_type: channel` a number is a TV channel id.
- **services**:
  - `kodi.send_key` `{key}`: up, down, left, right, select, back, home, info, menu or osd.
  - `kodi.notify` `{message, title?, seconds?}`: a notification on the screen (five seconds unless given).
  - `kodi.call_method` `{method, params?}`: any [JSON-RPC method](https://kodi.wiki/view/JSON-RPC_API/v13), such as `Input.ExecuteAction` `{action: "fullscreen"}` or `VideoLibrary.Scan`; returns each Kodi's result.
- **not yet**: turning on and off (Wake-on-LAN and the shutdown choice), browsing the library, live updates over Kodi's WebSocket.
- **contract**: `lan:discover:mdns:_xbmc-jsonrpc-h._tcp.local.`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **settings**: `hosts`, `discover` (on), `username` (kodi), `password`, `poll_seconds` (5).

## Testing

Deterministic tests against a fake Kodi: `cargo test -p runewatt-plugin-harness --test plugins kodi::`
