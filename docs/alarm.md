# Alarm

An alarm is a helper (kind `alarm`) that makes an `alarm_control_panel.*` from the home's own
sensors: door and window contacts, motion sensors, locks. You arm it, it watches the sensors you
chose for that mode, and when one opens it counts down the entry delay and then goes off. It has
no siren of its own: an automation does whatever "going off" should mean (see
[Sounding a siren](#sounding-a-siren-or-sending-a-notification)).

Make one on **Settings → Helpers → Alarm**, or with `alarm/create` over the WebSocket API. Its
panel (keypad, arm buttons, countdown) shows in the entity's drawer and in an alarm panel card on
a dashboard.

## States

| State | Meaning |
| --- | --- |
| `disarmed` | not watching anything |
| `arming` | the exit delay: armed once it runs out (`next_state` says in which mode) |
| `armed_home`, `armed_away`, `armed_night`, `armed_vacation`, `armed_custom_bypass` | watching that mode's sensors |
| `pending` | a sensor opened: the entry delay, to disarm before it goes off |
| `triggered` | going off, for the mode's trigger time |

- **Arming:** `alarm_arm_<mode>` starts that mode's exit delay (`arming_time`). With no exit
  delay it's armed at once. Arming in the mode it's already in (or arming towards) changes
  nothing.
- **Something opens:** a watched sensor opening while armed starts the entry delay (`delay_time`),
  or sets it off at once without one. `tripped_by` names the sensor.
- **A door left open:** a sensor that's still open when the exit delay ends sets it off, as
  walking in would.
- **After going off:** when the trigger time is over, the alarm disarms if
  `disarm_after_trigger` is set. Otherwise it goes back to armed, and the sensors still open sit
  out until they close. With `trigger_again` off it stays armed but won't go off again until
  it's disarmed and armed anew. A trigger time of 0 keeps it going off until it's disarmed.
- **The panic button:** `alarm_trigger` sets it off by hand. When armed it goes through the
  entry delay; when disarmed or arming it goes off at once, for the alarm's own `trigger_time`,
  and disarms afterwards. It needs no code.

A sensor counts as open when its state is `on`, `open`, `opening`, `unlocked`, `unlocking` or
`detected`. One that's `unavailable` or `unknown` doesn't set it off.

The attributes say what the panel needs: `code_format` (`number`, `text` or null for no code),
`code_arm_required`, `supported_features` (the modes it has, and triggering), `next_state`,
`previous_state`, `ends_at` (when the countdown ends), `tripped_by`, `bypassed` and
`locked_until`.

## Arming with something open

Arming while one of the mode's sensors is open is refused, and the error names it: "can't arm while
Front door is open. Close it first, or arm anyway". The panel shows this with an **Arm anyway** button. Arming
anyway (`force: true` in the service call) leaves the open sensors out (`bypassed`) until they
close; from then on they're watched again.

## The code

A code is optional. With one, disarming always needs it, and arming needs it too unless "Needed
to arm" is turned off. Triggering never needs it. A code of digits only gets a number keypad
(`code_format: number`); anything else gets a text field. It's 4 to 64 characters.

The disarm path is treated like a sign-in:

- **Only a hash is kept.** The code is hashed with argon2 and a random salt, as account passwords
  are, and only the hash is stored in `.storage/alarm`. Checking a code compares hashes in
  constant time.
- **It's never shown.** `alarm/list`, `alarm/create` and `alarm/update` don't return the hash, and
  the alarm's attributes only say which kind of code it has. A code sent to `alarm/create` or
  `alarm/update` is hashed and dropped; a `code_hash` sent by a client is ignored.
- **It stays out of the event stream.** The `code` field of every `alarm_control_panel` service
  is write-only: it's taken out of the `call_service` event and recorded in the activity log by
  name only, never its value.
- **Every caller needs it.** Any token that can call the service still has to give the code:
  admins, agents, automations and share links alike. Signing in doesn't stand in for it.
- **Wrong codes lock it.** After 5 wrong codes in a row, the alarm refuses every code (the right
  one too) for 30 seconds, then 60, 120 and so on, up to 15 minutes, until a right code is given.
  A call without a code isn't counted. Codes are checked one at a time. The count is kept in
  memory, so a restart clears it.
- **Wrong codes are recorded.** Each one fires an `alarm_control_panel.wrong_code` event with the
  `entity_id`, the `service`, the number of `failures` and `locked_until`, and who called (the
  call's context); never the code. It shows in the activity log, and an automation can trigger
  on it.
- **An armed alarm can't be changed.** While an alarm is arming, armed, pending or going off,
  `alarm/update` and `alarm/delete` are refused, so someone who can edit helpers but doesn't
  know the code can't remove the code or the alarm to quiet it.

### Who can call it

- Calling a service on it needs `services:call:alarm_control_panel` (or one service, like
  `services:call:alarm_control_panel.alarm_arm_away`), and being able to see the alarm, like
  any other entity. `alarm_control_panel` is one of the guarded domains:
  - granting that scope is marked high risk;
  - an agent's call waits for a person to confirm it;
  - a dashboard asks before acting;
  - a share link needs its PIN for it (and a link without a PIN only shows it).
- Making, changing and deleting alarms (`alarm/list`, `alarm/create`, `alarm/update`,
  `alarm/delete`) is for admins only, like every helper.

An automation or script that disarms the alarm has to carry the code in its service call, in
plain text in its YAML. Only admins can read automations, but think twice before writing one.

## Settings

| Field | Default | |
| --- | --- | --- |
| `name` | | required |
| `code` | | the code to set, 4 to 64 characters; as text, so a leading 0 is kept |
| `remove_code` | | `true` takes the code away |
| `code_arm_required` | `true` | arming needs the code too |
| `disarm_after_trigger` | `false` | disarm when the trigger time is over, instead of going back to armed |
| `trigger_again` | `true` | after going off, it can go off again without being armed anew |
| `trigger_time` | `120` | seconds it goes off for when set off by hand while disarmed (0: until disarmed) |
| `modes` | | required: at least one of `home`, `away`, `night`, `vacation` and `custom_bypass` |
| `modes.<mode>.arming_time` | `60` | the exit delay, in seconds (at most an hour) |
| `modes.<mode>.delay_time` | `60` | the entry delay, in seconds (at most an hour) |
| `modes.<mode>.trigger_time` | `120` | seconds it goes off for (at most a day; 0: until disarmed) |
| `modes.<mode>.sensors` | `[]` | up to 200 entities it watches in this mode |

```json
{
  "type": "alarm/create",
  "name": "House",
  "code": "4821",
  "modes": {
    "away": {"arming_time": 60, "delay_time": 30, "sensors": ["binary_sensor.front_door", "binary_sensor.hall_motion"]},
    "home": {"arming_time": 0, "delay_time": 30, "sensors": ["binary_sensor.front_door"]}
  }
}
```

A mode with no sensors can only go off by hand.

## After a restart

The alarm's state is saved in `.storage/alarm_state` whenever it changes, and it picks up where
it was:

- An armed alarm stays armed.
- A countdown that's still running carries on to the same end.
- One that ran out while Runewatt was stopped does what it would have done. An exit delay that
  ran out arms it. An entry delay that ran out sets it off, for the whole trigger time, so
  unplugging Runewatt during the entry delay doesn't get past it.
- A watched sensor that comes back open while the alarm is armed sets it off.

## Sounding a siren or sending a notification

The alarm going off is the state `triggered`. An automation turns that into noise and messages:

```yaml
alias: Alarm going off
triggers:
  - trigger: state
    entity_id: alarm_control_panel.house
    to: triggered
actions:
  - action: siren.turn_on
    target:
      entity_id: siren.hallway
  - action: notify.notify
    data:
      title: Alarm
      message: "The alarm went off ({{ state_attr('alarm_control_panel.house', 'tripped_by') or 'by hand' }})."
```

And one to stop the siren when it's disarmed or done:

```yaml
alias: Alarm quiet
triggers:
  - trigger: state
    entity_id: alarm_control_panel.house
    from: triggered
actions:
  - action: siren.turn_off
    target:
      entity_id: siren.hallway
```

A warning while the entry delay runs is a trigger `to: pending`. Wrong codes are a trigger on
the `alarm_control_panel.wrong_code` event:

```yaml
alias: Wrong alarm codes
triggers:
  - trigger: event
    event_type: alarm_control_panel.wrong_code
conditions:
  - condition: template
    value_template: "{{ trigger.event.data.failures >= 3 }}"
actions:
  - action: notify.notify
    data:
      message: "{{ trigger.event.data.failures }} wrong codes at the alarm."
```
