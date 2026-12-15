# Server management (Redfish)

Servers through their management controller (BMC) over DMTF Redfish, the HTTPS API that
Supermicro, Dell, HPE, Lenovo and other BMCs offer next to IPMI. Vendor-neutral; written and
tested against a Supermicro BMC's behavior (Redfish 1.21).

## Setup

1. On the BMC, create a user for Runewatt. **Operator** can use the power buttons;
   **ReadOnly** sees everything except the buttons' effect (the BMC refuses them).
2. Add the BMC to the list with its address: the management port's IP or host name, not the
   server's own address. Add `:port` only if Redfish isn't on 443. One plugin takes up to 8
   BMCs.
3. Enter that BMC's user name and password. Each BMC has its own, so BMCs with different
   users or passwords work side by side. A saved password is never shown again; leave it
   empty to keep it. It stays with its BMC: changing the address or user name asks for it
   again. **Test connection** reads each BMC's service root, logs in and lists its
   servers; it changes nothing.
4. The first connection trusts the certificate the BMC shows (BMCs ship self-signed ones)
   and refuses a different one later. To pin it yourself, enter its SHA-256 fingerprint in
   the BMC's entry. After the BMC gets a new certificate, forget the old one in the
   plugin's network settings or update the pin.
5. Forced power controls are off until **Offer forced power off and restart** is on.

Settings from 0.1 (one list of addresses sharing a user name and password, and
`address=fingerprint` pins) keep working: while the BMC list is empty, each older address
is read as its own entry with the shared login. The older settings show in the form only
while they hold a value; adding BMCs to the list replaces them.

The BMC is found by SSDP (`urn:dmtf-org:service:redfish-rest:1`, answered with a minor
version such as `:1:21`) when it announces itself, which Supermicro does.

## Entities

One device per server (ComputerSystem), with its manufacturer, model, serial number and
BIOS version, joined with other plugins' views of the same machine by the BMC's address and
the host network MACs the BMC reports.

| Entity | Notes |
|---|---|
| Power (`binary_sensor`) | `On`, `PoweringOff` and `Paused` are on; `power_state` has the BMC's word |
| Health (`sensor`, enum) | `ok`, `warning`, `critical` or `unknown`, from the rollup when there is one |
| CPU, Inlet and Hottest temperature | the hottest CPU sensor, the intake sensor, and the hottest of all with every reading as an attribute |
| Fan speed | average of the fans (RPM, or % where the BMC reports percent), each fan as an attribute |
| Power draw | watts, from `Power` or `EnvironmentMetrics` |
| One sensor per temperature and fan | disabled by default (at most 48 and 24 per server) |
| BMC firmware (diagnostic) | with the BMC's model and Redfish version, on the first server of each BMC |
| Last event (diagnostic) | the newest system event log entry, read every 15 minutes; `none` for an empty log |
| Power on, Graceful shutdown, Graceful restart (`button`) | |
| Force off, Force restart, Power cycle (no shutdown) (`button`) | only with forced controls allowed |
| Connection (diagnostic) | the setup status: `connected`, `needs_setup`, `unavailable`, per-BMC detail in `hosts` |

Temperatures come from `Chassis/Thermal`, or from `ThermalSubsystem` (`ThermalMetrics` and
`Fans`) where the older resource is gone.

## Power buttons

- Only the reset types the BMC lists in `ResetType@Redfish.AllowableValues` (or in the
  action's `@Redfish.ActionInfo`) get a button. A BMC that lists none gets the common ones.
- Buttons are config entities, so they are never exposed to voice assistants, and a
  dashboard action that presses a button always asks first (Runewatt treats every button
  press as sensitive). A button is unavailable when it doesn't
  apply (Power on while on; shutdown and restart while off), and pressing it is refused.
- Force off, Force restart and Power cycle cut power or reset without the operating system
  shutting down. They are named "(no shutdown)", carry `destructive: true`, exist only
  while the setting allows them, and the press is refused if the setting is off.
- A press is sent once. A timeout is never retried (the BMC may have acted); only a 401,
  which the BMC refused before acting, is sent again after logging in. The server is read
  again ten seconds later.

## Load on the BMC

- One Redfish session per BMC, reused across restarts and deleted at shutdown. A BMC
  without sessions gets HTTP Basic. After the BMC refuses the password, the plugin stops
  logging in (BMCs lock accounts) until the settings change or **Test connection** runs.
- Each refresh (60 seconds by default, at least 30) reads the server, its thermal resource
  and its power resource: about three requests per server. A refresh is skipped while the
  last one is still running, and failures back off up to 15 minutes. Servers, chassis,
  buttons and firmware are read again every six hours. Collections are expanded in one
  request where the BMC supports `$expand`. A BMC that refuses the expanded request, or
  answers it without expanding, is read one member at a time until the next inventory.
- Runewatt doesn't follow HTTP redirects for plugins, so the plugin follows them itself:
  at most three, only to a Redfish path on the same BMC over HTTPS (never another host or
  port), and only 307 and 308 for anything but GET. BMCs have been seen answering an
  `$expand` request with a 301.

## Testing

`cargo test -p runewatt-plugin-harness --test plugins redfish::` runs the plugin against a
simulated Supermicro BMC (crates/runewatt-plugin-harness/src/fakes/redfish.rs).
