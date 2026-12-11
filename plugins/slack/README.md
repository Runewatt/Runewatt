# Slack

Send notifications to Slack channels or existing direct-message conversations.

Install **Slack** from Plugins, then fill in its setup fields. Open **Plugin pages → Slack notifications** to send a test, or use `slack.send` in an automation with `message` and an optional `title`. Installation itself sends nothing.

- **Bot token:** Create a Slack app with the chat:write bot scope, install it in your workspace and copy its Bot User OAuth Token.
- **Default conversation ID:** Invite the bot to the channel and copy its channel ID (C… or G…). Existing direct-message conversation IDs (D…) also work.

The action's optional `destination` overrides the default with another chat/conversation/room ID. It must be accessible to the same bot or account.

Messages are text only. Success means the API accepted the message, not that a recipient read it. Provider errors fail the action; there are no automatic retries, queues or attachments. A timeout can mean the message was sent without an acknowledgment, so retrying may duplicate it. Credentials and remote response bodies are not included in action results.

Setup, limits and examples: [notification destinations](../../docs/notification-destinations.md). Protocol behavior is covered with fake HTTP servers in [the plugin harness](../../crates/runewatt-plugin-harness/tests/plugins/notifications.rs); live-account verification is still outstanding.
