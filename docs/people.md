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
- **A router or presence plugin**, which says `home` or `not_home` by whether it sees a device.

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
