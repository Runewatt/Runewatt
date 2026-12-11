# Matrix

Send notifications from a matrix.org account to unencrypted Matrix rooms. Custom homeservers and encrypted rooms are not supported yet.

Install **Matrix** from Plugins, then fill in its setup fields. Open **Plugin pages → Matrix notifications** to send a test, or use `matrix.send` in an automation with `message` and an optional `title`. Installation itself sends nothing.

- **matrix.org access token:** Use an access token for a dedicated matrix.org account that has joined your notification room.
- **Default room ID:** Copy the internal room ID (!…:server) from the room settings, not its #alias. The room must be unencrypted; encrypted rooms are refused.

The action's optional `destination` overrides the default with another chat/conversation/room ID. It must be accessible to the same bot or account.

Messages are text only. Success means the API accepted the message, not that a recipient read it. Provider errors fail the action; there are no automatic retries, queues or attachments. A timeout can mean the message was sent without an acknowledgment, so retrying may duplicate it. Credentials and remote response bodies are not included in action results.

Setup, limits and examples: [notification destinations](../../docs/notification-destinations.md). Protocol behavior is covered with fake HTTP servers in [the plugin harness](../../crates/runewatt-plugin-harness/tests/plugins/notifications.rs); live-account verification is still outstanding.
