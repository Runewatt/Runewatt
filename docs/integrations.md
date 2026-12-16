# Integrations roadmap

**Current catalog:** 101 integrations and two themes are offered normally. Alexa remains
a status-only preview; Lutron is withheld because its release pairing credential cannot
work with hardware. UniFi has been restored with real controller requests and protocol tests;
UniFi Protect adds cameras, detections and doorbell triggers as a separate plugin.
Miele supplies official API monitoring and browser sign-in through normal setup;
LG ThinQ supplies profile-backed laundry polling with personal-token/country setup;
live-account and household-device verification remain outstanding. xTool is still withheld
while its separate integration review is completed. Existing installations are preserved.
Sub-Zero/Wolf/Cove has a source-only email/password/SMS monitoring implementation;
unsupported login challenges and household validation keep it out of normal browsing.
See the [full audit](catalog-audit.md) and [completion backlog](../TODO.md).

**Added in v0.7.1–8:** official Telegram, Discord, Slack, Matrix and ntfy notification
plugins, with setup fields, send pages and automation actions. Discord and Slack each
offer bots or webhooks; ntfy supports hosted, custom internet and local servers.
Tested with fake provider APIs;
live-account verification is outstanding. Matrix supports matrix.org and custom internet/local
homeservers, with unencrypted rooms only. Pushover (priorities up to emergency alerts,
sounds, devices and links), self-hosted Gotify and email (SMTP to internet or local mail
servers) plugins followed. See [notification destinations](notification-destinations.md).

Every device on the list, with how it talks, what Runewatt contract it needs,
and where the prototype stands. Status as of 2026-11-29.

| # | Device | Plugin crate | Status | Transport | Contract |
|---|---|---|---|---|---|
| 1 | JVC projector | `jvc-projector` | **functional** (8 tests) | LAN TCP 20554 | needs `runewatt:lan` |
| 2 | Jandy iAqualink pool | `iaqualink` | **functional** (8 tests) | cloud HTTPS | **core contract only** |
| 3 | Sonos | `sonos` | **functional** (5 tests) | LAN HTTP :1400 (UPnP/SOAP) + SSDP | needs `runewatt:lan` |
| 4 | Alexa / Echo | `alexa` | withheld; status-only preview | planned cloud HTTPS | no network access requested |
| 5 | ecobee | `ecobee` | **functional** (6 tests) | cloud HTTPS (Auth0 login) | **core contract only** |
| 6 | UniFi | `unifi` | functional; protocol tested | LAN HTTPS Integration API | needs `runewatt:lan` |
| 6b | UniFi Protect | `unifi-protect` | Cameras, detections, doorbell triggers, lights/sensors; ten protocol tests; live console unverified | LAN HTTPS Integration API + two WebSockets; RTSP :7447 | needs `runewatt:lan` |
| 7a | Samsung TV | `samsung-tv` | **functional** (7 tests) | LAN HTTP :8001 + WebSocket/TLS :8002 + WoL | needs `runewatt:lan` |
| 7b | Samsung appliances | `samsung-smartthings` | Named appliance components and normal sign-in; 23 protocol/setup tests plus packaged-server smoke; household models unverified | cloud HTTPS (OAuth) | **core contract only** |
| 7c | Miele connected appliances | `miele` | Read-only monitoring; seven protocol/automation tests; live account and dishwasher unverified | Official cloud HTTPS (OAuth); manual browser callback handoff in Setup | **core contract only** |
| 7d | LG ThinQ laundry | `lg-thinq` | Profile-backed monitoring; ten protocol/automation tests; household models unverified | Official cloud HTTPS (personal token); polling | **core contract only** |
| 7e | Sub-Zero / Wolf / Cove | `subzero` | Withheld; ten sign-in/monitoring tests; unsupported login challenges and live validation outstanding | Unofficial Owner's App cloud HTTPS; polling | **core contract only** |
| 8 | PowerView shades | `powerview` | **functional** (4 tests) | LAN HTTP | needs `runewatt:lan` |
| 9 | Lutron Caséta | `lutron` | withheld; release pairing credential missing (fake tests pass) | LAN TLS 8083/8081 (LEAP) | needs `runewatt:lan` (+ keystore) |
| 10 | Philips Hue | `hue` | **functional** (6 tests) | LAN HTTPS (private CA) + mDNS | needs `runewatt:lan` |
| 11 | Zigbee | `mqtt` (via Zigbee2MQTT) | **functional** (6 tests) | MQTT over LAN TCP | needs `runewatt:lan` |
| 12 | MyQ garage | `esphome` (ratgdo) | **functional** (10 tests) | LAN TCP 6053 (ESPHome API, Noise) | needs `runewatt:lan` |
| S1 | HomeKit accessories | `homekit` | **functional** (11 tests) | LAN TCP (HAP, encrypted) + mDNS | needs `runewatt:lan` (+ keystore signing) |
| S2 | Matter / Thread | `matter` | **functional** (5 tests) | LAN WebSocket to the Matter Server | needs `runewatt:lan` |
| S3 | MQTT discovery | `mqtt` | **functional** (6 tests) | LAN TCP 1883/8883 | needs `runewatt:lan` |
| S4 | ESPHome + BLE (BTHome) | `esphome` | **functional** (10 tests) | LAN TCP 6053 + mDNS | needs `runewatt:lan` |
| S5 | Z-Wave | `zwave-js` | **functional** (6 tests) | LAN WebSocket to Z-Wave JS | needs `runewatt:lan` |
| S6 | Runewatt in Apple Home | `homekit-bridge` | **functional** (6 tests, end to end with `homekit`) | inbound LAN TCP + mDNS announcement | needs `runewatt:lan` listener + advertise |
| S7 | RTSP cameras | `rtsp-camera` | **functional** (3 tests, plus end to end in `plugins_e2e.rs`) | LAN RTSP (TCP 554) + HTTP snapshots; video relayed by the core | needs `runewatt:lan` |
| 13 | WiZ lights | `wiz` | **functional** (6 tests) | LAN UDP 38899 (JSON) + broadcast discovery | needs `runewatt:udp` |
| 14 | LIFX lights | `lifx` | **functional** (6 tests) | LAN UDP 56700 (binary) + broadcast discovery | needs `runewatt:udp` |
| 15 | Govee lights | `govee` | **functional** (6 tests) | LAN UDP 4001/4002/4003 (JSON) + multicast discovery | needs `runewatt:udp` (multicast, fixed port) |
| 16 | Yeelight | `yeelight` | **functional** (5 tests) | LAN TCP 55443 (JSON lines) + multicast discovery on UDP 1982 | needs `runewatt:lan` + `runewatt:udp` |
| 17 | KNX | `knx` | **functional** (8 tests) | KNXnet/IP tunneling to a gateway on UDP 3671, found by a multicast search when no address is set | needs `runewatt:udp` |
| 18 | BTHome sensors | `bthome` | **functional** (4 tests) | Bluetooth LE advertisements (BTHome v2, encrypted too) heard by the host's adapter | needs `runewatt:ble` |
| 19 | SwitchBot | `switchbot` | **functional** (4 tests) | Bluetooth LE advertisements (state) and GATT writes (commands) through the host's adapter | needs `runewatt:ble` (scan and connect) |
| 20 | WLED | `wled` | **functional** (4 tests) | LAN HTTP JSON API + mDNS `_wled._tcp` | needs `runewatt:lan` |
| 21 | Roku | `roku` | **functional** (4 tests) | LAN HTTP (ECP, port 8060) + SSDP `roku:ecp` | needs `runewatt:lan` |
| 22 | Yamaha MusicCast | `musiccast` | **functional** (4 tests) | LAN HTTP JSON (Yamaha Extended Control) + SSDP media renderers | needs `runewatt:lan` |
| 23 | Awair | `awair` | **functional** (3 tests) | LAN HTTP JSON (Awair Local API) + mDNS `_http._tcp` | needs `runewatt:lan` |
| 24 | SofaBaton X2 | `sofabaton` | **functional** (4 tests) | MQTT to your broker, which the X2 hub is linked to | needs `runewatt:lan` (TCP to the broker) |
| 25 | Shelly (Gen2 and later) | `shelly` | **functional** (5 tests) | LAN HTTP JSON-RPC (`/rpc`, digest sign-in), WebSocket notifications and button presses + mDNS `_shelly._tcp` | needs `runewatt:lan` |
| 26 | Modbus TCP (and SunSpec) | `modbus` | **functional** (7 tests) | LAN TCP 502, Modbus TCP functions 1–6 and 16; Modbus RTU through RS-485 gateways | needs `runewatt:lan` |
| 27 | Nanoleaf | `nanoleaf` | **functional** (4 tests) | LAN HTTP (Open API, port 16021) + mDNS `_nanoleafapi._tcp` | needs `runewatt:lan` |
| 28 | Bluetooth thermometers and sensors | `ble-sensors` | **functional** (7 tests) | Bluetooth LE advertisements (MiBeacon, encrypted too, the older way as well; Yeelight remotes as events; Qingping 0xFDCD; Govee, Inkbird (iBBQ probes too), ThermoBeacon and SensorPush manufacturer data) heard by the host's adapter | needs `runewatt:ble` |
| 29 | Sony BRAVIA | `bravia` | **functional** (4 tests) | LAN HTTP (IP control REST API with a pre-shared key, IRCC) + SSDP | needs `runewatt:lan` |
| 30 | Denon HEOS | `heos` | **functional** (5 tests) | LAN TCP (HEOS CLI, JSON lines, change events) + SSDP | needs `runewatt:lan` |
| 31 | LG webOS TV | `webos` | **functional** (5 tests) | LAN WebSocket (second-screen API, TLS on 3001 or plain on 3000, subscriptions) + SSDP + Wake-on-LAN | needs `runewatt:lan` |
| 32 | Tuya Wi-Fi devices | `tuya` | **functional** (11 tests) | LAN TCP 6668 (Tuya local protocol 3.3, 3.4 and 3.5, AES with each device's local key, status pushes); devices found by their UDP 6666/6667 announcements; keys and data point meanings once from the Tuya cloud (signed HTTPS); lights, covers, fans and climate from standard data point codes | needs `runewatt:lan` (+ `network:http` for the cloud) |
| 33 | ONVIF cameras | `onvif` | **functional** (5 tests) | LAN HTTP (SOAP 1.2, WS-Security digest with the camera's clock) for profiles, stream addresses, PTZ and PullPoint events + WS-Discovery multicast on UDP 3702; RTSP video played by the core | needs `runewatt:lan` + `runewatt:udp` |
| 34 | BACnet building controllers | `bacnet` | **functional** (5 tests) | BACnet/IP on UDP 47808 (Who-Is/I-Am, ReadProperty and ReadPropertyMultiple, WriteProperty with a priority, SubscribeCOV), MS/TP devices through BACnet routers | needs `runewatt:udp` |
| 35 | Dropbox (backup copies) | `dropbox` | **functional** (4 tests) | cloud HTTPS (Dropbox API v2, your own app's OAuth refresh token; upload sessions and ranged downloads, 1 MiB a part) | needs `runewatt:backup` (+ `network:http`) |
| 36 | OneDrive (backup copies) | `onedrive` | **functional** (6 tests) | cloud HTTPS (Microsoft Graph app folder, your own app registration's device code sign-in and rotating refresh tokens; upload sessions of 960 KiB parts and ranged downloads from pre-authorized addresses) | needs `runewatt:backup` (+ `network:http`) |
| 37 | Google Drive (backup copies) | `google-drive` | **functional** (5 tests) | cloud HTTPS (Drive API v3 with the `drive.file` scope, your own OAuth client's device flow sign-in; resumable uploads of 1 MiB parts and ranged `alt=media` downloads, in a folder it makes) | needs `runewatt:backup` (+ `network:http`) |
| 38 | SFTP (backup copies) | `sftp` | **functional** (5 tests) | LAN TCP (its own SSH client: curve25519-sha256, `ssh-ed25519` host keys checked on first use or pinned, `chacha20-poly1305@openssh.com`, strict key exchange; SFTP 3 with 1 MiB parts written as `.part` and renamed) | needs `runewatt:backup` (+ `lan:tcp:{config.host}:{config.port}`) |
| 39 | Tasmota (and OpenBeken) | `tasmota` | **functional** (6 tests) | MQTT over LAN TCP (Tasmota discovery, Runewatt's broker by default) + LAN HTTP `/cm` for devices without MQTT | needs `runewatt:lan` |
| 40 | IR blasters (Global Caché iTach, Broadlink RM, Unfolded Circle docks) | `ir` | **functional** (9 tests) | LAN TCP 4998 (`sendir`) + UDP 80 (Broadlink, AES-128-CBC; broadcast discovery) + HTTP (Unfolded Circle `/api/ir`) | needs `runewatt:lan` + `runewatt:udp` |
| 41 | E-ink frames (TRMNL, ESPHome `online_image`, Inkplate) | built in (`runewatt-eink`) | **functional** (17 tests) | LAN HTTP, frames ask Runewatt (TRMNL's `/api/setup` and `/api/display`; a picture link for the rest) | none (part of the server) |
| 42 | Game consoles (PlayStation 4/5, Xbox One/Series, Steam and Steam Deck) | `consoles` | **functional** (6 tests) | LAN UDP 987/9302 (PlayStation), 5050 (Xbox), 27036 (Steam); broadcast discovery; Wake-on-LAN | needs `runewatt:udp`, `runewatt:lan` |
| 43 | TP-Link Kasa and Tapo (plugs, power strips, switches, dimmers, bulbs) | `kasa` | **functional** (6 tests) | LAN UDP 9999 and TCP 9999 (scrambled JSON, older Kasa) or UDP 20002 discovery and HTTP with the KLAP handshake and AES (Tapo, newer Kasa); broadcast discovery | needs `runewatt:udp`, `runewatt:lan` |
| 44 | UPSes through Network UPS Tools | `nut` | **functional** (5 tests) | LAN TCP 3493 (upsd text protocol: `LIST UPS`, `LIST VAR`, `INSTCMD` after `USERNAME`/`PASSWORD`) | needs `runewatt:lan` |
| 45 | Network printers (IPP, AirPrint, IPP Everywhere, shared print queues) | `ipp` | **functional** (6 tests) | LAN HTTP 631 (IPP Get-Printer-Attributes, binary RFC 8010 encoding); mDNS `_ipp._tcp` | needs `runewatt:lan` |
| 46 | Pi-hole (6 and 5) | `pihole` | **functional** (6 tests) | LAN HTTP or HTTPS (REST API under `/api` with a session id in `X-FTL-SID`; Pi-hole 5's `/admin/api.php` with the API token) | needs `runewatt:lan` |
| 47 | AdGuard Home | `adguard` | **functional** (5 tests) | LAN HTTP or HTTPS (`/control` API with basic auth) | needs `runewatt:lan` |
| 48 | Jellyfin and Emby | `jellyfin` | **functional** (5 tests) | LAN HTTP or HTTPS (REST API with an API key) | needs `runewatt:lan` |
| 49 | Fronius solar inverters | `fronius` | **functional** (4 tests) | LAN HTTP (Solar API v1, no sign-in) | needs `runewatt:lan` |
| 50 | Elgato lights | `elgato` | **functional** (4 tests) | LAN HTTP :9123 + mDNS `_elg._tcp` | needs `runewatt:lan` |
| 51 | Denon and Marantz receivers | `denon-avr` | **functional** (4 tests) | LAN TCP :23 (text control protocol) | needs `runewatt:lan` |
| 52 | Tesla Wall Connector | `tesla-wall-connector` | **functional** (4 tests) | LAN HTTP `/api/1/*` | needs `runewatt:lan` |
| 53 | OctoPrint | `octoprint` | **functional** (5 tests) | LAN HTTP `/api/*`, application key | needs `runewatt:lan` |
| 54 | Unfolded Circle Remote | `unfolded-circle` | **functional** (4 tests) | LAN HTTP `/api/*`, PIN or API key | needs `runewatt:lan` |
| 55 | Moonraker (Klipper) | `moonraker` | **functional** (5 tests) | LAN HTTP, optional API key | needs `runewatt:lan` |
| 56 | HTTP devices | `rest` | **functional** (5 tests) | LAN HTTP to listed addresses, devices described in JSON | needs `runewatt:lan` |
| 57 | Kodi | `kodi` | **functional** (5 tests) | LAN HTTP JSON-RPC `/jsonrpc` (port 8080), optional basic auth, mDNS `_xbmc-jsonrpc-h._tcp` | needs `runewatt:lan` |
| 58 | Plex | `plex` | **functional** (5 tests) | LAN HTTP (port 32400), `X-Plex-Token`, GDM UDP multicast 239.0.0.250:32414 | needs `runewatt:lan` |
| 59 | Bond | `bond` | **functional** (5 tests) | LAN HTTP local API v2, `BOND-Token`, mDNS `_bond._tcp` | needs `runewatt:lan` |
| 60 | Ecowitt weather stations | `ecowitt` | **functional** (5 tests) | LAN HTTP local API (`/get_livedata_info`), discovery broadcast UDP 46000 | needs `runewatt:lan`, `runewatt:udp` |
| 61 | Reolink cameras and NVRs | `reolink` | **functional** (8 tests) | LAN HTTPS `/cgi-bin/api.cgi` (token login, batched JSON), RTSP video relayed by the core, probe UDP 2000→3000 | needs `runewatt:lan` |
| 62 | Daikin air conditioners | `daikin` | **functional** (5 tests) | LAN HTTP local API (`/aircon/get_control_info`, `set_control_info`), discovery broadcast UDP 30050→30000 | needs `runewatt:lan`, `runewatt:udp` |
| 63 | Frigate NVR | `frigate` | **functional** (5 tests) | LAN HTTP(S) `/api/config`, `/api/events?in_progress=1`, `/api/stats`, optional `/api/login` cookie; go2rtc RTSP restream relayed by the core | needs `runewatt:lan` |
| 64 | Twinkly lights | `twinkly` | **functional** (5 tests) | LAN HTTP `/xled/v1/*` (challenge sign-in, `X-Auth-Token`), discovery broadcast UDP 5555 | needs `runewatt:lan`, `runewatt:udp` |
| 65 | Server management controllers (Redfish) | `redfish` | **functional** (14 tests) | LAN HTTPS Redfish (`/redfish/v1`), SessionService or Basic login, SSDP `urn:dmtf-org:service:redfish-rest:1` | needs `runewatt:lan` |
| 66 | Night sky forecast | `night-sky` | **functional** (7 tests) | internet HTTPS: Open-Meteo `/v1/forecast` (hourly cloud layers), meteoblue packages `basic-1h,clouds-1h,seeing-1h` (own key), 7Timer! ASTRO; darkness and Moon computed locally | **core contract only** |
| 67 | X-Sense water leak detectors | `xsense` | **functional** (13 tests) | internet HTTPS: X-Sense app API (`api.x-sense-iot.com/app`, MD5-signed), Amazon Cognito `USER_SRP_AUTH` and refresh, AWS IoT named shadows (`2nd_mainpage`) with SigV4; pushed over MQTT on a presigned WebSocket, polled as a fallback | **core contract only** |
| 68 | OpenWrt routers (who is home) | `openwrt` | **functional** (native unit tests) | LAN HTTPS (or HTTP) ubus JSON-RPC `/ubus`: rpcd `session login`, `iwinfo` or `hostapd.*` `get_clients`, `luci-rpc getDHCPLeases` | needs `runewatt:lan` |
| 69 | FRITZ!Box routers (who is home, internet) | `fritzbox` | **functional** (native unit tests) | LAN HTTPS (49443) or HTTP (49000) TR-064 SOAP with digest auth: `Hosts` `X_AVM-DE_GetHostListPath` or `GetSpecificHostEntry`, `WANPPPConnection`/`WANIPConnection`, `WANCommonInterfaceConfig`, `WLANConfiguration`; SSDP `urn:dslforum-org:device:InternetGatewayDevice:1` | needs `runewatt:lan` |
| 70 | Calendars (iCal feeds and CalDAV accounts) | `calendars` | **functional** (unit + 20 harness tests) | internet HTTPS GET of each subscribed `.ics` address (`webcal://` read as HTTPS), conditional with `If-None-Match`/`If-Modified-Since`; CalDAV `PROPFIND` discovery and `calendar-query` `REPORT` with a time range; optional LAN HTTP(S); RFC 5545 parsed and expanded locally for both | needs `runewatt:lan` (local feeds only), `runewatt:locale` |
| 71 | Google Cast (Chromecast, Nest speakers, Cast TVs, groups) | `google-cast` | **functional** (unit + 10 harness tests) | LAN TLS 8009 (a group's own port) CASTV2: length-prefixed protobuf `CastMessage`, JSON payloads in the `tp.connection`, `tp.heartbeat`, `receiver` and `media` namespaces; Default Media Receiver `CC1AD845` for URLs; mDNS `_googlecast._tcp` | needs `runewatt:lan` and `lan:tls:repin` (v0.9.31) for rotating self-signed certificates |
| 72 | Spotify (Spotify Connect devices) | `spotify` | **functional** (unit + 7 harness tests) | internet HTTPS: Spotify Web API (`api.spotify.com/v1` `me/player`, `me/player/devices`, `me/playlists`, `playlists/{id}`, `search`), Authorization Code with PKCE at `accounts.spotify.com`; album art from `i.scdn.co` fetched by the server | **core contract only** |
| 73 | Subsonic music servers (Navidrome, Gonic, Airsonic-Advanced, Ampache) | `subsonic` | **functional** (unit + 12 harness tests) | LAN or internet HTTP(S) Subsonic API (`/rest/<method>.view`, `f=json`, protocol 1.13.0): `getOpenSubsonicExtensions`, `ping`, `getNowPlaying`, `getArtists`, `getScanStatus`, `getPlaylists`, `getAlbumList2`, `search3`, `getArtist`, `getAlbum`, `getPlaylist`, `getSong`, `stream`; API key (`apiKey`) or token sign-in (`t`, `s`), POST bodies with `formPost`; songs played through the server's media relay | needs `runewatt:lan` (local servers only) and `runewatt:media-relay` |
| 74 | Apple TV | `apple-tv` | **functional** (unit + 12 harness tests) | LAN TCP to the port each Apple TV announces, Companion framing (type byte + 24-bit length): PIN pair-setup (SRP-6a 3072/SHA-512, Ed25519), pair-verify (X25519), ChaCha20-Poly1305 `E_OPACK` frames; `_hidC`, `_mcc`, `_launchApp`, `FetchLaunchableApplicationsEvent`, `_iMC` and power events; mDNS `_companion-link._tcp` | needs `runewatt:lan` |
| 75 | Enphase IQ Gateway (Envoy) | `enphase` | **functional** (unit + 13 harness tests) | LAN HTTPS (self-signed, pinned on first use) `/production.json?details=1`, `/ivp/meters`, `/ivp/meters/readings`, `/api/v1/production/inverters`, `/ivp/ensemble/*` with a bearer token on firmware 7+; token from Enlighten (`enlighten.enphaseenergy.com` login, `entrez.enphaseenergy.com/tokens`) or pasted; mDNS `_enphase-envoy._tcp` | needs `runewatt:lan` (+ optional `network:http` for Enlighten) |
| 76 | SolarEdge inverters, meters and batteries | `solaredge` | **functional** (unit + 6 harness tests) | LAN Modbus TCP (port 1502): SunSpec common, inverter (101–103) and meter (201–204) models; StorEdge battery block at 0xE100/0xE200; shares `modbus-protocol` with `modbus` | needs `runewatt:lan` |
| 77 | Tesla Powerwall 2 and Powerwall+ | `powerwall` | **functional** (unit + 8 harness tests) | LAN HTTPS (self-signed, pinned on first use) Backup Gateway API: `POST /api/login/Basic` as `customer`, `/api/meters/aggregates`, `/api/system_status/soe`, `/api/system_status/grid_status`, `/api/operation`, `/api/system_status`; Powerwall 3 has no local API | needs `runewatt:lan` |
| 78 | Solar forecast (Forecast.Solar) | `forecast-solar` | **functional** (unit + 5 harness tests) | internet HTTPS: Forecast.Solar public API `/estimate/:lat/:lon/:dec/:az/:kwp?time=iso8601`, one request per array, `X-Ratelimit-*` headers | **core contract only** |
| 79 | Nuki smart locks and Openers | `nuki` | **functional** (unit + 10 harness tests) | LAN HTTP to each Nuki Bridge (port 8080) with the hashed token (`ts`, `rnr`, `hash`): `/info`, `/list`, `/lockAction` with `nowait=1`, `/callback/add`, `/callback/list`, `/callback/remove`; push through the bridge's HTTP callback to an optional `lan:listen` port, `/list` polling otherwise; discovery through `api.nuki.io/discover/bridges` and Runewatt's network scan | needs `runewatt:lan` |
| 80 | August / Yale Access smart locks | `august` | **functional, unofficial cloud** (unit + 10 harness tests) | internet HTTPS: the August app API (`api-production.august.com`): `POST /session`, `/validation/{email,phone}` and `/validate/...` for the one-time code, `/users/locks/mine`, `/locks/{id}`, `/houses/{id}/activities`, `PUT /remoteoperate/{id}/lock\|unlock`; polled | **core contract only** |
| 81 | Schlage Wi-Fi locks (Encode, Encode Plus, Encode Lever) | `schlage` | **functional, unofficial cloud** (unit + 10 harness tests) | internet HTTPS: Amazon Cognito `USER_SRP_AUTH` and refresh in us-west-2, then the Schlage app API (`api.allegion.yonomi.cloud/v1`): `devices?archetype=lock`, `devices/{id}/logs`, `devices/{id}/storage/accesscode` (names only), `PUT devices/{id}` or the bridge's `changelockstate` command; polled | **core contract only** |
| 82 | Roborock robot vacuums | `roborock` | **functional** (unit + 7 harness tests) | LAN TCP 58867, "1.0" framing (AES-128-ECB, md5-derived key) and "L01" framing (AES-GCM, sha256 key, hello nonces), CRC32 per message; JSON-RPC in data point 101/102 (`get_status`, `get_consumable`, `get_room_mapping`, `app_start`, `app_segment_clean`, `set_custom_mode`...); UDP 58866 announcements; optional internet HTTPS account sign-in with an emailed code (`*iot.roborock.com`, Hawk-signed `api-*.roborock.com`) for local keys and room names | needs `runewatt:lan` |
| 83 | iRobot Roomba and Braava | `roomba` | **functional** (unit + 7 harness tests) | LAN MQTT 3.1.1 over TLS 8883 (BLID and local password; `$aws/things/<blid>/shadow/update` reports, `cmd` and `delta` topics); UDP 5678 `irobotmcs` discovery; password from the robot in pairing mode (TLS 8883 magic packet) or the optional internet HTTPS iRobot account (`disc-prod.iot.irobotapi.com`, Gigya `accounts.login`, `v2/login`) | needs `runewatt:lan` |
| 84 | Tesla cars | `tesla` | **functional** (unit + 9 harness tests) | internet HTTPS: Tesla Fleet API (`fleet-api.prd.{na,eu}.vn.cloud.tesla.com` `/api/1/vehicles`, `vehicle_data`, `vehicle_data_cached`, `fleet_status`, `wake_up`, `command/*`, `signed_command`, `partner_accounts`), OAuth at `fleet-auth.prd.vn.cloud.tesla.com`; signed commands in Tesla's vehicle command protocol (ECDH P-256 sessions, HMAC-SHA256 or AES-GCM); the app's public key served by the server at `/.well-known/appspecific/com.tesla.3p.public-key.pem` | **core contract only** |

Rows S1–S7 are the standards layer (see [standards.md](standards.md) for the full coverage
map: Z-Wave, ESPHome, Shelly, Cast, KNX, Modbus, BLE and the rest).

Plus `hello` (minimal SDK example), `sandbox-probe` (an adversarial fixture
that attacks the LAN rules; 14 tests in `lan_safety.rs`) and `contract` tests
that hold every plugin to the manifest/import rules.

The headline finding: **most of these need LAN access that the core plugin contract can't
express** (its only network path is HTTPS to allowlisted internet hosts). The optional
`runewatt:lan`, `runewatt:udp` and `runewatt:ble` extensions add it; see
[plugins.md](plugins.md#lan-access-runewattlan). "Core contract only" in the table means a plugin
needs none of them.

---

## 1. JVC projector (`jvc-projector`): functional

- **Protocol:** JVC D-ILA external control, TCP 20554. Device sends `PJ_OK`; client sends
  `PJREQ` (or `PJREQ_<auth>`); device answers `PJACK`/`PJNAK`. Frames: `!` op / `?` ref,
  unit `0x89 0x01`, 2–4 char command, `\n`. Refs answer with an ack line then `@…<value>\n`.
- **Auth:** 2024+ models (NZ series and later firmware) require a network password. The plugin
  tries the password NUL-padded to 16 bytes, and on `PJNAK` retries with
  `hex(sha256(password + "JVCKWPJ"))`, then remembers which worked (same as pyjvcprojector).
- **Entities:** `remote` (power, `send_command` with menu/arrows/ok/back…), power-status
  `sensor` (standby/on/warming/cooling/error), `select` for input and picture mode,
  light-source hours, signal `binary_sensor`. Service `jvc_projector.send_raw` (`{"op": "PMPM01"}`
  or `{"ref": "IFLT"}`) returns the response.
- **Behavior:** connects per poll (projectors accept one client), refuses input/picture changes
  unless powered on, goes `unavailable` after 3 failed polls.
- **Next:** model-specific picture-mode tables (CS20191 vs CS20241), lens memory, laser power,
  HDR status; a test against your actual model's responses.

## 2. Jandy iAqualink (`iaqualink`): functional

- **Protocol:** Zodiac login `POST prod.zodiac-io.com/users/v1/login` → session id + Cognito
  IdToken + refresh token; system list `GET r-api.iaqualink.net/v2/devices.json` signed with
  HMAC-SHA1(`user_id,timestamp`); state/control via `p-api.iaqualink.net/v2/mobile/session.json`
  (`get_home`, `get_devices`, `set_pool_pump`, `set_aux_N`, `set_temps`…). 401 → refresh → re-login.
- **Gotcha handled:** every on/off command is a **toggle**, so the plugin only sends one when the
  current state differs (a naive "turn on" would turn an already-running pump off).
- **Entities:** pool/spa/air temperature sensors, pool/spa pump switches, pool/spa heater
  `climate` (heat/off + set point; heater state 3 = enabled-idle), freeze protection, chemistry
  sensors if reported, every aux circuit as `switch` or `light`.
- **Next:** eXO/i2d systems (different API), variable-speed pump speeds, IntelliBrite/ICL light
  colors, chlorinator boost. Validate against your system's `get_devices` output.

## 3. Sonos (`sonos`): functional

- **Protocol:** UPnP SOAP to `http://<ip>:1400` (AVTransport + RenderingControl),
  `device_description.xml` for room/model/UDN, SSDP `ZonePlayer:1` discovery.
- **Entities:** `media_player` per player with play/pause/stop/next/previous, volume set/step,
  mute, now-playing (title/artist/album/art/duration/position; double-escaped DIDL decoded).
- **Gaps:** grouping (ZoneGroupTopology: only coordinators accept transport commands, members
  answer UPnP 800, which the plugin surfaces), queue/favorites/TTS. Real-time updates need UPnP
  GENA event subscriptions = inbound HTTP NOTIFY callbacks, which the `runewatt:lan` `listener`
  interface could take but the plugin doesn't use yet; it polls every 10 s. Sonos also has a cloud
  Control API (OAuth) that would fit the core contract alone.

## 4. Alexa (`alexa`): scaffold

- **Two different asks:** (a) control Echo devices (announce/TTS, media, DND), or (b) let Alexa
  control Runewatt (voice). (a) has no official API: mirror HA's core `alexa_devices`
  integration (aioamazondevices: Amazon sign-in + OTP, device registration, then
  alexa.amazon.com APIs). It fits the core contract the same way ecobee does (plugin-managed redirects and
  cookies), but it's unofficial, region-specific and rate-limited. (b) Smart Home Skill needs
  **inbound** HTTPS from AWS, which is a host-level cloud relay, not a plugin capability.
- **Question for you:** which of (a)/(b) matters more?

## 5. ecobee (`ecobee`): functional

- **Context:** ecobee closed new developer API keys in 2024. Home Assistant 2026.3 switched to
  signing in with your ecobee.com username/password (via pyecobee), and this plugin does the same.
- **Protocol:** Auth0 universal login on `auth.ecobee.com` with ecobee's web client id: PKCE
  (S256), identifier-first then password, optional TOTP/SMS MFA, authorization code read from the
  `Location` of the off-domain callback; tokens via `/oauth/token`; data via
  `api.ecobee.com/1/thermostat` (tenths of °F; `setHold` needs both set points ≥ `heatCoolMinDelta`
  apart; status code 14 = expired token → refresh).
- **Contract finding:** this runs on the **core contract alone** (written against frozen v0.1,
  now on 0.2). The host never follows redirects, so the plugin walks Auth0's 302 chain itself
  with its own cookie jar, and PKCE randomness comes from `wasi:random`.
- **Entities:** `climate` (heat_cool/heat/cool/off, range or single set point, fan auto/on,
  hvac_action from equipmentStatus), humidity, remote-sensor temperature + occupancy.
  Services `ecobee_cloud.submit_mfa_code`, `ecobee_cloud.resume_program`.
- **Risk:** scraping-adjacent; breaks if ecobee changes its login pages.
- **Alternatives:**
  - *HomeKit (best local option, now built: `homekit`).* ecobee thermostats speak HomeKit
    natively, so the HomeKit controller gives fully local, push-based control including remote
    sensors (S1 below; its tests use an ecobee-shaped accessory). Remove the thermostat from Apple
    Home first (or reset its HomeKit pairing) so Runewatt can pair with the code on the thermostat.
  - *Matter (`matter`).* Reports conflict on which models support it; check your thermostat's
    settings first.
  - *SmartThings (`samsung-smartthings`).* ecobee is a SmartThings partner, so it can come
    through the SmartThings plugin (cloud, but an official route).

## 6. UniFi (`unifi`): functional local API

- **Setup:** local Network Integration API key and controller address, with automatic
  UniFi OS/Network Server route detection and single-site selection. Multiple sites
  require an exact name or ID; `unifi_network.list_sites` returns both.
- **Entities:** router-based client presence, device status/model/firmware and restart
  buttons for supported devices. Only complete snapshots imply client absence; failures
  mark entities unavailable. Known clients survive restarts and MACs stabilize identity.
- **Connection test:** `unifi_network.test_connection`; the diagnostic connection sensor
  reports setup/authentication/transport errors. Key rotation uses the normal settings.
- **Transport:** local HTTPS with TOFU, exact configured-host permission, bounded pagination
  and no redirected credentials or retried mutations. UniFi OS uses
  `/proxy/network/integration/v1`; Network Server uses `/integration/v1`.
- **Outstanding:** automatic address discovery, push events, PoE/Wi-Fi controls and
  live-controller verification. Legacy password sessions are not supported; Protect is
  its own plugin (6b).
- [Setup, behavior and tests](../plugins/unifi/README.md).

## 6b. UniFi Protect (`unifi-protect`): local API, protocol tested

- **Why separate:** Protect is its own application with its own API key, and it often runs
  on a different console from Network. Discovery suggests both plugins for one console
  (the manifest names `runewatt.unifi` in `discovery.alongside`).
- **Setup:** console address and a Protect API key (Settings > Control Plane > Integrations).
  `unifi_protect.test_connection`; the connection sensor shows version, counts, live-update
  state and errors. A console without Protect is reported as such.
- **Entities:** cameras (and doorbells' package cameras) with snapshots and live video, motion
  and person/vehicle/animal/package sensors, a detection event entity per camera and a
  doorbell event entity with a ring sensor; floodlight, door/window/leak/climate sensors,
  chimes, the console's alarm mode. Event entities carry device triggers
  (`doorbell · pressed`, `person · detected` and so on), fired as `unifi_protect_event`.
- **Transport:** local HTTPS with TOFU; `subscribe/events` and `subscribe/devices`
  WebSockets with the key in `X-API-Key`; a full read every 60 seconds. Live video uses the
  camera's RTSP alias on port 7447 (turned on through the API unless disabled); snapshots use
  the API with an `X-API-Key` snapshot header (host feature `camera-snapshot-api-key`).
- **Outstanding:** controls (light modes, chimes, PTZ, alarm arming), audio detections and
  live-console verification, including the unencrypted RTSP port.
- [Setup, behavior and tests](../plugins/unifi-protect/README.md).

## 7a. Samsung TV (`samsung-tv`): functional

- **Protocol:** `GET http://<tv>:8001/api/v2/` for PowerState/model/MAC (no answer = deep
  standby); remote control over `wss://<tv>:8002/api/v2/channels/samsung.remote.control` with a
  token the TV issues after you accept a prompt (`samsung_tv.pair`); key clicks
  (`ms.remote.control`), installed apps and app launch (`ed.installedApp.get`, `ed.apps.launch`).
- **TVs:** any number, found by SSDP (`urn:samsung.com:device:RemoteControlReceiver:1`) or entered
  in `host`/`hosts`; each keeps its own pairing token and follows a new DHCP address. Each entity
  reports `connection` (paired, not_paired, waiting, refused, unreachable) and a `tvs` summary, which
  the Frame gallery shows.
- **Power on:** Wake-on-LAN through the new `wake` interface: the host sends the magic packet,
  only to a MAC you typed (`lan:wol:{config.mac}`, `lan:wol:{config.macs}`), each to the TV that
  reports it. Without one, turn_on explains what to add (and shows the MAC the TV reports).
- **Entities:** `media_player` (on/off, volume step, mute, play/pause/stop, ff/rewind, source =
  TV/HDMI1-4 + installed apps). Services `samsung_tv.send_key`, `samsung_tv.launch_app`.
- **Security:** the TV's self-signed certificate is pinned on first use; an impostor fails.
  WebSocket framing runs in the guest (`runewatt_sdk::ws`, reusable for UniFi).
- **Gap:** real volume level/mute state and current input aren't exposed locally; SmartThings has them.

## 7b. Samsung appliances (`samsung-smartthings`): functional

- **Protocol:** SmartThings cloud REST: `/v1/devices`, `/devices/{id}/status`,
  `POST /devices/{id}/commands`. Personal access tokens made after Dec 2024 expire in 24 h,
  so it uses an OAuth app (create one with the SmartThings CLI): `smartthings.authorize`
  returns the approval URL, `smartthings.finish {code}` completes it. Refresh tokens rotate
  and are persisted, as with ecobee. Fits the core contract unchanged.
- **Entities:** classified by capability: TV (power, input source, volume), climate, lock,
  appliance (washer/dryer/dishwasher job state and completion time), light, switch,
  binary and numeric sensors, plus battery, power, energy and humidity extras.
- **Next:** SmartThings subscriptions (webhook or SSE) instead of polling, which needs a host
  callback endpoint.

## 8. PowerView (`powerview`): functional

- **Protocol:** Gen 2 hub `/api/shades` (positions 0–65535, base64 names); Gen 3 gateway
  `/home/shades`, `PUT /home/shades/positions?ids=` (`primary` 0–1), `PUT /home/shades/stop?ids=`.
  Auto-detects via `/gateway/info` vs `/api/fwversion`. Plain HTTP on port 80.
- **Entities:** `cover` per shade (open/close/position/stop, battery). Optimistic position on
  move, confirmed by polling.
- **Next:** scenes, tilt/secondary rail (top-down/bottom-up, vanes), multi-gateway Gen 3
  (only the primary answers `/home/*`). Gen 3 also speaks Matter now.

## 9. Lutron Caséta (`lutron`): functional

- **Pairing (`lutron.pair`, once):** the plugin imports Lutron's published pairing credential
  into the host keystore, has the host **generate an RSA-2048 key** and a CSR, opens TLS to
  :8083 and waits (up to 3 minutes) for the bridge-button press, then sends the CSR. The bridge's
  signed certificate goes into the keystore and its CA into storage. The private key never
  enters the plugin.
- **Control:** TLS to :8081 with that certificate, verifying the bridge against its CA (no
  hostname check: bridge certs don't name the IP). LEAP requests for `/device`, `/button`, zone
  status; subscriptions to Pico buttons and occupancy; `CreateRequest` commands (`GoToLevel`,
  `GoToDimmedLevel` with fade, `GoToFanSpeed`, `Stop`).
- **Entities:** dimmers → `light` (brightness, transition), switches → `switch`, fan controllers →
  `fan` (25% steps), Serena/Triathlon shades → `cover`, occupancy groups → `binary_sensor`. Pico
  presses/releases fire `lutron_button_event` (device, area, button number, action).
- **Live updates:** the bridge pushes zone changes on the open connection; the plugin drains it
  every second and pings every minute. If the connection drops, entities go unavailable and it
  reconnects after 30 s.
- **Setup:** run `scripts/fetch-lutron-lap.sh` once (it pulls the pairing credential from
  pylutron-caseta into a git-ignored folder), rebuild, then call `lutron.pair` and press the button.
- **Next:** scenes (`/virtualbutton`), Pico LED states, RA3/HomeWorks QSX (same LEAP, area/control
  station model).

## 10. Philips Hue (`hue`): functional

- **Protocol:** CLIP v2 `https://<bridge>/clip/v2/resource/light` with `hue-application-key`;
  link-button pairing `POST /api` with `generateclientkey` via `hue_bridge.pair`; mDNS `_hue._tcp`.
- **TLS:** bridge certs come from Signify's private CA with CN = bridge id, so public-roots can't
  work; the plugin uses trust-on-first-use. Upgrade: `ca-pem` (Signify root) + `server-name`.
- **Entities:** `light` with HA attributes (brightness 0–255, color_mode, color_temp_kelvin with
  min/max, xy_color; RGB → xy conversion), transitions.
- **Next:** grouped lights/rooms/zones, scenes, motion/button sensors via `/eventstream/clip/v2`
  (SSE needs a streaming read; it polls every 5 s for now).

## 11. Zigbee (`mqtt` via Zigbee2MQTT): functional

- **Approach:** Zigbee2MQTT, which Runewatt downloads and runs itself for a USB stick
  (Settings › Radios, docs/radios.md), or one you run next to it (USB stick, or a network
  coordinator such as an SMLIGHT SLZB-06 on port 6638) with `homeassistant: true`. Z2M announces every device with
  MQTT discovery and the generic `mqtt` plugin turns those announcements into entities. A native
  Zigbee stack in wasm is possible later (network coordinators are reachable over `lan:tcp`) but
  would duplicate a very mature project.
- **The `mqtt` plugin:** MQTT 3.1.1 (user/password, optional TLS with a CA or TOFU pin),
  discovery for sensor, binary_sensor, switch, light (default and JSON schema), cover, lock, fan,
  climate and button; availability topics (all of a Z2M network goes unavailable when the bridge
  is offline); a small template subset (`{{ value_json.x | round(1) }}`); removal via empty
  retained configs; reconnect with resubscription. The same plugin covers Z-Wave JS UI, ESPHome,
  Shelly, Tasmota, ratgdo, OpenMQTTGateway and rtl_433.
- **Broker:** Runewatt's own (docs/mqtt-broker.md), which the plugin reaches as `runewatt`
  without a password, or one you run.
- **Next:** `json_attributes_topic`, color (xy/hs) lights, `select`/`number`/`event` components,
  device triggers (Z2M `action`), and a host `runewatt:mqtt` once several plugins share a broker.

## S1. HomeKit (`homekit`): functional

- **Protocol:** HAP over IP. mDNS `_hap._tcp` (TXT `id`, `md`, `ci`, `sf`, `c#`). Pair-setup:
  SRP-6a (RFC 5054 3072-bit group, SHA-512, user `Pair-Setup`, the setup code as password),
  then an encrypted exchange of Ed25519 long-term keys with HKDF-SHA512-derived keys.
  Pair-verify: X25519 with signatures from both sides, then every byte is ChaCha20-Poly1305
  framed (2-byte length as AAD, 1024-byte frames, counter nonces). HTTP inside:
  `GET /accessories`, `GET/PUT /characteristics`, `EVENT/1.0` pushes, `POST /pairings` to unpair.
- **Security:** the controller's Ed25519 key is generated in the host keystore and never enters
  the plugin, which asks the host to sign (`keystore.sign`). Accessories are pinned by their
  long-term public key; an impostor with the same id fails pair-verify (tested). The TCP grant
  is `lan:tcp:{discovered}:{discovered}`: only the port an accessory advertised, on its own address.
- **Entities:** thermostat (ecobee-style, with remote sensors as bridged accessories), temperature,
  humidity, occupancy, motion, contact, light (brightness, color temperature), switch, outlet,
  lock, window covering (with hold position), fan.
- **Verification:** the fake accessory in `crates/runewatt-plugin-harness/src/fakes/homekit.rs` is an independent
  server-side implementation; the SRP constants were also checked against aiohomekit's.
- **Next:** color (hue/saturation) lights, security systems, garage doors, buttons
  (programmable switch events), HAP-BLE (over `runewatt:ble`). The reverse direction, Runewatt
  in Apple Home, is `homekit-bridge` (S6).

## S2. Matter (`matter`): functional

- **Protocol:** WebSocket client for the Open Home Foundation Matter Server (port 5580). The
  server (matter.js since mid-2026; the archived python-matter-server has the same API) holds the
  fabric and does commissioning over BLE/Wi-Fi/Thread; the plugin follows node attributes
  (`"endpoint/cluster/attribute"`), reacts to `attribute_updated` and node events, and sends
  `device_command` / `write_attribute`.
- **Entities:** by cluster: OnOff/Level/ColorControl lights, plugs and switches; DoorLock (timed
  invokes); WindowCovering (Matter's 0 = open is flipped to Runewatt's 100 = open); Thermostat;
  temperature, humidity, illuminance, occupancy, contact/leak and battery sensors. Bridged
  devices (endpoint-level BridgedDeviceBasicInformation) become their own devices.
- **Services:** `matter_server.commission {code}` (manual code with dashes or `MT:` QR payload;
  asynchronous, result as a `matter_server_commissioning` event), `matter_server.remove`, `matter_server.set_wifi`,
  `matter_server.set_thread`. Switch presses arrive as `matter_server_event`.
- **Next:** color (hue/sat, xy), fans, energy metering, robot vacuums, Matter 1.4 device types,
  open commissioning windows (share a device back to Apple/Google Home).

## 12. MyQ (`esphome` with ratgdo): functional

- **Reality check:** Chamberlain has actively blocked third-party MyQ API access since Nov 2023
  (bot detection), and Home Assistant removed MyQ in 2023.12. A cloud MyQ plugin would be broken by
  design. The local path is **ratgdo**: a ~$30 board on the opener's Security+ terminals running
  ESPHome (or MQTT) firmware.
- **Plugin:** the generic `esphome` plugin (section S4). ratgdo's ESPHome firmware exposes the door
  as a `garage` cover with position, the opener light, a lock for the wireless remotes, obstruction,
  motion and wall-button sensors, an openings counter, sync/toggle buttons and the open/close
  duration numbers; the tests use a ratgdo-shaped fake with API encryption on.
- **Alternative:** ratgdo's MQTT firmware works through `mqtt`.

## S4. ESPHome (`esphome`): functional

- **Protocol:** native API on TCP 6053. Plaintext frames (`0x00`, varint length, varint type,
  protobuf) or Noise_NNpsk0_25519_ChaChaPoly_SHA256 (prologue `NoiseAPIInit\0\0`, PSK = the
  base64 API key): an empty hello frame, `0x00 + e/psk` handshake message, the server hello (name,
  MAC), then encrypted `type | length | protobuf` frames. Message ids and fields were taken from
  ESPHome's `api.proto`; framing from aioesphomeapi. The test device runs the responder side with
  the `snow` crate, so the hand-written client is checked against an independent implementation.
- **Session:** Hello + Authentication (always sent, empty without a legacy password), DeviceInfo,
  ListEntities, SubscribeStates; answers the device's pings and time requests, pings every 20 s,
  drops the link after 90 s of silence and reconnects, reusing entities.
- **Entities:** binary_sensor, sensor (rounded to the device's accuracy), text_sensor, switch,
  light (brightness, color temperature, RGB, effects, transitions), cover, fan, lock, button,
  number, climate. Keys are stable, so unique ids are `mac-domain-key`.
- **Discovery and keys:** mDNS `_esphomelib._tcp`; the TXT `api_encryption` flag tells it a key is
  needed, and keys are looked up by device name or address (or one default key). The keys are a
  list, `api_keys` (plugin 0.3.0), each entry a `device` and its hidden `key`; the older
  `encryption_keys` text (`device=key`) is still read, and the list wins for a device in both.
  Clear errors for a wrong key, a missing key and a key on a plaintext device.
- **Bluetooth:** devices that advertise passive-scan proxy support get
  `SubscribeBluetoothLEAdvertisements(raw)`; BTHome v2 service data (UUID 0xFCD2) becomes sensors
  and binary sensors per BLE address, decoded by the same code as the `bthome` plugin (in
  `ble-formats`, v0.3.120), encrypted devices too with a bindkey under `bluetooth_bindkeys`; buttons and
  dimmers fire `esphome_native_ble_button`, repeats of a packet id or an encryption counter
  (several proxies hear the same advert) are dropped, and silent sensors go unavailable after
  15 min, except those that only send on events. Xiaomi MiBeacon (0xFE95
  service data, encrypted too, with a bindkey under `bluetooth_bindkeys`; Yeelight remotes fire
  `esphome_native_ble_button`), Qingping (0xFDCD) and Govee,
  Inkbird, ThermoBeacon and SensorPush manufacturer data (the service UUID lists, 16 and 128-bit,
  are read too, for devices known by them) are
  read by the `ble-formats` crate that `ble-sensors` (28) uses, into the same `ble-<address>-<reading>`
  entities, with the proxy in a `via` attribute; those go unavailable after an hour.
  `bluetooth_bindkeys` (plugin 0.2.0) is a list of devices, each with its `address`, `bindkey`
  (32 hex digits, 24 for older Xiaomi devices) and an optional `name`; the older `bindkeys`
  text setting (an address, a space and a key on each line) is still read, and the list wins
  for an address in both.
- **Next:** `select`/`event`/`valve`/`media_player` entities,
  user-defined actions, voice assistant streams.

## S5. Z-Wave (`zwave-js`): functional

- **Protocol:** WebSocket client for Z-Wave JS Server (Z-Wave JS UI's "WS Server", default port
  3000): version banner, `initialize` with a schema (falls back to `set_api_schema`),
  `start_listening` for the full node dump, then `value updated` / `value added` /
  `value notification` / `dead` / `alive` / `ready` and controller events. Writes are
  `node.set_value`; devices report the resulting `currentValue`.
- **Entities by command class:** Binary Switch → switch; Multilevel Switch → light (or a shade for
  motor-control devices); Door Lock → lock; Barrier Operator → garage-door cover; Thermostat Mode +
  Setpoint + Operating State (+ the endpoint's temperature) → climate; Multilevel Sensor, Meter
  and Battery → sensors; Binary Sensor and Notification (motion, door, leak, smoke) → binary
  sensors; other notification values as text sensors. Central Scene presses fire
  `zwave_js_server_central_scene`.
- **Inclusion:** `zwave_js_server.include {pin}` starts S2 inclusion; the plugin grants the requested
  security classes and answers the DSK prompt with the PIN, or fires
  `zwave_js_server_inclusion {stage: pin_needed, dsk}` and waits for `zwave_js_server.provide_pin`.
  `zwave_js_server.exclude`, `zwave_js_server.stop`.
- **Next:** configuration parameters, color switches, multilevel covers with tilt, sirens, firmware
  updates, SmartStart QR provisioning.

## S6. HomeKit bridge (`homekit-bridge`): functional

- **What it does:** Runewatt appears in the Home app as a bridge with one accessory per entity you
  list in its config, so Siri, Home-app scenes, Apple Watch and HomePod/Apple TV automations can
  control anything Runewatt controls (a Z-Wave lock, a Caséta dimmer, a ratgdo garage door).
  Equivalent to Home Assistant's HomeKit Bridge integration.
- **Protocol:** the accessory side of HAP over IP: pair-setup as SRP-6a *server* with the setup
  code, Ed25519 long-term keys (the bridge key lives in the host keystore), pair-verify, encrypted
  sessions, `GET /accessories`, `GET/PUT /characteristics` with `ev` subscriptions, `EVENT/1.0`
  notifications, `POST /pairings` so the first iPhone can share access with the household.
- **Contract:** the first plugin that accepts connections: `lan:listen:hap` (host-owned socket,
  LAN clients only, stable port) and `lan:advertise:mdns:_hap._tcp.local.` (host-made announcement
  with the host's address), plus `entities:read`, `events:subscribe:state_changed` and
  `services:call` for the domains it can control. Requests are answered on `runewatt.lan_ready`
  events rather than by polling.
- **Accessories:** light (on, brightness), switch, outlet, lock, window covering, garage door,
  temperature/humidity, motion/occupancy/contact, thermostat (°F entities converted both ways),
  fan. Accessory ids are stable per entity (Apple Home keeps rooms and scenes), and `c#` bumps when
  the set changes so iOS refetches.
- **Settings (v0.2.0):** `accessories`, one entry per entity: `entity`, `type` (`auto` works it
  out from the entity's domain, device class and unit; or one of the accessory kinds, with
  on/off-only lights and fans) and an optional `name`. The 0.1 setting, `entities` lines of
  `entity_id[:type[:Display Name]]`, is still read alongside it (an entity in both takes the
  list's type and name) and stays in the schema as deprecated, shown only while it holds lines.
- **Safety:** one pair-setup at a time, back-off after 10 wrong codes and lock-out after 100,
  forbidden trivial setup codes never generated, only admin controllers can manage pairings, and
  removing the last admin makes it pairable again.
- **Verification:** driven end to end by the `homekit` controller plugin (which was itself
  checked against an independent fake accessory): pairing, all accessory types, Apple-side writes
  becoming Runewatt service calls, Runewatt changes arriving as events, wrong codes, a second admin,
  restarts and unpairing. **Not yet tried with a real iPhone**; the harness's live mode can do that
  (`run homekit-bridge`, real listener + mDNS responder).
- **Next:** color lights, security systems, TVs (HomeKit TV accessory with inputs), cameras
  (HomeKit Secure Video needs its own SRTP pipeline), per-accessory names/rooms from Runewatt areas, an accessory-mode option
  for single devices.

## S7. RTSP camera (`rtsp-camera`): functional

- **What it does:** any camera with an RTSP stream (most IP cameras: Reolink, Amcrest, Hikvision,
  Dahua, TP-Link Tapo, UniFi Protect's RTSP output, an NVR's restream) becomes a `camera` entity that
  plays live in the web app. Equivalent to Home Assistant's Generic Camera, with the video relayed
  by Runewatt (docs/cameras.md).
- **Config:** `host` (required), `name`, `rtsp_port` (554), `path` (`/stream1`), `username`,
  `password` (stored write-only), `snapshot_path` with `http_port` (80) for stills, and
  `check_seconds` (60, at least 15).
- **Contract:** `lan:tcp:{config.host}:{config.rtsp_port}` and `lan:http:{config.host}`, plus the
  `camera` entity domain. The plugin itself only sends RTSP `OPTIONS` every `check_seconds` (the
  entity shows `unavailable` after two misses, and `brand` comes from the camera's `Server`
  header). It answers `camera.stream_source` with the addresses and login; the core connects,
  after checking them against those same grants. The password never reaches a browser.
- **Verification:** harness tests (the answer, other ports, no login, offline), and end to end in
  `crates/runewatt-server/tests/plugins_e2e.rs`: the real wasm plugin's camera is refused on loopback
  (not granted) and streams H.264 from a LAN address. Played in Chromium over WebRTC and over the
  WebSocket stream against the test camera. **Not yet tried with a physical camera.**
- **Next:** `rtsps://`, a sub-stream for dashboards and main stream when
  opened, MJPEG cameras.

## 13. WiZ lights (`wiz`): functional

- **Protocol:** JSON over UDP port 38899. A `registration` broadcast finds bulbs;
  `getSystemConfig` gives the MAC address and module name, `getPilot` the state, `setPilot`
  changes it. Bulbs typed into `hosts` are used as well, or alone with `discover` off.
- **Contract:** `lan:udp-broadcast:38899` to find bulbs, `lan:udp:{discovered}:38899` for each
  one that answered (the broadcast makes them `{discovered}`), `lan:udp:{config.hosts}:38899`
  for typed addresses. The first plugin on `runewatt:udp`.
- **Entities:** `light` per bulb, by MAC address. The module name says what it can do: `RGB`
  (color temperature and RGB), `TW` (color temperature) or `DW` (dimming only). Brightness
  maps to WiZ's 10–100%, color temperature to 2200–6500 K. Polled every 10 s; unavailable after
  three missed polls. `wiz_lights.discover` looks for new bulbs, as it does every 10 minutes.
- **Verification:** harness tests against fake bulbs (discovery, attributes, commands, typed
  addresses, polling and offline bulbs, strays dropped). **Not yet tried with real bulbs.**
- **Next:** scenes as effects, per-bulb color temperature ranges (`getModelConfig`), push
  updates (`syncPilot`, which needs a registration the bulbs send to).

## 14. LIFX lights (`lifx`): functional

- **Protocol:** the binary LAN protocol on UDP port 56700: a 36-byte header (size, protocol,
  source, target MAC, flags, sequence, message type), then the payload, all little-endian. A
  tagged `GetService` broadcast finds bulbs; `GetVersion` gives the product, `GetLabel` the
  name, `LightGet` the state. `LightSetColor` and `SetLightPower` change it, with a transition,
  and are acknowledged. Answers are matched by source, sequence and type, so other
  controllers' traffic is skipped.
- **Contract:** `lan:udp-broadcast:56700`, `lan:udp:{discovered}:56700` and
  `lan:udp:{config.hosts}:56700`, as for WiZ.
- **Entities:** `light` per bulb, by MAC address, named by its label. Color products get `hs`
  and color temperature (1500–9000 K); white-only products (a list of product ids) get color
  temperature (2700–6500 K). RGB from a call becomes hue and saturation. Polled every 10 s;
  unavailable after three missed polls. `lifx_lights.discover` looks for new bulbs, as it
  does every 10 minutes.
- **Verification:** harness tests against fake bulbs (discovery, attributes, commands and
  transitions, typed addresses, polling and offline bulbs, answers to others skipped).
  **Not yet tried with real bulbs.**
- **Next:** per-product color temperature ranges (LIFX's product list), multizone strips and
  tiles, effects (waveforms).

## 15. Govee lights (`govee`): functional

- **Protocol:** Govee's LAN API, JSON over UDP. A `scan` to multicast group
  239.255.255.250 port 4001 finds lights; they answer to port 4002 on the asking machine,
  whoever asked, so the plugin opens its socket there. `devStatus` (state), `turn`,
  `brightness` and `colorwc` (RGB or color temperature) go to port 4003. Commands aren't
  acknowledged. Each light needs "LAN Control" switched on in the Govee app.
- **Contract:** `lan:udp-multicast:239.255.255.250:4001` to find lights, `lan:udp-bind:4002`
  for their answers, `lan:udp:{discovered}:4003` to control the ones that answered;
  `lan:udp:{config.hosts}:4001` and `:4003` for typed addresses (a scan sent straight to one).
  The first plugin on multicast and a fixed port.
- **Entities:** `light` per device, by device id, named by model and the id's last digits.
  Color temperature (2000–9000 K) and RGB. After a command the state shows what was sent; the
  poll every 10 s corrects it. Unavailable after three missed polls. `govee_lights.discover`
  looks for new lights, as it does every 10 minutes.
- **Limits:** only one program per machine can listen on port 4002, so it can't run beside
  another Govee integration on the same machine; it says so if the port is taken.
- **Verification:** harness tests against fake lights (multicast discovery, answers to the fixed
  port, commands, typed addresses, polling and offline lights, answers kept to the light that
  sent them). **Not yet tried with real lights.**
- **Next:** which models do color temperature (the LAN API doesn't say), scenes (cloud only).

## 16. Yeelight (`yeelight`): functional

- **Protocol:** an SSDP-style `M-SEARCH` (`ST: wifi_bulb`) to multicast group
  239.255.255.250 port 1982 finds bulbs, or one sent straight to a typed address. The answer
  carries the id, model, supported methods and state. Control is JSON lines over TCP port
  55443: `get_prop`, `set_power`, `set_bright`, `set_ct_abx`, `set_rgb`, with `smooth` and a
  duration for transitions. One connection per bulb, kept open and made again after a failure;
  `props` notifications on it are applied as they're read. Each bulb needs "LAN Control"
  switched on in the Yeelight app.
- **Contract:** `lan:udp-multicast:239.255.255.250:1982` to find bulbs (each that answers
  becomes `{discovered}`), then `lan:tcp:{discovered}:55443`; `lan:udp:{config.hosts}:1982`
  and `lan:tcp:{config.hosts}:55443` for typed addresses. The first plugin on both extensions:
  UDP to find, TCP to control.
- **Entities:** `light` per bulb, by id, named by the bulb's own name or its model. What it
  supports decides the color modes: `set_rgb` (color and color temperature, 1700–6500 K),
  `set_ct_abx` (color temperature, 2700–6500 K) or neither (dimming only). Bulbs refuse
  changes while off, so `turn_on` powers them first. Polled every 30 s; unavailable after three
  missed polls. `yeelight_lights.discover` looks for new bulbs, as it does every 10 minutes.
- **Verification:** harness tests against fake bulbs (multicast discovery, non-Yeelight answers
  skipped, commands and transitions, one kept connection, typed addresses, polling, offline
  bulbs and reconnecting). **Not yet tried with real bulbs.**
- **Next:** color flows as effects, the background light of ceiling lamps, music mode.

## 17. KNX (`knx`): functional

- **Protocol:** KNXnet/IP tunneling to the KNX IP interface or router the user names, on UDP
  port 3671, in NAT mode (the gateway answers to the address and port that asked). Group
  telegrams travel as cEMI `L_Data` frames inside `TUNNELING_REQUEST`s, each acknowledged
  both ways. A `CONNECTIONSTATE_REQUEST` each minute keeps the tunnel open; when the gateway
  stops answering or forgets the tunnel, the plugin opens a new one and reads every state
  address again. Gateways allow only a few tunnels (often one to four), and the plugin uses
  one.
- **Discovery:** with no address set, `SEARCH_REQUEST` and `SEARCH_REQUEST_EXTENDED` (with
  a 0.0.0.0 endpoint, so answers come back to the asking socket) go to 224.0.23.12:3671 and
  answers are collected for 3 seconds. Each device is logged with its friendly name and
  individual address; the first whose service families include tunneling is used. A gateway
  that stops answering is searched for again, and followed to a new address.
- **Contract:** `lan:udp:{config.host}:3671`, `lan:udp-multicast:224.0.23.12:3671` and
  `lan:udp:{discovered}:3671`.
- **Entities:** KNX devices don't describe themselves, so entities come from config, one
  entry each in `entity_list` (v0.2.0): `type`, `name` and `group_address`, then the fields
  its type uses: `light` (`state_address`, `brightness_address`,
  `brightness_state_address`), `switch` (`state_address`), `binary_sensor` (`invert`,
  `device_class`), `sensor` (`value_type` = temperature, humidity, illuminance, percent or
  float: DPT 9 and DPT 5.001) and `cover` (`stop_address`, `position_address`,
  `position_state_address`; KNX's 100% closed is shown as 0% open). The main address is the
  one commands go to; telegrams on it from wall switches change the state too. Actuators
  report on their state addresses; without one the entity shows what was sent.
- **Settings from 0.1:** one line per entity in `entities` (`type | name | group address |
  key=value ...`, the same options), now a deprecated setting the form shows only while it
  holds lines. Lines are still read after the entries and become the same entities with the
  same unique ids (`light_1_0_1`); a line for a type and group address an entry already has
  is passed over and logged.
- **Verification:** harness tests against a fake gateway and bus (the tunnel and its acks,
  reading states, commands with actuator feedback, telegrams from other devices, covers, a
  lost tunnel and an offline gateway, a full gateway, config errors in entries and lines, a
  search answered by a gateway and a coupler that doesn't tunnel, a search no one answers,
  0.1 lines alone and mixed with entries showing the same entities); unit tests that entries
  and lines parse alike. **Not yet tried with a
  real KNX installation.**
- **Next:** KNX IP Secure, routing mode (multicast 224.0.23.12), more datapoint types
  (climate, scenes), importing group addresses from an ETS project export.

---

## 18. BTHome sensors (`bthome`): functional

- **Protocol:** BTHome v2 advertisements, heard by the host's own Bluetooth adapter: service
  data for UUID 0xFCD2, a device-info byte, then `object id | little-endian value` pairs.
  Encrypted devices use AES-CCM with a per-device bindkey (nonce: MAC, `d2 fc`, device-info
  byte, 4-byte counter; 4-byte tag); packets with an older counter are dropped as replays.
  The same BTHome sensors also work through ESPHome Bluetooth proxies (`esphome`), for hosts
  without an adapter in range.
- **Contract:** `ble:scan:service:fcd2`, nothing else: it never connects, and hears only
  devices that announce BTHome.
- **Entities:** one device per sensor, named from its advertisement, with a sensor or binary
  sensor for each reading it sends (temperature, humidity, pressure, battery, CO2, power,
  energy, door, window, motion, moisture and about 50 more). Buttons and dimmers fire
  `bthome_ble_event`. Sensors that send on a schedule go unavailable after an hour of silence
  (configurable); ones that send only on events don't.
- **Config:** `encrypted_devices` (plugin 0.2.0), a list of devices, each with its `address`,
  its 32-digit `bindkey` and an optional `name`; the older `keys` text setting (an address, a
  space and a key on each line) is still read, and the list wins for an address in both.
  `unavailable_minutes` (60).
- **Verification:** unit tests of the decoder against the spec's examples (the encryption
  example included), and harness tests against fake sensors (plain and encrypted readings,
  a tampered packet, repeated packets, buttons, silence, bad keys). **Not yet tried with
  real devices or a real adapter.**
- **Next:** BTHome v1. Xiaomi, Qingping, Govee, Inkbird, ThermoBeacon and SensorPush sensors have their own plugin (`ble-sensors`, 28).

---

## 19. SwitchBot (`switchbot`): functional

- **Protocol:** each device advertises its state in service data for UUID 0xFD3D (0x0D00 on
  older firmware), byte 0 being the model letter. Bots and Curtains take commands over GATT:
  a write to `cba20002-224d-11e6-9fb8-0002a5d5c51b` (`57 01 01` on, `57 01 02` off, `57 01
  00` press, `57 0f 45 01 05 ff <position>` to move a curtain), answered by a notification
  on `cba20003-…` whose first byte is 1 when it worked. Each command connects and
  disconnects, as the devices sleep in between.
- **Contract:** `ble:scan:service:fd3d`, `ble:scan:service:0d00` and
  `ble:connect:{discovered}`: it hears only SwitchBot devices and connects only to the
  ones it heard.
- **Entities:** Bot (a switch in switch mode, a button in press mode), Curtain (a cover with
  position; SwitchBot's 0 open is turned around to Home Assistant's 100 open), Meter and Meter
  Plus (temperature, humidity), Contact Sensor (door, motion), Motion Sensor; every device
  has a battery sensor. Devices not heard for an hour go unavailable.
- **Verification:** unit tests of the advertisement decoder and the commands, and harness
  tests against fake devices (meters and sensors, switch and press Bots, a curtain moving,
  a device out of reach, a Bot with a password). **Not yet tried with real devices or a
  real adapter.**
- **Next:** encrypted devices (locks, the newer models with manufacturer data), Bots with a
  password, Blind Tilt, plugs.

---

## 20. WLED (`wled`): functional

- **Protocol:** WLED's JSON API over HTTP on port 80: `GET /json` (state, info, effect
  names), `GET /presets.json`, and `POST /json/state` with a partial state and `"v": true`,
  which answers with the new state. Polled every 10 seconds. Found by mDNS `_wled._tcp`
  (again every 10 minutes, or on `wled_lights.discover`), or at addresses typed in.
- **Contract:** `lan:discover:mdns:_wled._tcp.local.`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`.
- **Entities:** a light per controller (on/off, brightness for the whole strip, the main
  segment's RGB or RGBW color and effect, transitions) and a preset select when it has
  presets. Controllers are keyed by MAC, so one that gets a new address is the same light.
- **Verification:** harness tests against fake controllers (discovery, RGB and RGBW, colors,
  effects, transitions, presets, changes made in the WLED app, a controller going away and
  coming back, typed addresses). **Not yet tried with a real controller.**
- **Next:** a light per segment, palettes, effect speed and intensity, CCT strips, the
  WebSocket for instant updates.

---

## 21. Roku (`roku`): functional

- **Protocol:** ECP over HTTP on port 8060: `GET /query/device-info` (name, model, serial,
  TV or player, power mode), `/query/active-app`, `/query/apps` and `/query/media-player`;
  `POST /keypress/<key>` and `POST /launch/<app id>`. Polled every 5 seconds. Found by SSDP
  `roku:ecp` (again every 10 minutes, or on `roku_ecp.discover`), or at addresses typed in.
  Newer Roku OS versions need "Control by mobile apps" allowed in the advanced system
  settings; commands refused for that reason say so.
- **Contract:** `lan:discover:ssdp:roku:ecp`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`.
- **Entities:** a media player per device, keyed by serial number: playing, paused, idle
  (home screen) or off; the installed apps (and Home) as sources; play, pause, next and
  previous. TVs also turn on and off and have volume steps and mute. `roku_ecp.send_key`
  presses any remote button.
- **Verification:** harness tests against fake TVs and players (discovery, launching apps,
  the Play toggle, TV power and volume, changes made with the remote, the "Control by mobile
  apps" lockout, a device going away and coming back, typed addresses). **Not yet tried with
  a real device.**
- **Next:** TV inputs and channels as sources, app icons as artwork, text entry.

---

## 22. Yamaha MusicCast (`musiccast`): functional

- **Protocol:** Yamaha Extended Control, HTTP JSON on port 80 under
  `/YamahaExtendedControl/v1/`: `system/getDeviceInfo`, `getFeatures` (zones, inputs, sound
  programs, volume ranges), `getNameText`, `getNetworkStatus`, `<zone>/getStatus` and
  `netusb/getPlayInfo`; commands are GETs (`setPower`, `setVolume`, `setMute`, `setInput`,
  `setSoundProgram`, `netusb/setPlayback`). A nonzero `response_code` becomes an error that
  says what it means (a zone in standby answers "guarded"). Polled every 10 seconds.
- **Discovery:** an SSDP search for UPnP media renderers (again every 10 minutes, or on
  `musiccast.discover`); each renderer that answers gets one `getDeviceInfo`, and those that
  answer like MusicCast are added. Or addresses typed in.
- **Contract:** `lan:discover:ssdp:urn:schemas-upnp-org:device:MediaRenderer:1`,
  `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **Entities:** a media player per zone (main, zone 2 ...), keyed by device id and zone, named
  as in the MusicCast app: power, volume as a fraction of the zone's own range, mute, the
  zone's inputs as sources, sound programs as sound modes. On network and USB inputs also
  play, pause, stop, next, previous, and title, artist, album, artwork and position.
- **Verification:** harness tests against a fake two-zone receiver (discovery next to a
  renderer that isn't MusicCast, volume and mute, sound programs, inputs per zone, playback,
  standby refusals, changes made in the MusicCast app, the receiver going away and coming
  back, typed addresses). **Not yet tried with a real device.**
- **Next:** MusicCast link groups, tuner and CD play info, presets, the UDP event stream for
  instant updates.

---

## 23. Awair (`awair`): functional

- **Protocol:** the Awair Local API, HTTP JSON on port 80: `GET /air-data/latest` (readings)
  and `GET /settings/config/data` (device id, MAC, firmware). Polled every 30 seconds. The
  Local API has to be turned on per monitor in the Awair Home app (Awair+ › Awair APIs ›
  Local API); until it is, the monitor answers 404 and the log says how to turn it on.
- **Discovery:** mDNS `_http._tcp` services named `AWAIR-...` (again every 10 minutes, or on
  `awair.discover`); other HTTP services are ignored. Or addresses typed in.
- **Contract:** `lan:discover:mdns:_http._tcp.local.`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`.
- **Entities:** a sensor per reading the monitor reports, keyed by device id: Awair score,
  temperature, humidity, CO₂, VOC, PM2.5, PM10, dew point, absolute humidity, and on an Omni
  illuminance and sound level.
- **Verification:** harness tests against a fake Element and Omni (discovery next to an HTTP
  service that isn't Awair, every reading, polling, a monitor going away and coming back, the
  Local API turned on after setup). **Not yet tried with a real monitor.**
- **Next:** display and LED settings; the Awair cloud API for monitors without the Local API.

---

## 24. SofaBaton X2 (`sofabaton`): functional

- **Protocol:** the X2 hub's Home Assistant link, which is MQTT through a broker set in the
  SofaBaton app: Runewatt's own (docs/mqtt-broker.md, the plugin's default) or one you run. Topics are `activity/<hub MAC>/...`: `list_request`/`list` for
  activities, `keys_request`, `macro_keys_request` and `favorites_keys_request` with their
  `*_list` answers, `activity_control_down` to start and stop activities,
  `activity_control_up` for changes (also those made on the remote), and `keys_control`,
  `macro_keys_control`, `favorites_keys_control` to press keys. The hub answers one request
  at a time, so requests are queued. SofaBaton hasn't published these messages; this follows
  the community integration's reading of them, and accepts the activity id at the top of an
  answer or inside `data`. The MQTT packet code is shared with the `mqtt` plugin.
- **Contract:** `lan:tcp:{config.broker}:1883`, `lan:tcp:{config.broker}:8883`.
- **Entities:** per hub an Activity select (Off plus each activity), a switch per activity, a
  button per macro and per favorite. `sofabaton.send_key` presses a remote key (by name or
  number) in the activity that's on or a named one. Hubs whose MAC isn't set are added when
  they first say something on the broker. Activities are asked for every 5 minutes; two
  unanswered requests in a row and the hub shows as unavailable.
- **Verification:** harness tests against a fake hub on a fake broker (activities, macros,
  favorites, starting and stopping from switches and the select, keys, changes made on the
  remote, a hub found without its MAC, the link going quiet and coming back). **Not yet
  tried with a real hub.**
- **Next:** X1 and X1S hubs (their own local protocol, no MQTT), device commands outside an
  activity, remote button presses as automation triggers.

---

## 25. Shelly (`shelly`): functional

- **Protocol:** Shelly's Gen2+ RPC over HTTP. `GET /shelly` says what the device is (id, MAC,
  model, generation, whether a password is on) and never needs the password; everything else
  is JSON-RPC posted to `/rpc`: `Shelly.GetConfig` (channel names), `Shelly.GetStatus`
  (every component's state, polled every 10 seconds), and `Switch.Set`/`Toggle`,
  `Cover.Open`/`Close`/`Stop`/`GoToPosition` and `Light.Set`/`Toggle`. With a password on,
  requests are signed with HTTP digest authentication (SHA-256, user `admin`); the device's
  nonce is kept and used until it asks again.
- **Notifications (v0.3.113):** the same RPC over a WebSocket on `/rpc`. After a first call
  carrying a `src` of its own (`runewatt-<random>`), the device sends `NotifyStatus` (only
  the fields that changed, deep-merged over the last full status so a frame with just
  `apower` doesn't turn the relay off), `NotifyFullStatus` and `NotifyEvent`. With a
  password on, the first call comes back as error 401 with the digest challenge as JSON in
  its message; each frame after carries `auth` (`realm`, `username`, `nonce`, `nc` as a
  number, `cnonce`, `response` over HA2 = SHA-256 of `dummy_method:dummy_uri`). Button
  inputs' `single_push`, `double_push`, `triple_push`, `long_push`, `btn_down` and `btn_up`
  fire `shelly_devices_click` (`device_id`, `device`, `input`, `channel` from 1,
  `click_type`). A closed socket is opened again after 10 seconds, one that can't be opened
  every minute; polling carries on underneath.
- **Discovery:** mDNS `_shelly._tcp` (again every 10 minutes, or on `shelly_devices.discover`), which
  only Gen2 and later devices announce. Or addresses typed in. A first-generation device
  typed in is left alone with a note in the log to use MQTT for it.
- **Contract:** `lan:discover:mdns:_shelly._tcp.local.`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`, `lan:tcp:{discovered}:80`, `lan:tcp:{config.hosts}:80`.
- **Entities**, keyed by device id: a `switch` per relay, a `cover` per shutter (with
  position once calibrated), a `light` per dimmer channel, a `binary_sensor` per switch
  input, and sensors for power, energy (kWh), voltage and current on relays, shutters,
  dimmers, the PM Mini and the Pro EM and 3EM, plus temperature, humidity, illuminance and
  battery on sensors like the H&T. Channels take their names from the device, or the
  device's name (numbered when there are several).
- **Verification:** harness tests against a fake Plus 1PM, Plus 2PM in shutter mode, Plus
  Wall Dimmer, Pro 4PM and Shelly 1 (discovery, every entity kind, commands, positions,
  digest sign-in with right and wrong passwords and a changed nonce, a device going away and
  coming back, a first-generation device left alone), and over the fake's WebSocket:
  partial notifications laid over the status, a password challenge answered, button
  presses as events (and other events ignored), a dropped socket opened again. The
  WebSocket sign-in follows the published API description and an open-source client's
  reading of it. **Not yet tried with a real device.**
- **Next:** `event` entities for buttons, RGB and RGBW channels, Gen1 devices over their HTTP API, BLU devices through a gateway.

---

## 26. Modbus TCP (`modbus`): functional

- **Protocol:** Modbus TCP on port 502 (configurable): read holding and input registers (3,
  4), coils and discrete inputs (1, 2); write a coil (5) and holding registers (6, 16). One
  connection per address, kept between polls (every 15 seconds) and opened again once if
  the device closed it. Exceptions are logged by name with the unit they came from.
- **SunSpec:** the `SunS` marker at 40000, 0 or 50000, then the model chain. Each common
  model starts a device (maker, model, firmware, serial), so an inverter and its meter are
  separate. Inverter models 101–103 (integers with scale factors) and 111–113 (floats),
  meter models 201–204, and basic storage 124 (v0.3.123: charge, voltage, stored Ah, maximum
  charge power, reserve and `ChaSt` as an enum sensor; offsets from SunSpec's model file),
  and the battery base model 802 (v0.3.128: charge, health, voltage, current, power, capacity,
  cycles, highest and lowest cell voltage and `ChaSt`); values marked as not implemented show as unknown. Probed at unit 1,
  or the unit ids listed in the settings.
- **Register map:** for everything else, one entry per register in `register_list` (v0.2.0):
  `entity`, `name`, `address`, `unit_id`, `table` and `register`, then the data type (16, 32
  and 64-bit integers, 32 and 64-bit floats), `low_word_first`, `scale`, `offset`,
  `precision`, `unit_of_measurement`, `device_class` and `state_class`, `on_value` and
  `off_value` for holding-register switches, and `min`, `max` and `step` for numbers. A bad
  entry stops the plugin with its number and name.
- **Settings from 0.1:** one line per register in `registers` (`entity | name |
  address[/unit] | table register | options`), now a deprecated setting the form shows only
  while it holds lines. Lines are still read after the entries and become the same
  registers with the same unique ids; a line for a register an entry already has (same
  entity type, address, unit, table and register) is passed over and logged.
- **RTU over TCP (v0.3.121):** addresses under `rtu_gateways` (port `rtu_port`, 8899 by
  default) are RS-485 adapters in transparent mode: requests go out as RTU frames (unit,
  PDU, CRC-16 with polynomial 0xA001, low byte first) and answers are framed by their function
  code (byte count for reads, 6 bytes for writes, 3 for exceptions) and checked by CRC. A
  late, garbled or wrong-unit answer closes the connection, since RTU has no transaction id.
- **Batched reads (v0.3.122):** registers in one table and unit no more than 8 registers
  apart share a request (up to 120 registers); a device that refuses the range with
  exception 2 or 3 has those registers read one at a time from then on.
- **Contract:** `lan:tcp:{config.hosts}:{config.port}`, `lan:tcp:{config.rtu_gateways}:{config.rtu_port}`.
- **Entities:** SunSpec sensors keyed by maker and serial, with an enum `Status` on
  inverters; mapped `sensor`, `binary_sensor`, `switch` and `number` entities keyed by
  address, unit, table and register. Three missed polls and a unit's entities are
  unavailable; other units at the same address carry on.
- **Verification:** harness tests against a fake Modbus TCP server: a Fronius inverter (103)
  with a battery (124) and meter (203) in one SunSpec chain; a battery bank (802); a heat pump's register map (int16 with a scale,
  little-endian uint32, a discrete input, a coil switch, a holding-register switch with its
  own on value, a number with limits, a second unit behind the gateway); writes; the device
  dropping the connection; an unreachable unit; an outage and recovery; bad settings; the
  same heat pump on an RS-485 bus behind an RTU gateway, including a device dropping off the
  bus; neighboring registers and coils read together (counted in requests), and a device
  that refuses a range read one register at a time; 0.1 register lines alone and mixed with
  entries showing the same entities. CRC-16 is checked against the serial line guide's example and the standard check value.
  **Not yet tried with a real device.**
- **Shared code:** the Modbus client, framing and SunSpec reader live in `plugins/modbus-protocol`,
  shared with `solaredge`.
- **Next:** Modbus RTU on a serial port of the Runewatt machine, SunSpec lithium-ion details
  (803–805), writing SunSpec controls, bundled maps for popular devices.

---

## 27. Nanoleaf (`nanoleaf`): functional

- **Protocol:** the Open API, HTTP on port 16021. A token comes from `POST /api/v1/new`
  in the 30 seconds after the controller's power button is held (403 otherwise); the
  plugin asks each unpaired panel every 5 seconds, so holding the button is the whole
  pairing. `GET /api/v1/<token>/` (polled every 10 seconds) has the name, serial, model,
  firmware, state and effects; `PUT .../state` and `PUT .../effects` change them.
- **Discovery:** mDNS `_nanoleafapi._tcp` (again every 10 minutes, or on
  `nanoleaf.discover`), addresses typed in, and the address each paired panel was last seen
  at.
- **Contract:** `lan:discover:mdns:_nanoleafapi._tcp.local.`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`.
- **Storage:** tokens by serial number, with the last address, so restarts don't pair again
  and a panel at a new address is recognized. A reset panel refuses its token: it goes
  unavailable and the log asks for the button again.
- **Entities:** one `light` per panel set, keyed by serial number: brightness, hs color,
  color temperature (1200 to 6500 K), the panels' effects, transitions.
- **Verification:** harness tests against a fake Canvas and Shapes (pairing refused then
  accepted, the token kept over a restart, colors, temperature, effects, a change made in
  the app, an outage, a reset panel paired again, a typed address). **Not yet tried with a
  real device.**
- **Next:** touch gestures as events (the panels' event stream), per-panel colors.

---

## 28. Bluetooth thermometers and sensors (`ble-sensors`): functional

- **Protocol:** advertisements heard by the host's own Bluetooth adapter. Xiaomi MiBeacon:
  service data for UUID 0xFE95 (frame control, device type, packet id, MAC, capability,
  then `id | length | value` objects); version 4 and 5 encryption is AES-CCM with the
  device's bindkey (nonce: reversed MAC, device type, packet id, 3-byte counter; 4-byte
  tag; associated data `0x11`). Versions 2 and 3 (v0.3.119) use AES-CCM's counter mode
  alone: the 24-digit bindkey with `8d3d3c97` in its middle, the nonce the first five bytes,
  three of the four bytes after the objects and five of the reversed MAC; with no tag, a
  wrong key shows as objects that don't fit. Object 0x1001 (buttons) fires
  `ble_sensors_button`: Yeelight remotes' buttons by name, the dimmer's presses, long
  presses and turns with their count. Govee: manufacturer data from 0xEC88 (H5072, H5075 packed
  24-bit temperature and humidity; H5074 hundredths), 0x8801 (H5179) and 0x0001 with a
  `GVH51` name (H5101, H5102, H5177 ...). Qingping (v0.3.106): service data for 0xFDCD
  (frame control with 0x40 for events, device id, MAC, then `id | length | value` objects:
  temperature and humidity, battery, door, pressure, motion and light, illuminance, PM2.5
  and PM10, CO2, VOC index, noise; 0x0F is a packet counter, 0x18 a capability bitmap).
  Inkbird (v0.3.106): known by name (`sps` IBS-TH, `tps` IBS-TH2, `ITH-...`, `IBS-P02B`);
  the 9-byte ones carry the temperature in hundredths in the company id's two bytes, then
  humidity in hundredths and the battery at byte 7; the 18-byte ones tenths at bytes 6 to 9
  and the battery at 10. Inkbird barbecue thermometers (v0.3.112): `iBBQ` or `xBBQ` names,
  12, 14, 18 or 22 bytes counting the company id for 1, 2, 4 or 6 probes, each a signed
  little-endian number of tenths from byte 10; 0xFFFF is an unplugged probe (unavailable).
  ThermoBeacon (v0.3.112): the company id is the device type (0x10, 0x11, 0x14, 0x15,
  0x18, 0x1B, 0x30); 20 bytes counting it, battery millivolts at 10, temperature and
  humidity in sixteenths at 12 and 14; the 22-byte highs-and-lows packets are skipped.
  SensorPush (v0.3.112): known by their services (`ef090000-11d6-42ba-93b8-9dd7ec090aa9`
  for the HT1, `...0ab0` for the rest) or name; the HT1 packs 12-bit humidity and 14-bit
  temperature on Sensirion's scales with device type 1 in byte 3; the HT.w, HTP.xw and
  TC.x send a page byte (low two bits 0 for readings, the model above them) and then
  temperature, humidity and pressure as the digits of one little-endian number in a mixed
  radix (66001, 72001 or 32001 temperature steps, 40001 humidity steps, 95001 pascals).
- **Contract:** `ble:scan:service:fe95`, `ble:scan:service:fdcd`,
  `ble:scan:manufacturer:0xec88`, `ble:scan:manufacturer:0x8801`, `ble:scan:name:GVH5`,
  `ble:scan:name:sps`, `ble:scan:name:tps`, `ble:scan:name:ITH-`, `ble:scan:name:IBS-P02B`,
  `ble:scan:name:iBBQ`, `ble:scan:name:xBBQ`, `ble:scan:name:ThermoBeacon` and SensorPush's
  two services (`ble:scan:service:ef090000-...`). It never connects.
- **Entities:** one device per sensor, keyed by address, named by model and the address's
  last four digits: temperature, humidity, battery (diagnostic), illuminance, moisture,
  conductivity, light, door, motion, water leak, pressure, CO2, PM2.5, PM10, VOC index,
  noise, barbecue probes (`probe_1` to `probe_6`). Thermometers go unavailable after an hour
  of silence (configurable); door and motion sensors don't. A repeated packet id is skipped.
- **Config:** `encrypted_devices` (plugin 0.2.0), a list of devices, each with its `address`,
  its `bindkey` (32 hex digits, 24 for older devices) and an optional `name`; the older `keys`
  text setting (an address, a space and a key on each line) is still read, and the list wins
  for an address in both. `unavailable_minutes` (60).
- **Verification:** unit tests of both decoders and harness tests against fake
  advertisements (a Mi thermometer, a Flower Care, a door sensor, four Govee models, an
  encrypted LYWSD03MMC with no key, a wrong key and the right one, repeated packets,
  silence, a Yeelight dimmer's press and turn). The older encryption is checked against
  two packets captured from a dimmer and published with an open-source parser's tests.
  The newer encrypted packet was sealed by the test itself, following the published
  descriptions of the format, not captured from a device. Qingping and Inkbird (a CO2
  monitor, a door sensor, an unknown Qingping device, an IBS-TH and an ITH-13-B) follow an
  open-source parser's reading of the formats, not a vendor document. ThermoBeacon,
  SensorPush (HT1, HT.w and TC.x) and the barbecue probes are checked against
  advertisements captured from devices and published with that parser's tests, and
  harness tests cover a hygrometer, an HT.w (through an ESPHome proxy too, known only by
  its 128-bit service) and a four-probe iBBQ with a probe pulled out and put back. **Not
  yet tried with real devices or a real adapter.**
- **Proxies:** the decoders and the devices they make live in the `plugins/ble-formats`
  crate, which `esphome` uses for what its Bluetooth proxies hear (v0.3.105).
- **Next:** Xiaomi's older (version 2 and 3) encryption, buttons as events.

---

## 29. Sony BRAVIA (`bravia`): functional

- **Protocol:** IP control: JSON-RPC (`{"method", "id", "params", "version"}`) posted over
  HTTP to `/sony/<service>` with the pre-shared key in `X-Auth-PSK`; answers carry `result`
  or `error: [code, message]`. `system` (`getSystemInformation`, `getPowerStatus`,
  `setPowerStatus`, `getRemoteControllerInfo`), `audio` (`getVolumeInformation`,
  `setAudioVolume` with absolute or `+1`/`-1` steps, `setAudioMute`), `avContent`
  (`getCurrentExternalInputsStatus`, `getPlayingContentInfo`, `setPlayContent`) and
  `appControl` (`getApplicationList`, `setActiveApp`). Remote buttons are the TV's own IRCC
  codes, sent as the `X_SendIRCC` SOAP action to `/sony/IRCC`. Discovery: SSDP for
  `urn:schemas-sony-com:service:ScalarWebAPI:1`, or typed addresses.
- **Entities:** one `media_player` per TV, keyed by serial number (or MAC address): on or
  off, volume and mute, the input showing (named by its label on the TV, or "TV" for the
  tuner) and its title; inputs then apps as sources. `bravia.send_command` presses any
  button the TV names; `bravia.discover` looks again. A TV that misses three polls goes
  unavailable; one whose key is refused is tried again with the next search.
- **Verification:** unit tests of the answer parsing and harness tests against a fake TV
  (discovery, a typed address, volume, mute, inputs and apps, buttons, power, a wrong key,
  an outage). Written from Sony's published IP control documentation. **Not yet tried with
  a real TV.**
- **Next:** Wake-on-LAN when Remote start is off, tuner channels, PIN pairing for older
  TVs, what an app is playing.

---

## 30. Denon HEOS (`heos`): functional

- **Protocol:** the HEOS CLI on TCP port 1255. Commands are lines like
  `heos://player/get_volume?pid=1`; answers are JSON lines (`{"heos": {"command",
  "result", "message"}, "payload"}`) with the details in the message as `key=value&...`,
  and slow commands answer "command under process" first. One connection to any HEOS
  device reaches every player. After `system/register_for_change_events?enable=on` the
  device sends `event/...` lines (play state, volume, now playing and its progress, shuffle
  and repeat, players and sources changed), so nothing is polled; a heartbeat every 30
  seconds keeps the connection open. Favorites come from `browse/browse?sid=1028` once
  `system/sign_in` has signed the devices in to the HEOS account in the settings.
  Discovery: SSDP for `urn:schemas-denon-com:device:ACT-Denon:1`, or typed addresses.
- **Entities:** one `media_player` per HEOS player, keyed by its player id: playing,
  paused or idle, volume and mute, title, artist, album, cover art, station, position and
  length, shuffle and repeat; the favorites as sources (`browse/play_preset`); an http(s)
  URL plays with `play_media` (`browse/play_stream`). A lost connection marks every player
  unavailable and is opened again.
- **Verification:** unit tests of the message parsing and harness tests against a fake
  HEOS system (discovery, a typed address, events from elsewhere, a player joining,
  playback, volume, shuffle and repeat, sign-in and favorites, a wrong password, an
  outage). Written from Denon's HEOS CLI protocol specification. **Not yet tried with a
  real device.**
- **Next:** groups, receiver inputs (HDMI, optical, AUX), the queue, browsing music
  services.

---

## 31. LG webOS TV (`webos`): functional

- **Protocol:** the second-screen API: a WebSocket on port 3001 (TLS with the TV's own
  certificate, trusted on first use) or 3000 (plain, older TVs) carrying JSON messages.
  `register` with LG's signed client manifest (from the Connect SDK; the same permissions
  unsigned for firmware that turns the signature down) makes the TV ask the viewer the
  first time, then answers `registered` with a client key that's kept and sent from then
  on. `request` and `subscribe` to `ssap://` addresses: power
  (`com.webos.service.tvpower/power/getPowerState`), the app in front
  (`com.webos.applicationManager/getForegroundAppInfo`) and the volume (`audio/getVolume`,
  nested under `volumeStatus` on newer TVs) are subscriptions; inputs
  (`tv/getExternalInputList`), apps (`listLaunchPoints`), `audio/setVolume`,
  `audio/setMute`, `tv/switchInput`, `system.launcher/launch`, `media.controls/*`,
  `tv/channelUp`/`Down`, `system/turnOff`, `system.notifications/createToast`. Remote
  buttons go over the pointer input socket from `getPointerInputSocket`. Discovery: SSDP
  for `urn:lge-com:service:webos-second-screen:1`, or typed addresses. Turning on:
  Wake-on-LAN to the MAC address in the settings.
- **Entities:** one `media_player` per TV, keyed by its MAC address: on or off (standby
  counts as off), volume and mute, the input or app showing; inputs then apps as sources.
  `webos.button`, `webos.notify`, `webos.command` (any request, answering with the TV's
  reply) and `webos.pair` (ask again after a missed or refused prompt). Paired TVs are
  remembered, so they show as off while unreachable and come back by themselves.
- **Verification:** unit tests of the registration payload and answer parsing, and harness
  tests against a fake TV (the prompt, accepted, pending and refused; a restart keeping
  the key; subscriptions; volume, sources, playback, buttons, messages, raw requests;
  turning off and waking; firmware that turns down the signed manifest; an older TV on
  plain port 3000). Written from LG's second-screen API as LG's Connect SDK and the
  aiowebostv library use it. **Not yet tried with a real TV.**
- **Next:** the live TV channel and program, sound output, picture settings, text input.

## 32. Tuya, local (`tuya`): functional

- **Protocol:** TCP port 6668, versions 3.3, 3.4 and 3.5. 3.3 and 3.4 frames are
  `000055AA seq cmd len [return code] payload check 0000AA55`: AES-128-ECB under the
  device's local key with a CRC-32 (3.3), or under a session key with an HMAC-SHA256
  (3.4). 3.5 frames are `00006699 0000 seq cmd len iv ciphertext tag 00009966` with
  AES-128-GCM. 3.4 and 3.5 first agree on the session key: a nonce each way, each side
  proving the local key with an HMAC of the other's nonce, the key being the XORed nonces
  encrypted under the local key. Then `DP_QUERY` (3.3) or `DP_QUERY_NEW` reads every data
  point, `CONTROL` or `CONTROL_NEW` changes some, `HEART_BEAT` every 10 seconds keeps the
  connection, and the device sends `STATUS` frames whenever a data point changes. The
  version is worked out on first contact (3.3, then 3.4, then 3.5) and remembered.
- **Cloud:** with a Tuya cloud project's access id and secret, signed requests
  (`HMAC-SHA256(secret, client_id + token + t + method, body hash and path)`) fetch each
  device's local key and name (`/v1.0/devices/<id>`) and its thing model
  (`/v2.0/cloud/thing/<id>/model`: each data point's code, type, range, scale, unit and
  whether it's writable) once, kept in storage. A key that stops working is fetched again
  (a device paired in the app again), at most every 10 minutes. `tuya_local.cloud_devices`
  lists the account's devices (`/v1.0/users/<uid>/devices`) for writing the lines;
  `tuya_local.refresh_cloud` fetches everything again.
- **Discovery (v0.3.118):** devices broadcast their id, address, product key and version
  every few seconds to UDP 6667 (`0x13` frames, AES-128-ECB under a key every device
  shares, or GCM `00006699` frames from 3.5 devices) or 6666 (old firmware, in the clear).
  The plugin broadcasts every five minutes, and a minute after a device can't be reached,
  so the host admits the announcements for ten seconds, and listens. A line without an
  address takes the one heard, a device that moves is reconnected there, and with a cloud
  project a device without a line is added. Where each was last heard is kept for a
  restart. Controlled through `lan:tcp:{discovered}:6668`.
- **Entities:** one per data point, keyed `tuya-<device id>-<dp>`. With the thing model:
  switches, binary sensors (read-only true/false), numbers (scaled, with range and step),
  sensors with units and device classes, selects (lists); binary data points aren't shown.
  Without it: true/false data points as switches, the rest as sensors. Named by the
  model's code (`Desk lamp Bright value`), the device's line, or the device alone for data
  point 1 when it's the main switch. `tuya_local.set_dp` writes any data point. Known data
  points stay, unavailable, while the device is away and across restarts.
- **Grouped entities (v0.3.114):** with the thing model, data points with Tuya's standard
  codes become one entity: a **light** (`switch_led`, `bright_value[_v2]`,
  `temp_value[_v2]` as 2700 to 6500 K, `colour_data[_v2]` as hue and saturation, written
  back as JSON or 12 or 14 hex digits like the device sent, `work_mode`; `_1`, `_2` for
  dimmer channels), a **cover** (`control`, `percent_control`, `percent_state`; `inverted`
  in the device's settings for one that says 100 when closed), a **fan** (categories `fs`, `fsd`,
  `fskg`, or a `fan_switch`: speed steps or a list as percentages, direction, oscillation,
  `mode` as presets) and a **climate** entity (`temp_set` scaled, `switch`, `temp_current`,
  `humidity_current`, `fan_speed_enum`, `work_state` as the action, `temp_unit_convert`; a
  `mode` with `cold`, `hot`, `wet` or `wind` as the HVAC mode, any other as presets with
  heat, or cool for air conditioners). The grouped data points leave their own entities
  out; the rest stay.
- **Settings (v0.2.0):** `local_devices`, one entry per device: `device_id` (required, what an
  entry is told apart by), `address` (optional while finding devices is on; the LAN grant
  `lan:tcp:{config.local_devices.address}:6668` names it), `local_key` (a password field, not
  needed with the cloud project, kept on a re-save while the device id stays the same), `name`,
  `version` (`auto`, 3.3, 3.4 or 3.5) and `inverted`. Data point names are a list of their own,
  `dp_names` (`device_id`, `dp`, `name`), since an entry can't hold a list; they apply to
  devices added by themselves too. The 0.1 settings, `devices` lines of
  `address | device id | local key | name | options` and the `hosts` they connect to (still
  granted by `lan:tcp:{config.hosts}:6668`), are still read and stay in the schema as
  deprecated, shown only while they hold something; a device in the list takes the place of its
  line, which isn't read then.
- **Verification:** unit tests of the framing and encryption in all three versions, the
  session key, the device list and the older lines, and harness tests against fake devices in each
  version (pushes, switches, `set_dp`, a data point appearing, heartbeats, the version
  worked out and remembered, the wrong key, an outage and a restart while away), and
  against a fake Tuya cloud that checks the signatures (keys, names and thing models as
  typed entities, scaled numbers and selects, the account's device list, nothing asked
  again after a restart, a new key after pairing again, the wrong secret), and a color
  bulb, an inverted blind and an air conditioner as one entity each (colors written in the
  device's form, positions turned around, HVAC and fan modes, the light there while the
  bulb is unplugged across a restart), and announcements in every form (a line without an
  address connecting where the device was heard, following it when it moves and after a
  restart, a device added from the cloud without a line, one heard without a cloud
  logged), and settings from 0.1 still working beside the list. Written from
  the protocol as the tinytuya and tuya-local projects describe it and Tuya's cloud API
  documentation. **Not yet tried with a real device.**
- **Next:** grouping without a cloud project (by the usual data point numbers), water
  heaters and humidifiers as their own kinds, scenes as light effects, gateways and their sub-devices.

## 33. ONVIF cameras (`onvif`): functional

- **Transport:** SOAP 1.2 over LAN HTTP to `/onvif/device_service` and the media and PTZ
  services the camera names, signed with a WS-Security `UsernameToken` (password digest over a
  random nonce and the camera's own time, from `GetSystemDateAndTime`, so a camera with its
  clock off still accepts it). The video is RTSP, played by the core as for `rtsp-camera`.
- **Entities:** a camera per H.264 or H.265 profile (`GetProfiles`, `GetStreamUri`,
  `GetSnapshotUri`); MJPEG profiles are left out. The first takes the make and model as its
  name, the others add their profile's name. `brand`, `model_name`, `profile`, `resolution`,
  `codec`, and `ptz` and `presets` for cameras that move. What each camera said is kept, so its
  cameras are there, unavailable, when it's away at a restart.
- **Events:** a PullPoint subscription per camera, pulled every 2 seconds, renewed every 5
  minutes and made again when the camera forgets it. Events that say true or false (motion,
  people, vehicles, tamper, inputs, and unknown topics named from their last part) become
  binary sensors on the camera's device; every change fires `onvif_event`.
- **Discovery:** a WS-Discovery probe multicast to 239.255.255.250:3702 at the start and every
  10 minutes; the address that answered is used, with the port from its service address, and
  a camera that moves is followed by its endpoint id. Addresses can be typed in too.
- **Addresses:** the service, stream and snapshot addresses a camera gives are pointed at the
  address in the settings, keeping their port and path, since cameras behind another address
  often name one the plugin can't reach.
- **Services:** `camera.stream_source` (the core checks the answer against the grants) and
  `onvif.ptz`: `ContinuousMove` for a time then `Stop`, `RelativeMove`, `GotoPreset` by name or
  token, `Stop`.
- **Contract:** `lan:udp-multicast:239.255.255.250:3702`, `lan:http:{discovered}` and
  `lan:http:{config.hosts}` (services and snapshots, any port), and `lan:tcp:…:554` for both
  (streams).
- **Verification:** unit tests of the password digest (the ONVIF guide's example) and the
  camera's time, and harness tests against fake cameras that check every digest against their
  own clock, years from the harness's (streams found and pointed at the configured address, the
  MJPEG profile left out, a camera on port 8000, the wrong password, an outage and a restart
  while away, pan, tilt, zoom, presets by name, a fixed camera refusing to move, motion as it
  starts and stops, a person sensor appearing, a line crossing as an event only, renewal, a
  camera that forgets its subscription, sensors there after a restart, unsubscribing at
  shutdown, cameras found by a probe with one also typed in, a printer's answer ignored, the
  camera found there at a restart). Written from
  the ONVIF Core, Media and PTZ specifications. **Not yet tried with a real camera.**
- **Next:** HTTP digest sign-in, Media2, RTSP on other ports.

---

## 34. BACnet building controllers (`bacnet`): functional

- **Transport:** BACnet/IP on UDP 47808: BVLC (unicast, broadcast, and forwarded by a BBMD),
  NPDU with destination and source networks, and APDUs for Who-Is, I-Am, ReadProperty,
  ReadPropertyMultiple (present values, 20 objects to a request, so an answer fits the 480
  bytes an MS/TP device sends unsegmented; a device that refuses it is read one object at a
  time from then on) and WriteProperty, with invoke ids matched and errors, rejects and aborts given in words. The
  socket is bound to 47808 when it's free, since I-Am answers are often broadcast there.
- **Discovery:** Who-Is to network 0xFFFF every 15 minutes, so routers answer for their
  MS/TP devices, which are then addressed through the router with their network and MAC.
  Addresses typed in are asked for device object 4194303's identifier.
- **Entities:** analog, binary and multi-state inputs (sensors, binary sensors, enum sensors),
  outputs (numbers, switches, selects) and values (like inputs, or like outputs with
  `writable_values`); units and device classes from the engineering units, number limits from
  the min and max present values, options from the state texts. Writes go at `priority`
  (8 by default) and are read back. Three silent polls and a device's entities are unavailable.
- **COV:** each point is subscribed to (SubscribeCOV, unconfirmed, process 1, 10 minutes,
  renewed every 5) and notifications are read every second, through routers too; ones that
  arrive during a request are kept. A device that rejects the service is asked once and polled.
  Polling continues alongside, for outages. `cov: false` turns it off.
- **Contract:** `lan:udp-bind:47808`, `lan:udp-broadcast:47808`, `lan:udp:{discovered}:47808`,
  `lan:udp:{config.hosts}:47808`.
- **Verification:** unit tests of the framing (a routed I-Am, a ReadProperty ack, object list
  entries, an extended-length name, errors and aborts, signed values, a COV notification and subscription, a ReadPropertyMultiple request and answer with an
  object's error) and harness tests against
  fake devices: an air handler on BACnet/IP that is also the router to a VAV box on MS/TP
  (whose object list has to be read an entry at a time), every object kind, writes at the
  priority, a refused option, changes at the next poll in one request per device, changes pushed (from the router's
  VAV box too, and during a write), renewals, a device without COV or ReadPropertyMultiple, values as controls with a refused
  write, an address typed in with discovery off, an outage and recovery, bad settings.
  Enumerations checked against the bacnet-stack project's. **Not yet tried with a real device.**
- **Next:** foreign-device registration with a BBMD.

---

## 39. Tasmota (`tasmota`): functional

- **Transport:** MQTT 3.1.1 over LAN TCP 1883 (8883 with TLS) to Runewatt's own broker by
  default, or another one. Devices running Tasmota, or OpenBeken with its Tasmota-compatible
  options, are pointed at it with `MqttHost` and keep Tasmota's own discovery (`SetOption19 0`,
  the default). Devices without MQTT can be typed in and are polled with
  `/cm?cmnd=Status%200` and commanded with `/cm?cmnd=Power1%20On` (user `admin` with the web
  password).
- **Discovery:** the retained `tasmota/discovery/<MAC>/config` (relays `rl`, light type
  `lt_st`, link `lk`, shutter options `sho`, `SetOption`s `so`, names, topics) and
  `tasmota/discovery/<MAC>/sensors`. Topics come from the device's full topic with
  `%prefix%`, `%topic%`, `%hostname%` and `%id%` filled in. An empty config removes the device.
- **Entities:** switches for relays; lights for light relays with on/off, brightness, color
  temperature and `hs` color as the light type allows (unlinked RGB and white as two lights,
  `SetOption68` channels each dimmable); covers for shutter relay pairs, with position, stop
  and inverted shutters; sensors for energy monitoring and temperature, humidity, pressure,
  illuminance, CO2 and the like, with units and device classes. State from `stat` `RESULT` and
  `POWER<n>`, `tele` `STATE` and `SENSOR`, asked for at startup (`STATE`, `STATUS 10`); the LWT
  makes a device's entities unavailable. Commands: `POWER<n>`, `Dimmer`, `CT`, `HSBColor`,
  `Color`, `ShutterOpen`/`Close`/`Stop`/`Position<n>`.
- **Contract:** `lan:tcp:{config.broker}:1883`, `lan:tcp:{config.broker}:8883`,
  `lan:http:{config.hosts}`, and an MQTT discovery entry for `tasmota/discovery/+/config`.
- **Verification:** unit tests of the discovery message, topics from full topic patterns, the
  relay and light type mapping, `SENSOR` payloads (multi-channel energy, temperature units),
  power, light and shutter state, the commands for each output, and an HTTP `Status 0`; and
  harness tests against a fake broker (a plug with an energy monitor, an RGBCW bulb on a full
  topic of its own, two shutters with one inverted): entities and states from retained
  discovery and the answer to `STATE`, live updates, the LWT going offline and back, commands,
  a device removed and another added while running, a broker login and reconnection; and a
  plug read and switched over HTTP with its web password, and a wrong one. Written from
  Tasmota's documentation and discovery source. **Not yet tried with a real device.**
- **Next:** buttons and switch inputs, shutters over HTTP, fans.

---

## 40. IR blasters (`ir`): functional

- **Transport:** Global Caché iTach and GC-100 on TCP 4998 (`getdevices` for the IR
  connectors, `sendir,1:3,<id>,<freq>,<repeat>,<offset>,<on>,<off>...` answered
  `completeir`/`busyIR`). Broadlink RM (RM mini 3, RM pro, RM4 and their relatives) on UDP 80:
  a broadcast hello finds them, a login with the well-known AES key gets a session key, and
  command `0x6a` sends (sub 2), starts learning (sub 3) and reads a learned code (sub 4); RM4s
  put a length before each payload. Unfolded Circle Remote Two and Remote 3 (v0.6.55): the
  remote's REST API with its web configurator PIN (basic auth as `web-configurator`) or an
  API key (bearer); `GET /api/ir/emitters` lists its own emitter, each paired dock and
  external blasters, each a blaster here with its active ports as connectors, and
  `PUT /api/ir/emitters/{id}/send` sends `{"code": <Pronto>, "format": "PRONTO", "repeat",
  "port_id"}`. No learning through a dock yet.
- **Codes:** the shared `runewatt-ir` crate reads Pronto hex (`0000`), `sendir` lines,
  Broadlink packets (hex or base64), raw timings (`38000: +9000 -4500 ...`), Flipper `.ir`
  files and protocol codes (`NEC:0x04:0x08`, `sony12 1 18`; NEC and its extended and 42-bit
  forms, Samsung32, SIRC 12/15/20, RC5, RC5X, RC6, RCA, Panasonic, Kaseikyo, JVC, Pioneer),
  and writes every one of them back out, so a code from any database works on either blaster.
- **Catalog:** about 1,400 remotes from Flipper-IRDB (CC0 1.0), their protocol-coded commands
  only, built in (`plugins/ir/catalog/flipper-irdb.txt`, made by `scripts/ir-catalog.py`).
  `ir.search_catalog` finds remotes by brand, model and kind of device, `ir.try_catalog`
  sends one's power code, `ir.add_from_catalog` adds it as a device with a button per
  command; the plugin's page does the same with a `search` component.
- **Air conditioners (v0.6.29):** about 400 code files from SmartIR (MIT), Broadlink and
  ESPHome ones, listed in `plugins/ir/catalog/smartir-climate.txt` (made by
  `scripts/ir-climate.py`). `ir.search_ac`, `ir.try_ac` (cool at 24 °C, or off) and `ir.add_ac`;
  adding fetches the file from a fixed SmartIR commit on `raw.githubusercontent.com` and keeps
  it in storage, in pieces under the 1 MiB value limit. Each one is a `climate` entity with the
  file's modes, fan and swing modes and temperature range (°F files too), sending the code for
  the whole setting on every change; state is assumed, and changes while off wait for turn-on.
  A room temperature sensor (`temperature_sensor` on `ir.add_ac`, or `ir.set_ac_sensor`; v0.6.30)
  becomes `current_temperature`, converted between °C and °F as needed.
- **Setup:** blaster addresses (Broadlink ones are also found by themselves) and a `codes`
  setting with a section per device: `[Living room TV] 192.168.1.90 1:3` then
  `power = NEC:0x04:0x08` lines. A section names the blaster (address, MAC or name) and, for
  an iTach, the connector.
- **Entities:** a `remote` per blaster (on/off, `send_command` by device and command name or
  with a code written out, with `num_repeats`, `delay_secs`, `hold_secs`; `learn_command` and
  `delete_command` on Broadlink) and a `button` per known command. Learned codes are kept in
  the plugin's storage and fire `ir_command_learned`. Services: `ir.send_code` (any code, no
  setup), `ir.convert` (a code in every spelling, sends nothing), `ir.list_commands`,
  `ir.scan`.
- **Discovery:** the `broadlink` probe (v0.6.26), so a network scan suggests the plugin when an
  RM blaster answers the hello; the network map counts Broadlink and Global Caché devices as
  hubs.
- **Contract:** `lan:tcp:{config.itach_hosts}:4998`, `lan:udp-broadcast:80`,
  `lan:udp:{discovered}:80`, `lan:udp:{config.broadlink_hosts}:80`, and optional
  `network:http` to `raw.githubusercontent.com` for air conditioner codes, and optional
  `entities:read:sensor.*` and `events:subscribe:state_changed` for room sensors.
- **Verification:** unit tests of every code format (Pronto and Broadlink round trips, `sendir`
  compression, each protocol's timings, Flipper files), the Broadlink packet framing and
  encryption, and the codes setting; harness tests against a fake iTach and a fake Broadlink
  RM4 and RM mini (discovery and login, sending by button, by name and by code, a busy iTach,
  learning two codes in a row and keeping them across a restart, a learning timeout, deleting
  a learned code, `ir.convert`, searching, trying, adding and removing catalog remotes, and an
  air conditioner fetched from a fake GitHub, tried, added, run through each climate service and
  kept across a restart). A one-off check read every listed SmartIR file and sent 26,000 of
  their codes through `runewatt-ir`; about 0.3% are cut short in the source and fail to read. Written from Global Caché's API document and the Broadlink
  protocol as python-broadlink implements it. **Not yet tried with a real blaster.**
- **Next:** RF on the RM pro, the iTach's own learning mode.

## 41. E-ink frames (built in): functional

- **Why built in:** frames are clients that call the server, not devices Runewatt calls, and
  the photo dithering is shared by every kind of frame. See [eink.md](eink.md).
- **Standard:** there is none. TRMNL's open device protocol is the nearest: the frame sends
  `GET /api/setup` once with its MAC in `ID` (Runewatt answers with an access key and a
  friendly code), then `GET /api/display` with `Access-Token`, size, battery and signal
  headers, and gets an image URL, a filename and a refresh time back; `POST /api/log` takes
  its logs. Written from TRMNL's public firmware as protocol notes only.
- **Pairing:** an unknown frame shows a code drawn by Runewatt; an administrator types it in
  **Settings → E-ink frames**. Runewatt never sends `reset_firmware` or a 500 (both make the
  firmware forget its Wi-Fi and server).
- **Pictures:** `runewatt-eink` keeps an upright copy of each upload (2048 px long edge),
  fits it to the panel (crop or bars), and dithers it to 1, 2 or 4-bit gray PNG (levels
  stretched first), a Spectra 6 indexed PNG matched against the panel's real colors, or a
  JPEG. TRMNL images stay under its 90 KB limit by falling back to black and white.
- **Link frames:** `GET /api/eink/<secret>/latest` for anything that fetches a URL; a fetch
  after the refresh time shows the next photo.
- **Verification:** unit tests of the dithering, the PNG sizes, the text drawing and the
  TRMNL headers, codes and battery curve; server tests of pairing a TRMNL frame (and its picture staying
  under 90 KB), unknown and removed frames waiting without a reset, setting up again
  keeping a frame's settings, and link frames. **Not yet tried with a real
  frame.**
- **Entities:** a device per added frame with diagnostic sensors (battery % with the voltage,
  signal strength and last seen for TRMNL frames; last seen for link frames), and the
  `eink.next_photo` service (by `device_id` or a sensor's `entity_id`).
- **Dashboards (v0.6.25):** a frame can show picked entities instead of photos: the day and
  date, the first weather entity big, and a tile per entity with its state written out (Open,
  Away, 21.5 °C), drawn in black for any panel.
- **OpenEPaperLink tags (v0.6.27):** Runewatt lists an access point's tags (`GET /get_db`,
  paged by `pos`/`continu`, and `GET /tagtypes/<hwType>.json` for size and inks), and every
  minute reads each added tag's battery, signal and last check-in (`/get_db?mac=`) and posts
  its picture to `/imgupload` (multipart `mac`, `dither`, `file`: a baseline JPEG of the tag's
  size) when the picture changed. Photos go with `dither=1`, text screens with `dither=0`.
  Written from the access point's HTTP API as its wiki and web code describe it; server tests
  run against a fake access point. **Not yet tried with a real access point.**
- **Next:** graphs and calendars on dashboards, turning pictures for rotated tags.

## 42. Game consoles (`consoles`): functional

- **Transport:** each console's own discovery request over UDP, broadcast and sent to typed
  addresses: PlayStation `SRCH * HTTP/1.1` on 987 (PS4) and 9302 (PS5), the Xbox SmartGlass
  discovery request on 5050, and Steam's in-home streaming discovery on 27036. The packets
  and parsers live in the shared `runewatt-consoles` crate, which the server's network scan
  and its `consoles` discovery probe use too.
- **Entities:** a `media_player` per console or Steam computer: `on`, `playing` (with
  `media_title`, `app_name`, `media_content_type: game`), `standby` for a PlayStation in rest
  mode, `off` after three missed polls. Steam adds `locked`, `users` and `mac_addresses` (its
  network cards, all-zero virtual adapters left out; kept while off). Devices get Sony,
  Microsoft or Valve (Steam Deck) as manufacturer. Service `consoles.scan`.
- **Power:** an Xbox turns on with its power-on packet, built from the Live ID in the
  certificate its discovery answer carries (needs the "Sleep" power mode). A Steam computer
  turns on with Wake-on-LAN once one of its own MAC addresses is typed into "Wake-on-LAN MAC
  addresses" (any spelling; v0.6.31); until then turn_on names the MACs to add. PlayStation
  wake needs remote play registration, so it isn't offered.
- **Contract:** `lan:udp-broadcast:{987,9302,5050,27036}`,
  `lan:udp:{discovered}:{987,9302,5050,27036}`, `lan:udp:{config.hosts}:{987,9302,5050,27036}`,
  `lan:wol:{config.wake_macs}` (a list field: the host wakes only MACs in it).
  Broadcasts are rationed to six a minute, so the network is asked as a whole at start, on
  `consoles.scan` and every five minutes, and found consoles directly in between (v0.6.25).
- **Verification:** unit tests of each answer's parsing, the Live ID read from a certificate
  and the power-on packet; harness tests against fake PS5, Xbox, Steam Deck and Steam PC
  (finding them by broadcast, rest mode, games, going off, turning an Xbox on, keeping them
  across a restart, Steam PCs left out, typed addresses, waking a Steam PC after its MAC is
  added to the settings). Written from the protocols as
  open-source clients document them. **Not yet tried with a real console.**
- **Next:** Xbox media controls.

---

## 43. TP-Link Kasa and Tapo (`kasa`): functional

- **Transport:** two protocols, chosen per device from how it answered discovery, in the
  shared `runewatt-kasa` crate (which the server's `kasa` discovery probe uses too). Older
  Kasa firmware answers a `get_sysinfo` broadcast scrambled with TP-Link's rolling XOR on UDP
  9999 and takes length-framed requests on TCP 9999. Tapo and newer Kasa firmware answer a
  16-byte query on UDP 20002 with their model and handshake (`KLAP`, version 1 or 2, and the
  HTTP port), then take `SMART` JSON over HTTP: `/app/handshake1` and `/app/handshake2` prove
  both sides know the TP-Link account the device was set up with (or a factory default), and
  `/app/request?seq=` carries AES-128-CBC requests signed with SHA-256, keyed from both random
  seeds. The session is kept and the handshake redone when the device forgets it. The older
  RSA/AES Tapo handshake isn't supported; such devices are reported by `kasa.discover`.
- **Entities:** `switch` (device class `outlet`) per plug, switch or power strip outlet;
  `light` for dimmers, bulbs and light strips, with brightness, color temperature (the bulb's
  own range) and hue/saturation; power and energy `sensor`s for metering plugs (voltage and
  current as diagnostics on Kasa). Unavailable after three missed polls. Service
  `kasa.discover` returns what was found and what couldn't be added and why, with
  `needs_account` when a device wants the TP-Link account.
- **Contract:** `lan:udp-broadcast:{9999,20002}`, `lan:udp:{config.hosts}:{9999,20002}`,
  `lan:tcp:{discovered}:9999`, `lan:tcp:{config.hosts}:9999`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`. Broadcasts are rationed: at start, on `kasa.discover` (at most
  once a minute) and every ten minutes. The account password is a write-only secret setting
  and is used only in the handshake with the device.
- **Verification:** unit tests of the XOR scrambling (a known answer), discovery answers,
  KLAP v1/v2 hashes, session keys and both ends of the encryption, and the IOT and SMART
  readers and commands (plugs, strips, dimmers, bulbs, light strips); harness tests against a
  fake HS110 plug and a fake L530 bulb with KLAP v2 (discovery, metering, switching, color,
  a device wanting an account, a factory-default device, an expired session, missed polls,
  typed addresses). Written from the protocols as open-source clients document them.
  **Not yet tried with a real device.**
- **Next:** per-outlet energy on metering power strips (HS300, P300), the older Tapo
  handshake, Tapo hubs and their sensors.

---

## 44. Network UPS Tools (`nut`): functional

- **Transport:** upsd's text protocol on TCP 3493, a connection per poll: `LIST UPS`, then
  `LIST VAR <ups>` for each and `LIST CMD <ups>` when a UPS is first seen. Commands sign in
  with `USERNAME`/`PASSWORD` and send `INSTCMD`. Quoted words are escaped both ways, so
  descriptions and passwords with quotes or spaces survive.
- **Entities:** per UPS, a device (named from the server's description, else the model) with
  an `enum` Status sensor from the `ups.status` flags (raw flags as an attribute), Power,
  Battery low and Replace battery binary sensors, a sensor per reading it reports (charge,
  runtime in minutes, load, voltages, frequency, temperatures, currents; the electrical ones
  beyond input voltage as diagnostics), and Power in watts, estimated from load and rated
  power when the UPS doesn't report it. Buttons for battery tests and the beeper when a user
  name is set and the UPS lists them; `nut.command` runs any listed command.
- **Contract:** `lan:tcp:{config.host}:{config.port}`; mDNS `_nut._tcp` in the discovery block.
- **Verification:** unit tests of the word splitting and quoting and the status flags;
  harness tests against a fake upsd (a power cut through low battery and back, estimated and
  reported watts, commands, a wrong password, stale data, a server that stops answering, a UPS
  added later). Written from the NUT network protocol documentation. **Not yet tried with a
  real server.**
- **Next:** `STARTTLS`, writable variables, several servers in one instance.

---

## 45. Network printers (`ipp`): functional

- **Transport:** IPP over HTTP on port 631: one `Get-Printer-Attributes` request per poll (a
  binary RFC 8010 message posted as `application/ipp`) asking for the state, state reasons and
  message, identity attributes and the `marker-*` lists. Collections in the answer are skipped
  whole; `textWithLanguage` values are read. Printers come from mDNS `_ipp._tcp` (the
  resource path from the `rp` TXT key, IPv4 preferred) or typed addresses: a bare host means
  `/ipp/print`; a full `ipp://host:631/printers/<queue>` URI reaches a print server's queue.
- **Entities:** per printer, a device (named from `printer-info`, with the make and model,
  firmware, serial from `printer-device-id`, and `printer-location` as the area) with an `enum`
  Status sensor (`idle`, `printing`, `stopped`; the raw reasons and the printer's message as
  attributes), a Problem binary sensor (on for error reasons such as a jam, an empty tray or an
  open cover; warnings listed but not counted), a `%` sensor per supply with its color, type
  and a `low` flag from `marker-low-levels` ("some left" shows as unknown with
  `remaining: some`), and Pages printed (diagnostic) where the printer counts them.
  `ipp.discover` looks again. Printers are keyed by `printer-uuid`, so one announced and also
  typed in is one device.
- **Contract:** `lan:discover:mdns:_ipp._tcp.local.`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`. Building it taught `{config.<key>}` grants to read the host out
  of a URL-shaped value.
- **Verification:** unit tests of the request encoder and the answer decoder (collections,
  languages, cut-short answers), typed addresses and supply reading; harness tests against a
  fake printer (discovered and typed printers, state and problem changes, a sleeping printer
  going unavailable and back, a print server queue and a wrong path, duplicates, no place to
  look). Written from RFC 8010/8011 and PWG 5100.13. **Not yet tried with a real printer.**
- **Next:** printers that answer only on `ipps` (TLS), paper trays (`printer-input-tray`),
  printer alerts.

---

## 46. Pi-hole (`pihole`): functional

- **Transport:** Pi-hole 6's REST API: `POST /api/auth` with the web password or an app
  password gives a session id, sent back as `X-FTL-SID` and reused for as long as it's valid
  (Pi-hole allows few sessions, 16 by default); a `401` signs in again once, and the session
  is given back with `DELETE /api/auth` on shutdown. Each poll reads `GET /api/stats/summary`
  and `GET /api/dns/blocking`; `POST /api/dns/blocking` pauses or resumes, with a timer when
  asked. `GET /api/info/version` every hour or so. A `404` from `/api/auth` means Pi-hole 5:
  `/admin/api.php?summaryRaw`, `?disable[=seconds]`, `?enable`, `?versions` with the API
  token as `auth`. HTTPS (its own certificate) is trusted on first use.
- **Entities:** a device with a Blocking switch (`resumes_in_seconds` while paused for a
  while), sensors for queries and blocked queries today, the blocked share, domains on the
  blocklists and active clients, and an Update available binary sensor (diagnostic) with the
  installed version. `pihole.disable` (optional `duration` in minutes) and `pihole.enable`.
- **Contract:** `lan:http:{config.host}`; the host may be typed as a URL
  (`https://pi.hole/admin/`).
- **Verification:** unit tests of addresses and both APIs' numbers; harness tests against a
  fake Pi-hole 6 and 5 (pausing from the switch and for minutes, a session that runs out,
  signing out, a wrong password, no free sessions, no password, updates, unavailable and
  back). Written from the Pi-hole API documentation. **Not yet tried with a real Pi-hole.**
- **Next:** per-client numbers, top blocked domains, updating the blocklists (`gravity`).

---

## 47. AdGuard Home (`adguard`): functional

- **Transport:** AdGuard Home's HTTP API under `/control`, with the web interface's user name
  and password as basic auth. Each poll reads `GET /control/status` (protection, the time left
  on a pause, the version), `GET /control/stats`, `GET /control/filtering/status` (the filter
  lists and their rule counts) and `GET /control/{safebrowsing,parental,safesearch}/status`.
  Changes: `POST /control/protection` (`duration` in milliseconds for a pause),
  `POST /control/filtering/config` (with the update interval sent back unchanged),
  `POST /control/{safebrowsing,parental}/{enable,disable}`, and
  `PUT /control/safesearch/settings` with the per-engine choices kept.
  `POST /control/filtering/refresh` downloads the lists again. `POST /control/version.json`
  asks for updates every hour or so; installs where the update check is off get no update
  sensor. HTTPS (often a home-made certificate) is trusted on first use.
- **Entities:** one device with switches for Protection (`resumes_in_seconds` while paused),
  Filtering, Safe browsing, Parental control and Safe search; sensors for queries, blocked
  queries and the blocked share over AdGuard Home's stats period (`period` attribute),
  blocks by safe browsing and parental control, enforced safe searches, the average answer
  time and the rules on the lists that are on; an Update available binary sensor
  (diagnostic). `adguard.disable` (optional `duration` in minutes), `adguard.enable`,
  `adguard.refresh_filters`.
- **Contract:** `lan:http:{config.host}`.
- **Verification:** unit tests of addresses and numbers; harness tests against a fake
  AdGuard Home (pausing, each switch keeping the settings it doesn't change, refreshing the
  lists, a wrong password, no sign-in, updates and a turned-off update check, unavailable and
  back). Written from AdGuard Home's OpenAPI description. **Not yet tried with a real
  AdGuard Home.**
- **Next:** per-client numbers and blocking, DHCP leases as device trackers, the query log
  switch, rewrites.

---

## 48. Jellyfin and Emby (`jellyfin`): functional

- **Transport:** the server's REST API with an API key (Dashboard › API Keys), sent as
  `Authorization: MediaBrowser … Token="…"` for Jellyfin and `X-Emby-Token` for Emby.
  `GET /System/Info` once (name, version, Jellyfin or Emby), `GET /Sessions` each poll (every
  app seen in the last 16 minutes, with `NowPlayingItem` and `PlayState`), `GET /Items/Counts`
  every ten minutes or so. Control: `POST /Sessions/{id}/Playing/{Pause,Unpause,PlayPause,
  Stop,NextTrack,PreviousTrack,Seek}`, `POST /Sessions/{id}/Command` (`SetVolume`) and
  `/Command/{Mute,Unmute,VolumeUp,VolumeDown}`, `POST /Sessions/{id}/Message`. Pictures come
  from `/Items/{id}/Images/Primary`, which needs no key, so the key never lands in an
  attribute.
- **Entities:** a `media_player` per app device (by its device id, so it survives the app
  signing in again): playing, paused or idle while open, off once it's gone; title, series,
  season and episode, artist and album, position and length, volume, the picture, the app and
  the user. Players whose apps can't be controlled from elsewhere show no controls. A Playing
  now sensor (streams) and library counts (movies, shows, episodes, songs, albums, books,
  leaving out empty ones). `jellyfin.message` puts a message on the players' screens.
- **Contract:** `lan:http:{config.host}`; a bare host gets port 8096.
- **Discovery:** the server's own `jellyfin` probe (v0.6.61) broadcasts `who is JellyfinServer?`
  to UDP 7359 and reads the JSON servers answer (`Address`, `Id`, `Name`), so Runewatt
  suggests the plugin and offers the address in its settings. Since v0.6.63 it also asks
  `who is EmbyServer?` from a second socket, so Emby servers are found and named as Emby.
- **Verification:** unit tests of addresses and sessions; harness tests against a fake server
  (what each app plays, controls, apps opening and closing, an app that can't be
  controlled, a wrong key, Emby, unavailable and back). Written from Jellyfin's OpenAPI
  description. **Not yet tried with a real server.**
- **Next:** browsing and starting media. Plex has its own plugin since v0.6.66.

---

## 49. Fronius solar inverters (`fronius`): functional

- **Transport:** the Solar API v1, plain JSON over HTTP with no sign-in, on a Gen24 inverter
  or on the Datamanager card of a Symo, Primo, Galvo, Eco or Tauro. It has to be turned on in
  the inverter's web page (Communication › Solar API). `GET /solar_api/GetAPIVersion.cgi` once
  (where the API lives), `GetPowerFlowRealtimeData.fcgi` each poll, and every third poll
  `GetMeterRealtimeData.cgi?Scope=System` (the Smart Meter at the grid connection: import and
  export counters, under Datamanager names or Gen24's `SMARTMETER_…` names) and, when the power
  flow has no lifetime total (Gen24), `GetInverterRealtimeData.cgi` with
  `DataCollection=CommonInverterData` per inverter.
- **Entities:** sensors for solar, grid (positive while drawing), home and battery power, the
  battery's charge, the share of solar used at home and self-sufficiency, solar today, and
  `total_increasing` kWh totals for solar made, energy from the grid and energy to the grid,
  which the Energy page can pick. Readings the system doesn't have (no battery, no meter, no
  daily total on a Gen24) aren't made.
- **Contract:** `lan:http:{config.host}`.
- **Verification:** unit tests of the power flow and both meter formats; harness tests against
  a fake inverter (a Datamanager with a Smart Meter, a Gen24 with a battery, unavailable and
  back, the Solar API turned off). Written from Fronius's Solar API v1 documentation.
  **Not yet tried with a real inverter.**
- **Next:** finding inverters by themselves, per-phase meter readings, Ohmpilot.

---

## 50. Elgato lights (`elgato`): functional

- **Transport:** HTTP on port 9123 with no sign-in. `GET /elgato/accessory-info` (product,
  serial number, firmware, the name from Control Center), `GET`/`PUT /elgato/lights`
  (`{ numberOfLights, lights: [{ on, brightness, temperature }] }`, brightness 0-100,
  temperature in mireds 143-344; a Light Strip in color mode has `hue` and `saturation`
  instead), `POST /elgato/identify`, and `GET /elgato/battery-info` on a Key Light Mini.
  Lights are found by mDNS (`_elg._tcp`) every ten minutes, or typed in. Some lights answer
  mDNS only now and then, so since 0.1.1 Runewatt's discovery also asks hosts for
  `GET :9123/elgato/accessory-info` (an `http` discovery pattern on `productName`) and suggests
  the light with its address to type in.
- **Entities:** a `light` per light (by serial number, so it follows the light to a new
  address) with brightness and white temperature, or color on a Light Strip; an Identify
  `button` that makes it blink; a Battery `sensor` on a Key Light Mini.
- **Contract:** `lan:discover:mdns:_elg._tcp.local.`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`.
- **Verification:** unit tests of the light states; harness tests against fake lights (found
  by mDNS, Key Light control, Light Strip color, a Mini's battery from a typed address,
  unavailable and back). A real Key Light (firmware 1.0.3) answered the discovery request as
  the pattern expects; **control is not yet tried with a real light.**
- **Next:** power-on behavior and the Light Strip's scenes.

---

## 51. Denon and Marantz receivers (`denon-avr`): functional

- **Protocol:** plain-text commands on TCP port 23, each ending in a carriage return.
  Queries end in `?`: `ZM?` (main zone power), `MV?` (volume on the 0-98 scale where 80 is
  0 dB; `MV505` is 50.5, with `MVMAX`), `MU?`, `SI?` (input), `MS?` (surround mode), and
  `Z2?`/`Z3?` for the other zones. Newer receivers answer `SSFUN ?` with the names given to
  inputs, `SSSOD ?` with which are in use, and `NSFRN ?` with their own name. Many take one
  control connection at a time, so the plugin connects per poll or command and lets go.
- **Entities:** a `media_player` (device class receiver) for the main zone with volume, mute,
  input and surround mode, and one each for Zone 2 and 3 when the receiver answers for them.
  `denonavr.send_command` sends any command and answers with the lines that came back.
- **Contract:** `lan:tcp:{config.hosts}:23`.
- **Discovery:** SSDP (v0.6.61): a `MediaRenderer:1` whose description says Denon with a model
  name containing AVR, or Marantz.
- **Verification:** unit tests of the line parsing and volume steps; harness tests against
  fake receivers (a newer one with named inputs and Zone 2, main zone and Zone 2 control,
  raw commands, an older one without names, unavailable). **Not yet tried with a real
  receiver.**
- **Next:** tone and audio settings as their own controls.

---

## 52. Tesla Wall Connector (`tesla-wall-connector`): functional

- **Transport:** HTTP with no sign-in. `GET /api/1/version` (serial number, part number,
  firmware), `GET /api/1/vitals` every poll (`vehicle_connected`, `contactor_closed`,
  `evse_state`, per-phase current and voltage, `grid_v`, `grid_hz`, `session_energy_wh`,
  temperatures) and `GET /api/1/lifetime` every sixth (`energy_wh`). Some firmware writes
  `nan` for a missing number, so answers are read with `nan` taken as null.
- **Entities:** Status (enum from `evse_state`), Vehicle connected and Charging binary
  sensors, Power (sum of each phase's current times voltage), Current, Session energy and
  lifetime Energy (kWh, `total_increasing`), Grid voltage, Grid frequency, Handle temperature.
  Keyed by serial number. The local API has no controls.
- **Contract:** `lan:http:{config.host}`.
- **Verification:** unit tests of the vitals and the `nan` reader; harness tests against a
  fake charger (idle, a charging session, unavailable and back, a wrong address). **Not yet
  tried with a real charger.**
- **Next:** the current alerts list as a problem sensor.

---

## 53. OctoPrint (`octoprint`): functional

- **Transport:** HTTP or HTTPS (OctoPi's own certificate, trusted on first use) with an
  application key as `X-Api-Key`. `GET /api/version` checks the key and `GET /api/settings`
  names the instance. Every poll: `GET /api/printer?exclude=sd` (state flags and each heater's
  actual and target temperature; 409 while no printer is connected) and `GET /api/job` (file,
  `completion`, `printTimeLeft`).
- **Entities:** Status (enum: offline, ready, printing, pausing, paused, cancelling, error),
  Progress, Time left, Printing file, a temperature sensor per heater (target as an
  attribute), Printing and Printer error binary sensors, and Pause, Resume and Cancel buttons
  (`POST /api/job`). Service `octoprint.send_gcode` (`POST /api/printer/command`). Keyed by
  address.
- **Contract:** `lan:http:{config.host}`.
- **Verification:** unit tests of the status flags, heater order and names, job progress and
  G-code parsing; harness tests against a fake OctoPrint (ready, a print paused, resumed and
  cancelled, G-code, the printer switched off then OctoPrint down, a wrong key). **Not yet
  tried with a real OctoPrint.**
- **Next:** the webcam snapshot as a camera. Klipper printers are section 55.

---

## 54. Unfolded Circle Remote (`unfolded-circle`): functional

- **Transport:** the Remote Two and Remote 3 Core REST API over HTTP. `GET /api/pub/version`
  (no sign-in: `model`, `device_name`, `hostname`, `address`, versions); everything else with
  the web configurator PIN (basic auth as `web-configurator`) or an API key (bearer):
  `GET /api/system/power/battery` (`capacity`, `status`, `power_supply`), `GET /api/activities`
  (state from `attributes.state`, or `GET /api/activities/{id}` when the list leaves it out) and
  `PUT /api/entities/{id}/command` with `activity.on` / `activity.off`.
- **Entities:** Battery, Charging, On the charger, and a switch per enabled activity. Keyed by
  the remote's MAC address. The remote's IR emitters and docks are blasters in the `ir` plugin
  (section 40).
- **Contract:** `lan:http:{config.host}`.
- **Verification:** unit tests of addresses, PIN or key, the battery and activities; harness
  tests against a fake remote (battery while charging, starting and stopping activities, asleep
  and back, a wrong PIN). **Not yet tried with a real remote.**
- **Next:** live updates over the remote's WebSocket; learning IR codes through a dock;
  discovery over mDNS.

---

## 55. Moonraker (Klipper) (`moonraker`): functional

- **Transport:** Moonraker's HTTP API, on port 7125 for a bare host or as typed (Mainsail and
  Fluidd pass it through on 80). No sign-in on a default install (`trusted_clients`), or an API
  key as `X-Api-Key`. `GET /server/info` (`klippy_connected`, `klippy_state`) and
  `GET /printer/info` (hostname, Klipper version) at setup; every poll `GET /server/info` and
  `GET /printer/objects/query?webhooks&print_stats&virtual_sdcard&extruder&heater_bed`.
- **Entities:** Status (enum: offline, ready, printing, paused, complete, cancelled, error),
  Progress (`virtual_sdcard.progress`), Time left (estimated from `print_duration` and the
  progress), Printing file, Nozzle and Bed temperature (target as an attribute), Printing and
  Printer error binary sensors, and Pause, Resume and Cancel buttons
  (`POST /printer/print/{pause,resume,cancel}`). Service `moonraker.send_gcode`
  (`POST /printer/gcode/script`). Keyed by address.
- **Contract:** `lan:http:{config.host}`.
- **Verification:** unit tests of addresses and of reading the query (printing, the states,
  Klipper shut down); harness tests against a fake Moonraker (ready, a print paused, resumed and
  cancelled, G-code, Klipper off then shut down then Moonraker down, an API key). **Not yet
  tried with a real printer.**
- **Next:** live updates over Moonraker's WebSocket; more heaters (`extruder1`, chamber);
  the webcam from `/server/webcams/list`; slicer time estimates from the file's metadata.

---

## 56. HTTP devices (`rest`): functional

- **Transport:** plain HTTP or HTTPS to the addresses in `hosts`, nothing else (the grant is
  `lan:http:{config.hosts}`, and the plugin also refuses a device URL or `rest.request` URL on
  any other host). Each poll asks every distinct `get` path of a device once; a device can poll
  slower than the plugin. HTTPS certificates are trusted on first use.
- **Entities:** whatever the `devices` JSON describes: sensors and binary sensors from `GET`
  answers (a JSON path such as `status.pump` or `sensors[0].value`, or a regular expression over
  text, with `scale`, `precision`, `map` and `on`), switches (`turn_on`/`turn_off`), buttons
  (`press`) and numbers (`set`, with `{value}` filled into the path or body). Without a `get` a
  switch or number shows what it was last asked; with one it's read again after each request.
  Service `rest.request` sends any request to an allowed address and returns the status and the
  answer (JSON or up to 64 KB of text). Ids are `{device}_{entity}` slugs.
- **Why:** the generic answer to a device with a local web API that no plugin knows, and the
  end of the agent workflow: Plugins › Network › Inspect writes a brief, the agent probes the
  device through `probe_network_host`, and its findings become this plugin's settings without
  writing or building a plugin.
- **Contract:** `lan:http:{config.hosts}`.
- **Verification:** unit tests of JSON paths, allowed hosts, reading values and the settings'
  errors; harness tests against a fake pool controller (JSON and text readings, one request a
  path, switch, toggle, number and button requests, an assumed switch, `rest.request` and its
  host check, unavailable after three misses and back, headers, settings errors). **Not yet
  tried with a real device.**
- **Next:** form-encoded bodies; reading headers or the status code; templates for whole
  bodies; a guided editor in the settings instead of raw JSON.

---

## 57. Kodi (`kodi`): functional

- **Transport:** JSON-RPC 2.0 over HTTP `POST /jsonrpc` on Kodi's web server (8080 unless
  changed), with basic auth when the web server has a password (Kodi 19 and later ask for one).
  Found by mDNS `_xbmc-jsonrpc-h._tcp`, which Kodi advertises once "Allow remote control via
  HTTP" is on, or from typed addresses; one that doesn't answer at start is tried again every
  minute.
- **Entities:** a `media_player` per Kodi, named after its device name: the episode, movie, song
  or channel playing (`Player.GetActivePlayers`, `Player.GetProperties`, `Player.GetItem`),
  position, length, volume, mute, shuffle and repeat; play, pause, stop, next, previous, seek,
  volume, mute, shuffle, repeat and `play_media` (a path, URL or TV channel id through
  `Player.Open`). Scraped art shows from its web address; local art through `/image/` only when
  there's no password. Off after three polls without an answer. Services `kodi.send_key`
  (`Input.*`), `kodi.notify` (`GUI.ShowNotification`) and `kodi.call_method` (any method,
  returning each Kodi's result).
- **Why:** one of the most common media players in home setups, and LibreELEC boxes often sit
  next to the TV that the other plugins control.
- **Contract:** `lan:discover:mdns:_xbmc-jsonrpc-h._tcp.local.`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`.
- **Verification:** unit tests of addresses, Kodi times, art addresses and what plays; harness
  tests against a fake Kodi (found by mDNS, what plays and every player command, the password
  and art behind it, keys, notifications, `play_media` and `call_method`, off while closed and
  back, a box closed at start added later). **Not yet tried with a real Kodi.**
- **Next:** Wake-on-LAN and shutdown for on and off, browsing the library, live updates over
  Kodi's WebSocket (port 9090).

---

## 58. Plex (`plex`): functional

- **Transport:** Plex Media Server's HTTP API on port 32400 with JSON answers (`Accept:
  application/json`), the `X-Plex-Token` header when one is set, and `X-Plex-Client-Identifier`.
  Servers are found by GDM (an `M-SEARCH` multicast to 239.0.0.250:32414, answered with
  `Content-Type: plex/media-server`, `Name` and `Port`) or typed addresses; one that doesn't answer
  at start is tried again every minute. A 401 says how to copy the token from Plex Web.
- **Entities:** a `media_player` per app playing (`/status/sessions`): title, series, season,
  episode, artist, album, position, length, the user and the app; pause, play, stop, next,
  previous and seek through `/player/playback/*` with `X-Plex-Target-Client-Identifier`, only for
  apps `/clients` lists as taking `playback` commands. A `sensor` of streams watching, one per
  library section (items), and a `button` that refreshes every section. Services
  `plex.scan_libraries` (all, or one library by title) and `plex.discover`.
- **Why:** the most common home media server, often next to Jellyfin; the watching count and the
  library scan after a download are common automations.
- **Secrets:** the token never appears in an attribute or a picture address, so posters show only
  when the server lets devices on the network in without signing in.
- **Contract:** `lan:udp-multicast:239.0.0.250:32414`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`. The server's own `plex` probe sends the same GDM question so Runewatt
  suggests the plugin.
- **Verification:** unit tests of GDM answers and what plays; harness tests against a fake server
  (found by GDM, what each app plays and its commands, the token asked for, open-network posters
  and watch-only apps, unavailable and back, a server down at start added later). **Not yet tried
  with a real server.**
- **Next:** browsing and starting media, signing in with a plex.tv PIN.

---

## 59. Bond (`bond`): functional

- **Transport:** the Bond local HTTP API (v2) on port 80: `GET /v2/sys/version` without a token,
  then with `BOND-Token`: `/v2/bridge`, `/v2/devices`, each device (`type`, `actions`), its
  `properties` (`max_speed`) and `state`; `PUT …/actions/{Action}` with `{"argument": …}`;
  `PATCH …/state` to correct the bridge's belief. An empty token is taken from `GET /v2/token`
  while the bridge is unlocked (minutes after power-on) and kept in plugin storage. Bridges are
  found by mDNS `_bond._tcp` or typed addresses, retried every minute.
- **Entities:** ceiling fans as `fan` (speed as a percentage of `max_speed`, direction) with a
  `light` for the light kit; shades as `cover` (position inverted: Bond's 0 is open);
  fireplaces as a `switch` and a flame `number`; lights as `light`; generic devices and bidets
  as `switch`. Services `bond.send_action` (any listed action, optional argument),
  `bond.set_belief` (power, speed, direction, light, brightness, open, flame) and
  `bond.discover`.
- **Why:** the usual way RF ceiling fans, shades and fireplaces get into a home system, and the
  RF side of the IR-over-IP blasters (`ir`, Broadlink) already supported.
- **Contract:** `lan:discover:mdns:_bond._tcp.local.`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`.
- **Verification:** unit tests of addresses, parts, features, states and commands; harness tests
  against a fake bridge (a fan with a light kit through every command, a shade, a fireplace,
  any other action, correcting the belief, the token asked for or taken while unlocked and kept
  across a restart, unavailable and back). Written from Bond's local API documentation. **Not
  yet tried with a real bridge.**
- **Next:** BPUP push updates on UDP 30007 instead of polling, up and down lights, timers.

---

## 60. Ecowitt weather stations (`ecowitt`): functional

- **Transport:** the gateway's local HTTP API on port 80, no sign-in: `GET /get_version`
  (`Version: GW2000A_V3.1.2` names the model and firmware), `/get_network_info` (its MAC, which
  keys the entities) and `/get_livedata_info` (every reading, as text in the gateway's display
  units: `"61%"`, `"3.2 m/s"`, or a bare number with a `unit` field). Gateways are found with
  `CMD_BROADCAST` to UDP 46000, sent in both framings firmware answers (`FF FF 12 03 15` and
  `FF FF 12 00 04 16`); the answer's name length is clamped to what arrived, since firmware
  disagrees about the size field. The server's `ecowitt` probe lists them on the Local network
  page.
- **Entities:** `sensor`s for the outdoor array (temperature, humidity, feels like, dew point,
  wind, gust, direction, solar, UV), rain totals (`total_increasing`) and rate for tipping and
  piezo gauges, the indoor sensor and pressure, and each add-on (WH31, WN34, WH51, WN35, WH41/43,
  WH45/46, WH57, WH54); `binary_sensor`s for WH55 leaks, piezo "raining" and each sensor's low
  battery (0/1 flags for WH31, bars 0–5 with 6 for mains for the rest). Unknown ids are left out.
- **Why:** among the most common weather stations in home systems, and a source of outdoor
  readings that doesn't depend on a forecast service.
- **Contract:** `lan:udp-broadcast:46000`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **Verification:** unit tests of value and unit parsing, the broadcast answer, models, and a
  full live-data answer; a probe test; harness tests against a fake gateway (found by broadcast,
  weather and leak and battery changes, a typed address, unavailable and back, a gateway that
  starts later). Written from Ecowitt's HTTP API V1.0.6 and real answers posted by others. **Not
  yet tried with a real gateway.**
- **Next:** the gateway's push upload, signal strength from `/get_sensors_info`.

## 61. Reolink cameras and NVRs (`reolink`): functional

- **Transport:** the device's HTTP API, `POST /cgi-bin/api.cgi` with a JSON array of commands.
  `Login` gives a session token with an hour's lease (renewed five minutes before it ends; the
  old session is logged out first, since devices allow few); later batches carry `?token=`, and
  each answer has its own `code` (an `error.rspCode` of -6 or -21 means log in again, which
  happens once per batch). HTTPS first with the device's own certificate trusted on first use,
  then HTTP; a typed scheme is kept. Batches stay under the 35-command limit.
- **Video:** the core relays RTSP from `/{h264|h265}Preview_NN_main` (codec from `GetEnc`).
  `camera.stream_source` answers with that address, the login, and a `Snap` address carrying
  the current token. The core fetches snapshots over HTTPS trusting exactly the certificate the
  plugin pinned (`PluginManager::lan_pin`), and keeps snapshot queries and reqwest's URL out of
  logs and errors. RTSP is off by default on some models: with `open_ports` (on by default) the
  plugin turns it on with `SetNetPort`, sending back the rest of the port settings unchanged.
- **Entities:** per camera (per online or named NVR/Home Hub channel, each its own device via
  the NVR): `camera`; `binary_sensor`s for motion and each AI detection the camera reports as
  supported (person, vehicle, animal, face, package) and the doorbell's visitor press, polled
  every `poll_seconds` (2) with `GetEvents`, or `GetMdState` + `GetAiState` on firmware without
  it; a `light` for the spotlight (`SetWhiteLed`, brightness), a `switch` for the IR lights
  (Auto/Off), and a `siren` (`AudioAlarmPlay`, manual on/off or a count of plays) on models that
  answer for them. `reolink.ptz` pans, tilts, zooms and goes to presets.
- **Why:** among the most common local cameras in home systems, with on-camera person and
  vehicle detection and no cloud needed.
- **Contract:** `lan:http:{config.hosts}`, `lan:tcp:{config.hosts}:554`.
- **Verification:** unit tests of addresses, answers and error codes, `GetEvents` and both
  `GetAiState` shapes, stream paths and spotlight state; a probe test; harness tests against a
  fake camera and NVR (RTSP turned on, stream and snapshot answers with nothing secret in states
  or logs, motion and person, spotlight, IR, siren, PTZ, NVR channels and a doorbell, a camera
  dropping off the NVR, a lost session renewed, older firmware, a wrong password, unavailable and
  back, logout on stop). Written from Reolink's Camera HTTP API User Guide v8 and the behavior
  of `reolink_aio`. **Not yet tried with a real device.**
- **Next:** push events instead of polling (ONVIF or Reolink's own TCP protocol on port 9000),
  battery cameras directly (they speak only that protocol), the sub stream for small tiles,
  the chime and quick replies of doorbells.

## 62. Daikin air conditioners (`daikin`): functional

- **Transport:** the Wi-Fi adapter's local HTTP API (BRP069A/B adapters and units with one
  built in). Plain `GET`s answered with `ret=OK,key=value,...`: `/common/basic_info` (name,
  percent-encoded; MAC; firmware), `/aircon/get_model_info` (fan and swing support),
  `get_control_info`, `get_sensor_info` and `get_day_power_ex`. Every change is one
  `set_control_info` carrying the whole state (`pow`, `mode`, `stemp`, `shum`, `f_rate`,
  `f_dir`), since the adapter refuses partial ones; a mode change takes the target that mode
  remembers (`dt<mode>`, `dh<mode>`).
- **Finding units:** Daikin's own discovery, `DAIKIN_UDP/common/basic_info` broadcast to UDP
  30050 from port 30000, where adapters answer (any port if 30000 is taken), at start and every
  10 minutes; plus typed `hosts`. A server-side probe finds the same adapters for the
  Discovered list.
- **Entities:** per unit (keyed by MAC): a `climate` (off, heat_cool, cool, heat, dry,
  fan_only; target in 0.5° steps; fan auto, quiet and 1–5; swing off, vertical, horizontal,
  both, or fewer when the model says so; `hvac_action` from the compressor frequency), and
  `sensor`s for inside and outside temperature, humidity on units that measure it, today's
  energy (heating plus cooling, `total_increasing`) and a diagnostic compressor frequency.
- **Why:** one of the most common heat pump brands, with a local API on most units sold before
  the cloud-only Onecta adapters.
- **Contract:** `lan:udp-broadcast:30050`, `lan:udp-bind:30000`, `lan:http:{discovered}`,
  `lan:http:{config.hosts}`.
- **Verification:** unit tests of answers, names, modes, the full-state change query and energy
  sums; a probe test; harness tests against a fake adapter (found by broadcast, readings,
  temperature, mode with its remembered target, fan, swing, off and on, refused values, changes
  from the remote, a typed address, unavailable and back). Written from the adapter's API as
  `pydaikin` uses it. **Not yet tried with a real unit.** Not covered: Onecta and BRP069C
  cloud-only adapters, BRP072C (HTTPS with a key), Airbase (`/skyfi/`).

## 63. Frigate NVR (`frigate`): functional

- **Transport:** Frigate's HTTP API. Port 5000 (no sign-in) by default; with a user name and
  password, port 8971 over HTTPS with Frigate's own certificate trusted on first use,
  `POST /api/login` and the `frigate_token` cookie, signing in again on a 401. `/api/config`
  at start and every 10 minutes (enabled cameras, tracked objects, zones, go2rtc restreams),
  `/api/events?in_progress=1` every `poll_seconds` (2), `/api/stats` every minute.
- **Video:** `camera.stream_source` answers `rtsp://<host>:8554/<camera>` for cameras with a
  go2rtc restream (an optional restream login), and `/api/<camera>/latest.jpg` for pictures.
  When signed in, the answer carries the session cookie in `snapshot_headers`, a new field of
  the camera contract (docs/cameras.md): only `Authorization` and `Cookie` are taken, and they
  are kept out of logs. Cameras without a restream show pictures only.
- **Entities:** per camera (a device each): `camera` (`recording` or `idle` from its record
  setting; unavailable when it drops out of Frigate's stats); for each tracked object, and each
  zone's objects, an occupancy `binary_sensor` (with `count`) and a count `sensor` from the
  events in progress, false positives left out; diagnostic camera and detection fps. For
  Frigate itself: each detector's inference speed and how full the recordings storage is.
- **Why:** the most used open-source NVR in home systems; its object detection is what people
  build presence and alert automations on.
- **Contract:** `lan:http:{config.host}`, `lan:tcp:{config.host}:8554`.
- **Verification:** unit tests of addresses, the session cookie, the config's cameras and zones
  and what's in view; harness tests against a fake Frigate (cameras with and without a
  restream, disabled ones left out, stream answers, health, people arriving and leaving in a
  zone, a false positive, signing in on 8971 and again after Frigate forgets the session, no
  password or token in states or logs, a wrong or missing password, unavailable and back, a
  camera Frigate lost); a server test of the header allowlist. Written from Frigate 0.14's API.
  **Not yet tried with a real Frigate.** Not yet: turning detection, recording or snapshots on
  and off (Frigate takes those over MQTT), event clips and the review timeline.

## 64. Twinkly lights (`twinkly`): functional

- **Transport:** the light's local HTTP API under `/xled/v1/` on port 80. `gestalt` (product
  code, MAC, LED count, RGB or RGBW) and `fw/version` need no token. Signing in is `POST login`
  with 32 random bytes (base64) as the challenge, then `POST verify` with the token in
  `X-Auth-Token`, which every other call carries. A token lasts four hours: the plugin signs
  in again five minutes before it runs out, and on a `401` (another app signed in, or the
  light restarted) signs in and tries the call once more. Every answer has `"code": 1000`
  when it worked. `led/mode` (off, color, movie, effect, playlist), `led/out/brightness`
  (0-100), `led/color` (one color for every LED, firmware 2.7 and later), the saved `movies`
  and `movies/current`, the built-in `led/effects` and `led/effects/current`, and
  `network/status` for the Wi-Fi signal.
- **Finding lights:** Twinkly's own discovery, `\x01discover` broadcast to UDP 5555, which each
  light answers with its address (bytes reversed), `OK` and its name, at start and every 10
  minutes; plus typed `hosts`. The server's `twinkly` probe and `host` patterns
  (`Twinkly-*`, `Twinkly_*`) find the same lights for the Discovered list.
- **Entities:** per light (keyed by MAC): a `light` with on and off, brightness, an RGB (or
  RGBW) color where the firmware takes one, and effects: the saved movies by name, then the
  built-in effects as Effect 1 to N; turning on with nothing given goes back to the mode it
  was in. Diagnostic `sensor`s: the LED count, the firmware and the Wi-Fi signal (dBm, every
  five minutes).
- **Why:** popular app-controlled holiday and decoration lights with a local API that needs no
  cloud account.
- **Contract:** `lan:udp-broadcast:5555`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **Verification:** unit tests of the discovery answer, the effect list, states and the
  requests a `light.turn_on` sends; a probe test with a real light's answer; harness tests
  against a fake light (found by broadcast, effects, color, brightness, off and back, signing
  in again after a 401 and before the token runs out, a typed address on firmware without one
  color, two lights, unavailable and back). The read-only and sign-in requests were checked
  against a real 600-LED string (TWS600STP, firmware 2.9.1). **Not yet tried changing a real
  light's state.** Not yet: playlists, per-LED real-time frames, music mode and layouts.
## 65. Server management controllers (`redfish`): functional

- **Transport:** DMTF Redfish over HTTPS to each BMC (up to 8), its certificate trusted on
  first use or pinned by SHA-256. A SessionService session (`X-Auth-Token`, kept across
  restarts and deleted on shutdown), or HTTP Basic where sessions are refused; a 401 on an
  old session logs in once more. A refused password stops all logins (no account lockout)
  until the settings change or `redfish.test_connection` runs. `$expand` where the service
  root offers it.
- **Load:** a refresh every `poll_seconds` (60, at least 30) reads each system and its chassis'
  thermal and power resources, about three requests; inventory every 6 hours, the event log
  every 15 minutes. A refresh still running is skipped, a busy BMC (429/503) backs off up to
  15 minutes, and work runs in short time-boxed steps so service calls are not held up.
- **Entities:** per ComputerSystem (a device each, with manufacturer, model, serial, BIOS, the
  BMC's address and the host NICs' MACs): power `binary_sensor`, health (`ok`, `warning`,
  `critical`), CPU, inlet and hottest temperatures, average fan speed, power draw, BMC firmware
  and the newest event log entry (diagnostic); each temperature and fan sensor too, off by
  default. `Thermal`/`Power`, or `ThermalSubsystem`/`EnvironmentMetrics` where those are gone.
- **Power:** buttons from `ComputerSystem.Reset`, only for the reset types its
  `AllowableValues` or ActionInfo lists: Power on, Graceful shutdown, Graceful restart. Force
  off, Force restart and Power cycle (named "no shutdown") only with `allow_forced_power`. A
  press is checked again against the setting, the allowed types and the power state, and sent
  once, never retried.
- **Why:** home labs run servers whose BMCs already report power, health and temperatures and
  can start or stop them; Redfish is the vendor-neutral way in.
- **Contract:** `lan:http:{config.hosts}`; SSDP discovery matches the versioned answer
  (`urn:dmtf-org:service:redfish-rest:1:21`).
- **Verification:** harness tests against a fake Supermicro BMC (session and Basic login,
  without `$expand`, both thermal schemas, an expired session, a restart reusing the session,
  allowed and forced buttons, presses that apply and ones that don't, one login after a
  refused password, recovery through test connection or settings, failure and back, pinned
  and wrong certificates, setup not done yet). A real Supermicro BMC (Redfish 1.21) was checked
  without signing in: service root, `$metadata`, SSDP and 401s. **Readings and buttons are not
  yet tried on real hardware.** Not yet: virtual media, BIOS settings, user accounts, PSU and
  per-drive health, server-sent events.

## 66. Night sky forecast (`night-sky`): functional

- **Transport:** internet HTTPS to one forecast provider. Open-Meteo (default, free, no key):
  `/v1/forecast` with hourly `cloud_cover`, `cloud_cover_low/mid/high`, `visibility`,
  `relative_humidity_2m`, `dew_point_2m`, `temperature_2m`, `wind_speed_10m`,
  `wind_gusts_10m`, `precipitation_probability` and `wind_speed_250hPa`, `timeformat=unixtime`,
  eight days. meteoblue (the owner's API key): `/packages/basic-1h,clouds-1h,seeing-1h` with
  `timeformat=timestamp_utc`, reading `data_1h` cloud layers, visibility, humidity,
  temperature, wind, precipitation probability, `seeing_arcsec` and `jetstream`; a 403 for
  the seeing package retries once without it. Optional 7Timer! ASTRO (`/bin/astro.php`,
  `output=json`) adds seeing and transparency classes where the provider has none.
  Refreshes hourly by default, at least every three hours for meteoblue (credits); backoff
  15 minutes to three hours, `Retry-After` and `Expires` honored.
- **Astronomy:** computed in the plugin from Meeus (sun chapter 25, the full chapter 47
  lunar series with topocentric altitude, chapter 48 illumination): sunset, sunrise,
  astronomical (or nautical) darkness, moonrise, moonset, phase and illumination, the hours
  the Moon is up in the dark. The location is `zone.home` (read permission) or typed
  coordinates; no network is needed for this part.
- **Score:** each dark hour is the product of clear sky (low, mid and high layers weighted
  1, 0.8 and 0.45), precipitation, Moon (illumination × altitude), transparency (humidity,
  visibility, 7Timer! class), dew, wind and seeing (or jet stream); a night is half its
  average and half its best window's, which is the longest run of hours at or above the
  threshold. Ratings great, good, fair, poor, `no_darkness`, `unknown`.
- **Entities:** tonight's score (the next six nights in attributes), rating, best window
  start and end, darkness start and end, Moon illumination and phase, cloud cover now,
  seeing, a connection sensor, and a `binary_sensor` that is on when tonight's best window
  lasts the configured hours. `night_sky.get_forecast` returns hourly detail.
- **Why:** cloud cover, darkness and the Moon decide whether a night is worth setting up a
  telescope or camera; a home already knows where it is.
- **Contract:** `network:http` to `api.open-meteo.com`, `my.meteoblue.com`,
  `www.7timer.info`; `entities:read:zone.home`. Both optional.
- **Verification:** unit tests of the astronomy against Meeus' worked examples (12.a, 25.a,
  47.a, 48.a), US Naval Observatory phase times and published sun, twilight and Moon times
  for New York, Greenwich and Oslo; decoder and score tests; harness tests against fake
  providers (darkness without a request, no location, clear and overcast nights, meteoblue
  with and without seeing, a refused key kept out of errors and storage, no permission,
  backoff). **Not yet tried with a real meteoblue key.** Not yet: per-target visibility
  (galaxies, planets), light pollution maps.

## 67. X-Sense water leak detectors (`xsense`): functional

- **Transport:** internet HTTPS only; the SBS50 base station has no local API. The X-Sense
  app API (`POST https://api.x-sense-iot.com/app`, a `bizCode` per request, values signed
  with MD5 and the app client secret) hands out the Cognito app client, the houses, the
  stations and their sensors, and temporary AWS keys. Sign-in is Amazon Cognito
  `USER_SRP_AUTH` (SRP-6a, 3072-bit group) in us-east-1, renewed with `REFRESH_TOKEN_AUTH`
  and a fresh sign-in only when that is refused. Readings come from the station's AWS IoT
  named shadow `2nd_mainpage` (`mainpage` on older firmware) on
  `{region}.x-sense-iot.com`, signed with SigV4 for `iotdata`.
- **Updates:** pushed: MQTT 3.1.1 over a WebSocket (`runewatt:websocket`) to
  `wss://{region}.x-sense-iot.com/mqtt`, presigned with SigV4 and subscribed at QoS 1 to
  the station's shadow updates and presence events, so a leak shows within a second or
  two. The plugin reconnects with new keys before the temporary AWS keys end. Everything
  is read again every five minutes and after each reconnect; the device list every five
  minutes, which also finds sensors added later. Without the connection it polls every 30
  seconds by default (15 s to an hour) and retries the connection from 15 s, doubling, up
  to 10 minutes. Failures back off from twice the interval to 15 minutes.
- **Entities:** per SWS51 a `moisture` binary sensor (attributes `silenced`, `end_of_life`),
  battery (0–3 bars as 0, 33, 67, 100 %), connectivity and signal to the base station;
  buttons for self-test and silence alarm (desired state on `2nd_selftest_{sn}` and
  `2nd_appwater`). Per base station connectivity and Wi-Fi signal. Unique ids are serial
  numbers, so renames in the X-Sense app keep them. A `connection` status sensor.
- **Why:** a leak sensor is only useful if the home can act on it: shut a valve, turn on
  lights, notify everyone.
- **Contract:** `network:http` to `*.x-sense-iot.com` (the app API and the per-region IoT
  host the account names, for HTTPS and the live-update WebSocket) and
  `cognito-idp.us-east-1.amazonaws.com`, plus the `runewatt:websocket@0.1.0` extension.
- **Verification:** unit tests of shadow parsing, MD5 request signing, JWT claims and time
  formats; harness tests against a fake cloud that checks the SRP proof against a password
  verifier, every app API signature and every SigV4 signature (sign-in, a wet sensor and
  silence, self-test, offline sensor and station, wrong password and unknown account,
  password changed later, token refresh and rotated AWS keys, restart, a sensor added
  later, shadow lists, outage backoff, a pushed leak, a dropped push connection falling
  back to polling and reconnecting, and reconnecting with new keys before they end; the
  fake broker checks every presigned URL). MQTT packet encoding and decoding and SigV4
  presigning (against AWS's published example) have native unit tests. **Not yet tried with a real X-Sense account or
  kit.** Not yet: other X-Sense devices on the same base station (smoke, CO, heat alarms).

## 68. OpenWrt routers (`openwrt`): functional

- **Transport:** uhttpd's ubus JSON-RPC endpoint (`POST /ubus`), HTTPS by default with the
  router's self-signed certificate trusted on first use. An rpcd `session login` (the password
  only in that request's body), made again when the session has run out or once when a call is
  denied; a second denial is the user's ACL and needs setup. After a refused password no more
  logins until the settings change or `openwrt.test_connection` runs.
- **Presence:** stations from `iwinfo devices` / `info` (only `Master` interfaces) /
  `assoclist`, or, without rpcd-mod-iwinfo, `network.wireless status` and each access point's
  `hostapd.<ifname> get_clients`; stations still in their handshake are left out. Names and
  addresses from `luci-rpc getDHCPLeases` or dnsmasq's `/tmp/dhcp.leases` through `file read`.
  Up to 8 more OpenWrt access points with the same login; a device on any of them is home.
- **Entities:** a `device_tracker` per chosen MAC (`source_type: router`, with `ip`,
  `host_name`, `connection` and `access_point`), `home` while associated and `not_home` after
  `consider_home` seconds (180) without it. "Track new devices" (off by default) adds every new
  device, up to 500. The setup panel suggests the connected devices for the tracked list
  (`config_choices`). A list that can't be read completely changes nothing; trackers turn
  unavailable once the delay passes without a complete list. A `connection` status sensor.
  The shared tracker logic lives in `plugins/router-presence`.
- **Load:** a refresh every `poll_seconds` (30, at least 10): one request per wireless
  interface (plus a cached `info` per interface and session) and one for the leases.
- **Why:** presence without an app on the phones, from the router most homes already have.
- **Contract:** `lan:http:{config.host}`, `lan:http:{config.access_points}` (optional);
  host discovery matches the default `OpenWrt` host name.
- **Verification:** native unit tests over ubus answers in the formats of OpenWrt 23.05's rpcd,
  rpcd-mod-iwinfo, hostapd and luci-rpc (login, refused password, access denied, object not
  found, both station sources, both lease sources) and the consider-home and device-choice
  rules. **Not yet tried with a real router.** Not yet: wired devices (the neighbor table).

## 69. FRITZ!Box routers (`fritzbox`): functional

- **Transport:** TR-064 on the box's own port: HTTPS on 49443 by default (the box's
  self-signed certificate trusted on first use), or HTTP on 49000. Services and control URLs
  from `tr64desc.xml`; SOAP actions with HTTP digest auth (MD5, `qop=auth`), the nonce kept
  between calls and renewed once when the box asks again. A second refusal with a fresh nonce is
  the password: no more logins until the settings change or `fritzbox.test_connection` runs,
  since the box slows logins down after wrong passwords. A 606 fault (the user lacks the
  FRITZ!Box Settings permission) needs setup.
- **Presence:** the whole host table in one request through `Hosts`
  `X_AVM-DE_GetHostListPath` and the XML list it points to (FRITZ!OS 7.10 and later); a host
  is home while `Active` is 1, Wi-Fi and wired alike. Older boxes are asked about each tracked
  device with `GetSpecificHostEntry` (at most 60), which can't suggest devices or track new
  ones.
- **Entities:** a `device_tracker` per chosen MAC as in OpenWrt (`plugins/router-presence`:
  `consider_home` 180 s, opt-in "Track new devices", connected devices suggested in the setup
  panel), with `connection` saying Wi-Fi, Ethernet or the guest network. On the box's device:
  an `internet` connectivity binary sensor (`GetStatusInfo` of the WAN service
  `Layer3Forwarding GetDefaultConnectionService` names, with the last error, access type and
  physical link), the external IP address (`GetExternalIPAddress`) and the line's download and
  upload speeds in Mbit/s (`GetCommonLinkProperties`). These go unavailable on their own
  failures without stopping presence. With "Guest Wi-Fi switch" on, a `switch` for the box's
  last `WLANConfiguration` (where it has two or more): `GetInfo` and `SetEnable`. A
  `connection` status sensor.
- **Load:** a refresh every `poll_seconds` (30, at least 10): about six SOAP requests and one
  host list request.
- **Why:** presence without an app on the phones, from the router many homes in Europe have.
- **Contract:** `lan:http:{config.host}` (default `fritz.box`); SSDP discovery matches the
  box's TR-064 device with manufacturer `AVM*` and model `FRITZ!Box*`.
- **Verification:** native unit tests over TR-064 answers in FRITZ!OS 7's formats (device
  description, host list path, host list, a single host entry, WAN status, external address,
  link properties, Wi-Fi info, a 606 fault), the digest computation (against RFC 2617's
  example) and the address rules. **Not yet tried with a real FRITZ!Box.** Not yet: current
  traffic rates (`GetAddonInfos`), mesh repeaters as separate access points.

## 70. Calendars (`calendars`): functional

One plugin for any calendar address (v0.9.76; before it, `caldav` and `ics-calendar`). The
`calendars` setting is a list of entries, each with a name, an address and its own optional
username, app password and color (v0.9.77). An entry is a feed when its address starts with
`webcal://` or its path ends in `.ics`; otherwise it is a CalDAV account when it has a
username, and a feed when it has none. An account address
read as a feed that answers with something else, or refuses with 401, 403 or 405, says to
enter the account's username and password.

- **CalDAV accounts:** `PROPFIND` for the current user principal, calendar home and its
  event calendars (or one calendar's own address), Basic authentication, at most 64
  calendars, listed again every hour; a failed listing never removes calendars. Each read is
  a `calendar-query` `REPORT` with a time range and no `expand`: series come back whole and
  the feed engine below expands them. Previews read the coming week, one calendar per timer
  tick; failures back off from a minute to 16 minutes. Credentials go only to the account's
  own origin; redirects and links to another server are refused.
- **Transport (feeds):** a plain GET of each subscribed iCalendar address, such as the private
  (secret) iCal address hosted calendars publish. `webcal://` and `webcals://` are read as
  HTTPS. Internet feeds must be HTTPS; with "Some feeds are on my local network" a feed may
  use `http://` on the LAN, and an internet-looking host that the internet route can't reach
  is tried over the LAN. Requests are conditional (`If-None-Match`, `If-Modified-Since`);
  redirects are followed at most three times and only within the feed's own server.
- **Google Calendar share links:** a `calendar.google.com/calendar/…?cid=…` or `…/embed?src=…`
  link names a calendar, not a feed. Its `cid` or `src` (the calendar ID, plain or in base64)
  is read as that calendar's public feed, `/calendar/ical/<id>/public/basic.ics`. A private
  calendar has none: Google answers 404 or sends a sign-in page, and the error says where
  Google Calendar's settings show the calendar's Secret address in iCal format. Google
  Calendar's own copy of a calendar from another server names that server instead.
- **Secrets:** each entry's address and password are password fields, never sent back to
  the browser; a re-saved entry keeps its stored ones by name. Internet access is granted
  per entry with `{config.calendars.address}`, which needs manifest format 1.5. It never appears in logs, attributes, storage or errors: messages name only
  the server's host name.
- **Updates:** each feed every 15 minutes by default (5 minutes to a day), one download per
  timer tick. Failures back off from a minute, doubling up to the larger of the interval and
  an hour, and honor `Retry-After`. A failing feed keeps serving the events it last read for
  a day, with `refresh_error` shown beside them; after that its calendar is unavailable.
- **Parsing:** RFC 5545 unfolding, escapes and quoted parameters; RRULE (daily to yearly,
  every BY* part except BYWEEKNO, BYSETPOS, WKST, COUNT, UNTIL), RDATE, EXDATE,
  RECURRENCE-ID overrides (moved, retimed between all-day and timed, cancelled),
  STATUS:CANCELLED, TRANSP, DURATION; VTIMEZONE definitions expanded from their own rules,
  IANA names, Windows zone names and prefixed IANA ids. Floating times and all-day dates use
  the calendar timezone (the home's unless overridden). Sub-daily repeat rules, BYWEEKNO and
  non-Gregorian calendars show only the first occurrence; events whose start or timezone
  can't be read are skipped. Both are counted in attributes and the status detail.
- **Bounds:** 4 MiB per feed (the host's response cap), 20,000 events and 256 timezone
  definitions per feed, 8 feeds, reads of at most 366 days, at most 2,000 events per read
  and a 512 KiB response. Recurrence expansion runs on a shared work budget per read, so a
  hostile rule fails with a clear message instead of looping or returning a partial list.
- **Entities:** a `calendar` per feed (unique id `feed_<n>` by position, so a reset private
  address keeps the entity), with the current or next event, `color`, `event_count`,
  `last_success` and counts of skipped events; a `connection` status sensor and a Check
  connection service. A CalDAV account's calendars get stable hashed unique ids from the
  account and calendar address. Both kinds answer with the event model in `caldav-common`,
  so `calendar.get_events`, dashboards and calendar triggers behave the same.
- **Contract:** `network:http` with `network.allow` set to `{config.calendars.address}`,
  which grants the exact host of every entry's address; `lan:http:{config.calendars.address}`
  for calendars at home. Both optional.
- **Verification:** unit tests against fixture feeds (daylight-saving gaps and overlaps,
  custom and Windows zones, all-day spans and leap-day birthdays, overrides, exclusions,
  escaped and folded text, hostile rules and oversized feeds); harness tests against a fake
  feed server (setup refusal, expansion, conditional refreshes, backoff and stale data, web
  pages and foreign redirects, secrets kept out of everything visible, local feeds without
  internet permission, and the production host admitting each listed host); CalDAV harness
  tests against a fake server (discovery, series expanded here, unreadable events counted,
  limits, backoff, inventory kept on failure, foreign links refused, permissions, automation
  occurrences), and feeds and accounts side by side. A live Radicale check is documented in
  the plugin's README. **Not yet tried with real hosted calendar feeds or other CalDAV
  servers.**

## 71. Google Cast (`google-cast`): functional

- **Transport:** CASTV2: TLS to port 8009, or the port a speaker group announces. Every
  message is a 4-byte big-endian length and a protobuf `CastMessage` (protocol version,
  source and destination ids, namespace, payload type, UTF-8 JSON or binary payload), encoded
  and decoded by hand in `plugins/google-cast/src/proto.rs` (64 KiB at most). The sender is
  `sender-0`; the device is `receiver-0`, and a running app is its `transportId`.
- **Session:** `CONNECT` to `receiver-0` and `GET_STATUS`; when the app running speaks the
  media namespace, `CONNECT` to its transport and its own `GET_STATUS`. From then on the device
  pushes `RECEIVER_STATUS` and the app `MEDIA_STATUS` whenever anything changes, so nothing is
  polled. The sender answers `PING` with `PONG`, pings every 5 seconds, and counts 20 seconds of
  silence as a lost connection.
- **Entities:** a `media_player` per device (`cast-<id>` from the mDNS `id` TXT key, or
  `cast-host-<address>` when typed in), `tv` or `speaker` from the `ca` capability bits (groups
  are speakers): `off` with no app or only the idle screen (Backdrop `E8C28D3C`), `idle` with
  an app and nothing loaded, else `playing`, `paused` or `buffering`. Volume and mute, app name
  and id, title, artist, album, series, artwork, length and position (with its time, so the
  card counts on; none for live streams). A `connection` status sensor.
- **Services:** `turn_off` (receiver `STOP`), `media_play`/`pause`/`play_pause`/`stop`/`seek`
  (media namespace with the `mediaSessionId`), `volume_set`/`up`/`down`/`mute` (receiver
  `SET_VOLUME`; refused for `fixed` volume), `play_media` with an http(s) URL: `LAUNCH` of the
  Default Media Receiver `CC1AD845` when it isn't running, then `LOAD` with the content type
  from `media_content_type` (a MIME type), the URL's extension or the kind. `extra.title`,
  `extra.thumb` and `extra.stream_type` are passed on. That is the path `tts.speak` takes (a
  `.wav` from `/api/tts_proxy`). `google_cast.discover` looks again.
- **Connections:** the host allows a plugin 8 connections, so 7 devices stay connected (single
  devices before groups) and any more are visited in turn, one every 5 seconds and each about
  every 30 seconds; a command to one of those opens a short connection. A lost device is
  retried with a growing delay (5 s doubling to 5 min) and is unavailable meanwhile.
- **Contract:** `lan:discover:mdns:_googlecast._tcp.local.`, `lan:tcp:{discovered}:{discovered}`,
  `lan:tcp:{config.hosts}:8009`, and `lan:tls:repin:{discovered}` and
  `lan:tls:repin:{config.hosts}` (v0.9.31). TLS with `Trust::TrustOnFirstUse` and no host name
  check. Cast devices replace their self-signed certificate every few days (their certificate
  is valid for a few days at most); with the repin grants the host moves the pin to the new
  certificate and logs it, instead of refusing the device. When the user declines those grants
  a device is refused after its first change, and the plugin explains that in the connection
  sensor and the log. The device itself isn't authenticated (Cast senders check it with a
  signed challenge in the `deviceauth` namespace), see [standards.md](standards.md).
- **Verification:** native unit tests of the framing and protobuf (exact bytes of a
  `CONNECT`, multi-byte lengths, binary payloads, unknown fields, broken and oversized
  messages), of `RECEIVER_STATUS` and `MEDIA_STATUS` parsing, content types, mDNS records and
  addresses; harness tests against a fake Cast device (which refuses plain TCP and ignores
  messages without a virtual connection): discovery, pushed changes, the heartbeat, volume,
  playback, turning off, URL and TTS playback, refused loads, outages, typed addresses, a
  changed certificate, speaker groups and more devices than connections. **Not yet tried with
  a real Cast device.** Not yet: device authentication, next and previous track, queues.

## 72. Spotify (`spotify`): functional

- **Transport:** Spotify's Web API over HTTPS (`api.spotify.com/v1`), with a bearer token
  from `accounts.spotify.com`. The owner registers their own developer app (Spotify lets no
  shared app sign in) and enters its Client ID; sign-in is the Authorization Code flow with
  PKCE (S256, 48-byte verifier, 32-byte state, both single-use and good for 10 minutes), so
  there is no client secret. The default redirect URI is `http://127.0.0.1:8888/callback`
  (Spotify allows HTTP only on a loopback address with a port and refuses `localhost`);
  nothing serves it, and the owner pastes the address the browser lands on into a password
  field. Scopes: `user-read-playback-state`, `user-modify-playback-state`,
  `playlist-read-private`, `playlist-read-collaborative`.
- **Session:** tokens are kept in plugin storage and refreshed a minute before they end; a
  refused refresh deletes them and returns to `needs_pairing`. Nothing is pushed, so
  `GET /me/player` is polled: every 10 seconds while playing (5 to 120, configurable) and at
  the song's end, every 30 seconds while paused, every minute when idle and every 2 minutes
  after 10 idle minutes. Devices every 5 minutes and 1.5 seconds after a command. A `429` is
  waited out for its `Retry-After`, `QUOTA_EXCEEDED` for at least a minute; other failures
  back off from 10 seconds to 5 minutes.
- **Entities:** one `media_player` (`player`): `idle`, `playing` or `paused`; title, artist
  or show, album, art, length, position, the playlist it came from, volume, shuffle, repeat,
  and the Spotify Connect devices as `source_list`. `supported_features` follows Spotify's
  `actions.disallows`, restricted devices and devices without volume, and is 0 once a command
  has answered `403 PREMIUM_REQUIRED` (a free account). A `connection` status sensor for the
  Setup panel.
- **Services:** `media_play`/`pause`/`play_pause`/`next_track`/`previous_track`/`seek`,
  `volume_set`/`up`/`down`, `shuffle_set`, `repeat_set`, `select_source` (transfer playback)
  and `play_media` (`spotify:` URIs or `open.spotify.com` links; `enqueue` adds tracks and
  episodes to the queue). With no active device a command goes to the default device, else the
  last one. `spotify.search` and `spotify.play` back the **Play on Spotify** page, which
  searches Spotify and lists the owner's playlists. `spotify.authorize`, `spotify.finish` and
  `spotify.test_connection` are the Setup panel's buttons.
- **Contract:** `network:http` with the allowlist `accounts.spotify.com`, `api.spotify.com` and
  Spotify's image hosts. The web app can't load pictures from other sites, so the server
  fetches cover art for the card from an HTTPS address on the owning plugin's allowlist,
  through its internet client (public addresses only, no redirects); servers up to v0.9.57
  show the card without art. Spotify's browser embed was not used: it plays in the browser,
  not on the speakers, and needs a third-party frame and scripts the CSP doesn't allow.
- **Verification:** native unit tests of PKCE, the sign-in link and callback checks, playback
  state, features, Spotify URIs and search results; harness tests against a fake Spotify
  (PKCE verified by the fake token endpoint, a callback from another sign-in refused,
  commands, a free account turning read-only, `Retry-After`, token refresh, the search page,
  and starting on the default device). **Not yet tried with a live Spotify account.** Not
  yet: liking songs, browsing albums and artists beyond search.

## 73. Subsonic (`subsonic`): functional

- **Transport:** the Subsonic API (`/rest/<method>.view`, JSON with `f=json`, protocol
  1.13.0, client `Runewatt`) on the server address the owner enters: over `lan:http:{config.url}`
  for a private address or a local name (`.local`, `.lan`, `.home.arpa`, `.internal`, no dot),
  else over `network:http` with `network.allow: ["{config.url}"]`, HTTPS only. Works with
  Navidrome, Gonic, Airsonic-Advanced, Ampache and other Subsonic or OpenSubsonic servers.
- **Sign-in:** `getOpenSubsonicExtensions` (public) first. An API key is sent as `apiKey` when
  the server lists `apiKeyAuthentication`; otherwise token sign-in: `t` = MD5(password + `s`),
  with a new random 16-hex-digit salt for every request. The plain password (`p`) is never
  sent. With `formPost` every signed request is a POST with its parameters in the body. Key,
  password, token and salt never reach logs, attributes, storage or error text.
- **Errors:** errors 40 to 44, a refused permission, an HTML page, a 404, an XML-only server or
  a protocol older than 1.13.0 (error 30) set `needs_setup` with what to fix and are retried
  only every 30 minutes; unreachable, timed-out or failing (5xx) servers set `unavailable` and
  back off from 10 seconds to 5 minutes. 10-second requests; answers read up to 256 KiB,
  1 MiB or 4 MiB depending on the call; lists capped and text clipped.
- **Entities:** `connection` status sensor (server type and version, auth method, network);
  `now_playing` (count, up to 10 entries from `getNowPlaying`); optional `artists`, `albums`,
  `songs` and `playlists` counts every 6 hours; a `speaker` select ("Play on") over the media
  players listed in Settings.
- **Page:** **Play from your music server**, with a search box (`subsonic.search`: playlists,
  newest and random albums for an empty box, else playlists plus `search3` artists, albums and
  songs) and **Browse artists** (`subsonic.artists`), whose results can be played, played next
  or added to the queue (`subsonic.play`, `play_next`, `add`).
- **Playing:** a stream address (`stream`, `format=mp3` and `maxBitRate=320` with **Stream
  format** MP3) carries the sign-in, so it is never handed to a speaker. The plugin checks the
  chosen speaker (exists, available, `PLAY_MEDIA`; `MEDIA_ENQUEUE` for queueing), then
  publishes each song through `runewatt:media-relay@0.1.0` and sends the speaker the relay
  address (`/api/media_relay/<token>.<ext>`), with `enqueue` `replace`/`add`, `next` in
  reverse, or `add`. Up to 64 songs per request (the relay keeps 64 addresses per plugin).
  Each address lives until its song should have finished plus 3 hours (6 hours ahead for
  songs added to a queue; a day at most); replacing a speaker's queue revokes its old
  addresses, and changing the settings revokes all of them.
- **Verification:** native unit tests of addresses, the token, answer checks, library items,
  speaker checks and play plans; harness tests against a fake Subsonic server (token and key
  sign-in, form posts, wrong credentials, a server that is down, other servers, the page,
  speaker checks, relay addresses in `play_media` with the stream address only on the relay,
  no secrets anywhere). **Not yet tried with a live server.**

## 74. Apple TV (`apple-tv`): functional

- **Transport:** the Companion protocol Apple's remote apps use, over LAN TCP to the port each
  Apple TV announces by mDNS (`_companion-link._tcp`, model in the `rpMd` TXT entry; other
  Apple devices answer too and are ignored). Frames are a type byte and a 24-bit length, at
  most 256 KiB. Messages are OPACK dictionaries, decoded by the plugin's own bounded decoder.
- **Pairing:** pair-setup with the 4-digit PIN the Apple TV shows (SRP-6a, 3072-bit group,
  SHA-512, user `Pair-Setup`; Ed25519 long-term keys; the controller named "Runewatt").
  Every connection then runs pair-verify (X25519) and switches to ChaCha20-Poly1305 with keys
  from HKDF-SHA512 (`ClientEncrypt-main`, `ServerEncrypt-main`), a 96-bit counter nonce and
  the frame header as associated data. Keys live in plugin storage and are never logged. A
  pairing removed on the Apple TV returns the connection sensor to `needs_pairing`; a renamed
  Apple TV is recognized by trying pair-verify with each newly found Apple TV.
- **Session:** `_systemInfo`, `_sessionStart`, `TVRCSessionStart`, interest in `_iMC`,
  `SystemStatus` and `TVSystemStatus`, then the attention state and the launchable apps.
  Seven Apple TVs stay connected (the host's 8 connections less one for pairing); more are
  reached when a command is sent. Lost connections retry after 5 seconds, doubling to 5
  minutes, with the entities unavailable meanwhile.
- **Entities:** per Apple TV, a `media_player` (`off`, `on`, `idle`, `playing`, `paused`;
  apps as `source_list`; `volume_level` while the Apple TV reports one) and a `remote`. A
  `connection` status sensor for the Setup panel.
- **Services:** `turn_on`/`turn_off`/`toggle` (HID wake and sleep), `media_play`/`pause`/
  `next_track`/`previous_track` (`_mcc`), `media_play_pause` and `volume_up`/`down` (HID),
  `volume_set` (`_mcc` while the Apple TV takes a level), `select_source` (`_launchApp`).
  `remote.send_command` takes every Siri Remote button by name, plus `play`, `pause`, `next`,
  `previous` and 10-second skips, with repeats, delays and holds (at most 6 seconds of pauses
  per call). `apple_tv.start_pairing`, `finish_pairing` and `test_connection` are the Setup
  panel's buttons.
- **Verification:** native unit tests of OPACK (including back references and hostile
  input), framing, the session ciphers, discovery and command parsing; harness tests against
  a fake Apple TV (pairing and the stored keys, a wrong PIN, a timeout, controls, power,
  remote buttons, losing the Apple TV, a removed pairing, several Apple TVs, a rename, other
  devices on the same service). **Not yet tried with a real Apple TV.** Not yet: what is
  playing (it needs AirPlay's remote control channel), text input.

## 75. Enphase IQ Gateway (`enphase`): functional

- **Transport:** the IQ Gateway's (formerly Envoy's) local API over HTTPS. Its certificate is
  self-signed: trusted on first use and pinned, and a changed certificate stops the plugin with
  a setup message. `GET /info` (serial, firmware, no token), `/production.json?details=1` each
  poll, `/ivp/meters` and `/ivp/meters/readings` on metered gateways (the CTs' lifetime
  import and export counters), `/api/v1/production/inverters` for each microinverter, and
  `/ivp/ensemble/inventory`, `/ivp/ensemble/power` and `/ivp/ensemble/secctrl` for IQ
  Batteries. Found by mDNS (`_enphase-envoy._tcp`) when no address is entered, and suggested
  from the router's device list by maker.
- **Tokens (firmware 7+):** every request but `/info` carries a bearer token from the owner's
  Enlighten account. With the account's email and password the plugin signs in at
  `enlighten.enphaseenergy.com/login/login.json`, asks `entrez.enphaseenergy.com/tokens` for a
  token for this gateway's serial, keeps it in plugin storage, renews it a week before it
  expires and gets a new one when the gateway refuses it. A pasted token is used as is; when it
  expires or belongs to another gateway the status says so. A refused password isn't retried
  until the settings change; Enlighten being down is retried after 15 minutes. Older firmware
  needs no token.
- **Entities:** solar, grid (positive while drawing), home and battery (positive while
  discharging) power, the batteries' charge and stored energy, solar today, and
  `total_increasing` kWh totals for solar, energy from and to the grid, home energy and energy
  into and out of the batteries, for the Energy page. A power sensor per microinverter and a
  charge and power sensor per IQ Battery. A `connection` status sensor.
- **Services:** `enphase.test_connection`.
- **Contract:** `lan:http:{config.host}`, `lan:discover:mdns:_enphase-envoy._tcp.local.`,
  `lan:http:{discovered}`, optional `network:http` to the two Enphase hosts.
- **Verification:** unit tests of the token claims and every reading format; harness tests
  against a fake gateway and Enlighten account (sign-in, renewal before expiry and after the
  gateway refuses a token, pasted tokens with no internet, expired and mismatched tokens, a
  wrong password, two-step accounts, Enlighten down, old firmware, IQ Batteries, discovery,
  the gateway going away). Written from Enphase's token and local API documents and pyenphase.
  **Not yet tried with a real gateway.**
- **Next:** per-phase readings, the IQ System Controller's relay, battery mode and reserve.

---

## 76. SolarEdge inverters (`solaredge`): functional

- **Transport:** Modbus TCP (port 1502 by default; one connection at a time), turned on in
  SetApp under Commissioning › Site Communication. The SunSpec chain from register 40000 is
  walked with the shared `modbus-protocol` crate (also used by `modbus`): the common model
  (maker, model, serial, firmware), an inverter model 101–103, and for each meter on the
  inverter's RS-485 bus a common model (its options text names the grid meter, "Export+Import")
  and a meter model 201–204. Batteries are in SolarEdge's own block at 0xE100 and 0xE200
  (info at offset 0, readings at 0x6C; little-endian word order floats and 64-bit counters;
  power positive while charging). The router's device list suggests the address by maker.
- **Entities:** solar, grid (positive while drawing), home and battery (positive while
  discharging) power, the batteries' charge and stored energy, inverter AC and DC power,
  temperature and state, and `total_increasing` kWh totals for solar, the inverter's lifetime
  energy, energy from and to the grid, home energy and energy into and out of the batteries.
  Each extra meter (production, consumption) gets power and import and export totals; each
  battery its charge, power, health, temperature and state. With a battery, the inverter's own
  counter includes discharge, so solar energy is counted from solar power (DC power plus the
  battery's charging power), saved in plugin storage across restarts. A `connection` status
  sensor.
- **Services:** `solaredge.test_connection`.
- **Contract:** `lan:tcp:{config.host}:{config.port}`.
- **Verification:** unit tests of the register decoding, signs and totals; harness tests
  against a fake inverter (an inverter with a grid meter; a StorEdge inverter with a battery and
  a production meter, the counted solar total surviving a restart; Modbus TCP turned off; a
  wrong device ID; no address; the inverter going away). Written from SolarEdge's SunSpec
  technical note and StorEdge register map, and solaredge_modbus. **Not yet tried with a real
  inverter; the meter and battery signs are unverified.**
- **Next:** leader and follower inverters, battery and export controls. The SolarEdge cloud
  monitoring API was left out: it needs a key and updates every 15 minutes.

---

## 77. Tesla Powerwall (`powerwall`): functional

- **Transport:** the Tesla Backup Gateway 2's local API over HTTPS, self-signed and pinned on
  first use. `POST /api/login/Basic` as `customer` with the gateway password gives a token and
  `AuthCookie`/`UserRecord` cookies, sent with each request and renewed once when the gateway
  turns the session away. Each poll reads `/api/meters/aggregates` (power and lifetime Wh for
  site, solar, battery and load), `/api/system_status/soe`, `/api/system_status/grid_status`,
  `/api/operation` and `/api/system_status`; `/api/status` and `/api/site_info/site_name` once.
  A refused password isn't retried until the settings change (wrong tries lock sign-ins);
  HTTP 429 waits five minutes. Powerwall 3 has no local API: a 404 says so. Not found by
  itself: the gateway doesn't announce itself by mDNS.
- **Entities:** solar, grid (positive while drawing), home and battery (positive while
  discharging) power, charge and backup reserve as the Tesla app shows them (the gateway's
  figure in `gateway_percent`), stored energy and capacity, an enum grid status and operating
  mode, a `binary_sensor` that is on while the grid is up, and `total_increasing` kWh totals
  for solar, energy from and to the grid, home energy and energy into and out of the
  batteries. A `connection` status sensor.
- **Services:** `powerwall.test_connection`. The reserve and mode are read-only: the local API
  takes changes only from an installer sign-in.
- **Contract:** `lan:http:{config.host}`.
- **Verification:** unit tests of the readings and scaling; harness tests against a fake
  gateway (sign-in and every reading, an ended session, a wrong password not retried, locked
  sign-ins, a Powerwall 3, a grid outage, the gateway going away, missing settings). Written
  from tesla_powerwall, pypowerwall and community notes on the gateway API. **Not yet tried
  with a real gateway.**
- **Next:** setting the reserve and mode through Tesla's cloud, Powerwall 3.

---

## 78. Solar forecast (`forecast-solar`): functional

- **Transport:** internet HTTPS to `api.forecast.solar`: `GET /estimate/:lat/:lon/:dec/:az/:kwp`
  with `time=iso8601`, one request per array (the public API takes one plane per call), the
  location being `zone.home` rounded to two decimals. Reads `result.watts`,
  `watt_hours_period` (or the running `watt_hours`) and `watt_hours_day`, keyed by local time
  with its offset. The free plan allows 12 requests a rolling hour per address: refreshes are
  at least ten minutes per array apart (default hourly), `X-Ratelimit-Remaining: 0` or HTTP
  429 waits a whole `X-Ratelimit-Period` (or `Retry-After`/`X-Ratelimit-Reset`), failures back
  off from 15 minutes to three hours, and forecasts survive restarts with their age.
- **Entities:** forecast energy today (its `forecast` attribute holds the hourly forecast for
  today and tomorrow, which the Energy page draws) and tomorrow, power now (interpolated), the
  peak time today, and a connection sensor with the requests left.
  `forecast_solar.test_connection` checks it.
- **Why:** knowing tomorrow's sun helps plan when to run the dishwasher, charge the car or fill
  the battery, and the Energy page compares forecast with actual production.
- **Contract:** `network:http` to `api.forecast.solar`; `entities:read:zone.home`. Both
  optional; without either, the connection sensor says what is missing.
- **Verification:** unit tests on a real answer saved from the live API (Berlin, 2026-12-16)
  and harness tests against a fake Forecast.Solar (requests per array, totals and hourly
  attribute, power through the day, day change, restart, the request limit both ways, backoff,
  setup problems). Not yet tried over days against the live service.
## 79. Nuki smart locks and Openers (`nuki`): functional

- **Transport:** the official Nuki Bridge HTTP API (1.13) over LAN HTTP on port 8080. Every
  request carries `ts`, `rnr` and `hash` (SHA-256 of `ts,rnr,token`) instead of the API
  token, and a `(ts, rnr)` pair is never reused. The bridge answers one request at a time,
  so the plugin sends one at a time and reads only `/list` (never `/lockState`, which wakes
  each lock). Bridges are entered as a list (address, port, token); Find bridges asks
  `api.nuki.io/discover/bridges` and Runewatt's network scan.
- **Updates:** pushed when the optional `lan:listen:callback` permission is allowed and the
  server's address is set: the plugin registers `http://{address}:{port}/runewatt-nuki/{secret}`
  with `/callback/add`, accepts posts only from a configured bridge to that exact path,
  removes callbacks it registered for an old address, and still reads `/list` every five
  minutes. Otherwise it polls `/list` (30 s by default). A bridge that stops answering is
  tried again after 15 s, doubling to five minutes; its devices show unavailable after two
  failed reads.
- **Entities:** per Smart Lock or Smart Door (`lock-{nukiId}`) and Opener
  (`opener-{nukiId}`): a `lock` (`locked`, `unlocked`, `locking`, `unlocking`, `open`,
  `opening`, `jammed`), door sensor, battery %, battery low, charging, keypad battery low;
  per Opener a Last ring timestamp sensor and a `nuki_ring` event. Commands use
  `/lockAction` with `nowait=1` (lock, unlock, unlatch, or the Opener's electric strike) and
  are sent once. Continuous mode and Lock 'n' Go are deliberately not offered as switches.
- **Security:** `lock` is a sensitive domain (second tap in the web app, agents ask first,
  share links need their PIN). An optional unlock code (the lock's `code_format`) guards
  unlock and open, with a five-minute pause after five wrong codes. Tokens, codes and the
  callback secret are never logged or shown.
- **Verification:** unit tests of request signing and `/list` parsing; harness tests against
  a fake bridge that checks every hash and rejects reused nonces (locks and Openers, lock,
  unlock and unlatch sent once, a jammed lock, a refused token, a bridge that stops
  answering, a device out of reach, the unlock code, push callbacks and stale ones, polling
  without the listen permission). **Not yet tried with a real bridge.** Not yet: the
  encrypted token (`ctoken`), bridgeless Smart Lock 3.0 Pro/4.0 (use Matter), keypads as
  their own devices.

## 80. August / Yale Access smart locks (`august`): functional, unofficial cloud

- **Transport:** internet HTTPS to the August app API, which August doesn't publish; the
  endpoints and headers follow the open `yalexs` library. Sign-in is an email address or
  phone number and password (`POST /session` with a random install id); the first time,
  setup actions Send code and Verify code confirm the install with the code August sends.
  The token is kept in storage, renewed a week before it runs out, and a refused token signs
  in once more with the saved password. A refused password stops the plugin until the
  settings change.
- **Updates:** polled every two minutes by default (one minute to an hour): each lock's
  details and each house's activity feed. After a command the lock is read 5 and 15 seconds
  later and the feed after 30. Failures back off from the interval to 30 minutes (at least
  ten after a rate limit).
- **Entities:** per lock a `lock` (`changed_by`, `august_status`, `bridge_online`), a
  DoorSense door sensor, battery %, and a Last activity sensor ("Unlocked by Anna Smith
  (keypad)") that shows in the logbook; each new lock operation fires `august_activity`
  with `person`, `method`, `action` and `time`. Lock and unlock are sent once through the
  cloud (`PUT /remoteoperate`, asynchronous); an offline bridge, a busy bridge and no answer
  are told apart. Unlatch isn't offered.
- **Security:** as for every lock: the sensitive `lock` domain, an optional unlock code with
  a pause after five wrong codes, and no password, code or token in logs or attributes.
- **Contract:** `network:http` to `api-production.august.com` only.
- **Verification:** unit tests of sign-in outcomes, token expiry, lock and door states and
  activity parsing; harness tests against a fake cloud (a code sent by email, a wrong code,
  restart, new activity with names and events, an expired token, renewal, a jammed lock,
  lock and unlock sent once, an offline bridge, a silent cloud, rate limits, the unlock
  code, a wrong email). **Not yet tried with a real account or lock.** Yale Home accounts
  (outside the US) use another service and aren't supported.

## 81. Schlage Wi-Fi locks (`schlage`): functional, unofficial cloud

- **Transport:** internet HTTPS. Sign-in is Amazon Cognito `USER_SRP_AUTH` with the Schlage
  Home app's client in us-west-2 (the password never leaves Runewatt), renewed with
  `REFRESH_TOKEN_AUTH`, and a fresh sign-in only when that is refused. Then the Schlage app
  API (`api.allegion.yonomi.cloud/v1`, unpublished; endpoints follow the open `pyschlage`
  library) with the access token and the app's API key.
- **Updates:** polled every minute by default (30 s to an hour): all locks in one request,
  then each lock's log. A refused token is renewed and the request sent once more. After a
  command everything is read again 5 and 20 seconds later. Failures back off from the
  interval to 30 minutes.
- **Entities:** per lock a `lock` (`locked`, `unlocked`, `locking`, `unlocking`, `jammed`
  for lock states 2 and 4; unavailable while the lock is off its Wi-Fi; `changed_by`), battery %,
  and a Last activity sensor with the person's or access code's name that shows in the
  logbook; each new log entry (lock operations, jams, forced entry, a keypad disabled after
  wrong codes) fires `schlage_activity`. Access codes are read only to name keypad entries,
  and only their names are kept. Wi-Fi locks are written with `PUT devices/{id}`; locks
  behind a bridge get the `changelockstate` command with the lock's key and the account id.
- **Security:** as for every lock, plus the account's email never appears in attributes or
  logs.
- **Contract:** `network:http` to `api.allegion.yonomi.cloud` and
  `cognito-idp.us-west-2.amazonaws.com`.
- **Verification:** unit tests of device, lock state and log parsing and the SRP helpers;
  harness tests against a fake cloud whose Cognito checks the SRP proof against a password
  verifier (sign-in and restart, log entries named by user and access code, an expired
  token, renewal, a revoked sign-in, a changed and a wrong password, a jammed lock, lock
  and unlock sent once, a lock behind a bridge, an offline lock, a cloud that stops
  answering, the unlock code). **Not yet tried with a real account or lock.** Not yet:
  door sensors, auto-lock and keypad settings.
## 82. Roborock (`roborock`): functional

- **Transport:** Roborock's local protocol on LAN TCP 58867. The "1.0" framing encrypts each
  payload with AES-128-ECB under md5 of a scrambled timestamp, the device's local key and a
  salt; the newer "L01" framing uses AES-GCM keyed by sha256, with nonces swapped in a hello
  handshake. Every message ends in a CRC32. The plugin tries 1.0 first and falls back to L01.
  Commands are JSON-RPC in data point 101, answered in 102; robots also push status changes.
  Robots announce themselves on UDP 58866 (an AES-ECB encrypted JSON with duid and address).
- **Setup:** the local key is read from the Roborock account: the region lookup, an emailed
  one-time code (`roborock.send_code`, then `roborock.sign_in` with the code), and the home's
  devices with their local keys and room names over Hawk-signed requests. The session is
  kept; a refused key reads the account again at most every 30 minutes. Without the account,
  robots are entered as a list of objects (name, device id, address, local key); the README
  says where the key can be found.
- **Control is local only.** There is no cloud fallback: Roborock's cloud control is MQTT on
  the internet, which a plugin can't reach.
- **Entities:** per robot, a `vacuum` (`cleaning`, `docked`, `returning`, `idle`, `paused`,
  `error`; `fan_speed` from `set_custom_mode` codes `quiet`, `balanced`, `turbo`, `max`,
  `max_plus`; `segments` from `get_room_mapping`), battery, status and error enum sensors
  (the robot's number kept in a `code` attribute), cleaning area and time, and main brush, side
  brush, filter and sensor life left (%, with `hours_used`). A `connection` status sensor.
- **Services:** `start` (resumes a paused room or zone clean), `pause`, `stop`,
  `return_to_base`, `locate`, `clean_spot`, `set_fan_speed`, and `clean_area` through
  `app_segment_clean`, refused when the room list changed since the areas were assigned.
  `roborock.send_code`, `sign_in`, `refresh_devices` and `test_connection` are the Setup
  panel's buttons.
- **Verification:** native unit tests of both framings, the CRC, the discovery decoder, the
  account signing and the status codes; harness tests against a fake robot and a fake
  Roborock cloud (both framings, a wrong local key, robot errors and missing methods, a robot
  going offline, the emailed-code sign-in, a wrong or expired code, a robot added again with
  a new key). **Not yet tried with a real robot or the live Roborock cloud.** Not yet: maps,
  B01 and A01 robots.

## 83. iRobot Roomba and Braava (`roomba`): functional

- **Transport:** MQTT 3.1.1 over TLS on LAN port 8883, with the robot's BLID as client id and
  user name and its local password. Robots use self-signed certificates, so the first one
  seen is pinned. The robot reports its state on `$aws/things/<blid>/shadow/update`
  (`state.reported`, merged object by object; QoS 1 messages are acknowledged); commands go
  to `cmd` and settings to `delta`. A quiet connection gets PINGREQ after 30 seconds.
  Discovery broadcasts `irobotmcs` on UDP 5678 (robots entered by address are asked
  directly), and robots answer with their BLID, name, model and firmware.
- **Password:** with the robot on its dock and its Home button held until it plays a tone,
  `roomba.get_password` asks it over TLS 8883 for the password. Models that only give it
  through the cloud say so, and then the iRobot account is used: endpoint discovery, a Gigya
  `accounts.login`, and iRobot's `v2/login`, which lists the robots with their passwords.
  Saving an account reads it by itself; a refused password reads it again at most every 30
  minutes. BLID and password can also be entered by hand.
- **Entities:** per robot, a `vacuum` (`cleaning`, `docked`, `returning`, `idle`, `paused`,
  `error`; `fan_speed` `automatic`, `eco`, `performance` from `carpetBoost` and `vacHigh`
  where the robot reports them; `segments` once rooms are known), battery, status and error
  enum sensors, a bin full binary sensor, mission time and area, lifetime cleaning hours and
  missions. A `connection` status sensor. Roombas report no consumable wear locally, so there
  are no filter or brush sensors.
- **Services:** `start` (resumes when paused), `pause`, `stop`, `return_to_base` (a cleaning
  robot is paused first, then sent to dock), `locate` (`find`), `set_fan_speed`, and
  `clean_area` for rooms learned from cleanings started in the iRobot app (`lastCommand`
  with `pmap_id`, `regions` and `user_pmapv_id`, named "Room 5" or "Zone 2"), forgotten when
  their map is gone. `roomba.get_password`, `read_account` and `test_connection` are the
  Setup panel's buttons.
- **Verification:** native unit tests of MQTT framing, discovery and password answers, state
  merging, room learning and the codes; harness tests against a fake robot and a fake iRobot
  cloud (password from the Home button, controls, reports, QoS 1, room cleaning, a wrong
  password, another client connected, a cloud-only robot, account mistakes). **Not yet tried
  with a real robot or the live iRobot cloud.** Some older firmware only offers TLS ciphers the
  host doesn't support. Not yet: maps and room names.

## 84. Tesla cars (`tesla`): functional

- **Transport:** Tesla's Fleet API over HTTPS. The owner registers their own developer app
  on developer.tesla.com (Tesla bills each app for its requests) with their Runewatt's
  public host name as its Allowed Origin. The plugin makes the app's P-256 key pair and
  keeps it in plugin storage; the server answers
  `GET /.well-known/appspecific/com.tesla.3p.public-key.pem` from that storage without a
  sign-in, only while the plugin is enabled (it holds only the public key), so Tesla can
  check the domain. **Register with Tesla** takes a partner token (`client_credentials`) and
  registers the domain in North America and Europe (`POST /api/1/partner_accounts`), then
  compares Tesla's copy of the key. Sign-in is the Authorization Code flow with PKCE and the
  client secret at `fleet-auth.prd.vn.cloud.tesla.com`; the owner pastes the address the
  browser lands on (default `http://localhost:8888/callback`) into a password field.
  Refresh tokens are single-use and are saved before the new access token is used. The
  region comes from the token's `ou_code` or `GET /api/1/users/region`, and a `421` is
  followed to the region it names. China's Fleet API is not supported.
- **Polling:** the free car list every minute, which says whether each car is awake.
  Polling never wakes a car: a sleeping car gets the free `vehicle_data_cached` every 15
  minutes; an awake car one billed `vehicle_data` (with `location_data`) when it wakes, then
  every 5 minutes (1 to 60) while driving, charging or running its climate and every 30
  minutes otherwise, with the free cache every 2 minutes in between; a `408` (asleep) is not
  retried. At most two reads per poll; `429` is waited out for its `Retry-After`. Billed
  requests are counted per day in the `connection` sensor's `billed_today`.
- **Commands:** queued and carried out on timers (a service call never waits for a car):
  a sleeping car is woken first (`wake_up`, up to 90 seconds), then the command goes out.
  `fleet_status` says whether a car needs signed commands and whether Runewatt's key is on
  it (kept an hour, five minutes while the key is missing). Signed commands use Tesla's
  vehicle command protocol over `signed_command`: a session info handshake per domain
  (VCSEC for locks and trunks; infotainment for the rest), ECDH and
  SHA-1 for the session key, HMAC-SHA256 for VCSEC and AES-GCM with a readable prefix for
  infotainment when the car offers it, counters and expiry from the car's clock, and the
  car's encrypted answer checked and opened. An out-of-step counter or a busy car is retried
  once with the car's own session info; a honk, flash or trunk that may have run is not.
  Older cars take the REST commands, chosen from `fleet_status`, a `403` naming the
  protocol, or a `422` to a signed command. Unknown key (fault 3) sends the status to
  `needs_pairing` with the `https://tesla.com/_ak/<domain>` link. The car is read again 20
  seconds after a command.
- **Entities:** per car (unique ids `{VIN}-{key}`): battery, range (in the car's distance
  units), charging state, charging power, inside and outside temperature, odometer, four
  tire pressures, car state and last command sensors; plugged in, doors, windows, trunk,
  frunk and charge port binary sensors; a location `device_tracker`; a `lock`; a `climate`;
  charging and Sentry Mode switches; charge limit and charging current numbers; honk, flash,
  open charge port, trunk, frunk, wake up and refresh buttons; a software `update`. A
  `connection` status sensor on a Tesla account device.
- **Services:** `tesla_fleet.register`, `authorize`, `finish`, `pairing_link`,
  `show_public_key` and `test_connection` (the Setup panel's buttons).
- **Contract:** `network:http` with the allowlist `fleet-auth.prd.vn.cloud.tesla.com`,
  `fleet-api.prd.na.vn.cloud.tesla.com` and `fleet-api.prd.eu.vn.cloud.tesla.com`; optional
  `entities:read:zone.*`. The well-known route is in the server, fixed to this plugin's id and
  one storage key; it needs Runewatt reachable from the internet over HTTPS (Cloudflare
  Tunnel, Pangolin or a reverse proxy; Tailscale alone is private).
- **Verification:** native unit tests of the protobuf messages, the signer against the test
  vectors in Tesla's protocol description (session key, HMAC and AES-GCM tags, response
  decryption), command payloads, vehicle data parsing and the cost policy; harness tests
  against a fake Fleet API and a fake car that does its half of the ECDH handshake and checks
  every signature and counter (sign-in and region, a `421`, a sleeping car never woken by
  polling, a single-use refresh after a `401`, a signed command waking the car, an unpaired
  car and a key removed later, plain-command cars, domain registration in both regions).
  **Not yet tried with a real Tesla account or car.** Whether Tesla accepts a `localhost`
  redirect for a Fleet API app is unverified. Not yet: Fleet Telemetry (it needs a server
  with its own certificate the car connects to), installing software updates, seat heaters,
  scheduled charging, windows, Fleet API China, translations other than English.

---

## Contract gaps found while building these

| Gap | Who needs it | Proposal |
|---|---|---|
| LAN HTTP/HTTPS, raw TCP/TLS, discovery | JVC, Sonos, PowerView, Hue, UniFi, Lutron, Zigbee, ratgdo/ESPHome, Z-Wave | `runewatt:lan@0.1.0` (implemented in `crates/runewatt-lan`, shared by the server and the harness) |
| Long-lived streams / push | Hue SSE, Lutron LEAP, UniFi ws, ESPHome, MQTT | drain-on-timer now; async reads in the draft `runewatt:lan@0.2.0-draft` ([wasi-0.3-plan.md](wasi-0.3-plan.md)) |
| Inbound callbacks | Sonos GENA, Alexa skill, webhooks | from the LAN: the `listener` interface (done, used by `homekit-bridge`); from the internet: not designed yet |
| UDP broadcast / WoL | Samsung TV power-on, LIFX/WiZ-style devices | WoL: `wake` interface (done); general UDP: `runewatt:udp@0.1.0` (done) |
| Shared MQTT | Zigbee2MQTT, ratgdo-MQTT, Tasmota… | host `runewatt:mqtt` interface |
| Key storage | Lutron client certs, tokens | `keystore` interface (done for keys/certs; tokens still in storage) |
| Media relay | Subsonic (playing), any plugin whose media addresses carry credentials | `runewatt:media-relay@0.1.0` (done): `publish(source, ttl, suffix)` returns a short-lived, unguessable Runewatt address that streams the source server-side under the plugin's own grants (Range passed through, audio/image only, no redirects); `revoke(url)` |
| Modbus in discovery probes | SolarEdge | `probe` discovery speaks HTTP only, so SolarEdge inverters are suggested by router maker name; a Modbus TCP probe (read the SunSpec `SunS` marker at 40000) would find them by themselves |
| Serial/USB | EnOcean, Insteon, RS-485 meters | `runewatt:serial@0.1.0` (done; no plugin uses it yet). Zigbee and Z-Wave sticks go through Zigbee2MQTT and Z-Wave JS, run by Runewatt (radios.md) |
