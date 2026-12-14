# FRITZ!Box

Who is home, from the devices connected to a FRITZ!Box, without an app on the phones. Each
device you choose gets a `device_tracker` that is `home` while the box lists it as active and
`not_home` once it has been gone for the **Away after** delay (3 minutes by default). Add the
trackers to people in Settings › Accounts › Who's home (see docs/people.md).

The plugin also shows the internet connection (online or not, the external IP address and the
line speeds) and, if you turn it on, adds a switch for the guest Wi-Fi.

## On the box

1. Home Network › Network › Network Settings: turn on **Permit access for applications**
   (TR-064).
2. System › FRITZ!Box Users: use a user with the **FRITZ!Box Settings** permission, or add one
   for Runewatt. A box set up with only a password has a user too, named like `fritz1234`;
   it's listed there.

Enter the box's address (`fritz.box` works on most networks), that user name and its password.

## How it reads the box

TR-064, the box's SOAP interface for applications, on its own port: HTTPS on 49443 by default,
or HTTP on 49000 with **Use HTTPS** off. The first HTTPS connection trusts the box's
self-signed certificate and refuses a different one later (trust on first use).

1. `tr64desc.xml` lists the box's services and their control URLs, model and FRITZ!OS version.
2. SOAP actions log in with HTTP digest auth (MD5). The password itself never crosses the
   network; the nonce is kept between calls and renewed when the box asks again.
3. Presence: `Hosts` `X_AVM-DE_GetHostListPath` gives the path of the whole host table as XML
   (FRITZ!OS 7.10 and later), read in one request. A device counts as connected while the box
   marks it `Active`, over Wi-Fi or a cable. Older FRITZ!OS can't list the table at once: the
   plugin then asks about each tracked device with `GetSpecificHostEntry` (at most 60), and
   can't suggest devices or track new ones.
4. Internet: `Layer3Forwarding GetDefaultConnectionService` names the WAN service
   (`WANPPPConnection` for DSL, `WANIPConnection` for cable and fiber); its `GetStatusInfo` and
   `GetExternalIPAddress`, and `WANCommonInterfaceConfig GetCommonLinkProperties` for the line
   speeds.
5. Guest Wi-Fi: the box's last `WLANConfiguration` service (where it has two or more), with
   `GetInfo` and `SetEnable`.

Every **Refresh interval** (30 s) the plugin reads it all again. A host table that can't be
read changes nothing: the trackers keep their states for the Away after delay, then turn
unavailable (a person doesn't count those). The internet sensors go unavailable on their own
failures without stopping presence. A refused password stops logins until the settings change
or **Test connection** runs, since the box slows logins down after wrong passwords. The
password and the host list's session id are never logged or shown.

The box can take a minute or two to mark a device inactive after it leaves; the Away after
delay comes on top of that.

## Choosing devices

**Tracked devices** takes MAC addresses. While the plugin runs, the setup panel suggests the
devices connected right now, by name. **Track new devices** (off by default) gives every device
that connects its own tracker instead, up to 500.

Phones use a private (random) Wi-Fi address per network by default, and may change it. Turn
that off for your home network on each phone you track: iPhone: Settings › Wi-Fi › (i) ›
Private Wi-Fi Address off; Android: Wi-Fi › network › Privacy › Use device MAC.

## Entities

- `sensor.*_connection` (diagnostic): `connected`, `needs_setup` or `unavailable`, with how many
  devices are connected and tracked, the model, and an `error` when something fails.
- `device_tracker.*` per tracked device, `source_type: router`, with `mac`, `ip`, `host_name`
  and `connection` (Wi-Fi, Ethernet, Powerline, and whether it's on the guest network).
- On the FRITZ!Box's device:
  - `binary_sensor.*_internet` (connectivity), with the box's `connection_status`,
    `last_error`, `access_type` and `physical_link`.
  - `sensor.*_external_ip_address`.
  - `sensor.*_line_download_speed` and `sensor.*_line_upload_speed` in Mbit/s: the speeds the
    line is synced at.
  - `switch.*_guest_wi_fi` with **Guest Wi-Fi switch** on, with the guest network's `ssid`.

## Tests

`cd plugins && cargo test -p fritzbox --lib --target x86_64-pc-windows-msvc` (or your native
target): the device description, SOAP envelopes, answers and faults, the host list and a single
host entry, the WAN and Wi-Fi answers, the digest computation (checked against RFC 2617's
example) and the address rules. The fixtures follow the formats of FRITZ!OS 7's TR-064; the
plugin hasn't been tried against a real FRITZ!Box yet.
