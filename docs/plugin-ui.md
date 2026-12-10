# Declarative plugin interfaces

Plugins describe interfaces in their signed manifest. Runewatt renders them with
its own Vue components. Plugins cannot supply browser JavaScript, HTML, CSS,
iframes, external resources, URLs, or executable expressions. The previous
executable bundle format is rejected; `/api/plugin_ui/frame` returns HTTP 410.
No browser-specific network sandbox is needed for plugin UI code because none runs.

## Manifest

```json
{
  "ui_pages": [{
    "id": "controls",
    "title": "Device controls",
    "icon": "mdi:remote",
    "placements": ["page", "entity", "card"],
    "entity_domains": ["media_player"],
    "services": ["my_plugin.refresh"],
    "components": [
      {"type": "text", "text": "Refresh this device’s information."},
      {"type": "button", "label": "Refresh device", "service": "my_plugin.refresh", "data": {}}
    ]
  }]
}
```

Page titles, text, and button and form labels can be translated in the plugin's
translation files (`ui_pages` in [localization.md](localization.md#plugin-pages)); each
reader sees the page in their browser's language.

Placements say where a page shows: `page` lists it under **Plugin pages** (in the app's menu,
which shows that place only once an installed plugin has such a page), `entity` on the device's
own page, and `card` as a dashboard card.

Services must be exact names in the plugin's namespace or its declared entity
domains. Device pages are bound to one readable entity owned by the plugin.
`requires_attribute` optionally requires a true boolean attribute on that entity.
Global pages omit entity domains and require plugin-read permission. Share links
cannot use plugin interfaces.

Components are a flat list, with no recursive layouts:

- `text`: plain text only (markup is displayed literally).
- `button`: label, service, and optional scalar data. Click and confirmation required.
- `form`: label, service, and fields with `name`, `label`, and `kind` (`text`,
  `number`, or `boolean`). Submit and confirmation required.
- `search`: a search box. `label`, `service`, and up to four `actions` (`label`, at most 40
  characters, and `service`). Searching (a click or Enter, no confirmation) calls `service`
  with `{"query": "..."}`; it answers `{"items": [{"id", "title", "subtitle"?, "detail"?}]}`,
  at most 100 plain-text items (ids up to 256 characters, titles and subtitles 160, details
  1 KiB); anything else is refused as an invalid interface. Each action is a button on every
  item and calls its service with `{"id": "<the item's id>"}`, after confirmation. The IR
  plugin's remote catalog uses it.
- `gallery`: a reusable host-owned photo/Art Mode interface. It declares service
  bindings `request`, `job`, `upload_begin`, `upload_chunk`, and `pair`.

The Samsung TV manifest demonstrates the gallery. Its backend implements the
bounded job protocol: `request` accepts `action` (`list`, `status`, `current`,
`thumbnail`, `show`, `mode`, `slideshow`, or `upload`) and returns `job_id`.
`job` accepts that ID and a byte offset and returns `working`, `error`, or `done`
with base64 bytes, `next`, and `total`. Results are JSON: list returns `items`
with `content_id` and optional `image_date`; thumbnails return `mime` and base64
`bytes`. Upload begin returns `upload_id`; chunks acknowledge their next offset.
Other plugins can implement this same protocol without shipping browser code.

## Interaction and authority

Rendering only reads entity state. Loading gallery data requires the Refresh/Load
photos control; show, Art Mode, slideshow, pairing and upload operations require
confirmation. Generic controls show the service name when confirming. The browser
never treats plugin text as a template, event handler, URL, or style.

The server rechecks enabled status, signed package digest, entity ownership,
viewer permissions, service allowlist, and target restrictions on every action.
Targets cannot be supplied through form or button data. Backend network/device
operations still require the plugin's normal grants. The `confirmed` request flag
catches stale/incorrect clients; it is not an authorization credential or proof
of a physical click. Server permissions remain authoritative.

Installation consent lists every interface service, readable entity scope and
upload behavior. Changed components, service lists or bindings require fresh
update consent. The page identifies its provider outside the plugin-defined content.

## Bounds and lifecycle

- 16 pages per plugin; 32 components and at most one gallery per page.
- 64 KiB component definitions; 4 KiB text; 16 fields with 1 KiB text inputs.
- 48 KiB request data, 64 KiB service replies, 30-second action timeout.
- 16 concurrent interface calls server-wide; a 256-call burst with 64 calls/second
  replenishment. A view allows four calls in flight. Excess work fails without
  automatic retry loops.
- Job assembly: 3 MiB total, 24 KiB decoded chunks, monotonic offsets, consistent
  totals, UTF-8 validation, deadline and cancellation even for stalled polls.
- Gallery: at most 10,000 validated unique items, virtualized with a reserved full
  scroll extent; previews load near the viewport. At most 32 previews, resized to
  512 pixels, are cached; object URLs are revoked on eviction and teardown.
- Raster dimensions are checked before decode (32 megapixels and 16,384 per axis).
  No SVG or image URLs are accepted. Previews are at most 2 MiB; selected upload
  files at most 25 MiB, 20 files per selection, re-encoded locally to bounded JPEGs.
- Leaving a page aborts further work. A five-second state check tears down removed,
  disabled or outdated interfaces. Already dispatched device commands cannot be
  undone by closing the page.

Demo adapters are repository-owned application test code. Installed plugins cannot
add such adapters. Production builds do not compile plugin-provided frontend code.
Physical Frame testing is still outstanding; Samsung's LAN transfer protocol can
use plaintext. Declarative rendering does not change that device protocol.
