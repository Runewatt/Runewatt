# Running Runewatt without host networking

Home Assistant is usually run with `network_mode: host` because a few LAN
features don't cross Docker's default bridge NAT:

| Needs | Why bridge breaks it |
|---|---|
| mDNS / SSDP discovery | link-local multicast (224.0.0.251, 239.255.255.250) isn't forwarded off the bridge |
| Wake-on-LAN | broadcast packets don't leave the bridge |
| Inbound device callbacks | Sonos UPnP events, HomeKit notifications etc. must reach the container's port; through NAT the device can't initiate |

Ordinary connections *to* a known LAN IP work fine from a bridge network, so
everything with a configured address (JVC, Caséta, PowerView, Samsung TV,
Hue with an IP set) already works there.

Because Runewatt plugins never open sockets themselves (every LAN operation is
a host call), the LAN-facing part of Runewatt can be moved, narrowed or
isolated without touching any plugin. Three ways to deploy it:

Two settings matter for every topology. Both are in the web app under
**Settings › Local network** (search for "announce" or "extra"); changing one
restarts the running plugins. The flags give their starting values:

| Setting | Flag | Use |
|---|---|---|
| Announce address | `--lan-advertise-ip` | the address plugin mDNS announcements (HomeKit bridge) carry when Runewatt can't see its own LAN address, e.g. on a Docker bridge |
| Extra LAN hosts | `--lan-extra-host` | host names or IPs to treat as LAN although they aren't private addresses (a device behind a tunnel, a routed subnet). Loopback and metadata addresses stay blocked, and Runewatt's own addresses stay reachable only at an address typed into a plugin's config |
| LAN agent | `--lan-agent` | option C only: where the LAN agent listens (a socket path, or `tcp://ip:port`). Plugins then reach the LAN only through it |

## A. Host networking (like Home Assistant)

Simplest; everything works; least isolation. The in-process `runewatt:lan`
rules ([plugins.md](plugins.md#lan-safety)) are the only fence.

## B. One container, two networks (macvlan)

A container can join several networks; it gets one interface per network.
(`network_mode: host` is the exception: it can't be combined with others.)
Put Runewatt on a normal bridge for the UI and on a **macvlan** network that
gives it its own address on your LAN, ideally your IoT VLAN:

```yaml
services:
  runewatt:
    image: ghcr.io/runewatt/runewatt:latest
    networks:
      frontend: {}                       # UI/API, behind your reverse proxy
      iot:
        ipv4_address: 192.168.20.241     # its own IP on the IoT VLAN

networks:
  frontend: {}
  iot:
    driver: macvlan                      # ipvlan (ipvlan_mode: l2) if the host is on Wi-Fi
    driver_opts:
      parent: eth0.20                    # VLAN 20 on the host's eth0 (Docker creates it)
    ipam:
      config:
        - subnet: 192.168.20.0/24
          gateway: 192.168.20.1
          ip_range: 192.168.20.240/28    # .240-.255: exclude from your DHCP pool
```

Runewatt binds discovery, Wake-on-LAN and listeners on all interfaces today; a
setting to pin them to one interface (`eth1` here) is planned. The `frontend`
network carries no LAN devices, so in practice only the macvlan sees them.

Details, gotchas and troubleshooting are in the next section.

## Macvlan in depth

### What it is

A macvlan network gives each container **its own MAC address and IP on a
physical network**. To your router, switch and devices, the container looks
like a separate machine plugged into the LAN. Its traffic skips Docker's
bridge and NAT entirely.

For Runewatt that means:

| Works on macvlan | Why |
|---|---|
| mDNS and SSDP discovery | multicast reaches the container's interface directly |
| Wake-on-LAN | broadcasts go out on the real segment |
| Device callbacks (Sonos events, HomeKit notifications) | devices can open connections *to* the container's IP |
| Per-device firewall rules | the router sees Runewatt as its own client (own MAC/IP, own DHCP reservation and rules) |

Compared with host networking, Runewatt gets exactly one LAN interface you
chose (the IoT VLAN), not every interface, port and loopback service of the host.

### Setting it up

1. **Find the parent interface** on the Docker host: `ip -br link` (often `eth0`,
   `enp3s0` or `eno1`).
2. **Pick addresses outside DHCP.** Docker's IPAM assigns macvlan addresses
   itself and never asks your router's DHCP server. Reserve a block (e.g.
   `.240/28`) in the router's DHCP settings, or pin `ipv4_address`. Overlap
   means two devices with one IP and intermittent failures that are painful to diagnose.
3. **VLANs (recommended).** `parent: eth0.20` makes Docker create the 802.1Q
   sub-interface for VLAN 20 if it doesn't exist (and remove it with the
   network). The switch port to the Docker host must carry VLAN 20 **tagged**.
   On UniFi, that's the port's profile allowing the IoT network as a tagged VLAN.
4. **Create the network** via compose (above) or once by hand:

   ```sh
   docker network create -d macvlan \
     --subnet 192.168.20.0/24 --gateway 192.168.20.1 --ip-range 192.168.20.240/28 \
     -o parent=eth0.20 iot
   ```
5. **Check it:** `docker compose exec runewatt ip -br addr` shows the macvlan address on
   `eth1`. From another device on that VLAN, `ping 192.168.20.241`.

### The host can't reach the container (by design)

The Linux kernel doesn't deliver traffic between a parent interface and its
own macvlan children. So the Docker host itself can't reach
`192.168.20.241`, though every *other* machine on the LAN can. For Runewatt this
is mostly a plus: services on the host can't be reached through that path
either. The UI is reachable through the `frontend` bridge anyway.

If you do need host → container over the LAN address, add a macvlan "shim" on the host:

```sh
ip link add runewatt-shim link eth0.20 type macvlan mode bridge
ip addr add 192.168.20.254/32 dev runewatt-shim
ip link set runewatt-shim up
ip route add 192.168.20.240/28 dev runewatt-shim
```

Make it persistent with systemd-networkd, netplan or `/etc/network/interfaces`.

### When to use ipvlan instead

macvlan puts several MAC addresses on one physical port. Some environments refuse that:

| Situation | Use |
|---|---|
| Docker host on **Wi-Fi** (APs drop frames from MACs that didn't associate) | `ipvlan`, `ipvlan_mode: l2` |
| Switch port security limits MACs per port | `ipvlan` L2, or raise the limit |
| Docker inside **VMware ESXi** | macvlan works if the port group allows promiscuous mode, MAC changes and forged transmits; otherwise ipvlan |
| Docker inside a Proxmox VM on a Linux bridge | macvlan usually just works |
| Docker Desktop (macOS/Windows) | neither reaches the physical LAN; use a Linux VM or host |

ipvlan **L2** shares the host's MAC but gives the container its own IP, and
multicast/broadcast still work. **Don't use ipvlan L3** for Runewatt: L3 mode
has no broadcast or multicast, so discovery and WoL break. With ipvlan your
router sees several IPs behind one MAC, so key DHCP reservations and firewall
rules on IP, not MAC.

### Discovery across VLANs

Multicast stays inside its VLAN. If Runewatt is on the IoT VLAN, it discovers
IoT-VLAN devices, but not a Sonos or Hue you left on the main network (and your
phone on the main network won't see Runewatt's own mDNS announcement).
Options, best first:

1. Move the devices Runewatt controls onto the IoT VLAN.
2. Turn on an mDNS reflector between the VLANs on your router. UniFi has a
   Multicast DNS option in its network settings; OPNsense/pfSense use the
   Avahi or mDNS-repeater package. SSDP (Sonos) needs a UPnP/SSDP relay, or
   configure the players' IPs in the plugin.
3. Configure IPs explicitly. Every Runewatt plugin accepts a host in its config,
   which works across VLANs given a firewall rule allowing it.

Also check **IGMP snooping** on managed switches: if it's on without an IGMP
querier on that VLAN, multicast may be silently dropped after a few minutes.
Enable a querier (often on the router/gateway) or turn snooping off for the IoT VLAN.

### Security notes

- The container is now **a device on that LAN segment**, as reachable as any
  other. Firewall the IoT VLAN at the router: allow IoT → Runewatt only for the
  callback ports you use, and Runewatt → IoT for device ports.
- Runewatt's in-process `runewatt:lan` rules still apply on top: per-plugin
  grants, no router except typed addresses, rate limits, pinning.
- For the strongest setup, give the macvlan only to the LAN-agent sidecar
  (option C). The core with the plugins then has no LAN interface at all.

### Troubleshooting

| Symptom | Check |
|---|---|
| Container has no LAN connectivity | wrong `parent`; switch port doesn't carry the VLAN tagged; on Wi-Fi switch to ipvlan |
| Works, then randomly stops | IP overlaps the DHCP pool; another device took the address |
| Discovery finds nothing | device on another VLAN (reflector), IGMP snooping without querier, or the device answers on another interface |
| Host can't open Runewatt's LAN IP | expected; use the bridge network or add the shim |
| See what arrives | `tcpdump -ni eth0.20 port 5353 or port 1900` on the host; `avahi-browse -art` from a machine on the VLAN |

## C. Core isolated, LAN agent sidecar (most isolated)

Split the network edge out of the process that runs plugin code:

```
   UI / API                                   your LAN (IoT VLAN)
      │                                               │
┌─────▼──────────────┐  unix socket   ┌───────────────▼──────────┐
│ runewatt (core)      │ ─────────────► │ runewatt-lan-agent         │
│ wasm plugins       │  fixed request │ host network or macvlan  │
│ network: internal  │  types only    │ no plugin code           │
│ (no route out)     │ ◄───────────── │ mDNS/SSDP/WoL/callbacks  │
└────────────────────┘                └──────────────────────────┘
```

The agent ships in the Runewatt image (`runewatt-lan-agent`), so both services use the
same image:

```yaml
services:
  runewatt:
    image: ghcr.io/runewatt/runewatt:latest
    command: ["--lan-agent", "/run/runewatt-agent/agent.sock"]   # or set it in Settings ›
    networks: [frontend, sealed]                                 #   Local network › LAN agent
    ports: ["9288:9288"]
    volumes:
      - ./config:/config
      - agent-sock:/run/runewatt-agent
  lan-agent:
    image: ghcr.io/runewatt/runewatt:latest
    entrypoint: ["runewatt-lan-agent", "--config", "/etc/runewatt/lan-agent.toml",
                 "--socket", "/run/runewatt-agent/agent.sock"]
    user: "1000:1000"                    # the same user as Runewatt's PUID, to share the socket
    init: true
    network_mode: host                   # or the macvlan from B (best: only the agent gets it)
    volumes:
      - agent-sock:/run/runewatt-agent
      - ./lan-agent.toml:/etc/runewatt/lan-agent.toml:ro
    read_only: true
    cap_drop: [ALL]
    restart: unless-stopped

networks:
  frontend: {}
  sealed:
    internal: true                       # no route to the LAN or internet
volumes:
  agent-sock: {}
```

To check that Runewatt can reach the agent:
`docker compose exec runewatt runewatt-lan-agent --ping /run/runewatt-agent/agent.sock`.
The agent logs each request it refuses (`docker compose logs lan-agent`).

### "Allow specific requests": the agent's API

The agent isn't a general proxy. It accepts only these request types (the
`runewatt:lan` operations), each tagged with the calling plugin's id:

| Request | Notes |
|---|---|
| `resolve(name)` | answers are checked against the rules below |
| `http(plugin, request, tls)` | LAN HTTP(S); internet HTTPS only for hosts in the plugin's `network.allow` |
| `tcp.open(plugin, ip, port)` / `write` / `read` / `close` | raw bytes only. TLS runs in the core, so client keys never leave it and the agent only sees ciphertext |
| `mdns.browse(type)`, `ssdp.search(st)` | answers filtered to LAN addresses of that type |
| `wol(mac)` | magic packet to one MAC |
| `listen(plugin, name)` / `accept` | binds a LAN port for a plugin's `lan:listen` grant (the HomeKit bridge), refusing non-LAN clients; accepted connections are relayed to the core like `tcp.open` ones |
| `advertise(record)` | publishes a plugin's mDNS record on the LAN with the agent's own address (the core can't, from its isolated network) |

It enforces its own ceiling independently of the core:

```toml
# lan-agent.toml: written by you, read-only to both containers
allowed_subnets = ["192.168.20.0/24"]       # the IoT VLAN, nothing else
allowed_ports   = [80, 443, 1400, 8001, 8002, 8081, 8083, 20554]
internet_hosts  = ["*.iaqualink.net", "prod.zodiac-io.com", "auth.ecobee.com", "api.ecobee.com"]
deny            = ["192.168.20.1"]          # router admin, unless you need UniFi
listen_ports    = [21070]                   # the HomeKit bridge's (empty: any from 1024 up)
udp_ports       = [6666, 6667]              # UDP ports plugins may bind (empty: any from 1024 up;
                                            #   a port the system picks is always fine)
advertise_ip    = "192.168.20.2"            # what announcements carry, if the agent's machine
                                            #   has several addresses (empty: its main one)
rate.connects_per_minute = 120
```

Two fences, then. The core checks each plugin's grants (`lan:tcp:{config.host}:8081`,
pins, per-plugin rate limits). The agent checks the global ceiling and the
hard rules (no loopback, metadata, its own host, non-LAN targets). A
compromised core, or a sandbox escape, still can't reach your NAS on SMB,
your router admin page, or anything outside the IoT VLAN, because the only
door is the agent and it only knows the request types above.

### Listening and announcing (HomeKit bridge) in each topology

- **A. Host networking:** the host binds the plugin's port on the LAN and
  announces its LAN address. Nothing to configure.
- **B. macvlan:** the container has its own LAN address; bind and announce on
  it (the host picks the macvlan interface's address).
- **Plain bridge network:** publish the listener port (`-p 21070:21070`) and
  set **Settings › Local network › Announce address** to the Docker host's LAN IP
  (`--lan-advertise-ip` for its starting value; for the harness,
  `runewatt-harness settings set advertise_ip <ip>`), plus an mDNS reflector on the host
  (avahi-daemon in reflector mode) so the announcement reaches the LAN. This is
  the same recipe Home Assistant users need for its HomeKit Bridge
  (`advertise_ip` + a reflector); in Runewatt the address lives in one host
  setting instead of each integration.
- **C. LAN agent:** the agent binds and announces on the LAN side and relays
  connections to the core.

### Status

Built in v0.4.43 to v0.4.47:

- **The agent:** `runewatt-lan-agent --config lan-agent.toml --socket <path | tcp://ip:port>`
  (`crates/runewatt-lan/src/bin/`). It enforces the ceiling above: subnets, ports,
  internet hosts on 443 that must resolve (by the agent's own lookup) to the address the
  core asks for, the deny list, connections a minute, and the hard rules. It filters mDNS
  and SSDP answers to allowed LAN addresses and logs each refusal to stderr.
- **The core's side:** `AgentNet` in `crates/runewatt-lan/src/agent.rs`, a `Network`
  backend next to `FakeNet` and `LiveNet`. It covers name lookups, HTTP(S), raw TCP and
  TLS connections, mDNS browsing, SSDP searches, Wake-on-LAN, listening for a plugin
  (`lan:listen`, the HomeKit bridge), mDNS announcements and UDP (`lan:udp`).
- **The protocol:** a new connection per request; one JSON line from the core
  (`{"op": "connect", "plugin": …, "host": …, "ip": …, "port": …, "timeout_ms": …}`, or
  `resolve`, `mdns`, `ssdp`, `wol`, `local_ip`), one JSON line back (`{"ok": …}` or
  `{"err": …}`). After an accepted `connect`, the connection carries the device's bytes
  both ways. TLS runs in the core over it, so keys and plaintext never reach the agent.
  A `listen` keeps its connection as a control line: the agent binds the port on its LAN
  side, turns away clients from outside the allowed subnets, and sends a
  `{"id": …, "peer": …}` line for each one, which the core claims with a `take` request
  (that connection then carries the client's bytes). An `advertise` announces the record
  with the agent's own address for as long as its connection stays open, so a plugin that
  stops, or a core that goes away, withdraws its announcements. A `udp` binds a socket on
  the agent and then carries binary frames each way (sends, broadcasts and multicasts from
  the core, received datagrams from the agent; the layout is in `agent.rs`); datagrams to
  or from addresses outside the ceiling are dropped and logged.
- **The image:** the Runewatt image includes `runewatt-lan-agent`, as in the compose file
  above; `--ping` checks it answers.
- **The setting:** Settings › Local network › LAN agent (`--lan-agent`). Once it's set,
  every plugin's network goes through the agent; an address the agent doesn't answer at
  fails plugin network calls rather than falling back to this machine's network.

Not yet tried against real devices across two containers; the protocol and the ceiling are
covered by tests over loopback, and the image check starts the agent and pings it.

