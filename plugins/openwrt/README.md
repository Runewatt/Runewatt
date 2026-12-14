# OpenWrt

Who is home, from the phones on an OpenWrt router's Wi-Fi, without an app on the phones. Each
device you choose gets a `device_tracker` that is `home` while it is associated with the Wi-Fi
and `not_home` once it has been gone for the **Away after** delay (3 minutes by default). Add
the trackers to people in Settings › Accounts › Who's home (see docs/people.md).

## How it reads the router

uhttpd's ubus JSON-RPC endpoint, `POST /ubus`, the way LuCI does, over HTTPS by default:

1. `session login` with the user name and password gives an rpcd session (5 minutes after its
   last use). It is made again when it runs out, or once when a call says access is denied.
2. Stations, from `iwinfo devices`, then `iwinfo info` (only interfaces in `Master` mode count:
   a client or mesh interface lists its peers, not devices at home) and `iwinfo assoclist` for
   each. Where rpcd-mod-iwinfo isn't installed: `network.wireless status` for the access point
   interfaces, then `hostapd.<ifname> get_clients` for each. Stations that haven't finished
   their handshake are left out.
3. Names and addresses from the main router's DHCP leases: `luci-rpc getDHCPLeases`, or
   `file read` of `/tmp/dhcp.leases` where LuCI's RPC isn't installed. Names are optional.

Every **Refresh interval** (30 s) the plugin reads the whole list. A list that can't be read
completely changes nothing: the trackers keep their states for the Away after delay, then turn
unavailable (a person doesn't count those). A refused password stops logins until the settings
change or **Test connection** runs. The password and session ids are never logged or shown.

The first HTTPS connection trusts the router's self-signed certificate and refuses a
different one later (trust on first use). Turn **Use HTTPS** off only for a router without
luci-ssl; the password then crosses the network in the clear.

## Choosing devices

**Tracked devices** takes MAC addresses. While the plugin runs, the setup panel suggests the
devices on the Wi-Fi right now, by name where the DHCP leases have one. **Track new devices**
(off by default) gives every device that joins its own tracker instead, up to 500.

Phones use a private (random) Wi-Fi address per network by default, and may change it. Turn
that off for your home network on each phone you track: iPhone: Settings › Wi-Fi › (i) ›
Private Wi-Fi Address off; Android: Wi-Fi › network › Privacy › Use device MAC.

## Several access points

Enter other OpenWrt access points under **Other access points**, with the same user and
password. A device on any of them is home; its tracker says which one it was on.

## A read-only user

root works. To give the plugin only what it needs, add an rpcd ACL and a login on the router:

`/usr/share/rpcd/acl.d/runewatt.json`:

```json
{
  "runewatt": {
    "description": "Runewatt presence (read only)",
    "read": {
      "ubus": {
        "iwinfo": ["devices", "info", "assoclist"],
        "network.wireless": ["status"],
        "hostapd.*": ["get_clients"],
        "luci-rpc": ["getDHCPLeases"],
        "file": ["read"]
      },
      "file": { "/tmp/dhcp.leases": ["read"] }
    }
  }
}
```

Then, with a password hash from `uhttpd -m 'your password'`, in `/etc/config/rpcd`:

```
config login
	option username 'runewatt'
	option password '$1$...'
	list read 'runewatt'
```

and `/etc/init.d/rpcd restart`. Enter `runewatt` and that password in the plugin's settings.

## Entities

- `sensor.*_connection` (diagnostic): `connected`, `needs_setup` or `unavailable`, with how many
  devices are connected and tracked, which source answered and an `error` when something fails.
- `device_tracker.*` per tracked device, `source_type: router`, with `mac`, `ip`, `host_name`,
  `connection` (SSID and band) and `access_point` (with several).

## Tests

`cd plugins && cargo test -p openwrt -p router-presence --lib --target x86_64-pc-windows-msvc`
(or your native target): ubus answers (login, refused password, access denied, object not
found), iwinfo and hostapd station lists, DHCP leases from LuCI and from dnsmasq's file, and the
consider-home and device-choice rules. The fixtures follow the formats of OpenWrt 23.05's rpcd,
rpcd-mod-iwinfo, hostapd and luci-rpc; the plugin hasn't been tried against a real router yet.
