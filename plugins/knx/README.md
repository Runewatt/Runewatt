# KNX

KNX through a KNXnet/IP gateway or interface: lights (with dimming), switches, binary sensors, sensors and covers on the group addresses you set up.

- Package id: `dev.runewatt.examples.knx`
- Domain: `knx_bus`
- Needs the `runewatt:udp@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))

## Setting up

KNX devices don't describe themselves, so each entity is one line in `entities`:

```text
light | Kitchen | 1/0/1 | state=1/0/2 | brightness=1/0/3 | brightness_state=1/0/4
switch | Fan | 1/1/1 | state=1/1/2
binary_sensor | Window | 2/0/1 | class=window | invert=true
sensor | Living room | 3/0/1 | type=temperature
cover | Blind | 4/0/1 | stop=4/0/2 | position=4/0/3 | position_state=4/0/4
```

The address after the name is the one commands go to (for sensors, the one they report on).
`state=` addresses are where actuators report back; without one, the entity shows what was
last sent. Sensor types: `temperature`, `humidity`, `illuminance` and `float` (2-byte floats,
DPT 9) and `percent` (DPT 5.001). Cover positions follow Home Assistant (100 open), so they're
turned around from KNX's (100% closed).

## Notes

- **status**: functional prototype. Not tried on a real KNX installation yet.
- **protocol**: KNXnet/IP tunneling on UDP port 3671, in NAT mode (the gateway answers to whatever address and port asked). Group telegrams go in `TUNNELING_REQUEST`s as cEMI `L_Data.req`; the bus's come back as `L_Data.ind`, and every tunneling request is acknowledged both ways. A connection-state request each minute keeps the tunnel open; when it goes, the plugin connects again and reads every state address. Bus telegrams are taken every second.
- **contract**: `lan:udp:{config.host}:3671` only: unicast to the gateway and its answers.
- **not yet**: routing (multicast 224.0.23.12, which needs joining a group), KNX IP Secure, gateway discovery, climate, scenes, more datapoint types.
- **reference**: KNX Standard 03.08.04 (Tunneling) and 03.06.03 (cEMI)

## Testing

Deterministic tests against a fake gateway and actuators: `cargo test -p runewatt-plugin-harness --test knx`
