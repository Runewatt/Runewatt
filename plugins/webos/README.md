# LG webOS TV

LG webOS TVs (2014 and later) over their local second-screen connection: power, volume and mute, inputs and apps as sources, play and pause, channel up and down, remote buttons, on-screen messages, and any other request the TV takes.

- Package id: `dev.runewatt.examples.webos`
- Domain: `webos`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

TVs are found on the network; enter an address under **TV addresses** for one that isn't. The first time, the TV asks whether to allow Runewatt: accept it with the TV's remote within two minutes. The key the TV hands out is kept, so it asks only once. If the prompt was missed or refused, call `webos.pair` to ask again. Give the TV a fixed address on your router: the key is kept by address.

To turn the TV on from Runewatt, enter its MAC address and turn on **Turn on via Wi-Fi** (or **Mobile TV On**) in the TV's settings.

## Notes

- **status**: functional prototype. Not tried on a real TV yet.
- **protocol**: a WebSocket on port 3001 (TLS, the TV's own certificate, trusted on first use) or 3000 (plain, for older TVs), carrying JSON messages: `register` with LG's signed client manifest (the unsigned one for firmware that turns the signature down), then `request` and `subscribe` to `ssap://` addresses. Power (`com.webos.service.tvpower/power/getPowerState`), the app in front (`com.webos.applicationManager/getForegroundAppInfo`) and the volume (`audio/getVolume`) are subscriptions, so nothing is polled. Remote buttons go over the pointer input socket the TV hands out. TVs answer SSDP searches for `urn:lge-com:service:webos-second-screen:1`; turning on is Wake-on-LAN.
- **entities**: one media player per TV (`webos-<MAC address>`): on or off, volume, mute, the input or app showing. Inputs come first in the source list, then apps.
- **services**: `webos.button` presses a remote button (`HOME`, `BACK`, `ENTER`, `UP`, `DOWN`, `LEFT`, `RIGHT`, `MENU`, `INFO`, `EXIT`, `RED`, `1` ...); `webos.notify` shows a message on the screen; `webos.command` sends any `ssap://` request with a payload and answers with the TV's reply; `webos.pair` asks the TVs that weren't allowed yet again.
- **next**: the live TV channel and its program, sound output (speakers, soundbar), picture settings, text input.
- **reference**: LG's webOS TV second-screen API as used by LG's Connect SDK, and the open-source aiowebostv library (where the client manifest comes from).

## Testing

Unit tests: `cargo test --target <host triple> -p webos` in `plugins/`. Deterministic tests against a fake TV: `cargo test -p runewatt-plugin-harness --test plugins webos::`
