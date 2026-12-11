# Permission clarity review (2026-12-11)

The Elgato plugin requests three distinct grants: browse `_elg._tcp.local.`, make HTTP
requests to discovered hosts, and make HTTP requests to hosts in its saved `hosts` config.
The last two used identical headings and repeated risk/optional labels. They now share
one heading with independently selectable target rows. Discovery has its own choices.

The same presentation groups repeated capabilities elsewhere, including cloud host scopes,
entity/service scopes, discovery methods and Bluetooth scan filters. Legacy LAN access stays
separate from modern LAN transport grants. Unknown capabilities retain their raw identifier
and high-risk fallback. No grant or backend permission check changed.

## What discovery establishes

`crates/runewatt-lan/src/session.rs` enforces discovery grants before asking the network:

- `browse_mdns` checks the exact granted service type, filters results by that type and local
  address policy, then remembers hostnames, addresses and advertised ports for that plugin.
- `search_ssdp` checks the exact granted search target and records matching local responders.
- UDP broadcast/multicast permissions can solicit a wider set of local replies. The session
  remembers eligible respondents during its bounded answer window.
- Discovery state belongs to the plugin session. There is no guest API that lets plugin code
  insert an arbitrary address into that state. It is not the server-wide network inventory.

These are network observations, not manufacturer or device identity verification. A local
peer can spoof announcements or name another destination; a broad granted search can produce
many results. Modern LAN connections still pass `check_lan_target`: the actual resolved
addresses, selected grant/port, host policy and rate limits are checked. Server addresses and
hard-blocked addresses are refused. A default gateway requires an explicit config target;
discovery does not grant router access. Explicit local-service bindings have their own checks.
The UI must not describe discovered hosts as authenticated or imply a narrow device set when
the permission allows broad searches.

## Validation

Existing LAN session tests cover discovery versus local services, gateway config grants,
UDP discovery and limits. Frontend checks cover separate target selection, exact grant keys,
required controls, mixed risks, protocols and port scopes. Approval still uses the original
grants and retains existing high-risk acknowledgment.
