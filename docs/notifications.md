# Notifications

For **Telegram, Discord, Slack or Matrix**, install its official notification plugin.
See [messaging destinations](notification-destinations.md) for setup, automation actions
and current limits. The notification options below send directly to Runewatt devices.

Runewatt sends notifications straight to the Runewatt app on phones, tablets and computers: a
door left open, the dryer finished, someone at the door. No app store, no account with anyone
else, and no Home Assistant companion app. It's the standard Web Push that browsers have built
in.

For Home Assistant's phone apps, each phone has its own `notify.mobile_app_<phone>` action
instead (docs/mobile-app.md, Notifications).

## Turning them on

On each device, open **Settings › This device** and press **Turn on notifications**. The browser
asks once; say yes. **Send a test** checks it works. The same page lists every device your
account gets notifications on, with **Remove** for one you no longer use.

What each device needs:

- **A secure address**: https, or `localhost` on the computer Runewatt runs on.
  [Reaching your home over https](remote-access.md) gives your home one in a few minutes,
  reachable from your phone anywhere.
- **iPhone and iPad** (iOS 16.4 or later): install Runewatt first (Share, then Add to Home
  Screen; the page walks through it), open it from the home screen, and turn notifications on
  there. Safari doesn't offer them to a page that isn't installed.
- **Android, Windows, macOS, Linux**: Chrome, Edge, Firefox and Safari all work, installed or
  not. Installing keeps them coming when the browser is closed on Android.

Notifications are kept per account: each person turns them on for their own devices, and an
action can send to some people and not others.

## Sending them

From an automation or a script, use the **`notify.runewatt`** action. It takes Home Assistant's
notify fields:

```yaml
action: notify.runewatt
data:
  title: Garage
  message: The garage door has been open for 10 minutes.
  target: [sam, alex]
  data:
    url: /dashboards/home
    tag: garage
```

- **`message`** (required): at most 1000 characters.
- **`title`**: at most 100 characters. The home's name if you leave it out.
- **`target`**: who gets it, by name, username, account id or device id. Leave it out to send
  to everyone with notifications on. Naming people when none of them has notifications on is an
  error, so a mistyped name shows up in the automation's trace.
- **`data.url`**: the page of Runewatt that tapping it opens, starting with `/`. Runewatt's home
  page if you leave it out.
- **`data.tag`**: a newer notification with the same tag replaces the older one, so a sensor
  that keeps changing doesn't stack up a pile.
- **`data.actions`**: up to two buttons, as Home Assistant's phone apps take them (below).
- **`data.push.badge`**: the number on the installed app's icon, as Home Assistant's iPhone app
  takes it (below). `0` clears it.

With `return_response`, it answers how many were `sent`, how many `failed`, and how many devices
were `forgotten` because their browser turned notifications off.

Tapping a notification opens its page in the app, or brings the app to the front if it's
already open.

### The number on the app's icon

Installed, Runewatt's icon shows how many notifications came since you last had the app open,
and opening it clears the number. To show a number of your own instead, such as how many doors
are open, give it in `data.push.badge`:

```yaml
action: notify.runewatt
data:
  message: "{{ open_doors }} doors are open"
  data:
    push:
      badge: "{{ open_doors }}"
```

`0` clears it. The next notification without a number counts up from the one you set.

Chrome and Edge on Windows, macOS and ChromeOS show it, as does Safari for an app on an iPhone
or iPad home screen. Android shows a dot where the launcher supports one, not the number.

### Buttons

```yaml
action: notify.runewatt
data:
  message: The garage door is open.
  data:
    tag: garage
    actions:
      - action: CLOSE_GARAGE
        title: Close it
      - action: URI
        title: Show me
        uri: /dashboards/garage
```

Each button has an **`action`** (at most 64 letters, digits and `_ - . :`) and a **`title`**
(at most 40 characters). Tapping one fires a **`mobile_app_notification_action`** event with
`action` and the notification's `tag`, the same event Home Assistant's phone apps fire, so
automations written for them work unchanged:

```yaml
triggers:
  - trigger: event
    event_type: mobile_app_notification_action
    event_data:
      action: CLOSE_GARAGE
actions:
  - action: cover.close_cover
    target:
      entity_id: cover.garage
```

The app doesn't open for that. A button whose action is **`URI`** only opens its `uri`, a page
of Runewatt starting with `/`, and fires nothing.

Chrome and Edge show the buttons, on Android, Windows, macOS and Linux. Firefox and Safari,
which includes every iPhone and iPad, don't: there tapping the notification only opens its
page.

A tap reaches your server without signing in, since the browser has no session for it. What
stops anyone else from firing the event:

- Each notification with buttons carries an answer that your server signed (HMAC-SHA256 with a
  key kept in `<config>/push-actions.key`), naming its buttons and its tag. Only those buttons
  can fire, only with that tag.
- An answer works once: the second tap, on this device or another one the notification went
  to, is turned down, and the notification's page opens instead. (Used answers are remembered
  in memory: after the server restarts, one that hasn't expired could be used once more, by
  someone holding the notification.)
- An answer is good for seven days after it's sent.

The tap goes to `POST /api/runewatt/push/action`, which takes `{"answer", "action"}` and answers
204, or 403 when it's turned down.

## Notifications in the app

For something that should wait until someone has seen to it, the **`persistent_notification`**
actions show a notification in the Runewatt app itself, as Home Assistant's do. It stays under
the bell in the menu, on every device and for every account, until someone dismisses it.
Nothing is pushed to phones for it: send `notify.runewatt` as well for that.

```yaml
action: persistent_notification.create
data:
  title: Freezer
  message: The freezer door has been open for **10 minutes**.
  notification_id: freezer_open
```

- **`message`** (required): Markdown, at most 10000 characters. Headings, lists, quotes, bold,
  italic and code are shown; links and images are shown as their text.
- **`title`**: at most 200 characters.
- **`notification_id`**: a new notification with the same id replaces the old one, so a check
  that runs every few minutes keeps one notification up to date rather than piling them up.
  Without one, each gets an id of its own.

**`persistent_notification.dismiss`** with the `notification_id` takes one away, from an
automation once the freezer is shut, say, and **`persistent_notification.dismiss_all`** takes
them all. The bell's tray has **Dismiss** on each and **Dismiss all**.

Unlike Home Assistant, Runewatt keeps them across restarts (in
`<config>/.storage/runewatt.persistent_notifications`). It keeps the newest 200: past that, the
oldest goes.

A **`persistent_notification`** trigger starts an automation when one is shown, replaced or
dismissed (docs/automations.md#triggers). Say, turn the freezer's warning light off once
someone has dismissed its notification:

```yaml
triggers:
  - trigger: persistent_notification
    notification_id: freezer_open
    update_type: removed
actions:
  - action: light.turn_off
    target:
      entity_id: light.freezer_warning
```

Home Assistant's apps show them too: they subscribe with
`persistent_notification/subscribe`, which sends what's there now (`current`), then each change
(`added`, `updated`, `removed`). `persistent_notification/get` lists them for older apps. A
share link doesn't see them. Each change also fires `persistent_notifications_updated`, without
data, as Home Assistant once did.

## How it works

- Turning notifications on subscribes the browser to its maker's push service (Google for
  Chrome and Edge on Android, Mozilla for Firefox, Apple for Safari, Microsoft for Edge on
  Windows) and gives the subscription to Runewatt, which keeps it with your account
  (`<config>/.storage/auth`, `push_devices`).
- Each notification is encrypted for that one browser (RFC 8291) before it leaves your server:
  the push service passes it on without being able to read it.
- Each is signed with your server's own key (VAPID, RFC 8292), made the first time someone turns
  notifications on and kept in `<config>/.storage/auth`. Browsers only take pushes signed by the key they
  subscribed with, so nobody else can send to your devices. A new key (a fresh `.storage/auth`)
  means turning notifications on again on each device.
- Runewatt only ever sends to those push services. A subscription naming any other address is
  refused, so it can't be used to make your server reach somewhere else.
- A device that turned notifications off (or was reset) is forgotten the next time a
  notification can't reach it. Removing an account removes its devices.
- A push service keeps a notification for a device that's off for up to a day.
- The service worker (`web/sw.template.js`) shows notifications. The commands the web app uses
  are `runewatt/push/key`, `runewatt/push/subscribe`, `runewatt/push/list`,
  `runewatt/push/rename`, `runewatt/push/delete` and `runewatt/push/test`, for your own devices
  only, and never on a share link.

Your server reaches the push services over the internet (https to the hosts above). Behind a
firewall that blocks outgoing traffic, allow those, or notifications won't arrive.
