# JVC Projector

Control JVC D-ILA projectors (DLA-NZ/NX/RS series) over the LAN control port: power, input, picture mode, remote keys, light-source hours.

- Package id: `dev.runewatt.examples.jvc_projector`
- Domain: `jvc_projector`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype
- **protocol**: JVC D-ILA external command spec, TCP 20554, PJ_OK/PJREQ/PJACK handshake
- **contract**: needs runewatt:lan (raw LAN TCP)
- **reference**: github.com/SteveEasley/pyjvcprojector

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins jvc_projector::`
