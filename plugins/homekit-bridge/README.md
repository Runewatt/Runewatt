# HomeKit Bridge (Runewatt in Apple Home)

Shows the Runewatt entities you choose in Apple Home, so Siri, Home app scenes and Apple TV / HomePod automations can control them. Runewatt appears as a HomeKit bridge you add with a setup code.

- Package id: `runewatt.homekit_bridge`
- Domain: `homekit_bridge`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype (tested against the homekit controller plugin, not yet against an iPhone)
- **protocol**: HAP over IP, accessory side: pair-setup server (SRP-6a 3072/SHA-512 with the setup code, Ed25519 long-term keys, ChaCha20-Poly1305), pair-verify (X25519), encrypted HTTP (1024-byte frames, counter nonces), GET /accessories, GET/PUT /characteristics with ev subscriptions, POST /pairings (add/remove/list), EVENT/1.0 notifications
- **accessories**: one per entity, stable aids (rooms and scenes in the Home app survive restarts and config changes); light (on, brightness), switch, outlet, lock, window covering, garage door, temperature/humidity sensors, motion/occupancy/contact sensors, thermostat (°F entities converted), fan
- **security**: listening socket and mDNS record are host-owned (LAN clients only, host's own address); the bridge key never leaves the host keystore; one pair-setup at a time, backoff after 10 wrong codes, locked after 100; only admin controllers may add/remove pairings
- **setup**: homekit_bridge.pairing_info returns the 8-digit code and the X-HM:// QR payload; in the Home app: Add Accessory -> More options -> Runewatt Bridge
- **config** (0.2): `accessories` is a list with one entry per entity: `entity` (its entity id), `type` (`auto`, the default, works it out from the entity; or light, light_onoff, switch, outlet, lock, cover, garage, temperature, humidity, motion, occupancy, contact, thermostat, fan, fan_onoff) and `name` (what Apple Home calls it; empty uses the entity's name). For example `{"entity": "switch.coffee", "type": "outlet", "name": "Coffee Maker"}`
- **settings from 0.1**: the older `entities` list of `entity_id[:type[:Display Name]]` lines is still read alongside the new list; an entity in both takes the new list's type and name. The form shows the older setting only while it holds something. Accessory ids stay the same, so rooms and scenes in the Home app are kept when an entity moves to the new list
- **reference**: HomeKit Accessory Protocol (non-commercial spec); github.com/ikalchev/HAP-python; Home Assistant HomeKit Bridge integration

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins homekit_bridge::`
