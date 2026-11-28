# Notifications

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

With `return_response`, it answers how many were `sent`, how many `failed`, and how many devices
were `forgotten` because their browser turned notifications off.

Tapping a notification opens its page in the app, or brings the app to the front if it's
already open.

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
