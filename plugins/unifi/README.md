# UniFi Network

Nonfunctional development preview, excluded from the bundled and online catalogs.
It only registers a diagnostic status sensor. Controller authentication, discovery,
presence and controls are not implemented. It asks for no credentials or network access.

- Package id: `runewatt.unifi`
- Domain: `unifi_network` (was `unifi` in the prototype; `unifi` is a reserved domain)
- The eventual controller implementation will need the LAN extension; this preview does not.

## Notes

- **status**: scaffold (next up: closest to functional of the scaffolds)
- **protocol**: GET https://<console>/proxy/network/integration/v1/sites, /sites/{siteId}/devices, /sites/{siteId}/clients with header X-API-KEY. Paginated (offset/limit). Protect uses /proxy/protect/integration/v1 with the same key.
- **contract**: needs runewatt:lan (LAN HTTPS, self-signed cert -> trust-on-first-use or cert-sha256 pin). Live events come from the legacy websocket (wss://<console>/proxy/network/wss/s/default/events) which needs a websocket client; poll until then.
- **reference**: developer.ui.com; HA unifi integration

## Testing

Preview contract check: `cargo test -p runewatt-plugin-harness --test plugins contract::scaffolds`.
This checks its status sensor and lack of credential/access requests; it is not a controller protocol test.
