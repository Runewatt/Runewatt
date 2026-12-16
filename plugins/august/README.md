# August / Yale Access

`runewatt.august` brings August and Yale Access smart locks into Runewatt through the August
cloud.

> **Cloud and unofficial.** August doesn't publish this API. The plugin uses the same
> endpoints as the August and Yale Access apps, as documented by the open
> [yalexs](https://github.com/bdraco/yalexs) library. August can change or close it at any
> time, and every command goes through August's servers and the lock's Wi-Fi bridge. If your
> lock supports Matter or a local protocol (Z-Wave, Zigbee), that is the better choice.

## Setup

1. Choose the app your locks are set up in (**August** or **Yale Access**) and how you sign in
   (**email** or **phone number**). Enter that email or phone number (a phone number with its
   country code, like `+15551234567`) and the password, and save.
2. The first sign-in needs a code. The connection status reads **Needs a code**: choose
   **Send code**, and August sends a code by email or text message.
3. Enter it under **Verification code**, save, and choose **Verify code**. The status turns to
   **Connected** and your locks appear.
4. Optional: set an **Unlock code** (4 to 12 digits) that every unlock from Runewatt must give.

Best: in the app, invite a second account with access to your locks, and sign in here with
it. August's activity then names that account for what Runewatt does, and signing out here
never affects your phone.

The plugin keeps a random install id and the access token in its own storage. A restart
doesn't sign in again. The token is renewed a week before it runs out. If August refuses it,
the plugin signs in once more with the saved password. A trusted install needs no new code.
If the password is wrong, or August wants a new code, the status says so and the plugin
stops trying until the settings change or an action is chosen, so the account isn't locked
by repeated attempts.

Yale Home accounts (the app outside the US) use another service and sign-in and aren't
supported.

## What you get

For each lock (unique ids are August's lock ids):

| Entity | Unique id | Notes |
|---|---|---|
| Lock (`lock`) | `{lockId}` | `locked`, `unlocked`, `locking`, `unlocking`, `jammed`, `unknown`. Lock and unlock. Attributes: `changed_by` (who last locked or unlocked it, from the activity feed), `august_status` (August's own status), `bridge_online`, `code_format`. |
| Door (`binary_sensor`, door) | `{lockId}-door` | Only with DoorSense set up. `on` is open. |
| Battery (`sensor`, %) | `{lockId}-battery` | |
| Last activity (`sensor`) | `{lockId}-activity` | The newest lock operation in words, like "Unlocked by Anna Smith (keypad)". Its changes show in the logbook. Attributes: `action`, `person`, `method`, `time`. |

Each new lock operation in the feed also fires an `august_activity` event with `entity_id`,
`action` (`locked`, `unlocked`, `unlatched`, `jammed`), `person` (when August knows a name),
`method` (`keypad`, `remote`, `manual`, `auto-lock`, `tag`, `one-touch`, or none), `time` and
`text`. Entries from before the plugin started are not announced. Auto-lock and turning the
thumb turn by hand have no person.

A `connection` sensor reads `connected`, `needs_setup`, `needs_pairing` (a code is needed) or
`unavailable`, with `error` saying why.

## Unlocking is protected

- `lock` is a security-sensitive domain in Runewatt. Unlocking from the web app needs a
  second tap, an AI agent asks first, and a share link needs its PIN to unlock.
- With an **Unlock code** set, `lock.unlock` must carry it as `code`. The code is compared in
  constant time. After five wrong codes, unlocking pauses for five minutes. Locking never
  asks for the code.
- Commands are sent once and never repeated by the plugin. An offline bridge, a busy bridge
  or no answer in time is reported as such. A command with no answer says the lock may
  still have moved.
- The password, the verification code, the unlock code and the access token are never
  written to the log or to entity attributes.

## How it talks to August

- Every `poll_seconds` (two minutes by default, one minute at least): each lock's details
  (`GET /locks/{id}`) and each house's activity feed (`GET /houses/{id}/activities`,
  version 4.0.0). The lock list is read every six hours.
- Commands: `PUT /remoteoperate/{id}/lock` or `/unlock` in the asynchronous form. The lock
  shows `locking` or `unlocking` until it is read again 5 and 15 seconds later. The activity
  feed is read 30 seconds later.
- After a failed read, the next waits twice as long each time, up to 30 minutes. After a rate
  limit, at least ten minutes. Locks show as unavailable after two failed reads in a row.
- There are no push updates. The apps get changes over a PubNub channel, which this plugin
  doesn't use yet. Changes show at the next read.

## Permissions

| Capability | Why |
|---|---|
| `network:http` to `api-production.august.com` | Sign in, read the locks and their activity, and send commands. |

## Limits and what is unverified

- Tested only against a fake August cloud in the plugin harness, built from the open
  implementations. It has **not** been run against a real August or Yale Access account or
  lock.
- The `x-august-api-key` is the apps' public key, as yalexs uses it. The User-Agent names
  Runewatt instead of an app version, and it is unverified whether August accepts that.
- Unlatch (Yale locks that can pull the latch) isn't offered.
- Keypad battery, auto-lock settings and doorbells aren't read.

## References

- [yalexs](https://github.com/bdraco/yalexs): `api_common.py` (endpoints, headers,
  verification), `authenticator_common.py` (sign-in and renewal), `activity.py` (actions and
  who did them), `lock.py` (statuses).
