# Running Runewatt in Docker

The image holds the Runewatt server, web UI, first-party plugin catalog, and offline Pocket TTS,
for `amd64` and `arm64`. The arm64 build runs
on a 64-bit Raspberry Pi OS (Pi 4 or 5). Run it with Docker Compose: save this as
`compose.yaml` in a folder of its own.

After signing in, open **Plugins → Browse**, choose an integration, review its permissions,
and install it. The bundled catalog works offline; it does not need a catalog URL or a GitHub
account. Nothing is installed automatically. Existing deployments get the catalog when the
container image is upgraded; keep the existing `/config` volume. Packages live read-only in
`/usr/share/runewatt/plugins`; installed plugins and their configuration remain in `/config/plugins`.
The signed online catalog refreshes automatically for newer published plugin versions.
Settings › Voice includes local spoken answers; see [voice.md](voice.md#bundled-speech) for
voices, licensing and the optional noncommercial build flag.

```yaml
# compose.yaml
services:
  runewatt:
    image: ghcr.io/runewatt/runewatt:latest
    container_name: runewatt
    restart: unless-stopped
    network_mode: host
    environment:
      - PUID=1000
      - PGID=1000
      - TZ=Europe/Amsterdam
      - RUNEWATT_BIND=0.0.0.0:9288  # the port (host networking ignores ports:)
    volumes:
      - ./config:/config
```

```sh
docker compose up -d
```

Then open `http://<the machine's address>:9288`. On first start Runewatt creates the owner and
prints their access token once:

```sh
docker compose logs runewatt  # "Welcome to Runewatt! Your owner access token ..."
docker compose exec runewatt cat /config/initial_token
```

- **`PUID` and `PGID`**: who the server runs as, 1000 if you leave them out. `id -u` and `id -g`
  tell you your own. The container starts as root only to give `/config` to that user (a folder
  Docker makes for a bind mount belongs to root), then switches to it before doing anything
  else, and never runs as root after that.
- **`TZ`**: the home's time zone on first start, as an IANA name like `America/New_York`. After
  that it's **Settings → Home → Time zone**.
- **`RUNEWATT_BIND`**: the address and port Runewatt listens on (below). With host networking
  Docker ignores `ports:`, so this is where the port goes.
- **`./config`**: everything Runewatt keeps (below). A named volume works too.

The sections below add to `compose.yaml`; run `docker compose up -d` again after changing it.

The unfinished-setup page asks for that token, then takes you through choosing a username and
password. **First steps** guides you through the rest of your home. Everything else is set in
the web UI under **Settings**, and saved in `/config`.

## Tags

| Tag | What it is |
|---|---|
| `latest` | The newest release |
| `0.4`, `0.4.0` | A release line, or one exact release |
| `edge` | The newest build of `main`. It may be broken |
| `sha-1a2b3c4` | One commit of `main` |

The image is built by `.github/workflows/docker.yml`. Every build starts the image and checks it
before anything is pushed. Releases come from the version number in `Cargo.toml`
(docs/releasing.md). Each release also attaches the server and web UI as tarballs for amd64 and
arm64, for running without Docker.

## Networking

**Use host networking** (`network_mode: host`, as above). Integrations find devices on
the home network by multicast (mDNS: HomeKit, ESPHome, Hue and others), the HomeKit bridge
announces itself the same way, and camera video in the browser uses WebRTC over UDP. None of these
cross Docker's default bridge network.

If you have to use bridge networking, publish the port and tell Runewatt its address on the home
network. Device discovery won't work:

```yaml
services:
  runewatt:
    # in place of network_mode: host
    ports:
      - "9288:9288"
    command: ["--lan-advertise-ip", "192.168.1.20"]
```

To keep Runewatt itself off your network entirely, run the LAN agent beside it: a second
container from the same image that reaches your devices for it, within limits you set
(docs/lan-deployment.md, option C).

### Bluetooth

Plugins that use Bluetooth (`runewatt:ble`) reach the adapter through BlueZ on the host, over
the system D-Bus. Run `bluetoothd` on the host as usual and give the container the bus:

```yaml
    volumes:
      - ./config:/config
      - /run/dbus:/run/dbus:ro
```

Without it, Bluetooth plugins load but hear nothing and say Bluetooth is unavailable. Not yet tried with a real adapter.

### MQTT

Runewatt has its own MQTT broker on port 1883 (docs/mqtt-broker.md). With host networking
devices reach it at the machine's address; with bridge networking add `"1883:1883"` to `ports`.

### Zigbee and Z-Wave sticks

Give the container the host's `/dev` read-only and permission for USB serial devices, and
Runewatt finds every stick itself (docs/radios.md):

```yaml
    volumes:
      - /dev:/host/dev:ro
    device_cgroup_rules:
      - "c 166:* rmw"
      - "c 188:* rmw"
```

**Settings › Radios** shows what it found, and what to add if it can't open a stick.

### Serial ports

Plugins that use serial ports (`runewatt:serial`) need the device in the container. List one
port under `devices`, best by its stable `/dev/serial/by-id` name, which stays the same
whichever USB socket the adapter is in:

```yaml
    devices:
      - /dev/serial/by-id/usb-FTDI_FT232R_USB_UART_A10K1234-if00-port0:/dev/ttyUSB0
```

(`/dev/ttyUSB0` works too, but the number can change after a reboot.) Or mount the host's `/dev` at `/host/dev` with the `device_cgroup_rules`
above: Runewatt looks for ports there as well, and plugins see every USB serial port they're
granted, including ones plugged in later. The image's user is in the `dialout` group, which
owns serial ports on most distributions. The image needs nothing extra to build or run serial
support: the host finds ports and their USB ids in sysfs, without libudev. Not yet tried with
a real adapter.

**The port** is 9288 (WATT on a phone keypad), so Runewatt runs beside Home Assistant (8123)
on the same machine, as bridge mode (docs/ha-bridge.md) often wants. To use another, change
`RUNEWATT_BIND`:

```yaml
    environment:
      - RUNEWATT_BIND=0.0.0.0:9300
```

Before v0.3.40 the port was 8123. A container that published `8123:8123` needs `9288:9288`
now, or `8123:9288` to keep the old address.

Inside the container Runewatt listens on every address (`0.0.0.0:9288`). With host networking that
means every address of the machine. Put it behind a reverse proxy for access from outside your
home (docs/lan-deployment.md); `tailscale serve` is the easiest, with https included
(docs/tailscale.md, which also covers tsdproxy; docs/remote-access.md also covers Cloudflare
Tunnel and Pangolin).

## The config folder

`/config` holds everything: the registries, settings, tokens (as digests), dashboards,
automations, history, installed plugins and their data. Back it up by copying it while Runewatt is
stopped.

Its files belong to `PUID`:`PGID`; the server makes them so each time it starts, so a folder
copied in as root, or restored from a backup, just works. On a network share that maps root to
nobody (NFS with `root_squash`), the container can't change owners: set `PUID` and `PGID` to the
share's owner instead.

Files and folders the server makes there are that user's alone (mode 0600 and 0700), so other
accounts on the host can't read the databases or Zigbee2MQTT's network key. Files from older
versions keep the mode they have; `chmod -R go= config` on the host makes them private too.

Compose's `user: "1000:1000"` also works: the server then starts as that user and changes
nothing, so the folder must already be theirs.

`docker compose exec runewatt runewatt-server …` switches to `PUID`:`PGID` the same way, so it
never leaves files that root owns.

## Updating

```sh
docker compose pull && docker compose up -d
```

The config folder is kept.

Or let Runewatt update itself: **Settings › Server › Updates**, nightly at an hour you pick, or
**Update now** there (and on About) whenever a newer release is out. It downloads each new
release's server, web app and bundled plugins into `updates/` in the config folder, checks them
against the signed catalog, and restarts into them. The image's server starts first and runs the
newer one in its place, as `PUID`, never as root. A release that doesn't stay up for two minutes
in three starts is set aside and the image's version runs again; turning the setting off does
the same at the next start, except for a release you installed with Update now. A newer image
always wins over an older download. The audit log notes each download, start and setback.
Runewatt checks the catalog once a day; **Check now** on the same page checks right away, and
updates official plugins too.

**Settings › Health › Restart Runewatt** restarts the server the same way, in place: the
container keeps running throughout, so it works with any `restart:` policy, and
`docker compose restart runewatt` does the same from the host.

## Command line

`command` in `compose.yaml` passes arguments to `runewatt-server`. While it runs, use
`docker compose exec`:

```sh
docker compose exec runewatt runewatt-server token list
docker compose exec runewatt runewatt-server token create --name "Wall tablet" --scope "states:read:*"
```

Command-line flags are only starting values. A value saved in Settings wins over its flag.
The exceptions are the config folder, the address (`RUNEWATT_BIND`) and the web folder, which the
image sets. The image starts without the demo house. **Settings → Server → Demo house** turns it
on.

## Plugins

Open **Plugins › Browse** for bundled integrations and the signed updating online catalog.
For other publishers, **Plugins › Browse › Sources** accepts a plugin's repository and
checks where its latest release was built
([plugins.md](plugins.md#install-from-github)).

A package you have as a file installs from the command line. Put it in the config folder, trust
its publisher's key, then install it:

```sh
docker compose cp acme.pub.json runewatt:/config/
docker compose cp thermo.rwp runewatt:/config/
docker compose exec runewatt runewatt-server trust add /config/acme.pub.json
docker compose exec runewatt runewatt-server plugin install /config/thermo.rwp
docker compose restart runewatt
```

It starts with no capabilities. Approve the ones it asks for on the **Plugins** page, or add
`--grant <capability>` (or `--grant-all`) to the install command.

**Separate plugin process** (Settings › Plugins, experimental) works in the container too. The
Plugins page shows how much of the lockdown it got: older Docker versions' seccomp profile
blocks Landlock, and the memory cap needs a writable cgroup, which Docker doesn't give a
container by default ([process-isolation.md](process-isolation.md)).

## Building it yourself

```sh
docker build -t runewatt .
# both architectures, from an x86 machine (arm64 is cross-compiled, not emulated)
docker buildx build --platform linux/amd64,linux/arm64 -t runewatt .
```

The Rust version is a build argument (`--build-arg RUST_VERSION=1.100`) and needs to be at least
the workspace's `rust-version`.

## Checking where an image came from

Each pushed image has an SBOM and build provenance from BuildKit:

```sh
docker buildx imagetools inspect ghcr.io/runewatt/runewatt:latest --format '{{ json .Provenance }}'
```

When the repository is public, the workflow also signs a provenance attestation with GitHub's
Sigstore identity:

```sh
gh attestation verify oci://ghcr.io/runewatt/runewatt:latest -R Runewatt/Runewatt
```
