# Email

Send email notifications through your own mail server.

Install **Email** from Plugins and enter:

- **Mail server** and **Port**: your provider's SMTP server, such as `smtp.example.com`.
  Port 587 is usual for STARTTLS, 465 for TLS and 25 for a local relay.
- **Encryption**: `starttls` or `tls` encrypt the connection and check the server's
  certificate against the name you entered. `none` is only for a relay on your local
  network (a private address, or a name ending in `.local`, `.lan` or `.home.arpa`) and
  never sends a username or password.
- **Username** and **Password**, if the server needs them. Many providers want an app
  password rather than your account password.
- **Sender address**, and optionally a **Sender name**. Your server may only allow your
  own address.
- **Default recipients**: up to 10 addresses, used when an action names none and for the
  test email.

An internet server needs the internet permission; a server on your local network needs the
local-network permission for that address and port. Grant the one you use.

**Test connection** connects, secures the connection and signs in, then quits without
sending anything. **Send test email** sends one email titled "Runewatt test email" to the
default recipients. Open **Plugin pages → Email** to send your own text. The same action
works in automations:

```yaml
action: email.send
data:
  subject: Garage
  message: The garage door is still open.
  to:
    - me@example.com
```

Only `message` is required (plain text, up to 64 KiB). `subject` (up to 200 characters)
defaults to "Runewatt notification", and `to` (up to 10 addresses) to the default
recipients. Success returns `{"accepted":true,"recipients":n}` once the server accepts the
message for every recipient; if it refuses any recipient, no one gets it. This does not
prove the mail arrived.

Runewatt, not the plugin, talks to the mail server and writes the message: addresses must
be plain `name@example.com`, line breaks are refused in the subject and sender name, and the
body is sent as plain text. The password is sent only over an encrypted connection and is
never logged or shown, and errors never repeat the server's text. Each plugin sends at most
60 emails an hour, one at a time. There are no attachments, HTML or automatic retries.

Protocol: SMTP submission ([RFC 6409](https://www.rfc-editor.org/rfc/rfc6409)) with
STARTTLS ([RFC 3207](https://www.rfc-editor.org/rfc/rfc3207)) or implicit TLS
([RFC 8314](https://www.rfc-editor.org/rfc/rfc8314)). Tested against scripted mail servers;
live providers remain unverified.
