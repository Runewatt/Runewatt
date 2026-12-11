# Discord

Send notifications to a Discord channel through its webhook.

Install **Discord** from Plugins, then fill in its setup fields. Open **Plugin pages → Discord notifications** to send a test, or use `discord.send` in an automation with `message` and an optional `title`. Installation itself sends nothing.

- **Channel webhook URL:** In Discord, open the channel settings, Integrations, Webhooks. Create a webhook and copy its URL. Text channels only; forum threads are not supported yet.

Messages are text only. Success means the API accepted the message, not that a recipient read it. Provider errors fail the action; there are no automatic retries, queues or attachments. A timeout can mean the message was sent without an acknowledgment, so retrying may duplicate it. Credentials and remote response bodies are not included in action results.

Setup, limits and examples: [notification destinations](../../docs/notification-destinations.md). Protocol behavior is covered with fake HTTP servers in [the plugin harness](../../crates/runewatt-plugin-harness/tests/plugins/notifications.rs); live-account verification is still outstanding.
