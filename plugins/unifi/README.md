# UniFi Network

UniFi Network via the official Integration API: client presence (device_tracker), device status, WLAN/port controls. SCAFFOLD.

- Package id: `dev.runewatt.examples.unifi`
- Domain: `unifi_network` (was `unifi` in the prototype; `unifi` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: scaffold (next up: closest to functional of the scaffolds)
- **protocol**: GET https://<console>/proxy/network/integration/v1/sites, /sites/{siteId}/devices, /sites/{siteId}/clients with header X-API-KEY. Paginated (offset/limit). Protect uses /proxy/protect/integration/v1 with the same key.
- **contract**: needs runewatt:lan (LAN HTTPS, self-signed cert -> trust-on-first-use or cert-sha256 pin). Live events come from the legacy websocket (wss://<console>/proxy/network/wss/s/default/events) which needs a websocket client; poll until then.
- **reference**: developer.ui.com; HA unifi integration

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins contract::scaffolds` (the scaffold check in the contract suite)
