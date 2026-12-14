# Samsung TV (local)

Samsung Tizen TVs (2016+) controlled locally: power (Wake-on-LAN on), volume, mute, playback keys, inputs and installed apps, any remote key. Pairs by accepting a prompt on the TV.

- Package id: `runewatt.samsung_tv`
- Domain: `samsung_tv`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan)) and, from 0.2.8, `runewatt:scan@0.1.0` ([docs/plugins.md](../../docs/plugins.md#hosts-runewatts-scan-matched-runewattscan))

## More than one TV

The plugin looks for Samsung TVs on the network (SSDP, at start and every ten minutes, or every two while a TV it found before is missing) and adds each TV that answers its local API. Newer TVs, Frame TVs included, only answer the general root-device search, so the plugin asks that too and looks only at answers from Samsung's own software. Some TVs answer neither search; since 0.2.8 the plugin also asks Runewatt for the Samsung devices its own network scan recognized by name or maker (the `lan:discover:hosts` permission) and checks each on port 8001 the same way. When a scan finds a Samsung device it can't add (a phone, say, or a TV whose API is off), the log says so once at info level, with the address and why; later scans mention it only at debug level. A TV that's fully off (no network standby) or asleep on Wi-Fi may not answer until it's on. TVs it can't find, such as ones on another subnet, go in `hosts`; `host` is optional now and keeps working as before. A TV found at a new address (a new DHCP lease) keeps its entity and pairing; a TV entered by address that also answers the search isn't added twice. Turn `discover` off to use only the addresses entered.

To turn a TV on, enter its MAC address in `macs`, written as the TV reports it (its entity's `mac_address` attribute); each address wakes the TV that reports it. `mac` stays the MAC for the `host` TV.

Commands without a target go to the only TV when there is one; with more, name the TV. Gallery calls always name exactly one TV.

## Pairing

Each TV has to allow Runewatt once. Press **Pair** on the TV's Frame gallery page (or call `samsung_tv.pair`), then choose **Allow** on the TV's screen with its remote within about a minute. Nothing asks the TV on its own: until it is paired, the entity and the gallery say so, and commands answer with what to do.

Every TV entity reports how its link stands:

- `connection`: `paired`, `not_paired`, `waiting` (the prompt is on the TV), `refused` or `unreachable`
- `connection_error`: why the last attempt failed, in a sentence, when it did
- `tv_name`, `address`, `mac_address` (as the TV reports it), `paired`, `art_supported` (from the TV's FrameTVSupport, when it says)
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
