# Pushover

Send notifications to your phones and computers through Pushover. Requires a Pushover
account and an application you create there.

Install **Pushover** from Plugins. On pushover.net, create an application (**Your
Applications → Create an Application/API Token**) and paste its API token into
**Application API token**. Paste your user key from the top of the dashboard into
**User or group key**, or a delivery group's key to notify everyone in the group. Both
are 30 letters and digits and are stored as secrets.

**Test connection** asks Pushover to validate the token and key and reports how many
active devices the user has; it sends nothing. **Send test notification** sends one
message saying "Runewatt test notification." to every device. Open **Plugin pages →
Pushover notifications** to send your own text. The same action works in automations:

```yaml
action: pushover.send
data:
  title: Garage
  message: The garage door is still open.
  priority: 1
  sound: siren
  device: phone,tablet
  url: https://example.com/garage
  url_title: Open camera
```

Only `message` is required. Limits follow Pushover's: messages up to 1024 characters,
titles 250, URLs 512 (http or https only) and URL titles 100 (`url_title` needs `url`).
`device` is up to 10 comma-separated device names of up to 25 letters, digits, `_` or
`-`; leave it out to notify every device. `sound` is a Pushover sound name such as
`pushover`, `siren` or `none`.

Priority is -2 (no notification), -1 (quiet), 0 (normal, the default), 1 (high, bypasses
quiet hours) or 2 (emergency). Emergency messages repeat every `retry` seconds (at least
30, default 60) until acknowledged or until `expire` seconds pass (at most 10800, default
3600); `retry` and `expire` are only accepted with priority 2. Emergency sends return the
Pushover `receipt`.

Success returns `{"accepted":true}` once Pushover confirms the message (status 1 and a
request id). This does not prove a device received it. Rejections, rate limits and the
monthly message limit fail the action with a short reason; Pushover's own error text,
the token, the user key and the message are never echoed or logged. There are no
automatic retries or redirects, no attachments, and no HTML messages. Only
`https://api.pushover.net` is contacted.

Protocol: [Pushover message API](https://pushover.net/api). Tested against fake HTTP
services and through the production plugin host; live-account verification is outstanding.
