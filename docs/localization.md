# Localizing plugins

A plugin can ship its text in more than one language. Runewatt then shows the plugin in the
language picked in the web app (**Settings → Appearance → Language**), and where the server
speaks for itself, in the server's language set in **Settings → Home → Units and region →
Language** (`language` in the core config). That covers:

| Where | What gets translated |
|---|---|
| Plugin store, install and consent sheet, installed plugins and their settings (viewer's language) | Name, description, each capability's "why", settings titles, descriptions and choices |
| Entities (server's language) | Names of entities registered with a `translation_key` |
| Services (server's language) | Names and descriptions of the plugin's services |
| Plugin pages (viewer's language) | Page titles, text, button and form labels ([below](#plugin-pages)) |
| HA clients (`frontend/get_translations`) | Entity names and states, service text, plugin titles, and the standard state names for every platform |
| The plugin's own messages | Errors, notifications and other text it makes at run time, through `runewatt:locale` ([below](#translating-at-run-time)) |

The server also ships a **common dictionary**: a few hundred phrases every integration needs
(states like *Locked* and *Away*, device classes like *Humidity*, settings like *Password* or
*Polling interval*, and messages like *Can't reach {host}.*), already translated. Point at
an entry instead of writing the text, and the plugin is translated into every language the
dictionary has: today English, Czech, Danish, German, Greek, Spanish, Finnish, French,
Hungarian, Italian, Japanese, Korean, Norwegian (Bokmål), Dutch, Polish, Portuguese (Brazilian
and European), Romanian, Russian, Swedish, Turkish, Ukrainian, and Simplified and Traditional
Chinese.

## Shipping translations

Add one JSON file per language to the package and list it in the manifest:

```jsonc
// runewatt-plugin.json
"translations": {
  "en": "translations/en.json",
  "fr": "translations/fr.json",
  "fr-CA": "translations/fr-CA.json"
}
```

`rwp pack` pins the files like any other, so a translation is signed with the package and
can't change afterward. Language tags are lowercase language codes with an optional script
and region, in canonical case: `fr`, `fr-CA`, `zh-Hant`, `pt-BR`, `es-419`.

Each file is an object with any of these sections, all optional:

```jsonc
{
  "name": "Thermostat virtuel",
  "description": "Une pièce simulée avec un radiateur et un thermostat.",
  "capabilities": {
    // keyed by the capability string exactly as the manifest requests it
    "entities:read:sensor.*": "Facultatif : lire la température de ce capteur extérieur."
  },
  "config": {
    // keyed by config_schema property; only title, description and options
    "outdoor_sensor": { "title": "Capteur de température extérieure" },
    "mode": { "title": "Mode", "options": { "eco": "Économie", "comfort": "Confort" } }
  },
  "entity": {
    // <entity domain>.<translation_key>.name, plus state names for your own states
    "climate": { "thermostat": { "name": "Thermostat" } },
    "sensor": {
      "temperature": { "name": "@common.device_class.temperature" },
      "filter": { "name": "Filtre", "state": { "ok": "Propre", "dirty": "À changer" } }
    }
  },
  "services": {
    // <service>.name / .description / .fields.<field>.name / .description
    "set_ambient": {
      "name": "Définir la température ambiante",
      "fields": { "temperature": { "name": "@common.device_class.temperature" } }
    }
  },
  "messages": {
    // free-form text the plugin translates at run time (see "Translating at run time")
    "filter_due": { "one": "Filtre à changer dans {count} jour.", "other": "Filtre à changer dans {count} jours." }
  },
  "ui_pages": {
    // <page id>.title, and components.<index> for each component's text (see "Plugin pages")
    "controls": { "title": "Commandes", "components": { "1": { "label": "Actualiser" } } }
  }
}
```

The English text in the manifest stays the source: anything a translation file leaves out
shows the manifest's text. An English file (`en`) is only needed for keys the manifest has no
place for, such as entity names, service field names and `messages`.

`rwp pack` refuses a file that names a capability the manifest doesn't request, a config
field the schema doesn't have, or an entity domain outside `entity_domains`, so a typo
fails at packing instead of quietly showing English. `rwp inspect` lists what each language
still leaves untranslated:

```text
  languages:
    fr       complete
    nl       2 untranslated: description, services.set_ambient.name
```

### Entity names

Register the entity with a `translation_key` and no `name`. The server looks up
`entity.<domain>.<key>.name` in the user's language:

```rust
EntityDescription::new("sensor", format!("{slug}_temperature"))
    .translation_key("temperature")
    .device_class("temperature")
```

An explicit `.name(…)` wins over the translation, as in Home Assistant. The name is resolved
when the entity registers, so after changing the server language, restart the plugin (or the
server) to rename existing entities. HA clients that call `frontend/get_translations` follow
the language change right away, and so does Runewatt's web app (v0.5.36): for each entity with
a `translation_key` and no name someone gave it, it asks for the plugin's entity names in the
server's language and in the one picked in the browser, and where the friendly name is (or
ends in) the server's, shows the browser's instead (web/src/ha/entityNames.ts).

### Plugin pages

A [declarative page](plugin-ui.md) is translated under `ui_pages.<page id>`: its `title`,
and in `components`, keyed by the component's position in the manifest (from `"0"`), a text
component's `text`, a button's `label`, or a form's `label` plus `fields.<field name>` for
each field's label. For this manifest:

```json
"ui_pages": [{
  "id": "controls", "title": "Device controls", "icon": "mdi:remote", "placements": ["page"],
  "services": ["my_plugin.refresh", "my_plugin.set_level"],
  "components": [
    {"type": "text", "text": "Refresh this device’s information."},
    {"type": "button", "label": "Refresh device", "service": "my_plugin.refresh"},
    {"type": "form", "label": "Set level", "service": "my_plugin.set_level",
     "fields": [{"name": "level", "label": "Level", "kind": "number"}]}
  ]
}]
```

a German file could say:

```json
"ui_pages": {
  "controls": {
    "title": "Gerätesteuerung",
    "components": {
      "0": { "text": "Die Angaben dieses Geräts neu laden." },
      "1": { "label": "Gerät aktualisieren" },
      "2": { "label": "Stufe einstellen", "fields": { "level": "Stufe" } }
    }
  }
}
```

Each reader sees the page in the language picked in their browser, and the page reloads when
they change it. Titles and labels are one line (80 characters for a title, 160 for a label);
plurals aren't allowed here. Service names, data and the page's layout come from the manifest
and are never translated, and the consent sheet's list of what a page can do always shows the
manifest's page. `rwp pack` refuses an entry for a page, component index, field or kind of
text the manifest doesn't have, so reordering components means updating the translations
(`rwp inspect` lists what each language is missing). Translated text that would make a page
larger than the 64 KiB a page may be shows that page's components in the manifest's language.

### Plurals and placeholders

`{name}` in a string is replaced by the argument of that name. A string can be an object of
plural forms instead (`zero`, `one`, `two`, `few`, `many`, `other`); the `count` argument
picks one by the language's plural rules. `other` is required, and is the fallback for a
form the file leaves out. French, Portuguese, Romanian, Russian, Ukrainian, Polish, Czech,
Arabic and the other languages with unusual rules are covered; languages with no plural forms
(Japanese, Chinese, Korean, …) always use `other`.

## The common dictionary

A string that starts with `@common.` points into the dictionary:

```json
{ "config": { "host": { "title": "@common.config.host" } } }
```

References work anywhere a string does: in translation files, in the manifest's own text
(`"title": "@common.config.password"` in `config_schema`), and in names passed to
`EntityDescription::name` or `ServiceDef::name`. A reference in the English file carries
over to every language, so it never counts as untranslated.

| Section | Entries |
|---|---|
| `state` | `on`, `off`, `open`, `closed`, `opening`, `closing`, `stopped`, `locked`, `unlocked`, `jammed`, `home`, `not_home`, `idle`, `playing`, `paused`, `heat`, `cool`, `auto`, `detected`, `clear`, `wet`, `dry_state`, `charging`, `connected`, `disconnected`, `problem`, `ok`, `low`, `normal`, `cleaning`, `docked`, `error`, `unavailable`, `unknown`, … |
| `device_class` | `temperature`, `humidity`, `battery`, `power`, `energy`, `voltage`, `current`, `illuminance`, `pressure`, `carbon_dioxide`, `pm25`, `motion`, `occupancy`, `door`, `window`, `smoke`, `moisture`, … |
| `entity` | Platform names: `light`, `switch`, `sensor`, `climate`, `cover`, `lock`, `media_player`, `vacuum`, … |
| `action` | `turn_on`, `turn_off`, `toggle`, `open`, `close`, `stop`, `lock`, `unlock`, `refresh`, `restart`, `identify`, `pair`, `reset`, `retry`, `save`, `cancel`, … |
| `config` | `host`, `port`, `username`, `password`, `api_key`, `access_token`, `email`, `name`, `device`, `area`, `region`, `poll_interval`, `timeout`, `use_tls`, `verify_tls`, `client_id`, `client_secret`, … |
| `message` | `cant_connect` ({host}), `auth_failed`, `invalid_api_key`, `timeout` ({host}), `rate_limited` ({count}), `device_offline` ({name}), `device_online` ({name}), `press_link_button`, `pairing_required` ({name}), `invalid_response` ({host}), `not_supported` ({name}), `update_available` ({version}), `unknown_error` |
| `time` | `seconds`, `minutes`, `hours`, `days`, each a plural with `{count}` |
| `word` | `yes`, `no`, `none`, `all`, `enabled`, `disabled`, `online`, `offline`, `low`, `medium`, `high`, `warning`, `error`, `today`, `tomorrow`, `yesterday` |

The full lists are [crates/runewatt-pkg/locales/common/](../crates/runewatt-pkg/locales/common/).
Every language there has exactly the same keys (a test checks), so a new entry needs every
language at once. To add a language, copy `en.json`, translate it, and add it to
`COMMON_LANGUAGES` in [i18n.rs](../crates/runewatt-pkg/src/i18n.rs).

`rwp pack` refuses a reference the dictionary doesn't have. A server whose dictionary is
older than the plugin accepts one at install, and shows the key's last segment, humanized
("Poll interval"), until the server is updated.

## Fallback

For a user reading `fr-CA`, the server tries the plugin's `fr-CA` file, then `fr`, then `en`,
then the manifest's own text. A reference is resolved the same way in the dictionary.

Chinese picks its script from the region when the tag doesn't name one: `zh`, `zh-CN` and
`zh-SG` read `zh-Hans`, and `zh-TW`, `zh-HK` and `zh-MO` read `zh-Hant`. Name the files by
script (`zh-Hans.json`, `zh-Hant.json`), not by country.

Portuguese outside Brazil (`pt-AO`, `pt-MZ`, …) tries `pt-PT` before `pt`, and plain `pt`
means Brazilian. Norwegian (`no`) and Nynorsk (`nn`) try Bokmål (`nb`) before English.

## Limits

Each file: at most 64 KiB, 2048 strings, 6 levels deep, 2000 characters per string, and no
control characters other than newlines. At most 64 languages per plugin. Strings are shown as
plain text, never HTML.

## For reviewers

Translated text shows up on the consent sheet, so read every language a plugin ships, not
just English: a "why" that's harmless in English and misleading in French is still
misleading. The capability's title and risk badge on that sheet are always the server's own
words, in every language.

## Translating at run time

Text the plugin makes while it runs, such as an error a service call returns, goes through
the `runewatt:locale@0.1.0` extension. Declare it in the manifest:

```jsonc
"extensions": ["runewatt:locale@0.1.0"]
```

and use the SDK's `t!` macro, with keys from the `messages` section or the common dictionary:

```rust
use runewatt_plugin_sdk::{locale, t};

// translations/fr.json: "messages": { "out_of_range": "La température {value} °C est hors plage ({min} à {max} °C)." }
invalid!("{}", t!("messages.out_of_range", value = t, min = 7, max = 30));
warn!("{}", t!("@common.message.cant_connect", host = ip));

let l = locale::current();          // language, unit system, time zone, currency, country
if l.unit_system == locale::UnitSystem::UsCustomary { /* show °F */ }
let text = locale::translate_in("de", "messages.filter_due", &[("count", "3")]);
```

Arguments are formatted with `Display`. `t!` never fails: an unknown key comes back
humanized ("Filter due"), so a missing translation shows up as odd English, not an error.
Read `locale::current()` when you need it instead of at init, since the user can change it
while the plugin runs. Numbers, dates and units are formatted by the plugin; the extension
doesn't format them.

The extension needs no capability: it exposes the language and regional settings, never
the home's coordinates. Without the declaration the host refuses to load a component that
imports it, and a server older than v0.3.2 refuses to install the plugin at all, saying
which extension is missing. The harness runs it too: `Harness::new("my-plugin").language("fr")`.

## The web app

The web app's own text is in [web/src/i18n/locales/](../web/src/i18n/locales/), one flat JSON file
per language keyed like `nav.settings`, and `t('nav.settings')` in a component reads it
(`web/src/i18n/index.ts`). It shows the language picked under **Settings › Appearance › Language**,
kept in this browser, or else the first of the browser's languages it has, with the same fallback as
the server (`pt-AO` reads `pt-PT`, then `pt`; `zh-TW` reads `zh-Hant`). A key a language doesn't
have shows in English, so pages are translated a piece at a time. It has the languages of the common
dictionary (a test keeps the two lists the same), and so far translates the navigation, the phone
menu, the quick actions palette, What's new and its pips, notifications, the connection status and
banners, the sign-in page, the NFC tag and share pages, the dashboard page and its editing tools
(card types, sizes, sections and when each shows, and the card editor with its options, tap actions
and visibility rules), its sheets (sharing by link among them) and the greeting on Home, shared
links' PIN and unavailable pages, the Entities page and the entity drawer, the automation, script
and scene lists, the automation, scene, script and dashboard theme editors, run traces, the review
sheet for proposed automations, the trigger, condition and action menus and fields, the sentences
that sum up each block, “Why didn’t it happen?”, the home mode switch, the Energy page, the Plugins
page with its permission sheet, trust notes and plugin settings, the dry-run and replay panels, how
runs ended, the names of the Settings pages, the Appearance, Connection and Areas pages, the notes
and buttons around the server settings, where your home is, the Home Assistant bridge status and
import, the USB sticks, Zigbee and Z-Wave panels, backups with their off-site copies and restoring,
writing and scanning NFC tags, the This device page with installing the app, the wall tablet,
notifications and phone apps, the settings search, token permissions and their activity, creating a
token, the Tokens page, the Helpers page, the Code cards page, the Settings page descriptions, the
Voice page, the Accounts page, the Developer page, the code card editor’s error messages, the theme
preview, the dashboard editor’s error messages, the theme checker’s error messages, the messages
when you import an app theme, the errors when connecting or signing in, the generated Home
dashboard’s sections, the errors when signing in with a password or passkey, the dashboard and theme
save messages, an entity’s settings, the messages when a plugin is installed or a script stopped,
the weather and alarm panel cards, weather conditions, the light, lock, blind, thermostat and media
player tiles, the camera player, the code card messages, the reminder to set your home’s location,
the room card, the checks on server settings, the voice assistant’s own replies, the built-in
themes’ descriptions, the offer to reload for a new version, the button card’s confirmation hint,
page titles in the browser tab and on a phone, the statistic card’s labels, the logbook and button
cards’ default names, the chart card’s screen reader label, the script run form’s field checks, the
map card’s distances and directions, decimal numbers on thermostats and in theme checks, the message
when a change can’t be made offline, the History, Logbook, Logs, Health, Zones and Audit log pages,
floors and labels, editing several entities at once, recently deleted items, updates of Runewatt and
its plugins, plugin setup steps and logs, the calendar, to-do, gauge, home climate and mood cards,
the welcome header, the alarm helper, the Frame TV gallery, e-ink tags, the controls of every kind
of device tile, and the states of things on tiles and lists.

**The server settings** (Settings › Home, Network, Plugins and the other server pages) are declared
once, in English, in `crates/runewatt-server/src/settings.rs`, and the server sends them as they are.
The app translates them by key: `sset.<key>` for a setting's label, `sset.<key>.help` for its help,
`sset.<key>.<value>` for a choice, `spage.<id>` and `spage.<id>.blurb` for a page, `ssec.<section>`
for a section (the English title in lower case, `off_site_copies`), `sstart.<flag>` and `sval.<value>`
for what was set at startup (`localize()` in `web/src/settings/model.ts`). Text with no key, such as
a choice a plugin adds, shows as the server sent it. `en.json` keeps a copy of the English, and a
test (`web/src/settings/localize.test.ts`) compares it word for word with the server's own view in
`web/src/settings/demo-settings.json`, which a Rust test rewrites when a setting changes. So adding
or rewording a setting means adding or changing its English keys, and the test lists them.

When the server refuses a change (*Entities per plugin: must be from 1 to 10000*), its error carries
a `translation_key` and `translation_placeholders`, as Home Assistant's errors do. The key is
`srv.err.<reason>`, and a refusal about one setting names it in the placeholders (`setting`), so the
app shows its own label in front (`refusalText()` in `web/src/settings/model.ts`). The reasons and
their English are listed once, in `REFUSALS` in `settings.rs`. A Rust test copies them to
`web/src/settings/refusals.json`, and a web test checks `en.json` against that copy. A reason the app
doesn't know yet, from a newer server, shows in the server's English.

Words the common dictionary already has come from it, not from the app's files:
`common('state.locked')` reads the dictionary in the app's language, so a state like *Locked* or
*Away* is translated once for plugins and the app alike. The app bundles the dictionary from
`crates/runewatt-pkg/locales/common/` (the Docker build copies it in for that).

To translate more of a page, add its English to `en.json`, use `t()` for it, and add the other
languages' text to their files (a key may be left out of a language). Keys are typed, so a key
that isn't in `en.json` fails the type check. Placeholders are `{name}`; a value may be a plural
object chosen by `count`, as in plugin files (`{"one": "{count} entity", "other": "{count}
entities"}`; Polish, Czech and Ukrainian add `few` and `many`). A test checks every language has
the same placeholders as English and an `other` form for each plural.

A few habits keep the translations whole sentences:

- **A link inside a sentence** is a `{link}` placeholder in one key, and the link's text is
  another key. `aroundLink(t('sc.none'))` splits the sentence into the text before and after,
  so the page renders text, link, text and each language puts the link where its grammar wants
  it. Another element works the same way: `aroundLink(t('ent.keys'), 'key')` for a `<kbd>`.
  With two or more slots, `slotted(t('ca.calls'))` cuts the sentence at each `{slot}` in the
  language's order (Japanese names the targets before the service), and the page renders each
  slot as its own element.
- **Names the app already has** are passed in, not retranslated: the sign-in page's
  *Settings › Accounts* is `t('nav.settings')` and `t('settings.page.accounts')`, and the
  Entities page's type filters are the dictionary's `entity.light`, `entity.climate` names.
- **Times, dates and numbers** come from the browser's `Intl` in the app's language: `rtf()` in
  `web/src/utils/time.ts` for "5 minutes ago" and "yesterday", `toLocaleTimeString(locale.value)`
  for clock times, `num(x, digits)` from `@/i18n` for numbers ("21,5" in German). Never `undefined`
  (that is the browser's language, which may not be the one picked). Only the words around them
  ("Ran {when}", "at {time}") are keys.
- **Fragments that end up in a sentence** ("by Sam, from the app" after "Changed 5 min ago")
  are written to read in that spot; Japanese, Korean and Chinese put them in parentheses, since
  their word order differs.
- **Words that change form with grammatical gender** (*Make your first one*: a scene, a script)
  get a key for each place they're used, even when the English is the same.

## Not yet

- More languages in the common dictionary (Arabic, Hebrew, Bulgarian, Vietnamese, …).
  Right-to-left ones need nothing special in the dictionary, but the web app would need to
  lay pages out right to left. Hungarian, Romanian and Russian are in the dictionary
  (v0.5.17) but not yet in the web app, which reads English for them.
- Some text the server sends (service text and camera status) follows the server's language,
  not the one picked in the browser. Plugin entity names follow the browser's (v0.5.36). The server settings themselves, and
  the messages when a change to one is refused, are translated in the app, by key, into all 21
  languages (above). The plugin store,
  installed plugins, their settings and consent sheets and plugin pages follow the browser's:
  the web app sends its language with each `runewatt/plugins/*` and `runewatt/plugin_ui/*`
  command as `language`, and a client that sends none gets the server's. The demo house's
  names and the *What's new* entries stay in English.
