# Dashboards, dashboard themes and theme packs

Runewatt has two theme layers. The **app theme** (see [ui.md](ui.md#theming-spec-app-theme))
dresses the owner's admin UI. **Dashboard themes** dress individual dashboards: they're more
detailed, people can share them, and they come from strangers. This document covers dashboards and
dashboard themes, and the `.rwp` **theme packs** used to share them.

The rule for the whole design: **a theme is data, never code.** It's a JSON document of colors,
numbers and choices from fixed lists. Runewatt validates it, then compiles it into CSS custom-property
values. No CSS text, selectors, URLs, fonts or scripts from a theme ever reach the page.

## Dashboard model

A dashboard is a JSON document (`format: 1`):

```json
{
  "format": 1, "id": "game-night", "title": "Game night", "icon": "sparkle",
  "theme": "pack:runewatt.theme_neon_arcade/neon-arcade",
  "theme_overrides": { "palette": { "accent": "#ff4fd8" } },
  "sections": [
    { "id": "vibe", "title": "Set the vibe", "columns": 6, "theme_overrides": { … },
      "cards": [
        { "id": "scenes", "type": "button-row", "w": 3, "title": "Lights",
          "actions": [{ "label": "Party pink", "icon": "sparkle", "service": "light.turn_on",
                        "target": { "entity_id": ["light.ceiling"] }, "data": { "rgb_color": [255, 79, 216] } }] },
        { "id": "temp", "type": "value-text", "w": 3,
          "options": { "template": "{{ state(sensor.living_room_temperature) | round(1) }}° in here", "size": "l" } }
      ] }
  ]
}
```

- **Sections** are a responsive grid. `columns` (1–12) is the most a section uses. The view counts
  how many columns fit (`ResizeObserver`), and a card's `w` is clamped to that count, so a dashboard
  folds down to one column on a phone. `h` gives the height in rows (1–6).
- **Card types:**
  - `tile`: the rich device tile, picked by domain
  - `toggle`, `slider`, `gauge`, `chart` (up to 6 sensors), `list` (up to 24 entities)
  - `gauge` takes `min`, `max`, `unit` and up to 5 color `bands` (`{from, color}`), plus a look,
    a color and warning levels, see [Gauges](#gauges)
  - `button-row`: up to 8 actions, as small chips in a row or big tiles in a grid
    (`options.layout`, see below)
  - `value-text`: a safe template, see below
  - `image`: a camera, media art, a person or an `image` entity. For a camera,
    `options.camera_view` is `auto` (a snapshot every 10 s, the default) or `live` (the video;
    docs/cameras.md). It can show a theme pack's artwork instead (`options.asset`, see
    [Pack artwork](#pack-artwork)), and `options.layout: hero` frames the picture with a caption
    (`poster` lays the caption over the picture, see below)
  - `climate`, `mood`: home cards, see [Home cards](#home-cards)
  - `glance`, `button`, `area`, `weather`, `markdown`, `logbook`, `statistic`, `alarm-panel`,
    `clock`, `map`, `calendar`, `coming-up`: see [Cards, taps and visibility](#cards-taps-and-visibility)
  - `code`: a card written in JavaScript ([code cards](code-cards.md), a preview behind a
    setting)
- **Layout:** a dashboard's `columns` (1–4) puts sections side by side on wide screens, and a
  section's `span` (1–4) lets it take more than one of them. The view drops to 3, 2 and then 1
  column as the window narrows (1560, 1180 and 820 px), so phones always get one column.
- **House headline:** without a welcome header, the headline sums the house up in a sentence or
  two: lights on, the inside and outside temperature, open doors and windows, and locks, with the
  scenes under it. The home dashboard shows it; any other dashboard shows it once it's turned on
  there. A dashboard's `summary` sets it up, and the editor's House summary box writes it:
  `hidden` (true turns it off, and the home dashboard shows its title instead), `parts` (what it
  says, out of `lights`, `temperature`, `openings`, `locks` and `scenes`; all of them unless set),
  `ignore` (up to 32 lights, doors, windows or locks it leaves out), and `inside` and `outside`
  (the thermostat, weather or temperature sensor it reads; unless set, the first thermostat or
  room sensor inside, and the weather or an outdoor sensor outside). The server checks it in
  `dashboard_home.rs` and the app in `model.ts`. Open doors and windows are open `door`,
  `window`, `garage_door` and `opening` binary sensors, leaving out hidden ones and an
  appliance's own door: one named like an appliance (dishwasher, oven, fridge and so on) or on a
  device that also reports a duration, such as a program's remaining time
  (`dashboards/openings.ts`).
- **Welcome header:** a dashboard's `hero` (`{"eyebrow", "tagline"}`, both optional plain text
  of up to 40 and 120 characters on one line) replaces the headline with a welcome: the eyebrow
  (else the theme's subtitle) in small capitals, "Welcome home, Sam." with the viewer's first
  name in the theme's mark color, and the tagline under it. Each person sees their own name; a
  share link greets without one. The editor's Welcome header box turns it on.
- **Headline mark:** a dashboard's `title_mark` names words from its title for the theme to
  color (theme `text.mark`, docs/ui.md), such as `"title_mark": "spaces"` in *Little spaces*.
- **Screen mode:** a dashboard's `screen` (`{"card": "<card id>"}`, a card on the dashboard)
  shows that one card over the whole page when the dashboard opens, with no app around it
  ([Screen mode](#screen-mode)).
  It is plain text of up to 60 characters on one line (no spaces at either end, nothing hidden
  or reordering), and it marks the first place it occurs. A mark the title doesn't hold marks
  nothing; renaming a dashboard in the editor drops a mark the new name no longer holds. The
  span is the dashboard's data and the color is the theme's, so the title is the same words under
  every theme.
- **Headers:** a dashboard and each section can carry `badges` (up to 8 entity chips; tap for
  details), and a section an `icon`. The editor's Badges row adds and removes the dashboard's.
- **Actions** are service calls only. The target must be an explicit list of `entity_id` values:
  `all`, areas and devices are refused, so you can always see what a button touches. A sensitive
  service also needs `confirm: true`: `lock.unlock`, `lock.open`, alarm arm and disarm,
  `cover.open_cover`, `valve.open_valve`, sirens and the related toggles. The confirmation sheet is
  drawn in the app theme (see [Threat model](#threat-model)).
- **Value-text templates** are a tiny grammar, not Jinja: literal text plus up to 20
  `{{ fn(entity_id[, attribute]) | filter… }}` placeholders.
  - Functions: `state`, `attr`, `name`.
  - Filters: `round(n)`, `upper`, `lower`, `title`.
  - `{% %}`, `{# #}`, nesting and unknown filters are rejected.
  - The output is text, rendered with `{{ }}` interpolation in Vue, never as HTML.
- **Theme cascade:** dashboard `theme`, then dashboard `theme_overrides`, then section
  `theme_overrides`, then card `theme_overrides`. An override layer can set only `palette` (a partial
  palette), `card` (a card style), `background` and `scale`. The same validator checks it.
- **Home** is generated from areas until someone edits it. After the first save it's an ordinary
  stored dashboard. Deleting it restores the generated one.
- **Limits:**
  - 256 KiB per dashboard
  - 20 sections, 60 cards per section, 300 cards in total
  - 50 dashboards and 100 user themes per home

Validation is the same in Rust (`runewatt-pkg::dashboard`, `dashboard_theme`) and TypeScript
(`web/src/dashboards/model.ts`, `theme.ts`). Both run the shared vectors in
`crates/runewatt-pkg/tests/fixtures/dashboard-themes/{valid,invalid}`. The server is the authority, and
the web copy gives instant feedback in the editors.

## Cards, taps and visibility

These close the gap with Home Assistant's Lovelace (see [Lovelace coverage](#lovelace-coverage)).
Every option below is checked by both validators, and `parity.json` keeps them in step (see
[Parity](#parity)).

### Card types

| Type | Shows | Needs | Options |
|---|---|---|---|
| `glance` | icon, name and state for many devices | `entities` (≤24) | `columns` 2–8, `show_name`, `show_state` |
| `button` | one big button | optional `entity` | `icon`, `show_state` |
| `area` | a room: its photo (when it has one), temperature and humidity, climate, media and alert chips, a lights toggle | `options.area` | extra `entities` |
| `weather` | conditions now and a forecast | a `weather.*` entity | `forecast` daily/hourly/none, `days` 1–7 |
| `markdown` | formatted text with live values | `options.text` (≤2000 chars) | |
| `logbook` | what changed recently, newest first | `entities` | `hours`, `limit` 1–50 |
| `statistic` | mean, min, max, change or current over a period | a numeric entity | `stat`, `hours`, `unit`, `graph` |
| `alarm-panel` | arm and disarm, with a keypad when the panel has a code | an `alarm_control_panel.*` | `modes`: home, away, night, vacation |
| `clock` | digital or analog clock, here or in another zone | nothing | `style`, `seconds`, `date`, `time_zone` (IANA name) |
| `map` | where people and phones are, around zones ([Map](#map)) | `entities`: `person.*`, `device_tracker.*`, `zone.*` | |
| `calendar` | month, week, day or list of calendars ([Calendar cards](#calendar-cards)) | `entities`: `calendar.*` | `view`, `week_start` sunday/monday/saturday, `day_start` 0–12, `day_end` 12–24, `colors` |
| `coming-up` | now and next, the week ahead, then the big things further out ([Calendar cards](#calendar-cards)) | `entities`: `calendar.*` | `days` 3–14, `months` 1–12, `long_hours` 1–12, `colors` |
| `climate` | a big room temperature with a comfort word; a thermostat's target and modes, or indoor sensors together ([Home cards](#home-cards)) | a `climate.*` `entity`, or temperature and humidity `sensor.*` `entities` (≤6) | `combine` average/first, `comfort_low`, `comfort_high` |
| `mood` | a tile per home mode or scene, the one in use marked ([Home cards](#home-cards)) | a `select.*`/`input_select.*` `entity`, or `scene.*`/`script.*` `entities` (≤12) | `show`, `labels`, `icons` |
| `slideshow` | pictures from a [picture source](#picture-sources), one after another | `options.source`: a source's id | `interval` 5–3600 s (30), `order` shuffle/name/newest, `fit` cover/contain, `crossfade` (on), `caption` name/date/both, `clock` time/date/both |
| `floorplan` | a picture of the home with live devices on it and rooms tinted by their state ([Floor plan](#floor-plan)) | nothing (with rooms and no picture, the rooms are drawn as the plan; with neither, a list) | `asset`, `floor`, `image` photo/drawing, `items` (≤48), `rooms` (≤16), and [in 3D](#in-3d) `in_3d`, `width_m`, `openings` (≤48), `furniture` (≤96) |
| `device` | a drawing of the device on a stage, what it's doing, its battery or what's playing, and its everyday controls ([Device and power flow](#device-and-power-flow)) | an `entity` | `art`: a drawing's name, picked from the device when unset; `asset`: your own picture in its place, `fit` `contain` or `cover` |
| `power-flow` | the home's power, live, on a drawing of the house: solar, grid, battery and home, with moving lines ([Device and power flow](#device-and-power-flow)) | nothing (it finds power sensors) | `solar`, `grid`, `battery`, `home` power `sensor.*`, `battery_level`, `invert_grid`, `invert_battery`; `asset`: your own picture of the home, `spots`: where each reading sits on it |
| `code` | a card written in JavaScript, sandboxed ([code cards](code-cards.md)) | `options.card`: a code card's id | `config`: an object (≤4 KiB as JSON) handed to the card |

The older cards got options too:

- `list`: `filter` (active, inactive, unavailable) and an `empty` message, which together cover
  Lovelace's entity-filter card.
- `chart`: `style` line, area or bar. Bars are hourly averages. A screen reader hears each line's latest reading, low and high, and can read the averages as a table.
- `image`: `entities` (≤6) shown as badges over the picture, like a picture-glance card.
  `layout` is `photo` (the default, edge to edge), `hero` (the picture framed inside the card,
  with the title in the display face and a `subtitle` of up to 80 characters under it) or
  `poster` (edge to edge, the subtitle and a big title in white over a shade at its foot). A
  poster can carry a frosted `chip` at its top (plain text, up to 40 characters) with a
  `chip_icon` (a heart when left out).
- `button-row`: `layout` is `chips` (small buttons in a row) or `tiles` (big tiles in a grid, each
  the action's icon over its label and its `subtitle`, for scenes and scripts). Unset, the theme
  picks: an app theme's `widgets.actions`, else chips; a dashboard with its own theme draws chips.
  Each action can carry a `subtitle`, plain text of 1–40 characters (no control characters), drawn
  only on tiles. The card editor has Layout and a line under each button.

```json
{ "id": "scenes", "type": "button-row", "w": 6, "options": { "layout": "tiles" },
  "actions": [ { "label": "Morning", "subtitle": "Soft light to wake up to", "icon": "mdi:weather-sunset-up",
                 "service": "scene.turn_on", "target": { "entity_id": ["scene.morning"] } } ] }
```

### Home cards

Two cards for the top of a home page, used by Hana's *Little spaces*:

- **`climate`** shows the room's temperature in large type with a word for it: "Just right."
  inside the comfort range, else "A bit cool." or "A bit warm." The range is `comfort_low` to
  `comfort_high` (−50 to 150, low below high), else 68–76 °F or 20–24.5 °C.
  - With a thermostat (`entity: climate.*`) it reads the thermostat, with − and + buttons for its
    target (sent once you stop pressing, within its limits and step) and up to five of its modes
    as pressed-or-not buttons. Its footer shows the room's reading and humidity.
  - With sensors only (`entities`, up to 6 `sensor.*`), it says Indoors and shows their average
    (`combine: average`, the default) or the first one's reading (`first`), each sensor's reading
    when there are several, and the humidity sensors' average. There are no controls, since
    nothing can be set. Temperatures in a unit other than the first sensor's are left out.
- **`mood`** draws a tile per option of a home-mode select (`entity`), or per scene or script
  (`entities`). A tap calls `select_option` or `turn_on`. The tile in use is marked with the
  theme's `on` color and a dot, and pressed for screen readers: the select's current option, the
  scene turned on most recently in the last six hours, or a script while it runs. `show` lists
  which options appear (1–12), `labels` and `icons` rename and re-icon them by option or entity
  id (plain text up to 40 characters, icon names). Unset, known modes get names ("At home",
  "Goodnight") and icons from their words.

```json
{ "id": "climate", "type": "climate", "w": 2, "h": 3,
  "entities": ["sensor.den_temperature", "sensor.loft_temperature", "sensor.den_humidity"] }
{ "id": "mood", "type": "mood", "w": 6, "entity": "select.home_mode",
  "options": { "show": ["home", "away", "night"], "labels": { "night": "Lights out" } } }
```

Both validators check the shapes (`crates/runewatt-pkg/src/dashboard_home.rs`, `web/src/dashboards/model.ts`), and both
list the services the cards call for consent. A section of mood cards alone gets shorter rows.

### Pack artwork

An image card can show artwork from an installed theme pack instead of a device's picture:
`options.asset` is `asset:<id>`, the id Runewatt gave the pack image when it re-encoded it
(64 lowercase hex). Such a card needs no `entity`. It stays pure data:

- `asset` never takes a URL, a path outside a pack or an SVG. Both validators refuse anything but
  `asset:<64 hex>`, and inside a pack's own template `assets/<file>` (PNG, WebP or JPEG).
- In a template the card names the pack's own file (`"asset": "assets/window.webp"`). Installing
  checks that the file is in the pack, and reading the pack rewrites it to that image's
  `asset:<id>`, as for theme backgrounds.
- `save` refuses an `asset:` id that isn't an image of an installed pack or a picture in the picture
  library, unless the stored copy
  (or, for `duplicate`, the source) already showed it, so a dashboard whose pack was removed can
  still be edited. The card then says the picture isn't installed.
- The browser shows only the `blob:` URL it made from the bytes `asset` returned. There's no new
  CSP allowance and no remote fetch.

The card editor lists the picture library and every installed pack image except pack icons
(`assets/list`) as thumbnails under Picture, in two groups (Your pictures, From theme packs), with
Layout and a subtitle beside them. Hana, Nightwire and Shipboard start their templates with a hero
card:

```json
{ "id": "hello", "type": "image", "w": 4, "h": 3, "title": "Welcome home.",
  "options": { "asset": "assets/window.webp", "layout": "hero",
               "subtitle": "A familiar place. A softer pace." } }
```

Options are typed per card type. An option a type doesn't take is refused, not ignored.

### Picture library

Anyone who may save dashboards (`dashboards:write`, full view) can add their own pictures for image
cards and theme backgrounds. Under Picture the editor has an Add picture tile (a file picker), and the
field takes a JPEG, PNG or WebP dropped onto it (outlined, with "Drop to add", while one is dragged
over) or pasted while it has focus. A floor plan's field also takes an SVG drawing, which the
browser turns into a PNG first ([Floor plan](#floor-plan)). Each picture has a menu to rename or
remove it.

- `pictures/upload` takes the file as base64 `data` (at most 3 MiB, as for area photos) and an
  optional `name`. The server re-encodes it through the image pipeline below
  (`theme_pack::process_upload`, which sniffs the type from the bytes and applies EXIF orientation
  first), so SVG and anything that doesn't decode is refused and no metadata is kept. The same bytes
  twice give the same picture. The browser shrinks a file over 2.5 MB, or over 4096 px, before
  sending it, so a phone photo fits under the WebSocket's 4 MiB message limit.
- Pictures are kept as `<config>/dashboard-pictures/<sha256>.png|jpg`, indexed by
  `.storage/runewatt.dashboard_pictures` (name, size, when added). Backups take both. At most 100
  pictures; names are trimmed to 60 characters.
- A picture's id is the sha256 of its re-encoded bytes, so cards and themes name it like pack
  artwork (`asset:<id>`) and `asset` serves it the same way.
- `pictures/delete` doesn't remove a picture a dashboard or user theme still shows unless `force` is
  set; it answers `{deleted: false, used_by}` so the editor can say where and ask first. Cards that
  showed it then show an empty frame until another picture is picked.

### Picture sources

A picture source is a named, ordered set of pictures that slideshow cards and e-ink frames
(docs/eink.md) show. The server code is `crates/runewatt-server/src/picture_sources/`, and the
sources are kept in `.storage/runewatt.picture_sources`. There are four kinds, two of them built in:

- **`library`** ("All my pictures", built in): every picture in the [picture library](#picture-library).
- **`eink`** (built in, when the server runs e-ink frames): the frames' own photos.
- **album**: pictures picked from the library. Membership is kept with the library
  (`albums` on each picture in `.storage/runewatt.dashboard_pictures`), so a picture can be in
  several albums, and removing an album leaves its pictures in the library. Anyone who may change
  the picture library (`dashboards:write`, full view) can make one.
- **folder** (admins only): the JPEG, PNG and WebP files in a folder on the server and the folders
  under it, each dated by its last-modified time.
  - It must be inside an allowed root: the config folder's `pictures/` (made at start), plus the
    folders in Settings › Server › Pictures (`picture_folders`, one per line), or, while that's
    empty, `--picture-folder` / `RUNEWATT_PICTURE_FOLDERS` (comma-separated). The Docker image
    sets `RUNEWATT_PICTURE_FOLDERS=/pictures`, so mount photos read-only:
    `-v /path/to/photos:/pictures:ro`.
  - Every path is canonicalized when the folder is added, at each scan and at each read. A
    symbolic link that leads out of the folder, or one swapped in after a scan, is skipped.
  - The walk stops at 8 folders deep, 2,000 folders and 5,000 pictures (`truncated` is then set),
    and skips hidden files and folders and files over 40 MiB.
  - It's walked again every 15 minutes, and at once with `rescan`.
- **url** (admins only): one image fetched from an http or https address every 1–1440 minutes
  (10 by default), such as a webcam's still or a radar map. It uses the outbound-fetch policy the
  server uses for other addresses an admin types in (camera stills, off-site backups). That
  policy allows your own network, so a camera on the LAN works. The host is resolved once per
  fetch and the connection pinned to the checked address. Link-local (cloud metadata),
  multicast and unspecified addresses are refused. No redirects are followed, no proxy is used,
  and addresses with a user name or password are refused. The answer must be an image (not SVG)
  of at most 8 MiB, within 15 seconds. The last good picture stays until a fetch succeeds, and
  the error is shown with the source.

**Pictures are never served as found.** Each is decoded by the e-ink photo decoder (JPEG, PNG or
WebP sniffed from the bytes, at most 40 MiB and 16000 px a side, turned upright), shrunk to the
next of 480, 960, 1440 or 2048 px wide and encoded as a new JPEG. Location, camera details and
anything else in the file are dropped. The copies are kept in `<config>/picture-cache/` by the sha256
of the original and the width. That cache holds at most 512 MiB, dropping the least recently used
copies first, and decodes run two at a time. An item's id is the first 16 hex digits of its file's
sha256, so it survives renames.

**Who may see them.** This follows the dashboard asset routes:

- Any token that may read dashboards (`dashboards:read`) sees every source.
- A share link or kiosk token scoped to a dashboard (`dashboard:<id>`) sees only the sources that
  a slideshow card on that dashboard shows.
- Card tokens see none.
- A folder's path and an address's URL are shown to admins only.

The images load from
`GET /api/runewatt/pictures/{source_id}/{item_id}?w=<width>&token=<token>`. Here `token` is the
one `items` hands out: it's signed for that source, lasts an hour, and stops working when the API
token it was issued to is revoked. A bearer token that may read the source works as well. Answers
are `Cache-Control: private`, `nosniff` and sandboxed by CSP.

**Backups** keep the sources (`.storage`). They leave out `picture-cache/` (it's rebuilt) and the
config folder's `pictures/`: photos are often large, and they're your files, not Runewatt's.
Back them up with the rest of your photos.

| Command (`runewatt/pictures/sources/…`) | Scope | Params |
|---|---|---|
| `list` | `dashboards:read` | – (`[{id, name, kind, builtin, count, updated?, error?, truncated?, path?, url?, every_minutes?}]`, built-in sources first) |
| `items` | `dashboards:read` | `source_id` (`{source, items: [{id, name, date?}], path, token, expires}`) |
| `add` | `dashboards:write` | `kind` album/folder/url, `name`, then `pictures?` (library ids), `path` or `url` + `every_minutes?` |
| `update` | `dashboards:write` | `source_id`, `name?`, `pictures?`, `path?`, `url?`, `every_minutes?` |
| `remove` | `dashboards:write` | `source_id`, `force?` (`{removed, used_by}`; a source a dashboard or frame shows stays unless `force`) |
| `rescan` | admin | `source_id` (walk a folder or fetch an address now) |

At most 32 sources besides the built-in ones. Plugin source kinds (a plugin that lists pictures,
such as a photo service) are planned. The model is ready for them: a source is an id, a name, a
`kind` with its own settings, and a list of items with an id, name and date, read through one
function per kind, and the same decoding and access rules apply to every kind.

### Slideshow

A `slideshow` card shows a source's pictures one at a time, every `interval` seconds, in the
chosen `order`:

- `shuffle` (the default) deals each round afresh.
- `name` and `newest` sort the pictures.

`fit: cover` fills the card. `contain` shows the whole picture over a blurred copy of itself.

- **Loading:** the next picture is loaded and decoded before it's shown, at a width that suits the
  card and the screen's pixel density.
- **Crossfade:** pictures fade into each other unless `crossfade` is false or the browser asks for
  reduced motion.
- **Hidden pages:** the card pauses while the page is hidden.
- **Refreshing:** the card asks for the list again every 10 minutes, when it wraps around and
  before its token runs out.
- **Overlays:** `caption` puts the picture's name and/or date at the foot, and `clock` puts the
  time and/or date at the top.

The card editor has a source picker with a **New picture source** form:

- an album from your pictures, for anyone who may edit dashboards;
- a folder or address, for admins only.

### Floor plan

A picture of the home, from the [picture library](#picture-library), with devices placed on it and
rooms drawn over it. Positions are fractions of the picture (0 to 1 from its left and top edge),
kept to four places, so a plan fits any card size and any shrunk copy of its picture.

```json
{ "id": "ground", "type": "floorplan", "w": 4, "h": 4,
  "options": { "asset": "asset:<sha256>", "floor": "ground_floor", "image": "drawing",
    "items": [ { "entity": "light.kitchen", "x": 0.71, "y": 0.3 },
               { "entity": "lock.front_door", "x": 0.34, "y": 0.89, "label": "Door", "show": "name",
                 "hold_action": { "action": "more-info" } } ],
    "rooms": [ { "area": "kitchen", "points": [[0.55, 0.07], [0.95, 0.07], [0.95, 0.65], [0.55, 0.65]] },
               { "area": "hallway", "points": [[0.05, 0.65], [0.72, 0.65], [0.72, 0.93]], "tint": "motion" } ] } }
```

- `asset` is a library picture (or pack artwork), like an image card's. The picture field also takes
  an **SVG** drawing: the browser draws it onto a canvas as a PNG (1920 px on the long edge) and sends
  that, so the server still only ever sees and serves PNG, JPEG or WebP. The SVG is loaded as an
  `<img>` from a `blob:` URL, where it runs no script and loads nothing from elsewhere.
- `floor` is a floor registry id: the card's title when it has none, and its areas' devices come
  first when placing. `image: drawing` marks a line drawing on a light or clear background: it is
  blended into the card, and turned light-on-dark in dark themes, so one plan reads in all of them.
- Each of `items` names an `entity` and its `x` and `y`, and may set a `label` (plain text, ≤40),
  an `icon`, `show` (`icon`, `name` or `state`; unset, a sensor shows its value and anything else
  only its icon) and its own `tap_action` and `hold_action` ([Tap and hold](#tap-and-hold)). A
  device behaves as a `button` card with that entity: a light toggles, anything else opens its
  details. Calls are listed at consent like any card's. The card itself takes no tap.
- A light that's on glows in its color, as bright as it shines.
- Each of `rooms` names an `area` and 3–24 `points`, and is tinted by `tint`: `lights` (the
  default: lit while any light in the area is on, stronger the brighter), `motion` (a motion,
  occupancy or presence sensor in the area is on), `temperature` (clear from 19 to 23 °C, cooler or
  warmer beyond, full strength 6 °C out; the reading is shown in the room) or `none`.
- Each device is a button named by its name and state ("Kitchen pendants: 50%"), so a screen reader
  reads the plan as a list of devices. The card also has a list view (a toggle in its header), which
  is the only view while it has no picture, and zoom steps. Pinching zooms the page as usual.
- A reader who can't see a device doesn't get it: `get` and `export` drop the plan's devices whose
  entities (or more-info entity, or call targets) the token can't read, and keep the rest.
- In the editor a device is added from the list under the plan (Add puts it in the middle; it can
  also be dragged onto the plan), then dragged or moved with the arrow keys (Shift for bigger
  steps). Delete takes it off. Add room starts a square for the next area; Edit shape shows its
  corners, which move the same way, and Add corner splits the edge after the chosen one.
- With no picture, the rooms are the plan: each is drawn as a floor with walls, named, and lit
  by its tint, and the devices sit on it as usual. The editor's **Lay out my rooms** gives every
  area on the card's floor a room in a grid that shares its walls, as a start to drag into shape.
- Templates and theme card styles that use `floorplan` need manifest format 1.7, or 1.9 with anything
  from the 3D view below.
- `web/src/dashboards/floorplan.ts` holds the geometry and tints, and
  `crates/runewatt-pkg/src/dashboard_floorplan.rs` the server's checks.

#### In 3D

A plan with rooms can be shown as a house: walls, furniture, doors and windows, lit by the lamps that
are on and by the sun where it is now. The **3D** button in the card's header switches it, and
`in_3d: true` starts it that way. Drag to turn it, scroll or pinch to zoom, tap a floor to go in.

```json
"options": { "in_3d": true, "width_m": 14,
  "rooms": [ { "area": "living_room", "points": [[0.05, 0.05], [0.6, 0.05], [0.6, 0.9], [0.05, 0.9]],
               "curves": [0, 0, 0, 0.4], "material": "wood", "wall_color": "#dcd4c8" } ],
  "openings": [ { "kind": "door", "style": "sliding-glass", "panels": 5, "width": 4.5, "x": 0.3, "y": 0.05 } ],
  "furniture": [ { "kind": "sofa", "style": "corner", "x": 0.3, "y": 0.6, "turn": 180, "color": "#6b7f5e" } ],
  "items": [ { "entity": "media_player.tv", "x": 0.58, "y": 0.4, "body": { "kind": "tv", "inches": 77 } } ] }
```

- `width_m` (3 to 100, 12 when unset) is how many meters the whole plan is across. Everything else is in
  meters.
- A room's `curves` bends its walls: one number for each, starting with the wall after the first corner,
  from -1 (in) to 1 (out), where 1 is a half circle. `material` is `wood`, `tile`, `carpet`, `stone` or
  `grass`; `floor_color` and `wall_color` change the colors; `open: true` leaves out the walls, for a
  terrace or garden.
- `openings` (≤48) are doors, windows and gaps. Each sits in the wall nearest it. `furniture` (≤96)
  stands where it's put, `turn`ed clockwise in degrees.
- Each kind of thing is one model with settings, and a `style` is a named set of them: `sliding-glass`
  is a door that slides, in glass, and `panels` can still be anything from 1 to 12. A setting of the
  element's own wins over its style's. `crates/runewatt-pkg/src/plan_elements.json` lists every kind with
  its settings, limits and styles, and both the server and the editor read it from there. The web app
  has a copy, `web/src/dashboards/plan3d/elements.json`, and a test keeps the two the same. A new
  style is an entry there and its name in `en.json`.
- Every piece of furniture takes a `width`, `depth` and `height` in meters, up to three colors (`color`,
  `color2`, `color3`, the one there's most of first) and `lift`, its height off the floor. A wider sofa
  keeps its arms and gets longer between them, and a second color that's a shade of the first follows
  it. A style of furniture is a model of its own, with its usual size and colors in
  `web/src/dashboards/plan3d/furniture.ts`. The models are Quaternius'
  [Ultimate House Interior Pack](https://poly.pizza/bundle/Ultimate-House-Interior-Pack-2SXnFbwFzm)
  (CC0-1.0), made into `decor.json` by `scripts/decor.py`; pieces the pack lacks are built from boxes and
  cylinders in the same file.
- An item's `body` says what its device looks like: a `lamp`, `tv`, `speaker` or `robot`. Lights, media
  players, vacuums and mowers have one without asking, and anything else, such as a plug with a lamp on
  it, can be given one. Without a body it's an icon over its spot.
- Things show the state of the home. Lamps shine in their color and brightness, on their own room only.
  A TV shows the picture of what's playing with its app's logo in the corner, or the logo of the app or
  input alone (`screen`: `auto`, `app` or `art`). A door sensor, garage door or window shade within 1.3 m
  of an opening moves that door or shade.
- **Open the floor planner** in the card's editor has it all on one screen, with the house in 3D
  beside the plan. Rooms are dragged out and their corners snap to others; corners two rooms share
  move together. A wall bends by the handle in its middle, and the next room's side with it. Doors
  and windows slide along the walls, and furniture turns its back to a wall it's put against. Typing a
  wall's real length sets the scale of the whole plan. Holding Alt while dragging doesn't snap.
- three.js draws it (`web/src/dashboards/plan3d/`), loaded only when a plan is shown in 3D. It draws a
  frame only when something changes. A screen that can't keep up first gets fewer pixels and no
  shadows, then the flat plan, with a line saying so and **Try again**; that's remembered on the device.

### Device and power flow

Runewatt ships its own set of drawings, so a dashboard looks finished with no pictures uploaded.
They are isometric line art built from shapes in `web/src/art/` (one projection and one light, so
they match), filled from the theme's colors, and they show state: a lamp glows, a vacuum's light
comes on while it cleans, a battery fills. There are drawings for a vacuum, mower, speaker, TV,
thermostat, camera, lock, garage door, blinds, fan, lamp, washer, car, bin, battery, charger,
plug and sensor, and one of the house.

```json
{ "id": "vac", "type": "device", "entity": "vacuum.downstairs", "w": 2, "h": 1 }
{ "id": "flow", "type": "power-flow", "w": 4, "h": 3,
  "options": { "solar": "sensor.solar_power", "grid": "sensor.grid_power", "invert_grid": true } }
```

- `device` picks its drawing from the entity's domain, device class and name; `art` names one
  instead. Its buttons are the few everyday ones: start, pause and dock for a vacuum or mower;
  previous, play or pause and next for a player (as its features allow); on or off for a light,
  switch or fan. Locks, alarms, covers and the like get no buttons on the card; the picture opens
  their details. The battery comes from a `battery_level` attribute or a
  `sensor.<name>_battery` sensor.
- `power-flow` reads watts (W, kW or MW). With no sensors set it finds them by their power device
  class and names. Signs follow Home Assistant's energy settings: the grid is positive while
  importing and a battery while discharging; `invert_grid` and `invert_battery` turn a meter that
  counts the other way around. With no `home` sensor, the home is what the others add up to. Each
  line's dash runs toward the home or back out, faster with more power, and rests under 10 W;
  it is still with reduced motion. Each reading is a button that opens its sensor, and the title
  says how much of the home's power comes from the sun and the battery.
- Either card can show your own picture instead of Runewatt's drawing: `asset` names a picture
  from the library (`asset:<id>`, or `assets/…` in a pack's own template), never a URL, and the
  card editor's picture picker sets it.
  - A device card shows it whole on the stage (`fit: contain`, the default) or filling the stage
    edge to edge (`fit: cover`).
  - A power flow card draws over it: `spots` places `solar`, `grid`, `battery`, `home` and the
    `hub` (the meter the lines meet at) as `[x, y]` fractions of the picture, 0–1 from the top
    left. A straight line runs from each reading to the hub, and from the hub out to the home.
    A place left out stays where Runewatt first put it. In the card editor you drag each one
    onto the picture, or move the one in focus with the arrow keys (Shift for bigger steps), and
    Put them back clears `spots`.

```json
{ "id": "flow", "type": "power-flow", "w": 4, "h": 3,
  "options": { "asset": "asset:9d00…e78d", "spots": { "solar": [0.2, 0.15], "hub": [0.55, 0.5] } } }
```

- A share link or kiosk token reads the power flow card's sensors like any card's entities.
- Templates and theme card styles that use `device` or `power-flow` need manifest format 1.9.

### Map

The map card draws its zones to scale around home, with people and trackers on them, in the
browser. There are no map tiles, so no map service learns where anyone is (the page's CSP
allows images from the server only), and nothing on it links away.

- North is up. The card fits every zone and everyone within 25 km of home, and a scale bar says
  how far is how far, in miles and feet when the home uses them.
- Someone farther away is shown at the edge, toward them, with how far and which way
  ("504 km west").
- A person or tracker with no coordinates is shown in the zone their state names (a ring marks
  them as not exact), or listed under the map ("Jordan: Away").
- GPS accuracy is drawn as a dashed circle when it's bigger than the marker. Markers on top of
  each other fan out. Tapping one opens its details.
- A new map card starts with every person and zone. Pictures show only when the server serves
  them (`/api/image/…`); otherwise it's the person's initials.
- `web/src/dashboards/map.ts` holds the geometry, tested in `map.test.ts`.

### Calendar cards

Both cards show calendar entities only, read with `runewatt/calendars/events`
([calendars](calendars.md#websocket)): one request for all of a card's calendars and one
bounded range, so they work for share links and kiosk tokens that can read those calendars and
nothing more. Each calendar has a color, from `colors` (hex, by the order of `entities`) or a
palette. Times follow the home's time zone (from its config, not the browser's), and 12- or
24-hour clocks and the first day of the week follow the app's language with the browser's
region; `week_start` overrides the latter. Tapping an event shows its title, when, length,
location, description and calendar. All-day events with the same name on the same calendar
that meet or overlap are shown as one event across their days (`mergeRepeats` in
`calendar/events.ts`), since calendars often write a break or a trip as one all-day event a day.

- **`calendar`** switches between month, week, day and list views on the card (`view` is where
  it starts), with previous, today and next. All-day and multi-day events are bars across the
  days, timed ones sit at their time in the week and day views with overlaps side by side, and a
  line marks the time now. Week and day views show `day_start` to `day_end` (7 to 22 unless set)
  and stretch to fit events outside them. Events are placed by wall-clock time, so on a
  daylight-saving day 9:00 still sits on the 9:00 line. The card reads the range its view
  shows, again every five minutes, and soon after a calendar's state changes.
- **`coming-up`** is for a screen on the wall. At the top, what's on now with how far through it
  is and how long is left, and what's next with a countdown; then the next `days` days (7 unless
  set) day by day, with their events and the free time between them. Below, the big things
  further out, up to `months` months ahead (6 unless set), as tiles grouped by next week, later
  this month, next month and then by month. Each says how far away it is ("In 12 days", "In 3
  weeks", "In 2 months"), its dates and its length, and longer events get bigger tiles. The
  further out, the bigger an event has to be to show:

  | Starts in | Shows |
  |---|---|
  | the first `days` days | everything |
  | up to 4 weeks | all-day and multi-day events, and ones of `long_hours` hours or more (3 unless set) |
  | up to 3 months | all-day and multi-day events, and ones of about a day (20 hours) or more |
  | further | events of 3 days or more |

  It shows at most 12 tiles further out and counts the rest, and leaves out the rest of an
  all-day run the week already shows (a break that starts this week).

  The top refreshes every minute and its events every five; the long range is read once an
  hour, or soon after a calendar's state changes.
- The layout rules are pure functions in `web/src/dashboards/calendar/`, tested in
  `time.test.ts`, `layout.test.ts`, `comingUp.test.ts` and `feed.test.ts`.

### Markdown

`markdown` text uses the value-text template grammar (same placeholders and filters). The result
is then read as a small markdown subset:

- `#`, `##` and `###` headings, paragraphs, `-` and `1.` lists, `>` quotes and `---` rules
- `**bold**`, `*italic*` and `` `code` ``

It's parsed into blocks and runs and rendered as text nodes. There's no `v-html`, no links, no
images and no raw HTML: `<script>` or `[x](https://…)` simply shows up as those characters.

### Tap and hold

`button`, `area`, `statistic`, `gauge`, `image`, `weather`, `value-text`, `markdown` and `clock`
take `tap_action` and `hold_action`, and so does each device on a [floor plan](#floor-plan). Cards
with their own controls (tiles, toggles, sliders) don't.

| `action` | Does |
|---|---|
| `none` | nothing |
| `more-info` | opens the details sheet for `entity`, or the card's own entity |
| `toggle` | toggles the card's entity: light, switch, fan, input_boolean, cover, scene, script |
| `navigate` | opens another dashboard by `dashboard` id (an id, never a URL) |
| `call` | one service call, in the same shape as a `button-row` action, consent and `confirm` included |

A hold is a 500 ms press. From the keyboard it's Shift+Enter, and a right-click also counts. Calls
with `confirm` go through the same `ConfirmActionSheet` as buttons. Arming and disarming from an
`alarm-panel` always asks first.

### Visibility

`visible` on a card or section is a list of up to 6 conditions, and all of them must hold:

```json
"visible": [
  { "state": "lock.front_door", "is": ["unlocked"] },
  { "numeric": "sensor.outdoor_temperature", "below": 5 },
  { "screen": ["tablet", "desktop"] },
  { "time": { "after": "17:00", "before": "02:00" } },
  { "any": [{ "state": "light.porch", "not": ["off"] }, { "screen": ["phone"] }] }
]
```

- **Screen** is decided by window width: under 600 px is a phone and under 1024 px a tablet.
- **Time** windows may wrap past midnight.
- **`any`** holds when one of its conditions holds. It can't be nested.

Hidden cards aren't rendered. While editing they're shown dimmed, with a "Shown when…" or
"Hidden now" badge, so nothing gets lost. Visibility only controls layout. It isn't access
control: the entities a hidden card uses are still listed at consent and filtered by token scope.

### Parity

`crates/runewatt-pkg/tests/fixtures/dashboards/parity.json` holds cases both validators must agree
on: 18 cards that must be accepted, and 44 cards plus some sections and dashboards that must be
refused. Rust runs them in `shared_parity_cases`, and the web side in
`web/src/dashboards/lovelace.test.ts`. Both also validate the showcase dashboards.

## Gauges

A gauge card draws one number on its `min`–`max` scale (0–100 by default):

- **Look** (`options.style`): `arc` (a smooth 240° arc with round ends, the default), `ticks` (a
  ruled 240° arc of 41 square ticks, every fifth one longer, lit up to the reading), `segments`
  (the reading in the numbers face over a row of 20 LED cells and the scale's ends) or `bar` (the
  same reading over a flat, square-ended bar). Left out, the theme picks: a pinned app theme's or
  the app theme's `widgets.meter`, or a dashboard theme's `effects.meter`; `arc` when none does.
  Lit ticks, cells and bars glow by the theme's `effects.glow`.
- **Color** (`options.color`): a hex color, or `entity` for the entity's own `color` attribute
  (a printer's ink sensors report theirs, docs `plugins/ipp`), so black, cyan, magenta and yellow
  ink each read in their own color. A color the user picks may be as dark as the card, so lit
  cells and bars take a thin ring in the text color, and the number stays in the text color. A
  `bands` color the reading is in wins over it; with neither, the theme's `accent`.
- **Warnings** (`options.severity`): `low` (a low reading is bad: ink, a battery) or `high` (a
  high one is: power draw, CO₂), or `none`. Past `options.warn` the gauge turns the theme's
  `warn` color and shows a Low or High tag lettered like captions; past `options.danger`, its
  `danger` color and Very low or Very high. Without levels, a low end warns at the entity's own
  `low` attribute when it has one, else a fifth of the way in; danger is halfway from the warning
  to the end of the scale. Left out, an entity that reports a `low` level (ink, toner) warns at
  it, so a printer's gauges warn as the printer does. The warning colors win over bands and the
  card's color. The card is a `role="meter"` with its value, and its `aria-valuetext` names the
  warning too.

Everything is checked the same way in `web/src/dashboards/model.ts` and
`crates/runewatt-pkg/src/dashboard_gauge.rs`; the pure parts (the style a card draws in, its
place on the scale, lit cells, severity and color) are in `web/src/dashboards/meter.ts`.

## Lovelace coverage

| Lovelace | Runewatt |
|---|---|
| entities | `list` |
| entity-filter | `list` with `filter` and `empty` |
| glance | `glance` |
| button | `button` (toggle, navigate, call) and `button-row` |
| tile, light, thermostat, media-control, humidifier | `tile` (picked by domain) |
| entity, sensor | `tile`, `statistic` with `graph` |
| gauge | `gauge` (colored bands, arc, ticks, LED segments or bar, warning levels, the entity's own color) |
| history-graph, statistics-graph | `chart` (line, area, bar) |
| statistic | `statistic` (time-weighted mean, min, max, change, current) |
| area | `area` |
| weather-forecast | `weather` (daily or hourly) |
| markdown | `markdown` (safe subset, live values) |
| logbook | `logbook` |
| alarm-panel | `alarm-panel` (keypad, always confirmed) |
| picture-entity, picture-glance | `image` with badges |
| picture-elements (devices and rooms over a picture) | `floorplan` |
| clock | `clock` (digital, analog, time zones) |
| map | `map`, drawn without tiles: zones to scale, people and trackers, no history trail |
| calendar | `calendar` (month, week, day, list) and `coming-up` |
| conditional, card `visibility` | `visible` on cards and sections |
| vertical-, horizontal-stack, grid | sections with `columns`, card `w` and `h` |
| sections view, max columns | dashboard `columns`, section `span` |
| heading card, view badges | section `title`, `icon` and `badges`, dashboard `badges` |
| tap, hold actions | `tap_action`, `hold_action` |
| subviews | `navigate` |
| themes, card-mod | dashboard themes with dashboard, section and card overrides |

Left out on purpose:

- **iframe and url actions:** they load remote content or leave the app, and Runewatt has no
  URLs in dashboards (see the threat model). The map card is drawn without tiles for the same
  reason.
- **double-tap:** it slows down every single tap and does little that hold doesn't.
- **user conditions:** visibility isn't access control, and token scopes already decide what each
  person can see.
- **to-do, plant:** there are no cards for them yet. Energy's power flow is the `power-flow` card.

## Storage and commands

- Dashboards are stored in `.storage/runewatt.dashboard.<id>`.
- User themes are stored in `.storage/runewatt.dashboard_themes`.
- Both use the HA storage envelope, atomic writes and mode 0600.
- Themes, templates and images from theme packs are never copied into storage. They're read from
  the installed packages, so uninstalling a pack removes them.

All commands are WebSocket commands in the `runewatt/dashboards/` namespace. Each one is declared with
the scope it needs, and the dispatcher refuses it if the token doesn't have that scope.

| Command | Scope | Params |
|---|---|---|
| `list` | `dashboards:read` | – |
| `get` | `dashboards:read` | `dashboard_id` |
| `save` | `dashboards:write` | `dashboard` |
| `delete` | `dashboards:write` | `dashboard_id` |
| `duplicate` | `dashboards:write` | `dashboard_id`, `title?` |
| `export` | `dashboards:read` | `dashboard_id` (returns the dashboard plus the user theme it uses) |
| `import` | `dashboards:write` | `document` |
| `themes/list` | `dashboards:read` | – (user themes and pack themes) |
| `themes/save` | `dashboards:write` | `theme` |
| `themes/delete` | `dashboards:write` | `theme_id` |
| `templates/list` | `dashboards:read` | – |
| `app_themes/list` | `dashboards:read` | – (app themes from installed theme packs: `{pack_id, pack_name, theme, fonts?}`, where `fonts` lists the pack faces the theme uses: `{family, weight, style, font_id}`) |
| `templates/adopt` | `dashboards:write` | `pack_id`, `template_id`, `title?` |
| `assets/list` | `dashboards:read` | – (what an image card can show: the picture library, newest first, as `{source: "user", asset_id, name, content_type, width, height, bytes, added_at, used_by}`, where `used_by` lists `{kind: "dashboard" \| "theme", id, title}`; then installed pack images, pack icons left out, as `{source: "pack", asset_id, pack_id, pack_name, path, width, height}`) |
| `asset` | `dashboards:read` | `asset_id` (a re-encoded pack image or library picture, base64 + content type) |
| `pictures/upload` | `dashboards:write` | `data` (base64, at most 3 MiB), `name?` (adds to the picture library; returns the entry) |
| `pictures/rename` | `dashboards:write` | `asset_id`, `name` |
| `pictures/delete` | `dashboards:write` | `asset_id`, `force?` (`{deleted, used_by}`; not deleted while in use unless `force`) |
| `font` | `dashboards:read` | `font_id` (a pack font, WOFF2 as base64) |
| `subscribe` | `dashboards:read` | – (events when a dashboard is saved or deleted) |

**Entity scopes apply:**

- `get` and `export` drop cards whose entities the token can't read. This covers templates,
  action targets, and entities in lists and charts.
- `save` needs read access to all entities, so a narrowly scoped token can't save a dashboard
  it can only see part of.

There are no REST routes or MCP tools for dashboards yet. They'd map one-to-one onto these
commands.

## Dashboard theme format

```json
{
  "format": 1, "id": "linen", "name": "Linen", "scheme": "light", "description": "…",
  "palette": { "bg": "#f6f3ee", "surface": "#fffdf9", "surface-2": "…", "surface-3": "…", "ink": "…",
               "ink-muted": "…", "line": "…", "accent": "…", "accent-ink": "…", "on": "…",
               "warn": "…", "danger": "…", "glow": "…", "focus?": "…", "shadow?": "…" },
  "states": { "light": "#d9922e", "heat": "…", "cool": "…", "open": "…", "locked": "…", "alarm": "…", "motion": "…" },
  "radius": { "s": 6, "m": 10, "l": 14 },
  "type": { "display": "serif", "body": "hyperlegible", "mono?": "mono", "faces?": { "display": "Nunito" },
            "scale": 1.0, "display_weight": 500, "body_weight": 400, "tracking": -0.01,
            "title_case": "none" },
  "spacing": { "density": "compact", "gap": 10, "padding": 14 },
  "effects": { "glow": 0.4, "outline": false, "elevation": 0,
               "corners?": "chamfer", "pills?": "corners", "dots?": "square" },
  "cards": { "default": { "radius": 10, "border": "#ddd5c8", "border_width": 1, "shadow": [] },
             "value-text": { "surface": "#f6f3ee", "ink": "#23201b" } },
  "background": { "kind": "solid", "color": "#f6f3ee" },
  "icons": "outline", "motion": "subtle",
  "text?": { "subtitle": "Late shift", "mark": "glow" }
}
```

- **Colors** are `#rgb`, `#rrggbb` or `#rrggbbaa`. Named colors, `rgb()`, `var()` and anything
  else are refused.
- **Fonts** are built in: `bricolage`, `hyperlegible`, `system`, `serif`, `mono`. `type.mono`
  optionally names a face for captions, eyebrows and code tags; left out (with no `faces.mono`),
  they take the body face. A theme in a theme pack
  can also put the pack's own fonts first with `type.faces` (`display`, `body`, `numbers`, `mono`;
  numbers follow the display face when left out, and a mono face falls back to the built-in `mono`
  stack). Each names a family the pack's `fonts` declare (see
  below), checked when the pack is built and installed; the built-in face stays behind it as the
  fallback. A theme of your own may carry `type.faces` too: the families come from the
  installed pack whose themes use them (the first one that does, `web/src/dashboards/packFaces.ts`),
  and those font files load for it under its own family names, as they do for the pack's
  themes. Only files an installed pack carries ever load, and a family no installed pack uses
  loads nothing, so the built-in faces show.
- **Corner shapes** are the app themes' (docs/ui.md): `effects.corners` is round, bevel, notch,
  scoop, squircle, leaf, chamfer or staggered (a chamfer that alternates its cut corners from one
  card to the next), sized by `radius`; `effects.pills: corners` gives buttons,
  chips and tabs the small radius and that shape; `effects.dots: square` squares status dots.
  Left out, all three stay round, whatever the app theme draws. `effects.meter` (`arc`, `ticks`,
  `segments`, `bar`) is how its gauge cards draw their value ([Gauges](#gauges)); left out, the arc.
- **Text** (optional) is the app themes' theme text without the brand, since a dashboard has no
  rail: a `subtitle` under the headline (plain text, up to 80 characters on one line) and the
  `mark` token (`accent`, `on`, `warn`, `danger`, `glow`) that colors the headline words the
  dashboard marks (`title_mark`). Left out, a dashboard theme shows no subtitle and marks in its
  accent when that reads.
- **Choices** come from fixed lists:
  - density: compact, comfortable, spacious
  - icons: outline, filled, duotone
  - motion: none, subtle, lively
  - image fit: cover, contain, tile
- **Every number has a range.** For example:
  - type scale 0.875–1.35
  - radii 0–48, gap 4–32, padding 8–32
  - up to 3 shadows per card
  - up to 6 gradient stops
  - background image dim of at least 0.35
- **Background** is one of:
  - `solid`
  - `gradient`: linear or radial, angle, 2–6 stops
  - `image`: `asset` must name a raster file inside the same theme pack, with `fit` and `dim`
- **Card styles** can be set per card type. Card types not listed use `default`.
- **Bar** (optional): `bar: breadcrumb` swaps the dashboard tabs for a quiet top bar: the home's
  name, then the dashboard's title opening a menu of the others, and on the right the
  connection, the date and a round button that mutes whatever is playing (players that can be
  muted). A line runs under it, and Theme and Suggestions move into the more menu. Left out, it's
  `tabs`.
- **Dark twin** (optional): a light theme in a pack can name a dark theme of the same pack in
  `dark`. When the app is in dark mode, a dashboard using the light theme shows the twin. The
  pack is refused if the twin isn't a dark theme in it.
- **Contrast floors** (WCAG ratio) are enforced at validation, not just warned about:
  - ink on bg and on surface: 4.5
  - muted ink on surface: 3
  - accent-ink on accent: 4.5
  - each card style's ink: 4.5, and its muted ink: 3
  - ink over a solid or gradient background: 4.5
  - a headline mark (`text.mark`) on bg and over a solid or gradient background: 3
- **Size floors:** the type scale's floor (0.875) keeps body text at 14 px or more. Display weights are 300–900 and body weights 300–700.
- **Size limit:** 32 KiB per theme. Unknown keys are errors, so a typo can't slip through as
  "ignored".

### How a theme reaches the page

`compileTheme()` (`web/src/dashboards/theme.ts`) turns validated data into a map of custom properties
such as `--bg`, `--accent`, `--radius-m` and `--card-pad`. It also re-declares derived variables
(`--ink-faint`, `--accent-soft`, `--elev-*`) so they follow the theme rather than the app.

The map is bound as an inline `style` on the dashboard's scope element. Vue sets each value with
`style.setProperty`, so a value can't end a declaration.

As defense in depth, every value passes `safeValue()` before binding:

- It refuses `; { } < > " \` and backslashes.
- It refuses the functions `url()`, `var()`, `attr()`, `env()`, `expression()`, `image()` and
  `element()`.
- The only `url()` allowed is the `blob:` URL that Runewatt made itself for a re-encoded pack image.

Colors are re-normalized to hex, so even a validator bug can't pass through `var(--x)` or a URL.

## Theme packs

A theme pack is an `.rwp` with `"kind": "theme"` in `runewatt-plugin.json`:

```json
{ "manifest_version": 1, "kind": "theme", "id": "runewatt.theme_neon_arcade",
  "name": "Neon Arcade", "version": "1.0.0", "api": "0.1.0", "description": "…",
  "themes": ["themes/neon-arcade.json", "themes/neon-noir.json"],
  "templates": ["templates/game-night.json"], "icon": "assets/icon.png" }
```

**What a pack can and can't contain:**

- Allowed: dashboard theme JSON, app themes (`app_themes`, see below), dashboard templates
  (ordinary dashboard documents), raster images (PNG, JPEG, WebP) and, for the app themes, WOFF2
  fonts with their license texts (`fonts`, see below).
- Not allowed: wasm, `capabilities`, `domains`, `settings`, SVG, HTML, CSS, or fonts in any other
  format.
- Limits: 16 themes, 16 app themes, 16 templates, 16 images, 4 MiB per image and 16 KiB per app
  theme; 8 font families and 16 font files, 256 KiB per font file and 1 MiB of fonts in all.

**App themes.** `"app_themes": ["app-themes/deco.json"]` lists whole-UI looks for Settings ›
Appearance, in the same JSON the Appearance page imports and exports (docs/ui.md, "Theme JSON").
`runewatt-pkg::app_theme` checks them more strictly than an import:

- unknown keys are errors, and colors are hex only (`#rgb` or `#rrggbb`, no alpha);
- fonts, backdrop patterns, borders, corners, pills, dots, shadows, focus rings, selected fills,
  lit controls, heading cases, nav frames and photo layouts, frames, overlays, fallbacks and readings come from the UI's built-in lists (a unit test compares the lists with `web/src/themes/schema.ts`),
  and a face in `font.faces` (or a dashboard theme's `type.faces`) must be a family the pack's
  `fonts` declare;
- ink must reach 4.5:1 on `bg`, `surface`, `surface-2`, every backdrop field and glass over
  each; muted ink 3:1 on `surface`; `accent-ink` 3:1 on `accent`, and 4.5:1 over a photo tint
  laid on black and on white; nav ink, muted nav ink and the selected nav item 4.5:1 on `nav.bg`
  (nav ink, or `nav.selectedInk` when given, on `nav.selected` too, when a theme gives the
  selected item its own fill; nav ink on each of the 1–6 `nav.blocks`); `readout.ink` 4.5:1 on `readout.bg`;
- text `weights` stay in range (body 300–500, label 400–700, strong 500–800),
  `headings.icons`, `headings.bar` and `headings.rule` are true or false, and `labels` take a heading case,
  tracking -0.05–0.3 em and a face slot (`display`, `body`, `numbers` or `mono`);
- `widgets` take `gauge` (`arc`, `ticks`), `keys` (`separate`, `bank`, `rounded`), `slider` (`round`, `bar`),
  `chart` (`line`, `steps`, `bars`), `tag` (`none`, `code`), `actions` (`chips`, `tiles`) and
  `meter` (`arc`, `ticks`, `segments`, `bar`) and `picture` (`plain`, `hud`), and nothing else;
- a `texture` names a PNG, WebP or JPEG under `assets/` in the same pack, at most 512 px on a side
  and 256 KiB, or with `fit: cover` (artwork covering the page) at most 1920 px and 1 MiB. Each of
  its pixels is laid over `bg`, under the theme's `veil` of `bg` (0–0.95) and, for glass themes,
  under the glass surface: ink must reach 3:1 on every one and 4.5:1 on all but the worst 1%. When
  the pack is read the reference becomes the re-encoded image's `asset:<id>`.

The browser validates them again with `validateTheme` before applying one. Installed packs' app
themes come from `runewatt/dashboards/app_themes/list` and appear in Appearance next to the
built-in ones; each browser keeps a copy so the chosen look still applies offline and at startup.
A dashboard can pin one with `app:<id>` like a built-in theme.

**How a pack is installed:**

- It's signed, verified and installed through the same plan/commit path as plugins (digest,
  publisher key, trust tier).
- It's never loaded into wasmtime.
- `PluginSystem::load` checks its files and records it as an active theme pack.

**Consent:**

- The install sheet says **"Changes appearance only — no permissions"** and lists what's inside:
  each theme with its colors, and the templates.
- It also lists every service a template's buttons call, and flags the sensitive ones.
- Templates do nothing until you create a dashboard from one, and the result is validated like any
  dashboard (sensitive actions still need `confirm: true`).

### Fonts in theme packs

A pack's app themes can use typefaces the pack carries. The manifest declares each family:

```json
"fonts": [{ "family": "Michroma", "license": "OFL-1.1", "license_file": "fonts/michroma-ofl.txt",
            "source": "https://github.com/googlefonts/Michroma-font",
            "files": [{ "path": "fonts/michroma-latin-400.woff2", "weight": 400 }] }]
```

`weight` is a number or a `[low, high]` range for a variable font, and `style` is `normal` (the
default) or `italic`. An app theme then sets `"font": {"display": "wide", "faces": {"display":
"Michroma"}}`: `faces` has `display`, `body`, `numbers` and `mono`, and the built-in `display`,
`body` and `mono` choices are what shows wherever the face isn't loaded (docs/ui.md, "Pack fonts").

`runewatt-pkg::pack_fonts` checks them on every package parse:

- **WOFF2 only**, header checked without decompressing: the `wOF2` signature, a single TrueType or
  OpenType font (no collections), a declared length equal to the file's (so no trailing payload),
  1–64 tables, a decompressed size of at most 8 MiB, the compressed data and any metadata inside
  the file, and no private data block.
- **Licensed.** Each family has an SPDX license from an allowlist that lets a font be bundled and
  served (OFL-1.1, Apache-2.0, MIT, MIT-0, CC0-1.0, Ubuntu-font-1.0) and its text in the pack
  (`fonts/*.txt`, UTF-8, at most 64 KiB; an OFL text must be the OFL).
- **Declared and flat.** Paths are `fonts/<name>.woff2` and `fonts/<name>.txt` with plain lowercase
  names, every file under `fonts/` is declared, and nothing is declared twice.
- **Plain names.** Families are 1–40 letters, digits, single spaces and dashes, unique in the pack,
  so a name can't end a CSS string; app themes may only name declared families.
- **Small:** the limits above.

The fonts are never parsed on the server. The browser's font sanitizer parses them when a theme that
uses them shows: the bytes come over the WebSocket (`font`, by sha256 `font_id`) into a `FontFace`,
so no font URL exists and CSP's `font-src` stays `'self' data:`. App themes name faces in
`font.faces` and dashboard themes in `type.faces`, under the same rules; `themes/list` and
`app_themes/list` list, with each pack theme, the faces it uses. A dashboard theme's faces load
under a family of its own (`Runewatt dashboard <id> <family>`), so they never stand in for an app
theme's.

### Image pipeline

Every image is decoded and re-encoded by Runewatt before anything sees it
(`runewatt-pkg::theme_pack::process_image` for pack files, `process_upload` for the picture library,
which takes the type from the magic bytes and applies the EXIF orientation before re-encoding):

1. **Sniff.** The magic bytes must match the extension and be PNG, JPEG or WebP. SVG, and SVG
   renamed to `.png`, are refused.
2. **Check the header.** Dimensions are read before decoding, at most 4096×4096. A 30000×30000
   "decompression bomb" header is refused here.
3. **Decode** with `image::Limits`: dimensions as above, and at most 96 MiB of allocation. A
   truncated image is refused.
4. **Re-encode.** Scale the long edge down to 1920 px. Write JPEG (q 85) for opaque images and PNG
   when there's alpha. The output must be at most 3 MiB. Metadata, trailing polyglot payloads and
   ICC/EXIF chunks don't survive.
5. **Serve** by content id (sha256 of the output) through `runewatt/dashboards/asset` with the real
   content type. The browser turns it into a `blob:` URL, which CSP allows as `img-src blob:`. Pack
   images are never served from a path a page could guess or reach directly.

## Threat model

| Threat | Mitigation |
|---|---|
| CSS injection (`};body{…`, `expression()`, `url(javascript:…)`) | No CSS in the format. Every value is typed and range-checked, re-normalized to hex, then `safeValue()`, and bound with `setProperty`. |
| Exfiltration through remote resources (fonts, `url()`, `@import`) | No URLs at all. Fonts are built in, or WOFF2 files in the pack, header-checked and handed to `FontFace` as bytes. Background images must be pack files or library pictures, re-encoded and served as `blob:`. |
| Malicious images (bombs, polyglots, SVG script) | Raster only, header limits before decoding, decoder limits, re-encoding. A floor plan's SVG never reaches the server: the browser draws it as an `<img>` (no script, nothing fetched) onto a canvas and uploads the PNG. |
| Malicious fonts (parser exploits, hidden payloads) | WOFF2 only, header-checked (declared length equals the file, bounded decompressed size, no private block), size-capped, licensed and declared; parsed only by the browser's font sanitizer, and only when a theme that uses them is shown or previewed. |
| Unreadable or illegible themes used to hide or confuse | Contrast and font-size floors are validation errors. |
| A theme restyling a security prompt (a fake "Cancel" that confirms, a hidden warning) | **Security-critical UI always renders in the app theme.** Sheets are teleported to `<body>`, outside the dashboard scope, and pin the app theme's variables with `useAppThemeVars()`. This covers the action confirmation, plugin and theme-pack consent, token creation and login. The lock tile switches to the app theme while armed. `web/src/dashboards/security.test.ts` mounts each of these inside a dashboard scope whose theme sets every variable and asserts the app values win. |
| A template that quietly unlocks the door | Sensitive services need `confirm: true` (enforced in both validators). Services are listed and flagged at consent. Templates are inert until adopted. |
| A theme pack carrying code or permissions | The manifest validator refuses wasm, capabilities, domains and settings when `kind` is `theme`. `verify_files` refuses `.wasm` and anything outside the allowed file types. |
| Markdown used to inject markup or phish with links | It renders as text nodes only. There's no HTML, no links and no images. |
| A tap that takes you off the app | `navigate` takes a dashboard id, never a URL, and there's no `url` action. |
| A map that tells a map service where everyone is | The map card has no tiles and no links out: zones and people are drawn in the browser, and the CSP allows images from the server only. |
| A tap or hold that quietly unlocks the door | Tap and hold calls are ordinary actions: the same `confirm` rule, listed at consent. Alarm-panel arm and disarm always confirm. `data` can't carry `entity_id`, `device_id` or `area_id`, so it can't widen the target. |
| A narrow token reading more than its scope through a dashboard | `get` and `export` filter cards by `can_read_entity`, and `save` needs full read access. |

`plugins/themes/attack-fixture/` holds 36 hostile packs, built by `make.py`. They're tested in
`crates/runewatt-pkg/tests/theme_packs.rs` both through the packer and as hand-crafted zips with
correct digests. Each one is refused:

- CSS injection, a `css` key, URL and `javascript:` backgrounds, an `expression()` color, a named
  color
- SVG, SVG disguised as PNG, an extension mismatch
- a bomb header, a truncated image, an oversized file
- wasm in the pack, capabilities in the pack
- an unconfirmed unlock template
- unreadable text, tiny text
- pack font faces the manifest doesn't declare (display, body or mono, in app and dashboard
  themes), and a face name carrying CSS
- theme text hiding characters (a brand that reverses itself, a template headline mark with an
  isolate) and headline marks too faint to read, in app and dashboard themes

The polyglot case installs, but the re-encode strips its payload.

## Example packs

- **Neon Arcade** (`plugins/themes/neon-arcade`):
  - *Neon Arcade*: a re-encoded synthwave skyline behind a 0.55 dim, Bricolage headings in capitals,
    pink and cyan cards, duotone icons and lively motion.
  - *Neon Noir*: a midnight gradient.
  - A *Game night* template.
- **Linen** (`plugins/themes/linen`):
  - *Linen*: warm paper, sage, serif headings, compact spacing, flat cards.
  - *Linen Night*.
  - A *Morning glance* template.
- **The era styles**, one app-theme pack each (`plugins/themes/<style>`, id
  `runewatt.theme_<style>`): Deco, Bauhaus, Letterpress, Teletext, Memphis, Atomic, Millennium,
  Cottage, Swiss, Diner and Solarpunk. They used to be built into the web app and keep
  their theme ids (docs/ui.md, "Styles from theme packs"). Bauhaus, Swiss, Teletext, Deco and
  Letterpress draw their pills with their own corners (`effects.pills: "corners"`), and Swiss and
  Teletext also square off their dots (`effects.dots: "square"`); the others keep round pills.
- **Cassette Futurism** (`plugins/themes/cassette-futurism`), a flat, civic-retro office look
  (amber phosphor terminals, manila paper and walnut) in two app themes:
  - *Cassette Office* (light): a manila page with cream cards, a walnut navigation rail (`nav`)
    with a burnt-orange selected item, and a heavy rule across the top of each card
    (`border: rule`), with no shadows or bevels.
  - *Cassette Terminal* (dark): amber phosphor ink on near-black panels, a dark walnut rail,
    faint scanlines and a soft text glow.
  - Both set headings in tall condensed capitals and small captions (field labels, a card's
    source, section notes, the greeting) in tracked mono capitals (`labels`), like stamped
    form labels. Selected tabs and chips take the selection color.
  - Both reshape the controls (`widgets`): the thermostat is a ruled dial with numbered ticks,
    a pointer and a target notch (`gauge: ticks`); its modes and stepper, tile keys and the
    media card's transport sit in joined banks of square keys (`keys: bank`); sliders are
    stepped level bars with a bar thumb (`slider: bar`); sensor history is drawn as bars
    (`chart: bars`); and tiles carry small code tags (`tag: code`). Big numbers (the
    thermostat's reading and target, sensor readings, the media counter) sit in a near-black
    window in amber (`readout`), in both themes.
  - Its own fonts (about 145 KiB, latin subsets, all SIL OFL 1.1 with the license texts in
    `pkg/fonts/`): Big Shoulders for headings (weight and optical size axes, 57 KiB), IBM Plex
    Sans Condensed 400, 500 and 600 for text, and IBM Plex Mono 400 and 600 for numbers and
    captions. Where the fonts aren't loaded, both fall back to the app's condensed face and
    Atkinson Hyperlegible.
  - Buttons, chips and tabs keep the small square corners (`pills: corners`), and status
    lights, switch thumbs and icon buttons are square (`dots: square`).
  - Every pair the UI draws passes WCAG AA (`web/src/themes/packs.test.ts`).
- **Farmhouse Modern** (`plugins/themes/farmhouse-modern`), a calm, homey look in two app
  themes:
  - *Farmhouse Modern* (light): warm plaster page, cream cards with hairline edges and no
    shadow, sage-green accents and selection, and an olive navigation rail (`nav`).
  - *Farmhouse Modern Night* (dark): deep olive page and rail, sage and brass accents.
  - Both show each area's photo as a 150 px band across the top of its area card (`photos`:
    `top`, `flush`), and an area without a photo shows the pack's texture instead (`fallback:
    texture`). The texture (`assets/plaster.png`, 256 px, about 37 KiB) is a faint warm-gray
    plaster that `plugins/themes/make-assets.py` generates; it tiles over the page in both themes.
  - Its own fonts (about 73 KiB, latin subsets, weight axes, both SIL OFL 1.1 with the license
    texts in `pkg/fonts/`): Cormorant Garamond for headings and numbers (37 KiB) and DM Sans for
    text (36 KiB). Where they aren't loaded, the app's old-style serif and the system font stand
    in.
  - Soft corners (6, 10 and 14 px) with buttons, chips and tabs taking the small radius
    (`pills: corners`), and thin icons (`iconStroke: 1.5`).
  - Quiet text: DM Sans at 400 for text and 500 for labels, buttons and navigation (`weights`),
    plain serif section headings without icons (`headings.icons: false`), and selected tabs and
    chips in olive (sage at night) instead of ink (`effects.selected: selection`).
  - Muted warmth: lights on in honey, heat in terracotta, and a faint light glow (`glow: 0.3`).
  - Lights that are on as honey text on a faint honey chip (`effects.lit: tint`), each room's
    temperature on a frosted badge over its photo with the device count under the serif name
    (`photos.reading: badge`), and a soft olive block for the selected nav item (`nav.selected`).
  - Every pair the UI draws passes WCAG AA, including the nav rail's (`packs.test.ts`).
- **Shipboard** (`plugins/themes/shipboard`), a sci-fi bridge console in one dark app theme:
  - Flat pastel panels in peach, amber, lavender and periwinkle on a black page, with no
    gradients, bevels, glow or shadow (`glow: 0`, `elevation: 0`).
  - The navigation rail becomes a frame (`nav.frame: elbow`): a peach cap with a rounded outer
    corner joins a segmented bar across the top of the page, each nav item is a block in one of
    six pastel colors (`nav.blocks`) with its label in caps at the bottom right, and the rail's
    foot runs down to a rounded lower corner. On phones the app bar takes the same elbow and
    the menu lists the same color blocks.
  - Its own fonts (about 70 KiB, latin subsets, both SIL OFL 1.1 with the license texts in
    `pkg/fonts/`): Antonio, a tall condensed face, for headings and numbers (weight axis, 26 KiB),
    and IBM Plex Mono 400, 500 and 600 for text (44 KiB). Where they aren't loaded, the app's
    Oswald and the system monospace stand in.
  - Caps headings without icons, each followed by a pastel bar (`headings.bar`), round pills
    for buttons, chips and tabs, and selected tabs and chips in lavender.
  - A heavy rule across the top of each card and tile that changes color from one to the next:
    peach, lavender, then orange (`border: rule`, `edges: [accent, selection, on]`).
  - Its icon is drawn by `plugins/themes/make-assets.py` instead of the usual swatches, and so is
    a deck plan (`assets/deck-plan.webp`): a hull outline, rooms in flat pastel blocks and a ring of
    consoles in the bow.
  - A *Bridge* template: the deck plan as a hero card beside the clock, the thermostat with the
    weather, condition buttons as big tiles and room lights, drawn in the app theme
    (`app:shipboard`). Button rows draw as big tiles everywhere under it (`widgets.actions`).
  - Every pair the UI draws passes WCAG AA, including black nav text on each block
    (`packs.test.ts`).
- **Nightwire** (`plugins/themes/nightwire`), a cyberpunk look for the whole app:
  - A rain-dark page with cyan instruments (`accent`), acid-yellow selection, nav item and lit
    tiles (`on`, `selection`, `nav.selected` with `nav.selectedInk`), and a rule across the top of
    every card that goes hot pink, cyan, then acid yellow from one card to the next
    (`border: rule`, `edges: [glow, accent, on]`; `edge: glow` for everything else outlined).
  - Switches, check boxes, radios and sliders lit in cyan on a dark cyan tint, outlined and
    glowing (`control-on`, `control-edge`; `controls`: `fill: tint`, `glow: 0.8`, `edge: 1.5`),
    with square-ended gauges and bars (`caps: square`), a yellow needle and a cyan scrollbar.
  - A second palette, *Ultraviolet* (`app-themes/nightwire-ultraviolet.json`, `family:
    nightwire`): violet instruments, hot-pink controls and cyan picks over the same city.
  - Panels cut at two opposite corners that alternate from one card to the next
    (`corners: staggered`), with buttons, chips and dots taking the same cuts, hard offset shadows
    and a faint cyan grid.
  - Section headings over a hairline with a hot-pink stub (`headings.rule`), and the hero picture
    framed like a heads-up display: a grid, a dark veil warming to pink and cyan corner brackets
    (`widgets.picture: hud`).
  - An original neon megacity illustration (`assets/city.webp`, 1672×941, about 320 KiB) covers
    the page under a dark veil (`texture`: `fit: cover`, `veil: 0.9`); the dashboard theme shows
    it as an image background. The manifest's description credits it and condenses its prompt.
  - Its own fonts (about 77 KiB, latin subsets, SIL OFL 1.1 with the license texts in
    `pkg/fonts/`): Antonio for headings and numbers, Space Grotesk for text, and IBM Plex Mono
    400 and 500 for captions and code tags (the `mono` face). The dashboard theme uses them too
    (`type.faces`), with the same staggered corners, pills and square dots.
  - Gauges as a row of LED segments under an Antonio readout (`widgets.meter` and the dashboard
    theme's `effects.meter`: `segments`), amber and red past their warning levels.
  - An *Afterhours* template: the city as a hero card (`layout: hero`) beside the clock,
    thermostat with power draw (warning from 1.5 kW, danger from 2.5 kW), scenes as big tiles and room lights, drawn in the app theme
    (`app:nightwire`). Button rows draw as big tiles everywhere under it (`widgets.actions`).
  - Theme text: a NIGHTWIRE brand on the rail, "All systems live after dark" under each
    headline, and marked headline words in cyan (`mark: accent`), in *Afterhours*
    (`title_mark: hours`).
- **Hana** (`plugins/themes/hana`), an anime slice-of-life look for the whole app:
  - A light lavender-paper page, cream cards with hairline edges and soft lavender shadows,
    lavender ink and accent, coral for what is on and for notices, and a pale nav rail whose
    selected item is a lavender wash (`nav.selected` with `nav.selectedInk`).
  - Round corners (10, 16 and 22 px), lights shown as a soft tint (`lit: tint`), thin icons
    (`iconStroke: 1.5`), and thermostat modes, steppers and tile keys in soft pill tracks with the
    selected mode raised in cream (`keys: rounded`).
  - An original illustration of a sunlit apartment living room (`assets/window.webp`, about
    295 KiB) covers the app's pages under a pale veil (`texture`: `fit: cover`, `veil: 0.82`).
    Since 0.4 the dashboard theme keeps a soft solid page and shows the picture in a poster card
    instead. The manifest's description credits it and condenses its prompt.
  - Since 0.4 the Hana dashboard theme draws the breadcrumb bar (`bar: breadcrumb`), a pale
    lavender climate card, rounder 24 px cards with softer shadows, and names *Hana night*
    (`themes/hana-night.json`: deep lavender with coral) as its dark twin.
  - Its own font (about 38 KiB, latin subset, weight axis, SIL OFL 1.1 with the license text in
    `pkg/fonts/`): Nunito for headings, text and numbers, in the dashboard theme too
    (`type.faces`).
  - A *Little spaces* template: a welcome header, the apartment as a poster card beside the
    climate card, home modes as mood tiles, the clock with the weather, and room lights, drawn in
    the app theme (`app:hana`).
  - Theme text: a kana welcome home (おかえりなさい) under each
    headline, and marked headline words in coral (`mark: on`), in *Little spaces*
    (`title_mark: spaces`).

One pack per style rather than a bundle: each look gets its own Browse card and preview, its own
version, and a download of a few kilobytes, and a saved style maps to exactly one pack.

`plugins/build.sh` packs them all into `dist/` with the dev key and adds them to `dist/index.json`;
`plugins/release-plugins.json` lists them for release, so every release's bundled catalog carries
them. `plugins/themes/make-assets.py` regenerates their images and icons, and
`web/scripts/sync-demo-packs.py` copies them into the demo.

## Web UI

- **Dashboard view** (`/`, `/d/:id`):
  - a switcher with tabs and a new-dashboard sheet (blank, copy of Home, or a template)
  - Theme, Edit, and a more-menu with duplicate, export, and delete (or reset for Home)
- **Editor**:
  - drag cards by their grip to move them, or focus the grip and use the arrow keys (Home and End
    go to either end of the section; a screen reader hears where the card landed)
  - ± buttons for width and height, shown on hover or focus and always on touch
  - per-card settings sheet with an entity picker, live template preview, card colors and actions,
    per-type options, tap and hold, and visibility rules (state, number, screen size, time of day;
    `any` groups show read-only)
  - sections: add, rename inline, set columns, set span (when the dashboard has more than one
    column), move, delete
  - the dock picks the dashboard layout: stacked, or 2 to 4 sections across
  - a section's badges and visibility are edited in the JSON (export, edit, import) for now
  - undo and redo (Ctrl+Z, Ctrl+Shift+Z) and Ctrl+S to save
  - nothing is stored until **Save**
- **Theme editor** (`/dashboards/themes`):
  - a shelf of user and pack themes
  - collapsible controls for every token, with contrast ratios shown live
  - a sticky live preview built from your own devices
  - import and export as JSON, and apply to a dashboard
  - pack themes are read-only (**Duplicate to edit**)
  - faces for headings, text, numbers and captions: the built-in faces, plus the pack's fonts
    for a theme made from a pack (duplicated from a pack theme, or started from a pack's app
    theme); numbers have a picker only when there are pack fonts to offer
  - corner shapes, buttons and chips (`pills`) and status dots, under Layout
- **Screen mode:** see [Screen mode](#screen-mode).
- **Plugins → Browse → Theme packs:** a Theme badge, theme swatches (app themes included, marked
  `app: true` in the listing), and the consent sheet above.
- **Demo mode** (`?demo`) implements all of it in the browser (`web/src/dashboards/mock.ts`). It
  uses the real example packs, copied by `web/scripts/sync-demo-packs.py`. A drift test fails if
  the copy and the packs disagree.

### Screen mode

A dashboard's `screen` names one card to show full-bleed, with no navigation, headline or other
cards: a slideshow on a wall tablet, a clock on an old phone, a camera on a spare monitor. While
editing, the dock's Screen mode picker sets it, and any card type works.

- It takes over whenever the dashboard is shown and isn't being edited, on a share link as well.
- Signed-in people leave it with Esc or the exit button, which shows in a corner when the
  pointer moves. **Show as a screen** in the more-menu brings it back. A share link has no way
  out.
- While it's on, the page holds a Screen Wake Lock where the browser has one (taken again when
  the page becomes visible). The pointer hides after 3 seconds without moving. The card drifts
  by up to 4 px every 2 minutes, so nothing stays burned into an OLED or plasma panel.

`web/scripts/dash_screenshots.py` captures them locally as `web/screenshots/v03-dash-*.png` (not committed).

**Showcase.** Demo mode also seeds six showcase dashboards and two themes from
`web/src/dashboards/demo/showcase.json`. Between them they use every card type and option:
Overview, Rooms, Wall tablet, Only when it matters, History & stats, and Styling.
`web/scripts/showcase_screenshots.py` captures them as `web/screenshots/showcase-*.png`, in dark
and light, wide, tablet and phone, and in the editor.


## Plugin suggestions and palette choices

Plugins can declare `dashboard_suggestion` in their signed manifest: a `title`, an `icon`,
and up to 12 `sections`, each with a title, icon, optional `domains` and optional `keywords`.
Domains must be among the plugin's declared entity domains. Keywords match entity IDs and
names; when both filters are given, both must match. For example:

```json
"dashboard_suggestion": {
  "title": "Pool",
  "icon": "mdi:pool",
  "sections": [
    {"title": "Pool & spa", "icon": "mdi:hot-tub", "domains": ["climate"]},
    {"title": "Lighting", "icon": "mdi:lightbulb-group", "keywords": ["light"]}
  ]
}
```

A recipe can say more, and every part of it is optional:

- `device_classes` on a section picks entities by device class (`door`, `motion`,
  `temperature`, ...). With device classes, either a keyword or a device class picks an
  entity, so `"device_classes": ["motion"], "keywords": ["ring"]` takes motion sensors and
  doorbell rings. Domains still narrow both.
- `card` says how the section shows what it picked: `tile` (the default, 2×1) or `image`
  (camera pictures) make a card per entity; `glance`, `list` and `logbook` make one card
  holding them all (another past 24). `w`, `h`, `title` and `options` are as in a dashboard
  and are checked by the same rules when the plugin is packed and installed.
- `card.feature` shows one entity bigger, first: `w`, `h` and `options` over the section's.
  With `prefer_device_class`, it's an entity whose device also has an entity of that class
  (the camera of a doorbell); otherwise the section's first.
- `columns` on a section sets its grid (2–12, default 6) and `span` how many dashboard
  columns it takes; `columns` on the suggestion puts sections side by side (1–4).
- `badges` on the suggestion picks up to 8 entities (by `domains`, `device_classes` and
  `keywords`) for the live chips at the top.
- `by_area` on a section makes a section for each room its entities are in, named for the
  room, in the home's room order; ones in no room come last under the section's title. A home
  with too many rooms for the 20-section limit gets the one section instead.

UniFi Protect's Security suggestion uses all of these: a big live view of the doorbell's
camera beside snapshots of the rest, a list of what's moving right now, a logbook of
detections and rings, then doors and windows, leaks and climate, floodlights and device health.
Sonos and Google Cast suggest speakers by room, PowerView shades by room, Hue and Lutron lights
by room (with Hue's scenes, motion, buttons and readings), Kasa plugs by room with their power
use, and ecobee its thermostats with who's home and each room's readings.

Home → Suggestions (also New dashboard) builds a proposal from existing, visible entities
whose registry platform is that plugin. It never resolves another plugin's devices.
Each entity appears once; unmatched devices get an Other devices section. No dashboard
is written until Add dashboard. The preview is inert, and acceptance uses the ordinary
validated dashboard save API. Dismissals are kept in this browser's server-specific cached
state and can be shown again. Existing dashboards are never updated by a new proposal.
The usual 300-card/60-card-per-section bounds apply to large discoveries.

A dashboard can pin any bundled app palette with `app:<palette-id>` or omit its theme to
follow the app. Fixed choices retain the app style's fonts, glass and backdrop. A dashboard
theme may declare `family` and `variant` (1–48 characters each); palettes in the same pack
and family appear as swatches on one style card, while each keeps its stable theme ID.
Neon and Linen demonstrate this in the bundled theme packs.

## Performance

Settings → Performance is admin-only. It keeps up to 300 CPU/memory samples in RAM, taken
every two seconds, and reads incremental results using a sequence cursor. Process CPU is
normalized to available CPU capacity; Linux cgroup v2 adds group-wide CPU and memory,
including child processes, and reads the group's CPU quota and memory limit. Host values
are labeled separately. Unsupported group metrics remain unavailable. No telemetry leaves
the server, and history resets when the service is reapplied or restarted.

## Health

Settings → Health is admin-only (`runewatt/health`). It shows the version and how long the
process has run; the size of each database in the config folder, with its journal; free space
on the disk holding that folder; the last backup that was made and whether the last try failed;
installed plugins that need setting up or have stopped, linking to their settings and their own
log; devices that aren't answering (any of whose entities has been unavailable for 10 minutes
or more, newest first, at most 50, turned-off and hidden entities left out; an entity with no
device is listed by itself), each linking to its entities; the update status; the MQTT broker's address and clients; whether the LAN agent answers
(it's asked, with 3 seconds to reply); and the last ten warnings and errors from the server log
(docs/api.md#server-log). For the clock it shows the server's time and time zone, whether the
kernel says the clock is kept in sync (Linux only; elsewhere it can't tell), and how far the
browser's clock is from the server's. A summary at the top lists what needs a look: a plugin
problem, a device not answering, less than 1 GiB or 5% free, no backup in 8 days or a failed one, an unanswering LAN
agent, a clock out of sync or more than a minute off, recent errors, or an update.

**Restart Runewatt** asks first, then sends `runewatt/restart` (`confirm: true`, admin-only,
recorded in the audit log). The server stops the way it does to start a downloaded update and
starts again with the same arguments: on Linux and macOS it replaces itself in the same process,
so Docker and systemd see one server throughout and no restart policy is involved; on Windows it
starts a new process and the old one exits. Apps lose their connection for a few seconds and
reconnect by themselves; the page reads the health again once it's back.
