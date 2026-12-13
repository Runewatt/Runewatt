# Code cards (design)

**Status: a preview.** Cards are written in **Settings › Code cards** (step 6, v0.4.6), placed on
dashboards (step 5, v0.4.5) and run in their sandboxed frame (step 4, v0.4.4) with tokens of
their own (step 3, v0.4.3). They run only when **Settings › Server › Code cards** is on, which it
isn't until the examples and the independent review (step 7) are done. This page is the plan the
releases follow and turns into the user guide as the steps land.

A code card is a dashboard card you write yourself in JavaScript: a chart Runewatt doesn't have,
a floor plan, a game for the kids' tablet. Home Assistant runs custom cards as ordinary scripts
in its own page, so any card can read every entity, call any service and send it all anywhere.
Runewatt runs them the other way round. A card gets only what it declares, the server enforces
that, and it has no way to send anything off the server.

## What a card is

A code card is stored on its own (`.storage/runewatt.code_cards`), not inside a dashboard, so
one card can be used on many dashboards:

```json
{
  "id": "floor-plan",
  "name": "Floor plan",
  "source": "function card(rw) { … }",
  "reads": ["light.*", "binary_sensor.door_*"],
  "calls": ["light.turn_on", "light.turn_off", "light.toggle"],
  "height": 3
}
```

- `source` is up to 64 KiB of JavaScript: a plain script that defines `function card(rw)`. It
  isn't a module, because a sandboxed frame can't start a module worker from its own code. It has
  no imports either: everything it uses is in the source.
- `reads` is a list of entity globs (the token grammar: `light.*`, `sensor.kitchen_*`). The card
  sees those entities and no others.
- `calls` lists the services it may call, each by `domain.service`. Its targets must also be
  in `reads`. **Sensitive services are refused**: the same list that needs `confirm: true` on a
  button (unlock, open, alarm arm and disarm, sirens and the rest). A card that should unlock the
  door is a button with a confirmation, not code. **So are services that act beyond their
  target**: automations, scripts, scenes, `input_button`, notifications, text to speech, spoken
  commands, MQTT, REST and shell commands, downloads, `media_player.play_media` (a speaker fetches
  the URL), `media_player.join`, `remote.send_command` (a remote sends any code),
  `calendar.create_event` and `todo.add_item`/`update_item` (which can write to an account
  elsewhere) and `update.install`.
- A dashboard places one with `{"type": "code", "options": {"card": "floor-plan", "config":
  {…}}}`. `config` is an object of up to 4 KiB as JSON, handed to the card as `rw.config`, so
  one card can serve many rooms. It's 2×2 unless `w` and `h` say otherwise.
- The app shows it in a frame and passes it the card, a token, the dashboard's colors and the
  card's size, and nothing else. It renews the token five minutes before it runs out. Code cards
  show only in the app Runewatt serves (not in a web app on another address), not in the demo,
  and not on share links.

Only admins create, change or delete code cards (the `admin` scope). Saving one shows its
`reads` and `calls` for consent, as installing a plugin does, and consent is asked again whenever
they widen. A narrower token with `dashboards:write` can place an existing card, but it can't
write one.

### Storage and commands

Cards are kept in `.storage/runewatt.code_cards`, at most 100 of them. Each one is checked when
it's saved and again when the server starts: a card that today's rules refuse isn't loaded.

| Command | Scope | Params |
|---|---|---|
| `runewatt/code_cards/list` | `dashboards:read` | – (every card the token may read some of what it reads, with its source) |
| `runewatt/code_cards/get` | `dashboards:read` | `card_id` |
| `runewatt/code_cards/save` | `admin` | `card` (answers the card as kept, with `height` filled in) |
| `runewatt/code_cards/delete` | `admin` | `card_id` |

Share links can't list or get them. A token that may read none of a card's `reads` doesn't see
that card (a card that reads nothing is seen by all). The rules are in `runewatt-pkg::code_card` and
`web/src/codecards/model.ts`, and both run `crates/runewatt-pkg/tests/fixtures/code-cards/parity.json`.
Other limits: `name` is 1–60 characters, `reads` and `calls` hold at most 32 each, and `height` is
1–6 rows (2 if left out).

### Card tokens

`runewatt/code_cards/token` `{card_id}` (`dashboards:read`, not from a share link) answers
`{token, expires_at, scopes}`: a token of kind `card` for that card and the caller.

- **Scopes:** the card's `reads` and `calls` that the caller also has. A read the caller has only
  part of becomes the caller's narrower patterns. A viewer who can read one light gets one light,
  whatever the card declares.
- **Life:** an hour, never past the caller's own token, and revoked with it (signing out ends
  them). A card keeps at most 32 live tokens for one caller's token, so asking again and again
  revokes the oldest. Expired ones are forgotten. A card's tokens are also revoked when the
  card is deleted or saved with different code, `reads` or `calls`, and every card's when
  Settings › Server › Code cards is turned off. That closes their connections at once, and the
  app fetches the card again: a changed card starts afresh, a deleted one says so. Card tokens
  don't count toward an account's 500 tokens. An account has at most 256 live card tokens;
  making another revokes its oldest. Starting with code cards off revokes any left from before.
- **What it can do**, checked by the server whatever the page holding it does:
  - the WebSocket commands `ping`, `supported_features`, `get_states`, `subscribe_entities`,
    `subscribe_events`, `unsubscribe_events` and `call_service`, and nothing else: no account
    settings, no tokens, no configuration, no REST (not even the routes that check a token
    themselves, like camera snapshots);
  - service calls name their targets (`entity_id`, never an area, device or `all`), each in the
    call's own domain;
  - nothing that guards the home: no lock, alarm, cover, valve, siren, camera or button service
    other than lock, close and stop, no target with a door, garage, gate, lock, opening or window
    device class, and nothing on the same device as a lock, alarm, cover, valve, siren or camera;
  - no service that acts beyond its target (the list under `calls` above), even on a card saved
    before that list grew;
  - every target is an entity that exists, so a made-up `foo.x` can't stand in for a domain's
    services that act through their data.
- `runewatt/tokens/create` doesn't make `card` tokens: only this command does.

## How a card runs

```
the app (Runewatt's origin)
 └─ iframe /api/code_cards/frame     sandbox="allow-scripts", so an opaque origin of its own
     ├─ Runewatt's shim (ours)       draws, holds the card's token, talks to the server
     └─ Worker (the card's code)     no DOM, no network, no WebRTC; talks to the shim only
```

1. **The frame.** The app embeds `/api/code_cards/frame` in a sandboxed iframe without
   `allow-same-origin`. It's under `/api/`, so the app's offline service worker never answers
   for it. The frame has an opaque origin, so it can't read the app's storage,
   cookies or session, and the app's own requests can't be made from it. This is the setup the
   radio programs' pages have used since v0.3.167. Its CSP is `default-src 'none'; script-src
   'sha256-…'; worker-src blob:; style-src 'self'; img-src 'self' data: blob:; connect-src
   'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'; sandbox allow-scripts`.
   The shim is inline in the page and `script-src` allows it by its hash and nothing else, so no
   address can be loaded as script. That matters because `import()` is syntax, not a global the
   shim could remove: without the hash, a card could make GET requests to the server with
   `import()`. The `sandbox` there keeps it in an origin of its own even when the page is opened
   by itself. A worker made from a `blob:` URL inherits the CSP. There are no popups, no top navigation and no
   forms, and only the app may show the frame.
2. **The worker.** The shim starts the card's source in a dedicated Worker made from a `blob:`
   URL. A worker has no DOM, so it can't draw a fake sign-in form or open links. In today's
   browsers it also has no `RTCPeerConnection`, the one browser API that sends data past
   `connect-src`. If browsers add WebRTC to workers, the shim removes it like the rest. The shim also
   removes `fetch`, `XMLHttpRequest`, `WebSocket`, `EventSource`, `WebTransport`, `importScripts`,
   storage and nested workers from the worker's scope and its prototypes before the card's code
   runs. If one slipped through, the CSP
   still holds it to Runewatt's own server, where the card's token is all it has.
3. **Drawing.** The card describes what to show, and the shim draws it: a small tree of allowed
   elements (`div`, `span`, `button`, `svg` and its shapes, `canvas`, `input type=range` and
   `checkbox`, and a few more; see [Writing a card](#writing-a-card)). There are no `a`, `form`,
   `iframe`, `img`, `link`, `style`, `use` or text inputs, and no inline handlers. Styles are set
   one property at a time, and a value that could load something (`url(…)`, `image-set`, an
   escape) is dropped. The card's colors come from the dashboard theme. A `canvas` is drawn with
   commands the worker sends.
4. **The card's token.** When the app shows a code card, it asks the server for a card token
   (`runewatt/code_cards/token`). The server mints a short-lived token (an hour, renewed while the
   card is on screen). Its scopes are the card's `reads` and `calls` **intersected with the
   viewer's own**, and that rule is enforced by the server, not by the page. The app passes the
   token to the frame and never uses it itself. A card token can't make tokens, read the
   registries or history, or reach plugins, config or the admin commands.
5. **The API.** The card's `card(rw)` function runs once its states have arrived:
   - `rw.states`, the readable entities. `rw.on(change)` runs when they change.
   - `rw.call(service, target, data)` calls an allowed service.
   - `rw.render(tree)` redraws the card, and `rw.h(tag, props, ...children)` makes the tree.
   - `rw.config` is the dashboard's options, and `rw.theme` holds the theme's colors.
   - `rw.size` is the space the card has. It changes when the card is resized.

## Writing a card

Write one in **Settings › Code cards**: **New card** starts from a small working card, and the
examples below start from theirs. Under
**Reads** list the entities it may see, one per line (`light.*`, `sensor.kitchen_temperature`),
and under **Calls** the services it may call (`light.toggle`). Saving a card that may see or do
more than before asks first, and shows how many entities each pattern matches now. **Run** tries
the code you're writing with what the saved card may do, so save once before the first run. To
put it on a dashboard, add a card, pick **Code card** and choose it.

A card is a script that defines `card(rw)`. It draws with `rw.render`, and redraws whenever
`rw.on` says something changed:

```js
function card(rw) {
  const lamp = 'light.kitchen'
  const draw = () => {
    const s = rw.states[lamp]
    rw.render(
      rw.h('div', { style: { display: 'grid', gap: '8px' } },
        rw.h('strong', {}, s ? `Kitchen: ${s.state}` : 'Kitchen light is missing'),
        rw.h('button', { onClick: () => rw.call('light.toggle', lamp) }, 'Toggle'),
        rw.h('input', {
          type: 'range', min: 0, max: 255, value: s?.attributes.brightness ?? 0,
          onChange: (e) => rw.call('light.turn_on', lamp, { brightness: e.value }),
        }),
      ),
    )
  }
  rw.on(draw)
  draw()
}
```

- **`rw.states`** maps each entity the card may read to `{entity_id, state, attributes,
  last_changed, last_updated}`. The times are milliseconds since 1970.
- **`rw.on(fn)`** calls `fn(what)` after `'states'`, `'size'`, `'theme'` or `'config'` change.
- **`rw.call(service, target, data)`** takes `'domain.service'`, one entity id or a list (or
  `{entity_id}`), and an object of data. It resolves when the server answers and rejects with its
  reason. A card makes at most 20 calls in 10 seconds.
- **`rw.h(tag, props, ...children)`** makes an element. Children are elements, strings or
  numbers; `null` and `false` are left out. In `props`:
  - `onClick`, `onInput`, `onChange`, `onPointerdown`, `onPointermove` and `onPointerup` take a
    function. It gets `{value, checked}` for an input, and `{x, y, width, height}` (where the
    pointer is in the element) for a click or pointer event.
  - `style` is an object (`{fontSize: '20px'}` or `{'font-size': '20px'}`, and `--custom`
    properties).
  - `class` (or `className`), `title`, `role`, `tabindex` and `aria-*` go on any element, and
    the element's own attributes on it: `value`, `min`, `max`, `step`, `checked` and `disabled`
    on an input, `width` and `height` on a canvas, SVG's geometry and paint on its shapes.
    Anything else is left out.
- **Elements:** `div`, `span`, `p`, `strong`, `em`, `b`, `i`, `small`, `h1`–`h4`, `ul`, `ol`,
  `li`, `table` and its parts, `br`, `hr`, `button`, `label`, `progress`, `meter`, `input`
  (`range` or `checkbox`), `canvas`, and `svg` with `g`, `path`, `circle`, `ellipse`, `rect`,
  `line`, `polyline`, `polygon`, `text`, `tspan`, `title`, `defs`, gradients, `stop`,
  `clipPath` and `mask`. A gradient is used by reference (`fill: 'url(#glow)'`).
- **A canvas** takes `draw`, a list of commands such as `['fillStyle', 'teal']` or
  `['fillRect', 0, 0, 10, 10]`. These are the 2D context's methods and settings for shapes,
  paths, text and transforms, but not images.
- **Theme:** the dashboard's colors are in `rw.theme` and in CSS as `var(--rw-<name>)`, for
  example `var(--rw-accent)`. Buttons and controls already use them.
- **Limits:** 2000 elements and 32 levels in one drawing, 10,000 characters in a text,
  1,000,000 characters in all, 10,000 commands for a canvas, and a canvas at most 4096 pixels on
  a side. A drawing that breaks a rule stops the card with the reason shown on it. So do an
  error the card doesn't catch, a card that doesn't answer for five seconds, and one that sends
  more than 200 messages in a second. Styles can't make an element editable.

### Examples

Each one is in the editor's **Or start from an example** list, and each is tested to draw in the
real frame and to call only what it lists (`web/src/codecards/examples.ts`).

| Example | Reads | Calls | Shows |
|---|---|---|---|
| Lights on | `light.*` | `light.turn_off` | How many lights are on, and a button that turns them off. |
| Floor plan | `light.*` | `light.toggle` | Rooms drawn in SVG, lit when their light is on; tap one to toggle it. Its `config` draws your rooms: `{"rooms": [{"name": "Kitchen", "light": "light.kitchen", "x": 0, "y": 0, "w": 6, "h": 4}]}`. |
| Temperatures | `sensor.*` | nothing | Every temperature sensor as bars on a canvas, warmest first, in the theme's colors. |
| Thermostat | `climate.*` | `climate.set_temperature` | One thermostat (`config.entity`, or the first it reads) with buttons that nudge the target. |

## What it guards against

| Threat | Answer |
|---|---|
| A card reading everything | It sees its `reads` and nothing else, and the server enforces that through its token. |
| A card sending the house's data away | No network from the worker, and the frame's CSP allows only Runewatt's server. No WebRTC in a worker, no links, popups, forms or remote images. |
| A card taking the session | An opaque origin: no cookies, storage or session of the app's. The card token can't make tokens or reach anything admin. |
| A card unlocking the door | Sensitive services can't be in `calls`, and the server refuses them for card tokens. |
| A card doing it the long way round | No scripts, automations, scenes, button helpers or spoken commands: they run other things, so they can't be in `calls`, and the server refuses them for card tokens. |
| A card sending data out through a device | No notifications, MQTT, REST or shell commands, downloads, `media_player.play_media` or `remote.send_command`. |
| A card phishing for a password | It draws through the shim: no text inputs, no forms, no links out. It is drawn inside its card's box, never over the app. |
| A card that hangs | It runs in a worker. The shim stops one that hasn't answered within a few seconds and says so on the card. |
| A narrow token placing a card that does more | A card's token is the intersection with the viewer's scopes. Placing a card on a dashboard changes nothing about what it may do. |
| A shared dashboard (share links) | Code cards don't run on share links at first. A shared view shows them as "not shared". |

Known gaps, written down rather than hidden:

- **Automations that a card's calls set off.** A card may change what it calls, and an
  automation may be triggered by that change (a helper turned on, a light switched off). That
  can't be refused without refusing the change itself. Read a card's `calls` with your
  automations in mind, especially helpers (`input_boolean`, `input_select`, `counter`, `timer`)
  that automations listen to.
- **Large messages.** A card's messages are capped by number (200 a second) and its drawings by
  size, but each message is read before it's checked, so a card sending huge ones can still slow
  the page down until it's stopped.
- **A card token minted at the same moment.** Tokens are revoked when a card changes or code
  cards are turned off, and a token minted from what was read just before is revoked right after
  it's made.

- **Timing and size side channels.** A card can show what it reads, and anyone looking at the
  screen sees it. That's the point of a card.
- **DNS prefetch.** Browsers differ on whether CSP stops prefetching names in markup. The shim
  draws no markup the card controls, so there's nothing to prefetch from.

## The steps

1. This design.
2. **Storing cards** (done, v0.4.2): the `runewatt.code_cards` store, the validator in Rust and
   TypeScript with shared vectors, and `runewatt/code_cards/list`, `get`, `save` and `delete`
   (`admin` to change).
3. **Card tokens** (done, v0.4.3): `runewatt/code_cards/token`, scoped to the intersection,
   short-lived, with sensitive services refused. Tests that a card token can't reach anything
   else.
4. **The frame and the shim** (done, v0.4.4): `/api/code_cards/frame` with its CSP, the worker
   bootstrap, the drawing tree and the API.
5. **The `code` card type** (done, v0.4.5) in dashboards, in both validators, the app's host
   component, and Settings › Server › Code cards (off) to turn them on.
6. **The editor** (done, v0.4.6): Settings › Code cards for writing a card, checked as you type,
   with a preview that runs the code being written under the saved card's token, and a sheet
   that asks before saving a card that may read or call more than before. A dashboard's card
   sheet picks a code card and its `config`.
7. **Examples** (done, v0.4.7) **and an independent review** of the whole path before it's on by default. Until
   then it's behind a setting.

Later: TypeScript (types stripped in the editor), cards from theme packs, and code cards on share
links with a grant of their own.
