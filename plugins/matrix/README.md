# Matrix

Send notifications through matrix.org or your own homeserver to unencrypted Matrix rooms.
Custom homeservers require Runewatt v0.7.8 and Matrix plugin v0.2.0. Existing installations
keep using matrix.org unless you change the homeserver setting. Encrypted rooms remain unsupported.

Install **Matrix** from Plugins, then fill in its setup fields. Open **Plugin pages → Matrix notifications** to send a test, or use `matrix.send` in an automation with `message` and an optional `title`. Installation itself sends nothing.

- **Homeserver URL:** Use the client API base URL from your account settings, such as
  `https://matrix.org` or `https://chat.example.com`. Include its port/base path if needed.
  This is the server holding your account; the room ID's server can be different.
  Use the final URL: redirects and automatic homeserver discovery are not followed.
- **Homeserver is on my local network:** Enable this for a LAN server and grant local-network
  access. Internet servers need the separate internet permission and HTTPS. Local servers
  can use HTTP or HTTPS with a trusted certificate; self-signed certificates are not accepted.
- **Access token:** Use a client access token for a dedicated account on that homeserver
  which has joined your notification room. Changing homeservers normally also means changing
  the token; credentials are sent only to the configured server.
- **Default room ID:** Copy the internal room ID (!…:server) from the room settings, not its #alias. The room must be unencrypted; encrypted rooms are refused.

The action's optional `destination` overrides the default with another room ID. It must be
accessible to the same account. It cannot change the homeserver or credentials.

Messages are text only. Success means the API accepted the message, not that a recipient read it. Provider errors fail the action; there are no automatic retries, queues or attachments. A timeout can mean the message was sent without an acknowledgment, so retrying may duplicate it. Credentials and remote response bodies are not included in action results.

Setup, limits and examples: [notification destinations](../../docs/notification-destinations.md). Protocol behavior is covered with fake HTTP servers in [the plugin harness](../../crates/runewatt-plugin-harness/tests/plugins/notifications.rs); live-account verification is still outstanding.
