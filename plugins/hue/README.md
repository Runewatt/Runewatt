# Philips Hue

Philips Hue lights through the bridge's local CLIP v2 API: on/off, brightness, color temperature, xy/RGB color, transitions. Finds the bridge by mDNS and pairs with the link button.

- Package id: `dev.runewatt.examples.hue`
- Domain: `hue_bridge` (was `hue` in the prototype; `hue` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype (lights; groups/scenes/sensors next)
- **protocol**: CLIP v2: GET/PUT https://<bridge>/clip/v2/resource/light, header hue-application-key; pairing POST /api with generateclientkey
- **contract**: needs runewatt:lan (LAN HTTPS with a non-public certificate). Uses trust-on-first-use; upgrade path is ca-pem(Signify root) + server-name = bridge id. Polls because the SSE event stream needs a streaming read.
- **reference**: developers.meethue.com CLIP v2; github.com/home-assistant-libs/aiohue

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins hue::`
