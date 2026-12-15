# Sharing a dashboard by link

A share link opens one or more dashboards with no sign-in: for a babysitter, guests, or a dog
walker. In the web UI, open a dashboard's ⋯ menu and choose **Share…**, then pick which
dashboards the link covers (the one you're on is picked already).

A link to one dashboard shows just that dashboard, with no navigation. A link to several shows a
menu (tabs on wide screens) listing only those. The first opens at `/share` and the others at
`/share/<id>`. An id the link doesn't cover goes back to `/share`.

```
http://runewatt.local/share#k=runewatt_…
```

The secret comes after the `#`. Browsers never send that part to the server, so proxies and
access logs don't see it. On load, the page removes it from the address bar and history before
the router starts (`web/src/share/capture.ts`).

## What a link can do

| | View only | Controls work |
|---|---|---|
| See the dashboard's cards and their entities (state, 24 h history) | ✓ | ✓ |
| Use the controls those cards offer (a light's switch, a thermostat's set point, a card's buttons) | | ✓ |
| Unlock, open, disarm, or open a garage | | only with the link's PIN |

- **It follows the dashboards.** Access is worked out again from the saved dashboards on every
  request. A link to several gets the union of what each allows. Add or remove a card and the link changes with it. A live page reconnects within
  10 seconds and shows the new version.
- **Per dashboard.** View only or controls work is set per dashboard scope. The Share sheet sets
  the same choice for all of them. Card buttons (`run_action`) only work on a dashboard with
  controls. An entity that's controllable through one dashboard is controllable from the link.
- **Exact pairs.** "Controls work" allows only (service, entity) pairs: the controls of each
  card's entities (`share_controls` in `crates/runewatt-server/src/dashboards.rs`) plus each card
  button's declared service and targets. Calls must name their entities: no `area_id`,
  `device_id`, `entity_id: all`, and no untargeted calls.
- **Sensitive controls need the PIN.** The dashboard rules decide what counts as sensitive
  (`action_sensitive`): locks, alarm panels, covers, valves, sirens, cameras and buttons, plus
  anything with a door, garage, gate or window device class, or on the same device as one of
  those. Locking, closing and stopping never need it. A link without a PIN gets these as view-only.
- **PIN.** 4–8 digits, stored salted and hashed, compared in constant time. Five wrong tries lock
  the link's PIN for 15 minutes. The PIN can only be given over the WebSocket
  (`runewatt/share/call`, or `pin` on `runewatt/dashboards/run_action`), never over REST.
- **Capped by its maker.** A link never does more than the token that made it can do now, or
  more than whoever last saved the dashboard. Revoking the maker's token turns its links off, and
  so does that token expiring.
- **Nothing else.** A link can't list other dashboards, export, edit, mint tokens, read the
  activity log, or see the home's location. People and trackers reach a link without their
  position (latitude, longitude, GPS accuracy, altitude, course, speed), in states, changes and
  history alike, unless a map card on its dashboard shows them: a Who's home card says "Home" or
  "At Work", never where someone is. `get_config` is trimmed to name, units, time zone,
  language and version. `get_services` lists only what the link may call. `auth/current_user`
  returns the link's name, never the owner's.
- **Activity.** Changes made through a link show "Guest link" as the person, with the link's name
  for admins.
- **Expiry.** Tomorrow, a week (default), 30 days, a year, or never (until it's turned off). Anyone
  who can make a link can choose never, because the link still stops when its maker's token does.
  Turn a link off any time from the
  Share sheet or Settings → Access tokens. Open pages switch to "This shared dashboard isn't
  available" as soon as the server refuses the link.

The automatic Home has no saved cards, so a link to it shows nothing until Home is saved once.

## API

A share link is a token with `kind: "share"` and 1 to 16 dashboard scopes, each dashboard once,
and nothing else. The first listed is the one `/share` opens:

| Scope | Grants |
|---|---|
| `dashboard:<id>` | view that dashboard |
| `dashboard:<id>:control` | view it and use its controls |

```json
{"type": "runewatt/tokens/create", "name": "Babysitter", "kind": "share",
 "scopes": ["dashboard:guest:control", "dashboard:kitchen:control"], "pin": "2468",
 "expires_in_days": "never"}
```

`dashboards:read` covers both, so a token that reads dashboards and has `tokens:manage` can make
links. A link can't make tokens. A PIN is only accepted on share links.

On every check, `AuthStore` expands each `dashboard:` scope through the server's
`ShareResolver` into exact `states:read:<entity>` scopes, `history:read`, and a `ShareGrant`.

| Command | |
|---|---|
| `runewatt/share/info` | `{dashboards: [{id, control}], control, pin, calls: [{service, entity_id, pin}], name, expires_at}` (`control`: any dashboard has it), or `null` for other tokens |
| `runewatt/share/call {domain, service, service_data?, target, pin}` | a call that needs the PIN. Errors: `pin_wrong`, `pin_locked`, `pin_not_set`, `unauthorized` |
| `call_service` | answers `pin_required` when the call needs the PIN |
| `runewatt/dashboards/run_action` | answers `{"status": "pin_required"}`; repeat with `pin` |

Tests: `crates/runewatt-server/tests/integration/share_links.rs`.
