# Reaching your home over https

Runewatt runs on your own hardware and speaks plain http. That's fine on the computer it runs
on, but phones and laptops need an **https address** for the things that make Runewatt feel like
an app:

- **Passkeys**: signing in with your fingerprint or face (docs/accounts.md#passkeys).
- **Installing** Runewatt on your home screen, and **notifications** (docs/notifications.md).
- Browsers keeping you signed in.

An https address needs a real name and a certificate. You don't have to run either yourself:
pick one of the three ways below. All three open no ports on your router.

| | Who can reach it | What you need | Costs |
|---|---|---|---|
| **[Tailscale](#tailscale)** (recommended) | Only your own devices | The Tailscale app on each phone and laptop | Free for a home |
| **[Cloudflare Tunnel](#cloudflare-tunnel)** | Anyone with the address (sign-in still needed) | A domain name on Cloudflare | Free, plus the domain |
| **[Pangolin](#pangolin)** (open source) | Anyone with the address (sign-in still needed) | A small server with a public address, and a domain name | A few dollars a month |

**Not sure? Use Tailscale.** Nobody outside your own devices can even see that Runewatt exists,
which is the safest place for a home to be. The other two put your sign-in page on the internet:
Runewatt bans an address after too many wrong passwords and passkeys can't be phished, but a
page nobody can reach is better still. Choose them when you need to open Runewatt on devices
where you can't install Tailscale.

Whichever you pick, finish in **Settings › Home › Addresses**: set **External address** to your
new https address, and add the tunnel's address to **Trusted proxies** (each section says which).
If you forget, Runewatt notices: once a request from this machine or your network says it was
forwarded for someone else, **Trusted proxies** shows which address to add, and the log says so.
Then open the https address on each device and add a passkey in **Settings › Accounts**.

## Tailscale

[Tailscale](https://tailscale.com) is a private network between your own devices. Its
`tailscale serve` gives Runewatt an address like `https://homeserver.tail1234.ts.net` with a real
certificate that Tailscale renews. The full steps, including Docker, are in
**[docs/tailscale.md](tailscale.md)**; in short:

1. Install Tailscale on the machine Runewatt runs on and on your phones and laptops.
2. In the Tailscale admin console, under **DNS**, turn on **MagicDNS** and **HTTPS Certificates**.
3. On the Runewatt machine: `sudo tailscale serve --bg 9288`.
4. Trusted proxies: `127.0.0.1` and `::1`.

Already running [tsdproxy](https://github.com/almeidapaulopt/tsdproxy)? Runewatt can keep host
networking and still get its own tailnet name:
[docs/tailscale.md](tailscale.md#with-tsdproxy).

## Cloudflare Tunnel

[Cloudflare Tunnel](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/)
runs a small program, `cloudflared`, next to Runewatt. It connects out to Cloudflare, and
Cloudflare answers `https://home.example.com` for you with its own certificate.

1. Put a domain name on Cloudflare (a free account is enough).
2. In the Cloudflare dashboard, under **Zero Trust › Networks › Tunnels**, create a tunnel and run
   the install command it shows on the machine Runewatt runs on.
3. Add a **public hostname**, such as `home.example.com`, with the service
   `http://localhost:9288`. WebSockets, which Runewatt's app uses, work without any extra setting.
4. Trusted proxies: `127.0.0.1` and `::1` (where `cloudflared` reaches Runewatt from). If
   `cloudflared` runs in Docker on a bridge network, use `172.16.0.0/12` instead.

Good to know:

- Cloudflare unlocks the https at its end and locks it again on the way to you, so your home's
  traffic passes through Cloudflare readable. With Tailscale or Pangolin it doesn't.
- **Cloudflare Access** can ask for a Cloudflare sign-in before anyone reaches Runewatt. That's a
  good extra wall for the browser, but apps that sign in with an access token (Home Assistant's
  mobile apps, scripts, MCP clients) can't get through it unless you give them an Access service
  token or leave `/api` open.

## Pangolin

[Pangolin](https://github.com/fosrl/pangolin) is an open-source take on the same idea that you
run yourself: a small cloud server with a public address answers `https://home.example.com`
(with a free Let's Encrypt certificate) and passes requests down an encrypted WireGuard tunnel
to its connector, `newt`, at home. Nothing passes through anyone else's servers.

1. Rent a small server with a public address (the cheapest tier is plenty) and point a domain
   name, such as `home.example.com`, at it.
2. Install Pangolin on it, following its documentation.
3. In Pangolin, add a site and run the `newt` command it gives you on the machine Runewatt runs
   on (or next to it in Docker).
4. Add a resource for `home.example.com` that points at `http://localhost:9288` (or at the
   Runewatt machine's address on your network, if `newt` runs elsewhere).
5. Trusted proxies: the address `newt` reaches Runewatt from: `127.0.0.1` and `::1` on the same
   machine, `172.16.0.0/12` from Docker's bridge, or the other machine's address.

Pangolin can also ask for its own sign-in in front of Runewatt, with the same catch as
Cloudflare Access for apps that use access tokens.

## Tesla needs a public address

The [Tesla](../plugins/tesla/README.md) integration is the one place where something other
than your own devices has to reach Runewatt: Tesla fetches the integration's public key from
`https://<your host name>/.well-known/appspecific/com.tesla.3p.public-key.pem` to check that
the domain is yours. Runewatt answers that one address without a sign-in while the Tesla
plugin runs. It holds only the public key. Use Cloudflare Tunnel, Pangolin or your own
reverse proxy for it; a Tailscale address is private, so Tesla can't reach it.

## Checking it

Open the https address, then **Settings › This device**: it offers **Install Runewatt** and
**Turn on notifications** instead of saying the page isn't secure. The activity log should show
each person's own address, not the tunnel's; if every request seems to come from one address,
that address belongs in Trusted proxies.

Other reverse proxies (Caddy, nginx) with your own domain work too: see the end of
[docs/tailscale.md](tailscale.md#other-reverse-proxies).
