# Tesla

`runewatt.tesla` brings Tesla cars into Runewatt through Tesla's official
[Fleet API](https://developer.tesla.com/docs/fleet-api/getting-started/what-is-fleet-api):
charge, range, location, climate, locks, doors and windows, Sentry Mode, software updates,
odometer and tire pressures, and commands to lock, unlock, run the climate, charge, honk,
flash and open the charge port and trunks.

**Status: new, and tested only against fakes.** Every request shape, the sign-in, the
regions, the domain registration and the vehicle command protocol (handshake, HMAC and
AES-GCM signing, encrypted answers) are built from Tesla's published documentation and
reference code, and checked against the protocol description's test vectors and a fake
Fleet API and car in the plugin harness. It has not yet been run against a real Tesla
account or car. Reports are welcome.

## What it takes

Tesla gives the Fleet API only to a developer app that is registered to a domain, and
proves the domain is yours by fetching the app's public key from it. So, unlike most cloud
integrations, this one needs:

- **Runewatt reachable from the internet over HTTPS** at a host name of yours, like
  `home.example.com`. Cloudflare Tunnel, Pangolin or your own reverse proxy all work
  ([docs/remote-access.md](../../docs/remote-access.md)). Tailscale on its own is private,
  so Tesla can't reach it. Runewatt answers one extra public address while this plugin
  runs: `/.well-known/appspecific/com.tesla.3p.public-key.pem`, which holds only the
  public key. Everything else still asks for a sign-in.
- **A Tesla developer account with a payment method.** Tesla bills each request (see
  [Costs](#costs)). A $10 monthly credit covers a car polled the way this plugin does.

Runewatt makes the app's key pair itself (P-256) and keeps the private key in the plugin's
storage. It never leaves Runewatt.

## Setup

1. Make Runewatt reachable at `https://home.example.com` (your host name). Once the plugin
   is installed, `https://home.example.com/.well-known/appspecific/com.tesla.3p.public-key.pem`
   should show a `-----BEGIN PUBLIC KEY-----` block.
2. On [developer.tesla.com](https://developer.tesla.com), sign in with your Tesla account
   and create an application for the Fleet API:
   - **Allowed Origin:** `https://home.example.com`
   - **Redirect URI:** `http://localhost:8888/callback` (the default here), or an HTTPS
     address of yours, entered under **Redirect URI** in Settings too
   - **Scopes:** vehicle information, vehicle location, vehicle commands, vehicle
     charging management
   - Add a payment method under **Billing**.
3. In the plugin's Settings, enter the app's **Client ID** and **Client Secret**, your host
   name under **Public domain**, and save. Choose **Register with Tesla**. The connection
   sensor's `registration` attribute shows how it went in each region (North America and
   Europe) within a few seconds. Tesla fetches the public key during this step, so the
   address in step 1 must work by then.
4. Choose **Start sign-in**, open the Tesla link and allow access. The browser then goes
   to the redirect address, which doesn't need to load: copy the whole address from the
   address bar, paste it into **Callback URL**, save, and choose **Finish sign-in** within
   10 minutes. The cars appear within a minute.
5. For commands, add Runewatt's key to each car: choose **Add key to car**, open the link
   (`https://tesla.com/_ak/home.example.com`) on the phone with the Tesla app, approve it,
   and tap your key card on the car's center console. Reading the car works without it.

**Test connection** lists the account's cars and says, for each, whether it needs signed
commands and whether Runewatt's key is on it.

Whether Tesla accepts a `localhost` redirect address for a Fleet API app has not been
checked against a real account. If it doesn't, register an HTTPS address of yours (it
doesn't have to serve anything) and enter it under **Redirect URI**.

## What you get

For each car (a device named as in the Tesla app; unique ids start with the VIN):

| Entity | Unique id | Notes |
|---|---|---|
| Battery (`sensor`, %) | `{vin}-battery` | |
| Range (`sensor`) | `{vin}-range` | In the car's own units (km or mi); `estimated` attribute. |
| Charging (`sensor`, enum) | `{vin}-charging_state` | `charging`, `complete`, `stopped`, `disconnected`, `starting`, `no_power`. |
| Charging power (`sensor`, kW) | `{vin}-charger_power` | |
| Inside / outside temperature (`sensor`, °C) | `{vin}-inside_temperature`, `{vin}-outside_temperature` | Runewatt converts for display. |
| Odometer (`sensor`) | `{vin}-odometer` | |
| Tire pressures (`sensor`, diagnostic) | `{vin}-tire_pressure_front_left` and the other three | bar or psi, as the car shows. |
| Car state (`sensor`, diagnostic) | `{vin}-vehicle_state` | `online` (awake), `asleep`, `offline`. |
| Last command (`sensor`, diagnostic) | `{vin}-last_command` | `queued`, `waking`, `sending`, `done`, `failed`, with `command` and `detail`. |
| Plugged in, doors, windows, trunk, frunk, charge port (`binary_sensor`) | `{vin}-plugged_in`, `{vin}-doors`, ... | Doors and windows have one attribute per door or window. |
| Location (`device_tracker`) | `{vin}-location` | Latitude, longitude, heading and speed; home, away or a zone. |
| Lock (`lock`) | `{vin}-lock` | |
| Climate (`climate`) | `{vin}-climate` | On/off and the cabin temperature. |
| Charging, Sentry Mode (`switch`) | `{vin}-charging`, `{vin}-sentry_mode` | |
| Charge limit (%), charging current (A) (`number`) | `{vin}-charge_limit`, `{vin}-charging_amps` | Ranges from the car. |
| Honk, flash lights, open charge port, open trunk, open frunk, wake up, refresh (`button`) | `{vin}-honk`, ... | On a car with a powered trunk, Tesla's trunk command also closes an open trunk. |
| Software update (`update`) | `{vin}-software_update` | Shows a waiting update and its progress. Installing it from here isn't offered yet. |

A `connection` sensor on the **Tesla account** device shows the sign-in, registration and
pairing state, the public key's address, the pairing link and `billed_today` (requests and
US dollars at Tesla's prices).

Services in the `tesla_fleet` domain: `register`, `authorize`, `finish`, `pairing_link`,
`show_public_key` and `test_connection`.

## How it reads, and what it costs

Tesla bills **data requests** at 500 per dollar, **commands** at 1,000 per dollar and
**wakes** at 50 per dollar, after a $10 monthly credit
([billing and limits](https://developer.tesla.com/docs/fleet-api/billing-and-limits)).
Polling never wakes a car:

- Every minute the plugin reads the account's car list, which is free and says whether each
  car is awake.
- A **sleeping** car is read from Tesla's free cache (what the car last reported) every 15
  minutes. The cache has no location, so the tracker keeps the place from the last full
  read.
- An **awake** car gets one billed full read when it wakes, one every 5 minutes while it
  drives, charges or runs its climate (**Full read while busy** in Settings), one every
  30 minutes otherwise, and the free cache in between.
- After a command, the car is read once more 20 seconds later.

A car that sleeps most of the day and drives an hour costs a few cents a day. Only a
command, or the **Wake up** button, wakes a sleeping car (a billed wake each time). Tesla's
rate limits (60 reads, 30 commands and 3 wakes a minute per car) are respected, and a
`Retry-After` is waited out.

## Commands

Service calls queue the command and return at once; a timer carries it out one step at a
time, so a slow car never holds up Runewatt. The `last_command` sensor follows it. A
sleeping car is woken first (it gets 90 seconds to come online).

Most cars made since 2021, and all cars on recent software, take only commands signed with
a key on the car's key list
([virtual keys](https://developer.tesla.com/docs/fleet-api/virtual-keys/overview)).
For those the plugin opens a session with the part of the car that runs the command
(VCSEC for locks and trunks, infotainment for the rest), signs the command with Runewatt's
key (HMAC-SHA256, or AES-GCM with the command's name left readable when the car supports
it), and checks the car's encrypted answer, as the
[vehicle command protocol](https://github.com/teslamotors/vehicle-command/blob/main/pkg/protocol/protocol.md)
describes. Older cars that still take the plain REST commands get those. Tesla's
`fleet_status` says which a car needs; a `403` asking for the protocol, or a `422` turning
it down, switches over by itself.

A car without the key answers "unknown key": the connection sensor shows **Waiting for
sign-in or key** with the pairing link, and commands fail with that link in their detail
until the key is added. A busy car, or one whose session went out of step, gets the command
once more with the car's fresh session state; a honk or flash that may have run isn't
repeated.

## Regions

North America and Asia-Pacific use `fleet-api.prd.na.vn.cloud.tesla.com`; Europe, the
Middle East and Africa use `fleet-api.prd.eu.vn.cloud.tesla.com`. The plugin takes the
region from the sign-in token, asks `users/region` when the token doesn't say, and follows
a `421` answer to the right one. China's Fleet API is separate and not supported.

## Network permission

`network:http` to exactly `fleet-auth.prd.vn.cloud.tesla.com` (sign-in and tokens) and the
two Fleet API hosts above. Optional `entities:read:zone.*` shows a car in your zones.

## Not yet

- **Fleet Telemetry** (streamed signals, much cheaper than polling for busy cars). It needs a
  server with its own TLS certificate that the car connects to, which a home install can't
  assume.
- Installing a software update, seat and steering wheel heaters, defrost, scheduled
  charging and departure, windows, HomeLink, and the charging history endpoints.
- Fleet API China.
- Translations other than English.

## Sources

- Tesla Fleet API: [what it is](https://developer.tesla.com/docs/fleet-api/getting-started/what-is-fleet-api),
  [conventions and regions](https://developer.tesla.com/docs/fleet-api/getting-started/conventions),
  [authentication](https://developer.tesla.com/docs/fleet-api/authentication/overview),
  [third-party tokens](https://developer.tesla.com/docs/fleet-api/authentication/third-party-tokens),
  [partner tokens](https://developer.tesla.com/docs/fleet-api/authentication/partner-tokens),
  [partner endpoints](https://developer.tesla.com/docs/fleet-api/endpoints/partner-endpoints),
  [vehicle endpoints](https://developer.tesla.com/docs/fleet-api/endpoints/vehicle-endpoints),
  [vehicle commands](https://developer.tesla.com/docs/fleet-api/endpoints/vehicle-commands),
  [virtual keys](https://developer.tesla.com/docs/fleet-api/virtual-keys/developer-guide),
  [best practices](https://developer.tesla.com/docs/fleet-api/getting-started/best-practices),
  [billing and limits](https://developer.tesla.com/docs/fleet-api/billing-and-limits),
  [Fleet Telemetry](https://developer.tesla.com/docs/fleet-api/fleet-telemetry).
- [teslamotors/vehicle-command](https://github.com/teslamotors/vehicle-command): the
  protocol description (`pkg/protocol/protocol.md`), its test vectors, the protobuf
  definitions and the reference signer and verifier (`internal/authentication`).
