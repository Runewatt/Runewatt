# Yeelight

Yeelight lights over their LAN protocol: on/off, brightness, color temperature and RGB color, with transitions. Finds bulbs on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.yeelight`
- Domain: `yeelight_lights` (service `yeelight_lights.discover` looks for new bulbs)
- Needs the `runewatt:lan@0.1.0` and `runewatt:udp@0.1.0` extensions (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))
- **Switch on "LAN Control" for each bulb in the Yeelight app**, or it won't answer.

## Notes

- **status**: functional prototype (lights; color flows and scenes next). Not tried on real bulbs yet.
- **protocol**: an SSDP-style `M-SEARCH` with `ST: wifi_bulb` to multicast group 239.255.255.250 port 1982 (or straight to a typed address) finds bulbs; the answer has the id, model, the methods it supports (`set_rgb` means color, `set_ct_abx` color temperature) and its state. Control is JSON lines over TCP port 55443: `get_prop`, `set_power`, `set_bright`, `set_ct_abx`, `set_rgb`, each with `smooth` and a duration for transitions. Bulbs refuse changes while off, so it turns them on first. One connection per bulb, kept open; `props` notifications on it update the state between polls.
- **contract**: `lan:udp-multicast:239.255.255.250:1982` to find bulbs (each that answers becomes `{discovered}`), `lan:tcp:{discovered}:55443` to control them; `lan:udp:{config.hosts}:1982` and `lan:tcp:{config.hosts}:55443` for typed addresses.
- **reference**: Yeelight's "WiFi Light Inter-Operation Specification"

## Testing

Deterministic tests against fake bulbs: `cargo test -p runewatt-plugin-harness --test plugins yeelight::`
