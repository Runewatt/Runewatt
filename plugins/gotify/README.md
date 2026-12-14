# Gotify

Send notifications through your own Gotify server.

Install **Gotify** from Plugins. In Gotify, open **Apps**, create an application for
Runewatt and copy its token (application tokens start with `A`; a client token won't
work). Enter **Server URL**, such as `https://gotify.example.com`, including its port
or base path if needed, and paste the token into **Application token**. For a server on
your LAN, enable **Server is on my local network** and its local-network permission.
Internet servers need the internet permission and HTTPS; local servers can use HTTP or
HTTPS with a trusted certificate.

**Test connection** checks the server's public health endpoint (server and database
both green). It does not send the token, so it can't tell whether the token works.
**Send test notification** sends one message saying "Runewatt test notification."
Open **Plugin pages → Gotify notifications** to send your own text. The same action
works in automations:

```yaml
action: gotify.send
data:
  title: Garage
  message: The garage door is still open.
  priority: 8
```

Only `message` is required. Messages are limited to 4096 UTF-8 bytes and titles to 200
characters. `priority` is 0–10; leave it out to use the application's default priority
on the server. Server URLs and tokens belong in settings, not action data.

The token is sent in the `X-Gotify-Key` header, never in the URL. Success returns
`{"accepted":true}` once the server answers with the stored message's id. This does not
prove a client received it. Rejections and unconfirmed delivery fail the action with a
short reason; the server's own error text, the token and the message are never echoed.
There are no automatic retries or redirects, no extras (Markdown, click links) and no
images.

Protocol: [Gotify push messages](https://gotify.net/docs/pushmsg) and the
[REST API](https://gotify.net/api-docs). Tested against fake HTTP services; a live server
remains unverified.
