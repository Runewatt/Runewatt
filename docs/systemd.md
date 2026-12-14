# Running Runewatt as a systemd service

For a Linux machine without Docker (a Raspberry Pi, a small server). Each release's tarball
holds the server, web UI, first-party plugin catalog, offline Pocket TTS, and `runewatt.service`, a unit that runs Runewatt as its own
user and locks it down. It needs glibc 2.36 or later: Debian 12, Raspberry Pi OS bookworm,
Ubuntu 23.04 or newer.

Keep the archive's `plugins/` directory beside `runewatt-server`. It is discovered automatically,
including on upgrades. Open **Plugins → Browse** to review permissions and install an integration
from the offline catalog. If the directory is moved, set `RUNEWATT_BUNDLED_PLUGINS` to its path.
Keep `tts/` beside the executable too: Settings › Voice discovers it automatically. Its
helper uses systemd's private temporary directory for each answer. See [voice.md](voice.md#bundled-speech) for voices and licenses.

## Install

```sh
sudo useradd --system --home-dir /var/lib/runewatt --shell /usr/sbin/nologin runewatt
sudo mkdir -p /opt/runewatt
sudo tar -xzf runewatt-*-linux-*.tar.gz -C /opt/runewatt --strip-components=1
sudo cp /opt/runewatt/runewatt.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now runewatt
```

On first start Runewatt creates the owner and prints their access token once:

```sh
sudo journalctl -u runewatt      # "Welcome to Runewatt! Your owner access token ..."
sudo cat /var/lib/runewatt/initial_token
```

Open `http://<the machine's address>:9288`, paste the owner token, and finish choosing your
username and password. **First steps** guides you through the rest of your home. Everything
else is set in the web UI under **Settings**, and saved in `/var/lib/runewatt`.

## Upgrade

Unpack the new tarball over `/opt/runewatt` and restart:

```sh
sudo tar -xzf runewatt-*-linux-*.tar.gz -C /opt/runewatt --strip-components=1
sudo cp /opt/runewatt/runewatt.service /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl restart runewatt
```

Or turn on **Settings › Server › Updates**: Runewatt downloads new releases into its state folder
and restarts into them, as [the Docker guide](docker.md#updating) describes. The unit file isn't
updated that way; reinstall it from a new tarball when a release's notes say it changed.

**Settings › Health › Restart Runewatt** restarts the server in place, keeping its process id,
so systemd sees it running throughout (`systemctl restart runewatt` does a full restart).

## Changing the unit

Use a drop-in, so an upgrade can replace the unit without losing your changes:

```sh
sudo systemctl edit runewatt
```

```ini
[Service]
# Only this machine (behind a reverse proxy, say):
Environment=RUNEWATT_BIND=127.0.0.1:9288
```

## Command-line tools

Run them as the service's user, with its config folder:

```sh
sudo -u runewatt RUNEWATT_CONFIG_DIR=/var/lib/runewatt /opt/runewatt/runewatt-server token list
```

The tools and the running server share the folder. A token revoked here stops working in the
server right away.

## What the lockdown does

The server gets the network and its own config folder, and nothing else:

| Setting | Effect |
|---|---|
| `User=runewatt`, `CapabilityBoundingSet=`, `NoNewPrivileges=yes` | No root, no capabilities, no way to gain either |
| `ProtectSystem=strict`, `ProtectHome=yes`, `StateDirectory=runewatt` | The whole file system is read-only, `/home` is hidden, and `/var/lib/runewatt` (mode 0700) is the only place it can write |
| `PrivateTmp=yes`, `PrivateDevices=yes`, `PrivateUsers=yes` | Its own `/tmp`, no device nodes, no other users visible |
| `ProtectProc=invisible`, `ProcSubset=pid` | Other processes are invisible |
| `ProtectKernel*`, `ProtectClock`, `ProtectHostname`, `ProtectControlGroups` | Can't change the kernel, the clock, the host name or cgroups |
| `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK` | IP networking, local sockets, and reading the network interfaces. No raw sockets, no Bluetooth |
| `SystemCallFilter=@system-service @sandbox`, minus `@privileged @resources` | Only the system calls an ordinary service needs, plus the ones the separate plugin process uses to lock itself down |
| `RestrictNamespaces`, `RestrictRealtime`, `RestrictSUIDSGID`, `LockPersonality` | No containers of its own, no realtime scheduling, no setuid files |

Zigbee and Z-Wave USB sticks need device nodes, so `PrivateDevices=yes` keeps them out. The
drop-in in docs/radios.md lets Runewatt open USB serial devices and nothing else.

It doesn't set `MemoryDenyWriteExecute`: plugins are compiled to native code when they load,
which needs memory that becomes executable. With `--plugin-engine pulley` (an interpreter that
generates no native code; docs/security.md) you can add `MemoryDenyWriteExecute=yes` in a
drop-in.

`sudo systemd-analyze security runewatt` lists every setting and scores the result: 1.1 on a
scale where 0 is the most locked down and 10 the least ("OK").

This guards the machine against the server process. Plugins also run inside their own
WebAssembly sandbox, which allows only what you approved at install (docs/security.md).

`.github/workflows/systemd.yml` tests the unit on amd64 and arm64 cloud runners. It installs
the unit, loads a plugin (so plugin code is compiled and runs under the lockdown), uses the API,
and checks that the server stops cleanly.

## Separate plugin process

On Linux, Settings › Plugins › Runtime › Separate plugin process (or `--plugin-isolation`, or
`RUNEWATT_PLUGIN_ISOLATION=1`) runs plugins in processes of their own, from the next start:
one for verified and signed plugins, one for community plugins and one for sideloaded ones,
each started when its first plugin loads. It's experimental. Each process locks itself down
before it reads any plugin:

- It can't open files.
- It can't open network connections or start programs. Only the system calls it needs get
  through.
- It can't gain privileges or be inspected.

A plugin that breaks out of its WebAssembly sandbox is still stuck in that process, with only
plugins trusted as much. The Plugins page shows how each process is doing
(docs/process-isolation.md has the details).

They also get a memory cap, 1 GiB for all plugins together, and a cap of 512 threads each, if
systemd hands Runewatt its cgroup.
This drop-in (`sudo systemctl edit runewatt`) does that:

```ini
[Service]
Environment=RUNEWATT_PLUGIN_ISOLATION=1
Delegate=memory pids
# systemd 257 and later: ProtectControlGroups=private instead, which keeps the rest read-only.
ProtectControlGroups=no
```

`RUNEWATT_PLUGIN_WORKER_MEMORY_MB` changes the cap. Without the drop-in, the plugin process
still runs, but without a cap, and the Plugins page says why. `.github/workflows/systemd.yml`
tests the drop-in on amd64 and arm64.
