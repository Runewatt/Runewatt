# SmartThings

Samsung SmartThings: every device on your SmartThings account (Samsung appliances, TVs, and partner devices like ecobee, locks and sensors), mapped by capability, through the official SmartThings API with OAuth.

- Package id: `dev.runewatt.examples.samsung_smartthings`
- Domain: `smartthings`

## Notes

- **status**: functional prototype
- **protocol**: OAuth 2.0 authorization code at api.smartthings.com/v1/oauth/{authorize,token} (Basic client auth, 24 h access tokens, rotating refresh tokens); GET /v1/devices (paged), /v1/devices/{id}/status; POST /v1/devices/{id}/commands
- **contract**: fits frozen v0.1 (HTTPS to one allowlisted host). Real-time updates would use SmartThings subscriptions, which need an inbound webhook (host callback feature); polls for now.
- **reference**: developer.smartthings.com/docs/service-integrations/oauth

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins smartthings::`
