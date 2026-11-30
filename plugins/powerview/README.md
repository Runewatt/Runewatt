# Hunter Douglas PowerView

Hunter Douglas / Luxaflex PowerView shades through the local hub (Gen 2) or gateway (Gen 3): open, close, position, stop, battery.

- Package id: `dev.runewatt.examples.powerview`
- Domain: `powerview`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype (shades; scenes next)
- **protocol**: Gen 2: GET/PUT /api/shades[/id] posKind1/position1 0-65535, names base64. Gen 3: GET /home/shades, PUT /home/shades/positions?ids= {positions:{primary:0..1}}, PUT /home/shades/stop?ids=
- **contract**: needs runewatt:lan (plain HTTP to a LAN host)
- **caveat**: Gen 3 multi-gateway homes: only the primary gateway answers /home/*
- **reference**: github.com/sander76/aio-powerview-api

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins powerview::`
