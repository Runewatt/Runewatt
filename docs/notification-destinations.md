# Telegram, Discord, Slack, Matrix, ntfy, Pushover, Gotify and email notifications

Install the destination you want from **Plugins**. All eight official plugins are in the
bundled catalog, under `runewatt.telegram`, `runewatt.discord`, `runewatt.slack`,
`runewatt.matrix`, `runewatt.ntfy`, `runewatt.pushover`, `runewatt.gotify` and `runewatt.email`. They send messages using your account or bot; no Runewatt relay account
is involved. Existing Runewatt push and companion-app notifications work separately.

After saving settings, use **Test connection** in the setup panel. This sends no message.
**Send test notification** sends one message saying “Runewatt test notification.” to the
configured destination. For a custom message, open **Plugin pages** and its notification page.
Installing, saving settings or opening a page never sends a message automatically. Tokens
and webhook URLs are password fields and remain saved when omitted from a settings update.

Connection checks have specific limits:

| Provider | What the check verifies |
|---|---|
| Telegram | Bot identity and access to the configured chat |
| Discord webhook | Incoming webhook identity and associated channel |
| Discord bot | Bot identity and access to a text channel/thread |
| Slack bot | Token authentication only; channel access and delivery need a test message |
| Slack webhook | No read-only verification endpoint; remains **Installed** until an explicit test message succeeds |
| Matrix | Account identity, joined membership and an unencrypted room |
| ntfy | Server health only; publishing permission and delivery need a test message |
| Pushover | App token and user or group key, plus the user's active device count |
| Gotify | Server and database health only; the application token and delivery need a test message |
| Email | Connection, encryption and sign-in; the sender and recipients need a test email |

A successful connection check does not prove message delivery. Setup status records the
last explicit check, resets after settings reload, and is not continuous monitoring.
Rejected credentials, inaccessible destinations and unavailable endpoints remain visible;
tests never add permissions or retry messages automatically.

| Plugin | Setup | Automation action | Initial limits |
|---|---|---|---|
| Telegram | BotFather token and a default chat ID | `telegram.send` | Text only; the person must start the bot first, or add it to their group/channel |
| Discord | Channel webhook URL **or** bot token and channel ID | `discord.send` | Bot must have channel access; no mention pings; no automatic DM/thread creation |
| Slack | Bot token with `chat:write` and conversation ID **or** incoming webhook URL | `slack.send` | Webhook channel is fixed; bot must be invited to the channel; opening a new DM is not implemented |
| Matrix | Homeserver URL, account access token and internal room ID | `matrix.send` | matrix.org, custom internet or local homeservers; only unencrypted rooms |
| ntfy | Server URL, topic and optional access token | `ntfy.send` | ntfy.sh and self-hosted servers; text, title and priority; no attachments |
| Pushover | Application API token and user or group key | `pushover.send` | Text, title, priority -2 to 2 (emergency repeats), sound, devices and a link; no attachments or HTML |
| Gotify | Server URL and application token | `gotify.send` | Self-hosted internet or local servers; text, title and priority 0–10; no extras or images |
| Email | Mail server, port, encryption, optional login, sender and default recipients | `email.send` | Internet or local SMTP servers; plain text with a subject to up to 10 recipients; no attachments or HTML |

## Telegram

Create a bot using Telegram's **@BotFather** and paste its token into **Bot token**.
Open the bot's chat and press Start before sending to yourself. For groups, add the bot;
for channels, give it permission to post.

Set **Default chat ID** to the numeric ID of the conversation, including the minus sign
for a group, or a public channel's `@username`. To find a numeric ID, send the bot a
message, then inspect its Bot API `getUpdates` response locally: `message.chat.id` is
the conversation ID. Keep the token private; do not paste it into a shared URL or chat.
This plugin does not set a webhook, poll updates or receive commands. A bot already using
a webhook needs its existing receiver to obtain the ID instead of `getUpdates`.

Protocol: [Telegram Bot API, sendMessage](https://core.telegram.org/bots/api#sendmessage).

## Discord

Choose **Send using: webhook** or **bot**. Existing installs default to webhook.
Only the chosen method's fields are used; a failed request never falls back to the other
method, even if both credentials are saved.

For **bot** delivery, create an app in the Discord Developer Portal and copy its Bot token.
Install the bot in your server with View Channel and Send Messages permissions. Enable
Developer Mode in Discord, then right-click the destination channel and copy its ID into
**Default channel ID**. The action's optional `destination` can name another accessible
channel ID. This integration sends through REST and does not need a Gateway connection.

For **webhook** delivery:

Open the text channel's **Edit Channel → Integrations → Webhooks**, create a webhook,
and copy its URL into **Webhook URL**. The URL itself is the credential.
Use a standard `https://discord.com/api/webhooks/…` URL without query parameters.

Both modes require Discord's message acknowledgment and suppress mentions, including
`@everyone` and IDs embedded in templated messages. Webhook delivery waits for confirmation
and rejects destination overrides. Neither mode creates DM conversations or threads,
uploads attachments or accepts credentials in action data.

Protocol: [Discord, Execute Webhook](https://docs.discord.com/developers/resources/webhook#execute-webhook)
and [Create Message](https://docs.discord.com/developers/resources/message#create-message).

## Slack

Choose **Send using: bot** or **webhook**. Existing installs default to bot.

For **webhook** delivery, enable **Incoming Webhooks** in your Slack app, add a webhook
to your workspace and choose a channel. Paste its `https://hooks.slack.com/services/…`
URL into **Incoming webhook URL**. No bot token or channel ID is needed in Runewatt.
The channel is fixed by the webhook, so the action rejects destination overrides. Only
HTTP 200 with Slack's plain-text `ok` acknowledgment is treated as accepted.

For **bot** delivery:

Create a Slack app, give its bot the **chat:write** OAuth scope, and install the app in
your workspace. Paste the **Bot User OAuth Token** into **Bot token**. Invite the bot
to the destination channel. Copy the channel ID from its details into **Default
conversation ID**: `C…` or `G…` for channels, `D…` for an existing direct-message
conversation. A display name or a person's user ID is not a conversation ID.

Text formatting and link previews are disabled. Slack API failures are reported even
when the HTTP request succeeds, including missing scope and a bot not in the channel.

Protocol: [Slack, chat.postMessage](https://docs.slack.dev/reference/methods/chat.postMessage/)
and [incoming webhooks](https://docs.slack.dev/messaging/sending-messages-using-incoming-webhooks).

## Matrix

Use a dedicated account and its client access token. Set **Homeserver URL** to the account's
client API base URL from its settings; existing installs default to `https://matrix.org`.
Custom internet servers need HTTPS and internet access. For a LAN server, enable
**Homeserver is on my local network** and grant local access; HTTP and HTTPS with trusted
certificates are supported. Include a port/base path when needed. Use the final URL;
redirects and automatic homeserver discovery are not followed.

Join the notification room, then copy its internal room ID (`!…:server`) from room settings.
The room can be on a federated server: its ID never changes where the account authenticates
or sends. Use a notification room created without encryption; existing encrypted rooms
cannot simply be switched to plaintext. If you change homeservers, update the access token
for the new account as well.

Before each send, the plugin checks the room's encryption state. Encrypted rooms and
failed/ambiguous checks are refused without sending the message. Messages use random
transaction IDs that remain distinct across plugin restarts. Attachments, encrypted
messages, room aliases and automatic room creation/joining are not implemented.

Protocol: [Matrix Client-Server API](https://spec.matrix.org/latest/client-server-api/).

## ntfy

Use `https://ntfy.sh` or enter your own server URL, set a default topic and subscribe to
it in your ntfy app. An optional access token authenticates publishing. For a LAN server,
enable **Server is on my local network** and grant local access; internet servers need
the internet permission and HTTPS. Each permission can be declined independently.

`ntfy.send` accepts `message`, optional `title`, `priority` (1–5) and `topic`. It sends to
the configured server only. Messages are limited to 4096 UTF-8 bytes and titles to 200
characters. The server must acknowledge the correct topic before delivery is reported
accepted. Setup and supported behavior: [ntfy README](../plugins/ntfy/README.md).

## Pushover

Create an application on pushover.net and paste its API token, then your user key (or a
delivery group's key). Only `https://api.pushover.net` is contacted. **Test connection**
validates both with Pushover and reports the active device count without sending.

`pushover.send` accepts `message`, optional `title`, `priority` (-2 to 2), `sound`,
`device` (up to 10 comma-separated names), `url` and `url_title`, within Pushover's
limits (1024-character messages, 250-character titles). Priority 2 (emergency) repeats
every `retry` seconds (30 or more, default 60) until acknowledged or `expire` seconds
pass (10800 at most, default 3600) and returns the Pushover `receipt`. Setup and
supported behavior: [Pushover README](../plugins/pushover/README.md).

## Gotify

Enter your Gotify server's URL and the token of an application created for Runewatt
(application tokens start with `A`; client tokens are refused by the server). For a LAN
server, enable **Server is on my local network** and grant local access; internet
servers need the internet permission and HTTPS. The token is sent in a header, never
in the URL.

`gotify.send` accepts `message`, optional `title` and `priority` (0–10; left out, the
application's default applies). Messages are limited to 4096 UTF-8 bytes and titles to
200 characters. The server must answer with the stored message's id before delivery is
reported accepted. Setup and supported behavior: [Gotify README](../plugins/gotify/README.md).

## Email

Enter your mail server, its port and encryption (`starttls`, usually port 587, or `tls`,
usually 465), the username and password if it needs them (often an app password), the
sender address and up to 10 default recipients. Internet servers need the internet
permission and are always encrypted, with the certificate checked against the server
name. `none` is only for a relay on your local network, needs the local-network permission
for its address and port, and never sends a password.

`email.send` accepts `message`, an optional `subject` and an optional `to` list that
replaces the default recipients. Runewatt, not the plugin, speaks SMTP and writes the
message, so line breaks in the subject or addresses are refused rather than sent. If the
server refuses any recipient, no one gets the message. Each plugin sends at most 60 emails
an hour. Setup and supported behavior: [Email README](../plugins/email/README.md).

## Automation example

```yaml
action: telegram.send
data:
  title: Garage
  message: The garage door has been open for 10 minutes.
```

Use `discord.send`, `slack.send`, `matrix.send`, `ntfy.send`, `pushover.send` or `gotify.send` with the same fields (`email.send` takes `subject` instead of `title`). For Telegram,
Matrix, and Discord/Slack **bot** delivery, an optional `destination` string overrides the configured default
chat, conversation or room ID. It must be reachable by the configured account; no
credentials or server URLs are accepted in action data.

`message` is required and cannot be blank. `title` is optional, at most 200 characters,
and goes above the message. Title and message together are limited to 4,096 characters
for Telegram, 2,000 for Discord and 4,000 for Slack/Matrix (supplementary Unicode
characters conservatively count as two). Long messages fail before sending instead of
being truncated or split. The send page's text inputs have the standard 1 KiB limit;
automation actions can use the full provider limit.

With `return_response`, success returns `{"accepted":true}`. This means the provider
acknowledged the message, not that a person read it or received a phone push. Rejections,
rate limits and missing acknowledgments fail the action and appear in automation traces.
There is no delivery queue or automatic retry. After a timeout, delivery is unknown;
retrying can duplicate a message. Error results do not echo provider bodies, credentials
or message text.

The Wasm harness tests provider requests, acknowledgments, rejected credentials, rate
limits, invalid input, unconfirmed delivery and Matrix encryption checks using fake
HTTP services. These plugins have not yet been verified with live accounts.

Setup references: [Telegram getMe](https://core.telegram.org/bots/api#getme) and
[getChat](https://core.telegram.org/bots/api#getchat),
[Discord webhook lookup](https://docs.discord.com/developers/resources/webhook#get-webhook-with-token),
[channel lookup](https://docs.discord.com/developers/resources/channel#get-channel),
[Slack auth.test](https://docs.slack.dev/reference/methods/auth.test/),
[Matrix account identity](https://spec.matrix.org/latest/client-server-api/#get_matrixclientv3accountwhoami),
[ntfy health checks](https://docs.ntfy.sh/config/#health-checks)
[Pushover user validation](https://pushover.net/api#validate)
the [Gotify REST API](https://gotify.net/api-docs)
and SMTP submission with [STARTTLS](https://www.rfc-editor.org/rfc/rfc3207).
