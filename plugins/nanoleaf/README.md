# Nanoleaf

Nanoleaf light panels (Light Panels, Canvas, Shapes, Elements and Lines) over their local Open API: on and off, brightness, color, color temperature and the effects saved on the panels. Finds panels on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.nanoleaf`
- Domain: `nanoleaf` (service `nanoleaf.discover` looks for new panels)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Hold the power button on the panels' controller for 5 to 7 seconds, until the lights flash. That's all: the plugin asks every panel it hasn't paired with every 5 seconds, and the panel answers for 30 seconds after the button is held. Until then the log says which panels are waiting. Panels on Thread only, like Essentials bulbs and strips, aren't on this API; add them with Matter or HomeKit instead.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: Nanoleaf's Open API, HTTP on port 16021. `POST /api/v1/new` gives a token while the button is held (403 otherwise); `GET /api/v1/<token>/` has the name, serial number, model, firmware, state and effects, polled every 10 seconds; `PUT /api/v1/<token>/state` sets on, brightness (with a transition in seconds), hue, saturation or color temperature, and `PUT /api/v1/<token>/effects` selects an effect. Tokens are kept in the plugin's storage by serial number with the panel's last address, so a restart doesn't ask again and a panel that moves to a new address is still recognized. A panel that was reset refuses its old token: it shows as unavailable and the log asks for the button again. Three missed polls and the panel shows as unavailable. Found by mDNS every 10 minutes (`_nanoleafapi._tcp`).
- **entities**: one `light` per panel set, keyed by serial number, in hs and color temperature modes (1200 to 6500 K), with the panels' effects as its effect list. A color or temperature set in the app shows as that color, not as an effect.
- **contract**: `lan:discover:mdns:_nanoleafapi._tcp.local.`, `lan:http:{discovered}` and `lan:http:{config.hosts}`.
- **not yet**: touch gestures on Canvas, Shapes and Lines as events (they need the panels' event stream), per-panel colors, screen mirroring and rhythm settings, creating effects.
- **reference**: Nanoleaf, "Open API" documentation (nanoleaf.me developer portal).

## Testing

Unit tests: `cargo test --target <host triple> -p nanoleaf` in `plugins/`. Deterministic tests against fake panels: `cargo test -p runewatt-plugin-harness --test plugins nanoleaf::`
