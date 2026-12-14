# X-Sense

`runewatt.xsense` brings X-Sense Wi-Fi water leak detectors into Runewatt: the SWS51 leak
sensors and the SBS50 base station they pair with, sold together as the SWS54 kit. Each
sensor gets a moisture sensor that turns on when it gets wet, so automations can close a
valve, turn on lights or notify everyone.

## Setup

1. Set up the base station and the leak sensors in the X-Sense app.
2. Best: create a second X-Sense account and share the devices with it from your main
   account in the X-Sense app. X-Sense allows one app sign-in per account, so signing in
   here with your main account can sign the X-Sense app out on your phone.
3. Install the plugin, allow its internet permission, enter that account's email and
   password, and save. **Test connection** signs in and reads everything again.

A wrong password, an unknown email or a password changed later shows **Needs setup** with
what to fix; the plugin then stops trying until the settings change, so it never locks the
account with repeated attempts.

## What you get

For each leak sensor (a device under its base station):

| Entity | Unique id | Notes |
|---|---|---|
| Water leak (`binary_sensor`, moisture) | `{serial}-leak` | `on` when wet. Attributes: `silenced` (alarm silenced from the app or here), `end_of_life`. |
| Battery (`sensor`, %) | `{serial}-battery` | The sensor reports 0–3 bars, shown as 0, 33, 67 or 100 %. |
| Online (`binary_sensor`, connectivity) | `{serial}-connectivity` | Whether the base station still hears the sensor. |
| Signal to base station (`sensor`, enum) | `{serial}-signal` | `no_signal`, `weak`, `moderate`, `good`. |
| Self-test (`button`) | `{serial}-test` | Makes the sensor sound its test alarm. |
| Silence alarm (`button`) | `{serial}-silence` | Silences a sounding alarm, as the app's button does. |

For each base station: Online (`{serial}-connectivity`) and Wi-Fi signal in dBm
(`{serial}-wifi_signal`, off by default). A `connection` sensor shows whether the cloud is
reachable, with the error when it isn't.

Unique ids are serial numbers, so renaming a sensor or the base station in the X-Sense app
never makes a new entity. While a sensor or its base station is offline, its readings are
unavailable rather than a stale "dry".

## Updates: pushed, with polling as a fallback

The plugin keeps a connection to the X-Sense cloud open and gets each base station report
as the station sends it, so a leak shows within a second or two. Everything is also read
again every five minutes and right after each reconnect, in case a change was missed. The
station and sensor list is read every five minutes too, which is how sensors added later
appear, and how a base station going offline is noticed. The base station still sounds its
own alarm, and the X-Sense app still notifies you, at once.

If the connection can't be made or drops, the plugin polls the base station's report every
30 seconds by default (**Refresh every**, 15 seconds to an hour), so a leak then shows
within that time, and tries to connect again after 15 seconds, then twice as long each
time, up to 10 minutes. The `connection` sensor's attributes say which is in use:
`updates` is `push` or `polling`, `poll_seconds` is how often everything is read right now,
and `push_error` says why the connection isn't up. After a cloud failure the next read
waits twice the interval, then four times, up to 15 minutes.

## Network permission

`network.allow` is `*.x-sense-iot.com` and `cognito-idp.us-east-1.amazonaws.com`:

- `api.x-sense-iot.com` is the X-Sense app API.
- `{region}.x-sense-iot.com` is the AWS IoT device-shadow host for the region the account's
  house is in (for example `us-east-1`); X-Sense names it per house, so the plugin can't
  know it in advance. The wildcard covers only X-Sense's own domain, and the region name is
  checked to be a plain AWS region before it is used in a host name. The same host takes
  the live-update connection. A house's `mqttServer` is used instead only if it is also
  under `x-sense-iot.com`, so no other host is needed.
- `cognito-idp.us-east-1.amazonaws.com` is the Amazon Cognito sign-in service X-Sense uses.
  Manifest host patterns can't put a wildcard in the middle of a name, and allowing all of
  `*.amazonaws.com` would be far too broad, so only the region X-Sense signs in from today
  is allowed. If X-Sense ever moves sign-in elsewhere, the plugin says so instead of failing
  quietly.

## How the X-Sense cloud works

The kit has no documented local interface: the SBS50 talks to X-Sense's cloud, and the app
and this plugin read it from there. What follows was worked out from public protocol notes by owners of these devices, captures of
the app's traffic, and Amazon's documentation of Cognito, SigV4 and AWS IoT shadows.

### App API

Every request is a JSON `POST` to `https://api.x-sense-iot.com/app`. Besides its own
parameters the body carries `clientType` (`"1"`), `appVersion`, `appCode` (an app build
number), `bizCode` (which request it is) and `mac`. `mac` is the MD5 hex digest of the
request's parameter values in the server's order (strings as they are, string lists
flattened, anything else as compact JSON) followed by the app client secret. A request
before sign-in sends the placeholder `abcdefg` instead. Signed-in requests send the Cognito
access token, bare, in `Authorization`. Replies are `{"reCode": 200, "reData": ...}` on
success, otherwise an `errCode` and `reMsg`; `10000008` and `10000020` mean the session
ended, `10000998` that `mac` didn't match.

| bizCode | Signed in | Parameters (in order) | Returns |
|---|---|---|---|
| `101001` | no | none | Cognito `clientId`, `clientSecret`, `userPoolId`, `cgtRegion` |
| `101003` | yes | `userName` (the email) | temporary AWS keys: `accessKeyId`, `secretAccessKey`, `sessionToken`, `expiration` |
| `102007` | yes | `utctimestamp` (`"0"`) | houses: `houseId`, `houseName`, `houseRegion`, `mqttRegion`, `mqttServer` |
| `103007` | yes | `houseId`, `utctimestamp` | `stations`: `stationSn`, `stationName`, `category` (`SBS50`), `onLine`, and `devices` with `deviceSn`, `deviceName`, `deviceType` (`SWS51`) |

The client secret from `101001` is base64; the usable secret is the decoded bytes without
the first four and the last one. It is fetched at run time, so nothing secret ships with
the plugin.

### Sign-in

Amazon Cognito in the pool's region (`us-east-1`), with the app client from `101001`:

1. `InitiateAuth` with `AuthFlow` `USER_SRP_AUTH`: the email as `USERNAME`, the SRP public
   value `SRP_A`, and `SECRET_HASH` (base64 HMAC-SHA256 of username + client id, keyed with
   the client secret).
2. Cognito answers with the `PASSWORD_VERIFIER` challenge: `SALT`, `SRP_B`, `SECRET_BLOCK`,
   and the account's internal user name (a UUID) as `USERNAME` and `USER_ID_FOR_SRP`.
3. `RespondToAuthChallenge` with that user name, a `TIMESTAMP` such as
   `Thu Jan 1 00:00:00 UTC 2026` (day of month not zero-padded), the secret block, and
   `PASSWORD_CLAIM_SIGNATURE`: HMAC-SHA256, keyed with the SRP session key, of the pool name
   (the part of the pool id after `_`), the user id, the decoded secret block and the
   timestamp. The session key comes from SRP-6a over the 3072-bit group of RFC 3526
   (g = 2, SHA-256, `x` from the salt and SHA-256 of pool name + user id + `:` + password)
   and HKDF with the info string `Caldera Derived Key`. The password is trimmed and cut to
   50 characters, as the app does.

Cognito returns an access token (an hour), an ID token and a refresh token. The account's
numeric X-Sense id, which commands carry, is the `user_id_code` claim of the ID token. The
plugin renews the access token with `REFRESH_TOKEN_AUTH` a minute before it ends, or when
the app API says the session ended, and signs in with the password again only if the
refresh token is refused. Sessions are stored, tied to the email and password they came
from, so a restart doesn't sign in again.

### Device shadows

Each base station is an AWS IoT thing named `SBS50{station serial}`, at
`https://{mqttRegion}.x-sense-iot.com`. Requests are signed with AWS Signature Version 4
(service `iotdata`, the house's region, the temporary keys from `101003` with their session
token, content type `application/x-amz-json-1.0`). Refused keys are fetched again once.

- `GET /things/SBS50{sn}/shadow?name=2nd_mainpage` (older firmware: `mainpage`) is the
  station's latest report. `state.reported` has the station's `wifiRSSI` and `onLine`, and
  `devs`, the paired sensors, either as an object keyed by serial number or as a list whose
  entries carry the serial (`deviceSn` and similar). Some firmware nests a sensor's values in
  a `status` object.
- An SWS51's entry has `alarmStatus` (above 0 when wet), `muteStatus` (0 while a sounding
  alarm is silenced), `batInfo` (0–3), `rfLevel` (0–3), `online` (`"1"`/`"0"`) and
  `isLifeEnd`. Values may come as strings or numbers.
- Commands set `state.desired` with `POST` to a named shadow, carrying `deviceSN`,
  `stationSN`, `userId` (the `user_id_code`), `time` and `shadow`:
  - self-test: shadow `2nd_selftest_{sensor serial}`, `shadow` `waterSelfTest`, `time` in
    epoch milliseconds;
  - silence: shadow `2nd_appwater`, `shadow` `appWater`, `time` as UTC `yyyyMMddHHmmss`,
    plus `silenceTime` `""` and `setType` `"0"`.

### Live updates

The app gets shadow changes pushed over MQTT 3.1.1 on a WebSocket to AWS IoT, and so does
the plugin:

- The URL is `wss://{mqttServer or mqttRegion host}/mqtt`, presigned with SigV4 in the
  query string: service `iotdata`, the house's region, `X-Amz-SignedHeaders=host`, the
  SHA-256 of an empty payload, and the session token appended after the signature
  (`X-Amz-Security-Token`), as AWS IoT expects. The WebSocket subprotocol is `mqtt`.
- `CONNECT` with a clean session, a random client id, keep-alive 60 seconds, the user name
  `?SDK=iOS&Version=2.26.5` and an empty password.
- `SUBSCRIBE` at QoS 1 to `$aws/things/SBS50{sn}/shadow/name/+/update` (a station's report
  arrives as a partial `state.reported` on `2nd_mainpage`, merged into the last full one)
  and `$aws/events/presence/+/SBS50{sn}` (the station connecting or disconnecting, which
  triggers a fresh read of the station list). QoS 1 messages are acknowledged.
- A `PINGREQ` after 45 quiet seconds; no answer in 20 seconds counts as a dropped
  connection. One connection per host carries every station there.
- The presigned URL is only good while the temporary keys from `101003` are, so the plugin
  fetches new keys and reconnects five minutes before they end, and at least once a day.

The shadow is written by the base station, so it can't say when the station itself went
offline; the station list's `onLine` can, and the plugin treats the station as offline if
either says so.

## Not yet verified

The plugin was built from the protocol above and tested against a simulated X-Sense cloud
that checks the SRP proof, every app API signature and every SigV4 signature. It has not yet
been tried with a real X-Sense account and kit. Worth checking on first real use:

- whether Cognito accepts the documented refresh `SECRET_HASH` (the plugin also tries the
  form the app has been seen sending, then signs in again if both are refused);
- the self-test and silence commands on current firmware;
- how quickly `onLine` in the station list follows a base station losing power.
- the live-update connection: the house's `mqttServer` value, that AWS IoT accepts the
  presigned URL with the `iotdata` service name, and which shadow a leak arrives on (any
  shadow update other than the station report triggers a read two seconds later).

Other X-Sense devices that pair with the same base station (smoke, CO and heat alarms) are
not shown yet.
