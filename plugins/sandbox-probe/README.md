# Sandbox probe (test fixture)

Adversarial test plugin: tries to reach things runewatt:lan must never allow (metadata service, loopback via DNS, the router, the host itself, LAN scans, socket floods, swapped certificates). Never install this.

- Package id: `dev.runewatt.examples.sandbox_probe`
- Domain: `sandbox_probe`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: test fixture (adversarial)

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins lan_safety::` (it probes the LAN rules)
