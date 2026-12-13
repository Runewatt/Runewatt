# Samsung TV (local)

Samsung Tizen TVs (2016+) controlled locally: power (Wake-on-LAN on), volume, mute, playback keys, inputs and installed apps, any remote key. Pairs by accepting a prompt on the TV.

- Package id: `runewatt.samsung_tv`
- Domain: `samsung_tv`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Pairing

Each TV has to allow Runewatt once. Press **Pair** on the TV's Frame gallery page (or call `samsung_tv.pair`), then choose **Allow** on the TV's screen with its remote within about a minute. Nothing asks the TV on its own: until it is paired, the entity and the gallery say so, and commands answer with what to do.

Every TV entity reports how its link stands:

- `connection`: `paired`, `not_paired`, `waiting` (the prompt is on the TV), `refused` or `unreachable`
- `connection_error`: why the last attempt failed, in a sentence, when it did
- `tv_name`, `address`, `paired`, `art_supported` (from the TV's FrameTVSupport, when it says)
- `tvs`: every TV the plugin knows, with each one's `entity_id`, `name`, `connection`, `art_supported` and `frame_art`, so a gallery page can list the others

A TV that turned Runewatt away keeps doing so until you allow it under Settings > General > External Device Manager > Device Connection Manager > Device List; then pair again. The entity takes the name the TV gives itself (an existing entity keeps its id). Tokens are kept per TV address; the token saved by 0.2.3 and earlier carries over.

## Notes

- **status**: functional prototype
- **protocol**: REST GET http://<tv>:8001/api/v2/ (PowerState, model, wifiMac); WebSocket wss://<tv>:8002/api/v2/channels/samsung.remote.control?name=<b64>&token=<t> with ms.remote.control key clicks and ed.apps.launch / ed.installedApp.get; first connection shows an allow prompt on the TV and returns a token
- **contract**: needs runewatt:lan: plain HTTP + TCP/TLS (self-signed cert, trust-on-first-use, no hostname check) + the wake interface for Wake-on-LAN. WebSocket framing runs in the guest (runewatt_sdk::ws).
- **next**: SmartThings plugin for the TV's richer state (input source, current app) and your Samsung appliances
- **reference**: github.com/xchwarze/samsung-tv-ws-api

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins samsung_tv::`
