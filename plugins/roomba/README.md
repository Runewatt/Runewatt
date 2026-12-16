# iRobot Roomba and Braava

`runewatt.roomba` controls iRobot Roomba vacuums and Braava jet mops on your own network:
start, pause, stop, send home, find the robot, suction mode and cleaning rooms again, with
battery, status, error, full bin and mission sensors. Each robot is reached directly over
MQTT on TLS port 8883 with its BLID and local password. The iRobot cloud is only used, if
you choose, to read those passwords.

## Setup

1. Set up the robot in the iRobot app, on the same network as Runewatt, and put it on its
   dock.
2. Hold the robot's **Home** button until it plays a tone (about 2 seconds; on some models
   the Wi-Fi light starts flashing).
3. Within 2 minutes, choose **Get password**. The plugin finds the robot with the UDP 5678
   discovery query, reads its BLID, asks it for its local password and connects. The
   password is kept in the plugin's storage, so this is needed once per robot.
4. If the robot isn't found (another subnet, or broadcasts blocked), add it under
   **Robots** with a name and its address, and try again. A fixed address in your router
   helps.

Newer robots (for example some j-series and Combo models) only give their password
through the iRobot cloud: the robot answers the request but leaves the password out, and
the plugin says so. For those, enter your iRobot account email, password and country and
save. The plugin signs in once, reads each robot's BLID and local password, and from then
on only talks to the robots. **Read iRobot account** reads it again.

You can also enter a robot's BLID and password yourself under **Robots**, for example
from another local tool.

## What you get

For each robot (unique ids start with its BLID):

| Entity | Unique id | Notes |
|---|---|---|
| Vacuum | `{blid}` | States `cleaning`, `docked`, `returning`, `idle`, `paused`, `error`. Attributes: `battery_level`, `status`, `fan_speed`, `fan_speed_list`, `bin_full`, `segments` (learned rooms). |
| Battery (`sensor`, %) | `{blid}:battery` | |
| Status (`sensor`, enum) | `{blid}:status` | The mission phase: charging, cleaning, spot cleaning, mapping, recharging, returning, docking, emptying the bin, refilling, stuck, paused and so on. Attributes `phase` and `cycle` keep the robot's words. |
| Error (`sensor`, enum) | `{blid}:error` | `none` or a grouped error such as `brush_stuck`, `cliff_sensor`, `bin_full` or `wheel_problem`. Attribute `code` keeps the robot's number, `not_ready` its not-ready code. |
| Cleaning time (`sensor`, min) | `{blid}:mission_time` | The current or last run. |
| Cleaning area (`sensor`, m²) | `{blid}:mission_area` | The current or last run, converted from the square feet the robot reports. |
| Total cleaning time (`sensor`, h) | `{blid}:cleaning_hours` | Diagnostic, from the robot's lifetime counters. |
| Cleaning runs (`sensor`) | `{blid}:missions` | Diagnostic. |
| Bin full (`binary_sensor`, problem) | `{blid}:bin_full` | Attribute `present`: whether the bin is in. |

A `connection` sensor shows whether every robot is connected, which ones aren't and why
(no password yet, wrong password, a robot that only gives its password through the cloud).

Filter and brush wear aren't reported by the robots' local interface, so there are no
consumable sensors; the iRobot app shows them.

### Controls

| Vacuum action | Robot command |
|---|---|
| `vacuum.start` | `start`, or `resume` when paused |
| `vacuum.pause` / `stop` | `pause` / `stop` |
| `vacuum.return_to_base` | `dock`; while cleaning, `pause` first and then `dock` |
| `vacuum.locate` | `find` (the robot plays a sound) |
| `vacuum.set_fan_speed` | `automatic` (Carpet Boost), `eco` or `performance`, on robots that report these settings |
| `vacuum.clean_area` | `start` with the rooms or zones, in order |

### Rooms

The robots don't share their map or room names locally. Instead the plugin learns rooms
from the room and zone cleans you start in the iRobot app: each region the robot reports
in its last command is kept as "Room 1", "Zone 2" and so on (with the map number when the
robot has more than one map). Once rooms are learned, room cleaning is offered, and the
rooms can be assigned to Runewatt areas on the vacuum's page. Learning a new room changes
the room list, so assignments are reviewed again before the next room clean. Rooms of a map
the robot no longer has are dropped. A room clean covers one map at a time.

Services of its own: `roomba.get_password`, `roomba.read_account`,
`roomba.test_connection`.

## Protocol

- Discovery: the plugin sends `irobotmcs` to UDP 5678 (broadcast, and to any address you
  entered); robots answer with JSON naming their BLID (`Roomba-<BLID>` or `iRobot-<BLID>`),
  address, name, model and firmware.
- Password: with the Home button held, a TLS connection to port 8883 is sent the bytes
  `f0 05 ef cc 3b 29 00`; the robot answers with its password. A short answer ending in
  `03` means the robot only gives its password through the cloud.
- Control: MQTT 3.1.1 over TLS on 8883 with the BLID as client id and user name. The robot
  publishes its state as `{"state":{"reported":{...}}}` updates, which the plugin merges.
  Commands are published to `cmd`, setting changes (suction) to `delta`.
- The robots use a self-signed certificate, so the plugin pins the certificate it sees on
  first connection.
- Account: iRobot's discovery endpoint gives the sign-in service for your country; the
  plugin signs in there, then exchanges that sign-in at iRobot's API for the account's
  robots and their local passwords.

## Limits

- **Tested only against a simulated robot and cloud** (the plugin harness), which speak the
  protocol as the reference implementations describe. It hasn't been tried on real
  hardware yet, and the iRobot cloud steps are unverified against the live service.
- **Older firmware and TLS:** Runewatt's TLS supports modern ECDHE ciphers with AES-GCM or
  ChaCha20. Robots whose firmware only offers older ciphers (some 600, 900 and early i/s
  series firmware are reported to use AES-CBC) can't be connected; the connection status
  then says the TLS handshake failed.
- A robot allows only one local MQTT connection at a time. While another local tool is
  connected, the plugin can't connect (the iRobot app itself uses the cloud and doesn't
  block it).
- If the robot is reset or replaced and presents a new certificate under the same address,
  the pinned certificate no longer matches and the plugin refuses the connection. Remove and
  add the plugin again to accept the new certificate.
- No consumable sensors (see above) and no map drawing.
- Room names aren't available locally; learned rooms are numbered.

## References

- [roombapy](https://github.com/pschmitt/roombapy): discovery, the password request,
  the MQTT connection, state fields, commands, phases and error codes.
- [dorita980](https://github.com/koalazak/dorita980): the local protocol, suction
  settings, room and zone cleaning (`ordered`, `pmap_id`, `regions`, `user_pmapv_id`), and
  the iRobot cloud sign-in used to read passwords.
