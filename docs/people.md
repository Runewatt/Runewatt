# People

A person (`person.*`) is someone who lives here: a name, maybe an account, and the trackers that
say where they are. Its state is `home`, the name of a zone they're in, or `not_home`, and
`zone.home` counts the people at home, so automations can ask "is anyone home?" or "did the
last person just leave?".

## Who has one

- **Every account gets a person**, named after it, the first time Runewatt sees the account
  (at startup, and within half a minute of adding one). A person you delete stays deleted.
- **Someone without an account**, a child with a tracker tag, say: Settings › Accounts › Who's
  home › **Someone without an account**.

Settings › Accounts › **Who's home** lists everyone with where they are. Admins add, change and
remove people there; everyone else sees them.

## Trackers

A tracker is a `device_tracker.*` entity:

- **A phone with Home Assistant's app** (docs/mobile-app.md). Registering the phone adds its
  tracker to its account's person by itself, and removing the phone takes it off.
- **A router or presence plugin**, which says `home` or `not_home` by whether it sees a device:
  UniFi, OpenWrt and FRITZ!Box (by the phones on the network, no app needed;
  docs/integrations.md).

Pick a person's trackers in their Edit sheet. A person can have up to 20; one tracker can belong
to more than one person.

## Where a person is

Worked out from their trackers the way Home Assistant does it:

1. A tracker that isn't GPS saying `home` wins: the router sees the phone on the Wi-Fi, even if
   the last GPS fix was down the street.
2. Otherwise the newest GPS position: `home`, a zone's name, or `not_home`. Its `latitude`,
   `longitude` and `gps_accuracy` are copied onto the person.
3. Otherwise the newest `not_home`.

Trackers that are `unknown` or `unavailable` don't count, and with none left the person is
`unknown`. `source` names the tracker the state came from.

After a restart, people keep their last state until a tracker reports.

## Zones

A zone is a place with a name, a center and a radius: home, work, a school, the gym.

- **Home** (`zone.home`) is Settings › Home: Coordinates and **Home radius**.
- **Other zones** are made in Settings › **Zones**: a name, an icon, a latitude and longitude
  (typed, or **Use where someone is** to take a person's current position) and a radius from
  1 m to 100 km, set by typing or by dragging the handle on the sketch. Admins change zones;
  everyone else sees them. A home can have up to 100.
- **Passive** zones are for automations only: people inside one don't take its name.

Each zone is a `zone.*` entity named after it (`zone.work`), with `latitude`, `longitude`,
`radius`, `passive` and `persons` attributes. Its state is how many people are in it. Renaming a
zone keeps its entity id, so automations keep working.

A phone or tracker inside a zone that isn't passive reports the zone's name as its state, and so
does its person: `Work` rather than `not_home`. Where zones overlap, the one with the nearest
center wins. A tracker picks up a new or moved zone the next time it reports where it is.

`zone` triggers and conditions work for every zone (docs/automations.md, Zones).

The sketch on the Zones page, like the map card, has no street map under it. The app's content
security policy only lets the page load images from the Runewatt server itself, so no map service
ever learns where the home is or where anyone goes. Zones and people are drawn to scale around
the zone being edited, with a scale bar; to find a place's coordinates, copy them from any map
and paste them in.

## In automations

```yaml
triggers:
  - trigger: state
    entity_id: zone.home
    to: "0"
actions:
  - action: light.turn_off
    target: {entity_id: all}
```

Use `person.*` in `state` and `zone` triggers and conditions, as in Home Assistant
(docs/automations.md, Zones).

## For developers

Home Assistant's WebSocket commands:

| type | who | params | answer |
|---|---|---|---|
| `person/list` | anyone who can read states | | `{storage: [person], config: []}` |
| `person/create` | admins | `name`, `user_id`, `device_trackers`, `picture` | the person |
| `person/update` | admins | `person_id`, and any of the above | the person |
| `person/delete` | admins | `person_id` | `null` |

A person is `{id, name, user_id, device_trackers, picture}`. An account belongs to at most one
person. `picture` is a path on this server (`/...`) or an https address. Up to 100 people.

The entity's attributes are `id`, `user_id`, `device_trackers`, `editable`, `friendly_name`,
`entity_picture`, and the location ones above. Kept in `<config>/.storage/person`, in Home
Assistant's layout. The code is `crates/runewatt-server/src/person.rs`.

Zones have the same kind of commands:

| type | who | params | answer |
|---|---|---|---|
| `zone/list` | anyone who can read states (only zones they may read) | | `[zone]` |
| `zone/create` | admins | `name`, `latitude`, `longitude`, `radius`, `icon`, `passive` | the zone |
| `zone/update` | admins | `zone_id`, and any of the above | the zone |
| `zone/delete` | admins | `zone_id` | `null` |

A zone is `{id, name, icon, latitude, longitude, radius, passive}`: a name of 1 to 64 characters
that isn't `home`, `not_home`, `unknown` or `unavailable` and no other zone has, a radius of 1 to
100,000 meters (100 by default). `zone/list` leaves out `zone.home`. Kept in
`<config>/.storage/zone`; the code is `crates/runewatt-server/src/zone.rs`.
