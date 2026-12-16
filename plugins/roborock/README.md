# Roborock

`runewatt.roborock` controls Roborock robot vacuums on your own network: start, pause,
stop, send home, find the robot, suction level and room cleaning, with battery, status,
error and consumable wear sensors. Each robot is reached directly on TCP 58867 with its
local key. The Roborock cloud is only used to read those keys (and your room names), never
to control a robot.

## Setup

1. Set up the robots in the Roborock app, on the same network as Runewatt.
2. Install the plugin. Allow its internet permission if you want the keys read from your
   account (recommended).
3. Enter your Roborock account email and save, then choose **Send code**. Roborock emails a
   one-time code.
4. Enter it under **Emailed code** and save. The plugin signs in, lists your home's robots
   with their local keys and room names, and connects to each robot on the network. The
   session is kept, so the code isn't needed again.
5. Robots are found by the announcements they broadcast on UDP 58866. If one isn't found
   (another subnet, or broadcasts blocked), add it under **Robots** with its name, device id
   and address. The connection status lists the robots it couldn't reach.

**Refresh robots** reads the account again after you add a robot or a room. If a robot
stops accepting its key (it gets a new one when it's added to the Roborock app again), the
plugin refreshes the list by itself, at most every 30 minutes.

### Without the account

Add each robot under **Robots** with its name, device id (duid), address and 16-character
local key, and leave the email empty. Roborock shows neither in its app; ways to get them:

- The device id: robots heard on the network are listed with their device ids in the
  connection status (while no robot is set up) and in the plugin's log.
- The local key: open-source tools such as python-roborock can sign in to the account and
  print each device's `duid` and `local_key`.
- A robot running Valetudo or rooted firmware has the key in its config files.

Room names come from the account; without it, rooms are named "Room 16", "Room 17" and so
on after their segment ids.

## What you get

For each robot (unique ids start with its device id):

| Entity | Unique id | Notes |
|---|---|---|
| Vacuum | `{duid}` | States `cleaning`, `docked`, `returning`, `idle`, `paused`, `error`. Attributes: `battery_level`, `status`, `fan_speed`, `fan_speed_list`, `segments` (room id to name). |
| Battery (`sensor`, %) | `{duid}:battery` | |
| Status (`sensor`, enum) | `{duid}:status` | The robot's own state (charging, washing the mop, emptying the bin, mapping...). Attribute `code`. |
| Error (`sensor`, enum) | `{duid}:error` | `none` or a grouped error such as `main_brush_jammed` or `robot_trapped`. Attribute `code` keeps the robot's number. |
| Cleaning area (`sensor`, m²) | `{duid}:cleaning_area` | The current or last run. |
| Cleaning time (`sensor`, min) | `{duid}:cleaning_time` | The current or last run. |
| Main brush, Side brush, Filter, Sensor cleaning left (`sensor`, %) | `{duid}:main_brush`, `:side_brush`, `:filter`, `:sensors` | Life left, from the hours used against Roborock's replacement intervals (300, 200, 150 and 30 hours). Attribute `hours_used`. |

A `connection` sensor shows whether every robot is reached, which ones aren't and why, and
waits for the emailed code while one is pending.

### Controls

| Vacuum action | Robot command |
|---|---|
| `vacuum.start` | `app_start`, or resumes a paused room or zone clean |
| `vacuum.pause` / `stop` | `app_pause` / `app_stop` |
| `vacuum.return_to_base` | `app_charge` |
| `vacuum.locate` | `find_me` (the robot says where it is) |
| `vacuum.clean_spot` | `app_spot` |
| `vacuum.set_fan_speed` | `set_custom_mode`: `quiet`, `balanced`, `turbo`, `max` and, on robots that have it, `max_plus`. Older robots that count in percent get the same names. |
| `vacuum.clean_area` | `app_segment_clean` with the rooms' segment ids |

Room cleaning is offered once the robot has a room list. The rooms are the robot's map
segments; assign them to Runewatt areas on the vacuum's page. A call made for an older room
list is refused ("The vacuum map changed") rather than cleaning the wrong rooms.

Services of its own: `roborock.send_code`, `roborock.sign_in`, `roborock.refresh_devices`,
`roborock.test_connection`.

## Protocol

- Local: TCP 58867 with the "1.0" framing (AES-128-ECB with a key from md5 of a scrambled
  timestamp, the local key and a salt) and the newer "L01" framing (AES-GCM keyed by sha256,
  with nonces from a hello handshake), each message ending in a CRC32. The plugin tries 1.0
  first and falls back to L01. Commands are JSON-RPC carried in data point 101, answered in
  102.
- Discovery: robots broadcast an AES-ECB encrypted JSON on UDP 58866 with their duid and IP.
- Account: the plugin asks the Roborock API for the account's region, requests an emailed
  code, signs in with it, and reads the home with Hawk-signed requests to the region's IoT
  host.

## Limits

- **Tested only against a simulated robot and cloud** (the plugin harness), which speak the
  protocol as the reference implementation does. It hasn't been tried on real hardware yet.
- Robots with the newer B01 or A01 protocols (some recent Q-series and Zeo washers) are
  listed in the connection status as unsupported.
- No cloud fallback: if a robot can't be reached on the network it shows unavailable.
  Roborock's cloud control runs over MQTT on the internet, and Runewatt plugins can only
  reach the internet over HTTPS.
- A robot only lets a few clients connect locally at once; close other local tools if it
  keeps refusing.
- Maps aren't drawn; only the room list is read.

## References

- [python-roborock](https://github.com/Python-roborock/python-roborock): the local
  protocol, the 1.0 and L01 framing, the discovery broadcast, the account sign-in and Hawk
  signing, status and error codes, fan speeds and consumable intervals.
