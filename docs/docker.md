# Running Runewatt in Docker

The image holds the Runewatt server and its web UI, for `amd64` and `arm64`. The arm64 build runs
on a 64-bit Raspberry Pi OS (Pi 4 or 5).

```sh
docker run -d --name runewatt --restart unless-stopped \
  --network host \
  -v runewatt-config:/config \
  ghcr.io/runewatt/runewatt:latest
```

Then open `http://<the machine's address>:9288`. On first start Runewatt creates the owner and
prints their access token once:

```sh
docker logs runewatt          # "Welcome to Runewatt! Your owner access token ..."
docker exec runewatt cat /config/initial_token
```

On the sign-in page, choose **Use an access token instead** and paste it in. Everything else is set in the web UI under **Settings**, and saved
in `/config`.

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

## Docker Compose

```yaml
services:
  runewatt:
    image: ghcr.io/runewatt/runewatt:latest
    container_name: runewatt
    restart: unless-stopped
    network_mode: host
    volumes:
      - runewatt-config:/config

volumes:
  runewatt-config:
```

## Networking

**Use host networking** (`--network host`, `network_mode: host`). Integrations find devices on
the home network by multicast (mDNS: HomeKit, ESPHome, Hue and others), the HomeKit bridge
announces itself the same way, and camera video in the browser uses WebRTC over UDP. None of these
cross Docker's default bridge network.

If you have to use bridge networking, publish the port and tell Runewatt its address on the home
network. Device discovery won't work:

```sh
docker run -d --name runewatt -p 9288:9288 -v runewatt-config:/config \
  ghcr.io/runewatt/runewatt:latest --lan-advertise-ip 192.168.1.20
```

### Bluetooth

Plugins that use Bluetooth (`runewatt:ble`) reach the adapter through BlueZ on the host, over
the system D-Bus. Run `bluetoothd` on the host as usual and give the container the bus:

```sh
docker run -d --name runewatt --network host -v /run/dbus:/run/dbus:ro \
  -v runewatt-config:/config ghcr.io/runewatt/runewatt:latest
```

In Compose, add `- /run/dbus:/run/dbus:ro` to `volumes`. Without it, Bluetooth plugins load but
hear nothing and say Bluetooth is unavailable. Not yet tried with a real adapter.

### MQTT

Runewatt has its own MQTT broker on port 1883 (docs/mqtt-broker.md). With host networking
devices reach it at the machine's address; with bridge networking add `-p 1883:1883`.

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

Plugins that use serial ports (`runewatt:serial`) need the device in the container. Pass one
port with `--device`, best by its stable `/dev/serial/by-id` name, which stays the same
whichever USB socket the adapter is in:

```sh
docker run -d --name runewatt --network host   --device /dev/serial/by-id/usb-FTDI_FT232R_USB_UART_A10K1234-if00-port0:/dev/ttyUSB0   -v runewatt-config:/config ghcr.io/runewatt/runewatt:latest
```

(`--device /dev/ttyUSB0` works too, but the number can change after a reboot.) In Compose, list
it under `devices:`. Or mount the host's `/dev` at `/host/dev` with the `device_cgroup_rules`
above: Runewatt looks for ports there as well, and plugins see every USB serial port they're
granted, including ones plugged in later. The image's user is in the `dialout` group, which
owns serial ports on most distributions. The image needs nothing extra to build or run serial
support: the host finds ports and their USB ids in sysfs, without libudev. Not yet tried with
a real adapter.

**The port** is 9288 (WATT on a phone keypad), so Runewatt runs beside Home Assistant (8123)
on the same machine, as bridge mode (docs/ha-bridge.md) often wants. To use another, set
`RUNEWATT_BIND`:

```sh
docker run -d --name runewatt --network host -e RUNEWATT_BIND=0.0.0.0:9300 \
  -v runewatt-config:/config ghcr.io/runewatt/runewatt:latest
```

Before v0.3.40 the port was 8123. A container started with `-p 8123:8123` needs `-p 9288:9288`
now, or `-p 8123:9288` to keep the old address.

Inside the container Runewatt listens on every address (`0.0.0.0:9288`). With host networking that
means every address of the machine. Put it behind a reverse proxy for access from outside your
home (docs/lan-deployment.md); `tailscale serve` is the easiest, with https included
(docs/tailscale.md; docs/remote-access.md also covers Cloudflare Tunnel and Pangolin).

## The config folder

`/config` holds everything: the registries, settings, tokens (as digests), dashboards,
automations, history, installed plugins and their data. Back it up by copying it while Runewatt is
stopped.

The server runs as user and group `1000`, not root. A named volume (as above) gets the right owner
by itself. To keep the folder in a directory on the host instead, create it first and run as
its owner:

```sh
mkdir -p ~/runewatt-config
docker run -d --name runewatt --network host --user "$(id -u):$(id -g)" \
  -v ~/runewatt-config:/config ghcr.io/runewatt/runewatt:latest
```

## Updating

```sh
docker pull ghcr.io/runewatt/runewatt:latest
docker rm -f runewatt
# then the same `docker run` as before
```

With Compose, run `docker compose pull && docker compose up -d`. The config folder is kept.

## Command line

Arguments after the image name go to `runewatt-server`. While it runs, use `docker exec`:

```sh
docker exec runewatt runewatt-server token list
docker exec runewatt runewatt-server token create --name "Wall tablet" --scope "states:read:*"
```

Command-line flags are only starting values. A value saved in Settings wins over its flag.
The exceptions are the config folder, the address (`RUNEWATT_BIND`) and the web folder, which the
image sets. The image starts without the demo house. **Settings → Server → Demo house** turns it
on.

## Plugins

The image doesn't include any plugins yet, and there's no public plugin catalog to browse. Until
there is, install a package from a file. Put it in the config folder, trust its publisher's key,
then install it:

```sh
docker cp acme.pub.json runewatt:/config/
docker cp thermo.rwp runewatt:/config/
docker exec runewatt runewatt-server trust add /config/acme.pub.json
docker exec runewatt runewatt-server plugin install /config/thermo.rwp
docker restart runewatt
```

It starts with no capabilities. Approve the ones it asks for on the **Plugins** page, or add
`--grant <capability>` (or `--grant-all`) to the install command.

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
