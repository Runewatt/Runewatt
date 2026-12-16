# Catalog audit — 2026-12-11

The v0.7.9 audit covered the 73 integrations previously in `release-plugins.json`:
manifest claims, status-only implementation patterns, protocol-test coverage and release
build prerequisites. It found two status-only scaffolds and one release-build blocker.
The audit reduced the catalog to 70 integrations and two themes. v0.7.10 restores UniFi
with a real local API implementation and protocol/error-path tests: 71 integrations and two themes.
v0.7.27 adds Open-Meteo after protocol, setup, real-server and live free-endpoint checks:
72 integrations and two themes. Paid-account verification remains outstanding.
v0.7.29 adds read-only CalDAV after protocol and live Radicale recurrence checks:
73 integrations and two themes. Other CalDAV services remain unverified.
v0.7.30 adds CalDAV Tasks after Wasm, API, setup, UI and live Radicale CRUD/conflict checks:
74 integrations and two themes. Other CalDAV task services remain unverified.
The current update admits Miele's read-only official API monitor: 75 integrations and
two themes. Shared setup supports a state-checked browser sign-in handoff, device selection,
and token refresh. Seven deterministic WASM tests cover protocol/error paths and completion
automations; live Miele account and household dishwasher verification remain outstanding.
Automatic callback capture and immediate SSE updates are not claimed.
LG ThinQ laundry polling follows with personal-token/country setup and ten Wasm
protocol/automation tests: 76 integrations and two themes. Model profiles determine
readable properties; push notifications and household-model verification remain open.
Sub-Zero/Wolf/Cove remains withheld despite a tested read-only monitor and ordinary
email/password/SMS setup: CAPTCHA/federated/additional challenge flows and real owner
account/model validation remain incomplete. Ten protocol tests do not imply hardware parity.
Twinkly joins with sign-in, light control, effects and discovery tested against a fake light,
and its read-only and sign-in requests checked against a real 600-LED string: 77 integrations.
Changing a real light's state remains unverified.
Server management (Redfish) follows with session or Basic login, buttons for only the reset
types a BMC allows (forced ones behind a setting) and harness tests against a fake BMC:
78 integrations and two themes. A real Supermicro BMC was checked without signing in (service
root, SSDP, `$metadata`); readings and buttons behind a login remain unverified on hardware.
UniFi Protect follows as its own plugin: local Integration API cameras, detections, doorbell
device triggers, floodlights, sensors and chimes, with ten protocol tests against a fake
console built from the official schema: 79 integrations and two themes. Live-console
verification remains open.
Night sky forecast follows: darkness and Moon computed locally, clouds from Open-Meteo or
the owner's meteoblue key, optional 7Timer! seeing, and a per-night observing score, with
astronomy checked against published values and seven tests against fake providers:
80 integrations and two themes. A real meteoblue key remains untested.
X-Sense follows: SWS51 water leak detectors on an SBS50 base station through the X-Sense
cloud (Cognito SRP sign-in, signed AWS IoT shadow reads, and shadow updates pushed over MQTT
on a presigned WebSocket), with 13 tests against a fake cloud that checks the SRP proof, the
app API's request signatures, SigV4 and every presigned WebSocket URL:
81 integrations and two themes. A real X-Sense account and kit remain untested.
Pushover follows: notifications through the Pushover message API with priorities, emergency
retry limits, sounds, devices and links, validated before sending, with five tests against a
fake Pushover API: 82 integrations and two themes. A live Pushover account remains untested.
Gotify follows: notifications to a self-hosted internet or local Gotify server, with the
token in a header, a public health check and seven tests against fake servers:
83 integrations and two themes. A live Gotify server remains untested.
OpenWrt follows: who is home from the Wi-Fi stations of OpenWrt routers and access points
over ubus JSON-RPC (rpcd login, iwinfo or hostapd, DHCP leases for names), with native unit
tests over answers in OpenWrt 23.05's formats: 84 integrations and two themes. A real router
remains untested. FRITZ!Box follows: who is home from the box's host table, the internet
connection and an optional guest Wi-Fi switch over TR-064 (digest auth, SOAP), with native unit
tests over answers in FRITZ!OS 7's formats: 85 integrations and two themes. A real FRITZ!Box
remains untested.
Email follows: plain-text email through an internet or local SMTP server, sent by the host
over `runewatt:smtp` (TLS required except for a LAN relay without a login), with six tests
against a fake mail server: 86 integrations and two themes. Live mail providers remain
untested.
Calendar feeds (iCal) follow: subscribed .ics addresses become read-only calendars, with
recurrence, overrides and timezones expanded locally, fixture-feed unit tests and harness
tests against a fake feed server (conditional refreshes, backoff, secret addresses kept out of
errors and storage): 87 integrations and two themes. Real hosted feeds remain untested.
Google Cast follows: a media player for each Chromecast, Google TV, Nest speaker, Cast TV and
speaker group over CASTV2 (TLS to port 8009, framed protobuf with JSON payloads), playing URLs
and spoken announcements through the Default Media Receiver, with native unit tests of the
framing and status parsing and harness tests against a fake Cast device: 88 integrations and
two themes. Real Cast devices remain untested. Devices replace their self-signed certificate
every few days; the `lan:tls:repin` capability (v0.9.31) lets the host follow that.
Spotify follows: a media player for Spotify Connect over Spotify's Web API, signed in with the
owner's own developer app (Authorization Code with PKCE), with playlists and search on a plugin
page, native unit tests and harness tests against a fake Spotify: 89 integrations and two
themes. Playback commands need Spotify Premium. A live Spotify account remains untested.
Subsonic follows: search and browsing of a self-hosted Subsonic or OpenSubsonic music library
on a plugin page, with API key or token sign-in (never the password), a speaker choice, library
and now-playing sensors, playing on speakers through the server's media relay
(`runewatt:media-relay@0.1.0`, so a speaker never sees the server's sign-in), native unit tests
and harness tests against a fake Subsonic server: 90 integrations and two themes. A live server
remains untested.
Apple TV follows: a media player and a remote for each Apple TV over the Companion protocol
(mDNS discovery, PIN pair-setup, pair-verify and ChaCha20-Poly1305 sessions, OPACK messages),
with native unit tests and harness tests against a fake Apple TV: 91 integrations and two
themes. It does not show what is playing (that needs AirPlay). Real Apple TVs remain untested.
Solar and home batteries follow: Enphase IQ Gateway (local HTTPS with Enlighten tokens fetched,
renewed or pasted), SolarEdge (Modbus TCP and SunSpec, sharing the Modbus plugin's protocol code,
with StorEdge batteries) and Tesla Powerwall 2 and Powerwall+ (the gateway's local API), each with
kWh totals for the Energy page, native unit tests and harness tests against fakes. Real gateways and inverters remain untested; Powerwall 3 has no local API.

Forecast.Solar follows: a solar production forecast for up to four arrays from Forecast.Solar's
free public API at the home's location, kept within its request limit, with native unit tests
of a real answer and harness tests against a fake API. The
answer format was checked once against the live API; the rest is tested against the fake.

Smart locks by brand follow: Nuki over the official local Bridge HTTP API (hashed-token
requests, push through the bridge's callback when the listen permission is allowed), and
August / Yale Access and Schlage through their unofficial cloud APIs, with lock, unlock (and
unlatch for Nuki), jammed, battery, door and named activity in the logbook. Unlocking stays a
sensitive action with an optional unlock code. Native unit tests and harness tests against a
fake bridge and fake clouds. Real bridges, accounts and locks
remain untested.

Robot vacuums follow: Roborock robots over the local protocol (TCP 58867, "1.0" and L01
framing with the local key, which the plugin reads from the Roborock account after an emailed
code, or which is entered by hand), and iRobot Roomba and Braava robots over local MQTT on TLS
8883 (the password read from the robot while its Home button is held, or from the iRobot
account), with controls, suction, room cleaning, battery, status and error sensors, native
unit tests and harness tests against fake robots and clouds: 100 integrations and two themes.
Real robots and the live clouds remain untested.

Tesla follows: cars through the owner's own Tesla Fleet API app, with the app's public key
served at the well-known address Tesla checks, polling that never wakes a sleeping car, and
commands signed in Tesla's vehicle command protocol, with native unit tests against the
protocol's published test vectors and harness tests against a fake Fleet API and a fake car:
101 integrations and two themes. A real Tesla account and car remain untested.

| Initially withheld integration | Audit evidence | Requirement to return / current status |
|---|---|---|
| Alexa | Its implementation only registers `scaffold-status`; no sign-in, discovery or commands exist. | Working account setup and device operations, with protocol/error-path tests. |
| UniFi | Its implementation only registers `scaffold-status`; no controller requests exist. | Restored in v0.7.10: API-key setup, route/site detection, device/client data, presence and supported restart controls. Address discovery and live-hardware verification remain open. |
| Lutron | `build.rs` embeds placeholder LAP credentials when assets are absent. The release Dockerfile and `release.py` do not supply them. The real pairing path refuses this build; fake tests accept it. | A reproducible, verified credential build or setup path, tested independently of the fake's placeholder acceptance. |

Alexa remains a development preview in the source tree, requests no credentials/network
access, and is excluded from the catalog. UniFi now requests only its configured controller. Lutron retains its
development implementation and instructions. Nothing here uninstalls an existing package,
deletes its settings, revokes its signatures or removes legacy ID migrations.

`plugins/release_catalog.py` applies the admission list to both release packaging and online
publishing. Old archives are filtered by each package's manifest ID before signing or upload;
a filename cannot make a withdrawn package eligible. Restored integrations can require a
minimum package version: UniFi requires 0.1.0, so older scaffold archives stay excluded.
SmartThings requires 0.3.0 so archives with the incorrect OAuth endpoint paths cannot
be republished as working setup packages.
Tests cover exclusions, minimum versions, accidental
reintroduction, old archives, duplicate identities and an empty result.

The remaining entries have implemented data/control paths and protocol tests; they are not
status-only scaffolds. This audit is not a claim of live-hardware verification or complete
feature parity. Hue groups/scenes and recoverable pairing landed in v0.7.12, and sensor readings
in v0.7.13, with button/rotary actions and push updates in v0.7.14; advanced MQTT discovery,
Matrix encryption and shared setup/prerequisite detection remain on [TODO.md](../TODO.md).
Bluetooth needs an adapter, Matter needs a Matter Server (and Thread needs a border router),
Z-Wave needs Z-Wave JS, and backup providers need their documented accounts/servers.

The inventory below links implementation entrypoints and the relevant test modules. Notification
providers share a test module; the preview module tests only status/contract behavior.


| Integration source | Test module | Catalog |
|---|---|---|
| [adguard](../plugins/adguard/src/lib.rs) | [adguard](../crates/runewatt-plugin-harness/tests/plugins/adguard.rs) | Included |
| [alexa](../plugins/alexa/src/lib.rs) | [contract](../crates/runewatt-plugin-harness/tests/plugins/contract.rs) | Withheld |
| [apple-tv](../plugins/apple-tv/src/lib.rs) | [apple_tv](../crates/runewatt-plugin-harness/tests/plugins/apple_tv.rs) | Included; real Apple TV verification outstanding |
| [august](../plugins/august/src/lib.rs) | [august](../crates/runewatt-plugin-harness/tests/plugins/august.rs) | Included; unofficial cloud API, live account and lock verification outstanding |
| [awair](../plugins/awair/src/lib.rs) | [awair](../crates/runewatt-plugin-harness/tests/plugins/awair.rs) | Included |
| [bacnet](../plugins/bacnet/src/lib.rs) | [bacnet](../crates/runewatt-plugin-harness/tests/plugins/bacnet.rs) | Included |
| [ble-sensors](../plugins/ble-sensors/src/lib.rs) | [ble_sensors](../crates/runewatt-plugin-harness/tests/plugins/ble_sensors.rs) | Included |
| [bond](../plugins/bond/src/lib.rs) | [bond](../crates/runewatt-plugin-harness/tests/plugins/bond.rs) | Included |
| [bravia](../plugins/bravia/src/lib.rs) | [bravia](../crates/runewatt-plugin-harness/tests/plugins/bravia.rs) | Included |
| [bthome](../plugins/bthome/src/lib.rs) | [bthome](../crates/runewatt-plugin-harness/tests/plugins/bthome.rs) | Included |
| [consoles](../plugins/consoles/src/lib.rs) | [consoles](../crates/runewatt-plugin-harness/tests/plugins/consoles.rs) | Included |
| [daikin](../plugins/daikin/src/lib.rs) | [daikin](../crates/runewatt-plugin-harness/tests/plugins/daikin.rs) | Included |
| [denon-avr](../plugins/denon-avr/src/lib.rs) | [denon_avr](../crates/runewatt-plugin-harness/tests/plugins/denon_avr.rs) | Included |
| [discord](../plugins/discord/src/lib.rs) | [notifications](../crates/runewatt-plugin-harness/tests/plugins/notifications.rs) | Included |
| [dropbox](../plugins/dropbox/src/lib.rs) | [dropbox](../crates/runewatt-plugin-harness/tests/plugins/dropbox.rs) | Included |
| [ecobee](../plugins/ecobee/src/lib.rs) | [ecobee](../crates/runewatt-plugin-harness/tests/plugins/ecobee.rs) | Included |
| [ecowitt](../plugins/ecowitt/src/lib.rs) | [ecowitt](../crates/runewatt-plugin-harness/tests/plugins/ecowitt.rs) | Included |
| [elgato](../plugins/elgato/src/lib.rs) | [elgato](../crates/runewatt-plugin-harness/tests/plugins/elgato.rs) | Included |
| [enphase](../plugins/enphase/src/lib.rs) | [enphase](../crates/runewatt-plugin-harness/tests/plugins/enphase.rs) | Included; live gateway and Enlighten verification outstanding |
| [email](../plugins/email/src/lib.rs) | [email](../crates/runewatt-plugin-harness/tests/plugins/email.rs) | Included; live mail provider verification outstanding |
| [esphome](../plugins/esphome/src/lib.rs) | [esphome](../crates/runewatt-plugin-harness/tests/plugins/esphome.rs) | Included |
| [fritzbox](../plugins/fritzbox/src/lib.rs) | [native unit tests](../plugins/fritzbox/src/tr064.rs) | Included; live FRITZ!Box verification outstanding |
| [forecast-solar](../plugins/forecast-solar/src/lib.rs) | [forecast_solar](../crates/runewatt-plugin-harness/tests/plugins/forecast_solar.rs) | Included; answer format checked once against the live API |
| [frigate](../plugins/frigate/src/lib.rs) | [frigate](../crates/runewatt-plugin-harness/tests/plugins/frigate.rs) | Included |
| [fronius](../plugins/fronius/src/lib.rs) | [fronius](../crates/runewatt-plugin-harness/tests/plugins/fronius.rs) | Included |
| [google-cast](../plugins/google-cast/src/lib.rs) | [google_cast](../crates/runewatt-plugin-harness/tests/plugins/google_cast.rs) | Included; live Cast device verification outstanding |
| [google-drive](../plugins/google-drive/src/lib.rs) | [google_drive](../crates/runewatt-plugin-harness/tests/plugins/google_drive.rs) | Included |
| [gotify](../plugins/gotify/src/lib.rs) | [gotify](../crates/runewatt-plugin-harness/tests/plugins/gotify.rs) | Included; live server verification outstanding |
| [govee](../plugins/govee/src/lib.rs) | [govee](../crates/runewatt-plugin-harness/tests/plugins/govee.rs) | Included |
| [heos](../plugins/heos/src/lib.rs) | [heos](../crates/runewatt-plugin-harness/tests/plugins/heos.rs) | Included |
| [homekit](../plugins/homekit/src/lib.rs) | [homekit](../crates/runewatt-plugin-harness/tests/plugins/homekit.rs) | Included |
| [homekit-bridge](../plugins/homekit-bridge/src/lib.rs) | [homekit_bridge](../crates/runewatt-plugin-harness/tests/plugins/homekit_bridge.rs) | Included |
| [hue](../plugins/hue/src/lib.rs) | [hue](../crates/runewatt-plugin-harness/tests/plugins/hue.rs) | Included |
| [iaqualink](../plugins/iaqualink/src/lib.rs) | [iaqualink](../crates/runewatt-plugin-harness/tests/plugins/iaqualink.rs) | Included |
| [ipp](../plugins/ipp/src/lib.rs) | [ipp](../crates/runewatt-plugin-harness/tests/plugins/ipp.rs) | Included |
| [ir](../plugins/ir/src/lib.rs) | [ir](../crates/runewatt-plugin-harness/tests/plugins/ir.rs) | Included |
| [jellyfin](../plugins/jellyfin/src/lib.rs) | [jellyfin](../crates/runewatt-plugin-harness/tests/plugins/jellyfin.rs) | Included |
| [jvc-projector](../plugins/jvc-projector/src/lib.rs) | [jvc_projector](../crates/runewatt-plugin-harness/tests/plugins/jvc_projector.rs) | Included |
| [kasa](../plugins/kasa/src/lib.rs) | [kasa](../crates/runewatt-plugin-harness/tests/plugins/kasa.rs) | Included |
| [knx](../plugins/knx/src/lib.rs) | [knx](../crates/runewatt-plugin-harness/tests/plugins/knx.rs) | Included |
| [kodi](../plugins/kodi/src/lib.rs) | [kodi](../crates/runewatt-plugin-harness/tests/plugins/kodi.rs) | Included |
| [lg-thinq](../plugins/lg-thinq/src/lib.rs) | [lg_thinq](../crates/runewatt-plugin-harness/tests/plugins/lg_thinq.rs) | Included; polling laundry monitor, household models unverified |
| [lifx](../plugins/lifx/src/lib.rs) | [lifx](../crates/runewatt-plugin-harness/tests/plugins/lifx.rs) | Included |
| [lutron](../plugins/lutron/src/lib.rs) | [lutron](../crates/runewatt-plugin-harness/tests/plugins/lutron.rs) | Withheld |
| [matrix](../plugins/matrix/src/lib.rs) | [notifications](../crates/runewatt-plugin-harness/tests/plugins/notifications.rs) | Included |
| [matter](../plugins/matter/src/lib.rs) | [matter](../crates/runewatt-plugin-harness/tests/plugins/matter.rs) | Included |
| [miele](../plugins/miele/src/lib.rs) | [miele](../crates/runewatt-plugin-harness/tests/plugins/miele.rs) | Included; live account/device verification outstanding |
| [modbus](../plugins/modbus/src/lib.rs) | [modbus](../crates/runewatt-plugin-harness/tests/plugins/modbus.rs) | Included |
| [moonraker](../plugins/moonraker/src/lib.rs) | [moonraker](../crates/runewatt-plugin-harness/tests/plugins/moonraker.rs) | Included |
| [mqtt](../plugins/mqtt/src/lib.rs) | [mqtt](../crates/runewatt-plugin-harness/tests/plugins/mqtt.rs) | Included |
| [musiccast](../plugins/musiccast/src/lib.rs) | [musiccast](../crates/runewatt-plugin-harness/tests/plugins/musiccast.rs) | Included |
| [nanoleaf](../plugins/nanoleaf/src/lib.rs) | [nanoleaf](../crates/runewatt-plugin-harness/tests/plugins/nanoleaf.rs) | Included |
| [night-sky](../plugins/night-sky/src/lib.rs) | [night_sky](../crates/runewatt-plugin-harness/tests/plugins/night_sky.rs) | Included |
| [ntfy](../plugins/ntfy/src/lib.rs) | [ntfy](../crates/runewatt-plugin-harness/tests/plugins/ntfy.rs) | Included |
| [nuki](../plugins/nuki/src/lib.rs) | [nuki](../crates/runewatt-plugin-harness/tests/plugins/nuki.rs) | Included; real bridge verification outstanding |
| [nut](../plugins/nut/src/lib.rs) | [nut](../crates/runewatt-plugin-harness/tests/plugins/nut.rs) | Included |
| [octoprint](../plugins/octoprint/src/lib.rs) | [octoprint](../crates/runewatt-plugin-harness/tests/plugins/octoprint.rs) | Included |
| [onedrive](../plugins/onedrive/src/lib.rs) | [onedrive](../crates/runewatt-plugin-harness/tests/plugins/onedrive.rs) | Included |
| [caldav-todo](../plugins/caldav-todo/src/lib.rs) | [caldav_todo](../crates/runewatt-plugin-harness/tests/plugins/caldav_todo.rs) | Included from v0.7.30 |
| [calendars](../plugins/calendars/src/lib.rs) | [calendars](../crates/runewatt-plugin-harness/tests/plugins/calendars.rs) | Included from v0.9.76 (CalDAV from v0.7.29, feeds from v0.9.8); real hosted feeds unverified |
| [open-meteo](../plugins/open-meteo/src/lib.rs) | [open_meteo](../crates/runewatt-plugin-harness/tests/plugins/open_meteo.rs) | Included from v0.7.27 |
| [onvif](../plugins/onvif/src/lib.rs) | [onvif](../crates/runewatt-plugin-harness/tests/plugins/onvif.rs) | Included |
| [openwrt](../plugins/openwrt/src/lib.rs) | [native unit tests](../plugins/openwrt/src/wifi.rs) | Included; live router verification outstanding |
| [pihole](../plugins/pihole/src/lib.rs) | [pihole](../crates/runewatt-plugin-harness/tests/plugins/pihole.rs) | Included |
| [plex](../plugins/plex/src/lib.rs) | [plex](../crates/runewatt-plugin-harness/tests/plugins/plex.rs) | Included |
| [powerview](../plugins/powerview/src/lib.rs) | [powerview](../crates/runewatt-plugin-harness/tests/plugins/powerview.rs) | Included |
| [powerwall](../plugins/powerwall/src/lib.rs) | [powerwall](../crates/runewatt-plugin-harness/tests/plugins/powerwall.rs) | Included; live gateway verification outstanding |
| [pushover](../plugins/pushover/src/lib.rs) | [pushover](../crates/runewatt-plugin-harness/tests/plugins/pushover.rs) | Included; live account verification outstanding |
| [redfish](../plugins/redfish/src/lib.rs) | [redfish](../crates/runewatt-plugin-harness/tests/plugins/redfish.rs) | Included |
| [reolink](../plugins/reolink/src/lib.rs) | [reolink](../crates/runewatt-plugin-harness/tests/plugins/reolink.rs) | Included |
| [rest](../plugins/rest/src/lib.rs) | [rest](../crates/runewatt-plugin-harness/tests/plugins/rest.rs) | Included |
| [roborock](../plugins/roborock/src/lib.rs) | [roborock](../crates/runewatt-plugin-harness/tests/plugins/roborock.rs) | Included; real robot verification outstanding |
| [roku](../plugins/roku/src/lib.rs) | [roku](../crates/runewatt-plugin-harness/tests/plugins/roku.rs) | Included |
| [roomba](../plugins/roomba/src/lib.rs) | [roomba](../crates/runewatt-plugin-harness/tests/plugins/roomba.rs) | Included; real robot verification outstanding |
| [rtsp-camera](../plugins/rtsp-camera/src/lib.rs) | [rtsp_camera](../crates/runewatt-plugin-harness/tests/plugins/rtsp_camera.rs) | Included |
| [samsung-smartthings](../plugins/samsung-smartthings/src/lib.rs) | [smartthings](../crates/runewatt-plugin-harness/tests/plugins/smartthings.rs) | Included |
| [samsung-tv](../plugins/samsung-tv/src/lib.rs) | [samsung_tv](../crates/runewatt-plugin-harness/tests/plugins/samsung_tv.rs) | Included |
| [schlage](../plugins/schlage/src/lib.rs) | [schlage](../crates/runewatt-plugin-harness/tests/plugins/schlage.rs) | Included; unofficial cloud API, live account and lock verification outstanding |
| [sftp](../plugins/sftp/src/lib.rs) | [sftp](../crates/runewatt-plugin-harness/tests/plugins/sftp.rs) | Included |
| [shelly](../plugins/shelly/src/lib.rs) | [shelly](../crates/runewatt-plugin-harness/tests/plugins/shelly.rs) | Included |
| [slack](../plugins/slack/src/lib.rs) | [notifications](../crates/runewatt-plugin-harness/tests/plugins/notifications.rs) | Included |
| [sofabaton](../plugins/sofabaton/src/lib.rs) | [sofabaton](../crates/runewatt-plugin-harness/tests/plugins/sofabaton.rs) | Included |
| [solaredge](../plugins/solaredge/src/lib.rs) | [solaredge](../crates/runewatt-plugin-harness/tests/plugins/solaredge.rs) | Included; live inverter verification outstanding |
| [sonos](../plugins/sonos/src/lib.rs) | [sonos](../crates/runewatt-plugin-harness/tests/plugins/sonos.rs) | Included |
| [spotify](../plugins/spotify/src/lib.rs) | [spotify](../crates/runewatt-plugin-harness/tests/plugins/spotify.rs) | Included; live Spotify account verification outstanding |
| [subsonic](../plugins/subsonic/src/lib.rs) | [subsonic](../crates/runewatt-plugin-harness/tests/plugins/subsonic.rs) | Included; live server verification outstanding |
| [subzero](../plugins/subzero/src/lib.rs) | [subzero](../crates/runewatt-plugin-harness/tests/plugins/subzero.rs) | Withheld; login challenge and owner/model validation gaps |
| [switchbot](../plugins/switchbot/src/lib.rs) | [switchbot](../crates/runewatt-plugin-harness/tests/plugins/switchbot.rs) | Included |
| [tasmota](../plugins/tasmota/src/lib.rs) | [tasmota](../crates/runewatt-plugin-harness/tests/plugins/tasmota.rs) | Included |
| [telegram](../plugins/telegram/src/lib.rs) | [notifications](../crates/runewatt-plugin-harness/tests/plugins/notifications.rs) | Included |
| [tesla](../plugins/tesla/src/lib.rs) | [tesla](../crates/runewatt-plugin-harness/tests/plugins/tesla.rs) | Included; live account/car verification outstanding |
| [tesla-wall-connector](../plugins/tesla-wall-connector/src/lib.rs) | [tesla_wall_connector](../crates/runewatt-plugin-harness/tests/plugins/tesla_wall_connector.rs) | Included |
| [tuya](../plugins/tuya/src/lib.rs) | [tuya](../crates/runewatt-plugin-harness/tests/plugins/tuya.rs) | Included |
| [twinkly](../plugins/twinkly/src/lib.rs) | [twinkly](../crates/runewatt-plugin-harness/tests/plugins/twinkly.rs) | Included |
| [unfolded-circle](../plugins/unfolded-circle/src/lib.rs) | [unfolded_circle](../crates/runewatt-plugin-harness/tests/plugins/unfolded_circle.rs) | Included |
| [unifi](../plugins/unifi/src/lib.rs) | [unifi](../crates/runewatt-plugin-harness/tests/plugins/unifi.rs) | Included (v0.7.10) |
| [unifi-protect](../plugins/unifi-protect/src/lib.rs) | [unifi_protect](../crates/runewatt-plugin-harness/tests/plugins/unifi_protect.rs) | Included; live console unverified |
| [webos](../plugins/webos/src/lib.rs) | [webos](../crates/runewatt-plugin-harness/tests/plugins/webos.rs) | Included |
| [wiz](../plugins/wiz/src/lib.rs) | [wiz](../crates/runewatt-plugin-harness/tests/plugins/wiz.rs) | Included |
| [wled](../plugins/wled/src/lib.rs) | [wled](../crates/runewatt-plugin-harness/tests/plugins/wled.rs) | Included |
| [xsense](../plugins/xsense/src/lib.rs) | [xsense](../crates/runewatt-plugin-harness/tests/plugins/xsense.rs) | Included; live account/device verification outstanding |
| [yeelight](../plugins/yeelight/src/lib.rs) | [yeelight](../crates/runewatt-plugin-harness/tests/plugins/yeelight.rs) | Included |
| [zwave-js](../plugins/zwave-js/src/lib.rs) | [zwave_js](../crates/runewatt-plugin-harness/tests/plugins/zwave_js.rs) | Included |
