# HomeKit Bridge (Runewatt in Apple Home)

Shows the Runewatt entities you choose in Apple Home, so Siri, Home app scenes and Apple TV / HomePod automations can control them. Runewatt appears as a HomeKit bridge you add with a setup code.

- Package id: `dev.runewatt.examples.homekit_bridge`
- Domain: `homekit_bridge`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype (tested against the homekit controller plugin, not yet against an iPhone)
- **protocol**: HAP over IP, accessory side: pair-setup server (SRP-6a 3072/SHA-512 with the setup code, Ed25519 long-term keys, ChaCha20-Poly1305), pair-verify (X25519), encrypted HTTP (1024-byte frames, counter nonces), GET /accessories, GET/PUT /characteristics with ev subscriptions, POST /pairings (add/remove/list), EVENT/1.0 notifications
- **accessories**: one per entity, stable aids (rooms and scenes in the Home app survive restarts and config changes); light (on, brightness), switch, outlet, lock, window covering, garage door, temperature/humidity sensors, motion/occupancy/contact sensors, thermostat (°F entities converted), fan
- **security**: listening socket and mDNS record are host-owned (LAN clients only, host's own address); the bridge key never leaves the host keystore; one pair-setup at a time, backoff after 10 wrong codes, locked after 100; only admin controllers may add/remove pairings
- **setup**: homekit_bridge.pairing_info returns the 8-digit code and the X-HM:// QR payload; in the Home app: Add Accessory -> More options -> Runewatt Bridge
- **config**: `entities` is a list of strings: `entity_id`, `entity_id:type` or `entity_id:type:Display Name` (for example `switch.coffee:outlet:Coffee Maker`). Types: light, switch, outlet, lock, cover, garage, temperature, humidity, motion, occupancy, contact, thermostat, fan
- **reference**: HomeKit Accessory Protocol (non-commercial spec); github.com/ikalchev/HAP-python; Home Assistant HomeKit Bridge integration

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins homekit_bridge::`
