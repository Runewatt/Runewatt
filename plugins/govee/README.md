# Govee

Govee lights over their LAN API: on/off, brightness, color temperature and RGB color. Finds lights on the network by themselves, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.govee`
- Domain: `govee_lights` (service `govee_lights.discover` looks for new lights)
- Needs the `runewatt:udp@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))
- **Switch on "LAN Control" for each light in the Govee app**, or it won't answer.

## Notes

- **status**: functional prototype (lights; scenes and segments aren't in the LAN API). Not tried on real lights yet.
- **protocol**: JSON over UDP. A `scan` to multicast group 239.255.255.250 port 4001 finds lights (or one sent to a typed address); they answer to port 4002 on this machine, so the plugin listens there (`open-on`). `devStatus`, `turn`, `brightness` (1 to 100) and `colorwc` (RGB, or color temperature 2000 to 9000 K) go to port 4003. Commands aren't acknowledged: the state shows what was sent until the next poll.
- **contract**: `lan:udp-multicast:239.255.255.250:4001` to find lights, `lan:udp-bind:4002` for their answers, `lan:udp:{discovered}:4003` to control the ones that answered; `lan:udp:{config.hosts}:4001` and `:4003` for addresses typed in. Only one program on a machine can listen on port 4002, so it can't run beside another Govee integration on the same machine.
- **reference**: Govee's "LAN API" guide (developer.govee.com)

## Testing

Deterministic tests against fake lights: `cargo test -p runewatt-plugin-harness --test plugins govee::`
