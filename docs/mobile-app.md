# Home Assistant's phone apps

Home Assistant's apps for iPhone and Android work with Runewatt. Sign in with your Runewatt
username and password, and the phone shares its battery, steps, Wi-Fi network and dozens of other
sensors, plus where it is, as entities that automations, dashboards and history use like any
other.

## Adding a phone

1. Give the person an account with a password (Settings › Accounts, docs/accounts.md).
2. Install **Home Assistant** from the App Store or Google Play.
3. In the app, enter your Runewatt address by hand (it doesn't find Runewatt by itself):
   `http://192.168.1.20:8123` at home, or your https address for use away from home
   (docs/remote-access.md).
4. Sign in with the username and password. The app registers the phone and asks which sensors
   and permissions to turn on (location, activity, ...).

The phone appears in **Settings › This device › Phone apps**. Each person sees their own phones;
an admin sees everyone's.

## What you get

- **A device** named after the phone, with Home Assistant's `mobile_app` platform.
- **`device_tracker.<phone>`**: `home`, the name of a zone it's in, or `not_home`, worked out
  from its GPS position and accuracy (the nearest zone it's in; the smaller one when two are as
  near). Its attributes hold `latitude`, `longitude`, `gps_accuracy`, `battery_level`,
  `altitude`, `speed`, `course` and `vertical_accuracy`. When the app names the zone itself
  (`location_name`), that's the state.
- **`sensor.<phone>_<sensor>`** and **`binary_sensor.<phone>_<sensor>`** for each sensor the app
  registers: battery level and state, charging, steps, Wi-Fi network, next alarm, and so on.
  Units, device classes and icons come from the app. Battery temperatures follow the home's units
  (docs/core.md, Temperature units).
- A sensor turned off in the entity's settings stops being sent: the app reads which ones are off
  from the server.
- After a restart, every sensor and the tracker come back with their last values at once, not
  as `unavailable`.
- **`notify.mobile_app_<phone>`** sends the phone notifications (below).
- The tracker joins the account's **person** (docs/people.md), so `zone.home` counts them.

## The app's screens

The app shows Runewatt's web app, signed in with the app's own session: no second sign-in.
Signing out in Runewatt's screens signs the app out, and it asks you to sign in again. This is
Home Assistant's external sign-in: the app opens the page with `?external_auth=1` and hands it
access tokens through `window.externalApp` (Android) or `window.webkit.messageHandlers` (iPhone)
when asked (`getExternalAuth`, `revokeExternalAuth`; `web/src/ha/externalAuth.ts`).

## Notifications

Each phone gets a notify action named after it, `notify.mobile_app_pixel_8` say (a second phone
with the same name gets `_2`). The name is given once, when the phone is added, and stays until
it's removed: renaming the phone, or adding it again after a reinstall, keeps it, and another
phone can't take it over. After it's removed the name stays with its account: only that
account's next phone can have it, so an automation written for it never sends to someone
else's phone. Use it from an automation or a script with Home Assistant's notify
fields:

```yaml
action: notify.mobile_app_pixel_8
data:
  title: Garage
  message: The garage door has been open for 10 minutes.
  data:
    tag: garage
    url: /dashboards/home
```

- **`message`** (required): at most 4096 characters. **`title`**: at most 256.
- **`data`**: passed to the app as it is, up to 4 KiB, so Home Assistant's notification options
  work: actions, images, `tag`, `group`, `url` / `clickAction`, channels, critical alerts, and so
  on (see the companion app's documentation).
- With `return_response`, it answers `{"sent": "local"}` or `{"sent": "relay"}`.

**Send a test** next to a phone in Settings › This device › Phone apps tries it.

How it gets there:

1. **The app's own connection.** When the app keeps a connection to the home open (Android's
   persistent connection, or the iPhone app on your home Wi-Fi), the notification goes straight
   over it. If the app confirms what it gets, Runewatt waits up to 10 seconds for that and
   otherwise falls back to the relay.
2. **Home Assistant's push relay.** Otherwise it goes through `mobile-apps.home-assistant.io`,
   the push service the apps register with, which hands it to Google's or Apple's push service.
   The relay limits how many notifications a phone gets a day; past that, the action fails and
   says so. Notifications over the app's own connection don't count.

Runewatt only ever posts to that relay over https. A phone that registers any other push address
gets an error from its notify action instead, so a phone can't make the server call into your
network or anywhere else.

## What the phone can do

A phone acts as the session it signed in with, so it can do what that account can. Only someone
signed in (or a full admin token) can add a phone: an API token with narrower scopes, like a wall
display's, can't add one that would do more than the token may. A phone added with such a token
by a version before 0.3.162 stops working at 0.3.193: the app is told to sign in and add it
again.


| The app asks to | Runewatt |
|---|---|
| Run an action (widgets, shortcuts, watch complications) | Checked against the account's permissions, as from the web app. |
| Fire an event (actionable notifications, shortcuts) | Checked the same way. Nobody can fire `state_changed`. |
| Render a template (widgets, complications) | Reads only entities the account can read. |
| Scan an NFC tag | Fires `tag_scanned` with the tag and the phone's device id, which the `tag` trigger hears (docs/automations.md). |
| Read the zones | The home zone, and any zone a plugin provides. |

**Signing the phone out stops it.** Signing out in the app, or an admin turning the account off,
makes the phone's webhook answer
`410 Gone`, and the app asks to sign in and add it again. Registering the same phone again
(reinstalling the app, say) replaces the old registration and keeps its entity ids.

**Removing a phone** (Settings › This device › Phone apps › Remove) deletes its device, its
entities and its registration.

## Security

- The webhook id is the phone's secret, as in Home Assistant: 64 random hex characters, sent with
  every update. Anyone who has it can send the phone's updates and act as its session, so use
  https away from home (docs/remote-access.md).
- Home Assistant's optional payload encryption isn't offered (the server answers registration
  with no `secret`); the apps then send plain JSON, over https when you use it.
- Limits: 20 phones per account, 300 sensors per phone, 8 KiB of attributes per sensor, bodies up
  to 256 KiB, and 300 calls per phone in 10 seconds (registering every sensor comes in a burst).
- Phones are kept in `<config>/.storage/runewatt.mobile_app`, so backups include them.

## Not yet

- Camera streams and Assist from the app.

## For developers

`POST /api/mobile_app/registrations` (someone signed in, or a full admin token; `403` for
other tokens) takes Home
Assistant's registration body and answers `201` with `webhook_id`. Everything else is
`POST /api/webhook/{webhook_id}` with `{type, data}`:

| type | data | answer |
|---|---|---|
| `register_sensor` | `type` (`sensor` / `binary_sensor`), `unique_id`, `name`, `state`, `attributes`, `device_class`, `unit_of_measurement`, `icon`, `state_class`, `entity_category`, `disabled` | `201 {"success": true}` |
| `update_sensor_states` | a list of `{type, unique_id, state, attributes, icon}` | by `unique_id`: `{"success": true}`, `{"success": true, "is_disabled": true}`, or `not_registered` |
| `update_location` | `gps` `[lat, lon]`, `gps_accuracy`, `battery`, `altitude`, `speed`, `course`, `vertical_accuracy`, `location_name` | `{}` |
| `get_config` | | `/api/config`, plus `entities: {unique_id: {disabled}}` and `theme_color` |
| `get_zones` | | zone states |
| `update_registration` | `app_data`, `app_version`, `device_name`, `manufacturer`, `model`, `os_version` | the registration |
| `render_template` | `{name: {template, variables}}` | `{name: result}` or `{name: {"error": ...}}` |
| `call_service` | `domain`, `service`, `service_data` | `{}`, or `401` / `400` |
| `fire_event` | `event_type`, `event_data` | `{}`, or `401` |
| `scan_tag` | `tag_id` | `{}` |

Errors are `{"success": false, "error": {"code", "message"}}`, plus `translation_key` and
`translation_placeholders` when the message can be translated (as from `runewatt/settings/update`). WebSocket:
`runewatt/mobile_app/list` (yours, or everyone's for an admin, with each phone's `notify`
action), `runewatt/mobile_app/remove` `{webhook_id}`,
`mobile_app/push_notification_channel` `{webhook_id, support_confirm}` (a subscription; only for
the account that registered the phone; each event is `{message, title, data, hass_confirm_id}`)
and `mobile_app/push_notification_confirm` `{webhook_id, confirm_id}`. The code is `crates/runewatt-server/src/mobile_app.rs`;
`crates/runewatt-server/tests/integration/mobile_app.rs` walks through all of it the way the Android app does.
