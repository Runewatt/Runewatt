# Telegram

Telegram bot notifications to people, groups and channels.

Install **Telegram** from Plugins, then fill in its setup fields. Open **Plugin pages → Telegram notifications** to send a test, or use `telegram.send` in an automation with `message` and an optional `title`. Installation itself sends nothing.

- **Bot token:** Create a bot with @BotFather in Telegram and paste its token.
- **Default chat ID:** Start a chat with your bot first, or add it to a group. Use the numeric chat ID (groups are negative) or a public channel @username.

The action's optional `destination` overrides the default with another chat/conversation/room ID. It must be accessible to the same bot or account.

Messages are text only. Success means the API accepted the message, not that a recipient read it. Provider errors fail the action; there are no automatic retries, queues or attachments. A timeout can mean the message was sent without an acknowledgment, so retrying may duplicate it. Credentials and remote response bodies are not included in action results.

Setup, limits and examples: [notification destinations](../../docs/notification-destinations.md). Protocol behavior is covered with fake HTTP servers in [the plugin harness](../../crates/runewatt-plugin-harness/tests/plugins/notifications.rs); live-account verification is still outstanding.
