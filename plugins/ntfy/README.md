# ntfy

Send text notifications through ntfy.sh or your own ntfy server. Requires Runewatt
v0.7.7 or later for the configured internet-host permission.

Install **ntfy** from Plugins. Set **Default topic**, then subscribe to that same topic
in your ntfy app. Keep **Server URL** at `https://ntfy.sh` or enter your own server URL.
For a server on your LAN, enable **Server is on my local network** and its local-network
permission. Internet servers need the internet permission and HTTPS; local servers can
use HTTP or HTTPS with a trusted certificate. Include the server's port when needed.

Set **Access token** if publishing needs authentication. Create a token in the ntfy
account with permission to publish to the topic; leave it empty for anonymous publishing.
Public topics without access controls can be read by anyone who knows the topic name.

Open **Plugin pages → ntfy notifications** and send a test. Installing the plugin sends
nothing and does not prove the connection works. The same send action works in automations:

```yaml
action: ntfy.send
data:
  title: Garage
  message: The garage door is still open.
  priority: 4
```

`topic` can override the default topic on the same server. Priority is 1–5 (default 3).
Messages are limited to 4096 UTF-8 bytes, and titles to 200 characters. Whitespace and
Unicode are preserved. Server URLs and credentials belong in settings, not action data.

Success returns `{"accepted":true}` after the server acknowledges the message for the
correct topic. This does not prove the phone received it. Rejections, rate limits and
unconfirmed delivery fail the action. No automatic retries, redirects, attachments or
username/password authentication are implemented; use an access token for authentication.

Protocol: [ntfy publishing](https://docs.ntfy.sh/publish/). Tested against fake HTTP
services and through the production plugin host; live-account verification is outstanding.
