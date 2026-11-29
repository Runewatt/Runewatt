# HTTPS with Tailscale

[Tailscale](https://tailscale.com) gives the machine Runewatt runs on a name such as
`https://homeserver.tail1234.ts.net`, with a real certificate, reachable from your phone and
laptop wherever they are. No ports are opened on your router, and nobody outside your tailnet can
reach it.

An https address is what some features need:

- **Passkeys** work only at an https address (docs/accounts.md#passkeys).
- Browsers keep the web app's sign-in, and will let it be installed, only on secure pages.

Tailscale keeps Runewatt to your own devices. To reach it from devices without Tailscale,
[docs/remote-access.md](remote-access.md) compares it with Cloudflare Tunnel and Pangolin.

## Setting it up

1. Install Tailscale on the machine that runs Runewatt, and sign in.
2. In the Tailscale admin console, under **DNS**, turn on **MagicDNS** and **HTTPS
   Certificates**.
3. On that machine, point Tailscale at Runewatt:

   ```sh
   sudo tailscale serve --bg 9288
   ```

   It prints the address, such as `https://homeserver.tail1234.ts.net`. Tailscale gets the
   certificate and renews it; Runewatt itself still speaks plain http on `127.0.0.1:9288`.
4. Open that address, sign in, and in **Settings › Home › Addresses**:
   - set **External address** to it, and
   - set **Trusted proxies** to `127.0.0.1` and `::1` (one per line).
5. Add a passkey in **Settings › Accounts**, on each phone and laptop you use.

**Why trusted proxies.** Through `tailscale serve`, every request reaches Runewatt from
`127.0.0.1`. Without the setting, one person typing a wrong password ten times bans everyone, and
local-only webhooks would answer the whole tailnet. With it, Runewatt takes each visitor's own
address from the `X-Forwarded-For` header the proxy adds, but only for requests that really come
from a proxy you listed.

## In Docker

With host networking (docs/docker.md#networking), step 3 works as it is, on the host.

With bridge networking, publish the port to the host's loopback only, and trust Docker's bridge
gateway instead of `127.0.0.1`, because that's where the proxied requests appear to come from:

```yaml
services:
  runewatt:
    # in place of network_mode: host
    ports:
      - "127.0.0.1:9288:9288"
```

```sh
docker compose up -d
sudo tailscale serve --bg 9288
```

Then set **Trusted proxies** to `172.16.0.0/12` (Docker's usual bridge networks).

## Keeping it to your tailnet

- `tailscale serve` is reachable only by devices on your tailnet. `tailscale funnel` would put
  Runewatt on the public internet: don't use it for your home unless you mean to.
- Runewatt installed without Docker listens on `127.0.0.1:9288` by default, so the plain http
  port isn't on your network at all, and Tailscale is the only way in from other devices. In
  Docker, `-p 127.0.0.1:9288:9288` does the same.
- To stop: `sudo tailscale serve --https=443 off`.

## Other reverse proxies

Caddy, nginx and the rest work the same way: list the proxy's address (or its network) under
**Trusted proxies**, and make sure it sets `X-Forwarded-For` and passes WebSocket upgrades on
`/api/websocket`. Caddy's `reverse_proxy` does both by default. In nginx:

```nginx
location / {
    proxy_pass http://127.0.0.1:9288;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
}
```
