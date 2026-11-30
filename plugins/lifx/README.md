# LIFX

LIFX lights over their local LAN protocol: on/off, brightness, color temperature and color, with transitions. Finds bulbs on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.lifx`
- Domain: `lifx_lights` (service `lifx_lights.discover` looks for new bulbs)
- Needs the `runewatt:udp@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))

## Notes

- **status**: functional prototype (lights; multizone strips and effects next). Not tried on real bulbs yet.
- **protocol**: the binary LAN protocol on UDP port 56700 (36-byte header, little-endian). A tagged `GetService` broadcast finds bulbs; `GetVersion` gives the product (white-only products have no color), `GetLabel` the name, `LightGet` the state. `LightSetColor` and `SetLightPower` change it, with a transition, and are acknowledged.
- **contract**: `lan:udp-broadcast:56700` to find bulbs, then `lan:udp:{discovered}:56700` for each one that answered; `lan:udp:{config.hosts}:56700` for addresses typed in. Bulbs don't push changes, so it polls.
- **reference**: lan.developer.lifx.com

## Testing

Deterministic tests against fake bulbs: `cargo test -p runewatt-plugin-harness --test plugins lifx::`
