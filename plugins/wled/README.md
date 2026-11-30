# WLED

WLED LED controllers over their local JSON API: on/off, brightness, color (RGB or RGBW), effects and presets. Finds controllers on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.wled`
- Domain: `wled_lights` (service `wled_lights.discover` looks for new controllers)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried on a real controller yet.
- **protocol**: HTTP JSON on port 80. `GET /json` for the state, device info and effect names, `GET /presets.json` for presets, `POST /json/state` with a partial state (and `"v": true`, so the answer is the new state). Each controller is one light: the whole strip's brightness, and the main segment's first color and effect. Controllers with presets also get a preset select. Polled every 10 seconds; three missed polls and it shows as unavailable. Found by mDNS (`_wled._tcp`) every 10 minutes.
- **contract**: `lan:discover:mdns:_wled._tcp.local.`, `lan:http:{discovered}` and `lan:http:{config.hosts}`.
- **not yet**: one light per segment, palettes, speed and intensity, color temperature (CCT strips), the WebSocket for instant updates, nightlight and sync switches.
- **reference**: kno.wled.ge, "JSON API"

## Testing

Deterministic tests against fake controllers: `cargo test -p runewatt-plugin-harness --test plugins wled::`
