# IR Blasters

Infrared over the network with Global Caché iTach (and GC-100) and Broadlink RM blasters. Send codes in any common format, learn codes with a Broadlink, and get a button for every command.

- Package id: `dev.runewatt.examples.ir`
- Domain: `ir`. Services: `ir.send_code` (any code, nothing to set up first), `ir.convert` (a code in every format, sends nothing), `ir.list_commands`, `ir.scan`
- Needs the `runewatt:lan@0.1.0` and `runewatt:udp@0.1.0` extensions (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))

## Codes

The `codes` setting holds a section per device, then one command per line:

```text
[Living room TV] 192.168.1.90 1:3
power = NEC:0x04:0x08
volume_up = 0000 006D 0022 0002 0157 00AC ...

[Soundbar]
power = JgBQAAABKJMSExI3EhMSExITEhMS...
```

After the device name come, both optional, the blaster to send with (its address, name or MAC; the first blaster otherwise) and the iTach connector (`module:port`). A code can be:

- Pronto hex (learned codes, `0000 ...`)
- a Global Caché `sendir` line (compressed ones too)
- a Broadlink packet in base64 (`JgA...`) or hex (`2600...`)
- a protocol code: `NEC:0x04:0x08`, `NECext`, `NEC42`, `Samsung32`, `SIRC`/`Sony12`, `SIRC15`, `SIRC20`, `RC5`, `RC5X`, `RC6`, `RCA`, `Panasonic`, `JVC`. Addresses and commands follow the Flipper Zero conventions, so codes from `.ir` files work as they are.
- raw timings in µs: `38000: +9000 -4500 +560 -560 ...`

## Entities

- A `remote` per blaster. `remote.send_command` takes `command` (a name, a list of names, or a code), `device`, `num_repeats`, `delay_secs` and `hold_secs`. `remote.learn_command` (Broadlink only) takes `device` and `command`: press the button on the real remote within 30 seconds of the blaster's light coming on. Each learned code fires an `ir_command_learned` event. `remote.delete_command` removes learned codes.
- A `button` per command, for dashboards and voice.

## Notes

- **status**: functional prototype. Not tried on real blasters yet.
- **protocol**: iTach: TCP 4998, carriage-return lines (`getdevices`, `getversion`, `sendir,1:1,<id>,<freq>,<repeat>,<offset>,<on>,<off>,...` answered `completeir`). Broadlink: UDP 80, a hello to find devices and an auth exchange (0x65) that hands out a session key, then AES-128-CBC command packets (0x6A); RM4-era models put a length in front of each command.
- **contract**: `lan:tcp:{config.itach_hosts}:4998`; `lan:udp-broadcast:80` to find Broadlink devices, then `lan:udp:{discovered}:80`; `lan:udp:{config.broadlink_hosts}:80` for addresses typed in. Codes are read and written by the `runewatt-ir` crate in this repository.
- **reference**: Global Caché "Unified TCP API"; github.com/mjg59/python-broadlink (MIT)

## Testing

Deterministic tests against a fake iTach and a fake Broadlink: `cargo test -p runewatt-plugin-harness --test plugins ir::`
