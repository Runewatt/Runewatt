# Runewatt web UI

Vue 3 (`<script setup>`, Composition API) + TypeScript (strict) + Vite + Pinia + vue-router.
No UI kit: every component is hand-built on CSS custom properties so themes can restyle all of it.

```
web/
  src/
    ha/            protocol layer (framework-free, unit-tested)
      types.ts       HA WebSocket message + entity types
      client.ts      HassConnection: auth, commands, subscriptions, reconnect, ping
      entities.ts    subscribe_entities compressed-diff apply/diff
      mock.ts        in-browser demo server (speaks the same protocol over a fake socket)
      mockData.ts    the "Maple House" demo home
      signin.ts, passkeys.ts   the login flow and passkey sign-in
      registry.ts    registry and helper editing
    plugins/       `runewatt/plugins/*` API types + the demo catalog
    themes/        schema.ts (validation, contrast audit), builtin.ts (8 light + 9 dark), apply.ts (themeVars), appVars.ts (pins the app theme on security UI)
    dashboards/    model, theme validator/compiler, store, demo mock, cards/, editor sheets (see dashboards.md)
    tokens/        model.ts (scopes, risk, presets), mockTokens.ts
    automations/   types.ts (API shapes), model.ts (block kinds, sentences, paths, diff), mock.ts (demo server)
    scripts/, scenes/   the same for scripts and scenes
    energy/        the Energy page's model and demo data
    camera/        the WebSocket video stream (WebCodecs)
    settings/      server settings model, the HA importer, coordinates and location
    share/         share links (sharing.md)
    dev/           openapi.ts (explorer helpers, MCP tools), sampleOpenapi.ts
    stores/        hass (connection/entities/optimistic), theme, plugins, automations, scripts, scenes, settings, accounts, tokens, people, phones, notifications, toasts, ui
    components/    shell, cards/, plugins/, automations/ (BlockCard, SectionEditor, TraceView, ReviewSheet, ModeSwitcher), scripts/, settings/, Sheet, CommandPalette, CameraPlayer, EntityDrawer, NewsTray, Sparkline, Icon
    views/         Login, Dashboard, ThemeEditor, Entities, Automations, AutomationEditor, Scripts, ScriptEditor, Scenes, SceneEditor, Energy, Plugins, settings/ (Appearance, Device, ServerSettings, Areas, Voice, Helpers, Accounts, Developer, Connection)
    news.ts        What's new (below)
  scripts/         screenshots.py, smoke.py (Playwright, run against `vite preview`)
  screenshots/     local captures of each screen / theme (not committed; README images: docs/images/)
```

## Commands

```sh
cd web
npm install
npm run dev        # dev server; proxies /api and /api/websocket to $RUNEWATT_BACKEND (default http://127.0.0.1:9288)
npm run build      # vue-tsc type check + production build to web/dist
npm test           # vitest unit tests
npm run preview    # serve dist on :4173
python3 scripts/smoke.py        # end-to-end interaction checks against preview (demo mode)
python3 scripts/screenshots.py  # regenerate screenshots/
python3 scripts/screenshots_v03.py  # v0.3 screens: themes, tokens, API and MCP
```

The demo house is only on the [demo site](https://runewatt.github.io/Runewatt/) (built with
`VITE_DEMO_SITE=1`), which shows a strip with the way back to Runewatt. In a development build
(`npm run dev`), append `?demo` to any URL to open it; the app people install ignores `?demo`
and forgets a demo session saved by an older version.

## Connection layer

`HassConnection` implements the Home Assistant WebSocket API exactly, so the UI works against
Runewatt **and** against a stock Home Assistant server:

- `auth_required` → `auth {access_token}` → `auth_ok` / `auth_invalid`
- id-tagged commands resolved by `result` (`success`/`error {code,message}`)
- `supported_features {coalesce_messages:1}` sent after auth; array-batched messages are handled
- subscriptions (`subscribe_entities`, `subscribe_events`, any `subscribeMessage`) survive reconnects:
  they are re-issued with new ids after re-auth; `unsubscribe_events {subscription}` to stop
- keepalive `ping`/`pong` every 30 s; a missed pong (10 s) force-closes and triggers reconnect
- exponential backoff with jitter (1 s → 30 s cap); in-flight commands reject with `connection_lost`
- `subscribe_entities` compressed format: `a` (add, keys `s/a/c/lc/lu`), `c` (diff with `+`/`-`), `r` (remove).
  Home Assistant always sends `lc` and omits `lu` when equal; the parser accepts either key
  missing (fixed during integration: the first version assumed the opposite and failed against a
  real server).
- Rooms: an entity's area is its own `ai` from `list_for_display`, else its device's area from
  `config/device_registry/list` (same rule as HA's frontend).
  `applyEntitiesMessage` is immutable (new map; untouched entities keep identity) for cheap reactivity.

**Signing in.** The sign-in page asks for a username and password and goes through Home
Assistant's login flow (`src/ha/signin.ts`): `/auth/login_flow`, then `/auth/token` for a refresh
token and a 30-minute access token. The page's own address is the `client_id`. The session is kept
in this browser. Before a request, or every minute, an access token with less than five minutes left
is swapped for a fresh one; concurrent requests share a single refresh. Each WebSocket (re)connect
asks for a current token (`ConnectionOptions.token` may be a function). A refresh answered 400
means the session has ended (signed out elsewhere, password changed, account turned off): the page
returns to sign-in and says why. Any other failure is treated as the server being away and retried.
Signing out revokes the session on the server. **Use an access token instead** keeps the old
paste-a-token sign-in for the owner token printed on first start, and for long-lived tokens; those
are never refreshed. The demo site asks for neither.

**Sign in with a passkey** shows where the browser can use one (`passkeyProblem` in
`src/ha/passkeys.ts`: WebAuthn present, an https name or localhost, not an IP address). It posts
`/auth/passkey/start`, hands the options to `navigator.credentials.get`, posts the answer to
`/auth/passkey/finish`, and trades the code at `/auth/token` like a password sign-in. Closing the
browser's prompt isn't an error.

**Floors and labels** (Settings › Areas, `src/ha/floorsLabels.ts`): areas are listed under
their floors, lowest level first, with the areas on no floor last. Labels are made there or from
the label menu (`LabelPicker.vue`) in an entity's settings and on a device's page. The automation
and script editors offer areas, floors and labels as targets of an action; the scene editor adds
the entities of an area, a floor or a label at once.

Commands the UI uses: `get_config`, `get_services`, `subscribe_entities`, `call_service`,
`config/area_registry/list`, `config/floor_registry/list` and `config/label_registry/list`
(optional — older servers have neither), `config/entity_registry/list_for_display` (optional — falls back to
grouping by domain), `history/history_during_period` (minimal_response), plus the `runewatt/plugins/*`
namespace below.

**Optimistic UI.** `hass.callService(..., {optimistic})` overlays the expected state immediately.
The overlay is dropped when the entity's `last_updated` changes (server confirmed), after 5 s, or on
error (with an error toast) — so a failed toggle visibly snaps back.

**Demo mode** swaps the socket factory for `MockSocket`. The mock runs a small state machine:
lights (brightness, color temp, hue/sat), switches, climate that converges on its target, covers
that animate, a lock with transitional states, a media player with a playlist, drifting sensors with
24 h of seeded history, motion events, scenes that change several devices, and the plugin API.

## Design

The memorable idea is **state as light**: a light that is on paints its own color (from
`rgb_color`, scaled by brightness and the theme's `effects.glow`) onto its tile and casts a soft
shadow; everything that is off is matte. The dashboard opens with the house summarized in one
sentence ("4 lights are on in 3 rooms. It's 20.6° inside and 7.8° out. The front door is locked.")
where each phrase is tappable — the lights phrase turns them all off, the others open details.

Type: Bricolage Grotesque (variable width/weight; condensed for readings and headlines) and
Atkinson Hyperlegible for body text. Numbers render in the display face (`.num`, `.tile-state`).

Cards by domain: light (toggle + brightness slider, glow), switch (toggle knob), sensor (reading +
24 h sparkline), binary_sensor (state + "since"), climate (draggable 270° dial, stepper, mode radio
group), cover (animated slats + open/stop/close), media player (generated art, live progress,
transport, volume), lock (tap to lock, **tap twice within 3 s to unlock**), generic fallback.

Accessibility (tested on every build): `web/src/a11y.test.ts` opens the demo house and runs axe,
the engine behind browsers' accessibility checkers, over every page, every Settings page, an
automation, script and scene editor and an open entity drawer; any rule it can check without a real
browser (names and labels, ARIA, landmarks, headings, lists, tables, duplicate ids) fails the build.
Color contrast needs real rendering, so `themes/themes.test.ts` checks every built-in theme against
WCAG AA instead. Smaller tests keep each part honest across all `.vue` files.

- Names: every control is a real button, link, input or slider with a name, tap areas included
  (`TapSurface`); no hard-coded English labels (`i18n/hardcoded.test.ts`).
- Moving around: a skip link, one `<main>`, an `<h1>` on every page. Changing page moves focus to
  the new page (or a Settings page's content) and announces its name (`composables/routeFocus.ts`).
- Arrow keys: `v-roving` (`composables/roving.ts`) on every tab list, radio group and menu. Tab
  enters once and the arrows, Home and End move between items. Thermostat and home modes use
  `v-roving.manual`, so passing over Away doesn't set it. The dial knob is `role=slider` with
  arrow, Page, Home and End keys. Dashboard cards move with the keyboard in edit mode. The palette
  is a combobox with `aria-activedescendant`.
- Charts: each chart is a labeled picture with a one-sentence summary, and history comes with a
  "Show as table" view (`utils/chartText.ts`, `ChartTable.vue`); every `<svg>` is hidden or named.
- Forms: a field marked invalid points at its message with `aria-describedby`.
- Sheets trap focus, close on Escape and give focus back; toasts are `aria-live`.
- Seeing: focus rings everywhere; `prefers-reduced-motion` stops animation; Windows contrast themes
  and other forced-colors modes get edges, system colors for focus and choices, and drawn switches
  and sliders (`styles/forced-colors.css`).

Keyboard: `Ctrl/⌘+K` command palette (a sentence of three words or more is offered first as Say, to
the conversation agent; docs/voice.md), `/` search on Entities, arrows + Enter in lists.

The command palette (quick actions, `CommandPalette.vue`) finds everything the app holds: the
main pages, lights and other controls, scenes, every entity's details, helpers (their own
group), dashboards, areas (and their aliases), devices (by name, maker or model; they open the
device's page on Entities), automations, scripts, installed plugins, every Settings page the
sidebar lists and, on an admin's server pages, each single setting. It searches what the stores
already hold: when it opens, it asks once per connection for any list not loaded yet
(dashboards, automations, scripts, the installed plugins, server settings) and never on a
keystroke. Ranking (`utils/palette.ts`): names, hints and keywords are matched fuzzily, case and
accents ignored, with the typed text inside a name scoring highest; a description, a plugin's
summary, a page's blurb or a setting's help counts only when it holds every typed word, and
then below a name that holds the text. Each kind adds a small weight to break ties (scenes and
controls first, the details of an entity last), and at most eight of one kind show among the
thirty results, so many matching lights can't hide the one automation. Each command's text is
folded once when the data changes, not on every keystroke.

Navigation: wider than 760 px, the side rail (`NavRail.vue`). On phones, a top app bar
(`PhoneNav.vue`) holds the menu button, the Runewatt mark (it becomes the page's name once the
page scrolls), the page's own actions and search. The menu is a left drawer with every
dashboard, New dashboard, Entities, Automations, Plugins, every Settings page and the connection
status. It traps focus and closes on Escape, a tap outside, a swipe left or navigation. A page puts
actions in the bar with `<Teleport to="#appbar-actions" defer :disabled="!phone">` (`usePhone()`);
the dashboard does this with Edit and its ⋯ menu, so its tab strip is hidden on phones. Keyboard
hints are hidden on touch screens (`@media (hover: none)`).

## Theming spec (app theme)

There are two theme layers. The **app theme** described here dresses the owner's admin UI. **Dashboard
themes** dress individual dashboards: they're more detailed and can be shared as theme packs. Both
compile theme data into plain CSS custom-property values. No CSS text, selectors or URLs from a theme
ever reach the page. The app theme uses `themeVars()` in `src/themes/apply.ts`, and dashboard themes
use `compileTheme()` in `src/dashboards/theme.ts`.

### Dashboard themes

The full format, validator and threat model are in [dashboards.md](dashboards.md). These are the
rules that touch the rest of the UI:

- **Scope.** A dashboard theme's variables are bound inline on the dashboard's scope element
  (`DashboardCanvas.vue`), and nowhere else. The shell, navigation and every view other than the
  dashboard keep the app theme. The scope re-declares derived variables (`--ink-faint`,
  `--accent-soft`, `--elev-*`, type sizes) so they follow the dashboard theme instead of the
  `:root` values.
- **Security-critical UI always uses the app theme.** `Sheet.vue` teleports to `<body>` and pins the
  app theme with `useAppThemeVars()` (`data-app-theme`). That covers action confirmation, plugin and
  theme-pack consent, token creation and settings sheets. `LoginView` does the same, and so does an
  armed `LockTile`. Whatever a dashboard theme sets, the prompts that guard your home look the way
  you know them. `src/dashboards/security.test.ts` proves it.
- **Follow the app theme** is the default for every dashboard. With no `theme` set, the canvas adds
  no variables. Generated Home starts this way.
- **Cards are built on the same tokens as app tiles,** so an app tile and a dashboard card look the
  same under the same palette. Per-card-type styles (`cards.<type>`) and the override cascade
  (dashboard, then section, then card) only change values, never structure.
- **Pack artwork on cards.** An image card can show an installed theme pack's picture
  (`options.asset`), as a photo edge to edge or, with `layout: hero`, framed inside the card
  (`--radius-s` corners, a hairline in `line`) over a caption: the title in the display face at
  `--t-l` with the theme's title case, and a muted subtitle. The editor picks the picture from
  thumbnails of every installed pack image (docs/dashboards.md, "Pack artwork").
- **A different edge color per card.** An app theme's `effects.edges` lists 2 to 4 edge colors
  (`line`, `accent`, `glow`, `on`, `selection`) that cards and tiles take in turn: the first in a
  row of them the first color, the next the second, and round again. Each color is drawn the way
  the theme's `border` draws its edge (a hairline, bevel, brutal offset shadow, double, dashed or
  engraved line, or the heavy top `rule`), so every border style cycles. themeVars lays the list
  out over twelve places (`--edge-outline-<k>`, `--edge-elev-<k>`, a multiple of 2, 3 and 4), and
  tiles.css gives the k-th tile or dashboard card cell (`:nth-child(12n + k)`) its place as
  `--card-outline` and `--card-elev`, which `.tile` and `.dcard` draw before falling back to
  `--outline` and `--elev-1`. Without a list each place is `initial`, and a dashboard theme sets
  them `initial` too, so its cards keep its own edges under an app theme that cycles. `edge` still
  colors everything else drawn with `--outline`.
- **A dashboard theme's own fonts and corners.** A dashboard theme from a theme pack can put the
  pack's fonts before its built-in faces (`type.faces`), loaded under a family of its own the
  way an app theme's are, and can draw the app themes' corner shapes, pills and square dots
  (`effects.corners`, `pills`, `dots`). Left out, a dashboard theme's corners stay round over
  any app theme. The theme editor sets all of them: built-in faces or the pack's fonts for a
  theme made from a pack, and the shapes under Layout (docs/dashboards.md).
- **A mono face.** App themes may name a `mono` face (`font.mono`, a built-in choice, and
  `font.faces.mono`, a pack font) and dashboard themes the same (`type.mono`, `type.faces.mono`).
  It compiles to `--font-mono` and sets captions and eyebrows unless `labels.font` picks another
  face, and the code tags on tiles. A theme without one sets `--font-mono` to `initial`, so
  everything falls back to the caption face and then the body face as before.
- **Theme text.** An app theme may carry `text`: a `brand` under the logo at the top of the
  navigation rail, a `subtitle` under each dashboard's headline, and a `mark` token
  (`accent`, `on`, `warn`, `danger` or `glow`) that colors the part of a headline a dashboard
  marks (its `title_mark`, docs/dashboards.md). Dashboard themes carry `subtitle` and `mark`. The
  words are a dashboard's own, so a person's title and a theme's styling stay apart (see below).

### Modes

`light` | `dark` | `system`. The owner picks one **light theme** and one **dark theme**. `system`
follows `prefers-color-scheme` live and switches between the two. Choosing a theme outside the
scheme currently showing switches to that scheme, so every click has a visible effect. Settings saved
by v0.1/v0.2 (`"auto"` or a theme id) are migrated on load (`migrate()` in `stores/theme.ts`).

### Theme JSON

A theme is plain JSON, validated before use (`themes/schema.ts → validateTheme`).

```jsonc
{
  "id": "midnight-garden",          // required, /^[a-z0-9][a-z0-9-]{1,40}$/, must not clash with built-ins
  "name": "Midnight garden",        // required, 1–48 chars
  "scheme": "dark",                 // required, "light" | "dark": which slot it can fill
  "description": "…",               // optional, ≤120 chars, shown in the picker
  "family": "nightwire",            // optional, theme packs: another app theme of the same pack and scheme
                                    //   whose style this is a palette of (below)
  "tokens": {
    // ---- core (required) ----
    "bg": "#141B2D",                // page background
    "surface": "#1C2540",           // resting card surface
    "surface-2": "#24304F",         // raised / hover / inputs
    "surface-3": "#2F3D63",         // pressed / tracks / selected
    "ink": "#EEF1FA",               // primary text (≥4.5:1 on bg and surface, enforced)
    "ink-muted": "#A9B3CC",         // secondary text (warning below 3:1 on surface)
    "line": "#2C3758",              // hairlines, outlines
    "accent": "#7FE0C2",            // links, primary buttons
    "accent-ink": "#0E2A22",        // text on accent (warning below 4.5:1)
    "on": "#7FE0C2",                // "active" color for switches, toggles, badges
    "warn": "#F4C36A",
    "danger": "#FF8A9A",
    "glow": "#FFD48A",              // legacy bulb color; also the default for state-light
    // ---- optional (v0.3); derived from core tokens when omitted ----
    "selection": "#7FE0C2",         // selected controls/navigation (default: accent)
    "selection-ink": "#0E2A22",     // text/checkmarks on selection (default: readable ink)
    "focus": "#AFBDFF",             // keyboard focus ring            (default: accent)
    "shadow": "#07081A",            // elevation shadow tint          (default: black in dark, ink in light)
    "state-light": "#FFC874",       // a light that is on             (default: glow)
    "state-heat": "#FF9F6B",        // heating, warm temperatures     (default: warn)
    "state-cool": "#7CC4FF",        // cooling, cold, humidity        (default: accent)
    "state-open": "#F2B45A",        // open / unlocked                (default: warn)
    "state-locked": "#7FD8A8",      // locked / closed / secured      (default: on)
    "state-alarm": "#FF7A8A",       // alarms, smoke, leaks           (default: danger)
    "state-motion": "#C5A3FF",      // motion and occupancy           (default: on)
    // ---- optional: form controls and gauges; derived from the palette when omitted ----
    "control-on": "#7FE0C2",        // a switch, check box, radio or slider that is on (default: on;
                                    //   3:1 on surface, enforced)
    "control-on-ink": "#0E2A22",    // knob and check mark on control-on (default: accent-ink or
                                    //   selection-ink when on is that color, else bg or ink, whichever
                                    //   reads; 3:1, enforced)
    "control-off": "#2F3D63",       // the track or box of one that is off (default: surface-3)
    "control-knob": "#EEF1FA",      // the knob of one that is off      (default: ink)
    "control-edge": "#5A6688",      // control outlines, with controls.edge (default: line toward ink)
    "gauge-track": "#2F3D63",       // the unfilled part of gauges, meters and progress bars (default: surface-3)
    "gauge-fill": "#7FE0C2",        // their filled part (default: accent; 3:1 on surface, enforced)
    "gauge-needle": "#EEF1FA",      // needles, knob dots and set points (default: ink)
    "gauge-tick": "#A9B3CC",        // scale ticks and numbers          (default: ink-muted)
    "scrollbar": "#58627E"          // scrollbar thumbs                 (default: ink-muted toward line)
  },
  "controls": {                     // optional (v0.9.12): how switches, check boxes, radios, sliders and gauges look
    "fill": "solid",                //   solid (the on color fills them, knob and check in control-on-ink)
                                    //   | tint (a dark tint of the on color, with the knob and check lit in it)
    "glow": 0,                      //   0–1: on controls glow in their color
    "edge": 0,                      //   0–3 px: an outline in control-edge (control-on once on)
    "caps": "round"                 //   round | square: the ends of gauge arcs and of progress and meter bars
  },
  "radius":  { "s": 10, "m": 18, "l": 28 },                       // optional, px 0–48
  "font":    { "display": "bricolage", "body": "hyperlegible" },  // optional: bricolage | hyperlegible | system | serif | mono | rounded | comic
                                    //   | deco | slab | pixel | typewriter | condensed | geometric | oldstyle | wide
                                    //   | grotesk (tight neo-grotesk) | script (sign-painter script, for headings) | humanist;
                                    //   "mono" (same choices) names a face for captions and code tags;
                                    //   themes from a theme pack may add "faces": { "display", "body", "numbers", "mono" },
                                    //   naming fonts the pack carries (below), with display, body and mono as the fallback
  "headings": { "case": "upper", "tracking": 0.1, "weight": 500 }, // optional: case normal | upper | small-caps,
                                    //   tracking -0.05–0.3 em, weight 300–900 (page headings and card titles),
                                    //   "icons": false drops the icon in front of dashboard section headings,
                                    //   "bar": true runs them into a rounded accent bar across the line,
                                    //   "rule": true draws a hairline under them with a short stub in `glow`
  "weights": { "body": 400, "label": 600, "strong": 700 }, // optional: how heavy text is drawn: body text 300–500,
                                    //   labels (tile names, chips, field labels) 400–700, strong text (buttons,
                                    //   tabs, navigation, values) 500–800; these are the defaults
  "labels": { "case": "upper", "tracking": 0.12, "font": "numbers" }, // optional: small captions (field labels,
                                    //   a card's kind, section notes, the greeting): case and tracking as for
                                    //   headings, font display | body | numbers | mono (the mono face when the
                                    //   theme names one, else body, by default)
  "widgets": { "gauge": "ticks", "keys": "bank", "slider": "bar", "chart": "bars", "tag": "code", "actions": "tiles", "meter": "segments", "picture": "hud" },
                                    // optional: the shape of controls (below); each one defaults to today's look:
                                    //   gauge arc | ticks, keys separate | bank | rounded, slider round | bar,
                                    //   chart line | steps | bars, tag none | code, actions chips | tiles,
                                    //   meter arc | ticks | segments | bar, picture plain | hud
  "readout": { "bg": "#1E150D", "ink": "#F2AE4A" }, // optional: big numbers in an inset window, ink 4.5:1 on bg
  "text": { "brand": "hana home", "subtitle": "おかえりなさい", "mark": "on" },
                                    // optional: plain text for the rail (brand, up to 24 characters) and
                                    //   under headlines (subtitle, up to 80), and the token (accent | on |
                                    //   warn | danger | glow) a headline's marked words take, 3:1 on the page
  "effects": {
    "glow": 1.1,                    // light glow, 0–2
    "outline": false,               // strong borders (same as "border": "line")
    "elevation": 1,                 // 0 flat, 1 soft, 2 lifted
    "border": "line",               // optional (v0.3.57): line | bevel (raised 3D edge) | brutal (thick lines in `line`, hard offset shadow)
                                    //   | double (double rule) | dashed (stitched) | engraved (grooved rule)
                                    //   | rule (a heavy rule in `line` across the top of cards, no other edge)
    "edge": "line",                 // optional: the color those edges are drawn in: line | accent | glow | on | selection
    "edges": ["accent", "glow"],    // optional: 2–4 of those colors that cards and tiles take in turn, for every
                                    //   border style above; `edge` still colors everything else outlined
    "corners": "round",             // optional: round | bevel (cut) | notch (stepped) | scoop (inward curve) | squircle
                                    //   | leaf (top left and bottom right round, the others square)
                                    //   | chamfer (top right and bottom left cut, the others square)
                                    //   | staggered (a chamfer on odd cards, the top left and bottom right cut on even ones);
                                    //   browsers without `corner-shape` get the nearest they can draw (below)
    "pills": "round",               // optional: round | corners (pills take radius.s and the corner shape, like keys)
    "dots": "round",                // optional: round | square (dots and round knobs, squared at radius.s)
    "shadow": "soft",               // optional: soft | hard (offset, no blur) | long (stepped diagonal) | pressed (inset) | gloss (sheen)
    "focusRing": "solid",           // optional: keyboard focus ring in `focus`: solid | double | dashed | dotted
    "iconStroke": 1.75,             // optional: line weight of outline icons, 1–3
    "selected": "ink",              // optional: what fills selected tabs, chips and segments: ink (with bg on it)
                                    //   | selection (with selection-ink)
    "lit": "fill",                  // optional: lit controls: fill (state-light) | tint (a soft tint, light-colored text)
    "textGlow": 0,                  // optional (v0.3.57): text glows in the accent color, 0–1
    "scanlines": false              // optional (v0.3.57): faint CRT scanlines over everything
  },
  // ---- optional (v0.3.57) ----
  "backdrop": { "pattern": "mesh", "colors": ["#3B1A70", "#0E4A6E"], "size": 32 },
  "glass": { "opacity": 0.55, "blur": 22 },
  // ---- optional: area photos and the nav ----
  "photos": { "layout": "top", "frame": "flush", "height": 150, "fallback": "tint", "reading": "badge" },
  "nav": { "bg": "#434E3D", "ink": "#F6F5EB", "selected": "#5A6551" },  // selected, selectedInk: optional;
                                    //   "frame": "elbow" and "blocks": ["#9AAEE8", …] (1–6) draw it as a console frame
  "texture": { "image": "assets/plaster.png", "size": 240 }  // theme packs only (below); also fit: tile | cover, veil: 0–0.95
}
```

**Backdrops** are drawn by Runewatt from gradients and the theme's colors (1 to 4), over `bg`, fixed
behind the page. A theme names a pattern; it never gives CSS or an image. `size` (8–160 px) spaces
the repeating ones.

| Pattern | Colors |
|---|---|
| `mesh` | Soft blooms of each color in the corners. What glass looks best over. |
| `stars` | First: the stars. The rest: faint nebula glows. |
| `grid`, `dots` | First: the lines or dots. The rest: faint glows. |
| `stripes` | Diagonal stripes of each color (with one color, alternating with `bg`). |
| `checker` | Squares of the first and second colors (or `bg`). |
| `sunset` | A sky through each color down to a horizon, and a grid on the ground in the last one. |
| `grain` | Fine paper grain: specks in each color. |
| `halftone` | First: a halftone dot screen fading down the page. The rest: faint glows. |
| `shapes` | A circle, a quarter disc and a wedge in the first three colors; a fourth draws a bar. |
| `terrazzo` | Scattered chips and confetti in each color. |
| `sunburst` | First: thin rays rising from below the page. The rest: faint glows. |
| `waves` | First: overlapping scalloped arcs. The rest: faint glows. |
| `columns` | First: column rules, `size` px apart with a gutter. Second: tints every other column. The rest: faint glows. |
| `cells` | Round cells packed like a honeycomb, `size` px apart. First: their outlines. Second: their fill. The rest: faint glows behind. |
| `bands` | Racing stripes: a band of each color, `size` px tall (14 by default), across the page a little below the middle. |
| `skyscape` | The live sky over the home, drawn by the app with WebGPU: the sun, moon and stars where they really are, and the weather outside (clouds, rain, snow, fog, lightning), with rain beading and snow settling on the tops of cards. Its hills are the real land around the home (drawn twice as tall) when online maps are on, from `runewatt/geo/skyline`; otherwise they're made up. First: the night tint. Second: the brightest the sky may get. Third: the land. Everything that fills an area stays between the darkest and brightest of them; only small bright marks (the sun, moon, stars, glints) go past. Without WebGPU, a gradient for the hour and the weather. |

Colors that fill areas have to keep `ink` at 4.5:1. Thin marks (stars, grid lines, dots, halftone
dots, rays, arcs, column rules, cell outlines, grain and chips, and the sunset's grid) don't, since
text never sits on them alone.

**Glass** makes `surface` see-through: `opacity` (0.4–0.95) is how much of the surface color shows,
and `blur` (0–32 px) blurs what's behind panels and tiles. Contrast is checked against the surface
mixed over `bg` and over every backdrop color, so text stays readable wherever a panel sits. On
devices set to reduce transparency (`prefers-reduced-transparency`), surfaces are drawn solid.

**Area photos** (Settings › Areas, docs/api.md "Area photos") show on area cards the way `photos`
says. `layout` is `cover` (the default: the photo fills the card behind the text, under a `shade`
of black, 0.55–0.62–0.85, or with `"overlay": "tint"` the accent at that strength), `top` (a band
`height` px tall, 72–240, 132 by default, at the top of the card, `frame`d `flush` to the edges,
`inset` with rounded corners or as an `arch`) or `hidden`. A top band's `fallback` says what an
area without a photo shows there: `none` (no band) or `tint` (the area's icon on a tint of the
accent). The shade can't go below 0.55, where white text over a white photo still reads at 4.5:1;
a tint must keep `accent-ink` at 4.5:1 over the tint laid on black and on white (a tint that
doesn't, from a dashboard theme's palette, falls back to the shade). `"fallback": "texture"` puts the theme's
texture on the raised surface instead (and a tint until the texture has loaded). A top band's
`reading` is `line` (the default: the temperature and humidity on the line under the name) or
`badge` (the temperature on a small frosted badge at the band's top left, and the line counting
the area's devices, entities on one device counted once, with the humidity).

**Textures.** A theme from a theme pack can tile one of the pack's own images over the page:
`texture.image` names it (`assets/…`, PNG, WebP or JPEG, at most 512 px on a side and 256 KiB)
and `size` (16–512 px, 256 by default) is how wide a tile is drawn. Draw the grain or weave into
the image with alpha; it lies over `bg` and any backdrop. With `"fit": "cover"` the image is
artwork instead (at most 1920 px and 1 MiB): it covers the window, centered and fixed, under any
backdrop pattern, and `veil` (0–0.95) lays `bg` over it at that opacity so a busy picture can sit
quietly behind the text (a veil works over a tiled texture too). The pack checks it when it's installed
(docs/dashboards.md, "App themes"); the server then serves it re-encoded, as `asset:<id>`, like a
dashboard background, and `themes/packSync.ts` fetches it into a `blob:` URL only for themes from
an installed pack, so an imported theme can't borrow an image that was never checked. Until it
arrives (and offline) the page is drawn without it.

**Nav colors.** `nav` gives the navigation rail and the phone menu their own `bg` and `ink`, like
a dark rail beside a light page. Muted nav text is the ink at 74% over `bg`, the selected item a
14% wash of it, or `selected` when given (a color, like a soft olive block on a dark rail), with
the nav ink on it, or `selectedInk` when given (dark text on a bright block); the ink, the muted
ink and the text on the selected item must reach 4.5:1. The
focus ring there is drawn in the nav ink. Without `nav` the rail keeps the page's colors.

**Nav frame.** `nav.frame` is `none` (the default: a column in the nav colors) or `elbow`, a
sci-fi console frame drawn on the page background: the rail widens to 9rem and becomes a stack
of flat blocks, under a cap in `nav.bg` whose wide rounded top-left corner turns into a bar
across the top of the page (segments of `nav.bg` and the block colors, with a rounded end and a
rounded inner corner where it meets the rail); each link is a block with its icon at the top
left and its label in caps, in the display face, at the bottom right; the selected one is filled
with `nav.selected` and marked with a stripe of its text color (`nav.selectedInk`, or the nav ink); and the foot (notifications, what's
new, quick actions, Settings) is a trunk in `nav.bg` running to the bottom and rounding off. On
phones the menu button sits in a block of `nav.bg` that turns into a bar along the bottom of the
app bar, and the menu lists its pages as blocks on the page background. `nav.blocks` (1–6
colors) fill the links in turn (repeated as needed; `nav.bg` when absent), and the nav ink must
reach 4.5:1 on each. The frame is `data-nav-frame` on the root (`applyTheme`), and the colors
are `--nav-block-1` to `--nav-block-6`. Without `elbow`, `blocks` are checked but unused.

**Text weights.** `weights` sets how heavy text is drawn, for quiet themes whose faces read best
light: `body` for running text, `label` for tile names, chips, badges and field labels, and
`strong` for buttons, tabs, navigation, values and emphasis. Components never write a fixed
`font-weight` for these: they use `var(--weight-body)`, `var(--weight-label)` (`calc(... + 50)`
where a label is a little heavier) and `var(--weight-strong)`. Headings keep `headings.weight`.
A dashboard with its own theme puts the defaults back, with its `body_weight` as the body weight.

**Selected fills.** Selected tabs, filter chips, segmented choices and play buttons are filled with
`var(--chosen)` and lettered in `var(--chosen-ink)`: the ink and page colors, or, with
`effects.selected: "selection"`, the theme's `selection` and `selection-ink` (already held to
4.5:1). `headings.icons: false` hides the icon in front of dashboard section headings
(`--heading-icon`), and `headings.bar: true` runs those headings into a rounded bar in the
accent color across the rest of the line (`--heading-bar`, `none` or `block`). `headings.rule: true`
draws a hairline in `line` under each section heading's line, with a 77 px stub in `glow` under
the title (`--heading-rule`, `none` or `block`). Both are decoration, drawn as pseudo-elements.

**Caption labels.** `labels` sets the small captions over and beside things: field labels, a media
card's source, a dashboard section's note and the home greeting. They can take the theme's
display, body, numbers or mono face, all capitals or small capitals, and letter spacing, for themes
whose captions read like stamped or printed form labels. Components write
`font-family: var(--label-font, var(--font-body))`, `text-transform: var(--label-transform, none)`,
`font-variant-caps: var(--label-caps, normal)` and `letter-spacing: var(--label-tracking, normal)`.
A theme with a mono face (`font.mono` or `font.faces.mono`) sets its captions in it unless
`labels.font` names another face; `labels.font: "mono"` without one keeps the body face. Code tags
on tiles write `var(--font-mono, var(--label-font, var(--font-body)))`. Settings keeps its own steady captions, and a dashboard with its own theme puts the defaults back.

**Widget forms.** `widgets` changes the shape of controls rather than their colors, for themes
that want hardware-panel forms. Every key is optional and its first value is today's look:
- `gauge: "ticks"` draws the thermostat as a ruled dial: minor and numbered major ticks, lit up to
  the target, a flat pointer for the current reading and a notch for the target (the notch is the
  keyboard slider, as the knob is on the arc).
- `keys: "bank"` joins the thermostat's mode keys, its minus/target/plus stepper, the tile key
  rows and the media card's previous/play/next into one framed row of square keys, 2 px apart on
  the line color, lettered like the caption `labels`. The selected key keeps the selected fill.
  `keys: "rounded"` sets the same rows as bare keys in one pill-shaped track (`surface-2`, ringed
  in `line`), lettered as usual; the selected thermostat mode is a raised `surface` pill in `ink`
  instead of the tone fill. Both keep text readable by the theme's own contrast checks: ink on
  `surface`, muted ink on `surface-2` as for separate keys.
- `slider: "bar"` gives every range slider a flat bar thumb on a thicker square track cut into
  ten steps, like a stepped level bar.
- `chart: "steps"` holds each reading flat until the next one; `chart: "bars"` draws tile
  history as 24 bars, each the mean of its slot.
- `tag: "code"` puts a small boxed code beside tile names, the domain's letter and two digits
  that stay the same for the entity ("L-05"); it is decoration and hidden from screen readers.
- `actions: "tiles"` draws a dashboard's button-row cards as a grid of big tiles (the action's
  icon in a tinted dot over its label and its subtitle) instead of chips in a row, unless a card
  picks its own `options.layout` (docs/dashboards.md). It isn't a variable: the dashboard canvas
  hands the choice to its cards, and a dashboard with its own theme draws chips.
- `meter` sets how dashboard gauge cards draw their value: `arc` (today's smooth arc), `ticks` (a
  ruled arc of square ticks), `segments` (a readout over a row of LED cells) or `bar` (a readout
  over a flat bar), unless a card picks its own `options.style`. Like `actions`, the canvas hands
  the choice to its cards; a dashboard with its own theme uses that theme's `effects.meter`. Warn
  and danger readings take the theme's `warn` and `danger` colors (docs/dashboards.md, Gauges).
- `picture: "hud"` frames the picture of a hero image card (`options.layout: "hero"`) like a
  heads-up display: a veil of the page color thinning to a tint of `glow`, a 28 px grid in the
  accent, a vignette and accent corner brackets (`--picture-hud`, `none` or `block`). The overlay
  never takes a tap, and the picture's caption stays under it as text.

**Readouts.** `readout` sets big numbers (the thermostat's reading and target, sensor tile
readings, the media card's times) in an inset window: `ink` on `bg` in the numbers face, like
digits behind glass, on light themes too. The ink must reach 4.5:1 on the window.

Both are compiled to variables (`widgetVars` in `themes/apply.ts`), and components draw every
form and let the variable pick one, so a dashboard with its own theme puts the defaults back.

**Theme text.** `text` is plain text only: one line, no spaces at either end, and none of the
characters that hide or reorder text (controls, bidirectional marks, embeddings and isolates,
line and paragraph separators, the byte-order mark); both validators share the rule
(`themes/text.ts`, `runewatt-pkg` `theme_text.rs`). It is drawn as text nodes, never markup. The
`brand` sits under the logo in the desktop rail, in the rail's ink, shrinking to fit like the
link labels; the phone menu keeps its own title. The `subtitle` sits under each dashboard's
headline (and the home greeting's) in the caption face and the page ink, so both are covered by
the ink floors already. A `mark` must reach 3:1, the large-text floor, on `bg` and on each
backdrop field. Which words are marked is the dashboard's own `title_mark` (docs/dashboards.md):
a theme can't change what a title says, and a title stays the same text under every theme. It
compiles to `--title-mark`: the `mark` token, else the accent when it reaches 3:1 on `bg`, else
`inherit`, so a mark never becomes unreadable. A dashboard with its own theme takes that theme's
subtitle and mark; one drawn in an app theme (`app:<id>`) takes that theme's.

**Lit controls.** The area card's light chip and the icons of toggle, button and list rows that
are on are filled with `var(--lit)` and drawn in `var(--lit-ink)`. By default that is
`state-light` with dark ink; `effects.lit: "tint"` makes it `state-light` at 20% over `surface-2`
with the light color as the text, moved toward `ink` in small steps until it reaches 4.5:1 there,
for themes where a filled amber chip is too loud.

**Corners, pills and dots.** Every `border-radius` drawn with `var(--radius-s|m|l)` takes the
theme's corner shape; pills (`var(--radius-pill)`: buttons, chips, badges, tabs, search fields,
switch and slider tracks) and dots (`var(--radius-dot)`: status lights, switch and slider thumbs,
icon buttons, avatars) are round unless the theme's `pills` and `dots` say otherwise. Spinners, map
pins and color pickers are always round, and so are native radio buttons. Components only use the
variables: `src/corner-shapes.ts`, a PostCSS step in the build, adds the matching `corner-shape`
after each such radius (not in `:focus` rules, whose rings follow what they surround). Browsers that
can't draw `corner-shape` round every corner, which is the opposite of a cut or stepped corner, so
there (`@supports not (corner-shape: round)` sets `--no-corner-shape: 1`) the same step shrinks the
radius by `--corner-cut` (bevel keeps 40%, notch and scoop 25%) and a leaf keeps its square corners
square (`--corner-odd-cut`); a chamfer keeps its square ones square (`--corner-cut`) and 40% of its
cut ones (`--corner-odd-cut`). A staggered theme sets `--corner-shape-alt` to the other two corners,
and `styles/tiles.css` gives it to every even card and tile, so neighbors are cut on opposite
sides; without `corner-shape` both fall back like a chamfer.

**Pack fonts.** A theme pack can carry WOFF2 fonts with their licenses (docs/dashboards.md, "Fonts
in theme packs"), and its app themes name them in `font.faces`. The server lists the faces each
theme uses with it (`app_themes/list`), and `src/themes/packFonts.ts` loads them only while a
theme that uses them is showing (or pinned by a dashboard, or previewed in Appearance): the bytes
come over the WebSocket (`runewatt/dashboards/font`, so no font URL and nothing for CSP's
`font-src`), go into a `FontFace` under a family named per theme (`Runewatt <theme id> <family>`),
and are kept in IndexedDB for startup and offline. The font stacks put that family before the
built-in `display` or `body` choice, so a theme exported without its pack, a browser without
`FontFace`, or a face that fails to load shows the built-in face. Numbers (`.num`, tile states,
times, gauge and statistic values) use `--font-num`: the `numbers` face, else the display stack.
`--font-mono` is the `mono` face before the built-in `mono` choice (or `font.mono`'s), and
`initial` when the theme names neither. `--title-mark` is the headline mark's color (theme
text, above).

Compiled variables: every token becomes `--<token>`; plus `--radius-s/m/l`, `--font-display`,
`--font-body`, `--font-num`, `--font-mono`, `--glow-k`, `--outline-w`, `--outline`, `--elev-1`, `--elev-2` (shadow stacks tinted
by `--shadow`, or hard ones for `brutal`; `rule` adds its top rule here) and `--elev-k`;
`--edge-outline-1` to `--edge-outline-12` and `--edge-elev-1` to `--edge-elev-12` (per-card
edges, below); `--page-art` and `--page-art-size` (the
backdrop with the texture over it, drawn by `body::before`), `--page-art-position`,
`--page-texture-size` and `--page-texture-position`; `--surface-solid` (the surface color even under glass, for
switch knobs), `--surface-filter` and `--card-blur` (glass); `--text-glow`; `--scanlines` (0 or 1);
`--corner-shape` (one to four values, like `border-radius`), `--corner-shape-alt` (even cards), `--corner-cut` and `--corner-odd-cut`;
`--radius-pill`, `--pill-shape`, `--pill-cut` and `--pill-odd-cut`; `--radius-dot` and `--dot-shape`; `--display-weight`, `--tracking`,
`--title-transform`, `--title-caps`, `--heading-icon`, `--heading-bar` and `--heading-rule` (headings); `--weight-body`, `--weight-label` and `--weight-strong`
(text weights); `--label-font`, `--label-transform`, `--label-caps` and `--label-tracking` (caption labels);
`--gauge-arc` and `--gauge-ticks` (dial forms); `--keys-gap`, `--keys-pad`, `--keys-bg`, `--keys-width`,
`--keys-align`, `--keys-radius`, `--keys-ring`, `--key-grow`, `--key-radius`, `--key-bg`, `--key-font`, `--key-transform`,
`--key-tracking`, `--key-chosen-bg`, `--key-chosen-ink` and `--key-chosen-shadow` (key banks and rounded tracks);
`--thumb-w`, `--thumb-h`, `--thumb-radius`, `--range-track`, `--range-track-radius` and `--range-marks`
(sliders); `--chart-line`, `--chart-steps` and `--chart-bars` (tile charts); `--tile-tag`; `--readout-bg`,
`--readout-ink`, `--readout-font`, `--readout-pad`, `--readout-edge`, `--readout-scale` and `--readout-tracking` (readouts;
the unset ones are `initial`, so components fall back to today's values); `--chosen` and `--chosen-ink` (selected fills); `--lit` and `--lit-ink` (lit controls); `--focus-style` and `--focus-w` (the focus ring);
`--icon-stroke`; `--photo-display`, `--photo-cover`, `--photo-position`, `--photo-h`, `--photo-inset`,
`--photo-arch`, `--photo-shade`, `--photo-overlay-color`, `--photo-ink`, `--photo-fallback-display`,
`--photo-fallback-tint`, `--photo-fallback-image`, `--photo-badge`, `--photo-line`, `--photo-badge-bare` and
`--photo-line-bare`
(area photos: plain values, which the area card mixes with its own scope's padding, corners and
colors); `--nav-bg`, `--nav-menu-bg`, `--nav-surface`, `--nav-ink`, `--nav-ink-muted`, `--nav-hover`,
`--nav-line`, `--nav-selection`, `--nav-selection-soft` and `--nav-focus` (the rail and phone menu
set the page variables from these in their own scope); `--nav-block-1` to `--nav-block-6` (an
`elbow` frame's blocks).
Panels that draw on `--surface` also set `backdrop-filter: var(--surface-filter)`. Themed dashboards
reset the glass, glow, corner-shape, pill, dot, icon-stroke, heading, widget, readout and photo variables in their scope. Derived in CSS with `color-mix()`: `--ink-faint`, `--accent-soft`, `--on-soft`,
`--danger-soft`, `--warn-soft`.

Where the state tokens are used: climate dial and sensor graphs (`state-heat`, `state-cool`), lock
arming (`state-open`), motion tiles (`state-motion`), light glow (`state-light`), token risk dots and
API method badges (`state-cool` GET, `state-locked` POST, `state-open` PUT/PATCH, `state-alarm`
DELETE, `state-motion` subscriptions).

Rules:
- Colors may be hex, `rgb()/rgba()`, `hsl()/hsla()` or `oklch()`. Anything else (including `url(`,
  `;`, `{}`) is rejected, for optional tokens too, so a theme cannot inject CSS.
- Contrast is checked for hex/rgb values; other forms get a warning that the check was skipped.
- Unknown token keys are ignored with a warning. Stored custom themes are re-validated on load.
- There is no user accent override: a theme's colors are its own, and a different color scheme
  in the same look is a palette (built-in palettes, or a pack's app themes joined by `family`).
- `auditTheme()` runs the full WCAG AA audit: 4.5:1 for text (ink and ink-muted on bg, surface and
  surface-2; accent-ink on accent), 3:1 for controls and state colors on surface. With a backdrop
  or glass it adds ink, ink-muted and accent on each backdrop field and on glass over each, and
  state colors on glass. **Every built-in theme passes every row** (`themes.test.ts`).
- `validateTheme()` refuses a backdrop or glass that leaves `ink` below 4.5:1, a photo tint that
  leaves `accent-ink` below it, nav colors whose text doesn't reach it, and a readout whose ink
  doesn't reach 4.5:1 on its window (the audit has the same rows). Unknown `widgets` values are
  refused; unknown `widgets` and `readout` keys get a warning. Theme `text` that isn't plain
  text, runs past its length, or names an unknown mark token is refused, and so is a mark
  below 3:1 on the page or a backdrop field; unknown `text` keys get a warning.

### Built-in themes

| Light | Character | Dark | Character |
|---|---|---|---|
| **Porcelain** (default) | Cool white and cobalt | **Dusk** (default) | Indigo evening |
| **Risograph** | Pink paper, blue ink, printed outlines | **Sodium** | Streetlight amber monochrome |
| **Meadow** | Sage paper, forest green, serif headings | **Terrarium** | Deep green glass, peach and lime |
| **Lido** | Pool tiles and tomato red, rounder corners | **Nocturne** | True black for OLED, brass, serif headings |
| **Signal** | Maximum contrast, outlined | **Arcade** | Purple night, pink and cyan neon |
| **Morning Glass** | Frosted panels over a pastel mesh, rounded type | **Frosted** | Smoked glass over violet, teal and plum blooms |
| **Webring** | Teal checker tiles, silver bevels, Comic Sans headings | **Phosphor** | Green terminal: mono type, glowing text, scanlines |
| **Brutal** | Cream dots, thick black lines, hard shadows | **Synthwave** | Sunset and neon grid behind tinted glass |
| | | **Blueprint** | Drafting-blue grid, mono headings |

Theme changes cross-fade via the View Transitions API (skipped under `prefers-reduced-motion`).

## What's new

On an account's first visit, the current release notes become its baseline: nothing already
present is marked new. The same tray and navigation flags instead show **First steps** for
account access, home settings, connecting devices, organizing rooms and backups. These notes
remain until seen or dismissed, and are reachable from the initial dashboard too. They use
the same **Take me there**, **Got it**, **Mark all seen**, Undo and pointing-out controls.
Later releases still appear as new. Accounts with an existing notes record retain their
release history when upgrading.

`web/src/news.ts` keeps release history, newest first. At most three entries from the last
fourteen days are highlights. Select that fixed window before filtering seen records or
the first-visit baseline: dismissing highlights never feeds an older backlog into the count.
Highlight pips use a steady theme color. The tray offers individual **Got it** actions,
**Mark all seen** with Undo, and a switch to stop pointing things out. Older entries live in
an expandable **Release history** with all rows laid out together and continuous scrolling.

`newsDestinations.ts` opts entries into **Take me there** only when there is a useful exact
destination. Plugin links open that plugin's review or settings sheet, never install it.
Setting links focus the identified field after it loads; network links open its tab even
when Plugins is already mounted. Contextual card announcements have no misleading nearby
page action. An update is marked seen only after navigation succeeds and its target exists.

It's for the people who run the home. Only an admin sees it. Release flags never appear on
a dashboard; first-step flags stay until dismissed. Nothing shows on a share link.

What's been seen is kept with the account on the server (`frontend/set_user_data`, key
`runewatt.news`), so it's cleared once and stays cleared in every browser and on every phone
signed in to that account. The first-visit baseline is stored alongside it. Live accounts
load their own record before displaying flags; another account's or the demo's browser history
is never merged into it. The demo keeps its own browser copy, which follows between tabs.

Adding one: put an entry at the top of `NEWS` (a new `id`, the release date and the page it's
on), and a `<NewPip id="…" />` by the feature, calling
`markSeen(id)` where using it should count as seeing it. The test checks every entry's page is
real.

## The app

Runewatt installs as an app on phones, tablets and computers, straight from the page, with no
app store: **Settings › This device** (`/settings/device`) has **Install Runewatt** where the
browser offers it (Chrome, Edge, Samsung Internet), the **Add to Home Screen** steps on an
iPhone or iPad, and where to look in the menu everywhere else. Installed, it opens in a window
of its own from the home screen or app list.

Browsers allow it only on a secure page: an https address (docs/remote-access.md gives a home
one in a few minutes) or `localhost`. The page says so when that's why it can't, with a link to
that guide (`src/utils/docs.ts`).

- `web/public/manifest.webmanifest` names the app and its icons (`icon-192.png`,
  `icon-512.png`, and `icon-maskable-512.png` for the round and squircle shapes Android cuts).
- `web/sw.template.js` is the service worker. The build (`src/sw-build.ts`, run from
  `vite.config.ts`) writes it to `sw.js` with that build's file list and a version made from
  it, so each release keeps exactly its own files and drops the last release's.
- It keeps the page and the build's files, so the app opens at once, even on a slow connection.
  The page is always asked of the server first and the kept copy used only when the server
  can't be reached. `/api`, `/auth`, anything that isn't a GET, other sites, and files it
  doesn't know always go straight to the server: it never keeps the home's data (the page keeps
  its own last-known state, below).
- What it keeps at install is only what the app needs to open with no connection: the scripts
  and styles the entry and its pages reach, and the fonts the page preloads (about 2 MiB, 0.7
  MiB as sent). Files few homes use are kept the first time they're used instead: other
  languages, the demo's pretend home, the full icon catalogs, the license list, the map picker,
  and theme fonts and pictures (`firstUseFiles` in `src/sw-build.ts`). On a first visit the page
  hands the new worker what it had already loaded, so a demo or language opened once also opens
  offline, and a new release carries over the ones whose files haven't changed.
- A page left open across a release can ask for one of those files after the server dropped it.
  The page then reloads to pick up the new release (`src/staleFiles.ts`): online only, and at
  most once a minute, kept in sessionStorage, so a file missing for another reason can't loop.
- A new release waits: the page shows **A new version of Runewatt is ready** with **Reload**
  (also on the This device page), which tells the waiting worker to take over and reloads once
  it has. An app left open checks for one every hour.
- `src/pwa.ts` starts it after the app mounts, only in a production build on a secure page.
- **Wall tablet** on the same page: **Keep the screen on while Runewatt is open** (the Screen
  Wake Lock, asked for again whenever the page comes back, since browsers let go of it when it's
  hidden; kept in this browser only, `src/wakeLock.ts`) and **Full screen** where the browser
  allows it (not on an iPhone).
- The manifest gives the installed app **shortcuts** (long-press or right-click its icon) to
  Energy, Automations and Entities, and **screenshots** (`web/public/screenshots/`, wide and
  narrow) that Android and desktop browsers show in their install sheet.
- The manifest makes the installed app a **share target**, and the same page writes **NFC
  tags** (both below).
- The same page turns on **notifications** for this device (`src/stores/notifications.ts`), and
  the service worker shows them and opens their page when tapped. See docs/notifications.md.

### Sharing to Runewatt

Installed, Runewatt is a share target: it's in other apps' share menus on Android, and in Chrome
and Edge on Windows, macOS and ChromeOS (Safari on an iPhone or iPad doesn't let web apps be one).
Share a page or some text to it, and it opens `/share-target`
(`src/views/ShareTargetView.vue`) and shows what came. **Share with your home** sends it to the
server (`runewatt/share`), which fires Home Assistant's `mobile_app.share` event as you. Automations
written for Home Assistant's phone apps work as they are:

```yaml
# Pass on a page you share to Runewatt to Sam's phone.
triggers:
  - trigger: event
    event_type: mobile_app.share
conditions:
  - condition: template
    value_template: "{{ trigger.event.data.url is defined }}"
actions:
  - action: notify.runewatt
    data:
      target: sam
      title: "{{ trigger.event.data.subject | default('A link for you') }}"
      message: "{{ trigger.event.data.url }}"
```

The event's data has `subject` (the page's title), `text` and `url`, whichever the sharing app
sent; text that is only a link comes as `url`. `device_id` and `device_name` say which of your
devices it came from when that device gets notifications. The person is the event's
`context.user_id`. A token that can't call actions (a wall tablet's read-only one) can't
share. Nothing is sent without that tap: a link can open the page with anything in it, from
anyone. `web/public/manifest.webmanifest` declares it (`share_target`, a GET with `subject`,
`text` and `url`); files aren't taken.

### NFC tags

A tag holds the address of Runewatt's page for it, `<your address>/tag/<id>`. Holding a phone
to it opens that page (`src/views/TagView.vue`). **Run** tells the server
(`runewatt/tag/scanned`), and the server fires Home Assistant's `tag_scanned` event as you, with the `tag_id` and, when
the phone gets notifications, its `device_id` and `device_name`. Automations start on it with
the `tag` trigger (docs/automations.md#triggers), **An NFC tag is scanned** in the editor.

- **Android:** with Runewatt installed, the tag opens the app even when it's closed. Without it,
  the page opens in Chrome.
- **iPhone:** the phone offers to open the address in Safari, which works where you're signed
  in to Runewatt in Safari. The installed app can't be opened by a tag.
- **Writing tags:** **Settings › This device › NFC tags** writes one with Chrome on Android
  (Web NFC, `src/nfc.ts`), with a random id or one you type, and **Scan a tag** reads one while
  the page is open, Runewatt's or one Home Assistant's phone apps wrote
  (`https://www.home-assistant.io/tag/<id>`). Elsewhere it shows the address to write with any
  NFC app.
- Tags hold the address the app was opened at, so write them from the address your phones use
  away from home too (an https one, docs/remote-access.md).
- A token that can't call actions can't report a scan, as with sharing.
- **The page waits for Run.** A tag's address is also a link, and anyone who has held a phone
  to the tag can send it to you. Opened from a link, the page would otherwise run the tag's
  automations as you. **Scan a tag** in Settings › This device runs them at once, since a link
  can't fake a tag held to the phone.

### When the server can't be reached

Opened away from home, or while the server restarts, the app doesn't land on the sign-in page:
it opens on the **last-known state**, what a signed-in session last showed on this device, and
says so: *Can't reach Elm Street. Showing what it last showed, at 9:42 PM. Trying again…*

- **What's kept** (`src/utils/lastState.ts`): the time, `get_config`, the entity states, areas,
  each entity's area and the hidden entities, plus the last-opened copy of up to 20 dashboards
  (with the list of dashboards and the themes they use). Not the entity registry, services or
  history. Live signed-in sessions only, never the demo house or a share link.
- **Where:** IndexedDB (`src/utils/idb.ts`), one JSON string, since a 1000-entity home is about a
  megabyte. It's written at most every 30 s while states change, and when the page is hidden.
  Over 5 million characters, entities bigger than 8 KB keep only the attributes cards show;
  still over, it isn't written and the previous one (with its own time) stays.
- **Whose:** it belongs to the session's server address and is never shown for another. Signing
  out deletes it, and so does being signed out by the server.
- **Opening:** `hass.resume()` waits up to 6 s for the server. If it can't be reached (or is
  that slow), the app opens with `hass.stale` set to the snapshot's time (0 with none kept), and
  tries again after 3 s, doubling up to every 30 s, and at once when the device comes back
  online or the page is shown. A refused session (`auth_invalid`, a refresh answered 400) still
  signs out as before. Once a try works, live data replaces the snapshot in place: no reload,
  and the dashboard on screen stays until the live one replaces it.
- **What works offline:** Home, the dashboards opened here before, Entities and the entity
  drawer (no history or camera). Controls don't change anything on screen and say *Can't reach
  Elm Street right now. Try again when it's back.* Editing is off. Other pages (route meta
  without `offline: true`) say they need the connection; on Settings that page also offers
  **Sign out**, for a server that moved for good.

## Settings layout and search

On desktop, Settings fills the available viewport with two independently scrolling columns.
The category list fills the left column below its heading and search box; the content scrolls
in the right column. Neither relies on page scrolling or sticky positioning. Settings uses stable typography while theme previews show their own fonts; labels wrap
within their column when needed.
Configuration fields opt out of 1Password's save/fill prompts. Account forms retain their
username and password autocomplete hints.

**Settings › Home › Pick on a map** uses Leaflet. Searching shows the bundled major cities
at once, then, after a pause in typing (or Enter) and with 3 or more characters, addresses and
places from OpenStreetMap with their full address. Choosing one pins it and zooms to street
level, and the pin's address shows under the map. The map is OpenStreetMap's street map
(zoom 1–19), with "© OpenStreetMap contributors" linked in the corner. Both come through the
Runewatt server ([api.md](api.md#maps-and-places)): the browser fetches tiles from
`/api/map/tiles/…` with its token and shows them as `blob:` pictures, so the CSP stays
same-origin. Pinching (two fingers, or a trackpad pinch) and Ctrl/⌘ + wheel always zoom; a
plain wheel scrolls the page until the map has been clicked, touched or focused, and a hint
over the map says to hold Ctrl/⌘. When online search can't be reached the picker says so and
keeps the city list; when tiles don't load it goes back to the bundled Natural Earth country
outlines (zoom 1–7).

With Settings › Home › Maps and places › Look up places and maps online turned off,
and always in the demo, the picker is fully offline: country outlines and major-city search
ship in the frontend build, and nothing is looked up. For exact placement, paste coordinates
or a map URL containing coordinates into the coordinates field (parsed locally, never
fetched). Click to place a draft pin, drag to adjust, then **Save home location**. Keyboard
users can pan using arrow keys and choose **Use map center**. Cancel preserves saved
coordinates. Data provenance is in `web/src/maps/README.md`.

**Use where this device is** asks the browser only when it's pressed. Before asking it checks
that the page is a secure context (browsers share a location only with HTTPS pages and
localhost; on plain `http://` it says to open Runewatt over HTTPS or search or pin on the map)
and reads the geolocation permission where the browser can say; when it's blocked, the message
says how to allow it in the browser's site settings. Why it couldn't is a popup, not an error
in the form. The browser or OS may use its own location provider.

Settings has a side list of pages and a **Find a setting** box (press `/` to focus it). Typing
shows every searchable page at once and hides each section that doesn't contain all the typed
words (case and accents ignored); a page whose name matches keeps all of its sections. Click a
page name to open it; Esc clears the search; "No setting matches" shows when nothing does.
Pages found only by name (Access tokens, API and MCP) are listed without their contents.

The server pages (Home, Local network, Plugins, Plugin limits, Server, Home Assistant, Backups,
Radios) are built from
`runewatt/settings/get` by `ServerSettingsView`: one card per section, one field per setting with
its help text, unit, default, a Reset button when saved, and when the change applies. Fields
save on change (blur or Enter) and show the server's error under the field if it refuses. They
appear only for admins. In demo mode the same settings come from
`web/src/settings/demo-settings.json`, which a test in `crates/runewatt-server/src/settings.rs`
keeps in step with the server.

## Accounts page (`/settings/accounts`)

`AccountsView.vue` with the `accounts` store, on Home Assistant's commands (docs/accounts.md):

| Section | Who | Commands |
| --- | --- | --- |
| Your account | everyone | `auth/current_user`; `config/auth_provider/homeassistant/change_password`, or for an admin with no password yet, `…/create` on their own account (**Give yourself a password**) |
| Passkeys | everyone, on Runewatt | `runewatt/passkeys/list`, `add/start` and `add/finish` (around `navigator.credentials.create`, named after the browser and system), `rename`, `delete` |
| People | admins | `config/auth/list`, `create`, `update`, `delete`; `config/auth_provider/homeassistant/create`, `admin_change_password`, `admin_change_username` |

New passwords are typed twice and checked for length before they're sent. Adding someone is
`config/auth/create`, then `…/homeassistant/create`; if the second is refused, the account is
removed again. The owner's and your own role and **Can sign in** are locked, as the server has them.
Where the page can't make a passkey (no WebAuthn, plain http, an IP address), the Passkeys part
says why instead of offering one; it's hidden on Home Assistant servers.
The demo house answers these commands from `ha/mockAccounts.ts`, where you're Sam, its owner. The
sign-in page says how a new home starts: the first-run token, then a password here.

## Access tokens page (`/settings/tokens`)

Implements docs/contracts/v0.3-api.md section 1 against these WebSocket commands:

| Command | Sent | Expected result |
|---|---|---|
| `runewatt/tokens/scopes` | `{}` | `ScopeInfo[]` (falls back to the built-in catalog in `tokens/model.ts` if absent) |
| `runewatt/tokens/list` | `{}` | `TokenRecord[]` |
| `runewatt/tokens/create` | `{name, scopes[], expires_in_days: number \| "never", kind}` | `{token, record}` |
| `runewatt/tokens/revoke` | `{token_id}` | `{}` |

**Contract deviation:** revoke sends `token_id`, not `id`. On the Home Assistant WebSocket protocol
`id` is already the message id on every command, so a parameter named `id` can't be told apart from
it. The server must read `token_id`.

`unknown_command` or `not_found` from `runewatt/tokens/list` marks the server as unsupported and the
page explains how to make a Home Assistant long-lived token instead. Risk per scope is computed
client-side (`scopeRisk()`) with the contract's rules on top of the catalog: `services:call:` on
`lock`, `alarm_control_panel`, `cover`, `valve`, `siren`, `camera` or `*` is high; `states:read:*` is
review, narrower reads are low; `events:subscribe:*` is high; unknown scopes are high. Creating a
high-risk token requires an explicit acknowledgment. Presets: Read-only dashboard, Lights &
switches control, four for AI assistants (look only; lights; writes automations, with
`automations:propose`; runs the home, with `services:call:*`), Full admin, plus Custom. Deep
links: `/settings/tokens?new=1`, `?preset=<id>` (`readonly`, `lights`, `mcp-look`, `mcp`,
`mcp-automations`, `mcp-home`, `admin`).

**Activity** on each token opens its recent activity (`runewatt/activity/list {token_id, limit: 50}`,
docs/api.md "Activity log"): "Called light.turn_on for Porch", "Porch: off → on", with the transport
(MCP, app or WebSocket, REST API) and how long ago. Changes that followed from the token's request
(a plugin handling its call) are indented and marked "as a result". A server without the command
shows "This server doesn't keep an activity log". Demo mode has sample activity for the MCP token.

## API and MCP page (`/settings/developer`)

- **REST API**: renders `GET /api/openapi.json`, fetched with `Authorization: Bearer <session token>`.
  Operations are grouped by their first tag ("area"), searchable over method, path, summary,
  operationId and `x-runewatt-scope`; details show parameters, request body and response schemas
  (local `#/components/schemas` refs only; remote refs are never followed).
- **WebSocket**: renders `x-runewatt-websocket` (`{name, summary, scope, params, result, subscription}`).
- **MCP**: endpoint `<server>/api/mcp`, the five tools (`read_api` and `run_api` split reads from changes), a generic MCP client JSON
  config and curl JSON-RPC examples, and a button that opens the token builder on the MCP preset.
- In demo mode, or after a fetch failure (on request), the page shows `src/dev/sampleOpenapi.ts` and
  says so.

## History (`/history`)

What chosen entities, areas or devices did over a window (`views/HistoryView.vue`, with its parts
in `web/src/history/`). The picker (`components/TargetPicker.vue`) searches areas, devices and
entities; an area or device stands for its entities, up to 300 at once. The window
(`components/RangePicker.vue`) is the last hour, today, yesterday, 24 hours, 7 or 30 days, or a
custom start and end (up to a year), with Earlier and Later to step through time.

- Sensors with a unit or a `state_class` draw as lines, one chart per unit; everything else as a
  bar of its states (on, resting, unavailable, or a color per state). Bars are drawn only near
  the screen (`components/VirtualList.vue`), so hundreds of entities stay quick.
- History is read in batches (`history/history_during_period`, 100 entities a request, in
  parallel). For lines whose raw history starts after the window does (it's kept 10 days by
  default), one `recorder/statistics_during_period` request gets hourly mean, min and max for the
  rest. The chart shades that part, draws the lows and highs as a band, and the page says from
  when statistics stand in.
- Dragging across a chart with a mouse zooms to that part; Zoom out widens it three times. Hovering
  reads every line at that time. A window that reaches now follows live changes.
- The address holds what's shown: `?entity=a,b&area=x&device=y&range=7d`, or `start` and `end`
  (ISO 8601) for a custom window, so a view can be bookmarked or shared.
- The demo serves made-up hourly statistics for its measuring sensors (`history/mockStats.ts`).

## Logbook (`/logbook`)

What changed in the home, newest first, as sentences (`views/LogbookView.vue`, with its parts in
`web/src/logbook/`): "Front door opened", "Kitchen light turned off by the Kitchen motion
automation". It uses the same picker and window as History (up to 31 days), and the same address
form, so each page links to the other with what's shown.

- Entries come from `logbook/get_events` and `logbook/event_stream` (docs/api.md, "Logbook").
  Nothing picked means everything the token can read. While the window reaches now, the page
  subscribes to the stream, which sends the past and then each new entry; more than 100 entities
  are read in batches of 100 at once, with the stream (unfiltered, filtered in the page) started
  first so nothing falls between.
- Sensors with a unit or a `state_class`, counters and proximity aren't in it (nor offered in the
  picker); History shows them.
- The words fit the device: doors and windows open and close, motion is detected and clears, locks
  lock, people arrive and leave; anything else turns on or off or changes to a state. The cause is
  the activity log's actor ("by Sam, from the app", "by the Porch at sunset automation"), the same
  wording as the entity view.
- The feed is drawn only near the screen (`components/VirtualList.vue`), with a heading per day; it
  keeps the newest 5,000 entries and says so when it reaches them. Clicking an entry opens the
  entity.

## The entity view's history

The entity view (`components/EntityDrawer.vue`) shows the entity's history over the last 24 hours,
7 days or 30 days (`components/DrawerHistory.vue`, 24 hours when opened). It loads the same way as
the History page: a sensor draws as a History chart, with hourly statistics standing in where raw
history doesn't reach (said in a note), and anything else as a bar of its states with a table of
its changes. Dragging across the chart opens History zoomed to that part; *Show in History* opens
History on the entity and window, and closes the view.

## Automations pages (`/automations`, `/automations/:id`)

The list, review queue, editor and the panels are described in
[automations.md](automations.md#the-web-app). They use `runewatt/automations/*` over the WebSocket
(`automation_id` for the id, because `id` is the message id) through `useAutomations`
(`web/src/stores/automations.ts`). A server without that API shows a notice instead.
`/automations/new` starts a blank automation; its id is made from the name and fixed once saved.
Entity fields suggest ids from a `<datalist>` of the entities the token can see. Leaving with
unsaved changes asks first.

## A device's name and area (`/entities?device=<id>`)

Every entity's drawer names its device (next to its area) and links to the device page, which
lists the device's entities. On top of that page, **Device** (`components/DeviceSettings.vue`)
renames the device and puts it in an area, through `config/device_registry/update`
(`name_by_user`, `area_id`; an empty name gives back the plugin's name). An entity without an
area of its own is in its device's area, in the app (`hass.areaName`) and on the server (area
targets, voice), so moving the device moves those entities; entities with their own area keep
it, and the form says how many of each there are. In an entity's own settings the empty area
choice reads "Its device's area (Kitchen)" when the device has one. Members and share links
don't see the form: the command needs `registry:write`.

## Changing several entities at once (`/entities`)

An admin can select entities on the entities page and change them together
(`components/EntityBulkBar.vue`, `utils/bulkEntities.ts`). **Select** next to the search box
starts selecting; so do Ctrl- or Cmd-clicking a row, Shift-clicking (everything from the last row
picked), clicking a row's icon (it becomes the row's checkbox under a mouse), Space on the focused
row, and a long-press on a touch screen. While selecting, a click picks a row instead of opening it,
the list is `aria-multiselectable` with each row's `aria-selected`, and Escape or the bar's close
button stops. Disabled entities get checkboxes in their own list. The bar at the bottom says how
many are selected, offers **Select all** for what the search and filters show, and then:

- **Hide** / **Show** (`hidden_by: "user"` / `null`; entities hidden because a device shows only
  another plugin's entities are left to that device's **Comes from**). Hidden rows say so.
- **Disable** (after a confirm) / **Turn on** (`disabled_by`).
- **Move to area…** (`area_id`, or no area).
- **Remove N**, only for selected entities nothing provides any more, as their own Remove button.

Each is the entity's own `config/entity_registry/update` or `/remove`, eight in flight at a time
over the WebSocket (at most 2,000 per action); the server debounces registry saves, so a burst
costs one write. Entities a change doesn't apply to are skipped, a failure doesn't stop the rest,
and the toast says how many changed and the first error.

## Devices several plugins found (`/entities?device=<id>`)

When two plugins find the same device, the server joins them into one device by the MAC it sees
at the device's LAN address (plugin-api.md, item 9). The device page (`/entities?device=<id>`)
then has **Comes from** (`components/DeviceSources.vue`): each plugin, how many of its entities
are on the device and, once the owner picked one, which show. It appears only for a device with
two or more sources, taken from the device's `identifiers` and the entities' `platform`.

| Command | Params | Result |
|---|---|---|
| `runewatt/device/prefer_source` | `device_id`, `platform: string \| null` | the device entry. **Show only this one** hides the other plugins' entities with `hidden_by: "source"` (dashboards and voice skip them; nothing is removed, and the owner's own hiding is left alone); **Show all** (`null`) shows them again. Entities a plugin adds later follow the choice |
| `runewatt/device/separate` | `device_id`, `platform` | `{device, separated}`. **Separate** (after a confirm) makes that plugin's part a device of its own, under its id from before the join when that's free, unhidden; the two keep `kept_apart` and are never joined again |

The device entry carries `identifiers`, `preferred_source`, `kept_apart` and `former_ids` for
this (`DeviceRegistryEntry` in `ha/registry.ts`). `former_ids` are the ids of devices joined into
this one: the server still takes them for the device wherever a device id goes (device registry
commands, device triggers, conditions and actions, service targets), and the UI resolves them
with `findDevice`, so `/entities?device=<old id>` and the device trigger picker open the joined
device. Separating gives the id back to the separated device. The demo's living room TV is such a device: its own
plugin and the remote hub both found it, and only the TV plugin's entities show.

## Plugin-management API (implemented by runewatt-server)

Served on the same WebSocket under a `runewatt/` prefix (HA clients never send these). The UI detects
an unsupported server via `unknown_command` and shows an explanation instead of the plugin screens.

| Command | Params | Result |
|---|---|---|
| `runewatt/plugins/list` | – | `InstalledPlugin[]` |
| `runewatt/plugins/search` | `query?` | `RegistryPlugin[]` (from configured indexes) |
| `runewatt/plugins/inspect` | `ref` | `RegistryPlugin` (manifest, requested capabilities, provenance) |
| `runewatt/plugins/install` | `ref`, `grants: string[]` | `InstalledPlugin`; error `capabilities_required` if a non-optional capability is missing |
| `runewatt/plugins/uninstall` | `plugin_id` | `null` |
| `runewatt/plugins/set_enabled` | `plugin_id`, `enabled` | `InstalledPlugin` |
| `runewatt/plugins/set_grants` | `plugin_id`, `grants` | `InstalledPlugin` |
| `runewatt/plugins/set_config` | `plugin_id`, `config` | `InstalledPlugin` (validated against `config_schema`) |
| `runewatt/plugins/plan` | `ref` | `InstallPlan` (a fresh request, or an upgrade's diff) |
| `runewatt/plugins/catalog_status`, `refresh_catalog` | – | `CatalogStatus` |
| `runewatt/plugins/worker` | – | `PluginProcess`: the separate plugin processes, one per trust tier, with their lockdown, memory and restarts (process-isolation.md) |
| `runewatt/plugins/from_github`, `github_*` | see plugins.md | installing from a GitHub repository |
| `runewatt/plugins/subscribe` | – | events `{plugin_id, status, needs_setup, resources:{cpu_pct, mem_bytes, mem_limit_bytes, restarts}}` every ~2 s |
| `runewatt/plugins/attention` | – | events `{plugins:{setup, broken}}`: enabled plugins waiting for setup and ones that stopped, now and on each change; the count on the navigation |

Shapes are in `web/src/plugins/types.ts`. Key fields the backend needs to supply:
- `capabilities[]: {id, capability?, scope?: string[], justification, optional?}`.
  `capability` is the **exact grant string** from the manifest grammar (runewatt-pkg), e.g.
  `entities:read:light.*`, `services:call:light.turn_on`, `network:http`; it is what goes into
  `grants` (`grantKey()` in `types.ts` is the single place this is decided). `id` is the
  capability *kind* used for copy and risk (`entities:read`, `services:call`,
  `events:subscribe`, `events:fire`, `network:http`, the `lan:*`, `ble:*` and `dev:serial` kinds;
  `secrets:read` and the older `net:lan` and `net:mdns` are described too). `scope` is the kind's argument (glob, domain
  or host allowlist). Unknown ids render as high-risk with the raw id, so new capabilities
  degrade safely. Runewatt marks every capability `optional: true`: a denied call returns an error
  value and plugins degrade, so users may decline any of them.
- `provenance: {verified, signer?, source_repo?, commit?, log_index?, digest}`. A package signed
  by a trusted ed25519 key has `signer` (the key name; the badge reads "Signed"). One whose
  Sigstore provenance verified (distribution.md) also has `commit` and `log_index`, and the badge
  reads "Verified build".
- `status: running | starting | stopped | crashed | disabled`, `last_error?` (shown verbatim — write it as
  an instruction, e.g. "Plug in the coordinator stick, then restart the plugin.").

## Plugins page (trust, consent, settings)

- **Review panel layout.** Plugin review uses `Sheet`'s footer slot for install/save/cancel
  actions. The content alone scrolls; the action bar stays within the panel on desktop and
  mobile. Metadata columns and pills shrink and wrap long plugin-provided titles and scopes;
  narrow windows stack the metadata labels. Sheets without a footer keep their existing layout.
- **Compact, independent permissions.** `PermissionChoices` groups repeated capability kinds,
  LAN connections, discovery methods and Bluetooth scan filters into fieldsets. Each manifest
  capability retains its exact grant key and its own checkbox; there is no group-wide grant.
  LAN rows distinguish discovered targets, configured hosts, literal ranges, protocols and
  ports. Common transport/risk text appears once; mixed risks remain labeled per row.
  Reasons, exact grant strings and required/optional status remain in expandable details.
  High-risk acknowledgment uses the original selected grants, independent of presentation.
  Discovery help distinguishes host-recorded results from device identity verification.
- **Trust tiers, not author claims.** `ProvenanceBlock` shows the server's `TrustTier`:
  - *Verified build*: Sigstore build provenance pinned by a signed catalog.
  - *Built on GitHub*: installed from a GitHub repository an admin typed, built
    by one of its workflows (attestation checked; plugins.md).
  - *Signed by \<key name\>*: an ed25519 key in your trust store.
  - *Community*: listed in a trusted catalog only.
  - *Unverified*: sideloaded.

  Verified and GitHub builds show the short repository name and a commit link. Workflow,
  transparency-log and digest information lives in a collapsed Build details disclosure.
  Commit links use the trusted provenance repository and full hash, never manifest claims.

  The manifest's `authors` / `repository` only ever appear as "Claims to be from … (not
  verified)". `trustTier()` maps v0.1 servers' `verified: true` to *Signed*, never to
  *Verified build*.
- **Risk comes from the server** (`capability.risk`, from `runewatt_pkg::Capability::risk`). The
  client's table is only a fallback. `events:subscribe:state_changed` and `call_service` are
  high risk.
- **"What it adds to your home"** lists the declared entity types as neutral labels, the
  plugin's namespace, internet hosts (with a warning for plain http) and limits. Installing
  needs an explicit acknowledgment for selected high-risk grants, untrusted packages, plain
  http and upgrade diffs. Declaring lock, cover or other sensitive entity types alone does not
  require another checkbox. The server still enforces ownership, scoped grants, sensitive
  targeting and installer authorization; an upgrade adding sensitive types still needs review.
- **Upgrades:** "Review and install" calls `runewatt/plugins/plan` first. If the new version
  widens what was approved, the sheet shows the diff and installs with `accept_changes: true`
  only after the user ticks "I reviewed what this update adds". Network-catalog results are
  catalog claims (`listing_only`), so the sheet inspects the real package before showing it.
- **Settings:** for plugins with a `config_schema`, the Permissions button becomes Settings and
  the sheet adds a form generated from the schema. It handles string, number and integer (with
  bounds), boolean and enum properties; arrays as one item per line (numbers checked); `multiline`
  strings as a text box; and `password` strings as a hidden field that's never filled in (the
  server says only whether it's set, and leaving it empty keeps it). It validates client-side, and saves through
  `runewatt/plugins/set_config`. The server re-validates against the schema and restarts the
  plugin.
- **Stale catalog banner:** shown when `runewatt/plugins/catalog_status` reports `stale` (the
  fetched catalog didn't verify, so the last good copy is in use, or there is none), with a
  Retry button (`refresh_catalog`).
- **Separate plugin process:** when the setting is on, a card shows the processes from
  `runewatt/plugins/worker`, one per trust tier that has started: its plugins, how long it has
  run, how often it started again, its memory, and why it last ended. Their memory together
  against the shared cap, and the lockdown, are shown once (process-isolation.md).
- Demo mode's catalog uses the same tiers, so `?demo` screenshots no longer overstate what
  ships.

### Theme styles and palettes

Appearance groups Classic palettes under one style per light/dark slot. Porcelain and Lido are the light palettes; Dusk, Sodium, Terrarium, and Arcade are the dark palettes. They share typography, corners, shadows, and glow; their existing IDs and color tokens remain stable for saved selections and exports. Signal includes Risograph, Webring includes Brutal, and Frosted includes Synthwave. Nocturne adds Slate and Graphite; Morning Glass and Frosted each offer three additional glass palettes. `web/src/themes/palettes.ts` adds more palettes to every style (thirty in all, among them Sherbet, Garnet and Hearth for Classic, Fluoro for Signal, Harvest for Meadow, Jade for Nocturne, Aurora for Frosted, Amber for Phosphor and Chalkboard for Blueprint): each is built from its style's base palette, keeps its geometry, fonts, effects, glass and backdrop pattern, and sets every color, the state, notice and backdrop colors included. Add Classic color options through `CLASSIC_PALETTES` and the palette definitions, and map other new palette IDs to their style in `PALETTE_FAMILIES` (`families.ts`), without adding another style card. Imported themes remain individual styles.

The gallery uses equal-height cards with a fixed preview area and palette swatches always present on each card; the swatches wrap into rows, so every palette of a style is visible without scrolling. Selecting a style does not insert or remove controls. Settings typography stays fixed while theme previews retain their own fonts and effects. Palette names and descriptions are available on hover, and swatches have accessible names. Returning to a style during the same visit remembers its palette.

### Styles from theme packs

Official theme packs (`plugins/themes`, docs/dashboards.md "App themes") add whole styles that
aren't built into the web app. Installed packs' themes appear in Appearance next to the built-in
ones, each its own style card, and a dashboard can pin one with `app:<id>`. Each browser keeps a
copy (`runewatt.theme.packs.v1`, re-validated on load), so the chosen look applies at startup and
offline. **Browse themes in Plugins** under the slots opens Plugins › Browse › Themes.

The era styles (Deco, Bauhaus, Letterpress, Teletext, Memphis, Atomic, Millennium, Cottage,
Swiss, Diner and Solarpunk) used to be built in and now ship this way, under the same ids.
`web/src/themes/moved.ts` maps each to its pack and to a built-in stand-in of the same scheme. A
saved choice of one is kept, and until its pack is here:

- the slot shows the stand-in (Deco → Nocturne Jade, Teletext → Phosphor, Atomic → Classic Hearth,
  Millennium → Frosted, Bauhaus and Swiss → Signal, Letterpress → Meadow Harvest, Memphis →
  Brutal, Cottage → Meadow Blossom, Diner → Lido, Solarpunk → Meadow), and a dashboard pinned to
  it shows the stand-in too;
- for an admin, `themes/packSync.ts` installs the pack by itself, once per visit: it searches the
  catalogs for the pack's exact id and installs it only if it's a signed theme pack that asks
  for no permissions (no grants, digest pinned). Every release bundles the official catalog, so
  this works without internet;
- Appearance says which style moved and what's showing instead, with **Install** (an admin), or
  *ask an admin*, *turned off in Plugins*, or *no catalog offers it*, as the case may be;
- with the server out of reach nothing is tried; the stand-in shows until it's back.

A pack's app theme with `family` set is a palette of another app theme in that pack (one of the
same scheme with no `family` of its own): it shows as a swatch on that style's card, like the
built-in palettes, instead of a card of its own. Nightwire's *Ultraviolet* is one. The pack check
refuses a `family` that names anything else, and the web app shows such a theme as its own style.

A pack theme that was here and goes away (its pack removed or turned off) gives its slot back to
the default theme, and isn't installed again. Imports can't use a built-in, pack or moved id.

Theme tokens `notice` and `notice-ink` color first-step/new-feature dots, count badges, popover accents and tray indicators. They default to `accent` and `accent-ink` for older themes; if only `notice` is supplied, contrasting badge text is derived automatically. Built-in palettes define both explicitly.

### About dependency licenses

Settings > About shows the release version followed by **Made with**, a searchable license
inventory with component filters, package versions, project links, SPDX license references,
and expandable local license/notice texts. Data loads only when About is opened. External
links are ordinary links; listing and filtering do not contact registries or license sites.

After changing dependencies, run `npm ci` in `web`, then `python scripts/licenses.py` at the
repository root and commit `web/src/generated/licenses.json`. The generator follows normal
Rust dependencies transitively in the server and first-party plugin workspaces (including
optional/platform variants), production npm packages (including fonts), and bundled Natural
Earth data. Build/test-only tools and separately installed third-party plugins are outside
this inventory. The list is a catalog-wide superset, not a runtime installation report.
Identical license texts are stored once; rows without supplied text say so explicitly.
`python scripts/licenses.py --check` verifies fingerprints of lockfiles and manifests without
network access or a Rust toolchain; the web CI job runs this check. `--offline` generation
works when Cargo dependencies and npm packages are already available locally.

### Icon sets and picker

Material Design Icons 7.4.47 is bundled under `mdi:` (7,447 icons, with aliases and categories
for searching). Runewatt's stroke icons are available under `rune:`. Existing bare internal
icon names remain aliases for `rune:`. Entity defaults use MDI; an entity's saved namespaced
icon takes precedence. No icons are fetched from a CDN or third-party server.

The icon fields in Areas, entity settings, Helpers, scene/script editors and dashboard button
settings open a searchable picker. Its grid reserves the full filtered height while rendering
visible rows, so scrolling does not resize the scrollbar. Arrow keys navigate the grid;
Enter/Space selects. Closing without selecting leaves the field unchanged.

Administrators can upload a JSON set in the picker. A unique namespace is required; `mdi`
and `rune` are reserved and existing namespaces cannot be overwritten. Each icon contains
24×24 SVG **path data**, not SVG markup. A set can optionally use `stroke: true` for outline
icons; otherwise paths are filled. Names and namespaces use lowercase ASCII letters, digits
and hyphens, starting with a letter. The picker offers a downloadable example:

```json
{
  "namespace": "garden",
  "name": "Garden",
  "icons": {
    "leaf": { "path": "M4 20C4 8 12 4 20 4C20 12 16 20 4 20Z", "keywords": ["plant"] }
  }
}
```

Sets persist atomically in `.storage/runewatt.icon_sets` and are included with the server's
configuration backups. Authenticated browsers receive sets through `runewatt/icons/list`
and refresh on `runewatt/icons/subscribe` notifications. Import/delete require admin scope.
The server and browser validate namespace, path syntax and size limits (500 KB / 2,000 icons
per set; server limit 20 sets / 2 MB total). Scripts, images, URLs and SVG markup are not
accepted. Unknown icons render a neutral fallback. Demo imports remain in browser storage.

To update the pinned MDI package: run `python scripts/icons.py` after `npm ci`, regenerate
`python scripts/licenses.py`, and commit both generated catalogs. Web CI checks both catalogs.
