# UniFi Network

Runewatt 0.7.15 and later continue installation into the shared setup panel. Enter or
replace credentials there, save, and use **Test connection** to see the current result.
Saving keeps the panel open; existing API keys stay hidden and are preserved when omitted.

Local device status, client presence, supported device restart buttons and PoE power-cycle controls through the
Network Integration API. Included in the catalog starting with Runewatt v0.7.10.

## Setup

1. In UniFi Network, open **Integrations** (under **Control Plane** on some versions)
   and create a local Network API key. A cloud Site Manager key is not a substitute.
   The installed Network version must offer the Integration API.
2. Enter the controller hostname or IP in Runewatt, optionally with a port. Use
   `192.168.1.2:8443` for a traditional self-hosted Network Server; UniFi OS consoles
   normally use port 443. Enter the address without `https://` or a path.
3. Leave controller type on Auto. It probes the UniFi OS route, then the Network
   Server route only if the first route returns 404. It does not fall back on an
   authentication failure or send credentials through a redirect.
4. A single accessible site is selected automatically. With several sites, enter
   the exact site name or ID. The connection sensor and `unifi_network.list_sites`
   show available names/IDs; a duplicate name requires the ID.
5. Call `unifi_network.test_connection` to check access and refresh inventory. A
   successful response names the selected site and counts devices/connected clients.
   Installing alone does not prove a connection. The connection sensor shows errors
   and periodic polling recovers when access returns. Change the API key in settings
   to recover from a revoked or replaced key.

The controller receives local HTTPS requests scoped to the configured host. The host
pins its certificate on first use; changed certificates must be resolved through the
host's trust controls. Gateway/self-host network policy still applies. A controller
running on the Runewatt server itself is subject to the host's self-access restriction.

## Behavior

- Device status sensors include model, firmware, IP and MAC addresses. Supported
  devices have Restart buttons; offline devices cannot be restarted. A successful
  request means the controller accepted it, not that the reboot finished. Commands
  are never retried automatically. Removed devices lose their entities and controls.
- PoE power-cycle buttons appear for ports reported by supported, online devices.
  Port details load incrementally, one device per second after an inventory refresh.
  Disabled PoE or unknown power state makes the button unavailable. Every press reads
  fresh device identity and port capability before sending `POWER_CYCLE`; it interrupts
  power to that port's connected equipment. Acceptance does not prove equipment restarted.
  Cached controls return unavailable after restart and commands are never replayed.
  A missing/failed port API leaves port controls unavailable without changing client
  presence. Port inventories are bounded to 128 ports per device and 256 PoE controls;
  oversized or malformed responses fail visibly. Missing PoE data never creates a control.
- Clients use `home`/`not_home` with router presence. A failed, malformed, duplicate
  or inconsistent paginated response produces `unavailable`, never inferred absence.
  Only complete inventories update presence. Polling defaults to 30 seconds.
- Client MAC addresses provide stable identity even if session IDs/IPs change.
  VPN/Teleport sessions without MACs use the controller's ID. Known clients persist
  across plugin restarts, scoped to controller and site. A private/randomized MAC is
  a different identity; presence is network connectivity, not physical occupancy.
- Cached devices and clients are restored unavailable until a complete refresh succeeds.
  Changing controller/site or the tracked-MAC filter then removes the old resources;
  a failed new connection preserves unavailable inventory. Devices deleted during downtime
  are reconciled too, including registry entries left by packages before 0.1.1 that never
  cached device records. A successful complete inventory removes only this plugin's stale
  entries; it keeps known offline clients, user customizations and shared devices. No refresh
  against the old controller is required. This uses `runewatt:inventory@0.1.0` and requires
  Runewatt 0.7.21 or later.
- Set Tracked MAC addresses to restrict presence tracking. An empty list tracks all
  connected clients, including VPNs. Each inventory/history is bounded to 1000 entries;
  oversized or shifting pages fail visibly rather than truncate silently.
- `unifi_network.list_sites` and `unifi_network.test_connection` are read-only actions.
  Restart uses the normal `button.press` action on one owned restart button.

## Limits and verification

Automatic controller *address* discovery, push events, PoE enable/disable, Wi-Fi controls,
and legacy username/password sessions are not implemented (UniFi Protect has its own
plugin, `unifi-protect`). None are
advertised as controls. API keys do not create an expiring login session; rejection,
rotation and retry recovery are tested. Live hardware verification remains outstanding.

PoE follows the official Network 10.6.102 `getAdoptedDeviceDetails` and
`executePortAction` contract, retrieved 2026-12-12. The downloaded OpenAPI schema SHA-256
is `619ba96a14767ab1de4c9eafd5a7cf81469e40f727846c359baf11ec7307f2da`.
Fixtures cover identity mismatch, disabled/unknown ports, duplicate/oversized inventories,
request rejection, controller changes, outage recovery and restart without replay.

Protocol tests cover UniFi OS and Network Server routes, explicit ports, site selection,
pagination, presence/restart persistence, authentication and server failures, malformed
responses, device removal, control acknowledgment and LAN permissions:

`cargo test -p runewatt-plugin-harness --test plugins unifi::`

References: [official local API setup](https://help.ui.com/hc/en-us/articles/30076656117655-Getting-Started-with-the-Official-UniFi-API),
[Network OpenAPI schema](https://developer.ui.com/network/v10.6.102/openapi.json),
[local controller addresses](https://help.ui.com/hc/en-us/articles/28457353760919-UniFi-Local-Management).
