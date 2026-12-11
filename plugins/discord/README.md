# Discord

Send Discord notifications through a channel webhook or your bot.

Install **Discord** from Plugins, then fill in its setup fields. Open **Plugin pages → Discord notifications** to send a test, or use `discord.send` in an automation with `message` and an optional `title`. Installation itself sends nothing.

- **Send using:** Choose `webhook` (the existing default) or `bot`. Fill in the fields for that method; unused credentials are ignored. There is no automatic fallback to another method.
- **Webhook:** In Discord, open the text channel settings, Integrations, Webhooks. Create a webhook and copy its URL. The channel is fixed by that webhook; forum thread creation is not supported.
- **Bot:** Create an app in the Discord Developer Portal, copy its Bot token and install the bot in your server with View Channel and Send Messages permissions. With Developer Mode enabled, right-click a channel to copy its ID. This uses Discord's REST API; no Gateway connection or privileged intents are needed for sending these messages.

In bot mode, the action's optional `destination` overrides the default channel ID. The bot must be allowed to send there. Both modes suppress mention pings. Creating DM conversations, creating threads and receiving commands are not implemented.

Messages are text only. Success means the API accepted the message, not that a recipient read it. Provider errors fail the action; there are no automatic retries, queues or attachments. A timeout can mean the message was sent without an acknowledgment, so retrying may duplicate it. Credentials and remote response bodies are not included in action results.

Setup, limits and examples: [notification destinations](../../docs/notification-destinations.md). Protocol behavior is covered with fake HTTP servers in [the plugin harness](../../crates/runewatt-plugin-harness/tests/plugins/notifications.rs); live-account verification is still outstanding.
