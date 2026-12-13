# Lutron Caséta

Not included in the normal catalog: the release build currently lacks the real LAP
pairing credential. Its placeholder passes fake-device tests but cannot pair with a
Smart Bridge. A reproducible build/setup path is tracked in [TODO.md](../../TODO.md).

Lutron Caséta Smart Bridge (and Smart Bridge Pro) over its local LEAP API: dimmers, switches, fans, shades, occupancy sensors and Pico remotes, with instant updates. Pairs with the button on the bridge.

- Package id: `runewatt.lutron`
- Domain: `lutron`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype (Caséta; RA3/HomeWorks QSX share LEAP but use areas/control stations differently)
- **protocol**: LEAP: newline JSON over TLS. Pairing on 8083 with Lutron's published LAP credential + button press, CSR signed by the bridge; control on 8081 with our own certificate. Zone status pushed unsolicited; Pico buttons via SubscribeRequest /button/<id>/status/event.
- **contract**: needs runewatt:lan tcp+TLS with keystore client identities: our RSA key is generated and held by the host; the plugin only sees the CSR and certificate. Push updates use a long-lived connection drained every second (WASI 0.3 streams would remove the timer).
- **found on the network**: by its `_lutron._tcp` announcement, or by its HomeKit one (`_hap._tcp` named "Smart Bridge…" or "Lutron…"), which some bridges send without the first
- **setup**: run scripts/fetch-lutron-lap.sh once before building, then call lutron.pair and press the bridge's button
- **reference**: github.com/gurumitts/pylutron-caseta

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins lutron::`
