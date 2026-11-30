# Amazon Alexa

Echo devices: announcements/TTS, media control, DND, sensors. SCAFFOLD.

- Package id: `dev.runewatt.examples.alexa`
- Domain: `alexa_smart_home` (was `alexa` in the prototype; `alexa` is a reserved domain)

## Notes

- **status**: scaffold
- **protocol**: No official API for controlling Echo devices. Mirror Home Assistant's core `alexa_devices` integration (aioamazondevices): Amazon sign-in with OTP + device registration -> refresh token; then alexa.amazon.com/api/... (devices-v2, behaviors/preview for announce/TTS, phoenix for smart-home state). Region-specific hosts.
- **contract**: fits v0.1 like ecobee: no-redirect fetch + plugin-managed cookie jar. Exposing Runewatt TO Alexa (Smart Home Skill) is a different feature: it needs inbound HTTPS from AWS Lambda, i.e. a host-level cloud relay, not a plugin capability.
- **risks**: Unofficial and rate-limited (HTTP 429 seen in the wild); Amazon changes it without notice.
- **reference**: github.com/chemelli74/aioamazondevices

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins contract::scaffolds` (the scaffold check in the contract suite)
