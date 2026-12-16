# Schlage

`runewatt.schlage` brings Schlage Wi-Fi smart locks (Encode, Encode Plus, Encode Lever) into
Runewatt through the Schlage cloud.

> **Cloud and unofficial.** Schlage doesn't publish this API. The plugin uses the same sign-in
> and endpoints as the Schlage Home app, as documented by the open
> [pyschlage](https://github.com/dknowles2/pyschlage) library. Schlage can change or close it
> at any time, and every command goes through Schlage's servers. If your lock supports Matter
> or a local protocol (Z-Wave, Zigbee), that is the better choice.

## Setup

1. Enter the email address and password of your Schlage Home account and save. Your locks
   appear within a few seconds.
2. Optional: set an **Unlock code** (4 to 12 digits) that every unlock from Runewatt must give.

Best: in the Schlage Home app, share your locks with a second account and sign in here with
it. The lock's log then shows that account's name for what Runewatt does.

Sign-in uses Amazon Cognito's SRP password check, as the app does: the password itself is
never sent. The access token lasts an hour and is renewed with the refresh token, both kept in
the plugin's storage, so a restart doesn't sign in again. When Schlage refuses the refresh
token too, the plugin signs in once more with the saved password. If the password is wrong,
the status says so and the plugin stops trying until the settings change or **Test
connection** is chosen, so the account isn't locked by repeated attempts. Accounts that need
a second sign-in step can't sign in here.

## What you get

For each lock (unique ids are Schlage's device ids):

| Entity | Unique id | Notes |
|---|---|---|
| Lock (`lock`) | `{deviceId}` | `locked`, `unlocked`, `locking`, `unlocking`, `jammed`, `unknown`. Unavailable while the lock is off its Wi-Fi. Lock and unlock. Attributes: `changed_by` (who last locked or unlocked it, from the lock's log), `connected`, `code_format`. |
| Battery (`sensor`, %) | `{deviceId}-battery` | |
| Last activity (`sensor`) | `{deviceId}-activity` | The newest log entry in words, like "Unlocked by Dog walker (keypad)". Its changes show in the logbook. Attributes: `action`, `person`, `method`, `time`. |

Lock states follow the app: passage mode reads as `unlocked`, deadlocked as `locked`, and
both jam states (`2` and the motor jam `4`) as `jammed`.

Each new log entry fires a `schlage_activity` event with `entity_id`, `action` (`locked`,
`unlocked`, `jammed`, `forced_entry`, `keypad_disabled`), `person`, `method` (`keypad`,
`thumbturn`, `app`, `one-touch`, `schedule`, `remote`, `key fob`, `key`, `Apple key`,
`inside button`, `inside lever`, `linked lock`, ...), `time` and `text`. Entries from before
the plugin started are not announced. Other log entries (battery, Wi-Fi, firmware, users
added) are left out.

Names come from the lock's users (their display name; email addresses are never used) and,
for keypad entries, the access code's name. Access codes are read only when a keypad entry
names a code not seen yet, at most every ten minutes per lock, and only the names are kept:
the codes themselves are never read, stored or shown.

A `connection` sensor reads `connected`, `needs_setup` or `unavailable`, with `error` saying
why.

## Unlocking is protected

- `lock` is a security-sensitive domain in Runewatt. Unlocking from the web app needs a
  second tap, an AI agent asks first, and a share link needs its PIN to unlock.
- With an **Unlock code** set, `lock.unlock` must carry it as `code`. The code is compared in
  constant time. After five wrong codes, unlocking pauses for five minutes. Locking never
  asks for the code.
- Commands are sent once and never repeated by the plugin. A lock that is offline gets no
  command. A command with no answer says the lock may still have moved. The only resend is
  after the cloud refuses an ended access token, which it does before acting on the request.
- The password, the tokens, the unlock code and access codes are never written to the log or
  to entity attributes.

## How it talks to Schlage

- Sign-in: `InitiateAuth` (`USER_SRP_AUTH`) and `RespondToAuthChallenge`
  (`PASSWORD_VERIFIER`) at `cognito-idp.us-west-2.amazonaws.com`, then `REFRESH_TOKEN_AUTH`
  to renew, with the app's client id and secret hash.
- Every `poll_seconds` (a minute by default, 30 seconds at least):
  `GET devices?archetype=lock` (all locks, their state and battery, in one request) and
  `GET devices/{id}/logs?limit=20&sort=desc` per lock, at `api.allegion.yonomi.cloud/v1`, with
  the app's API key and the access token.
- Commands: Wi-Fi locks get `PUT devices/{id}` with `{"attributes": {"lockState": 1}}` (lock) or
  `0` (unlock); the reply is the lock as it is now. Locks behind a bridge get
  `POST devices/{id}/commands` with `changelockstate`, the lock's key and the account id
  (`GET users/@me`, read once). Everything is read again 5 and 20 seconds later.
- After a failed read, the next waits twice as long each time, up to 30 minutes; after a rate
  limit, at least ten minutes. Locks show as unavailable after two failed reads in a row.

## Permissions

| Capability | Why |
|---|---|
| `network:http` to `api.allegion.yonomi.cloud` and `cognito-idp.us-west-2.amazonaws.com` | Sign in, read the locks and their logs, and send commands. |

## Limits and what is unverified

- Tested only against a fake Schlage cloud and a fake Cognito (which checks the SRP proof)
  in the plugin harness, built from the open implementation. It has **not** been run against
  a real Schlage account or lock.
- That a keypad entry's `keypadUuid` matches the access code's `accesscodeId` is taken from
  pyschlage's field names and is unverified.
- Locks behind a bridge (Schlage Sense with a Wi-Fi adapter) follow pyschlage's command path
  and are less certain than the Wi-Fi Encode models.
- Door sensors (Encode Plus), auto-lock, beeper and keypad settings aren't read or offered.
- The app's API key and Cognito client are the app's own, as pyschlage uses them; Schlage
  could change them with an app update.

## References

- [pyschlage](https://github.com/dknowles2/pyschlage): `auth.py` (Cognito pool, client and
  API key), `request.py` (endpoints), `lock.py` (lock states and commands), `log.py` (event
  codes), `code.py` and `user.py` (access code and user fields).
- [Amazon Cognito InitiateAuth](https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_InitiateAuth.html)
  and the SRP flow it describes.
