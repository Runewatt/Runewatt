# Samsung TV (local)

Samsung Tizen TVs (2016+) controlled locally: power (Wake-on-LAN on), volume, mute, playback keys, inputs and installed apps, any remote key. Pairs by accepting a prompt on the TV.

- Package id: `dev.runewatt.examples.samsung_tv`
- Domain: `samsung_tv`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype
- **protocol**: REST GET http://<tv>:8001/api/v2/ (PowerState, model, wifiMac); WebSocket wss://<tv>:8002/api/v2/channels/samsung.remote.control?name=<b64>&token=<t> with ms.remote.control key clicks and ed.apps.launch / ed.installedApp.get; first connection shows an allow prompt on the TV and returns a token
- **contract**: needs runewatt:lan: plain HTTP + TCP/TLS (self-signed cert, trust-on-first-use, no hostname check) + the wake interface for Wake-on-LAN. WebSocket framing runs in the guest (runewatt_sdk::ws).
- **next**: SmartThings plugin for the TV's richer state (input source, current app) and your Samsung appliances
- **reference**: github.com/xchwarze/samsung-tv-ws-api

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins samsung_tv::`
