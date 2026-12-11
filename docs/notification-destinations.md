# Telegram, Discord, Slack, Matrix and ntfy notifications

Install the destination you want from **Plugins**. All five official plugins are in the
bundled catalog, under `runewatt.telegram`, `runewatt.discord`, `runewatt.slack`,
`runewatt.matrix` and `runewatt.ntfy`. They send messages using your account or bot; no Runewatt relay account
is involved. Existing Runewatt push and companion-app notifications work separately.

After saving the plugin's setup fields, open **Plugin pages** and its notification page.
Enter a message and press **Send notification** to test delivery. Installing or opening a
page never sends a message automatically. Tokens and webhook URLs are password fields.

| Plugin | Setup | Automation action | Initial limits |
|---|---|---|---|
| Telegram | BotFather token and a default chat ID | `telegram.send` | Text only; the person must start the bot first, or add it to their group/channel |
| Discord | Channel webhook URL **or** bot token and channel ID | `discord.send` | Bot must have channel access; no mention pings; no automatic DM/thread creation |
| Slack | Bot token with `chat:write` and conversation ID **or** incoming webhook URL | `slack.send` | Webhook channel is fixed; bot must be invited to the channel; opening a new DM is not implemented |
| Matrix | Homeserver URL, account access token and internal room ID | `matrix.send` | matrix.org, custom internet or local homeservers; only unencrypted rooms |
| ntfy | Server URL, topic and optional access token | `ntfy.send` | ntfy.sh and self-hosted servers; text, title and priority; no attachments |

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

## Automation example

```yaml
action: telegram.send
data:
  title: Garage
  message: The garage door has been open for 10 minutes.
```

Use `discord.send`, `slack.send`, `matrix.send` or `ntfy.send` with the same fields. For Telegram,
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
