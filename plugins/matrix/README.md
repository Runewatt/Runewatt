# Matrix

Send text notifications to unencrypted or encrypted Matrix rooms through matrix.org,
another internet homeserver, or a local homeserver. Installation sends nothing.
Encrypted rooms never fall back to plaintext, including if their encryption state
subsequently disappears or cannot be checked.

## Setup

1. Enter the homeserver's client API base URL and the internal room ID (`!…:server`,
   not its `#alias`). The account must already have joined the room. A room ID does
   not select a homeserver. Base paths and ports are supported; redirects and
   alternate homeservers advertised during login are never followed.
2. Choose a sign-in method. **Password** uses the server's advertised
   `m.login.password` flow. Save your username/password, then choose **Sign in**.
   This creates a new dedicated **Runewatt notifications** device and keeps its
   token in private plugin storage. You may clear the password from Settings
   afterwards. **Access token** preserves existing installations and also works
   with a separately obtained device token. Servers offering only SSO/OIDC need
   that token route; this plugin does not implement an interactive SSO browser flow.
3. Choose **Test connection**. No notification is sent. Unencrypted rooms are
   ready after credentials and membership are checked.
4. For an encrypted room, choose **Prepare encryption**. This publishes the
   dedicated device's public keys without sending a room message. Another
   client's existing device keys are never overwritten. A token copied from an
   already encrypted Element/client session is unsuitable; use password sign-in
   or a fresh dedicated device token.
5. In **Verified recipient devices**, compare each listed fingerprint with the
   corresponding device/session details in a trusted recipient Matrix client.
   Select the matching named devices and save. A self-signature establishes that
   a device key document is internally consistent; the fingerprint comparison
   is what establishes your trust. New or changed devices require fresh approval.
6. Use **Send test notification** to send one `Runewatt test notification.` message.
   Open **Plugin pages → Matrix notifications** for other messages, or use
   `matrix.send` in automations with `message` and an optional `title`.

For a LAN homeserver, enable **Homeserver is on my local network** and grant its
local-network permission. Internet homeservers require HTTPS and the independent
internet permission. LAN servers can use HTTP or HTTPS with a trusted certificate;
self-signed certificates are not accepted. Credentials stay on the exact server
configured in Settings. Changing server or password-login username does not reuse
an earlier stored login. Explicit token mode never falls back to a stored login.

The optional action `destination` overrides the room ID, using the same server and
account. Every encrypted destination requires complete membership and approved
recipient devices. Title and message together are limited to 4,000 UTF-16 units.

## Encrypted delivery and recovery

Encryption runs entirely inside the Wasm plugin using the maintained
[vodozemac 0.12.0](https://github.com/matrix-org/vodozemac) Olm/Megolm implementation.
No external client runtime or native service is required. The implementation
follows Matrix's [client E2EE contract](https://spec.matrix.org/latest/client-server-api/#end-to-end-encryption).

Private device identity, Olm sessions, outgoing Megolm sessions and pending key
shares persist in plugin storage. Restore that storage when restoring the plugin.
Missing or corrupt saved keys never cause an existing device identity to be
silently replaced. Public keys are published only after their private identity
has been saved. Ratchets and encrypted pending key shares are saved before the
corresponding network writes.

Before every encrypted send, the plugin checks its account/device identity, fetches
current joined membership events and queries all members' device keys. It validates
signed device and signed one-time keys before sharing a room key over Olm.
Every eligible recipient device must be explicitly approved; an unavailable,
malformed or incomplete key query blocks delivery. A changed Curve25519 or Ed25519
key cannot inherit an earlier approval. Membership event IDs detect a leave/rejoin
between sends, even when the resulting member list is unchanged.

Megolm sessions rotate when membership events or recipient device identities
change, on the room's requested age/message limit, or after seven days/100
messages at the latest. Notification text is sent only as `m.room.encrypted`.
Pending key shares retry only on the next explicit send, with the same saved
transaction ID and ciphertext. No notification message is automatically retried.
A lost acknowledgment can mean a message was delivered; repeating an action may
produce another notification.

**Renew encryption sessions** keeps the dedicated device identity and approvals,
but starts new Olm/Megolm delivery sessions on the next notification. Use it when
a recipient has lost session state. It sends no message itself. If a recipient
changed identity keys, compare and approve its new fingerprint first.

This is a notification sender, not a chat client. It does not implement SAS/QR
cross-signing, receive/decrypt room history, forward historical keys, or maintain
server-side key backups. Explicit fingerprint approval is the supported trust
method. Existing recipients receive keys for future notifications; adding a new
device does not disclose previous notification sessions.

Each encrypted room supports at most 32 joined users and 16 recipient encryption
devices. Each dedicated identity retains at most eight rooms; an instance retains
at most four account/device identities. Responses are limited to 512 KiB and
operations have a shared 15-second deadline, with individual requests limited to
eight seconds. Rate limiting pauses further calls for the reported interval,
bounded to five minutes. No background polling or automatic delivery queue runs.

## Verification

The Wasm harness uses an independent fake homeserver and native recipient that
validates and decrypts actual Olm key shares and Megolm notifications. Tests cover
restart persistence, fingerprint changes, device signatures and signed one-time
keys, membership and timed/message rotation, key-share acknowledgment loss,
message-send uncertainty, storage failure/corruption, explicit session recovery,
password/device setup, account changes, throttling, and refusal of plaintext
fallback. Existing plaintext/custom/LAN transport and notification regressions
are retained. Live homeserver/client verification remains outstanding.

```sh
cargo test -p runewatt-plugin-harness --test plugins notifications:: --locked
```

vodozemac's Apache-2.0 license and attribution are included under `pkg/licenses/`.
Runewatt's integration code is MIT-0.
