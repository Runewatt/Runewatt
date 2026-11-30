# WiZ

WiZ lights over their local UDP API: on/off, brightness, color temperature and RGB color. Finds bulbs on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.wiz`
- Domain: `wiz_lights` (service `wiz_lights.discover` looks for new bulbs)
- Needs the `runewatt:udp@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))

## Notes

- **status**: functional prototype (lights; scenes next). Not tried on real bulbs yet.
- **protocol**: JSON over UDP port 38899. A `registration` broadcast finds bulbs; `getSystemConfig` gives the MAC address and module name (`RGB`, `TW` or `DW` in it says color, tunable white or dimming only); `getPilot` reads the state; `setPilot` changes it. Brightness is 10 to 100%, color temperature 2200 to 6500 K.
- **contract**: `lan:udp-broadcast:38899` to find bulbs, then `lan:udp:{discovered}:38899` for each one that answered; `lan:udp:{config.hosts}:38899` for addresses typed in. Bulbs don't push changes, so it polls.
- **reference**: github.com/sbidy/pywizlight

## Testing

Deterministic tests against fake bulbs: `cargo test -p runewatt-plugin-harness --test plugins wiz::`
