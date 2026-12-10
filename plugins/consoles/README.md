# Game Consoles

PlayStation 4 and 5, Xbox One and Series, and computers running Steam (Steam Decks included) as media players: on, in rest mode or off, and the game being played. Finds them on the network by themselves, or uses the addresses you enter. Turns an Xbox on, and a computer running Steam with Wake-on-LAN.

- Package id: `dev.runewatt.examples.consoles`
- Domain: `consoles` (service `consoles.scan` asks the network again and says what answered)
- Needs the `runewatt:udp@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))

## Notes

- **status**: functional prototype. Not tried on real consoles yet.
- **protocol**: each console's own discovery request, the same ones the server's network scan sends (shared crate `runewatt-consoles`). PlayStations answer `SRCH * HTTP/1.1` on UDP 987 (PS4) and 9302 (PS5) with `200 Ok` when on or `620 Server Standby` in rest mode, plus the running title. Xboxes answer a discovery request on UDP 5050 with their name and a certificate whose subject is the console's Live ID. Steam answers its in-home streaming discovery on UDP 27036 with the host name, whether a game is running, whether the screen is locked, and whether it's a Steam Deck.
- **power**: an Xbox is turned on with its power-on packet (the Live ID from its certificate), sent five times to its address and broadcast; this works only when the Xbox is set to "Sleep" (instant-on), not "Shut down". A PlayStation can only be woken by an app registered for remote play with it, which this plugin isn't, so turning one on says so. Steam reports its computer's MAC addresses (shown as `mac_addresses`, kept while it's off); type one into "Wake-on-LAN MAC addresses" and turning the computer on sends it a magic packet. Wake-on-LAN has to be on in the computer's firmware and network card settings, and it usually only works over a wired connection.
- **states**: `on`, `playing` (with `media_title` and `app_name`), `standby` for a PlayStation in rest mode, and `off` after three polls without an answer. Consoles found once are kept across restarts and come back as `off` until they answer.
- **contract**: `lan:udp-broadcast:987`, `:9302`, `:5050` and `:27036` to find consoles, `lan:udp:{discovered}` on the same ports to ask found consoles again (and turn an Xbox on), `lan:udp:{config.hosts}` on all four ports for addresses typed in, `lan:wol:{config.wake_macs}` to wake only the MACs typed in. Consoles don't push changes, so it polls (every 30 s by default). A plugin may send six broadcasts a minute and a round takes four, so the whole network is asked at start, on `consoles.scan` (at most once a minute) and every five minutes; polls in between ask the consoles already found at their own addresses.
- **settings**: `hosts` (addresses to ask besides the broadcast), `discover` (broadcast, on by default), `steam_pcs` (include Steam computers that aren't Steam Decks, on by default), `poll_seconds`.

## Testing

Deterministic tests against fake consoles: `cargo test -p runewatt-plugin-harness --test plugins consoles::`
