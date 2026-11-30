# HomeKit (controller)

Pair and control HomeKit (HAP over IP) accessories locally, with no Apple hub: thermostats (incl. ecobee), sensors, lights, switches, outlets, locks, window coverings and fans, with live event updates.

- Package id: `dev.runewatt.examples.homekit`
- Domain: `hap_controller` (was `homekit` in the prototype; `homekit` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype (HAP over IP; BLE and Thread accessories need a host Bluetooth/Thread capability)
- **protocol**: mDNS _hap._tcp; pair-setup (SRP-6a, 3072-bit group, SHA-512; Ed25519 long-term keys; ChaCha20-Poly1305), pair-verify (X25519 + HKDF-SHA512), encrypted HTTP sessions (1024-byte frames, length as AAD), GET /accessories, GET/PUT /characteristics, EVENT/1.0 notifications
- **contract**: needs runewatt:lan: tcp to the discovered port, and keystore ed25519 signing (the controller's long-term key, which controls every paired accessory, never enters the plugin)
- **setup**: remove the accessory from Apple Home first (an accessory accepts one admin pairing flow), then homekit.discover and homekit.pair {id, setup_code}
- **reference**: HomeKit Accessory Protocol (non-commercial spec); github.com/Jc2k/aiohomekit; github.com/homebridge/fast-srp

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins homekit::`
