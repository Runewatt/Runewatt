# Sonos

Sonos speakers over their local UPnP API: play/pause/stop/skip, volume and mute, now-playing title/artist/album/art. Finds players by SSDP.

- Package id: `runewatt.sonos`
- Domain: `sonos_upnp` (was `sonos` in the prototype; `sonos` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype (per-player control; grouping/queue/favorites next)
- **protocol**: UPnP SOAP to http://<ip>:1400 (AVTransport, RenderingControl), device_description.xml for room names, SSDP ZonePlayer discovery
- **bonded speakers**: a home theater's sub and surrounds answer SSDP like players but refuse every command; ZoneGroupTopology's GetZoneGroupState names them (Satellite, or Invisible="1"), and they are left out
- **contract**: needs runewatt:lan (plain HTTP on the LAN, SSDP). Real Sonos integrations also use UPnP GENA event subscriptions (inbound HTTP NOTIFY callbacks), which the `listener` interface of runewatt:lan can now take; this prototype still polls.
- **reference**: github.com/SoCo/SoCo

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins sonos::`
