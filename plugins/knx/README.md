# KNX

KNX through a KNXnet/IP gateway or interface: lights (with dimming), switches, binary sensors, sensors and covers on the group addresses you set up.

- Package id: `runewatt.knx`
- Domain: `knx_bus`
- Needs the `runewatt:udp@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))

## Setting up

Leave the gateway address empty and the plugin finds a KNX IP interface or router on the
network by itself (one that offers tunneling). Enter its address when it's on another
network, or to pick one when there are several.

KNX devices don't describe themselves, so each entity is an entry under **Entities**:

| Field | Used by | What it is |
|---|---|---|
| Type | all | `light`, `switch`, `binary_sensor`, `sensor` or `cover` |
| Name | all | What the entity is called |
| Group address | all | Like `1/2/3` (or `1/234`). Lights and switches: where on and off go. Covers: where up and down go. Binary sensors and sensors: the address they report on |
| State address | light, switch | Where the actuator reports on or off |
| Brightness address | light | Where brightness goes, for dimming |
| Brightness state address | light | Where the actuator reports its brightness |
| Stop address | cover | Where stop goes |
| Position address | cover | Where a position goes |
| Position state address | cover | Where the actuator reports its position |
| Sensor value | sensor | `temperature`, `humidity`, `illuminance` or `float` (2-byte floats, DPT 9), or `percent` (DPT 5.001); `float` if left as it is |
| Binary sensor class | binary_sensor | What on means (window, door, motion, ...), for its icon and wording |
| Inverted | binary_sensor | 1 on the bus means off |

Fields a type doesn't use are ignored. State addresses are where actuators report back;
without one, the entity shows what was last sent. Cover positions count 100 as open, so
they're turned around from KNX's (100% closed). An entity that can't be read (an
address that isn't one, say) stops the plugin with its number and name.

### Settings from 0.1

Version 0.1 took each entity as one line of text, which still works: the lines under
**Entities, one per line (older setting)** (shown only while there are some) are read along
with the entries, and keep their entity ids. To move one to the list, add an entry with the
same type and group address; the line is then passed over (and noted in the log), so it can
be deleted at leisure.

```text
light | Kitchen | 1/0/1 | state=1/0/2 | brightness=1/0/3 | brightness_state=1/0/4
switch | Fan | 1/1/1 | state=1/1/2
binary_sensor | Window | 2/0/1 | class=window | invert=true
sensor | Living room | 3/0/1 | type=temperature
cover | Blind | 4/0/1 | stop=4/0/2 | position=4/0/3 | position_state=4/0/4
```

The options are the fields above: `state=`, `brightness=`, `brightness_state=`, `stop=`,
`position=`, `position_state=`, `type=` (sensor value), `class=` and `invert=true`.

## Notes

- **status**: functional prototype. Not tried on a real KNX installation yet.
- **protocol**: KNXnet/IP tunneling on UDP port 3671, in NAT mode (the gateway answers to whatever address and port asked). Group telegrams go in `TUNNELING_REQUEST`s as cEMI `L_Data.req`; the bus's come back as `L_Data.ind`, and every tunneling request is acknowledged both ways. A connection-state request each minute keeps the tunnel open; when it goes, the plugin connects again and reads every state address. Bus telegrams are taken every second. With no address set, a `SEARCH_REQUEST` and a `SEARCH_REQUEST_EXTENDED` go to the multicast group 224.0.23.12, asking for answers to whatever address asked; each device that answers is logged with its name and individual address, and the first that offers tunneling is used. When it stops answering, it's looked for again, in case its address changed.
- **contract**: `lan:udp:{config.host}:3671` (the gateway typed in), `lan:udp-multicast:224.0.23.12:3671` (the search) and `lan:udp:{discovered}:3671` (the gateway it found).
- **not yet**: routing (multicast 224.0.23.12, which needs joining a group), KNX IP Secure, gateways that only answer a search at an address given in it, climate, scenes, more datapoint types.
- **reference**: KNX Standard 03.08.04 (Tunneling) and 03.06.03 (cEMI)

## Testing

Unit tests: `cargo test --target <host triple> -p knx` in `plugins/`. Deterministic tests against a fake gateway and actuators: `cargo test -p runewatt-plugin-harness --test plugins knx::`
