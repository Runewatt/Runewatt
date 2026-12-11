# Slack

Send Slack notifications through your bot or an incoming webhook.

Install **Slack** from Plugins, then fill in its setup fields. Open **Plugin pages → Slack notifications** to send a test, or use `slack.send` in an automation with `message` and an optional `title`. Installation itself sends nothing.

- **Send using:** Choose `bot` (the existing default) or `webhook`. Fill in the fields for that method; unused credentials are ignored. There is no automatic fallback to another method.
- **Bot token:** For bot delivery, create a Slack app with the chat:write bot scope, install it in your workspace and copy its Bot User OAuth Token.
- **Default conversation ID:** For bot delivery, invite the bot to the channel and copy its channel ID (C… or G…). Existing direct-message conversation IDs (D…) also work.
- **Incoming webhook URL:** For webhook delivery, enable Incoming Webhooks in your Slack app, add a webhook to your workspace, choose its channel and copy the `https://hooks.slack.com/services/…` URL.

In bot mode, the action's optional `destination` overrides the default conversation ID. It must be accessible to that bot. In webhook mode, the channel is fixed by the webhook and destination overrides are rejected. A webhook needs no bot token or channel ID in Runewatt.

Messages are text only. Success means the API accepted the message, not that a recipient read it. Provider errors fail the action; there are no automatic retries, queues or attachments. A timeout can mean the message was sent without an acknowledgment, so retrying may duplicate it. Credentials and remote response bodies are not included in action results.

Setup, limits and examples: [notification destinations](../../docs/notification-destinations.md). Protocol behavior is covered with fake HTTP servers in [the plugin harness](../../crates/runewatt-plugin-harness/tests/plugins/notifications.rs); live-account verification is still outstanding.
