# Changelog

## v0.9.98 (2026-12-30)

- Security: zbus 5.19.2 and zvariant 5.15.2, which Runewatt talks to Bluetooth with on Linux, fix RUSTSEC-2026-0740 and RUSTSEC-2026-0741. Another program on the same computer could cut Runewatt off from Bluetooth, or make it use up memory, with a single message.

## v0.9.97 (2026-12-28)

- Floor plans in 3D: a floor plan card with rooms can be shown as a house you turn and zoom, with walls, doors, windows, furniture and your devices in their live state. Lamps light their own room, a TV shows the app or picture it's on, and doors and shades move with their sensors. A screen that can't keep up goes back to the flat plan.
- Floor planner: draws the whole plan on one screen, with the house in 3D beside it. Drag out rooms, bend walls, add doors and windows (sliding glass with any number of panels), and place furniture at any size and in any color. Open it from the floor plan card's editor.
- Network map: Plugins › Network can draw what the last scan found: the internet, your router and every device, each with its own picture, grouped by kind or by room. Lights branch off their bridge, and containers off the Runewatt server. With the UniFi Network plugin it also groups devices by the access point or switch they use, and shows which are wired. It can fill the screen.
- Dashboards: a Power flow card shows solar, grid, battery and home power live on a drawing of a house, with moving lines that show which way it runs. It finds your power sensors by itself.
- Dashboards: a Device card shows a vacuum, mower, speaker, TV, lamp and more with a matching picture, what it's doing and its everyday controls.
- Dashboards: Device and Power flow cards can use your own picture instead of the drawing. On a Power flow card, drag each reading to its place on the picture.
- Floor plans: a plan no longer needs a picture. Its rooms are drawn as the plan and light up, and Lay out my rooms makes a first one from your areas.
- Dashboards: the editor accepts icon names from every icon pack the server accepts, including packs with an underscore or a leading digit in their name.
- Security: zbus 5.19.1, which Runewatt talks to Bluetooth with on Linux, fixes RUSTSEC-2026-0724. A message with an unknown header field could cut Runewatt off from Bluetooth.
- Plugin authors: manifest format 1.9 covers the `device` and `power-flow` cards and a floor plan's 3D view in templates and themes' card styles.
- API: some replies about plugins and picture sources leave out an empty field instead of sending null or false.

## v0.9.96 (2026-12-21)

- Phones: a phone turned sideways gets the phone layout, with the menu button and drawer, instead of the desktop rail squeezed into a short window. Settings show one column there too.
- Dashboards: on a phone, cards can be moved while editing by holding the grip and dragging with a finger. A bar beside the card you are over shows where it will land, and the page scrolls when you drag near the top or bottom. With a mouse, dropping on a crowded grid now lands next to the card under the pointer.
- Dashboards: the editing bar on a phone fits on one line, so Save and Done are no longer cut off.
- Calendars: on a narrow card, such as on a phone, the week shows as a list of days, the day view's hours are tall enough to read, and the month shows a colored dot for each calendar with something that day instead of cramped event bars.
- Floor plans: on a phone the floor plan card is as tall as the plan, without the empty space under it.
- Phones: bigger touch targets for list and logbook names, switches, to-do checkboxes, photo buttons and slider handles. An untitled dashboard section no longer leaves a gap at the top, and dashboard badges are no longer indented.

## v0.9.95 (2026-12-21)

- ESPHome 0.4.0 works with TECHO5, the open firmware for Echo Shows, Dots and Spots, the ThinkSmart View and the Skylight Calendar. Each device's settings show up as selects, texts, switches and numbers, its speaker as a media player, its firmware as an update you can install, and its action button as an event. Its actions, such as alarm_set, become services. This works for any ESPHome device that has these.
- ESPHome: a device can follow Runewatt states, such as the weather, scenes and players a TECHO5 shows, once you grant the plugin read access. It can also run Runewatt actions once you list it under Devices that may run Runewatt actions, as with Home Assistant's allow setting.
- ESPHome: Add devices waiting to be added gives a newly installed TECHO5 device a key of its own, so you don't have to type one. It's off by default, so that Home Assistant can add your devices instead.

## v0.9.94 (2026-12-18)

- Updates: Update now. Whenever a newer Runewatt is out, or one is downloaded and waiting for its hour, an Update now button in Settings › Server › Updates and on About installs it right away and restarts into it. The "Right away" choice is gone: Runewatt updates itself nightly at the hour you pick (4:00 unless changed), or not at all. A server set to "As soon as one is out" now updates nightly. With updates off, a release you installed with Update now is kept.

## v0.9.93 (2026-12-18)

- Plugin sign-in: a plugin can have Runewatt catch the sign-in page's redirect, so signing in to a cloud account is one click. Sign in takes you to the service and back to the plugin's settings, signed in, with nothing to paste and no redirect address to register. Plugin authors: `setup.oauth` in the manifest (format 1.8) and `setup::redirect` in the SDK, in docs/plugin-setup.md.
- Miele 0.3.0 uses it: Sign in with Miele is the one step after entering your client ID and secret, with PKCE on the current provider. Pasting the returned address by hand still works and finishes when saved. The setup panel shows a sign-in link and any error right under the button you pressed.

## v0.9.92 (2026-12-18)

- Dashboards: the house summary at the top of the home dashboard has settings in the dashboard editor. Turn it off, choose what it says (lights, temperature, doors and windows, locks, scenes), leave out a light, door or lock, and pick which thermostat or sensor it reads inside and out. Another dashboard can show it too.
- Dashboards: the editor adds and removes a dashboard's badges, the live chips over its sections. Before, they could only be changed in the dashboard's JSON.
- Dashboards: the headline no longer counts an appliance's door, such as a dishwasher's, as an open door of the house.
- Calendars: an all-day event written once a day, such as a school break or a trip, shows as one event across its days in Coming up and the calendar card, instead of a tile or bar for each day.
- Calendars: Coming up shows at most 12 things further out and counts the rest. A very long list made the card so tall that some themes stopped the whole dashboard drawing.
- Miele 0.2.4: an appliance with no name in the Miele app is named by its type alone (Miele Dishwasher), without its serial number.

## v0.9.91 (2026-12-18)

- Tesla cars: a new plugin reads your cars' charge, range, location, climate, doors and locks, and locks, unlocks, warms up or charges them through your own Tesla Fleet API app. Reading never wakes a sleeping car. Runewatt serves the app's public key at the address Tesla checks, so it needs a public HTTPS address. Not yet tried with a real car.
- Security: Wasmtime 51.0.2, which runs plugins, fixes three advisories (RUSTSEC-2026-0691, 0692 and 0693). They stopped the 0.9.90 release, so its Google Calendar share links first ship here.

## v0.9.90 (2026-12-18)

- Calendars: a Google Calendar share link works as a calendar's address. A public calendar, such as holidays, is read from it. For a private calendar, the error says where Google Calendar shows its secret iCal address.

## v0.9.89 (2026-12-16)

- New Roborock plugin: robots controlled on your network over the local protocol (1.0 and L01), with keys read from your Roborock account after an emailed code or entered by hand: start, pause, stop, send home, locate, suction, room cleaning, status, errors and brush and filter wear.
- New iRobot Roomba and Braava plugin: local MQTT over TLS with the password read while the Home button is held, or from the iRobot account: controls, suction, rooms learned from the app's cleanings, bin, mission and error sensors.

## v0.9.88 (2026-12-16)

- Native Matter, in development and not in the catalog: a Matter controller inside a Wasm plugin on the scoped UDP transport, commissioning with setup codes, attestation against the production roots, a persisted fabric, CASE, and lights with On/Off and Level Control, tested against rs-matter's own device.

## v0.9.87 (2026-12-16)

- New Nuki plugin: Smart Locks and Openers through the Nuki Bridge's local HTTP API, with hashed tokens, unlatch, door sensors, battery and keypad state, and instant updates through the bridge's callback when allowed.
- New August / Yale Access plugin and new Schlage plugin, through their companies' unofficial cloud APIs: lock, unlock, jammed, battery, door and who locked or unlocked, by name, in the logbook.
- Each lock plugin can require an unlock code, paused for five minutes after five wrong tries, on top of unlocking being a sensitive action.

## v0.9.86 (2026-12-16)

- Energy rate plans: time-of-use and tiered prices, with seasons and weekdays, for what you buy and what you sell, or a price sensor. Cost is worked out hour by hour in the home's time zone, and hours with no price are counted.
- The Energy page shows the rate now and the next change, cost per hour in the table, and a solar forecast beside what the panels made when a forecast sensor is chosen.
- New commands runewatt/energy/cost and runewatt/energy/rates; older settings load unchanged and older clients can't erase the new ones.
- New Forecast.Solar plugin: a free solar production forecast for up to four arrays, with today, tomorrow, power now and the peak time, kept within the service's request limit.

## v0.9.85 (2026-12-16)

- New Enphase plugin: the IQ Gateway (Envoy) over local HTTPS, found by mDNS, with its token fetched from your Enlighten account and renewed, or pasted. Solar, grid, home and battery power and energy, per microinverter and per IQ Battery.
- New SolarEdge plugin: the inverter over Modbus TCP (SunSpec), with meters and StorEdge batteries.
- New Tesla Powerwall plugin: Powerwall 2 and Powerwall+ through the Backup Gateway's local API: power, energy, charge, backup reserve, grid status and mode. Powerwall 3 has no local API.
- The Modbus client and SunSpec reader are shared by the Modbus and SolarEdge plugins.

## v0.9.84 (2026-12-16)

- A floor plan card: a picture of your home with devices placed on it. Lights glow in their color, sensors show readings, and rooms you draw light up with lights, motion or warmth. Drag to place, or use the arrow keys; every device is a button, and the plan can show as a list.
- Floor plan pictures can be photos, scans or SVG drawings; the browser turns SVG into a PNG, and the server still refuses SVG. Line drawings turn light on dark themes.
- Shared dashboards leave out floor plan devices the reader can't see.
- Manifest format 1.7: templates and theme card styles can use the floorplan card.

## v0.9.83 (2026-12-16)

- Cameras bring their sound: AAC, G.711 and Opus from RTSP cameras play in the browser, with AAC turned into Opus or G.711 at home for WebRTC. Players start muted, with a sound button once sound arrives.
- Hold to talk through cameras with a speaker, over WebRTC and the camera's ONVIF RTSP backchannel. It needs https and a token allowed to call camera.talk, never a share link; every attempt goes in the activity log.
- Settings › Server › Cameras: Camera sound and Talk through cameras, both on by default.
- ONVIF 0.1.4: cameras with an audio output offer talk.
- A test fills in every bundled plugin's settings form from its manifest.

## v0.9.82 (2026-12-16)

- ESPHome 0.3.0: API encryption keys are a list of devices, each with its name or address and its key (kept hidden), instead of name=key text. Settings saved the old way still work, and an entry wins for the same device. The missing-key message says where to add it.
- HTTP devices 0.1.2: the addresses help no longer says one a line.

## v0.9.81 (2026-12-16)

- KNX 0.2.0: entities are a list of entries with a name, a type, group addresses for each role, a value type, a device class and an invert switch, instead of option lines. Older lines still work, with the same entity ids; an entry wins for the same group address.
- Modbus 0.2.0: registers are a list of entries with the device, register, table, data type, word order, scale, offset, limits, unit and classes as their own fields, instead of option lines. Older lines still work, with the same entity ids; an entry wins for the same register.
- Plugin manifest format 1.6 also allows up to 24 fields in each entry of a list (16 before).

## v0.9.80 (2026-12-15)

- BLE Sensors, BTHome and ESPHome 0.2.0: encrypted Bluetooth sensors are a list of devices, each with its address, its bindkey (kept hidden) and an optional name, instead of address-and-key lines. Older lines still work; a device in the list uses the list's key. A re-saved device keeps its stored bindkey while its address stays the same.
- Plugin settings: found addresses are offered for an entry's address field only when they fit its pattern, so network addresses aren't offered as Bluetooth addresses.

## v0.9.79 (2026-12-15)

- HomeKit Bridge 0.2.0: accessories are a list of entries, each with an entity, what to show it as (a choice) and an optional name, instead of entity:type:Name lines. Older lines still work; an entry takes the place of the line for the same entity, and pairings are kept.
- Tuya 0.2.0: local devices are a list of entries (device id, address, local key, name, protocol version, and a switch for curtains that report backwards), with data point names as a list of their own, instead of lines of parts separated by bars. Older lines still work; an entry wins for the same device.
- Plugin manifest format 1.6: a choice field in a list's entries may carry labels for its values (x-enum-labels). Older servers skip plugin versions that use it.

## v0.9.78 (2026-12-15)

- Plugin settings: lists of values, such as device addresses or email recipients, give each value its own box with Add and Remove instead of one per line in a text box. Enter starts the next one, and pasting several lines adds each.

## v0.9.77 (2026-12-15)

- Calendars: each calendar is now its own entry with a name, an address and, for a CalDAV account, its own username and app password, so accounts on different servers or for different people work side by side.
- Plugins: network.allow may name a field of each entry in a list of settings (manifest format 1.5).

## v0.9.76 (2026-12-15)

- Calendars: one plugin reads any calendar address. It replaces the CalDAV and Calendar feed (iCal) plugins: paste private iCal addresses and CalDAV account addresses, one per line, in any mix. Addresses ending in .ics or starting with webcal:// are feeds; others are CalDAV accounts when a username is set, and an account address entered without one says to add it.
- Calendars: CalDAV calendars are read whole and their recurring events expanded at home, with the same engine as feeds, so servers that can't expand recurring events themselves work too. Events the engine can't read are counted in the status instead of failing the whole calendar.

## v0.9.75 (2026-12-15)

- Skyscape: a clear day is a bright blue sky now. Only the light's brightness goes through tone mapping, so a bright sky keeps its color instead of bleaching to grey, and clear daylight gets up to 2.5 times the exposure, fading out with cloud, fog and dusk.
- Skyscape: rain on cards looks like water. Beads are rounder domes that show the world upside down, with a highlight and a caustic, and drops land with a flared crown and a streaked spray.

## v0.9.74 (2026-12-15)

- Settings › Health lists devices that aren't answering: any device with an entity unavailable for 10 minutes or more, newest first, with how long it's been gone and a link to its entities. The summary at the top counts it as something that needs a look.

## v0.9.73 (2026-12-15)

- Skyscape: Sky preview (Settings › Appearance) has a Fine-tune section, with sliders for clouds, rain, snow, fog, lightning, wind speed and direction, and temperature, starting from the weather showing. It only changes this screen, and a reload brings back the real weather.

## v0.9.72 (2026-12-15)

- Skyscape: card shadows line up with every card again. With a scrollbar showing, the sky was laid out a scrollbar's width too wide, so shadows drifted off cards further right.

## v0.9.71 (2026-12-15)

- Skyscape draws the real land around your home instead of made-up hills: the server fetches public elevation maps (Terrain Tiles) of the land within 80 km once, keeps only the skyline, and the sky draws it twice as tall. It follows Settings › Home › Maps and places; with online maps off, the hills stay made up.

## v0.9.70 (2026-12-15)

- New Apple TV plugin: pair with the PIN on screen, then turn your Apple TVs on and off, play, pause and skip, step the volume, open apps, and press any Siri Remote button (what is playing isn't shown). It hasn't been tried on a real Apple TV yet, so it's a preview.

## v0.9.69 (2026-12-15)

- Skyscape: the cards' shadows no longer trail behind them while you scroll. The sky now redraws every frame while the page moves.

## v0.9.68 (2026-12-15)

- New Subsonic plugin: search and browse your own music server (Navidrome, Gonic, Airsonic-Advanced, Ampache and other Subsonic or OpenSubsonic servers) and play songs, albums and playlists on your speakers, now, next or at the end of the queue. It signs in with an API key or a token, never sending your password.
- New media relay for plugins (runewatt:media-relay@0.1.0): a plugin can have Runewatt serve a short-lived, unguessable address that streams audio or a picture from a source the plugin may reach, so a speaker never sees the source's sign-in. Addresses are revoked when the plugin stops or is reconfigured; at most 64 addresses and 8 streams per plugin, 24 hours at most.

## v0.9.67 (2026-12-15)

- Cameras on a dashboard no longer show "plugin is busy": a burst of calls to a plugin now waits a moment for one to finish instead of failing, with as many waiting as may run at once.
- UniFi Protect 0.2.3: a camera's live stream address comes from what Protect already sent, or is reused for five minutes, instead of being asked of Protect for every picture.

## v0.9.66 (2026-12-15)

- Voice can ask a language model you run yourself (Ollama, llama.cpp, vLLM, LM Studio or any OpenAI-style server, on another computer or container) when it doesn't understand a sentence. The model only turns what was said into sentences voice already knows, with the same limits, exposure and "are you sure?" questions; set it up in Settings › Voice › Local AI.
- The AI gets the sentence, the time, your room and what voice can use; its key is never shown again or logged, redirects aren't followed, and a slow or busy model falls back to voice's own answer.

## v0.9.65 (2026-12-15)

- Voice runs the music: "pause", "resume", "next song", "go back a song", "turn it up", "set the volume to 30" and "what's playing?" go to whatever is playing, in the room the request comes from, and reach the rest of the house when nothing plays there. Name a player to reach it directly.
- Voice tells the time, the date and the weather: "what time is it?", "what's the date?", "what's the weather like?". Weather entities are voice's from the start.

## v0.9.64 (2026-12-15)

- Shared lists can be put in order: drag an item by its handle on the To-do list card, or use the arrow keys on the handle. New todo.move_item action, and Home Assistant's todo/item/move.
- Faster: a list on screen no longer reads itself again from scratch at every change, and an open entity panel no longer fetches its history and last-change details again at every attribute update (a power reading each second).
- Fixed: an alarm code or IR code being typed was cleared when the device sent an unrelated update, and an update's Install button became clickable again while an install was already requested.

## v0.9.63 (2026-12-15)

- Announce: type a message in quick actions and choose Announce, or say "announce dinner is ready" ("... in the kitchen" for one room's speakers), and it's spoken on every speaker that's online, never TVs.
- tts.speak without a tts.* target uses the preferred voice assistant's engine, voice and language.

## v0.9.62 (2026-12-15)

- Who's home card: everyone at a glance, with their picture or initials, whether they're home, out or at a place like Work, and since when.
- Security: share links no longer receive anyone's position (latitude, longitude, GPS accuracy and the like) in states, live changes or history, unless a map card on the shared dashboard shows that person or tracker. A card that only says Home or Away now gives away nothing more.
- Package format 1.4: templates and themes that use or style the people card need it.

## v0.9.61 (2026-12-15)

- Voice commands for lists: say "add milk to the groceries", "check off milk on the groceries" or "what's on the groceries?". Lists are open to voice by default, and voice follows the same permissions as everything else.
- Fixed: a list change that is refused, like one made from a stale copy, now says so clearly instead of reporting a generic failure.
- Demo: the Groceries list in the demo can now be edited.

## v0.9.60 (2026-12-15)

- Shared lists: make a List (like Groceries) under Helpers, stored on your server, and put it on a dashboard with the new To-do list card. Anyone at any screen can add items, check them off and clear what's done, and every screen showing it changes at once. A change made from a stale copy is refused instead of overwriting someone else's.
- Package format 1.3: templates and themes that use or style the todo card need it.

## v0.9.59 (2026-12-15)

- Skyscape, a new dark theme, draws the sky over your home as it is right now with WebGPU: the sun and moon where they really are, stars, and the weather from your weather entity, from clouds to rain, snow, fog and lightning. Rain beads on the tops of cards and drips off their corners, and snow settles on them. Try other weather and hours under Settings › Appearance › Sky preview. Without WebGPU it falls back to a gradient for the hour and weather, and it holds still when your device asks for less motion.
- New Spotify plugin: what plays on your Spotify Connect devices, with album art, and with Spotify Premium play, pause, skip, seek, volume, shuffle, repeat, moving playback to another device, and a Play on Spotify page that searches and starts your playlists. It signs in to a Spotify developer app of your own.
- Media players from cloud services can show cover art: Runewatt fetches it only over HTTPS from hosts on the plugin's own approved list.
- Theme packs whose app themes draw the live sky need package format 1.2, so older Runewatt skips them instead of failing to install.

## v0.9.58 (2026-12-15)

- Plugin catalogs now list the manifest format each release needs, next to its plugin API. A release that needs a newer Runewatt is skipped and shown on the Plugins page as waiting for a Runewatt update, instead of failing to install.

## v0.9.57 (2026-12-15)

- Scenes suggests a Good night, Morning or Movie time scene made from what your home has; each opens in the editor to change before you save it.

## v0.9.56 (2026-12-15)

- Automations suggests a few first automations made from what your home has, like closing the shades at sunset or telling you when someone is at the door. Each opens in the editor to change before you save it.
- The Logbook folds a sensor that keeps going back and forth between two states into one line, which opens to show each change.
- Energy says which meters it found, or that nothing in your home counts energy yet and where to find a plugin that does.
- Dashboard cards in a narrower section keep their share of the row, and a button strip without a title is only as tall as its buttons.
- Plugin dashboard suggestions count devices, not each of their sensors.
- Text to speech, people, remotes, events and zones have proper type names in every language.
- Notification steps in an automation say what they send.

## v0.9.55 (2026-12-15)

- Cameras on the generated Home sit three to a row, and keep a landscape shape on a phone.
- Thermostat cards fit a phone: the pool and spa controls no longer spill off the edge.
- Home's "Lately" list lists each thing once, by its latest change, and wraps neatly on narrow screens.
- The weather card keeps its forecast right under today's weather.
- Logbook and History's time range no longer slides under the list on a phone.
- Installed plugin cards fit a phone screen.

## v0.9.54 (2026-12-14)

- The Home page lists speakers first, then TVs, then consoles and computers, ordered by what each is so a card never moves when it starts playing.
- A player that doesn't name what it's playing shows its app, or that it's playing, instead of "Unknown track".
- A row of buttons with no title sits in the middle of its card instead of at its foot.

## v0.9.53 (2026-12-14)

- When nothing is happening, Right now on the Home page lists the last few things that did, and when.
- Logbook cards leave out restarts, like the Logbook, and read their history in one request.
- A thermostat or heater with no temperature reading shows what it's set to instead of a dash.

## v0.9.52 (2026-12-14)

- History suggests where to start: an empty page offers temperatures, humidity, air quality, doors and windows, motion and presence, power use, or a room in one tap.
- The logbook leaves out restarts: something that's unavailable for a few minutes and comes back as it was is no longer listed; a real outage still is.

## v0.9.51 (2026-12-14)

- Plugin dashboard suggestions can lay their sections out room by room. Sonos and Google Cast suggest a Speakers tab, PowerView a Shades tab, Hue and Lutron a Lights tab, Kasa a Plugs tab with power use, and ecobee a Climate tab, each under Home › Suggestions.

## v0.9.50 (2026-12-14)

- The generated Home page is laid out from what the house has: what's happening now beside the weather, up to six cameras, the thermostats, a section for each room with two or more things to control, then speakers and TVs, lights, shades and switches. Sensors, settings and dead controls stay off it, and something with no room set that's named for one joins that room.
- Names keep their room when only a number would be left (Kitchen 1, not 1), and a word said twice at the start is said once (Pool Heater).

## v0.9.49 (2026-12-14)

- Live camera video over WebRTC now waits for the first picture: a connection that opens but shows nothing (a codec the browser can't play, media that doesn't get through) falls back to the stream over the Runewatt connection after 10 seconds instead of staying black.

## v0.9.48 (2026-12-14)

- The entity panel no longer runs off the right edge for entities with long ids (cameras, bridge sensors): the close button, history ranges and settings fit again.
- The panel's history keeps its readings on screen while it reloads, instead of flashing "No readings in this window".

## v0.9.47 (2026-12-14)

- Redfish 0.2.1: a BMC that is slow to list its network ports or event log no longer goes unavailable. Those extras are left out until the next inventory, and the server's power, sensors and controls keep working.

## v0.9.46 (2026-12-14)

- Speech services' entities (the bundled Pocket TTS among them) no longer read unavailable after a restart until they're first used: they show unknown, as they do before they've ever spoken, or the last time they were used.

## v0.9.45 (2026-12-14)

- Zigbee2MQTT's bridge entities (version, permit join, log level, restart) no longer sit at unknown. They read Zigbee2MQTT's private control topics, which only Runewatt hears, so they could never work; announcements of them left from before those topics were made private are now cleared when Zigbee2MQTT starts. Pairing and the bridge's status stay on the Radios page.

## v0.9.44 (2026-12-14)

- Server management (Redfish) 0.2.0 takes each BMC with its own address, user name, password and optional certificate fingerprint, so BMCs with different logins work side by side. A saved password stays with its BMC and is asked for again when the address or user name changes. Settings from before keep working: each saved address is read as its own BMC with the shared login until you add BMCs to the new list. The update asks once more for network access, now to the addresses in the list.
- Redfish no longer stops at a BMC that answers with a redirect ("answered HTTP 301"). It follows at most three, only to a Redfish address on the same BMC over HTTPS, and when a BMC refuses or ignores a request for all its servers at once, it reads them one at a time.
- Plugin settings can hold a list of devices, each with its own fields, added and removed in the settings form. Each entry's password is hidden like any other and kept while that entry's address and user stay the same. For plugin authors: a config schema may list flat objects, mark settings `deprecated`, and grant network access to `{config.<list>.<field>}`; servers older than 0.9.44 refuse a plugin that does.

## v0.9.43 (2026-12-14)

- Camera pictures no longer keep their plugin busy. Each picture asked the camera's plugin where to fetch it, so a dashboard of many cameras left the plugin refusing other work as busy. The answer is now reused for 30 seconds per camera, and asked again after a failed picture or when the camera's plugin changes.

## v0.9.42 (2026-12-14)

- UniFi Protect 0.2.2 suggests a Security dashboard under New dashboard: a big live view of the doorbell's camera beside snapshots of the other cameras, a list of the motion, people, vehicles, packages and rings happening right now, a logbook of the last day's detections and rings, then doors and windows, leaks and climate, floodlights and device health, with the alarm state and connection as badges at the top.
- Plugin dashboard suggestions can now show camera pictures, live lists, logbooks and glances instead of only tiles, feature one device bigger, pick entities by device class, and set columns, spans and badges. Existing suggestions are unchanged. The logbook says an event "rang" or what it saw instead of showing a timestamp.

## v0.9.41 (2026-12-14)

- The count of things that need a look, on the navigation, is readable in light themes: its figures are white on their dark amber and dark on the lighter amber of dark themes.

## v0.9.40 (2026-12-14)

- Settings › Logs keeps each message's time on one line: the time and level columns now fit the longest entry in the language shown, instead of a fixed width that pushed "PM" onto a line of its own.

## v0.9.39 (2026-12-14)

- UniFi Protect 0.2.1: camera pictures load again when the Protect account may not change cameras. Turning a camera's live stream on failed and took its snapshot with it, so camera cards stayed blank or frozen; the picture now shows and the log says once why there is no live video.

## v0.9.38 (2026-12-14)

- Test connection in a plugin's settings tries what you typed: unsaved settings are saved first (the button reads Save and test), also while the plugin still waits for setup, and the result shows under the button as Connection works or Connection failed with the reason. On a catalog card, Installed opens the plugin's settings, or the themes for a theme pack.

## v0.9.37 (2026-12-14)

- The warning about an untrusted proxy names the proxy's address in the sentence, and says where to add it.

## v0.9.36 (2026-12-14)

- Dependency updates: every compatible Rust and web update across the server, plugins and SDK, among them tokio, hyper, rustls 0.23.47 and mdns-sd. The web test runner moves to vitest 5 and the type checker to vue-tsc 3, clearing all npm audit findings in the development tools.

## v0.9.35 (2026-12-14)

- The Samsung TV plugin (0.2.9) is now just "Samsung TV", without "(local)".

## v0.9.34 (2026-12-14)

- Security: update the plugin runtime to wasmtime 51.0.1, fixing thirteen advisories, among them ways a plugin could crash the server or corrupt its memory, and missing Spectre guards. JSON parsing (serde_json 1.0.157) no longer overflows the stack on deeply nested input. CI now checks every dependency against the RustSec advisory database, so a known vulnerability blocks a release.

## v0.9.33 (2026-12-14)

- Four messages no longer show a long run of spaces mid-sentence: the untrusted-proxy warning and its hint in Settings › Home › Addresses, the prompt for a restore code when restoring a backup made elsewhere, and an MQTT discovery error.

## v0.9.32 (2026-12-14)

- Official plugins installed from the copies bundled with the server now show as verified builds. Their badge fell back to "Signed" because the bundled package is packaged apart from the online release; it now matches the release by its manifest, which is what the build attestation covers.

## v0.9.31 (2026-12-14)

- New Google Cast plugin: Chromecasts, Google TV, Nest speakers, Cast TVs and speaker groups as media players with what is playing, volume and playback control, and spoken announcements played on them.
- Plugins can ask to accept a device's replaced self-signed certificate (lan:tls:repin), shown as a permission; Google Cast uses it because Cast devices replace theirs every few days.

## v0.9.30 (2026-12-14)

- Picture sources: albums from the picture library, folders on the server, picture addresses, and the e-ink frames' photos.
- New Slideshow card, and screen mode: a dashboard can show one card full screen, for a wall tablet or a spare screen.
- E-ink frames can show any picture source.

## v0.9.29 (2026-12-14)

- Settings › Helpers no longer ignores a Save pressed right after making a helper, while the list was still reloading.

## v0.9.28 (2026-12-14)

- Samsung TV (local) 0.2.8 also finds TVs that only Runewatt's own network scan recognizes, such as Frame TVs that don't answer device searches; the update asks for one more permission.
- Plugins can ask for the devices Runewatt's network scan matched to them (runewatt:scan, permission lan:discover:hosts): only their own discovery patterns, only private addresses.

## v0.9.27 (2026-12-14)

- The bar over the dashboards no longer changes from one dashboard to the next: a dashboard's own theme no longer restyles the tabs, and the home dashboard's theme chooses tabs or a breadcrumb for every dashboard.

## v0.9.26 (2026-12-14)

- You can now add your own pictures to Image cards (choose a file, drag and drop, or paste); Runewatt re-encodes them safely, lists them under "Your pictures" beside theme-pack artwork, and lets you rename or remove them, saying first where a picture is still shown.

## v0.9.25 (2026-12-14)

- Installing a plugin is quicker: its package is downloaded once for the review sheet, the plan and the install, instead of three times.

## v0.9.24 (2026-12-14)

- Switches, check boxes, sliders, gauges and scrollbars now follow each theme and its palette; the separate accent color picker is gone, and Nightwire 0.6 adds glowing cyan controls and an Ultraviolet palette.

## v0.9.23 (2026-12-14)

- Hovering the rail or the settings list no longer nudges the page: the main area and the rail keep room for their scrollbars, and a check fails any hover style that changes layout.

## v0.9.22 (2026-12-14)

- UniFi Protect 0.2.0 signs in with a local account's username and password from UniFi Protect > People (an API key still works), with live events, snapshots and video streams over that session.

## v0.9.21 (2026-12-14)

- Plugins run again with process isolation on: the plugin process's sandbox stopped them at their first memory allocation since 0.9.10.

## v0.9.20 (2026-12-14)

- Voice settings: trying a sentence no longer moves the page. The last result stays, dimmed, until the next arrives, and the play button and its note keep one width whatever they say.

## v0.9.19 (2026-12-14)

- A plugin's sheet has one Save for its settings and permissions together, instead of a separate save for each next to a Done that saved nothing.

## v0.9.18 (2026-12-14)

- Official plugins installed from the catalog bundled with the server now show as verified builds from Runewatt's repository, instead of only signed by a trusted key.

## v0.9.17 (2026-12-14)

- Pick on a map now finds addresses and places through OpenStreetMap, shows a street map you can pinch or Ctrl/⌘-scroll to zoom right in on, and explains in a popup why this device's location couldn't be used. The server does the looking up, and Settings › Home › Maps and places turns it off.

## v0.9.16 (2026-12-14)

- Buttons that ask the server to do something now show a spinner the moment they're pressed and ignore repeat presses until the work is done: plugin approvals first, and everywhere else in the app too. Tiles waiting on a command show a ring around their icon.

## v0.9.15 (2026-12-14)

- Settings is ordered by what each page is for: This browser, Home (the home's own name and location first), Devices and plugins, Access, and System, with diagnostics no longer at the top.

## v0.9.14 (2026-12-14)

- Hana 0.4.1: the nav rail shows the plain mark again, without a "hana home" label under it.

## v0.9.13 (2026-12-14)

- Hue 0.7.3: an unpaired bridge asks for its link button in setup instead of logging a warning on every poll.

## v0.9.12 (2026-12-14)

- Settings › Voice: Try it plays the sentence out loud again, shows a bar while it plays with a Stop button, says when it's done or can't play, and lets you pick the voice. Push-to-talk's microphone works again too.

## v0.9.11 (2026-12-14)

- History over its size limit now loses only its oldest entries until it fits, instead of whole days at once, and a restart no longer briefly uses hundreds of megabytes doing it.

## v0.9.10 (2026-12-14)

- The server uses less memory and keeps up with more under sustained load: it now uses the mimalloc allocator, which hands freed memory back to the system.

## v0.9.9 (2026-12-14)

- Fixed: the live Logbook now always says which action turned something on or off; now and then it left that out.

## v0.9.8 (2026-12-14)

- New Logbook page: what changed in your home and what caused it, live as it happens. A new History page charts any entities, areas or devices over a chosen window, and the entity view now shows 24 hours, 7 days or 30 days.
- New alarm helper: make a home alarm from your own door, window and motion sensors, with a code, entry and exit delays, and a keypad panel. Codes are stored hashed, and repeated wrong codes lock the keypad for a while.
- Deleting an automation, script or scene can now be undone, and Recently deleted keeps it for 30 days. Duplicate makes a copy in one click.
- Automations, scripts and scenes can be edited as YAML, with mistakes shown by line and column. They warn when they target an area, device, floor or label that doesn't exist.
- Floors group your areas, and labels tag entities and devices. Automations, scripts and scenes can target either, and templates can look them up.
- Zones beyond home (work, school) in Settings › Zones. Time triggers can take their moment from a date and time helper or a timestamp sensor.
- Settings › Logs shows the server's recent messages live, with secrets removed. Settings › Health shows whether the server is well, and admins can restart Runewatt from there.
- The entities page can select several entities and change them together. Devices can be renamed and moved to another area from their page, and helpers can be changed after they're made.
- Quick actions (Ctrl+K) now finds automations, scripts, dashboards, areas, devices, helpers, plugins and every settings page.
- New plugins: Pushover, Gotify and Email (through your own mail server) for notifications, and OpenWrt and FRITZ!Box to tell who is home from your Wi-Fi (FRITZ!Box also shows internet status and can switch guest Wi-Fi).
- Samsung TV (local) now finds newer TVs, Frame TVs included, that it missed before. The update asks for one more network-search permission.
- X-Sense leak sensors now update within seconds over a live connection, with polling as a fallback. Plugins can keep WebSocket connections open to the internet hosts they're allowed to reach.
- On/off plugin settings are now switches with their name beside them, and UniFi Protect explains its stream setting more clearly.
- A plugin setting's help, such as where to get an API key, now stays visible while the setting is empty, and Save says which settings are still needed.
- New Calendar and Coming up dashboard cards. Calendar shows a month, week, day or list of your calendars, each in its own color. Coming up shows what's on now and next, the week ahead, then the big things further out (trips, all-day and multi-day plans), and the further away a day is, the bigger an event has to be to show.
- New Calendar feed (iCal) plugin: subscribe to any calendar's .ics or webcal address, with repeating events, exceptions and time zones handled. The address is kept secret.
- Plugin setup can now show numbered steps, a button to open the page where you get a key, and a QR code to open it on your phone. UniFi, UniFi Protect, Pushover, LG ThinQ, Miele and others use it, and a "How to get this" link sits under the key field.
- Dashboards can open with a welcome header, and two new cards: Climate (a thermostat's target and modes, or your indoor sensors together, with a comfort word) and Mood (a tile per home mode or scene). The Hana theme 0.4 uses them, with a breadcrumb top bar, a picture card instead of a background, and a dark twin, Hana night.
- Gauge cards can draw ticks, LED segments or a bar, warn in amber and red when a reading runs low or high, and take a device's own color. The Nightwire theme 0.5 uses LED segments, a HUD frame over its picture, ruled section headings and staggered cut corners.
- Everything added lately, from History, Logbook and Zones to floors, labels and the calendar cards, is now translated into all 20 of the app's other languages.
- Fixed: a request could occasionally be refused when one device had many connections open to Runewatt; it now waits its turn.

## v0.9.7 (2026-12-13)

- New X-Sense plugin for X-Sense Wi-Fi water leak detectors (the SWS54 kit): a leak sensor, battery, signal and online state for each detector, the base station's connection, and buttons to self-test a detector or silence its alarm.
- Buttons cards can show scenes and scripts as big tiles with a short line under each. Shipboard, Nightwire and Hana use them.
- Themes can set captions and tile codes in a monospaced face (Nightwire uses IBM Plex Mono), and rows of keys in a soft pill-shaped track (Hana does).
- Themes can add a brand to the side rail, a subtitle under dashboard names, and a color for words you pick from a dashboard's name. Hana and Nightwire use them.
- The dashboard theme editor now sets fonts for headings, text, numbers and captions, including a theme pack's own fonts, plus corner, button and status dot shapes.

## v0.9.6 (2026-12-13)

- Image cards can show a theme pack's own artwork as a framed hero with a title and subtitle. Hana, Nightwire and Shipboard start their dashboards with one, and Shipboard adds a Bridge dashboard around a deck plan.
- Dashboard themes from theme packs can use the pack's own fonts and cut corners. Hana and Nightwire's dashboards now do.
- Themes can give neighboring cards different edge colors. Shipboard and Nightwire now do.

## v0.9.5 (2026-12-13)

- Cassette Futurism goes flat: a civic-retro office look with ruled dials, joined key banks, amber readout windows, stepped level bars, bar charts and small code tags on tiles.
- Three new theme packs: Shipboard (a pastel console with a framed navigation rail), Nightwire (a cyberpunk terminal with cut-corner panels and a neon city behind the page) and Hana (a cozy anime slice-of-life look with a sunlit apartment behind the page).
- Theme packs can now shape tile widgets (dials, key banks, bar sliders, step or bar charts, code tags), set readout windows and caption labels, frame the navigation rail in color blocks, cut panel corners, color card edges, and lay artwork over the whole page under a veil.
- Browse lists plugins other people publish on GitHub, checked automatically every day, with their stars, downloads and release date, and flags forks, archived repositories and look-alike names. The made-up install counts are gone.
- Pages tell the browser not to look up the addresses of links ahead of a click, so a link a plugin shows can't send anything out unless you follow it.

## v0.9.4 (2026-12-13)

- Plugin updates that need your OK now show on the plugin's card, in a banner and on the Plugins badge, with a review that explains what the update adds and installs it once you approve. Not now stops the reminder until the next release.
- Plugin settings come in the order the plugin declares them, each with a plain name, with poll intervals and timeouts tucked under Advanced.
- OneDrive, Google Drive and Plex sign in with a code: the setup shows the code, the address and a QR code, and turns to Connected by itself.
- Plugins that are missing a key or password, or whose sign-in was refused, now show "Needs setup" with what to fix instead of failing to start, and try again when you save their settings.

## v0.9.3 (2026-12-13)

- Farmhouse Modern is calmer: quieter text, an olive block for the selected page, soft light chips, and temperature badges on area photos. The alarm panel's code field now matches other inputs, and theme packs can set text weights, heading icons and their own selected fills.

## v0.9.2 (2026-12-13)

- New Farmhouse Modern theme pack: warm cream and olive with serif headings over a clean sans, light and night modes, soft plaster texture and photo-framed room cards. Theme packs can now tile a texture of their own over the page.

## v0.9.1 (2026-12-13)

- Give each area a photo in Settings › Areas: area cards show it, and themes decide how it is framed (a band across the top or a picture behind the text, flush, inset or arched, with a shade or tint for readable text).

## v0.9.0 (2026-12-13)

- Runewatt 0.9 gathers a big round of work: new Twinkly, Redfish server management, UniFi Protect and Night sky forecast plugins, better discovery of what is on your network, theme packs with their own fonts and shapes, and a compact Updates panel with a daily check and Check now.
- New Night sky forecast plugin: scores tonight and the next nights for stargazing and astrophotography from cloud cover, the Moon and darkness, with the best window to set up. Uses Open-Meteo for free, or your own meteoblue key.

## v0.8.133 (2026-12-13)

- Official plugins installed from an earlier Runewatt release update by themselves again after Runewatt updates itself, instead of all waiting for review.

## v0.8.132 (2026-12-13)

- Settings › Server › Updates is one compact panel: what's out, Check now, when Runewatt updates itself, whether official plugins do, and what the last check did with each plugin. About shows whether Runewatt is up to date, with Check now.

## v0.8.131 (2026-12-13)

- Theme packs can carry their own fonts, and a theme can make pills and dots follow its corners instead of turning round. Cassette Futurism 0.2.0 sets Putty in Michroma over Saira and CRT in IBM Plex Mono, with beveled pills and square lights; Bauhaus, Swiss, Teletext, Deco and Letterpress 0.2.0 take their own corners too. Where a browser lacks corner shapes, beveled and notched corners fall back to a smaller radius instead of a round one.

## v0.8.130 (2026-12-13)

- New UniFi Protect plugin: cameras with snapshots and live video, motion and smart detections, doorbell rings as automation triggers, and floodlights, sensors and chimes. Suggestions for different apps on one console now show side by side.

## v0.8.129 (2026-12-13)

- New Server management (Redfish) plugin: a server's power state, health, temperatures, fans and power draw from its BMC, with power on, shutdown and restart buttons. SSDP answers with a newer minor version of the target now match.

## v0.8.128 (2026-12-13)

- New Twinkly plugin: turn Twinkly lights on and off, set brightness and color, and play their movies and effects.

## v0.8.127 (2026-12-13)

- Discovery finds more devices: mDNS patterns also match services seen by the network scan, plugins can name a JSON web API to look for, Twinkly lights are probed for, and Elgato lights are also found through their accessory-info API (Elgato 0.1.1).

## v0.8.126 (2026-12-13)

- Check now and the Updates panel say what happened to each plugin update: updated, waiting for your review and why, or failed.

## v0.8.125 (2026-12-13)

- Runewatt checks the catalog for updates once a day instead of every six hours, and Settings › Server › Updates shows what's running, what's out and when it last looked, with Check now to look right away.

## v0.8.124 (2026-12-13)

- Samsung TV 0.2.5 finds every TV on the network (or takes more addresses), pairs each one separately, follows TVs to new addresses, wakes each TV with its own MAC, and joins each TV with the same TV other plugins found.

## v0.8.123 (2026-12-13)

- New Cassette Futurism theme pack: a Putty light version and a CRT dark version of a chunky analog control-panel look.

## v0.8.122 (2026-12-13)

- Deco, Bauhaus, Letterpress, Teletext, Memphis, Atomic, Millennium, Cottage, Swiss, Diner and Solarpunk are now theme packs. If you were using one, Runewatt installs it for you, even offline, and shows a similar built-in theme until it arrives.

## v0.8.121 (2026-12-13)

- Theme packs can now restyle the whole app, not just dashboards, and themes get a racing-stripe backdrop.

## v0.8.120 (2026-12-13)

- Automations, scripts, dashboards and links that use a device's old id keep working after Runewatt joins it with the same device from another plugin, and after you separate them again.

## v0.8.119 (2026-12-13)

- Philips Hue 0.7.1: the bridge joins the same bridge seen by other plugins; its lights never do.

## v0.8.118 (2026-12-13)

- Roku 0.1.1: Roku devices join the same TV or player found by other plugins.

## v0.8.117 (2026-12-13)

- Sonos 0.1.2: speakers join the same speaker found by other plugins.

## v0.8.116 (2026-12-13)

- A device several plugins found says which plugins it comes from on its page, and can show only one plugin's entities or separate them again.

## v0.8.115 (2026-12-13)

- When two plugins find the same device on your network, Runewatt makes it one device, matched by the hardware address it sees at the device's IP.

## v0.8.114 (2026-12-13)

- Found on your network suggests one plugin per device: nothing more for a device an installed plugin already covers, and a device's own plugin instead of a general one like HomeKit.

## v0.8.113 (2026-12-13)

- ONVIF 0.1.1 is no longer suggested for cameras that have a plugin of their own.

## v0.8.112 (2026-12-13)

- HomeKit controller 0.1.1 is no longer suggested for devices that have a plugin of their own.

## v0.8.111 (2026-12-13)

- Lutron Caséta 0.1.1 is suggested for a Smart Bridge that announces itself only over HomeKit.

## v0.8.110 (2026-12-13)

- Plugins can say they reach many makers' devices through a shared protocol, so a plugin made for the device is suggested first.

## v0.8.109 (2026-12-13)

- The Frame gallery shows each TV's pairing state with a Pair button and what to do on the TV, lists every Samsung TV, and switches to another TV's art in one click.

## v0.8.108 (2026-12-13)

- Samsung TV 0.2.4: each TV says whether it is paired, waiting for Allow, turned Runewatt away, unreachable or not a Frame, and gallery requests on an unpaired TV say how to pair it.

## v0.8.107 (2026-12-13)

- Plugins page: Installed has Plugins and Themes underneath with their counts, like Browse.

## v0.8.106 (2026-12-13)

- Plugins in the navigation shows how many plugins need you, waiting to be set up or stopped. A plugin missing its settings reads Needs setup and names what to enter, instead of Crashed.

## v0.8.105 (2026-12-13)

- ecobee 0.1.2: with no account entered, it says it's not set up yet instead of reporting an internal error.

## v0.8.104 (2026-12-13)

- A plugin waiting for setup, or one whose regular update keeps failing the same way, is logged once instead of every few seconds; one installed without its settings is logged as waiting for setup, not as an error.

## v0.8.103 (2026-12-13)

- Sonos 0.1.1: a home theater's sub and surround speakers are no longer added as players that fail every few seconds, and a player that stops answering is logged once.

## v0.8.102 (2026-12-13)

- A plugin stopped for using too much memory in the separate plugin process now says so in plain words in the server log too.

## v0.8.101 (2026-12-13)

- Importing from Home Assistant now refuses oversized or overly many files with a clear message.

## v0.8.100 (2026-12-13)

- Security: a token can no longer group in a speaker it isn't allowed to see.

## v0.8.99 (2026-12-13)

- Security: a limited token no longer sees code cards about entities it can't read.

## v0.8.98 (2026-12-13)

- Security: a limited token now sees only the energy meters it's allowed to read.

## v0.8.97 (2026-12-13)

- Security: a plugin can keep at most 1024 remembered device certificates; past that it can't connect to new secure devices, and the ones it knows keep working.

## v0.8.96 (2026-12-13)

- Security: a plugin can no longer take over another plugin's services: each service domain belongs to the plugin installed first, and Runewatt's own plugins keep theirs.

## v0.8.95 (2026-12-13)

- Security: a client that sends a request body very slowly is now cut off, and one address can no longer take up every connection.

## v0.8.94 (2026-12-13)

- Idle 0.3 plugins no longer wake ten times a second to top up their CPU budget.

## v0.8.93 (2026-12-13)

- A page left open across an update now reloads itself once if a file of its old version is gone, instead of failing to load a page, language or picture.

## v0.8.92 (2026-12-13)

- Installing or updating the app downloads about 0.7 MB instead of 5.4 MB; languages, the demo, icon catalogs and theme fonts download when first used and still work offline afterward.

## v0.8.91 (2026-12-13)

- Listeners for one kind of event (plugins, WebSocket subscriptions, sun, registry) are no longer woken by every state change.

## v0.8.90 (2026-12-13)

- Automations no longer wake every second: time and `for:` triggers fire right on their moment, and an idle server stays idle.

## v0.8.89 (2026-12-13)

- Plugins start faster after a restart: their compiled code is kept on disk, checked against tampering, and never included in backups.

## v0.8.88 (2026-12-13)

- Security: person/list shows a limited token only the people whose entities it may read.

## v0.8.87 (2026-12-13)

- Security: plugins that ask to call scenes, scripts, automations, shell commands or Python scripts are shown as high risk at install.

## v0.8.86 (2026-12-13)

- Plugins: a device's model id, serial number and parent are held to the 255-character limit like its other fields.

## v0.8.85 (2026-12-13)

- Security: webhook ids no automation uses are answered and forgotten, so random ids can't grow the call limiter.

## v0.8.84 (2026-12-13)

- Security: chunked HTTP replies from LAN devices are decoded as they arrive, with checked chunk sizes, so a bad size can't crash the plugin host.

## v0.8.83 (2026-12-13)

- Security: a plugin's read-until on a LAN connection now gathers at most 1 MiB.

## v0.8.82 (2026-12-13)

- Security: adding, renaming or removing a passkey needs a password or passkey sign-in (or a full admin token), not a narrow token.

## v0.8.81 (2026-12-13)

- Security: media cover art checks the player's plugin before handing out a stored picture.

## v0.8.80 (2026-12-13)

- Security: with plugins on, every camera's video and snapshot addresses are checked against its owner's LAN grants.

## v0.8.79 (2026-12-13)

- Security: e-ink frame requests are rate-limited per address, and a screen is drawn again only when it changes.

## v0.8.78 (2026-12-13)

- Security: installing a plugin package signed by a different signer over a signed install now needs your acceptance and shows as high risk. Auto-update never accepts it.

## v0.8.77 (2026-12-13)

- Security: each MQTT client gets a 256 KiB budget for subscriptions and one 16 MiB budget for queued messages.

## v0.8.76 (2026-12-13)

- The MQTT broker reads packets in place, so a burst of small packets no longer takes quadratic time.

## v0.8.75 (2026-12-13)

- The MQTT broker writes retained values without holding its main lock, so a slow disk no longer stalls every client.

## v0.8.74 (2026-12-13)

- Security: only the radio program (Zigbee2MQTT, Z-Wave JS UI) may publish its own status topics on the built-in MQTT broker.

## v0.8.73 (2026-12-13)

- Backups leave out downloaded releases, and restores skip them in older backups.

## v0.8.72 (2026-12-13)

- A stable server never updates itself to a prerelease.

## v0.8.71 (2026-12-13)

- Official plugins auto-update only from Runewatt's own catalogs, so another catalog's listing can't hold one back.

## v0.8.70 (2026-12-13)

- Security: a plugin update that changes a setting's default behind a network or LAN grant now asks for review, and auto-update holds it.

## v0.8.69 (2026-12-13)

- On touch screens, small controls (tile chevrons, cover buttons, chips, tabs, switches, thermostat modes) get finger-sized hit areas.

## v0.8.68 (2026-12-13)

- Each notification's Dismiss now looks like a button.

## v0.8.67 (2026-12-13)

- Tiles and theme cards are named by what they show, then what tapping does, so screen readers and voice control match the screen.

## v0.8.66 (2026-12-13)

- Demo: edits are credited to the demo's signed-in account instead of "You".

## v0.8.65 (2026-12-13)

- The automation editor's Save as pending is now Save as draft, the same word used everywhere else.

## v0.8.64 (2026-12-13)

- The separate plugin process card now describes memory use in plain words, in MB like the plugin cards.

## v0.8.63 (2026-12-13)

- The Entities page now explains what an entity is, and the Binary sensor filter reads On/off sensor.

## v0.8.62 (2026-12-13)

- Teletext theme: media card titles are set a size up.

## v0.8.61 (2026-12-13)

- Plugins on a phone: all four tabs show (wrapping to a second row when needed), and Look again stays beside its heading.

## v0.8.60 (2026-12-13)

- Editors: the When it's already running choice now shows its whole wording.

## v0.8.59 (2026-12-13)

- The notifications and news buttons are now named by their visible text, so voice control can find them.

## v0.8.58 (2026-12-13)

- Status pills, badges, entity ids and filter chips now have readable text contrast in every theme.

## v0.8.57 (2026-12-13)

- Teletext theme: small numbers are set a size up so they're easier to read.

## v0.8.56 (2026-12-13)

- Settings on a phone: more room between the find box and the page heading.

## v0.8.55 (2026-12-13)

- Demo: on phones, the Demo house button sits below each page's last row instead of over it.

## v0.8.54 (2026-12-13)

- Sensor tile names get two lines on phones, like the other tiles.

## v0.8.53 (2026-12-13)

- Demo: the first notification explains notifications without naming a service.

## v0.8.52 (2026-12-13)

- The Plugins page now says what plugins do in plain words, and a catalog that couldn't be refreshed says so.

## v0.8.51 (2026-12-13)

- Editors: the name at the top now looks editable, and fields that share a row line up.

## v0.8.50 (2026-12-13)

- Automation editor on a phone: an open step keeps its sentence readable, with its buttons on a row below.

## v0.8.49 (2026-12-13)

- Diner theme: numbers and the degree sign use a bold italic sans, so 20.6° no longer reads like 20.6º.

## v0.8.48 (2026-12-13)

- Template cards wake only when a render is due instead of once a second each.

## v0.8.47 (2026-12-13)

- Upgrading a plugin now frees the old version's compiled code instead of keeping it until a restart.

## v0.8.46 (2026-12-13)

- Template sensors and groups no longer wake the server every second: they sleep until the minute turns or a held-back update is due. Time-based templates now update right on the minute.

## v0.8.45 (2026-12-13)

- Open app tabs and the history recorder read state changes in place instead of copying each one first.

## v0.8.44 (2026-12-13)

- The demo's made-up home loads only when the demo opens: the main script every real session downloads is about 270 KB smaller.

## v0.8.43 (2026-12-13)

- Web builds include brotli and gzip copies of their scripts, styles and page, so the server never compresses them per request.

## v0.8.42 (2026-12-13)

- The web app is served compressed (brotli or gzip) when the browser accepts it: the main script drops from 1.18 MB to about 316 KB.

## v0.8.41 (2026-12-13)

- A device re-reporting unchanged values no longer copies its whole state, and the event about it is built only when someone is listening.

## v0.8.40 (2026-12-13)

- The MQTT broker no longer writes to disk when a device republishes the same retained value. Devices do this all the time, so this saves many disk writes, which matters on SD cards.

## v0.8.39 (2026-12-13)

- The Docker build no longer needs CMake, now that nothing builds a C crypto library.

## v0.8.38 (2026-12-13)

- Plugin signature checks (Sigstore) now use pure-Rust crypto. Signatures it can't check are refused, never passed.

## v0.8.37 (2026-12-13)

- Camera video calls (WebRTC) no longer use a C crypto library: their certificate is now made in Rust.

## v0.8.36 (2026-12-13)

- The Docker image builds for arm64 again: 0.8.35's image failed to link the speech helper there, so 0.8.35 was never published. This release carries everything from 0.8.24 to 0.8.35.

## v0.8.35 (2026-12-13)

- Spoken answers now come from our own fork of Pocket TTS, which reads its tokenizer in Rust: the speech helper no longer needs a C++ library, and the image no longer installs one.

## v0.8.34 (2026-12-13)

- Security: a map card's person pictures must be paths on the home's own server.

## v0.8.33 (2026-12-13)

- Answers from e-ink displays, Tasmota devices and radio pages are read with a running size cap, so a misbehaving device can't make the server buffer an endless reply.

## v0.8.32 (2026-12-13)

- Upgrading a plugin you turned off keeps it turned off.

## v0.8.31 (2026-12-13)

- Security: a push notification address must have a plain host name (letters, digits, dots and dashes).

## v0.8.30 (2026-12-13)

- Security: tapping a notification only ever opens a page of the app, never another site.

## v0.8.29 (2026-12-13)

- Security: restoring a backup without its code now requires the exact file this server made; the server remembers each backup's fingerprint, not just its name.

## v0.8.28 (2026-12-13)

- A radio program (Zigbee2MQTT or Z-Wave JS UI) can still connect to the built-in MQTT broker when it is full of other clients.

## v0.8.27 (2026-12-13)

- The built-in MQTT broker limits how many filters one SUBSCRIBE can carry, and a repeated filter replays retained messages only once.

## v0.8.26 (2026-12-13)

- Security: Zigbee2MQTT's log topic is reserved for the radio program, like its other bridge topics.

## v0.8.25 (2026-12-13)

- Security: the built-in MQTT broker's reserved radio topics now also cover copies nested inside other topics, so a plugin can't reach Zigbee2MQTT's request topics by prefixing them.

## v0.8.24 (2026-12-13)

- Three more themes with a look of their own: Swiss (heavy black type and red on a strict column grid), Diner (script signs, chrome trim and a checkered floor) and Solarpunk (leaf-shaped cards over sunlit honeycomb). Themes can now also change the keyboard focus ring and how heavy icons are drawn.

## v0.8.23 (2026-12-13)

- The server no longer builds two C libraries it never used (zstd and Intel's profiling hooks), which came along with the plugin engine's defaults.

## v0.8.22 (2026-12-13)

- Long labels in the side rail, such as Notifications, now shrink to fit instead of breaking mid-word.

## v0.8.21 (2026-12-13)

- Eight themes in real period styles: Art Deco, Bauhaus, Letterpress, Teletext, Memphis, Atomic Age, Millennium and Cottage. Each brings its own type, corners, shadows and backdrop, not just new colors.

## v0.8.20 (2026-12-12)

- Every theme has new palettes, 30 in all, from jewel-toned darks (Garnet, Velvet, Sapphire) to seasonal ones (Hearth, Bloom, Citrus), candy brights (Bubblegum, Acid, Flamingo) and new terminal glows (Amber, Ice, Plasma). Palette swatches in Appearance now wrap into rows.
- The MQTT plugin names Z-Wave devices nobody named after their model, such as "Range Extender 6" instead of "nodeID_8".

## v0.8.19 (2026-12-12)

- The Zigbee2MQTT Bridge device no longer shows version, permit join, restart and log level entities that were stuck at unknown. They used topics only Runewatt can read, because those topics can carry the Zigbee network key. The Radios page does all of those jobs.

## v0.8.18 (2026-12-12)

- Plugins can now set up as many as 24 rooms instead of 8, so a whole-home audio system with a speaker in each room gets all of its rooms, not just the first eight.

## v0.8.17 (2026-12-12)

- Renaming a device now renames the entities named after it, so a Z-Wave stick you called "Z-Wave USB Stick" no longer shows its switch as "nodeID_1 switch". An entity you named yourself keeps its name.

## v0.8.16 (2026-12-12)

- A plugin can reach a server on the machine Runewatt runs on, such as Plex on the same home server, when you type that machine's address into the plugin's settings. It still can't through a network range or an address it found by itself, and never through loopback, as with the router.

## v0.8.15 (2026-12-12)

- More plugins are suggested for what is on your network: ecobee thermostats, Miele appliances, JVC projectors, UniFi gateways and SofaBaton hubs, and Samsung TVs and game consoles even while they sleep (ecobee 0.1.1, Miele 0.2.1, JVC Projector 0.1.1, UniFi 0.3.1, SofaBaton 0.1.2, Samsung TV 0.2.3, Consoles 0.2.1). These plugin versions need Runewatt 0.8.14 or newer.

## v0.8.14 (2026-12-12)

- Found on your network now suggests plugins for devices that announce nothing, by their names on the network and the makers of their network cards: a Miele appliance, a JVC projector, a UniFi gateway. The server lists the network on its own every few hours for this. Plugin manifests can add new kinds of discovery pattern without older servers refusing them, from this version on.

## v0.8.13 (2026-12-12)

- Discovery finds game consoles, gaming PCs and TP-Link Kasa devices on hosts with Docker networks or a VPN. Broadcasts now also go to each home network's own broadcast address, and the console and Kasa probes ask every known neighbor directly, as the network inventory already did.

## v0.8.12 (2026-12-12)

- Runewatt can update itself without a new Docker image. Turn on Settings › Server › Updates and the server downloads each new release's server, web app and bundled plugins into the config folder, checks them against the signed catalog, and restarts into them, right away or at an hour you pick. The image's server starts first and runs the newer one in its place, never as root. A release that doesn't stay up is set aside and the image's version runs again; turning updates off or pulling a newer image does the same. The audit log notes each download and setback. Releases now include a small update archive for each platform.

## v0.8.11 (2026-12-12)

- The audit log names Runewatt's previous version correctly after a plugin updated itself. A start could log Runewatt as updated from the plugin's version number.

## v0.8.10 (2026-12-12)

- Official plugins update by themselves. When Runewatt's catalog check finds a newer release of an installed plugin signed by Runewatt's own keys, and that release asks for no permission beyond what was already granted, it is installed and reloaded without waiting for anyone. Releases that ask for more, plugins installed from GitHub and anything signed by another key still wait for review. Each update is recorded in the audit log. Turn it off under Settings › Plugins › Catalog.

## v0.8.9 (2026-12-12)

- Add an audit log. Every settings change through the app, the REST API or MCP is recorded with who made it, how, whether it worked and which fields it touched, never the values, so passwords and keys stay out. Each start and version update is recorded too. Admins see it under Settings › Audit log; tokens see their own changes. Audit entries are kept for 400 days.

## v0.8.8 (2026-12-12)

- Awair 0.1.1 explains how to turn on the Local API. Monitors ship with it off and refuse connections, so the plugin's setup status now names each monitor that isn't answering and gives the Awair Home app steps. Test connection looks for monitors again.

## v0.8.7 (2026-12-12)

- Open-Meteo 0.1.1 accepts the API's "mp/h" label for mph wind. Forecasts in mph previously failed the unit check and the weather stayed unavailable.

## v0.8.6 (2026-12-12)

- Add a bounded scoped-UDP inbox and a callback-driven task to the plugin SDK, the generic halves of the Matter transport adapter. Waiting and receiving are cancel-safe, and a per-callback budget keeps a flood from monopolizing a plugin. CI now runs the SDK unit tests.

## v0.8.5 (2026-12-12)

- Add scoped IPv6 mDNS discovery to `runewatt:udp@0.3.0`. Answers return IPv6 endpoints with interface scope, SRV port and TXT data under the existing `lan:discover:mdns` grant and budget. Discovered endpoints authorize IPv6 sends to exactly that scope and port, and never widen other transports.

## v0.8.4 (2026-12-12)

- Add scoped IPv6 UDP unicast for Wasm plugins (`runewatt:udp@0.3.0`), the first step of the Wasm Matter transport. Endpoints carry their interface scope; existing `lan:udp` grants authorize exact scoped identities, and link-local needs a nonzero scope. Mapped, public, loopback, self and multicast destinations are refused. Sends are capped at 1232 bytes and receives at 2048 bytes, and only contacted, still-authorized peers are delivered. Older LAN agents reject the request.

## v0.8.3 (2026-12-12)

- One search on the Plugins page now filters installed plugins, the catalog and the network together, with matching counts on every tab. The network tab can clear its filters and keeps a selected kind reachable when nothing matches; replies to superseded searches are ignored.

## v0.8.2 (2026-12-12)

- Keep the bottom navigation clear of browser link previews on phones.

## v0.8.1 (2026-12-12)

- SmartThings 0.4.0 offers named device selection and refreshes complete device inventories on connection, testing and periodic polling. Valid snapshots reconcile components and capabilities while preserving stable IDs; incomplete inventories keep existing entries unavailable instead of removing them.
- Hue 0.7.0 adds explicit MotionAware area creation, updates and deletion. Actions recheck bridge and participant identity, protect referenced automations and reconcile uncertain responses without automatically repeating writes. Physical Bridge Pro verification remains open.
- Matrix 0.4.0 sends encrypted notifications entirely inside Wasm using vodozemac, with dedicated-device password sign-in or token setup, explicit recipient fingerprint approval, persistent sessions, rotation and recovery. Encrypted rooms never fall back to plaintext. Live homeserver/client verification remains open.
- Synchronize the MQTT remote-action integration test with subscription acknowledgments before publishing one-shot events, fixing a release-CI race without extending timeouts.
- Keep native Matter integration Wasm-only. Remove the proposed native runtime service pack and record verified rs-matter compilation and execution in the plugin host; device commissioning and transport integration remain unfinished.

## v0.8.0 (2026-12-12)

- MQTT 0.56.0 restores optimistic date, time and datetime settings after reconnects and restarts without replaying commands. Recovery remains scoped to the discovery configuration and preserves canonical UTC values.
- Setup can offer named discovered choices while keeping manual entry and unsaved edits. iAqualink 0.2.0 uses this for named pool systems, requires an explicit selection for multiple systems, and recovers from connection and authorization errors through normal setup.
- UniFi 0.3.0 adds power-cycle buttons for reported PoE ports. Each action rechecks the device identity and current port capabilities before sending a single request.
- Miele 0.2.0 adds bounded live event streaming with polling recovery and reported cycle-completion events. Initial snapshots, interrupted cycles and reconnections do not generate completion notifications.
- Add instance-owned HTTP response streams and scoped multicast reply receivers to the plugin transport. xTool discovery uses bounded probes and live identity checks, with named choices that expire; the monitor remains withheld from the normal catalog pending physical P2/P2S verification.
- Update the SmartThings regression test to check the current setup flow. Provider fixtures and packaged-server checks do not replace household account or hardware verification.

## v0.7.80 (2026-12-12)

- Clean up laptop layouts: separate People/presence headings from their actions, shorten presence help, adapt token details to the available width, and keep navigation, area fields and energy totals within their containers. Check 24 demo screens at standard and narrow laptop sizes, including larger text, plus phone and side-panel checks.
- MQTT 0.55.0 preserves optimistic siren state, typed tones, volume and duration across reconnects and restarts without replaying sound commands. Recovery tests include the real server and built-in broker.
- Add Miele cloud monitoring to the catalog with modern/legacy sign-in, protected callback handoff, device selection, grouped readings, refresh and outage recovery. Only reported appliance status, program, phase, remaining time, door and alerts are exposed.
- Add LG ThinQ laundry monitoring to the catalog with personal-token/country setup, profile-backed washer/dryer and multi-section readings, reported durations/errors, device grouping and bounded recovery. Preserve entity identity when the model profile changes shape. Updates use polling; cloud push and household verification remain open.
- SmartThings 0.3.0 monitors named appliance components, corrects oven states, and handles startup/outage recovery. Normal setup now provides sign-in and connection testing using the correct OAuth endpoints, expiring callback state and credential-bound rotating tokens. Existing advanced code-completion calls remain available.
- Extend the source-only xTool monitor with reported peripherals, temperatures and alarms; fix V2 temperature units and queued live updates. Add a source-only Sub-Zero/Wolf/Cove monitor with ordinary email/password/SMS sign-in and fixed read-only requests. Both remain withheld from normal browsing for their documented discovery, login-challenge and household-verification gaps.
- Protocol, setup, packaged-server and automation tests distinguish explicit completion from outages, missing reports and countdown estimates. Real household accounts and appliances have not been verified by these fixtures.

## v0.7.28 (2026-12-11)

### Calendar retrieval foundation

- Add Open-Meteo to the official publisher key's exact package scopes, fixing the release validation failure from v0.7.27. The key remains restricted to named official packages.
- Register `calendar.get_events` for calendar providers and merge all requested calendars. Missing providers, failed calls, malformed events and excessive responses fail explicitly instead of returning an incomplete agenda. Providers receive only their own targets.
- Add readable-calendar listing and event-range REST endpoints with per-entity scope checks. Read-only tokens can read their calendars without gaining arbitrary action permissions; unavailable providers return 503 and private provider errors stay out of responses.
- Normalize offset/local timestamps, reject ambiguous daylight-saving times without an offset, preserve exclusive all-day dates and sort overlapping events. Bound ranges and response sizes without silent truncation. Protocol/error-path tests and real-server permission tests cover the contract.
- A bundled calendar provider is still pending. CalDAV setup/discovery, recurrence expansion and provider-driven trigger verification remain on the completion backlog.

## v0.7.27 (2026-12-11)

### Weather forecasts with working setup

- Add the official Open-Meteo integration: location setup, current model weather, seven daily forecasts and up to 48 hourly forecasts. Personal home automation uses the free API without an account; optional paid keys use the customer endpoint.
- Forecasts refresh about hourly, persist across restarts and respect provider retry deadlines. Invalid responses preserve usable readings with a warning; readings older than six hours become unavailable. Full-size responses fit the host's attribute limit.
- Weather cards show provider/license links and stale/refresh warnings, preserve daily calendar labels across browser time zones, and avoid displaying missing temperatures as zero or NaN. E-ink weather summaries include provider credit. Temperatures follow home units; wind and precipitation units are configurable.
- Verify the real Wasm plugin with protocol/error-path fixtures and a live free-endpoint check using Berlin example coordinates. Real-server tests cover cached forecast subscriptions in Fahrenheit, secret preservation and independent permission choices. Paid-account verification remains outstanding.

## v0.7.26 (2026-12-11)

### MQTT device template compatibility

- MQTT package 0.11.0 supports the presence guards emitted by current Zigbee2MQTT discovery, nested if/else blocks and defined checks. Partial updates preserve other readings and their expiry deadlines, including valid zero/false values and explicit empty text.
- Unsupported or malformed templates appear in entity attributes before the first reading, including action templates on remote event entities. Corrected discovery clears the diagnostics. Template work, nesting, input and output are bounded; invalid numeric conversions preserve readings instead of inventing zero.
- Command templates no longer fall back to raw device values on failure. Cover position variables and brightness, color-temperature, fan-percentage and climate-mode command templates are honored, including discovery abbreviations.
- Synthetic fixtures reviewed against pinned Zigbee2MQTT, ESPHome and Tasmota generators exercise readings, commands, updates, reconnects and removal. They do not replace live-device verification or claim support for every ecosystem feature. Improve ntfy hosted-test failure diagnostics after an intermittent release-test failure.

## v0.7.25 (2026-12-11)

### MQTT discovery details and stale readings

- MQTT package 0.10.0 adds JSON attribute topics and templates, including `tojson`, shared state/detail topics, wildcard filters and bounded snapshots. Invalid details preserve the last valid snapshot; payloads cannot replace entity identity or configured capabilities.
- Sensors and binary sensors honor `expire_after`; binary sensors also honor `off_delay`. Repeated valid readings refresh their deadlines. Attribute and availability messages cannot revive an expired reading, and an automatic OFF cannot extend its lifetime.
- Protocol tests cover malformed data, limits, repeated readings, configuration edits, removal and reconnects. A real-server test checks attributes against production memory limits and verifies expiry/recovery through the built-in broker. Retained readings start a new expiry period when received; reading age is not persisted across restarts.
- Update the server import regression test for the QoS 1/2 support added in v0.7.23: valid levels remain preserved and disabled on import; invalid levels remain disabled drafts.

## v0.7.24 (2026-12-11)

### Built-in MQTT delivery quality

- The built-in broker now grants and delivers QoS 0, 1 and 2. Shared subscriptions use their highest matching level, capped by the publisher's level. Retained messages and wills preserve that level; subscription edits take effect without duplicate deliveries from overlapping filters.
- QoS 1/2 deliveries complete their acknowledgment handshakes, with duplicate handling and packet-ID reuse. Large retained bursts flow through a bounded delivery window. Full reliable-delivery queues and 60-second acknowledgment timeouts close the affected connection, including clients that keep sending pings.
- Protocol tests cover every publisher/subscriber level combination, 1,500-message retained bursts, queue limits, reconnects, malformed packets, legacy MQTT flags and protected radio topics. The real-server test sends commands and triggers at all three levels through the Wasm plugin and a TCP device.
- Sessions remain tied to their connection: there is no replay of unacknowledged messages after a reconnect or restart. QoS 0 can still drop under transport pressure.

## v0.7.23 (2026-12-11)

### MQTT automation delivery quality

- MQTT triggers and waits now accept QoS 0, 1 or 2 in the editor, YAML/JSON and imported automations. Update the MQTT plugin to package 0.9.0 to use the requested level.
- Shared topic filters use the highest level needed by enabled automations, scripts and discovered devices. QoS-only edits, disabling, removal and reconnects update the broker subscription; invalid snapshots preserve the previous working settings.
- Older hosts and plugins retain their QoS 0 behavior. The broker may grant a lower level, and triggers still accept lower-level deliveries; message variables report the received QoS. The built-in broker continues to deliver at QoS 0.

- Fix SofaBaton compatibility with the shared MQTT packet API so the complete plugin catalog builds. Its subscription level remains QoS 0.

## v0.7.22 (2026-12-11)

### Added

- MQTT discovery now honors QoS 0, 1 and 2 for state, availability and discovered-action subscriptions and device commands. Shared topics request the highest required level and adjust when consumers change. Device-envelope defaults and component overrides are validated before updates.
- QoS 1/2 commands wait for the broker acknowledgment within a bounded deadline. Missing or invalid replies report failure without optimistic success or automatic command replay. Broker receipt does not confirm device execution.
- Incoming QoS 2 deliveries suppress duplicates during their handshake, acknowledge repeated releases, allow packet-ID reuse and discard session state on reconnect. Incomplete handshakes are bounded, and retained history does not fire automations. The built-in broker can grant a lower subscription QoS; native automation topic subscriptions still request QoS 0.

## v0.7.21 (2026-12-11)

### Fixed

- UniFi upgrades now clean up devices left by packages before 0.1.1, including an immediate controller change. Cleanup waits for a complete successful inventory; failed connections preserve unavailable entries and known offline clients remain tracked.
- The optional inventory extension removes only the calling plugin's stale registry entries, including entries from earlier server sessions. It preserves retained entity customizations and shared devices, validates all retained IDs before removal, and works through the isolated worker.

## v0.7.20 (2026-12-11)

### Added

- Hue MotionAware areas now expose convenience and security motion separately, with area health, enable switches and reported sensitivity controls. Entities share the area's name and identity, and follow polling and live updates.
- Missing or conflicting area references affect only their motion services. Invalid/inactive readings stay unknown; disabled or stopped areas cannot display old motion as current. Controls remain usable to recover an area.
- Protocol fixtures cover area/service controls, health, ownership changes, missing readings, live updates and cached deletion. Areas must still be configured in the Hue app; area creation/deletion, participant editing and real-bridge verification remain open.

## v0.7.19 (2026-12-11)

### Added

- Hue sensor configuration controls: enable/disable sensing for motion, camera/grouped motion, temperature, illuminance and contact resources; adjust motion and camera-motion sensitivity within each device's reported range. The controls share their sensor's device and stay separate from its observations.
- Controls follow polling and live updates, remain usable when sensing is disabled, and become unavailable when the device or bridge disconnects. Removed capabilities and deleted devices are reconciled across restarts.
- Protocol tests cover supported resources, malformed limits, multi-target validation, exact commands, refused/unconfirmed writes and recovery. Production routing tests verify configuration categories and ownership. MotionAware resources and live-bridge verification remain on the completion backlog.

## v0.7.18 (2026-12-11)

### Added

- Telegram, Discord, Slack, Matrix and ntfy now use the shared setup panel with connection status, a message-free connection check and an explicit **Send test notification** action. Discord and Slack support both bot and webhook setup.
- Checks explain their limits: Slack bot authentication does not verify channel access, Slack webhooks require a test message, and ntfy health does not verify publishing permission. Matrix checks account identity, room membership and encryption before reporting readiness.
- Protocol and real-server tests cover failed authentication, unavailable providers, malformed replies, local/internet permissions, saved credentials, method changes and explicit delivery. No test grants permissions or retries a message automatically. Live-account checks remain outstanding.

### Fixed

- Incomplete notification credentials remain editable with a **Needs setup** status. Changing between bot and webhook never silently uses credentials from the other method. Provider errors do not expose tokens, webhook URLs or message text.

## v0.7.17 (2026-12-11)

### Added

- Matter joins the shared setup panel with connection status and a read-only server test. Setup explains the separate Matter Server and Thread border-router prerequisites. A connected server does not imply all devices or commissioning prerequisites are ready.
- The test refreshes the node list on the current session without commissioning devices or sending controls. Protocol and real-server tests cover independent grants, unavailable endpoints, missing/malformed replies, schema compatibility and recovery.

### Fixed

- Invalid Matter node snapshots no longer look like empty fabrics or delete existing entities. Duplicate/malformed nodes and incompatible server handshakes fail visibly; a valid empty fabric remains a successful connection.
- WebSocket pings and fragments no longer restart read timeouts. Matter, Samsung TV, Shelly, Z-Wave JS and webOS packages include this fix.
- Requests and event processing have bounded work budgets. Setup uses a five-second response budget, handles interleaved events, and reports failure instead of waiting indefinitely for a missing reply.

## v0.7.16 (2026-12-11)

### Added

- MQTT joins the shared setup panel with broker status and a connection test. Failed authentication, permissions and subscriptions remain recoverable. The built-in broker works with default settings.
- Tests check the existing session without reconnecting a healthy broker or publishing device commands. Protocol and real-server tests cover default setup, denied grants, credential preservation and recovery.

### Fixed

- MQTT detects missing keepalive replies and reconnects instead of leaving stalled connections marked healthy. Malformed connection/ping acknowledgments are rejected; connection tests wait for fragmented replies within a bounded deadline.

## v0.7.15 (2026-12-11)

### Added

- Installing an integration now continues into its settings in the same panel. Hue and UniFi use a shared setup section with live connection status, a connection test, and Hue pairing/re-pairing. Saving settings keeps the panel open and preserves hidden credentials.
- Setup distinguishes installed, needs setup, needs pairing, connected and unavailable. Running plugin code alone does not count as a connection. Missing required fields and refused network permissions remain visible as setup failures.
- Signed setup declarations bind diagnostics to the plugin's registry identity and actions to its own registered services. Setup actions require an admin, preserve grants and never return pairing response payloads. Tests cover installation handoff, failed tests, recovery, hidden credentials, disabled plugins and foreign/undeclared actions.
- The shared contract is ready for MQTT, Matter and notification providers; their connection probes and prerequisite checks remain on the completion backlog.

## v0.7.14 (2026-12-11)

### Added

- Hue live updates through the bridge's local event stream. Buttons and rotary dials appear in the device/action picker for automations, with repeat presses and rotation details. Snapshots never fire actions, and event IDs and report timestamps suppress replay across reconnects and restarts.
- Independent stream permissions preserve polling and light controls when declined. Custom ports follow the configured bridge address; discovered connections use the advertised port. Failed streams back off and fall back to polling; quiet streams renew immediately.
- Bounded parsing covers fragmented HTTP chunks and SSE lines, malformed input, inventory changes and terminal events. Production routing tests verify Hue device ownership, action definitions and exact entity permissions. Live-bridge verification remains outstanding.

## v0.7.13 (2026-12-11)

### Added

- Hue sensor readings for motion, temperature, illuminance, battery, contact and tamper, including camera/grouped motion and grouped illuminance. Devices use their existing Hue identity, metadata and room suggestions.
- Modern reports take precedence over legacy readings. Missing or invalid observations stay unknown; disabled or disconnected sensors are unavailable. Cached sensors survive outages and deleted resources are removed after a successful refresh, including after restart.
- Protocol fixtures cover native units, modern/legacy reports, invalid values, outages, device renaming and removal. Button/rotary events, push updates, sensor controls, MotionAware areas and live-hardware verification remain on the TODO.

### Fixed

- The integration test harness now preserves registered entities as unavailable across restarts, matching production. Restart tests can detect stale entities and verify that renamed devices retain their entity IDs.
- UniFi now caches its device inventory as well as clients. After a successful refresh it removes resources from a previous controller/site, devices deleted during downtime and clients excluded by a changed tracking filter. Failed connections preserve unavailable inventory.

## v0.7.12 (2026-12-11)

### Added

- Hue now includes room/zone light groups and bridge scenes, with capability-aware color controls and scene transitions. Complete resource snapshots refresh names, device metadata and room suggestions, remove deleted resources, and preserve unavailable inventory through outages and restarts.
- Pair bridge and Test connection actions provide recoverable setup. A connection sensor distinguishes missing setup, pairing and network errors. Pairing keys are bound to the bridge address; revoked keys can be replaced without reinstalling.
- Plugins can declare scene entities, using the existing owner-scoped scene action router.

### Fixed

- Hue commands now check HTTP status and acknowledgment, validate all targets before sending, and never retry a write. Disconnected bulbs become unavailable individually. The demo catalog no longer advertises Hue push updates before they are implemented.
- Protocol fixtures cover group/scene controls, authentication recovery, stored-key scope, deletion, outages, permissions and malformed responses. Sensors/buttons, event-stream updates and live hardware checks remain on the TODO.

## v0.7.11 (2026-12-11)

### Added

- MQTT discovery now registers button-only devices and groups each remote's actions in one event entity. Choose **A discovered button action** in automations, then the device and action. Native `trigger: device` syntax and action waits use the real registry ID; repeated identical presses still fire.
- Missing actions stay visible in saved automations and are reported as needing attention. Discovery updates, removal and migration maintain device identity. Existing MQTT Event automations keep working.
- The host validates device ownership and discovered definitions before forwarding actions. Automations get exact event-entity read permissions; direct event injection through plugins, automations, REST, WebSocket or companion-app webhooks is rejected.

### Tested

- Broker fixtures cover grouped actions, repeated presses, retained replay, duplicate definitions, updates, removal, migration and reconnects. Automation/server tests cover registry binding, payload variables, permissions, waits and forged events. Editor tests cover selecting actions and preserving missing selections. Live-device verification remains outstanding.

## v0.7.10 (2026-12-11)

### Added

- UniFi Network now connects to the official local Integration API with an API key, detects the controller route and lists/selects sites. Device status, persistent client presence and supported restart buttons replace the placeholder. The catalog includes it again, with a minimum package version that keeps older scaffold archives excluded.
- A connection sensor and test action report setup/authentication failures and recover after settings change. Presence changes require complete inventories; outages and malformed or inconsistent pages mark entities unavailable. MAC-based identity survives changing client sessions and plugin restarts.

### Tested

- UniFi OS and Network Server protocol fixtures cover explicit ports, site selection, pagination, presence persistence, revoked keys/rotation, error recovery, device removal, restart acknowledgment and LAN permissions. Live-controller verification, automatic address discovery and additional controls remain tracked in TODO.

## v0.7.9 (2026-12-11)

### Changed

- Audited all 73 catalog integrations. Withheld Alexa and UniFi's status-only scaffolds from normal browsing, and Lutron because the release build's placeholder credential cannot pair with hardware. The catalog now offers 70 integrations and two themes; implementation work remains tracked in TODO.
- Bundled and online publishing share the admission list. Republishing an older release cannot reintroduce withheld packages. Existing installations keep their identities, settings and trust records.
- Alexa and UniFi development packages clearly identify themselves as nonfunctional previews and no longer request credentials or network access.

### Tested

- Built, signed and verified all 72 catalog packages; the resulting index exactly matches the approved list. Catalog-policy, legacy-identity and preview-contract checks pass, including filtering older archives by manifest ID.

## v0.7.8 (2026-12-11)

### Added

- Matrix notifications can use a custom internet or local homeserver, including ports and base paths. Existing settings continue to use matrix.org. Internet and LAN permissions are independent; room overrides never change the server receiving credentials. Encrypted rooms remain explicitly unsupported and are refused before sending.
- Setup descriptions explain homeserver URLs, account tokens and local-server requirements. Shared notification delivery now gives a clearer error for redirects, which are not followed.

### Fixed

- The shared plugin contract test now supplies a valid ntfy topic instead of its generic IP-address placeholder. A fast check validates every contract fixture against its manifest before guest builds are needed.

### Tested

- All 443 plugin harness tests pass, including the cross-plugin contract checks and 19 messaging tests covering custom/local Matrix delivery, configuration changes, permission denial, credentials and encryption checks. Telegram, Discord and Slack retain the core-only plugin contract. Matrix's public versions endpoint responds directly without redirects; authenticated live-account delivery remains unverified.

## v0.7.7 (2026-12-11)

### Added

- Official ntfy notifications for ntfy.sh, custom internet servers and local servers, with a topic, optional access token, send page and `ntfy.send` automation action. Text, titles, topic overrides and priority are supported. Delivery requires a server acknowledgment; rejected credentials, rate limits and uncertain responses fail without leaking message contents or retrying automatically.
- Plugins can scope internet access to an exact server selected in settings. Both permission layers follow configuration changes; dynamic settings cannot add wildcard access. Local-network access remains a separate permission.

### Tested

- Hosted/custom/local ntfy requests, reconfiguration, invalid input, declined permissions and provider failures against fake services. Production-host and server-policy tests cover configured hosts. Live ntfy account/server verification remains outstanding.

## v0.7.6 (2026-12-11)

### Added

- Native MQTT automation triggers with topic wildcards, exact payload matching, JSON value templates and message variables. The editor offers the fields, legacy Home Assistant MQTT imports work, and MQTT waits can continue an automation or script when a reply arrives. Unsupported subscription QoS and encodings remain explicit validation errors.
- MQTT subscriptions follow enabled automations and scripts automatically, including edits, deletion and plugin restarts. Shared/manual topics stay subscribed while needed; missing subscribe/unsubscribe acknowledgments reconnect with the latest topics. The MQTT plugin update adds an event permission to receive those subscriptions.

### Tested

- Automation matching, repeated messages, retained replay exclusion, subscription lifecycle, import validation, broker reconnect/error paths and editor descriptions. Real-device verification remains outstanding.

## v0.7.5 (2026-12-11)

### Added

- MQTT announces `online` after the broker acknowledges its subscriptions, allowing devices to resend discovery. A retained `offline` message is registered as the broker's last will and is also sent on clean shutdown. The topic, payloads and retain setting are configurable; an empty topic disables announcements.
- MQTT detects rejected, malformed and missing subscription acknowledgments, with a 10-second timeout and normal reconnection. Protocol tests cover discovery-on-birth, credential/will encoding, shutdown, reconnects, configuration changes and ordered processing of a 1,500-message burst across bounded polling turns.

## v0.7.4 (2026-12-11)

### Added

- MQTT device discovery now accepts multi-component messages and child-device contexts, with shared topics/availability, component overrides, device metadata and button events. Updates and removal detach old routes; malformed envelopes and duplicate IDs leave the current configuration intact.
- MQTT discovery migration preserves entity IDs when moving between individual topics and device envelopes. Old-topic cleanup cannot delete migrated entities. The coverage inventory now lists every current MQTT platform and the remaining protocol/field gaps.

### Fixed

- MQTT re-announcements refresh entity metadata as well as state routes, including updated units and device details.

## v0.7.3 (2026-12-11)

### Added

- Discord notifications can use a bot token and channel ID as well as a channel webhook. Slack notifications can use an incoming webhook as well as a bot. Both expose a delivery-method choice in plugin settings; existing installs keep their previous method.
- Bot delivery supports destination overrides; webhooks stay tied to their configured channel. Slack webhook delivery checks its plain-text acknowledgment, and both new paths report errors without echoing credentials or automatically retrying.

### Fixed

- Updated SofaBaton's shared MQTT packet handling for the retained-message flag added in v0.7.2, fixing the plugin catalog build.

## v0.7.2 (2026-12-11)

### Added

- A completion backlog covering MQTT, Hue/UniFi and scaffolds, notification destinations, working setup flows, calendar/weather/to-do providers, camera decoding and a managed Matter Server investigation.
- MQTT number, select and text discovery with validated commands and optimistic state where configured. Selected topic filters emit message events; discovered remote/button triggers emit repeatable events for Event automations. Retained history does not replay actions after reconnecting.
- An explicit MQTT coverage document and automation examples. Native MQTT trigger import/editor support and device discovery envelopes remain on the backlog.

### Fixed

- MQTT availability now waits for announcements and correctly handles all/any/latest modes. Reconnects discard old availability; replaced or deleted discovery configs detach their old routes. Unique IDs are scoped by entity domain, and duplicate config ownership is rejected.
- Truncated MQTT publish packets fail without panicking. Packet sizes and work per timer turn are bounded; malformed input enters the normal reconnect path.

## v0.7.1 (2026-12-11)

### Added

- Official Telegram, Discord, Slack and Matrix notification plugins in the bundled catalog. Each has secret setup fields, a Send notification page and a `.send` action for automations and scripts.
- Plain-text messages with optional titles and destination overrides for Telegram, Slack and Matrix. Discord uses a channel webhook and suppresses mentions. Delivery requires a provider acknowledgment; API rejections, rate limits and uncertain delivery fail the action without exposing credentials or automatically retrying.
- Matrix initially supports unencrypted rooms through a matrix.org account. It checks encryption before sending and refuses encrypted or uncheckable rooms. Custom homeservers, encryption, attachments and incoming commands are not implemented.

## v0.7.0 (2026-12-11)

### Changed

- Bumped the minor version to 0.7.0, carrying forward the network discovery, official plugin naming and install-panel improvements from the 0.6 series.

## v0.6.89 (2026-12-11)

### Changed

- Plugin install panels focus on access choices and a pinned Install action. Required access is described without disabled checkboxes; optional grants stay independent, with reasons visible and exact scopes expandable.
- Setup fields, package information, entity types, interfaces and resource limits sit behind labeled disclosures. Internet destinations, unencrypted access, larger resource requests and update changes remain visible. Resource notices open their details directly, and disclosures participate in the sheet's keyboard focus loop.
- Required acknowledgments sit beside the install action. Normal permission groups no longer repeat Review badges or a permission count on the button.

### Fixed

- Development builds scope their signing key to the exact official plugin IDs, fixing the trust-import failure in integration tests after the package rename.

## v0.6.88 (2026-12-11)

### Changed

- The About page gives the rune logo more space and plays its stroke-and-flash animation on arrival. Clicking replays it; reduced-motion preferences keep it still.

## v0.6.87 (2026-12-11)

### Changed

- All 70 shipped integrations and theme packs use `runewatt.<name>` package IDs. Catalogs, trust scopes, discovery references, demos and documentation use the official names; third-party namespaces and SDK test fixtures remain independent.
- Compatible existing installs migrate from the trusted bundle while preserving grants, disabled state, settings, pairing keys, device/entity IDs and customizations. A replacement requiring additional consent or incompatible settings leaves the existing install in place for review. Package signatures are checked without rewriting signed manifests.
- Legacy plugin links, theme selections and off-site backup selections keep working. A stale online catalog cannot offer the old ID as a duplicate of the bundled replacement. The package store retains the packages referenced by the fallback lockfile for recovery.

## v0.6.86 (2026-12-11)

### Changed

- Renamed the unit choice to “US units (°F, mi)” alongside “Metric (°C, km)” in live settings and the demo. Saved preferences and conversions are unchanged.

## v0.6.85 (2026-12-11)

### Changed

- Verified and GitHub build summaries show a short trust label, repository name and linked commit hash. Workflow, transparency-log and digest information is available under Build details instead of filling the review panel.

## v0.6.84 (2026-12-11)

### Changed

- Removed the repeated sandbox explanation from plugin install and settings panels, along with its unused styling and translations.

## v0.6.83 (2026-12-11)

### Changed

- Declared entity types use neutral labels. Creating lock, cover or other sensitive entity types no longer adds a separate acknowledgment checkbox during plugin installation.
- Selected high-risk access, untrusted packages, insecure HTTP and upgrade changes still require acknowledgment. Server permission, ownership, targeting and installer authorization checks are unchanged.

## v0.6.82 (2026-12-11)

### Fixed

- Plugin review panels wrap long configuration labels, scopes and namespaces instead of widening beyond the window. The metadata grid can shrink and stacks its labels on narrow screens, including ESPHome's long configuration fields.
- Install, save and cancel actions occupy a fixed footer outside the panel's scrolling content. Mobile panels keep the actions within the viewport and retain safe-area spacing.

## v0.6.81 (2026-12-11)

### Changed

- Permissions group related choices under one heading and share repeated transport and risk text. Discovered devices and manually entered hosts remain independent grants, with protocols, ports and scopes preserved.
- Reasons and exact grant strings are available in each choice's details. Discovery help explains that Runewatt tracks permitted discovery results but does not authenticate a device's identity from its announcements. Grant enforcement and high-risk acknowledgments are unchanged.

## v0.6.80 (2026-12-11)

### Changed

- Plugin and theme versions appear in a small badge beside the name. Cards and review headers no longer repeat the signing-key label as a publisher, and installed cards omit duplicate entity and granted-permission counts. Entity buttons and trust badges retain their existing roles.

## v0.6.79 (2026-12-11)

### Changed

- What's new highlights at most three releases from the last fourteen days, without feeding older announcements back in as highlights are dismissed. Release history remains available in one expandable, continuously scrolling list, and indicators no longer pulse.
- Each highlight can be dismissed separately. Feature links open the exact plugin review/settings sheet, setting field or network panel; contextual announcements no longer link to a nearby page. Failed navigation or a missing target leaves the update unread.
- Plugins follows query links while already open, including bare `?browse`, network tabs and individual plugin links, without installing anything.

## v0.6.78 (2026-12-11)

### Changed

- Local network devices are grouped by their purpose. The Runewatt server appears once with all of its addresses, while the scan retains each local address for probe safety.
- Container, VPN and virtual networks are labeled using local interface evidence. Legacy Docker MAC/IP patterns are shown as possible containers; a private IP range alone is never treated as Docker.
- iPhone names are no longer blocked by the scanner's generic Apple-computer classification. Apple model fields and mobile services improve identification without calling every Apple device an iPhone.
- Plex gets its bundled logo; Awair monitors and Onkyo receivers get specific device icons with original text badges where the bundled packs have no licensed brand logo.

## v0.6.77 (2026-12-11)

### Added

- Local network devices show icons matched to reported models and services, with name-based suggestions as a fallback: iPhone, iPad, Mac, PS4/PS5, Xbox, Steam Deck, Switch, Pixel, Galaxy, printers, and media devices. Type icons can carry a small brand badge, such as HP on a printer. A network-card vendor alone never determines a product.
- The device inspector lets you choose any bundled or imported icon, or restore automatic matching. Choices are kept with your account, follow a MAC or hostname across IP changes, and update the network list immediately after saving.

### Fixed

- Lucide polylines now preserve coordinate pairs for both upstream point formats, correcting the inbox and package shapes.

## v0.6.76 (2026-12-11)

### Added

- Offline icon packs: 3,263 Simple Icons brand marks and 2,154 Lucide shapes join the 7,447 Material Design icons in every icon picker. Packs are pinned, generated at build preparation, and loaded on demand; no external icon service is needed. Simple Icons entries declaring separate non-CC0 licenses are excluded. About includes the licenses and upstream brand disclaimer.

## v0.6.75 (2026-12-10)

### Added

- Frigate plugin: each Frigate camera with live video (go2rtc restream) and its latest picture, occupancy and counts for each tracked object per camera and per zone, and Frigate's health (camera and detection fps, inference speed, recordings storage). Works on Frigate's open port or signed in on port 8971.
- Camera contract: `camera.stream_source` may answer `snapshot_headers` (`Authorization` or `Cookie` only) for snapshots behind a session the plugin signed in for; they stay out of logs.

## v0.6.74 (2026-12-10)

### Added

- Daikin plugin: Daikin air conditioners and heat pumps with a local-API Wi-Fi adapter (BRP069A/B), found on the network by Daikin's own discovery. A climate entity with mode, target temperature, fan speed and swing, plus inside and outside temperature, humidity, today's energy and compressor frequency. A discovery probe lists the adapters too.

## v0.6.73 (2026-12-10)

### Added

- Reolink plugin: Reolink cameras, video doorbells and NVRs (and cameras on a Home Hub) over their local HTTP API. Live video (RTSP, relayed by Runewatt, turned on on the camera if it's off), motion and the camera's own person, vehicle, animal, face and package detection, doorbell presses, the spotlight with brightness, the infrared lights and the siren, and `reolink.ptz`. Each camera on an NVR is its own device. The session token is renewed before it runs out, and the password and token never reach an entity or a log. A new `reolink` probe lists Reolink devices on the Local network page.
- Camera snapshots over HTTPS from cameras with their own certificate: Runewatt trusts exactly the certificate the camera's plugin pinned the first time. Snapshot addresses' queries (which can hold a session token) are kept out of logs and error messages.

## v0.6.72 (2026-12-10)

### Fixed

- A plugin that couldn't start says what went wrong without the internal layers in front ("init failed: unavailable: request failed: …").

## v0.6.71 (2026-12-10)

### Added

- Ecowitt plugin: weather stations through their Wi-Fi gateway or console's local HTTP API. Outdoor temperature, humidity, wind, rain, sun and UV, the indoor sensor, and add-on sensors (thermo-hygrometers, soil, leaf, leak, air quality, lightning, depth), with a low-battery flag per sensor. Gateways are found by Ecowitt's discovery broadcast, and the Local network page lists them with the new `ecowitt` probe.

## v0.6.70 (2026-12-10)

### Fixed

- The helper form gives the icon picker room to say "Choose an icon" in full.

## v0.6.69 (2026-12-10)

### Fixed

- The details sheet shows attribute numbers without binary noise (33.3333, not 33.333333333333336) and lists of words as a list.

## v0.6.68 (2026-12-10)

### Added

- Fans get a speed slider on their card with spinning blades, and their details offer each speed by number, direction, oscillation and preset modes.
- Number and input_number entities change from their card with a slider, or a stepper for boxed or fine-grained ranges.
- Button and input_button entities press from their card and show when they were last pressed.
- Select and input_select entities pick an option right on their card.

## v0.6.67 (2026-12-10)

### Added

- Bond plugin: the ceiling fans (speed, direction, light kit), shades (position), fireplaces (power, flame height) and lights a Bond Bridge, Bond Bridge Pro or Smart by Bond device controls, found by mDNS or typed addresses. `bond.send_action` sends any other action a device takes; `bond.set_belief` corrects what Bond believes after someone used the device's own remote. An empty token is taken from a just-powered-on bridge and kept.

## v0.6.66 (2026-12-10)

### Added

- Plex plugin: finds Plex Media Servers by GDM or typed addresses, shows what each app plays as a media player (pause, play, stop, seek, next, previous on apps that take commands), a Watching sensor, item counts per library, and a Scan libraries button with `plex.scan_libraries`. The token is never put in an attribute or picture address.
- Runewatt's network scan finds Plex servers with the same GDM question and suggests the plugin.

## v0.6.65 (2026-12-10)

### Fixed

- A backup brought back from off-site storage now always keeps its name. The name and the time inside the backup came from two clock readings, so when they fell either side of a second, the copy came back named a second later.

## v0.6.64 (2026-12-10)

### Changed

- Media cards show only the controls the player supports (from `supported_features`). You can drag to seek, mute, step the volume up and down when there is no slider, and wake a TV that's off. When the card is too narrow for a volume slider, it shows just the mute button. Wide stills, such as a TV episode, get a wider art box.

### Added

- A media player's details sheet has:
  - a full-width volume slider;
  - power, stop, shuffle and repeat buttons;
  - its sources and sound modes, as chips (or a menu when there are many).
- The demo house has a Kodi TV playing an episode.

## v0.6.63 (2026-12-10)

### Added
- Emby servers are found on the network too: the `jellyfin` probe also asks `who is EmbyServer?` on UDP 7359 and names what answers as Emby.

## v0.6.62 (2026-12-10)

### Added
- Kodi plugin (`dev.runewatt.examples.kodi`): Kodi media centers over JSON-RPC, found by mDNS or typed in, with the web server's password when set. A media player per Kodi shows what's playing with its picture, and takes play, pause, stop, skip, seek, volume, mute, shuffle, repeat and `play_media`; `kodi.send_key`, `kodi.notify` and `kodi.call_method` for remote buttons, notifications and any other method.

## v0.6.61 (2026-12-10)

### Added
- Jellyfin servers are found on the network through their own discovery broadcast (UDP 7359), with a link to the server's page.
- Denon and Marantz receivers are found on the network through SSDP.

## v0.6.60 (2026-12-10)

### Added

- HTTP devices plugin (`rest`): turn a device's local web API into sensors, binary sensors, switches, buttons and numbers from a JSON description in its settings, with no plugin to write. Readings come from JSON paths or regular expressions; switches, buttons and numbers send the requests you describe. A `rest.request` service sends any request to the listed addresses for automations. The brief Plugins › Network writes for an AI agent now explains the format, so the agent can hand you the settings.

## v0.6.59 (2026-12-10)

### Fixed

- Entity icons draw at once instead of as dots while the 3 MB icon catalog loads: the icons the app and the bundled plugins use (178) ship with the app, and `scripts/icons.py` keeps that set current.
- Better default icons by device class: battery, problem, connectivity, smoke, moisture and other binary sensors no longer all show a door; air quality, voltage, signal and other sensors, shades, curtains and gates, TVs and receivers get their own.

## v0.6.58 (2026-12-10)

### Added

- Plugin settings offer the addresses Runewatt heard a plugin's devices at, under any address field (`host`, `hosts` and the like): tap one to fill it in.
- Unfolded Circle remotes (`_uc-remote._tcp`), OctoPrint (`_octoprint._tcp`) and Moonraker (`_moonraker._tcp`) are found on the network, and Runewatt suggests their plugins.

## v0.6.57 (2026-12-10)

### Added

- Moonraker (Klipper) plugin: Klipper 3D printers through Moonraker, the API behind Mainsail and Fluidd. Status, progress, time left, the file being printed, nozzle and bed temperatures, printing and error binary sensors, pause, resume and cancel buttons, and a `moonraker.send_gcode` service. No sign-in on a default install, or an optional API key.
- The Unfolded Circle plugin's README explains pointing the remote's Home Assistant integration at Runewatt, so the remote can control Runewatt's devices too.

### Fixed

- The e-ink frame guide used Home Assistant's port in its example; Runewatt listens on 9288.

## v0.6.56 (2026-12-10)

### Added
- Unfolded Circle Remote plugin: a Remote Two or Remote 3's battery, whether it's charging and on its charger, and its activities as switches you can start and stop from automations. Needs the remote's web configurator PIN or an API key.

## v0.6.55 (2026-12-10)

### Added
- IR Blasters plugin: Unfolded Circle Remote Two and Remote 3 as IR blasters. Add the remote's address and its web configurator PIN (or an API key), and its own emitter and every paired dock send codes, so the remote catalog, air conditioners, buttons and codes in any format work through a dock.

## v0.6.54 (2026-12-10)

### Fixed
- OctoPrint plugin: the `octoprint.send_gcode` service is registered, so it shows up and can be called.

## v0.6.53 (2026-12-10)

### Added
- OctoPrint plugin: your 3D printer's status, the file being printed, progress, time left, nozzle and bed temperatures, printing and error sensors, buttons to pause, resume and cancel, and an `octoprint.send_gcode` service. Needs an application key from OctoPrint's settings.

## v0.6.52 (2026-12-10)

### Changed
- Scripts, scenes and automations on phones: descriptions wrap to two lines instead of being cut off after a few words, and scene rows drop the entity count to make room for the names.

## v0.6.51 (2026-12-10)

### Changed
- Helpers page on phones: your helpers come first, and the "make a helper" choices sit two to a row with a short description under them.

## v0.6.50 (2026-12-10)

### Fixed
- Denon and Marantz receivers: answers are read correctly when a receiver goes quiet between lines, and a receiver that connects but never answers is reported as such.
- The Denon plugin's settings form accepts an empty address list until you add one.

## v0.6.49 (2026-12-10)

### Added
- Tesla Wall Connector plugin (`tesla-wall-connector`): reads a Gen 3 Wall Connector over its local API with no account. Shows whether a car is plugged in and charging, a status, power and current, session energy, and a lifetime kWh total you can pick on the Energy page, plus grid voltage, grid frequency and handle temperature. It also reads answers in which the firmware writes `nan` for a missing number.

## v0.6.48 (2026-12-10)

### Added
- Denon and Marantz receivers plugin (`denon-avr`): controls AV receivers over their network control port 23. Power, volume, mute, inputs (with the names given on the receiver, without the unused ones), surround mode, and Zone 2 and 3 as their own media players. `denonavr.send_command` sends any control-protocol command and returns what the receiver answers. It connects for each poll or command and then lets go, so other apps can still use the receiver's single control connection.

## v0.6.47 (2026-12-10)

### Added
- Settings › Batteries: every battery in the home in one list, emptiest first. Low ones (20% or under, or a battery-low flag that's on) are at the top. Sensors that stopped reporting come next, oldest first, since a flat battery is the usual reason. Tap a row to see its history.

## v0.6.46 (2026-12-10)

### Changed

- Automations: the "On" or "Off" pill beside each automation is gone, since its switch already says that. The pill now appears only when something needs saying (needs attention, unsaved, running, not live), which leaves more room for the description on a phone.
- Plugins: the Separate plugin process card is folded down to one line (its memory use) while every check passes, and opens by itself when one doesn't. On phones the tab bar drops its icons so all four tabs fit.

## v0.6.45 (2026-12-10)

### Added

- Elgato plugin: Key Light, Key Light Air, Key Light Mini, Ring Light and Light Strip over their local API on port 9123, found by mDNS or typed in. Each light gets a `light` with brightness and white temperature (or hue and saturation on a Light Strip), an Identify button that makes it blink, and a battery sensor on a Key Light Mini.

## v0.6.44 (2026-12-10)

### Added

- Fronius plugin: solar inverters (Gen24, and Symo, Primo, Galvo, Eco and Tauro with a Datamanager) through the local Solar API, with no cloud account. Sensors for solar, grid, home and battery power, the battery's charge, the share of solar used at home and self-sufficiency, plus kWh totals for solar made and energy from and to the grid (from a Fronius Smart Meter) that the Energy page can pick. Readings a system doesn't have aren't made.

## v0.6.43 (2026-12-10)

### Fixed

- The Energy page's figure tiles picked up the dashboard tiles' 136 px minimum height, so each number sat in a mostly empty box. They're now as tall as what's in them, with a smaller figure on phones, which brings the Electricity chart about 180 px higher on a phone.

## v0.6.42 (2026-12-10)

### Changed

- Settings › Areas lists each room as a row: its icon (tap to change it), its name (tap to rename it), and how many things are in it. The count links to the Entities page filtered to that area, which now takes `?area=`.

### Fixed

- The "Cover art on media cards" What's new entry from 0.6.41 was missing, so its pip had nothing to point to.

## v0.6.41 (2026-12-10)

### Added

- **Cover art on media cards.** A new `runewatt/media/art` command fetches a media player's `entity_picture` (or `media_image_url`) for the web app. It fetches only from an address the player's plugin may reach under its LAN grants, pinned to the address that passed. Only PNG, JPEG or WebP pictures up to 2 MiB are passed on, as `data:` URLs (the app's CSP still allows only its own server). Same-server pictures (the demo, Home Assistant's proxy) load directly.

### Changed

- Media cards show the series and episode for shows. A player that's off or idle shrinks to one line, with what it's on.

## v0.6.40 (2026-12-10)

### Added

- **Jellyfin plugin** (`jellyfin`, works with Emby too): a media player for each app device with what it's playing (title, series and episode or artist and album, position, poster), pause, play, seek, skip, stop and volume; off once the app closes. A Playing now sensor, library counts, and `jellyfin.message` to put a message on a screen.

## v0.6.39 (2026-12-10)

### Added

- **AdGuard Home plugin** (`adguard`): queries, blocked queries and the blocked share, blocks by safe browsing and parental control, answer time and blocklist rules; switches for protection, filtering, safe browsing, parental control and safe search (each keeps the settings it doesn't change); `adguard.disable` for a number of minutes, `adguard.enable`, `adguard.refresh_filters`; and an Update available sensor.

## v0.6.38 (2026-12-10)

### Added

- **Pi-hole plugin** (`pihole`): queries and blocked queries today, the blocked share, blocklist size and clients, a Blocking switch, `pihole.disable` for a number of minutes and `pihole.enable`, and an Update available sensor. Works with Pi-hole 6's REST API (one session kept and given back on shutdown; app passwords work with two-factor sign-in) and Pi-hole 5's API token.

## v0.6.37 (2026-12-10)

- The demo house has a network now: Plugins, Network shows what a scan of a typical home finds (a router, a NAS with its UPS, the Hue Bridge, a TV, speakers, a printer, three game consoles with what they're doing, a camera, smart plugs and phones), and Inspect looks closer at any of them, so the tab can be tried without a server.
- On phones, the Plugins tabs (Plugins, Themes, Browse, Network) fit the screen instead of widening the page, the Network tab's kinds are one swipeable row instead of a wall of chips, and each device's buttons sit under its details so one button doesn't squeeze them.

## v0.6.36 (2026-12-10)

- **Printers.** A new plugin (`ipp` 0.1.0) reads network printers over IPP, the protocol AirPrint and IPP Everywhere use: one `Get-Printer-Attributes` request per poll on port 631. Printers announce themselves over mDNS (`_ipp._tcp`) and are found on their own; a typed address works too, as does a full `ipp://server:631/printers/<queue>` URI for a print server's queue. Each printer gets a status sensor (idle, printing, stopped, with the printer's reasons and message), a Problem binary sensor for jams, empty trays, open covers and other errors (warnings listed, not counted), a percent sensor per ink cartridge, toner, drum or waste box with its color and a low flag, and pages printed where the printer counts them. Written from RFC 8010/8011; not yet tried with a real printer.
- A plugin's `{config.<key>}` LAN grant now reads the host out of a URL-shaped value (`ipp://host:631/path`, `[fd00::5]:631`), not only `host` or `host:port`.
- The network scan shows a host the Printers plugin can read as a printer.

## v0.6.35 (2026-12-10)

- The network scan (Plugins, Network) looks for NUT servers (`_nut._tcp`) and labels them UPS, and a host the Kasa probe answered from is shown as a smart device.

## v0.6.34 (2026-12-10)

- **Your UPS.** A new plugin (`nut` 0.1.0) reads UPSes through a Network UPS Tools server (`upsd` on TCP 3493), as a NAS, a Raspberry Pi or the computer the UPS is plugged into runs. Each UPS gets a status sensor (online, charging, on battery, low battery, overloaded and the rest, from its `ups.status` flags), Power and Battery low binary sensors, a sensor for each reading it reports (charge, runtime, load, voltages, temperatures), and power in watts, estimated from load and rated power on UPSes that don't report it. With a user name and password from the server's `upsd.users`, battery tests and the beeper become buttons and `nut.command` runs any instant command the UPS lists. Written from the NUT network protocol documentation; not yet tried with a real server.

## v0.6.33 (2026-12-10)

- **TP-Link Kasa and Tapo.** A new plugin (`kasa` 0.1.0) runs Kasa and Tapo plugs, power strips (one switch per outlet), wall switches, dimmers, bulbs and light strips on the local network without the cloud: on/off, brightness, color temperature and color, and power and energy sensors for plugs that meter. It speaks both of their protocols, picked per device from how it answers discovery: the scrambled JSON of older Kasa firmware on port 9999, and the KLAP handshake with AES-encrypted requests over HTTP that Tapo and newer Kasa firmware use. Devices set up with a TP-Link account need that account's email and password in the plugin's settings, used only to sign in to the device; `kasa.discover` says which devices are waiting for it. Written from the protocols as open-source clients document them; not yet tried with a real device.
- The server's network scan finds Kasa and Tapo devices too (the new `kasa` discovery probe), so they show under Plugins › Network before the plugin is installed.
- The protocol code is a shared crate, `runewatt-kasa`, with no I/O, used by the plugin, the probe and the test harness's fake devices.

## v0.6.32 (2026-12-10)

- Plugin pages show what an action answered beside the result it was for: Try on in the IR air conditioner search now says "Try on · Sent: cool 24°", and a failure says why on that row, instead of a line at the top of a long list. Forms show the plugin's answer too, rather than only "Done", and errors lose their "Error:" prefix.

## v0.6.31 (2026-12-10)

- **Wake a gaming PC.** The Game Consoles plugin (0.2.0) shows the MAC addresses each computer running Steam reports (`mac_addresses`, kept while it's off), and turns one on with Wake-on-LAN once one of its MACs is in the new "Wake-on-LAN MAC addresses" setting; until then, turning it on says which MAC to add. This uses a new optional capability, `lan:wol:{config.wake_macs}`.
- `lan:wol:{config.<key>}` now accepts a config field that holds a list of MAC addresses, not only one. The host still wakes only MACs the user typed.
- The plugin test harness's `reconfigure` now updates the addresses and MACs that config fields allow, as the server does.

## v0.6.30 (2026-12-10)

- IR air conditioners can show a room temperature sensor's reading as their current temperature: `temperature_sensor` on `ir.add_ac`, or `ir.set_ac_sensor` later. Readings are converted when the sensor and the air conditioner use different units. This uses two new optional capabilities to read that sensor.

## v0.6.29 (2026-12-10)

- **Air conditioners with an IR remote.** The IR Blasters plugin (0.3.0) runs about 400 air conditioners as climate entities, from SmartIR's code files (Broadlink and ESPHome ones). Its new Air conditioners page searches them by maker or model; Try on sends the code for cooling at 24 °C, and Add makes a thermostat with the file's modes, fan speeds, swing modes and temperature range (°F files too). Codes are fetched once from a fixed SmartIR commit on GitHub (a new optional internet capability) and kept in the plugin's storage. Each change sends the code for the whole setting; changes made while it's off wait until it's turned on. Services: `ir.search_ac`, `ir.try_ac`, `ir.add_ac`.

## v0.6.28 (2026-12-10)

- **The IR Blasters and Game Consoles plugins reach the plugin catalog.** The catalog's publisher key wasn't allowed to sign them, so the catalog stopped publishing when they were added. A test now checks that every bundled plugin is in the key's scopes.

## v0.6.27 (2026-12-10)

- **OpenEPaperLink e-ink tags.** Settings › E-ink frames can now add OpenEPaperLink tags (open firmware for electronic shelf labels): enter the access point's address, pick tags from the list it gives (with each tag's type, size and inks), and each tag shows photos or a dashboard like any frame. Runewatt checks every minute and sends the access point a picture only when it changed; the tags' battery, signal and last check-in become sensors.
- E-ink frames redraw when renamed, so the name on a "No photos yet" screen stays current.

## v0.6.26 (2026-12-10)

- **IR blasters are found by a network scan.** A new `broadlink` discovery probe sends the hello Broadlink's app broadcasts and keeps the RM blasters that answer, so a scan suggests the IR Blasters plugin. The Broadlink hello code now lives in the shared `runewatt-ir` crate.
- **Network map: device kinds from plugins work again.** The rules that guess a device's kind from the catalog plugin that found it compared short names against full catalog ids, so they never matched; hubs, lights, TVs and speakers found by a plugin are now named. Broadlink and Global Caché devices count as hubs.

## v0.6.25 (2026-12-09)

- **Dashboards on e-ink frames.** A frame can show a dashboard instead of photos: set **Shows** to **A dashboard** in Settings › E-ink frames and pick up to 24 entities, in order. It draws the day and date, the first weather entity big (temperature, condition, humidity, wind), and a tile per entity with its state written out the way people say it (a door Open or Closed, motion Detected or Clear, a person Home or Away, a thermostat's temperature and mode, a playing media player's title, numbers to one decimal with their unit). Times and dates follow the home's unit system. Tiles take two to four columns by panel width, and what doesn't fit is counted. It's redrawn each time the frame checks in. New `show` and `entities` fields on `runewatt/eink/update`.
- Game Consoles plugin: polls no longer run out of broadcasts. A plugin may send six UDP broadcasts a minute and a round of asking takes four, so polls every 30 seconds were refused after the first. The whole network is now asked at start, on `consoles.scan` (at most once a minute) and every five minutes, and consoles already found are asked at their own addresses in between (new `lan:udp:{discovered}` grants on ports 987, 9302 and 27036). Turning an Xbox on broadcasts once instead of five times.

## v0.6.24 (2026-12-09)

- New **Game Consoles** plugin (`dev.runewatt.examples.consoles`): PlayStation 4 and 5, Xbox One and Series, Steam Decks and computers running Steam, found on the network by themselves (or at addresses you enter), each as a `media_player`. It shows `on`, `playing` (with the game's title), `standby` for a PlayStation in rest mode, and `off` after three missed polls. Consoles found once are kept across restarts. Turning an Xbox on sends its power-on packet, which works when the Xbox is set to sleep rather than shut down. PlayStations can't be woken without remote play registration, and turning one on says so. Service `consoles.scan` asks the network again.
- Discovery: a new `consoles` probe lets catalog plugins be suggested when a PlayStation, Xbox or Steam computer answers on the network.
- The console discovery packets and parsers moved into a shared `runewatt-consoles` crate, used by the network scan, the probe and the plugin. A test now checks that an Xbox's Live ID is read from its certificate's subject, not its issuer.

## v0.6.23 (2026-12-09)

- The web app's 20 other languages catch up with English: the E-ink frames page, About's list of what Runewatt is made with, the first-run setup screen, appearance choices, finding your location on the map, What's new, and showing or hiding secrets were English-only in them until now.

## v0.6.22 (2026-12-09)

- Each added e-ink frame is now a device with diagnostic sensors: battery (%, with the voltage as an attribute), signal strength and last seen for TRMNL frames, and last seen for frames that fetch a link (set on each fetch). Automations can warn when a frame's battery runs low or when it stops checking in. Removing a frame removes its device and sensors.
- New service `eink.next_photo` moves frames on to their next photo, naming them by `device_id` or by one of their sensors' `entity_id`, e.g. to change the picture when someone walks by.

## v0.6.21 (2026-12-09)

- E-ink frames: Runewatt can be the server for TRMNL frames (and BYOS builds of their open firmware). Point the frame at Runewatt during its setup, type the code it shows into Settings, E-ink frames, and it shows your photos. The frame's size, battery and signal come from its own reports; Runewatt never asks a frame to reset, so a removed or unknown frame waits on a pairing screen instead of forgetting its Wi-Fi.
- Frames that fetch a picture from a URL (ESPHome `online_image`, Inkplate, your own ESP32) get a secret link, `/api/eink/<secret>/latest`, with their panel size and colors set on the page.
- Photos are uploaded once (JPEG, PNG or WebP, up to 40 MiB; kept upright at 2048 px) and drawn for each frame: cropped or fitted with bars, then dithered to black and white, 4 or 16 grays (levels stretched first), the six Spectra 6 colors matched as the panel really shows them, or sent as full color JPEG. Each frame has its own refresh time, order or shuffle, and a Next photo button. TRMNL pictures stay under the frame's 90 KB limit.
- New crate `runewatt-eink`: the photo fitting and dithering, small PNG writing, text screens in Atkinson Hyperlegible (SIL OFL 1.1), and TRMNL's headers, friendly codes and battery curve. See docs/eink.md, which also answers whether e-ink frames have a standard (not yet; TRMNL's protocol is the nearest).
- What's new points out E-ink frames in Settings.
- `plugins/Cargo.lock` follows `runewatt-ir` to its current version.

## v0.6.20 (2026-12-09)

- IR Blasters 0.2.0 has a catalog of about 1,400 remotes from Flipper-IRDB (CC0 1.0): TVs, receivers, soundbars, projectors, fans, lights, air conditioners and more, with their protocol-coded commands. Its page, IR remote catalog under Plugin pages, searches by brand, model and kind of device (`samsung tv`), sends a result's power code to check it's the right one, and adds it as a device with a button per command. Services `ir.search_catalog`, `ir.catalog_commands`, `ir.try_catalog`, `ir.add_from_catalog` and `ir.remove_device`; added devices are kept across restarts.
- `runewatt-ir` encodes Kaseikyo (Panasonic and other Japanese brands, with Flipper's address layout) and Pioneer codes.
- Plugin pages can have a `search` component: a search box whose results come from the plugin as plain text, with up to four action buttons on each result (actions ask first). See docs/plugin-ui.md.
- `scripts/ir-catalog.py` rebuilds the catalog from a Flipper-IRDB checkout, leaving out entries whose address or command doesn't fit their protocol.
- What's new points out the catalog on the IR Blasters catalog card.

## v0.6.19 (2026-12-09)

- New plugin, IR Blasters (`ir`): sends infrared codes through a Global Caché iTach or GC-100 (TCP 4998) or a Broadlink RM (RM mini 3, RM pro, RM4; UDP 80, found by broadcast). A remote per blaster with `send_command` (by device and command name, or a code written out; `num_repeats`, `delay_secs`, `hold_secs`), `learn_command` and `delete_command` on Broadlink, and a button per command. Codes go in the `codes` setting, a section per device. Services `ir.send_code`, `ir.convert` (a code in every spelling, sends nothing), `ir.list_commands` and `ir.scan`. Learned codes are kept and fire `ir_command_learned`.
- New crate `runewatt-ir`: reads and writes IR codes as Pronto hex, `sendir` lines, Broadlink packets (hex or base64), raw timings, Flipper `.ir` files and protocol codes (NEC and its extended and 42-bit forms, Samsung32, SIRC 12/15/20, RC5, RC5X, RC6, RCA, Panasonic, JVC).
- `remote.send_command`, `remote.learn_command` and `remote.delete_command` now reach plugins that own a remote (only turn on, turn off and toggle did before, so the JVC projector's `send_command` never arrived), and the service picker describes their fields.
- What's new points out the IR Blasters plugin on its catalog card.
- The plugin harness has a fake iTach and a fake Broadlink RM, with login, sending and learning.

## v0.6.18 (2026-12-09)

- A network scan now finds game consoles and Steam: PlayStation 4 and 5 (on or in rest mode, its name, system version and the game it's playing), Xbox One and Series (its name and Live ID, while it's on) and every computer running Steam (its name, OS, whether a game is running, whether the screen is locked, and whether it's a Steam Deck). Plugins › Network shows what each is doing (Playing Astro Bot, In rest mode, Steam is open), and the search finds a console by the game it's playing.
- PlayStations, Xboxes and Steam Decks count as game consoles; a PC running Steam counts as a computer. Scripts get the same in each host's console field (runewatt/plugins/network, GET /api/runewatt/network).
- The brief Copy for an AI agent writes includes a console's model, state, game and id.

## v0.6.17 (2026-12-09)

- Inspect on a device in Plugins › Network looks closer: which of 44 common ports accept a connection (web servers, TV and media remotes, ESPHome, Tuya, Yeelight, MQTT, Global Caché iTach, printers, cameras), what a web server on each says (status, server, page title, whether it wants a login, where it redirects), what line-based services greet with, and the details the device announces over mDNS (its TXT records: model ids, firmware versions). Nothing on the device changes.
- Copy for an AI agent copies a Markdown summary of the device to paste into a chat with one, with the Runewatt operations it can use through MCP to try the device's protocol out and the request to ask before changing anything.
- New operations, over WebSocket, REST and MCP (plugins:manage): list_network_hosts, scan_network, inspect_network_host and probe_network_host. A probe sends one HTTP, TCP or UDP request of the caller's own and returns the answer (at most 16 KB out, 64 KB back, 8 seconds). They only reach hosts the last network scan listed, never this machine, and every one is written to the audit log. The MCP instructions describe the workflow.
- Network hosts' mDNS services now carry their TXT records.
- Fixed the Linux build's clippy check (an unneeded std::mem qualification in reverse DNS).

## v0.6.16 (2026-12-09)

- Plugins › Network lists everything on your network, not only devices a plugin is for. Scan network (about fifteen seconds) shows each device's address, its MAC address and who made it (from the IEEE registry's public list), whether the MAC address is a private one it made up, its own name and host name, its model, what it offers (AirPlay, Chromecast, HomeKit, printing, file sharing, a web page and so on), which plugin works with it, and a guess at what it is. Search by any of it, filter by kind, open a device's page, or review the catalog plugin for it.
- A scan nudges every address around to answer, asks mDNS which service types answer and browses them all, searches SSDP for everything, and looks up each address's name in DNS. Nothing on the devices changes and nothing leaves the network. Scripts can use runewatt/plugins/network and runewatt/plugins/scan_network (admin).
- The neighbor table is now read on Windows and macOS too (arp -a).

## v0.6.15 (2026-12-09)

- Found devices that have a web page of their own (Tasmota and Shelly devices, and others that advertise one over mDNS) get an Open its page button, which opens it in a new tab.
- Runewatt now finds Tasmota devices that aren't using its broker yet. It asks the machines it already talks to for their Tasmota status, and Look again asks every address on your network. A Tasmota device that is found gets a Use Runewatt's broker button. It shows the broker the device uses now, asks for the device's web password if it has one, and sets the device's MQTT host, port, user name and password to the built-in broker's over its web API, with Tasmota's own discovery on. The device restarts and the Tasmota plugin picks it up. The web password is used once and not kept. Firmware that answers like Tasmota but isn't (OpenBeken) gets its page link only.
- A new admin command, runewatt/plugins/setup_device, does the same for scripts. It only accepts devices the last scan found.

## v0.6.14 (2026-12-09)

- A Tasmota plugin for plugs, switches, bulbs, shutters and energy monitors running Tasmota, or Tasmota-compatible firmware such as OpenBeken. Devices pointed at Runewatt's built-in MQTT broker announce themselves with Tasmota's own discovery, and the plugin is suggested under Found nearby as soon as one does. Relays become switches, lights get brightness, color temperature and color as the device supports, and shutters become covers. Energy, temperature, humidity, pressure, air quality and other readings become sensors, and a device going offline marks its entities unavailable. Another broker can be used instead, and devices without MQTT can be added by address over HTTP.

## v0.6.13 (2026-12-09)

- Runewatt's own plugins are Verified builds. Each release attests its plugin packages' manifest digests with a GitHub build attestation. The hourly catalog publisher embeds the Sigstore bundle in each package, pins the release workflow in the signed catalog, and uploads the bundle on its own.
- The copies bundled with a release have the same manifest digests. The server checks them against those bundles after each catalog refresh, so they show and install as Verified too, with the commit they were built from.
- Online catalog entries that the signed catalog pins to a build workflow show as Verified (checked at install) instead of as a community listing. Install still refuses the package unless its bundle verifies.
- `rwp index --provenance` takes a ref: `<id>=<owner/repo>:<workflow>@<ref glob>`.

## v0.6.12 (2026-12-09)

- Discovery can now find devices that announce themselves over MQTT. A plugin's `discovery` block takes `mqtt` topic filters (`tasmota/discovery/+/config`), and each scan matches them against the retained messages on Runewatt's built-in broker. The device's name and address come from its announcement. Topics reserved for Runewatt's own radio programs are left out.
- The MQTT plugin is suggested when devices announce themselves in Home Assistant's discovery format on the built-in broker (Zigbee2MQTT, ESPHome, Shelly, Tasmota in that mode).

## v0.6.11 (2026-12-09)

- Plugin cards no longer show a "Signed" badge on every catalog plugin. Signed by a key you trust is the normal case, so cards only mark plugins that are Verified (built from a pinned repository), from GitHub, community-listed or sideloaded. The capability sheet still explains every tier in full.

## v0.6.10 (2026-12-09)

- Finding devices: each SSDP search is sent three times, 250 ms apart, from every IPv4 interface instead of once from the interface the default route picks, so a lost datagram or a second network no longer hides a device such as a Sonos player. Plugins' own SSDP searches get the same.
- Finding devices: a device heard more than one way (mDNS and SSDP) is listed once, by its address, with the name its SSDP description gives.
- Sonos plugin: also found by its players' `_sonos._tcp` mDNS announcement.

## v0.6.9 (2026-12-09)

- Plugins: Install from GitHub and Private plugin registries moved off the Browse page into a Sources sheet (the Sources button beside Plugins and Themes). It lists plugins installed from GitHub with links to their repositories and the saved registries; the registry form opens with Add a registry.
- Themes: a picked accent color stays readable. One that doesn't reach 4.5:1 on the theme's surfaces (cobalt on a dark theme, say) moves toward the theme's ink, keeping its hue, so category names, links and the Signed badge no longer go dark blue on charcoal.
- Graphite theme: links are the ink, underlined, instead of a pale blue tint on neutral gray.
- Web demo: private registry accounts can be added and removed.

## v0.6.8 (2026-12-09)

- The `persistent_notification` trigger, as Home Assistant has it: an automation starts when a notification in the app is shown, replaced or dismissed, for one `notification_id` or any, and for the kinds of change named in `update_type` (`added`, `updated`, `removed`) or any. The run sees `trigger.notification` and `trigger.update_type`. It works in `wait_for_trigger` too, and the editor has it as **A notification in the app changes**.

## v0.6.7 (2026-12-09)

- Notifications that stay in the app until someone dismisses them: Home Assistant's `persistent_notification.create`, `dismiss` and `dismiss_all` actions. The web app shows them under a bell in the menu, newest first, with their Markdown, Dismiss on each and Dismiss all. Unlike Home Assistant, Runewatt keeps them across restarts (the newest 200). Home Assistant's apps see them through `persistent_notification/subscribe` (and `persistent_notification/get` for older apps), a share link doesn't, and each change fires `persistent_notifications_updated`. The demo starts with one.

## v0.6.6 (2026-12-09)

- The Z-Wave JS plugin is now suggested when a Z-Wave JS Server (Z-Wave JS UI, or the Home Assistant add-on) announces itself on your network.
- Fixed a web test that sometimes failed because a finishing save from an earlier session's stores made them current again.

## v0.6.5 (2026-12-09)

- Bluetooth devices are now found even when no Bluetooth plugin is running. If the plugins' shared Bluetooth scanner isn't on, a discovery scan now runs its own 8-second Bluetooth scan alongside the network searches, then stops it. BlueZ keeps a separate session for each client, so the plugins' scanner isn't affected. Before, BTHome, SwitchBot and the Bluetooth sensors plugin could only be suggested once a Bluetooth plugin was already listening.

## v0.6.4 (2026-12-09)

- Runewatt can now suggest plugins for devices that only answer a protocol of their own. Built-in probes find LIFX, WiZ and Yeelight bulbs, Govee lights, Tuya devices, ONVIF cameras, KNX gateways and BACnet devices, and those eight bundled plugins name their probe in their `discovery` section (the new `probe` field). The server owns every packet it sends, so a catalog never supplies bytes. It reads only a name and an address from each answer. Tuya devices are only listened for, and nothing is decrypted. The Govee, Tuya and BACnet probes need a fixed local port, so they're skipped while a plugin that names them is installed. Servers skip probe names they don't know yet. Twenty-eight bundled plugins now describe their devices.

## v0.6.3 (2026-12-09)

- Twenty bundled plugins now describe their devices, so Runewatt can suggest them when it finds one. Found by mDNS: Hue, ESPHome, Shelly, WLED, Nanoleaf, HomeKit, Awair, Lutron, PowerView and MQTT brokers. Found by SSDP: Sonos, HEOS, MusicCast, Roku, webOS, Bravia and Samsung TV. Found by Bluetooth: BTHome, SwitchBot and the Bluetooth sensors plugin. Plugins that find devices with a protocol of their own (LIFX, WiZ, Yeelight, Govee's LAN lights, Tuya) aren't suggested yet. A new test checks every bundled manifest.

## v0.6.2 (2026-12-09)

- Plugins › Browse has a new **Found on your network** section. It lists catalog plugins for the devices Runewatt found on your network, over USB or by Bluetooth, that you haven't installed yet. Each one shows the devices it was found for and a Review button that opens the usual install review. **Look again** scans now. Installed plugins' cards now say which of their devices were found. Turning off **Suggest plugins for your devices** hides the section. A What's new entry points it out.

## v0.6.1 (2026-12-09)

- Runewatt looks for devices that catalog plugins are for. About 45 seconds after start, and then every half hour, it browses the mDNS service types and sends the SSDP searches that plugins' `discovery` sections name, lists the USB serial devices plugged in, and reads Bluetooth advertisements it already hears. It never starts a Bluetooth scan itself. It matches what it heard against each plugin's newest release. Where a pattern is about the maker or model, it fetches the device description only from the device that answered. No plugin runs and nothing leaves the network. Results come from the new `runewatt/plugins/discovered` command, and `runewatt/plugins/discover` scans on demand. The new **Suggest plugins for your devices** setting (Settings › Network › Finding devices) turns it off.

## v0.6.0 (2026-12-08)

- Plugins can describe what their devices look like when they announce themselves on the network: mDNS service types, SSDP search targets, USB ids and Bluetooth advertisements, with optional name patterns. This goes in a new `discovery` section of the manifest. The section is data only, it is checked when the package is read, and the catalog carries it. It is the first step toward pointing people at plugins for devices already on their network, without running any plugin. See docs/plugins.md, "Discovery".

## v0.5.36 (2026-12-05)

- Plugin entity names follow the language picked in the browser. An entity a plugin names by `translation_key` (and nobody has renamed) was named in the server's language when it registered. The web app now asks for the plugin's entity names in both languages, and where the friendly name is, or ends in, the server's, shows the browser's instead, on every page.
- The browser-language lookup tolerates a stand-in `navigator` that throws when read.

## v0.5.35 (2026-12-08)

- Plugins: a theme pack's previews sit side by side across its card instead of stacked in a narrow column beside it. When there are more than fit, scroll or swipe along them, or use the arrows at either end; each preview snaps into place.

## v0.5.34 (2026-12-05)

- The Zigbee2MQTT and Z-Wave JS UI pages (Settings › Radios) work again. Since v0.5.6 they reloaded over and over or broke partway, because the scripts they load on demand were refused: the page runs sandboxed, and those loads, and every request in browsers that block cookies from other sites (Safari), came without the page's cookie. Now the program's static files load for any live link, and the page's own requests are let in by the proof only it holds. The page itself still needs the cookie, and everything else needs the proof.
- The menu's Plugin pages list copes with a server that answers with no list, rather than throwing.

## v0.5.33 (2026-12-05)

- Phones: short pages start right under the app bar instead of halfway down the screen.
- Missing spaces before links on Entities, This device and Accounts are back, and "Sam Rivera , signed in as" lost its stray space.
- Plugins: the tabs fit a 360-pixel phone, catalog cards no longer repeat their category as a tag, Install from GitHub and Private plugin registries sit side by side at one width, and the remove button matches the others at the end of the row.
- Energy: device bars all start and end at the same place, phones put the bar under the name instead of squashing it, and the tiles stay two to a row.
- Icon pickers show a readable name ("Door open") instead of "mdi:door-open", and fit in the Helpers form. Helper type cards no longer stretch.
- Device trackers, people, zones, the sun, scripts and other helper and device types get their own default icons instead of a dot. The ⋯ menu icon is easier to see.
- Settings: access token columns line up from row to row, number fields keep one width whatever their unit, and the Access tokens, API and MCP and Connection titles match the other settings pages. Connection gets its description.
- Phone app rows wrap their buttons under the phone on narrow screens, with a phone icon in the heading. License names wrap between words, and the developer filter chips have a gap before their counts.
- The automations mode switcher no longer looks pinched when it wraps, script rows hide the entity id on phones, and theme contrast checks no longer read "Text on accent on accent".

## v0.5.32 (2026-12-05)

- The plugins page has a tab each for installed plugins and installed theme packs, and a Browse tab for the catalog of both, with Plugins and Themes chips.
- A search box next to the tabs finds installed plugins and theme packs by name, publisher, tag or summary, and searches the catalog when browsing.
- A plugin's Settings (or Permissions) button comes first in its row.
- Plugin pages appear in the menu (as Pages in the side rail) only once an installed plugin has a page, and the Plugin pages view is restyled to match the rest of the app.
- The Settings button in the side rail no longer shows a connection dot and status line, and the phone menu no longer shows Connected. Losing the connection is still shown by the offline banner and page.
- Theme cards no longer show a "Theme" tag beside their Theme badge.

## v0.5.31 (2026-12-05)

- A plugin whose start-up fails with an error, such as a cloud service that didn't answer, is no longer treated as a crash. It shows as Retrying with the error and tries again on its own with backoff (up to five minutes), for as long as it takes. It is never disabled for this, and no crash is counted. A trap or timeout during start-up is still a crash.
- The plugins page has a Try now button for a plugin that is retrying.

## v0.5.30 (2026-12-05)

- When the server refuses a settings change, the message now reads in the language picked in the web app, with the app's own label for the setting. WebSocket errors from extensions can carry `translation_key` and `translation_placeholders`, as Home Assistant's do; `runewatt/settings/update` sends `srv.err.<reason>` keys. The reasons and their English are listed once in `settings.rs`, and a test keeps the web app's copy in step. A reason the app doesn't know shows in the server's English.

## v0.5.29 (2026-12-05)

- The server settings pages (Home, Network, Plugins, Limits, Server, Home Assistant, Backups and Radios) are translated into all 21 languages of the web app: page names and blurbs, section titles, each setting's label, help and choices, and the startup values. Text a plugin adds still shows as the server sent it.
- A "New in Runewatt" entry and a pip on the first section of each server settings page.

## v0.5.28 (2026-12-05)

- The server settings can now be translated in the web app: their pages, sections, labels, help, choices and startup values are looked up by key and keep the server's English where there's no translation yet, as for a choice a plugin adds. English keys for all of them, and a test that keeps them word for word with the server's own text.
- The "Applying settings" message is translatable.

## v0.5.27 (2026-12-05)

- docs/home-assistant-comparison.md brought up to Home Assistant 2026.12 and Runewatt v0.5: a new "Running a whole house" table of the services each needs, Translation and Accessibility rows, code cards, the new backup destinations, four review rounds, Home Assistant's Marketplace and Link, and a longer list of what would close the gaps.

## v0.5.26 (2026-12-05)

- An automated accessibility check: every page, every Settings page, an automation, script and scene editor and an open entity drawer are run through axe in the demo house on each build, and any problem it can find fails the build.
- Fixed what it found: a sheet's heading no longer counts as a second page banner while the sheet is open; the energy chart's bars are named and reachable by a screen reader; the media card's progress bar has a name; a camera picture is described rather than repeating the card's name; the license list's project links are no longer hidden inside each row's toggle; settings sections no longer share a name with their page; the theme editor's list of themes and its import field are named; heading levels in the scene and theme editors run in order.
- docs/ui.md describes what Runewatt does for screen readers, the keyboard and contrast themes, and how it's tested.
- What's new: Better with a screen reader and the keyboard.

## v0.5.25 (2026-12-05)

- Runewatt now works with Windows contrast themes and other forced-colors modes. Cards, buttons and tiles keep their edges, and focus is always a visible outline. The current tab, choice and page show in your theme's selection color. Switches show on and off, sliders show how far they're set, and charts keep their own colors so each line matches its legend.
- A test keeps the contrast-theme styles loaded, keeps them to your theme's colors, and checks that every switch is one they draw.

## v0.5.24 (2026-12-05)

- Tabs, choice buttons and the dashboard's More menu now work with the arrow keys. Tab goes into a group once, on the current choice, and the arrows (and Home and End) move inside it. This covers the editor views, plugin tabs, appearance choices, entity filters, theme editor options, helper kinds and token presets.
- The thermostat's modes and the home-mode switcher only move with the arrows; Space or Enter chooses, so passing over Off or Away doesn't set it.
- The More menu opens on its first item, Esc closes it and returns to its button, and tabbing out closes it.
- Dashboard tabs are links, and the open one is marked as the current page. They no longer claim to be tabs.
- When a field has a problem, its message is now read with it: automation step fields, the JSON boxes, a card's template and text, and sign-in. A step field's name is just its label again, not its label plus every message.
- A token permission pattern that won't work now says so in words, with an example, not only with a red border.
- Tests keep the arrow keys on every tab list, choice group and menu, and keep every field marked invalid saying why.

## v0.5.23 (2026-12-05)

- Charts now say what they show. A screen reader hears each line's latest reading, low and high, and since when, on chart cards, the entity history and the Performance page. Before, it heard only "History of …" or nothing.
- An entity's history has a Show as table link: the last 24 hours as hourly averages, or each state change with its time. Chart cards keep the same table for screen readers.
- The climate dial is a named group around its slider, and a chart card with no title is titled in your language ("Last 24 hours"), not always English.
- A test fails if a drawing is neither labeled nor hidden from screen readers.

## v0.5.22 (2026-12-05)

- Opening a page now moves keyboard focus to it, and a screen reader says which page opened. Before, focus stayed on a menu link that was gone and nothing was said. Between settings pages, focus goes to the page that changed, not back to the top of the settings menu.
- The automation, script and scene editors have a heading with the item's name, so a screen reader can jump to it.
- There's one main landmark per page; the editors, the settings pages and the Frame TV gallery no longer put a second one inside it.
- Tests keep focus and the announcement working, keep one main landmark, and keep a heading on every page.

## v0.5.21 (2026-12-05)

- What a screen reader announces is now in your language everywhere, including the climate dial, picture card badges (which also read the state as shown, not its raw value), the plugin logs, token buttons and theme previews.
- The icon picker, private plugin registries, plugin logs, the permissions sheet's limits and interfaces, the theme-pack preview, and a few buttons and empty messages were still English in every language; they're translated now.
- A test fails if an English label is written straight into a page again.

## v0.5.20 (2026-12-05)

- Move dashboard cards from the keyboard: while editing, focus a card's grip and use the arrow keys to move it one place, or Home and End to go to either end of its section. Past the end of a section it moves into the next one.
- A screen reader hears where the card landed, like "Notes: 2 of 4 in Kitchen", and focus stays on the card's grip.

## v0.5.19 (2026-12-05)

- Screen readers read what a dashboard card shows: a card you tap is a button named by its name and value, it says what a tap and a hold do in your language, and a toggle card says whether it's on.
- A card with buttons of its own, like a picture card with badges, gets a separate button for the keyboard, so its badges aren't buried inside another button.

## v0.5.18 (2026-12-05)

- The weather card shows forecasts for Home Assistant weather entities too: it subscribes with the new WebSocket command `weather/subscribe_forecast`, which reads a weather entity's forecast attributes or asks `weather.get_forecasts`, and sends the forecast again whenever it changes.

## v0.5.17 (2026-12-05)

- Hungarian, Romanian and Russian in the plugin common dictionary (24 languages): a plugin that points at `@common.*` entries reads in them with nothing more to do, for a server set to one of them and for anyone whose browser is. Romanian gets its plural rule (`one`, `few` for 0 and 2 to 19, `other` with "de": "20 de minute"). The web app itself isn't in these three yet and reads English for them.

## v0.5.16 (2026-12-05)

- Plugin names, descriptions, settings forms and consent sheets follow the language picked in the web app, not only the server's: `runewatt/plugins/*` commands take a `language`, which the web app sends with each one (and the store refreshes when it changes). Without one, the server's language is used, as before. Entity names, service text and the server settings form still follow the server's language.

## v0.5.15 (2026-12-05)

- An SFTP plugin (`plugins/sftp`) for backup copies on a NAS or any machine on your network with an SSH server. It has its own small SSH client (curve25519-sha256, `ssh-ed25519` host keys trusted on first use or pinned, `chacha20-poly1305@openssh.com`, strict key exchange, re-keys the server asks for) and signs in with an ed25519 key it makes, whose `authorized_keys` line it shows, or a password. Copies go up in 1 MiB parts as `name.part` and are renamed into place once complete; a dropped connection costs one reconnect.
- The plugin harness has a fake SSH server with SFTP, checked against the OpenSSH 9.9 `sftp` client, including a re-key mid-transfer.

## v0.5.14 (2026-12-05)

- A Google Drive plugin (`plugins/google-drive`) for off-site backup copies. It signs in with your own Google OAuth client (type "TVs and Limited Input devices") and a code entered at google.com/device, keeps copies in a folder it makes with the `drive.file` scope only, and moves them in 1 MiB resumable parts. Tested against a fake Drive in the plugin harness.

## v0.5.13 (2026-12-05)

- A OneDrive plugin for off-site backup copies (`plugins/onedrive`). It signs in with a Microsoft app registration of your own through a code entered at microsoft.com/devicelogin, keeps Microsoft's replacement refresh tokens, and can reach only its app folder. Backups go up in upload-session parts of 960 KiB and come back in ranged parts, and the sign-in is never sent to the upload and download addresses. It's in the bundled plugin catalog.
- The trust anchors Runewatt ships for its plugin catalogs are kept in step with each release, so a first-party plugin added later verifies on servers set up earlier.

## v0.5.12 (2026-12-05)

- Plugins can translate their pages: titles, text, and button and form labels go in a `ui_pages` section of the plugin's translation files, checked against the manifest by `rwp pack`. Each reader sees plugin pages and plugin names in the language picked in their browser, and open pages reload when it changes (docs/localization.md#plugin-pages).
- The Samsung TV plugin (0.2.1) ships its Frame gallery title in all 21 app languages.

## v0.5.11 (2026-12-05)

- Plugin pages, plugin cards, the Frame gallery, Settings › Performance and plugin dashboard suggestions are now translated into all 21 app languages. Performance figures use the app language's number and percent formats.

## v0.5.10 (2026-12-05)

- Declarative plugin interfaces: a plugin's signed manifest can describe pages, device sections and dashboard cards made of text, confirmed buttons, forms and a host-owned photo gallery. Runewatt renders them with its own components; plugins can't supply HTML, CSS, JavaScript or URLs, and the server rechecks the plugin, its digest, the entity, the viewer and the service on every action. New interfaces need consent on install or update. See docs/plugin-ui.md and the security review in docs/reviews/plugin-ui-security.md.
- Samsung TV (local) 0.2.0: a Frame gallery for Art Mode. Browse My Photos, preview thumbnails, upload photos (re-encoded in the browser without EXIF or location), show one, switch Art Mode and run the slideshow. Uploads use a reviewed non-privileged port range on the configured TV only, and write-only service fields keep photo bytes out of events and activity. See docs/frame-gallery.md; the demo house has one.
- A Plugin pages list in the navigation, a Plugin card for dashboards, and plugin sections in a device's details.
- Dashboard suggestions from plugins: a plugin can propose a dashboard built from its own discovered entities (iAqualink 0.1.1 proposes a pool page). Preview it under New dashboard; nothing is saved until Add dashboard.
- Theme families: a theme can name its `family` and `variant`, and the theme picker shows a family as one choice with a swatch per palette (the Linen and Neon Arcade packs use it, and their Morning glance and Game night templates are fuller).
- Settings › Performance: the Runewatt process's CPU and memory, and its container's or service group's, over the last ten minutes.
- The Entities page shows where each entity comes from (a plugin, Home Assistant or Runewatt itself) and finds entities by it.
- Pages switch without the fade, the page width no longer jumps when a scrollbar appears, and the connection dot in the navigation is steady rather than blinking.
- async-hello and async-lan 0.1.1 no longer tell you to turn on the retired async setting.

## v0.5.9 (2026-12-05)

- The app offers to reload for a new version only when the waiting build is really different from the page that's running. The service worker reports its build files, so a page that's already newer than its worker no longer gets a stale "new version" toast.

## v0.5.8 (2026-12-05)

- Plugins built for the async contract (`runewatt:plugin@0.3.0-draft`) load without a setting: the manifest picks the contract and linking checks the component implements it. The **Experimental async plugins** setting is retired, and a saved "off" is ignored; embedders can still turn draft support off in the host policy.

## v0.5.7 (2026-12-03)

Includes the settings, plugin management, and radio security improvements prepared for 0.5.6. Updates the radio integration regression test for browser-bound admin sessions; the obsolete anonymous-link expectation blocked the previous release.

## v0.5.6 (2026-12-03)

- Settings that previously needed a restart can be applied through a global Apply button.
  Runewatt reinitializes services inside the same process; clients reconnect automatically.
  Deployments started with `--no-demo` hide and reject the demo setting.
- Plugin browsing separates themes, adds descriptive tags and palette previews, groups
  repeated permission chips, and distinguishes plugin configuration from account access.
- Required manifest permissions are enforced (including ecobee cloud access); large
  resource requests are highlighted. Plugin CPU meters use a 0–100% scale, entity counts
  link to filtered entities, and administrators can inspect recent plugin logs.

- Bind Zigbee2MQTT and Z-Wave JS UI access to a secure browser cookie and a live admin sign-in. Recheck proxy requests and open connections, revoke access on logout, and require HTTPS when opening the radio interfaces.

- Give selected controls and navigation palette-owned colors, independent of the global action accent. Keep Phosphor selections green, Nocturne gold, and other palettes aligned with their own colors, with readable selected text and checkmarks.

## v0.5.5 (2026-12-03)

- Add admin-managed private plugin registry credentials in Plugins → Browse, with masked tokens, server-wide persistence, and backup exclusion. Restrict authenticated registry token exchanges to the registry's origin (or Docker Hub's known authentication service).
- Bundle offline Pocket TTS in Docker and native archives, with an English model, six permissive voices, voice credits, and an optional noncommercial voice pack for custom builds. Preview speech without a recognition server; existing pipelines keep their choices.
- Publish a signed online plugin catalog hourly and after releases, alongside the demo site. Use immutable release assets, separate catalog and publisher keys, and the bundled catalog as an offline fallback.
- Prefer newer compatible online plugin versions while retaining bundled copies for equal versions; show each plugin only once in Browse.

## v0.5.4 (2026-12-03)

- Ship an offline catalog of 41 first-party integrations and two theme packs in Docker images and native archives. Open Plugins → Browse to review permissions and install; no catalog URL or GitHub account is required.
- Discover the native bundle beside the executable and register its narrowly scoped release signing key. Preserve installed plugins, configuration, and prior release keys when upgrading.
- Exclude development examples and security fixtures from distribution. Release checks verify the complete catalog and install a theme through the real plugin API in both Docker and native builds.

## v0.5.3 (2026-12-03)

- Animate the rune once on sign-in: a quick upward stroke flows into a lightning bolt and flash. Click the About logo to replay it; reduced-motion preferences show a still logo.
- Use the locally bundled Outfit font for the Runewatt sign-in title.
- Preload fonts and prevent late font swaps from shifting the sign-in layout on slow connections.

## v0.5.2 (2026-12-03)

- Bundle Material Design icons under `mdi:` and Runewatt icons under `rune:`, with a searchable, keyboard-accessible picker and a stable scrolling grid. Admins can upload namespaced icon sets shared across the server and included in backups.
- Add About to the settings list with a readable version and a compact, searchable dependency and license inventory.
- Bundle the home location map locally and support coordinate entry without third-party map requests.
- Improve theme link and control contrast, remove glass speckling, and use a fading proportional thumb for settings navigation.
- Replace paged lists with continuous scrolling and preserve the full scroll extent for known local lists.

## v0.5.1 (2026-12-02)

- Settings fills the viewport with independent sidebar and content scrolling, tighter heading spacing, and room below the last setting. Theme changes no longer cause overlap or extra page scrollbars.
- Theme styles have stable cards with palette swatches. Add Slate and Graphite to Nocturne, three palettes each to Morning Glass and Frosted, and group Risograph under Signal, Brutal under Webring, and Synthwave under Frosted. Existing selections remain supported.
- Glass surfaces use translucent fills and backdrop blur with clearer edges. First-step and new-feature indicators use contrasting colors chosen for each palette, with notice tokens available to imported themes.
- MQTT passwords, generated access tokens, backup recovery keys, and access links start hidden with explicit reveal controls. Copying works while hidden. Backup key guidance distinguishes one-time web retrieval from server-side retrieval.
- The demo notice floats without moving page content. First-step navigation and its tray have improved sizing, spacing, and borders.

## v0.5.0 (2026-12-02)

- Settings categories scroll independently of the page, with their own narrow scrollbar.
- Configuration fields no longer invite 1Password to generate or save account passwords. Account sign-in and password forms retain autofill.
- Pick your home location on a zoomable OpenStreetMap map, adjust the pin, and save when ready. Coordinate entry and device location remain available.
- Interrupted owner setup returns to choosing a username and password. New users get introductory first-step notes instead of a backlog of release flags.

## v0.4.112 (2026-11-30)

- The message when a change can't be made offline, and the error for importing a theme with a built-in theme's id, are in every language.

## v0.4.111 (2026-11-30)

- Decimal numbers on the thermostat card, in the voice test and in theme contrast checks use your language's decimal mark (21,5 in German).

## v0.4.110 (2026-11-30)

- The map card's directions and accuracy are in every language, and the clock card, device numbers, note values and the last-run times follow the language chosen in Runewatt rather than the browser's.

## v0.4.109 (2026-11-30)

- The chart card's screen reader label names its devices in your language, and the script run form's field checks and required mark are in every language.

## v0.4.108 (2026-11-30)

- The statistic card's labels and period, the logbook and button cards' default names, and "Unavailable" on glance and list cards are in every language.

## v0.4.107 (2026-11-30)

- Page titles, in the browser tab, the phone header and the offline page, are in every language, and the tab follows a change of language right away. A test checks every route has one.

## v0.4.106 (2026-11-30)

- The offer to reload when a new version is ready, and the button card's confirmation hint and done message, are in every language.

## v0.4.105 (2026-11-30)

- The descriptions of the built-in themes on the Appearance page are in every language.

## v0.4.104 (2026-11-30)

- The voice assistant's own replies when something goes wrong ("No answer.", "That took too long to answer."), a shared dashboard's "can't do that", the messages when the phone app doesn't hand over its sign-in or the connection drops before a change is saved, and the toasts when a plugin starts or stops now show in all 21 languages.

## v0.4.103 (2026-11-30)

- The messages that check a server setting before it's saved ("Enter a whole number.", "isn't an IP address", length limits and the like) now show in all 21 languages, with the right plural forms.

## v0.4.102 (2026-11-30)

- The room card's chips (playing, motion, open, how many lights are on) and its lights button now show in all 21 languages. Fixed: outside English, device names in the generated Home dashboard's "Whole home" section could lose their first words, because the section was taken for a room once its title was translated.

## v0.4.101 (2026-11-30)

- The camera player (connecting, retrying, "Live" and "Snapshots"), a code card's reasons it can't run, the reminder to set your home's location, the script run form's buttons, and the "Skip to content" link now show in all 21 languages.

## v0.4.100 (2026-11-30)

- The device tiles now speak all 21 languages: the thermostat's "Heating to" line and mode buttons, the media player's controls, the lock's "Tap again to unlock", the blind's open, stop and close buttons, and the labels screen readers hear on every tile. Sensor history lines show their times and numbers the way the app's language writes them.

## v0.4.99 (2026-11-30)

- The weather and alarm panel cards now show in all 21 languages: weather conditions (on the card and wherever a weather entity's state is shown), humidity and wind, the alarm's states, arm and disarm buttons, and its keypad. The forecast's days and hours follow the app's language instead of the browser's. The map and list cards' empty messages and the "isn't available" card are translated too.

## v0.4.98 (2026-11-30)

- An entity's settings (its name, icon, area, voice access and other names) and the short messages after saving, importing, installing a plugin, reconnecting or stopping a script now show in all 21 languages, as does the offer to save a passkey.

## v0.4.97 (2026-11-30)

- The web app now shows the errors when signing in with a password or passkey, and the messages when a dashboard or theme is saved or turns out not to be valid, in all 21 languages. A new dashboard section is named in your language too. The check that every translation has the right placeholders runs over 10 times faster.

## v0.4.96 (2026-11-30)

- The Home dashboard Runewatt makes until you save your own names its sections in your language (Whole home, and Lights, Cameras and so on in a home without rooms); section ids stay the same in every language.

## v0.4.95 (2026-11-30)

- The errors when connecting to a server or signing in are translated into all 21 languages (a wrong address, a refused token, a server that can’t be reached, a passkey that wasn’t made).

## v0.4.94 (2026-11-30)

- The errors and warnings when you import an app theme are translated into all 21 languages, including its contrast checks.

## v0.4.93 (2026-11-30)

- The dashboard theme checker’s error messages are translated into all 21 languages (colors, backgrounds, shadows and contrast floors).

## v0.4.92 (2026-11-30)

- The dashboard editor’s error messages are translated into all 21 languages (checking a dashboard, its cards and their text templates).

## v0.4.91 (2026-11-30)

- The code card editor’s error messages and the theme preview are translated into all 21 languages.

## v0.4.90 (2026-11-30)

- The Developer page is translated into all 21 languages (the REST and WebSocket reference around the server’s own descriptions, and the MCP guide and its tools).

## v0.4.89 (2026-11-30)

- The Accounts page is translated into all 21 languages (your password, passkeys, the first-run token, people and who’s home), and so are its messages from the server.

## v0.4.88 (2026-11-30)

- The Voice page is translated into all 21 languages (speech services, trying speech, pipelines, satellite states and what voice can use).

## v0.4.87 (2026-11-30)

- The Code cards page is translated into all 21 languages (the editor, the permission prompt, what a card can use and the example cards), and so are the one-line descriptions of each Settings page.

## v0.4.86 (2026-11-30)

- The Helpers page is translated into all 21 languages: each kind of helper and what it's for, the form's fields and the problems it points out, and weekday names in the reader's language.

## v0.4.85 (2026-11-30)

- The Tokens page (the token list, kinds, revoke confirmation and which tokens made which) is translated into all 21 languages.

## v0.4.84 (2026-11-30)

- Creating an access token (presets, custom permissions, the risk summary and the one-time reveal) is
  translated into all 21 languages.

## v0.4.83 (2026-11-30)

- Token permissions, presets and each token's recent activity are translated into all 21 languages.

## v0.4.82 (2026-11-30)

- The This device page (installing the app, the wall tablet, notifications and phone apps) and the
  settings search are translated into all 21 languages.

## v0.4.81 (2026-11-30)

- Writing and scanning NFC tags speaks every language, errors from the phone's reader included.

## v0.4.80 (2026-11-30)

- Backups speak every language: the backup key, making, downloading and uploading backups, off-site copies, and restoring one, with dates in your language's format.

## v0.4.79 (2026-11-30)

- The Z-Wave panel speaks every language: setting up Z-Wave JS UI, adding and removing devices, secure pairing with its PIN, and adding by QR code.

## v0.4.78 (2026-11-30)

- The USB sticks panel speaks every language: finding sticks, the Docker and permission steps, and setting up, pairing and running Zigbee2MQTT.

## v0.4.77 (2026-11-30)

- Bringing over a Home Assistant setup speaks every language: the folder picker, the running-Home-Assistant form, the preview counts and its errors.

## v0.4.76 (2026-11-30)

- On the server settings pages, Where your home is, the Home Assistant bridge status, and each setting's buttons, tags and hints speak every language.

## v0.4.75 (2026-11-30)

- The Connection and Areas settings pages, and the notes around the server settings (admin only, restart needed, set at startup), speak every language.

## v0.4.74 (2026-11-30)

- A plugin's trust notes (who built it, and how sure Runewatt is) and its settings form, with its error messages, speak every language.

## v0.4.73 (2026-11-30)

- The permission sheet for installing plugins and theme packs speaks every language, down to each permission's title and description.

## v0.4.72 (2026-11-30)

- The Plugins page speaks every language: the installed list, the catalog, installing from GitHub and the separate plugin process card.

## v0.4.71 (2026-11-30)

- The Energy page speaks every language: its meters, figures, chart, table, setup help and warnings about sensors that can't be used.

## v0.4.70 (2026-11-30)

- The sentences that sum up each trigger, condition and action ("When Hallway motion changes to “on” for 2 min"), durations, weekdays, and the step names in problem messages now read in your language.

## v0.4.69 (2026-11-30)

- The trigger, condition and action menus in the automation editor, and every field label and hint on a block, now show in your language.

## v0.4.68 (2026-11-30)

- The review sheet for proposed automations and changes is translated into all 21 languages: who proposed it and through what, what it does, the permissions it would run with, the problems to fix first, what changed, and the approve and discard buttons. Trigger, condition and action cards show their problem and warning counts, Kind, Form and their move and remove buttons in your language, and the automation toasts ("Turned off", "Pending version discarded") are translated too.

## v0.4.67 (2026-11-30)

- More of the automation pages are translated into all 21 languages: the When / And if / Then sections and their add buttons, the run trace (dry-run badge, true and false, timed out, passes, details), "Why didn't it happen?" with its explanations of why an automation stayed quiet, and the home mode switch above the automation list. Lists of triggers and entities in those explanations are joined the way your language joins them.

## v0.4.66 (2026-11-30)

- The automation editor is translated into all 21 languages: the header and save buttons, the proposed, needs-attention and pending-version banners, the name, id and run-mode fields, the Check panel's problem count and permissions, the dry run and history replay, the Runs list and the earlier versions. The status line under the name ("On · ran 5 minutes ago") and what an automation is missing ("light.porch and action hue.scene are gone") read in your language too.

## v0.4.65 (2026-11-30)

- The dashboard theme editor is translated into all 21 languages: the theme shelf, every color and device-state name, the contrast checks, type, layout, card styles ("Tile cards"), backgrounds, icons and motion, the save and apply bar, and the live preview's sample cards. A duplicated or new theme is named in your language ("Ocean (copy)"). "Capitalise headings" is now spelled "Capitalize headings".

## v0.4.64 (2026-11-30)

- The script editor is translated into all 21 languages: its header, Run and Stop, the steps' heading, the name, id, fields and how-it-runs panel, the JSON view, the Check panel, and Last runs. How a run ended (Finished, Failed, Stopped, Conditions not met) is translated wherever runs are listed, in the automation editor and its Why panel too. A new script is named "New script" in your language.

## v0.4.63 (2026-11-30)

- The scene editor is translated into all 21 languages: its header and status, the entity rows and their controls, adding entities or a whole room, the id and icon, the JSON view, and the Check and It needs panel. The state choices and each row's summary ("On, brightness 20%") use your language's words too. Its shared pieces (Unsaved changes, the problem count, id rules, leaving without saving) are ready for the script and automation editors.

## v0.4.62 (2026-11-30)

- Each card type's options in the card editor are translated into all 21 languages: chart styles, list filters, glance columns, button icons, rooms, forecasts, the note card's formatting hint, logbook and statistic spans, alarm panel arming buttons, and clock faces. So are "When tapped or held" with its actions, and "Show only when…" with its rules and add buttons. Screen sizes (phone, tablet, desktop) are translated in a card's "Shown when" note too.

## v0.4.61 (2026-11-30)

- The card editor is translated into all 21 languages: picking a card type, the title, devices, width and height, each card type's own settings (slider, gauge, camera, chart span, text and its live-values hint, code card and config, buttons and when they ask first), card colors and their contrast check, and the buttons at the foot. A new Buttons card's first button is labeled from the common dictionary ("Turn off" in your language).

## v0.4.60 (2026-11-30)

- Editing a dashboard is translated into all 21 languages: the card types and what each is for, the tools on each card (move, resize, edit, remove), a section's title, columns, width and move/delete buttons, Add card, and the line that says when a hidden card or section shows ("Shown when Hallway motion is on"). A section's "2 lights on" note and a badge for a missing device follow the language too.

## v0.4.59 (2026-11-30)

- Renaming a helper's entity (Settings › Entities, or `config/entity_registry/update` with `new_entity_id`) no longer replies before the helper's state is there under its new id. The rename was moved twice at once, by the call and by the registry watcher, and the second could finish first and reply too early; now the second waits for the first.

## v0.4.58 (2026-11-30)

- The share sheet is translated into all 21 languages: who a link is for, which dashboards it opens, view only or controls, the optional PIN, when it stops working, and the list of links with when each was last used. The Copy button used across Settings is translated too.

## v0.4.57 (2026-11-30)

- The dashboard sheets are translated into all 21 languages: New dashboard (name, templates, import), Dashboard theme, and the question before a card's button runs a sensitive action. So are a shared link's PIN prompt and the page shown when a link has expired, is incomplete, or can't reach the home.

## v0.4.56 (2026-11-30)

- Home's greeting and its one-line summary of the house ("3 lights are on in the kitchen. It's 21° inside and 9° out. The front door is locked.") are translated into all 21 languages. Each language puts the tappable parts where its sentence needs them.

## v0.4.55 (2026-11-30)

- The dashboard page is translated into all 21 languages: Edit, Theme, Share, Duplicate, Export, the editing bar (Undo, Redo, section layout, Save), the shared-link pill, the empty and offline pages, and the delete and reset questions.
- A browser that reports no language list no longer stops the app from picking one.

## v0.4.54 (2026-11-30)

- The NFC tag page (Run the automations a tag starts) and the page for something shared to the installed app are translated into all 21 languages.

## v0.4.53 (2026-11-30)

- What's new is translated into all 21 languages: the tray's buttons and headings, the way to each new thing where the app already names it, the gold pips' cards and Got it, and "Marked 3 new things seen" with its Undo. The notifications region and its Dismiss button are too. The new things themselves are still described in English.

## v0.4.52 (2026-11-30)

- The quick actions palette (Ctrl+K) is translated into all 21 languages: its commands ("Turn off Porch light", "Use the Dusk theme"), groups, voice prompts, microphone messages and the Yes on a voice question.

## v0.4.51 (2026-11-30)

- The entity drawer (its state, who changed it and how, the last 24 hours, attributes and Copy), the offline and reconnecting banners, the page shown while offline, and the demo house strip are translated into all 21 languages.
- "Changed 5 min ago by Sam, from the app" and the logbook's who-changed-it follow the language you picked, and so do the dates and times in the offline banner.

## v0.4.50 (2026-11-30)

- The Entities page is translated into all 21 languages, and its type filters use the names from the shared dictionary plugins use (Light, Thermostat, Binary sensor).
- The "5 min ago" times on cards, in the entity drawer, the logbook and token activity now follow the language you picked.

## v0.4.49 (2026-11-30)

- The Automations, Scripts and Scenes lists are translated into all 21 languages: headings, buttons, search, the review queue, states, and the empty and unsupported-server messages.
- "Ran 5 minutes ago" and other relative times now follow the language you picked in Settings › Appearance (they used the browser's, or were English only).

## v0.4.48 (2026-11-30)

- The sign-in page is translated into all 21 languages: the pitch, the demo house panel, the password, passkey and access-token forms, and their errors.

## v0.4.47 (2026-11-30)

**LAN agent: UDP**
- Plugins that use UDP (bulbs and plugs that answer datagrams, broadcasts and multicasts) now work through the LAN agent too, so every local-network feature a plugin can use goes through it. Datagrams to or from addresses outside the agent's allowed subnets are dropped and logged. `lan-agent.toml` gained `udp_ports`.

## v0.4.46 (2026-11-30)

**LAN agent: listening and announcing**
- Plugins that listen on the network, like the HomeKit bridge, now work through the LAN agent. The agent listens on its LAN side, turns away clients from outside your allowed subnets, and hands each connection to Runewatt. mDNS announcements go out from the agent with its own address and are withdrawn when the plugin stops. `lan-agent.toml` gained `listen_ports` and `advertise_ip`.

## v0.4.45 (2026-11-30)

**LAN agent in the image**
- The Runewatt image now includes `runewatt-lan-agent`, so the agent runs as a second container from the same image (docs/lan-deployment.md, option C, has the compose file). `runewatt-lan-agent --ping <socket>` checks that Runewatt can reach it.

## v0.4.44 (2026-11-30)

**LAN agent setting**
- Settings › Local network › LAN agent (or `--lan-agent`) points Runewatt at a LAN agent, by socket path or `tcp://ip:port`. Plugins then reach your network only through the agent, and if the agent doesn't answer, plugin network calls fail instead of quietly using this machine's network. The HomeKit bridge, mDNS announcements and UDP don't go through the agent yet.

## v0.4.43 (2026-11-30)

**LAN agent: the first piece**
- `runewatt-lan-agent` is a small program that can be Runewatt's only door to your network. It enforces its own limits from `lan-agent.toml` (subnets, ports, internet hosts, a deny list and connections per minute), however the server asks. The server's side of it handles lookups, HTTP, device connections (with TLS kept in the server), mDNS, SSDP and Wake-on-LAN. Listening for HomeKit, announcing, UDP, the setting that switches the server over, and a container image come next (docs/lan-deployment.md, option C).
- Fixed: the Dropbox plugin's tests and formatting, which stopped v0.4.38 from releasing.

## v0.4.42 (2026-11-30)

**Settings › Appearance in your language**
- The Appearance page (light and dark, themes, accent color, importing and exporting themes), where the Language picker is, is now translated into all 21 languages. Theme names and descriptions stay as their authors wrote them.

## v0.4.41 (2026-11-30)

**States in your language, from the shared dictionary**
- The states of things on tiles, lists and the entity drawer (On, Off, Locked, Open, Away, Heat to 21°, Armed home, Unavailable, …) now show in the language the web app is in. They come from the plugin common dictionary, so plugins and the app share one set of translations, and a state the dictionary gains is translated in both.
- Changed: an occupancy sensor that's on reads "Detected" (it read "Occupied"), a vacuum heading back reads "Returning to dock", and a thermostat with no target temperature reads just its mode ("Heat", not "Heat to").
- For contributors: `common('state.locked')` in `web/src/i18n` reads a dictionary phrase in the app's language; the web build bundles `crates/runewatt-pkg/locales/common/`, and the Docker image's web stage copies it in.

## v0.4.40 (2026-11-30)

**The web app speaks your language: the start**
- The web app now shows in your browser's language, or the one picked in the new **Settings › Appearance › Language** (kept in this browser). It has the 21 languages of the plugin dictionary: Czech, Danish, German, Greek, English, Spanish, Finnish, French, Italian, Japanese, Korean, Norwegian, Dutch, Polish, Portuguese (Brazilian and European), Swedish, Turkish, Ukrainian, and Simplified and Traditional Chinese.
- Translated so far: the navigation rail, the phone menu, the connection status and the names of the Settings pages. The pages themselves are still in English, and text the server sends follows the server's language.
- For contributors: `web/src/i18n` has `t()` with typed keys, plurals and the server's fallback chain (`pt-AO` reads `pt-PT`, then `pt`), and loads a language only when it's wanted. Tests keep its languages the same as the dictionary's, and every translation's placeholders the same as the English. See docs/localization.md, "The web app".

## v0.4.39 (2026-11-30)

**Finnish, Greek and Ukrainian in the common dictionary**
- The plugin common dictionary (`@common.*`: states, device classes, settings labels, messages, durations) now has Finnish (`fi`), Greek (`el`) and Ukrainian (`uk`), 21 languages in all. Plugins that point at it are shown in these languages without shipping a word of them.
- Ukrainian durations and messages use all its plural forms ("1 хвилина", "3 хвилини", "5 хвилин", "21 хвилина"), checked by tests like the other languages.

## v0.4.38 (2026-11-30)

**Backups to Dropbox**
- A new plugin, **Dropbox** (`plugins/dropbox`), keeps off-site backup copies in Dropbox. It signs in with a Dropbox app of your own (App folder access), so it reaches only that app's folder: put in the app's key and secret and a one-time code from Dropbox's authorize page, and it keeps the refresh token it gets for it. Then choose **Dropbox (a plugin)** under Settings › Backups › **Copy each backup to**. Copies are encrypted before they leave, as always.
- Backups go up in 1 MiB parts through Dropbox upload sessions and come back by ranged downloads, into the app's folder or a folder inside it (any name, accents and all). An expired access token is renewed on its own.
- The plugin harness has a fake Dropbox (`fakes::dropbox`) that checks the OAuth exchange, upload offsets, ranged downloads, listing pages and that header values are ASCII, with four tests for the plugin.

## v0.4.37 (2026-11-30)

**Off-site copies can go to a plugin**
- Settings › Backups › **Copy each backup to** now lists plugins allowed to keep copies of your backups, alongside S3-compatible storage and WebDAV. Choose one and each new backup goes to it a part at a time, the oldest copies there beyond the number kept are deleted, and **See what's there** and **Bring back** work as for the others. The Backups page names the plugin that keeps them.
- A plugin's answers are checked at every step: the part size, the state it keeps between steps, and that a part brought back is exactly the part asked for. A transfer id works only for its plugin, and only during the step that names it.
- Fixed: the `runewatt:backup@0.1.0` WIT comment, docs and SDK test gave backup file names as `runewatt-backup-<time>.rwbk`; they are `runewatt-<yyyymmdd-hhmmss>.rwbackup`. Only the comment changed, not the interface.

## v0.4.36 (2026-11-30)

**Plugins can keep backups: the extension**
- A new plugin extension, `runewatt:backup@0.1.0`, lets a plugin keep Runewatt's off-site backup copies (for services Runewatt has no built-in kind for, like Dropbox or Google Drive). It asks for the new **Keep copies of your backups** permission. The server sends short steps (list, put, get, delete), a part of up to 1 MiB at a time, so a backup of any size fits the plugin time limits. Backups reach the plugin encrypted, and the key never does.
- Plugin authors get `runewatt_plugin_sdk::backup` and harness helpers (`backup_put`, `backup_get`, `backup_list`, `backup_delete`) that drive a plugin through the steps the way the server does. See docs/plugins.md, "Backup storage".
- The server doesn't offer plugins as a place for copies yet; that comes next.

## v0.4.35 (2026-11-30)

**AI assistants ask first, and have token presets**
- An AI assistant's MCP `run_api` call that would change more than 10 entities at once, any lock, alarm panel or cover, or tokens, or delete an automation, scene or script, now answers with a preview of what it would do and a one-time code, changing nothing. The same call with the code runs it. The code is good once, for five minutes, for that token and those exact arguments; if what the call would touch has changed, a new preview comes back. A call the token couldn't make is refused as before, and a preview names only what the token can read.
- Settings › Access tokens has new presets for AI assistants: look only, lights, writes automations (drafts for you to review), and runs the home.

## v0.4.34 (2026-11-30)

**Voice: what voice can use, in one list**
- Settings › Voice has a new card, **What voice can use**: everything voice can use, room by room, with a switch on each. Search it to add something voice can't use yet; a lock, alarm panel, garage door or gate shows that voice asks "are you sure?" first.
- The server answers Home Assistant's `homeassistant/expose_entity/list` and `homeassistant/expose_entity` (admins), so HA clients can read and change it too. An entity needs a unique id to keep the choice.

## v0.4.33 (2026-11-30)

**Voice: the user guide**
- docs/voice.md is now the voice user guide: setting up speech services, pipelines, what voice can use and satellites; what you can say, timers and "are you sure?"; your own sentences; the limits; and the API for developers.
- An automation's `conversation` trigger now knows which satellite heard the sentence: `trigger.device_id` is its device and `trigger.satellite_id` its `assist_satellite` entity, as in Home Assistant. Typed sentences leave both null, as before.

## v0.4.32 (2026-11-30)

**Voice step 8: the independent review, and its fixes**
- An independent review of voice's limits (docs/reviews/v0.4-review-voice.md) found seven bugs and four likely problems. All are fixed.
- A satellite, or a speech server, claiming a tiny audio rate could make Runewatt ask for gigabytes and stop. Audio is converted only at 8 kHz or more, a conversion makes at most 64 MiB, and a satellite's microphone is taken as 16-bit, 8 to 48 kHz.
- Push-to-talk audio is bounded in bytes: 8 streams a connection, frames of at most 16 KiB (a bigger one ends its stream), and audio sent after the command is heard is dropped. A `sample_rate` that isn't a whole number is refused rather than taken as 16 kHz, and a sample split across two frames is put back together.
- A long audio chunk that both starts and ends a command now ends it.
- Satellites can answer "are you sure?": the yes they hear next goes ahead. A satellite that disconnects mid-command stops its run, so half a command isn't acted on.
- "Are you sure?" is asked only of a token that could do the thing, and a lock that needs a code is refused at once instead of after the yes. Each person has at most 5 questions waiting.
- Timers can't overflow: a huge duration is refused instead of wrapping to a short timer, and adding time past 24 hours answers "Sorry, timers go up to 24 hours."
- Share links and code-card tokens can't use voice (`assist_pipeline/run`, `conversation/process` and `POST /api/conversation/process`), and `conversation.process` as a service needs a token that can read every entity.
- Push-to-talk in the web app waits up to 3 minutes for an answer, longer than a run can take.

## v0.4.31 (2026-11-30)

**Voice step 7: push-to-talk in the web app**
- Quick actions have a microphone button: press it and say a command instead of typing it. It shows when the preferred pipeline in Settings › Voice has speech-to-text, on a page the browser lets use the microphone (https or localhost).
- Runewatt hears when the command has ended and closes the microphone; pressing the button again ends it sooner. The answer shows with what was heard ("turn on the lamp" · Turned on the lamp.), with Yes for a question, and is spoken when Settings › Voice says to speak answers.
- A spoken command is never sent twice: if the connection drops while it runs, the answer says so instead of the command running again.
- The What's new tray has an entry for push-to-talk.

## v0.4.30 (2026-11-30)

**Voice step 7: speech over the WebSocket**
- `assist_pipeline/run` can now start at speech-to-text over the WebSocket, as HA's does. Its `run-start` event gives a `stt_binary_handler_id`, and the client sends microphone audio as binary frames that start with that id. A frame with only the id ends the audio. Audio can be 8000 to 48000 Hz, 16-bit mono (`input.sample_rate`), and is heard at 16 kHz.
- Runewatt still decides when the command has ended, so the client doesn't have to.
- The WebSocket no longer answers binary messages with an error. A frame for a stream that isn't open is dropped, and a connection can have 255 streams open at once.
- Runs that start at a wake word are still refused: wake words are heard by satellites.

## v0.4.29 (2026-11-30)

**Voice step 6: who did it**
- What a voice satellite is told to do is now recorded as its doing, so a device's history and the logbook card say "by voice, on Kitchen". In the activity log, these entries have `via: "voice"`, with the satellite's entity and name.
- A sentence typed in the app (quick actions) or sent to `POST /api/conversation/process` is recorded as the sender's, as other changes are. Before, it was recorded as no one's.
- Script runs now say "by the Movie night script" in history, where before they said "automation".
- Settings › Voice says that timers ring on the satellite they were set on, and the What's new tray has an entry for voice timers.

## v0.4.28 (2026-11-30)

**Voice step 6: timers**
- Timers on voice satellites: "set a 5 minute pizza timer", "set a timer for an hour and a half", "how much time is left on the pizza timer", "pause the timer", "resume the timer", "add 2 minutes to the pizza timer", "take 30 seconds off", "cancel the 5 minute timer" and "cancel all timers".
- Each timer belongs to the satellite it was set on, which is told when it starts, changes, is cancelled and finishes (`timer-started`, `timer-updated`, `timer-cancelled`, `timer-finished`, as HA sends them) and rings it.
- Timers are found by name, by how long they were set for, or as the only one; when several match, the answer asks which. Durations can be said in digits or words ("twenty five seconds"), up to 24 hours, with 20 timers per satellite.
- Timers live in memory, as HA's do, so a restart forgets them. A timer asked for anywhere but a satellite gets "Timers need a voice satellite to ring on."

## v0.4.27 (2026-11-30)

**Voice step 6: satellites**
- Voice satellites (wyoming-satellite on a Raspberry Pi, and the like) are added in Settings › Voice like a speech service, usually at port 10700. Runewatt keeps each connected, hears what's said after its wake word, runs its pipeline and answers through its speaker, as HA does.
- Each satellite is a device with an `assist_satellite` entity (idle, listening, processing, responding), an "Assist in progress" sensor, a Mute switch and an Assistant select for which pipeline answers it. A muted satellite isn't connected to.
- What's said on a satellite applies to its room: "turn on the lights" means its area's lights.
- Settings › Voice shows what each satellite is doing, with its Mute switch, its Assistant and a link to its room and details.
- The answer's audio comes in the format the satellite asks for; satellites are pinged every 2 seconds and reconnected 10 seconds after they go.

## v0.4.26 (2026-11-30)

**Voice step 6: speech in**
- A pipeline run can now start from speech: 16 kHz audio goes in, Runewatt decides when the command has ended, and the pipeline's speech-to-text service writes it down, then the agent answers and the answer is spoken, with HA's `stt-start`, `stt-vad-start`, `stt-vad-end` and `stt-end` events.
- The end of a command is found as HA finds it: 0.3 s of speech starts it, 0.7 s of silence ends it once it's a second long, and 15 s is the most. Speech is told from the room's own noise by loudness.
- Silence isn't sent to be written down, as speech-to-text makes up words for it.
- The real speech services CI job now also sends Piper's speech and a quiet room through a pipeline, which must end the command by itself and hear it right.
- Satellites, which send this audio, come next.

## v0.4.25 (2026-11-30)

**Voice step 5: `tts.speak` to media players**
- HA's `tts.speak`: a message, said by a text-to-speech service (`tts.*`), played on media players. Automations and scripts can use it as in HA.
- Players fetch the speech from the internal address in Settings › General, else the external one, else this computer's own address on the network.
- A token may only speak on media players it can read and call `media_player.play_media` on.
- Step 5 (pipelines) is done; speech input comes with satellites and push-to-talk.

## v0.4.24 (2026-11-30)

**Voice step 5: running pipelines, spoken answers**
- HA's `assist_pipeline/run`, from a typed sentence or from text to say: the agent answers and the pipeline's text-to-speech service says it, with HA's events (`run-start`, `intent-end`, `tts-end`, `run-end` and the rest), so HA's apps can use it.
- Spoken answers are kept for ten minutes at `/api/tts_proxy/`, at most 64 of them.
- Settings › Voice has a "Speak answers" switch: quick actions then say their answers aloud through the preferred pipeline.
- Speech input (the speech-to-text stage) comes with push-to-talk and satellites.

## v0.4.23 (2026-11-30)

**Voice: real speech services in CI, and pipelines**
- A new CI workflow runs real Piper and faster-whisper containers: Piper says "Turn on the kitchen lights.", faster-whisper hears it, directly and through Settings › Voice's Try. It runs when the Wyoming client changes, weekly, and on demand. Step 4 is done.
- Voice pipelines (step 5): a language, a speech-to-text service, Runewatt's agent, and a text-to-speech service and voice. There's always one, it's preferred, and Settings › Voice edits them.
- HA's `assist_pipeline/pipeline/list`, `get`, `create`, `update`, `delete`, `set_preferred` and `assist_pipeline/language/list`, stored as HA keeps them, so HA's apps read them.
- Each speech service gets `stt.*`, `tts.*` and `wake_word.*` entities for what it does, as in HA; pipelines name them.

## v0.4.22 (2026-11-30)

**Settings › Voice: speech services**
- A new Settings › Voice page adds the Wyoming services Runewatt will hear and speak through (faster-whisper, Piper, openWakeWord): by address, or found on the network.
- Each service shows what it offers (speech to text, text to speech, wake words, with their models, voices and languages) and can be checked again or removed.
- Try it: Runewatt says a sentence with a text-to-speech service, plays it in the browser, and hears it back with a speech-to-text service.
- WebSocket, for admins: `runewatt/voice/services/list`, `add`, `check`, `remove`, `discover` and `try`.

## v0.4.21 (2026-11-30)

**Voice step 4 begins: a Wyoming client**
- Runewatt can talk to Wyoming speech services (faster-whisper, Piper and the like): ask what one offers (`describe`), send it audio to turn into text, and send it text to say.
- Every size a service sends is capped, a service that doesn't answer in a minute is dropped, and services with several programs are told which to use.
- WAV files in and out, for the speech-to-text and text-to-speech test that comes with adding services.

## v0.4.20 (2026-11-30)

**Voice step 3: confirmations**
- Unlocking, disarming, opening a garage door, gate or door, and changing more than 20 things at once now ask "are you sure?" first. Only a "yes" from the same person, in the same conversation, within a minute, goes ahead; "no" cancels, and anything else is handled as a new sentence.
- Replies that ask carry `conversation_id` and `continue_conversation: true`, as in HA; `conversation.process`, the REST endpoint and the WebSocket command take `conversation_id`.
- New voice commands: lock, unlock, arm (away, home or night) and disarm. Locks and alarm panels that need a code are left to the app.
- Quick actions: an answer that asks has a Yes button.
- More than 200 changes in one sentence are still refused.

## v0.4.19 (2026-11-30)

**Voice, step 3: the `conversation` trigger**

- Automations get Home Assistant's `conversation` trigger: one or more sentences, with `[optional words]`, `(this|that)` and `{slots}` that take any words. A matching sentence, typed in quick actions or sent to the conversation agent's APIs, starts the automation, before the agent's own sentences. The run sees `trigger.sentence`, `trigger.slots` and `trigger.details`.
- A new action, `set_conversation_response`, says what the home answers (a template). With nothing set, the answer is "Done."
- From a token, a sentence starts automations only if the token may call `automation.trigger`.
- The automation editor has both: A sentence is said, and Answer the sentence.

## v0.4.18 (2026-11-30)

**Voice, step 2 done: toggle, colors, stopping covers, device names**

- The conversation agent toggles ("toggle the porch light"), sets colors ("turn the big lamp blue", "set the kitchen lights to warm white") and stops covers ("stop the kitchen blind").
- A device's name works as a name for its entities ("turn on the desk lamp"), and an entity with no area of its own is in its device's area.

## v0.4.17 (2026-11-30)

**Voice, step 2: Say in quick actions, and voice in entity settings**

- Type a sentence in quick actions (Ctrl/⌘+K, or the search button), like "turn off the kitchen lights" or "is the back door open?", and choose Say: the conversation agent does it and answers in a toast. A sentence of three words or more is offered first.
- Each entity's settings have a "Voice can use it" switch, with a warning on locks, alarm panels, garage doors, gates and doors, and a field for other names voice knows it by.
- The demo answers simple "turn on" and "turn off" sentences by name or alias.

## v0.4.16 (2026-11-30)

**Voice, step 2: the conversation agent**

- A local conversation agent turns a typed sentence into an action and an answer, with no language model: "turn off the kitchen lights", "dim the big lamp to 40%", "set the temperature to 21", "open the kitchen blinds", "is the back door open?", "what's the temperature in the kitchen?".
- It answers through HA's `conversation.process` service, `POST /api/conversation/process` and the WebSocket's `conversation/process`, in HA's reply shape.
- Voice sees only exposed entities. Locks, alarm panels, garage doors, gates and doors stay hidden from it unless exposed with HA's `conversation.should_expose` entity option. Hidden, disabled, configuration and diagnostic entities aren't exposed either.
- From the API, the token's scopes apply too: if any call is refused, nothing happens. A sentence that would change more than 20 entities is refused, and "the lights" with no room asks which room.
- Entities get aliases (`config/entity_registry/update` with `aliases`), and area aliases count, so "the galley" can mean the kitchen.

## v0.4.15 (2026-11-30)

**The voice design**

- docs/voice.md plans voice control in eight releases: a local conversation agent (sentence
  templates, no language model), Wyoming speech-to-text, text-to-speech and satellites, pipelines,
  and push-to-talk in the installed web app. Runewatt brings no speech engine or cloud service of
  its own; the Wyoming servers people already run work with it.
- Voice gets limits of its own: it sees only exposed entities, locks and alarm panels aren't
  exposed by default and always ask to confirm, and large changes ask first.

## v0.4.14 (2026-11-30)

**A plugin process per trust tier**

- With Settings › Plugins › Runtime › Separate plugin process on, plugins share a process only
  with plugins trusted as much. Verified and signed plugins, community plugins, and sideloaded
  plugins each get their own. A plugin that breaks out of its sandbox can reach only its own
  tier's grants.
- The tier is the one the Plugins page shows, worked out again at each load. Each tier's process
  starts when its first plugin loads, and is restarted on its own.
- The memory cap still covers every plugin together. The cgroups are now
  `runewatt-plugin-workers/{trusted,community,sideloaded}`, with the cap on
  `runewatt-plugin-workers`. The old `runewatt-plugin-worker` cgroup is removed once it's empty.
- The Plugins page lists each tier's process: its plugins, uptime, restarts, memory and why it
  last ended. Their memory together is shown against the shared cap.
- `runewatt/plugins/worker` now returns `workers`, one per tier that has started, in place of
  `worker`.

## v0.4.13 (2026-11-30)

**Async plugins run in the separate plugin process**

- With Settings › Plugins › Runtime › Separate plugin process on, experimental async plugins
  (the WASI 0.3 draft) now run in the plugin worker instead of being refused at load.
- The worker runs the whole instance: `init`, then `run` and every service call together. The
  server still makes every capability check. It answers host calls concurrently, each in the
  call scope the plugin was in when it made it, so logbook causes stay right.
- At most 256 host calls can be in flight per plugin. A plugin may enter only the call scopes of
  its own calls in flight, or the worker is stopped. Timeouts are still per call.
- Event subscriptions are streams relayed from the server. Events are dropped, not queued
  without end, once 8 MiB are waiting for a worker that isn't reading.
- The worker protocol is now version 5.
- The async-hello example gained `async_hello.watch`, which reads an event stream. The sandbox
  tests can run through the whole worker protocol on any platform with
  `RUNEWATT_TEST_PLUGIN_WORKER=memory`.

## v0.4.12 (2026-11-30)

**Code cards: the review's second pass**

- A card's call must target an entity that exists. A made-up `foo.x` could otherwise stand in
  for any service of a domain `foo` whose real effect is in its data, including services added
  by plugins.
- Also refused for cards: `media_player.join`, `calendar.create_event`, `todo.add_item`,
  `todo.update_item` (they can write to an account elsewhere) and `update.install`.
- A card token minted at the moment its card changed or code cards were turned off is revoked
  at once, and starting with code cards off revokes any left from before.
- One account keeps at most 256 live card tokens; making another revokes its oldest.
- docs/code-cards.md lists what remains: automations a card's calls set off, and how large
  messages are handled.

## v0.4.11 (2026-11-30)

**Code cards: harder to swamp the page** (from the independent review)

- Only an answer to the frame's ping now shows a card is listening. A card that floods the page
  with messages (more than 200 in a second) is stopped, as a card that doesn't answer for five
  seconds already was. Its errors reach the app at most once a second.
- A drawing holds at most 1,000,000 characters in all (text, attributes, styles and canvas
  commands), and a canvas is at most 4096 pixels on a side.
- Styles can't make an element editable (`-webkit-user-modify`), so a card can't fake a text
  field.

## v0.4.10 (2026-11-30)

**Code cards: tokens end with the card** (from the independent review)

- Deleting a code card, or saving it with different code, `reads` or `calls`, revokes its
  tokens, and turning off Settings › Server › Code cards revokes every card's. Screens showing
  them stop at once instead of within the hour: the app fetches the card again, starts a
  changed one afresh, and says when one is gone or code cards are off.
- A card token is refused by every REST route, including ones that check a token themselves
  (camera snapshots).
- Card tokens don't count toward an account's 500 tokens, so a tablet that reloads often can't
  use them up.

## v0.4.9 (2026-11-30)

**Code cards: no script from any address** (from the independent review)

- The code card frame's shim is now inline in its page, and the frame's CSP allows that one
  script by its hash and nothing else. Before, `script-src 'self'` let a card's `import()`
  (syntax, so the shim couldn't remove it) make GET requests to Runewatt's own address, a
  webhook included, if the card knew it. `/api/code_cards/frame/shim.js` is gone.

## v0.4.8 (2026-11-30)

**Code cards: no services that act beyond their target** (from the independent review)

- A code card can't call services that run other things or reach outside the home:
  automations, scripts, scenes, `input_button`, notifications, text to speech, spoken commands,
  MQTT, REST and shell commands, downloads, `media_player.play_media` (a speaker would fetch the
  URL) and `remote.send_command`. Saving one in `calls` is refused with the reason, in the app
  and on the server, and the server refuses such calls from card tokens even for a card saved
  before.

## v0.4.7 (2026-11-30)

**Code cards: examples** ([docs/code-cards.md](docs/code-cards.md#examples))

- Settings › Code cards can start a card from an example: **Lights on**, a **Floor plan** in SVG
  whose rooms light up and toggle when tapped, **Temperatures** as bars on a canvas, and a
  **Thermostat** that nudges its target. A new card takes the example's id, or the next free one.
- Each example is tested to pass the card rules, to draw in the real frame without breaking a
  limit, and to call only the services it lists.

## v0.4.6 (2026-11-30)

**Code cards, step 6: the editor** ([docs/code-cards.md](docs/code-cards.md))

- **Settings › Code cards** lists the home's code cards and writes new ones: a name, what the
  card reads and calls (one per line), and its code, checked as you type. **New card** starts
  from a small working card.
- Saving a card that may see or do more than before asks first. It lists each new pattern with
  how many entities it matches now, and each new service. Narrowing a card doesn't ask.
- **Run** previews the code being written with the saved card's token, so a preview can't do
  more than the saved card. A field sets the preview's `rw.config`.
- A dashboard's card sheet now offers **Code card**: pick one and give it a `config`.
- A banner says when Settings › Server › Code cards is off, which it still is by default.

## v0.4.5 (2026-11-30)

**Code cards, step 5: on dashboards, behind a setting** ([docs/code-cards.md](docs/code-cards.md))

- Dashboards take a `code` card: `{"type": "code", "options": {"card": "<id>", "config": {…}}}`.
  `config` is an object of up to 4 KiB, handed to the card. Both validators check it, with
  shared test vectors.
- The app shows a code card in a sandboxed frame and hands it the card's source, its token, the
  dashboard's colors (light or dark included, so the frame stays see-through) and the card's
  size. It renews the token before it runs out, and listens only to that frame.
- **Settings › Server › Code cards** turns them on. It's off, and stays off until the
  independent review. While it's off, `runewatt/code_cards/token` refuses and the card says so.
- Code cards don't run in the demo, on share links, or in a web app on another address. The card
  says which.

## v0.4.4 (2026-11-30)

**Code cards, step 4: the frame a card runs in** ([docs/code-cards.md](docs/code-cards.md#writing-a-card))

- `/api/code_cards/frame` is the page a code card runs in. It's shown in a sandboxed frame in an
  origin of its own, and its CSP lets it reach nothing but this server.
- The frame's script starts the card's code in a worker. Before the card runs, it removes
  `fetch`, `WebSocket`, `XMLHttpRequest`, `importScripts`, storage and nested workers, from the
  worker and from its prototypes. The script holds the card's token and talks to the server for
  it.
- A card draws by describing a small tree of allowed elements: text, buttons, sliders,
  checkboxes, SVG shapes and a canvas. Nothing the card sends becomes markup. Links, images,
  forms, text inputs and styles that load anything are left out or refused.
- The API: `rw.states`, `rw.on`, `rw.call`, `rw.render`, `rw.h`, `rw.config`, `rw.theme` and
  `rw.size`. A card makes at most 20 calls in 10 seconds. One that stops answering for five
  seconds is stopped, with the reason shown on the card.
- A card is now a plain script that defines `function card(rw)`, not a module, because a
  sandboxed frame can't start module workers.

## v0.4.3 (2026-11-30)

**Code cards, step 3: each card gets a token of its own** ([docs/code-cards.md](docs/code-cards.md#card-tokens))

- `runewatt/code_cards/token` makes a token for one code card and the person looking at it. It
  holds what the card declares and that person may do, both: someone who can see one light gets
  one light, whatever the card asks for. It lasts an hour, never longer than their own token, and
  is revoked with it.
- The server fences these tokens, whatever the page holding them does. They work only on the
  WebSocket, for reading states and calling services. They can't reach account settings, tokens,
  the configuration or REST.
- A card's call names its targets, each in the call's own domain. It never touches a lock,
  alarm, garage or door, except to lock or close it, and nothing on the same device as one.
- `runewatt/tokens/create` no longer makes `card` tokens. Only the server does.

## v0.4.2 (2026-11-30)

**Code cards, step 2: storing them** ([docs/code-cards.md](docs/code-cards.md#storage-and-commands))

- The server keeps code cards in `.storage/runewatt.code_cards`, up to 100 of them. Each has an
  id, a name, its JavaScript source (up to 64 KiB), the entities it reads, the services it
  calls, and a height.
- `runewatt/code_cards/list` and `get` read them with `dashboards:read`, but not from a share
  link. `save` and `delete` need `admin`.
- A card can't list a sensitive service, like unlocking a door or opening the garage. The same
  rules run in Rust and in the web app, against one set of shared test cases. A saved card that
  a later version's rules refuse isn't loaded.
- Nothing runs the cards yet: that's the next steps.

## v0.4.1 (2026-11-30)

**Docs: how code cards will work** ([docs/code-cards.md](docs/code-cards.md))

- Code cards, dashboard cards you write yourself in JavaScript, are next. The design is written
  down before any code. A card is stored on its own and declares the entities it reads and the
  services it calls. It runs in a worker inside a sandboxed frame, with no network and no way to
  reach the app's session. Its token is the card's grants intersected with the viewer's, and the
  server enforces that.
- Sensitive services, like unlocking a door, can't be granted to a card.
- The page lists the seven steps the next releases follow.

## v0.4.0 (2026-11-30)

**Runewatt 0.4: the security gate passes** ([docs/reviews/v0.4-review.md](docs/reviews/v0.4-review.md))

- Three independent reviews of v0.3.158 covered the plugin system, accounts and the network
  edges, and the data services and radios. They found 5 High, 7 Medium and 17 Low issues, each
  with a proof of concept.
- All of them are fixed in v0.3.160 to v0.3.193, each with a regression test, except two Lows
  accepted as design: API tokens outlive a password change (Settings says so, and lists them),
  and MQTT devices that hold the broker's password can still reach each other's topics.
- A further pass re-read every fix against its finding and found four that fell short. Those are
  fixed too.
- The reports, the reviewers' proofs and the summary of fixes are in
  [docs/reviews/](docs/reviews/).
- Next: code cards, dashboard cards you write yourself, run in a sandbox.

## v0.3.193 (2026-11-30)

**Security: a phone added with a narrow token by an older version signs in again** ([docs/mobile-app.md](docs/mobile-app.md))

- Found by checking the v0.4 review's fixes. Since v0.3.162 only someone signed in, or a full
  admin token, can add a phone, because a phone does more than a narrow token, like a wall
  display's, may. Phones added with one before then kept working.
- A phone's calls now pass the same check. One added with a narrow token gets `410 Gone`, and
  Home Assistant's app then asks to sign in and adds the phone again, as itself.

## v0.3.192 (2026-11-30)

**Security: a removed phone's notify action never passes to another account** ([docs/mobile-app.md](docs/mobile-app.md))

- Found by checking the v0.4 review's fixes. A phone's `notify.mobile_app_…` action stays its
  own while it's registered, but removing the phone freed the name, and another account's phone
  of the same name took it next. An automation still written for the old name then sent its
  notifications, door codes and camera snapshots included, to that phone.
- Runewatt now remembers which account each name went to. A freed name only goes to that
  account's next phone; anyone else's gets `_2`, `_3` and so on. The list keeps 2000 names, and
  past that it forgets the account with the most first.

## v0.3.191 (2026-11-30)

**Security: running a regex in a template counts against its budget, and live templates render off the server's async threads** ([docs/automations.md](docs/automations.md))

- Found by checking the v0.4 review's fixes. Compiling a regex was charged by its time, but
  running one wasn't: a pattern like `[a-z ]{1,1000}\d` over a few kilobytes, in a loop, ran for
  seconds within one render's budget. Now running costs the same as compiling, a unit per
  microsecond, so a tenth of a second of regex work uses up the render.
- A `render_template` subscription rendered again on the server's async threads each time a state
  it read changed, so a few slow ones held up everything else. Now they render on two background
  threads shared by every connection, and the rest wait their turn.

## v0.3.190 (2026-11-30)

**Security: a radio program's page link works eight hours at most** ([docs/radios.md](docs/radios.md))

- Found by checking the v0.4 review's fixes. Each use kept a link to Zigbee2MQTT's or Z-Wave JS UI's
  page working for another hour, with no end, and the link is in the address, so in history and
  proxy logs. A link that leaked and was used every hour kept working until the program stopped.
- A link now stops eight hours after it was made, however often it's used. Opening the page
  again from the Radios page makes a new one.

## v0.3.189 (2026-11-30)

**Security: only backups this server made restore without the code from the log** ([docs/backups.md](docs/backups.md))

- Found by checking the v0.4 review's fixes. A backup made with another key needed the code from
  the log, but one made with this house's own key didn't, and an admin token can ask for that key
  once through the web app. It could then upload a house of its own making under the house key.
- Runewatt now remembers the backups it made (`backups.made` in the config folder). Any other
  backup, uploaded or brought back from off-site, takes the code, whatever key it's made with.
  Backups already in the folder that are made with this house's key count as its own.

## v0.3.188 (2026-11-30)

**Security: nothing waits for a radio program on its control topics** ([docs/mqtt-broker.md](docs/mqtt-broker.md))

- Found by checking the v0.4 review's fixes. A message retained on Zigbee2MQTT's or Z-Wave JS UI's
  control topics before Runewatt started the program was handed to it when it subscribed. Now
  it's forgotten when the topics become the program's.
- Nobody else can connect with a radio program's client id, which pushed the program off the
  broker.
- Z-Wave JS UI's controller events are the program's too. A forged security prompt there would
  have asked you for a PIN for someone else's device.
- A plugin that stops reading its broker connection is cut off at 16 MiB, as a device is, not
  only at 10,000 messages. Connections waiting to sign in count an IPv6 address by its /64.

## v0.3.187 (2026-11-30)

**Docs: Docker's plugin section is up to date** ([docs/docker.md](docs/docker.md#plugins))

- It said a plugin could only be installed from a file. It now starts with **Install from GitHub**,
  and says what the separate plugin process gets in a container.
- Code comments no longer point at the process-isolation plan's release numbers, which the
  document dropped.

## v0.3.186 (2026-11-30)

**Security: after a password change, Settings says your tokens keep working** ([docs/accounts.md](docs/accounts.md#sessions))

- Found by the v0.4 security review. Tokens made while signed in (a wall tablet's, a share link)
  are meant to outlive the session they were made in, so changing your password doesn't stop
  them. Someone who had your account for a few minutes could have made one, and nothing said so.
- After a password change, Settings › Accounts now says that tokens stay, and points to Access
  tokens to look for any you don't know.

## v0.3.185 (2026-11-30)

**Security: Runewatt says when it's behind a proxy that isn't listed** ([docs/remote-access.md](docs/remote-access.md))

- Found by the v0.4 security review. Behind `tailscale serve`, Caddy or nginx with **Trusted
  proxies** left empty, every visitor counts as being at the proxy's address: one stranger's wrong
  passwords ban everyone, and local-only webhooks answer whoever the proxy lets in. Nothing said so.
- When a request from this machine or the local network says it was forwarded for someone else,
  and its sender isn't listed, the log warns once, and **Settings › Home › Addresses** shows the
  address to add under Trusted proxies.

## v0.3.184 (2026-11-30)

**Security: put away the first-run token** ([docs/accounts.md](docs/accounts.md))

- Found by the v0.4 security review. The token printed on first start never expires, and stayed
  in the config folder's `initial_token` file after the owner had a password.
- Once the owner signs in with a password or passkey, Settings › Accounts offers to revoke it.
- Revoking it, there or anywhere else, deletes `initial_token` at once (or at the next start, when
  it was revoked from the command line).

## v0.3.183 (2026-11-30)

**Security: a plugin installed from GitHub keeps to its repository** ([docs/plugins.md](docs/plugins.md#install-from-github))

- Found by the v0.4 security review. A plugin installed without a verified build could be
  replaced by a package with the same id from any other repository, with no sign of the switch.
- A release from another repository is now refused until the plugin is removed, as it already
  was for plugins with a verified build.

## v0.3.182 (2026-11-30)

**Security: `scene.create` can't take over a scene made from things the token can't see** ([docs/scenes.md](docs/scenes.md#permissions))

- Found by the v0.4 security review. `scene.create` over a scene an earlier `scene.create` made
  replaced it, whoever had made it. A token limited to switches could swap a scene of lights for
  one of its own, and whatever turned that scene on would then set the switches.
- Replacing a scene now also takes being able to read it and everything in it.

## v0.3.181 (2026-11-30)

**Security: a flood of sign-ins can't push out yours**

- Found by the v0.4 security review. Starting a sign-in, or a passkey sign-in, needs no token.
  Runewatt kept the last 1000 in progress, so a loop starting them pushed out everyone's sign-in
  in progress.
- One address now has at most 16 in progress (an IPv6 address counts by its /64), and a 17th
  pushes out that address's own oldest. When the table is full, the address with the most gives
  way.

## v0.3.180 (2026-11-30)

**Security: importing Home Assistant's YAML can't run out of memory through aliases**

- Found by the v0.4 security review. The importer counted each value an alias copied, but a long
  string counted as one value whatever its length. An 8 MiB string aliased a million times, in a
  file an admin imported, would have filled the server's memory.
- A string now counts once per 64 bytes, so a file expands to at most about 128 MiB of text.
  Real configurations are far below that.

## v0.3.179 (2026-11-30)

**Security: off-site copies use https beyond your own network** ([docs/backups.md](docs/backups.md))

- Found by the v0.4 security review. The off-site address could be plain `http://` anywhere,
  which sent the password with every request in the clear. Lists of what's there were read
  whatever their size, and a failure repeated what the address answered, so an admin could use it
  to read pages on internal addresses.
- Plain `http://` is now taken only for storage on your own network (`192.168.1.10`, `nas.local`,
  `nas`). If yours is elsewhere, change it to `https://`: copies stop with a message saying so
  until you do. Lists are read up to 64 MiB, and a failure shows S3's own error message, nothing
  else of the answer.

## v0.3.178 (2026-11-30)

**Security: in Docker, the config folder's new files are private** ([docs/docker.md](docs/docker.md#the-config-folder))

- Found by the v0.4 security review. The image set no umask, so history, statistics and trace
  databases, and Zigbee2MQTT's files (its network key among them), were readable by every account
  on the host through the `./config` bind mount.
- The server now makes its files 0600 and its folders 0700, as the systemd unit already did.
  Files from older versions keep their mode; `chmod -R go= config` on the host makes them private.
- Giving the config folder to `PUID`:`PGID` at start no longer goes by paths. A folder swapped for
  a link while it ran could have had root change the owner of files outside the folder. It now
  goes by open folder handles and never follows a link.

## v0.3.177 (2026-11-30)

**Security: a session's refresh token works only for the app that signed in** ([docs/accounts.md](docs/accounts.md))

- Found by the v0.4 security review. A refresh that didn't say which app it came from
  (`client_id`) skipped the check that it was the app that signed in, which the docs promised.
- It has to say now, as Home Assistant's apps and Runewatt's web app already do.

## v0.3.176 (2026-11-30)

**Security: only the owner sets the owner's username and password** ([docs/accounts.md](docs/accounts.md))

- Found by the v0.4 security review. Any admin could reset the owner's password or username,
  which signed the owner out everywhere, or give an owner who had none a password the admin
  knew. The docs said nobody could lock out the owner.
- Only the owner changes those now. Another admin's Settings › Accounts says so in place of the
  password and username forms.

## v0.3.175 (2026-11-30)

**Security: the plugin worker can't start threads without end** ([docs/systemd.md](docs/systemd.md))

- Found by the v0.4 security review. The plugin worker's cgroup capped its memory but not its
  threads. A thread costs almost no memory, so a compromised worker could start threads until
  Runewatt's user, or the machine, couldn't start any more.
- Where the pids controller is delegated too, the worker's cgroup now sets `pids.max` to 512.
  The systemd drop-in says `Delegate=memory pids`. If you set it up before, change
  `Delegate=memory` to `Delegate=memory pids` (`sudo systemctl edit runewatt`). CI checks the limit
  on amd64 and arm64.

## v0.3.174 (2026-11-30)

**Security: plugin settings and the GitHub sign-in are never readable by others, even for a moment**

- Found by the v0.4 security review. Plugin settings (passwords included), the GitHub sign-in
  and its records were written to a temporary file with the usual permissions, which other users
  on the machine could read, and only then made private.
- They're now created private (0600), under a temporary name of their own, as Runewatt's other
  files are.

## v0.3.173 (2026-11-30)

**Security: the plugin worker can't choose what a call looks caused by** ([docs/process-isolation.md](docs/process-isolation.md))

- Found by the v0.4 security review. In worker mode, a compromised worker could send a service
  call with a parent context of its choosing. That could forge "caused by" in the logbook, or hide
  a loop between plugins from the guard, so the calls hung until they timed out.
- The worker can't send that kind of call now: only async plugins send it, and they don't run in
  the worker. A worker that tries it is stopped, like one that breaks the protocol any other way.

## v0.3.172 (2026-11-30)

**Security: lists of keys in plugin settings are never shown** ([docs/plugins.md](docs/plugins.md))

- Found by the v0.4 security review. A plugin setting was write-only only when it was a password
  itself. ESPHome's per-device encryption keys, and the Bluetooth bindkeys in ESPHome, BTHome and
  BLE sensors, are lists, so anyone allowed to manage plugins could read them.
- A setting is now a secret when it's a password, holds passwords, or has `key` in its name
  (among the words already checked). The settings page shows a saved list of keys as saved but not
  shown. Leave it empty to keep it, or type all of it again to change it.

## v0.3.171 (2026-11-30)

**Backups work with Zigbee on** ([docs/backups.md](docs/backups.md))

- Found by the v0.4 security review. Zigbee2MQTT keeps its devices in `database.db`, which is
  JSON lines rather than a SQLite database. Backups treated every `.db` file as SQLite, so once
  Zigbee had run, every backup failed, and off-site copies stopped with them.
- A file is now copied as a database only if it is one.
- While a backup is being made, its unencrypted copy is kept in the config folder, in a folder
  only Runewatt's user can open. Before, it was kept in the backup folder, which may be a NAS's
  share.

## v0.3.170 (2026-11-30)

**Security: the MQTT broker gives little before the password** ([docs/security.md](docs/security.md))

- Found by the v0.4 security review. Anyone on your network could open connections to port 1883
  and make the broker hold memory without the password: a huge first packet, or a byte every
  few seconds to keep a connection open. A logged-in subscriber that never read could hold up to
  10,000 messages of any size.
- Before a device logs in, its first packet can be at most 64 KiB, it has 10 seconds from when it
  connected whatever it sends, and only 128 such connections wait at once (16 from one address).
  Each device's queue of unsent messages is capped at 16 MiB.
- `docs/security.md` said the server listens on this machine only. Both setups we ship, Docker
  and systemd, open 9288 and 1883 to your network, and it now says so.

## v0.3.169 (2026-11-30)

**Security: restoring another house's backup takes a code from the log** ([docs/backups.md](docs/backups.md))

- Found by the v0.4 security review. An admin token could upload a backup of its own making,
  with accounts it knows, and restore it with its own key. That replaced your house, and its
  accounts, with theirs.
- A backup made with another key (another house's, or this one's before its key changed) now
  also needs a code that Runewatt writes to its log when you press **Restore and restart**. The
  Backups page asks for it. It works for 15 minutes, and a wrong one makes a new one. Your own
  backups restore as before.

## v0.3.168 (2026-11-30)

**Security: templates can't keep the server busy** ([docs/automations.md](docs/automations.md))

- Found by the v0.4 security review. A template could loop over `regex_match` (with the same
  pattern or many) and keep a CPU busy for many seconds within its budget. A connection could
  also hold any number of `render_template` subscriptions, each rendered again on every change.
- Compiling a regex now comes out of the render's budget, by how long it takes, and a pattern
  used again isn't compiled again. A WebSocket connection holds at most 1024 subscriptions at
  once. Previews from `POST /api/template` render off the server's async workers.

## v0.3.167 (2026-11-30)

**Security: the radio programs' own pages run sandboxed** ([docs/radios.md](docs/radios.md#the-radio-programs-own-pages))

- Found by the v0.4 security review. Zigbee2MQTT's and Z-Wave JS UI's pages ran at Runewatt's
  address, as Runewatt. A device name or MQTT message that got script into one of those pages
  could read your sign-in from the browser and act as you.
- They now run sandboxed, in an origin of their own. They can't read Runewatt's storage or
  reach its other tabs, and cookies aren't passed through to or from them. Both pages are
  checked in Chromium and Firefox in CI.
- A link to one now works for an hour after it was last used, not for 8 hours from when it was
  made. A page you keep using doesn't stop.

## v0.3.166 (2026-11-30)

**Security: a phone keeps its notify action** ([docs/mobile-app.md](docs/mobile-app.md#notifications))

- Found by the v0.4 security review. Phones' `notify.mobile_app_*` names were worked out again
  after every change, in the order the phones were added. Another account's phone, renamed to
  match yours, could take over your phone's name when you added yours again after a reinstall.
  Your alerts, and the answers to their buttons, then went to that phone.
- A phone's name is now given once, when it's added, and kept until it's removed. Renaming the
  phone or adding it again keeps it. Phones you have now keep the names they have.

## v0.3.165 (2026-11-30)

**Security: a tag's page and the share page wait for a tap** ([docs/ui.md](docs/ui.md#nfc-tags))

- Found by the v0.4 security review. A tag's address is also a link. Anyone who had read the tag
  by your door could send it to you, and opening it ran the tag's automations as you, from your
  phone. A link to the share page could send anything to automations listening for
  `mobile_app.share`.
- The tag page now asks before it runs anything (**Run**), and the share page asks before it
  sends (**Share with your home**). **Scan a tag** in Settings › This device still runs a tag at
  once.

## v0.3.164 (2026-11-30)

**Fix: a plugin worker killed mid-write counts as having exited**

- The server read a worker that died with bytes still unread as "killed: connection reset"
  rather than "exited". The worker-restart test failed now and then because of it.

## v0.3.163 (2026-11-30)

**Security: only Runewatt drives the radio programs over MQTT** ([docs/mqtt-broker.md](docs/mqtt-broker.md#what-it-does-and-doesnt))

- Found by the v0.4 security review. Any plugin allowed on the built-in broker, and any device
  with its password, could send Z-Wave JS UI and Zigbee2MQTT the commands Runewatt uses to drive
  them. Some of those run code on the machine or hand out the Zigbee network key.
- Zigbee2MQTT and Z-Wave JS UI now sign in with their own user name and password, made up each
  time Runewatt starts them. Their control topics answer only to them and to Runewatt.
- Devices' own topics are unchanged, so the MQTT plugin still turns them into entities. Its
  Zigbee2MQTT bridge controls (permit join, restart) no longer work. Use Settings › Radios.

## v0.3.162 (2026-11-30)

**Security: a narrow token can't add a phone or a browser** ([docs/mobile-app.md](docs/mobile-app.md))

- Found by the v0.4 security review. Any token, even one that could only read the lights, could
  add a phone or turn on notifications for a browser. Through that phone it could scan tags,
  read where the home is and its zones, and decide whether its account's person was home. Through
  the browser it would get the account's notifications.
- Now only someone signed in with their password or a passkey, or a full admin token, can do
  either.

## v0.3.161 (2026-11-30)

**Security: the separate plugin process can't stop or slow the server** ([docs/process-isolation.md](docs/process-isolation.md))

- Found by the v0.4 security review. Code that broke out of a plugin's sandbox into the plugin
  process could point its socket's signals at the server, and stop or kill it. It could also
  lower the server's limits, such as how many files it may open.
- The process's system call filter now refuses both. It only ever changes its own limits.

## v0.3.160 (2026-11-30)

**Security: a device on the LAN can't steer a plugin to Runewatt's MQTT broker** ([docs/mqtt-broker.md](docs/mqtt-broker.md))

- Found by the v0.4 security review. A device answering a plugin's mDNS search could name
  `runewatt` as its address. A plugin with a `{discovered}` grant could then reach Runewatt's
  built-in MQTT broker, which plugins use without a password.
- Discovery answers that name one of Runewatt's own services are now ignored.
- Only a grant through the plugin's settings (`{config.<key>}`, where you typed `runewatt`)
  reaches the broker.

## v0.3.159 (2026-11-30)

**Docs brought up to date** ([docs/process-isolation.md](docs/process-isolation.md))

- docs/process-isolation.md now explains how the separate plugin process works, instead of
  planning it.
- STATUS.md, README.md and the Home Assistant comparison catch up with what shipped since
  v0.3.133: the separate plugin process, NFC tags, the share target and the map card.
- docs/core.md lists every environment variable the server reads.
- docs/tailscale.md gives the drop-in that keeps the packaged systemd unit on 127.0.0.1.
- docs/contracts/v0.3-api.md is marked as a record of the v0.3 design.

**Fix: the separate plugin process works under the packaged systemd unit**

- `RUNEWATT_PLUGIN_ISOLATION=1`, as docs/systemd.md writes it, was refused: only `true` was
  taken. `1`, `yes` and `on` work now.
- The packaged unit now lets the process lock itself down (`SystemCallFilter=@sandbox`, for
  seccomp and Landlock). Copy the new `runewatt.service` when you upgrade, as docs/systemd.md
  says. Where seccomp's own call is refused, the process falls back to the older way of
  turning it on.
- The Plugins page no longer says the process missed its memory-capped cgroup when it's in it.

## v0.3.158 (2026-11-30)

**A separate plugin process, as a setting** ([docs/systemd.md](docs/systemd.md#separate-plugin-process))

- Settings › Plugins › Runtime › Separate plugin process runs plugins in a process of their own
  on Linux, from the next start. `--plugin-isolation` and `RUNEWATT_PLUGIN_ISOLATION=1` turn it
  on too.
  - The process can't open files, open network connections, start programs or gain
    privileges.
  - Where Runewatt's cgroup is delegated to it, the process has a memory cap.
- The Plugins page shows how it's doing: how long it has run, how often it started again, its
  memory against the cap, its lockdown, and why it last ended.
- docs/systemd.md has a drop-in for the packaged unit that adds the memory cap. CI runs the unit
  with it on amd64 and arm64.
- Experimental, and off by default.

## v0.3.157 (2026-11-30)

**Out-of-process plugins: large HTTP responses reach plugins in the worker** ([docs/process-isolation.md](docs/process-isolation.md))

- In worker mode, an HTTP response over 1 MiB failed with "limit exceeded". It now reaches the
  plugin, up to the Response size setting (at most 256 MiB).
- Request bodies over 1 MiB still fail in worker mode. 1 MiB is the Request size setting's
  default.
- Worker mode is still experimental and off by default.

## v0.3.156 (2026-11-30)

**Out-of-process plugins, release 7: a memory cap for the plugin worker** ([docs/process-isolation.md](docs/process-isolation.md))

- Where Runewatt's cgroup is delegated to it (systemd `Delegate=memory`), the plugin worker
  runs in a cgroup capped at 1 GiB for all plugins together.
- The kernel kills a worker that goes over, and a new one starts. The worker status says it
  went over its cap.
- `RUNEWATT_PLUGIN_WORKER_MEMORY_MB` changes the cap, and `0` turns it off.
- Without a delegated cgroup, there's no cap, and the worker status says why.
- Worker mode is still experimental and off by default.

## v0.3.155 (2026-11-30)

**Out-of-process plugins: the load-time type check runs in the worker** ([docs/process-isolation.md](docs/process-isolation.md))

- In worker mode, the server no longer compiles a plugin to check its imports and exports.
  The worker does it, under its lockdown, so no plugin wasm is compiled in the server.
- A plugin that doesn't match its contract, or imports an extension its manifest doesn't
  declare, still fails at load.
- Worker mode is still experimental and off by default.

## v0.3.154 (2026-11-30)

**Out-of-process plugins, release 6, second step: a seccomp allowlist** ([docs/process-isolation.md](docs/process-isolation.md))

- The plugin worker installs a seccomp filter after its lockdown. Only the syscalls its engine,
  runtime and connection need get through.
- Anything else kills the worker, such as opening a network socket, starting a program,
  attaching a debugger or signaling another process.
- It can start threads but not processes. Opening a file fails without killing it.
- The filter is required. A worker that can't install it doesn't run plugins.
- `RUNEWATT_PLUGIN_WORKER_SECCOMP=log` makes the filter log instead of kill, to find what
  another platform needs. x86-64 and arm64 only.
- Worker mode is still experimental and off by default.

## v0.3.153 (2026-11-30)

**Out-of-process plugins, release 6, first step: the worker locks itself down** ([docs/process-isolation.md](docs/process-isolation.md))

- Before it reads anything from the server, the plugin worker gives up what it doesn't need:
  - no new privileges
  - no core dumps
  - no debugger attaching
  - no files or descriptors besides its connection to the server
- Where the kernel has Landlock, the worker also can't open any file, and on newer kernels it
  can't use TCP. The server logs a warning when Landlock is missing.
- `runewatt plugin-worker --self-test` shows the lockdown holding, and the worker's status
  reports it.
- Worker mode is still experimental and off by default.

## v0.3.152 (2026-11-30)

**Out-of-process plugins, release 5: supervision** ([docs/process-isolation.md](docs/process-isolation.md))

- A plugin worker that doesn't let go of a plugin within 2 seconds is killed.
- When the worker dies, only the plugin that was running in it at the time counts a crash. The
  others start again in a new worker with a clean record.
- A worker that keeps dying is started again more slowly each time, from 250 ms up to 15 s, so
  a crashing worker can't spin or disable every plugin.
- `PluginManager::worker_status()` reports the worker's pid, uptime, restarts, last exit and
  memory.
- The worker always runs the same binary as the server, even after an upgrade replaced it on
  disk.
- Worker mode is still experimental and off by default.

## v0.3.151 (2026-11-30)

**Faster CI builds** ([docs/development.md](docs/development.md#testing))

- Integration tests are gathered into one test binary per crate: `runewatt-server`'s in
  `tests/integration/`, the plugin harness's in `tests/plugins/`. Each binary linked its own copy
  of wasmtime, and linking them was most of the test build. Run one file with a module filter,
  such as `cargo test -p runewatt-server --test integration accounts::`.
- Tests that change the whole process, crash the server or run by name in a workflow stay files
  of their own.
- `scripts/new-plugin.sh` adds a new plugin's test module to the harness's binary.

## v0.3.150 (2026-11-30)

**Out-of-process plugins, release 4** ([docs/process-isolation.md](docs/process-isolation.md))

- The worker protocol (`runewatt-plugin-host/src/ipc/`): length-prefixed postcard frames, a
  version handshake, and backpressure rules the server enforces. A worker that breaks them is
  killed. The server keeps every capability check; the worker holds only the wasm engine, the
  plugins' stores, their memory limits and fuel.
- A hidden `plugin-worker` subcommand runs the worker, on Linux, behind an experimental switch.
  In-process stays the default everywhere, and asynchronous plugins are refused in worker mode.
- CI runs the plugin sandbox tests a second time with the plugins in a worker process.

## v0.3.149 (2026-11-30)

**Out-of-process plugins, release 3** ([docs/process-isolation.md](docs/process-isolation.md))

- A plugin's sandbox (its WASI context, memory limiter and output) is split from the server side
  that does every capability check. The sandbox reaches the server only through a link, with
  each host call a serializable `HostCall` and each answer a `HostReply`
  (`runewatt-plugin-host/src/host_call.rs`). Plugins run on the direct link as before, with no
  change in behavior.
- The sandbox tests run through a loopback link that pushes every call and reply through the
  wire format, and a test round-trips every call and reply through postcard and JSON.

## v0.3.148 (2026-11-30)

**A map card** ([docs/dashboards.md](docs/dashboards.md#map))

- Dashboards get a **Map** card: zones to scale around home, with people and trackers on them,
  GPS accuracy, a scale bar in the home's units, and anyone far away at the edge with how far
  and which way. It's drawn in the browser without map tiles, so no map service learns where
  anyone is.
- People without coordinates show in the zone their state names, or under the map.
- Away reads "Away" for people and trackers everywhere, not "Not home".
- The demo house has a work zone and Sam's phone, and its showcase dashboard has a map.

## v0.3.147 (2026-11-30)

**NFC tags** ([docs/ui.md](docs/ui.md#nfc-tags))

- **Settings › This device › NFC tags** writes a tag with Chrome on Android. The tag holds the
  address of Runewatt's page for it, so holding a phone to it opens the app, even closed, and
  fires `tag_scanned` for automations with the `tag` trigger. On an iPhone it opens in Safari.
- **Scan a tag** reads one while the page is open, including tags Home Assistant's phone apps
  wrote. Elsewhere the page gives the address to write with any NFC app.

## v0.3.146 (2026-11-30)

**A trigger for NFC tags** ([docs/automations.md](docs/automations.md#triggers))

- Automations take Home Assistant's `tag` trigger: `tag_id` (one or a list) and, optionally,
  the `device_id`s whose scans count. Runs see `trigger.tag_id` and `trigger.device_id`.
  Tags scanned with Home Assistant's phone apps (`tag_scanned`) fire it now; Runewatt's own
  app scans them next.
- The automation editor offers it as **An NFC tag is scanned**.

## v0.3.145 (2026-11-30)

**Share to your home** ([docs/ui.md](docs/ui.md#sharing-to-runewatt))

- Installed on Android, or from Chrome or Edge on a computer, Runewatt is in other apps' share
  menus. Share a page or some text to it, and it fires Home Assistant's `mobile_app.share`
  event with `subject`, `text` and `url`, as you, so automations written for the phone apps
  work as they are, such as one that passes a page on to someone's phone.
- It says which of your devices it came from (`device_id`, `device_name`) when that device gets
  notifications. A read-only token can't share.

## v0.3.144 (2026-11-29)

**Seven more languages in the common dictionary** ([docs/localization.md](docs/localization.md#the-common-dictionary))

- Plugins that point at `@common.` phrases now read Polish, Czech, Swedish, Danish, Norwegian
  (Bokmål), Turkish and European Portuguese as well, with nothing to change in the plugin:
  18 languages in all.
- `pt-PT`, and Portuguese outside Brazil (`pt-AO`, `pt-MZ`, …), read the European file, and
  count 0 as plural ("0 minutos"). Plain `no` and Nynorsk (`nn`) read Bokmål before English.

## v0.3.143 (2026-11-29)

**The port in the compose file, and tsdproxy** ([docs/tailscale.md](docs/tailscale.md#with-tsdproxy))

- The Compose examples set the port with `RUNEWATT_BIND`, since Docker ignores `ports:` for a
  container on the host network.
- How to give Runewatt its own tailnet name with tsdproxy while it keeps host networking, and
  the home network still reaches it on port 9288.

## v0.3.142 (2026-11-29)

**The last-known state while the server can't be reached** ([docs/ui.md](docs/ui.md#when-the-server-cant-be-reached))

- Opened away from home, or while the server restarts, the app no longer lands on the sign-in
  page as if you'd been signed out. It opens on what your home last showed on this device, says
  when that was, and goes live by itself once the server is back, with no reload.
- Home, the dashboards you opened before, Entities and the entity drawer work from it. Controls
  say they can't reach the home instead of changing anything, and other pages say they need the
  connection.

## v0.3.141 (2026-11-29)

**A count on the app's icon** ([docs/notifications.md](docs/notifications.md#the-number-on-the-apps-icon))

- Installed, Runewatt's icon shows how many notifications came since the app was last open,
  and opening the app clears it.
- `notify.runewatt` takes `data.push.badge`, as Home Assistant's iPhone app does, to show a
  number of your own (how many doors are open); `0` clears it.

## v0.3.140 (2026-11-29)

**The Docker image is published again** ([docs/docker.md](docs/docker.md))

- v0.3.139's new image check (a root-owned host folder for `/config`) asked `docker top` for
  user ids without process ids, which it refuses, so the check failed and the v0.3.139 image
  wasn't published. The server itself started fine; this release only fixes the check.

## v0.3.139 (2026-11-29)

**A host folder for `/config` just works** ([docs/docker.md](docs/docker.md#the-config-folder))

- Fixed: with a folder on the host bind-mounted at `/config`, which Docker creates owned by
  root, the server couldn't write to it and stopped with `locking /config: Permission denied`
  over and over. The container now starts as root only to give `/config` to the user it runs
  as, then switches to that user before doing anything else, and never runs as root after.
- `PUID` and `PGID` choose that user (1000 unless set), as most home-server images do.
  `docker compose exec runewatt runewatt-server …` switches the same way, so it never leaves
  files root owns.
- `TZ` sets the home's time zone on first start.
- If the folder still can't be written (a network share that maps root to nobody), the error
  says which user Runewatt runs as and how to fix it.
- The README's and Docker guide's `compose.yaml` keep `/config` in `./config` with `PUID`,
  `PGID` and `TZ`. The image's check in CI now starts it on a root-owned host folder.

## v0.3.138 (2026-11-29)

**LAN calls as messages** ([docs/process-isolation.md](docs/process-isolation.md))

- The second step toward running plugins in a separate process: a plugin's network, Bluetooth
  and serial calls are now passed to the server as plain messages that could cross a process
  boundary, instead of as code. Internal groundwork only: nothing changes for plugins or users.

## v0.3.137 (2026-11-29)

**Install with Docker Compose** ([docs/docker.md](docs/docker.md))

- The README's quick start is a `compose.yaml` and `docker compose up -d` instead of a long
  `docker run` line, and the Docker guide gives every option (Bluetooth, serial ports, radios,
  another port, a host folder for the config) as lines to add to that file.

## v0.3.136 (2026-11-29)

**Buttons on notifications** ([docs/notifications.md](docs/notifications.md#buttons))

- `notify.runewatt` takes `data.actions` as Home Assistant's phone apps do: up to two buttons,
  each with an `action` and a `title`. Tapping one fires `mobile_app_notification_action` with
  the action and the notification's tag, without opening the app, so automations written for
  the phone apps work unchanged. A `URI` button opens a page of Runewatt instead.
- The tap reaches the server without a session, so each notification carries an answer the
  server signed for its own buttons and tag. It works once and for seven days; the key is kept
  in `<config>/push-actions.key`.
- Chrome and Edge show the buttons. Firefox and Safari (every iPhone and iPad) don't, and there
  a tap only opens the notification's page.

## v0.3.135 (2026-11-29)

**Docs brought up to date** ([docs/](docs/))

- A pass over every doc against the code: version numbers, contract versions, features that
  have since shipped but were still listed as missing, and pages that disagreed with each
  other. The README counts 17 built-in themes (8 light, 9 dark), not 10.

## v0.3.134 (2026-11-29)

**The server checks plugins' grants itself** ([docs/process-isolation.md](docs/process-isolation.md))

- The first step toward running plugins in a separate, locked-down process (an option, off by
  default). The server now repeats the plugin host's checks instead of trusting them: a plugin
  can't read, write or list the host's own storage keys (the LAN keystore with its private
  keys), can't go over its storage quota, and can't read entities, call services or fire events
  it wasn't granted, even if it gets past the plugin host.
- docs/process-isolation.md has the whole plan: where the process boundary goes, the protocol
  between the server and the worker, and the eight releases to get there.

## v0.3.133 (2026-11-29)

**Old notes cleared out** ([STATUS.md](STATUS.md))

- STATUS.md is rewritten for where things stand now: what's built, what's been tried on real
  devices, the decision on out-of-process plugins, the next steps and the open questions.
- Gone: SPEC.md (each area's page in `docs/` is the design now, and its open items moved to
  STATUS.md), the parallel-build coordination notes (docs/HANDOFF.md, docs/CONTRACT.md), the
  research snapshot from before v0.1, and `notes/` (review scratch files, proof-of-concept crates
  and logs; the reviews themselves stay in docs/reviews/, and the files are in the history).
  The Measure workflow no longer runs the v0.3 review's timing proofs, which lived there.
- The French README moved to docs/i18n/README.fr.md, where further translations will go.

## v0.3.132 (2026-11-29)

**Serial ports for plugins** ([docs/plugins.md](docs/plugins.md#serial-ports-runewattserial))

- A new optional plugin extension, `runewatt:serial@0.1.0`, lets plugins talk to devices on
  the host's serial ports: EnOcean and Insteon sticks, RS-485 adapters, meters read through an
  optical head. A plugin asks for the ports of a USB device by its ids
  (`dev:serial:usb:<vid>:<pid>`) or for the port you enter in its settings
  (`dev:serial:{config.<key>}`), and gets those and no others.
- One plugin has a port open at a time, the Zigbee and Z-Wave sticks Runewatt runs its own
  radios on are never handed out, and every port a plugin opens is written to the log.
- In Docker, pass the port with `--device` or mount the host's `/dev` at `/host/dev`
  ([docs/docker.md](docs/docker.md#serial-ports)). The Rust SDK has `serial::SerialPort`, and
  the test harness simulates ports with `FakeSerial`.

## v0.3.131 (2026-11-29)

**Wall tablets stay on** ([docs/ui.md](docs/ui.md#the-app))

- **Settings › This device** has a Wall tablet section: keep the screen on while Runewatt is
  open (asked for again whenever the page comes back), and full screen where the browser allows
  it. It's kept on that device only.
- The installed app has shortcuts to Energy, Automations and Entities on its icon, and its
  install sheet on Android and desktop browsers shows screenshots.

## v0.3.130 (2026-11-29)

**The README catches up** ([README.md](README.md))

- The integrations table lists every plugin that ships, by kind, and new sections cover
  cameras, the Energy page and the installed app, with new screenshots of the Energy page and
  the phone. The French README has the same changes.
- The Home Assistant comparison says remote access is bring-your-own by design (Tailscale,
  Cloudflare Tunnel or Pangolin), with no relay or subscription planned, and STATUS.md records
  the decision to build out-of-process plugins as an option and the next steps from the
  comparison (the installed app, a map card, voice).

## v0.3.129 (2026-11-29)

**The spelling check reads display text only** ([docs/development.md](docs/development.md))

- `scripts/check-words.py` (and CI's "US spelling" job) now checks only the English
  localization files, the common dictionary and each plugin's `translations/en.json`. Code,
  docs and protocol names are no longer checked, so names a device or service spells its own
  way can be used as it spells them.

## v0.3.128 (2026-11-29)

**SunSpec battery banks** ([plugins/modbus](plugins/modbus/README.md))

- Batteries that describe themselves with SunSpec's battery model (802) show their charge,
  health, voltage, current, power, capacity, cycle count, highest and lowest cell voltage
  and whether they're charging, with no settings beyond their address.

## v0.3.127 (2026-11-29)

**KNX gateways found by themselves** ([plugins/knx](plugins/knx/README.md))

- Leave the KNX gateway address empty and the plugin finds your KNX IP interface or router
  on the network, and follows it if its address changes. Typing the address still works,
  for a gateway on another network or to pick one of several.

## v0.3.126 (2026-11-29)

**Faster BACnet polling** ([plugins/bacnet](plugins/bacnet/README.md))

- A BACnet device's values are read 20 at a time in one request (ReadPropertyMultiple)
  instead of one request each, so a controller with a hundred points is polled in five
  round trips. Older devices that can't are still read one at a time.

## v0.3.125 (2026-11-29)

**BACnet changes as they happen** ([plugins/bacnet](plugins/bacnet/README.md))

- BACnet devices are asked to push their changes (COV subscriptions), so a temperature,
  a fan or a mode shows its new value within a second instead of at the next poll.
  Devices that can't are polled as before, and **Ask devices to push changes** turns it off.

## v0.3.124 (2026-11-29)

**BACnet building controllers** ([plugins/bacnet](plugins/bacnet/README.md))

- A new plugin for BACnet/IP: thermostats, VAV boxes, air handlers, chillers, boilers,
  lighting panels and meters are found on the network by themselves, those on an MS/TP
  bus behind a BACnet router too. Their inputs become sensors with the right units, their
  outputs switches, numbers and selects, and set points can be shown as controls too.

## v0.3.123 (2026-11-29)

**Batteries of SunSpec hybrid inverters** ([plugins/modbus](plugins/modbus/README.md))

- A hybrid inverter that reports its battery over SunSpec (basic storage) now shows the
  battery's charge, voltage, maximum charge power, minimum reserve and whether it's
  charging, discharging, full or empty, on the inverter's own device.

## v0.3.122 (2026-11-29)

**Modbus reads neighboring registers together** ([plugins/modbus](plugins/modbus/README.md))

- Registers close to each other are read with one request instead of one each, so a
  device with many registers, above all on a slow RS-485 bus, is polled much faster. A
  device that won't answer for a range has its registers read one at a time.

## v0.3.121 (2026-11-29)

**Modbus RTU through RS-485 gateways** ([plugins/modbus](plugins/modbus/README.md))

- Devices with only an RS-485 port (many heat pumps, energy meters and inverters) are
  reached through an RS-485 to Ethernet or Wi-Fi adapter such as an Elfin EW11: enter it
  under **RTU-over-TCP gateways** and use it as the address in register lines, with each
  device's unit id. Answers are checked for wiring noise, and a device that drops off the
  bus goes unavailable while the others carry on.

## v0.3.120 (2026-11-29)

**Encrypted BTHome through ESPHome proxies** ([plugins/esphome](plugins/esphome/README.md))

- BTHome sensors that encrypt their readings are read through ESPHome Bluetooth proxies
  too: add their bindkey under **Bindkeys**. The proxies now read BTHome with the same
  code as the BTHome plugin, so every kind of reading it knows (weight, current, gas,
  water and the rest) and dimmer turns come through. Sensors that only send when
  something happens no longer go unavailable when quiet.

## v0.3.119 (2026-11-29)

**Yeelight remotes and dimmers, and Xiaomi's older encryption** ([plugins/ble-sensors](plugins/ble-sensors/README.md))

- Xiaomi Bluetooth devices with the older encryption are read now: enter their 24-digit
  bindkey. Yeelight remotes, dimmers and buttons fire an event for each press and turn
  (`ble_sensors_button`, or `esphome_native_ble_button` through an ESPHome proxy), with
  which button and how far the dimmer turned.

## v0.3.118 (2026-11-29)

**Tuya devices found by their announcements** ([plugins/tuya](plugins/tuya/README.md))

- The `tuya` plugin now listens for the announcements Tuya devices broadcast. With a Tuya
  cloud project, devices are added by themselves; without one, a device's line no longer
  needs its address. Devices that get a new address are followed there, and where each
  was last heard is kept for a restart. **Find devices on the network** turns it off.

## v0.3.117 (2026-11-29)

**ONVIF cameras found by themselves** ([plugins/onvif](plugins/onvif/README.md))

- The `onvif` plugin now finds the ONVIF cameras on your network by itself, at the start
  and every ten minutes, so only the user name and password are needed. Addresses can
  still be entered for cameras on another network. A camera that gets a new address is
  followed there.

## v0.3.116 (2026-11-29)

**ONVIF: motion, people and tamper as sensors** ([plugins/onvif](plugins/onvif/README.md))

- ONVIF cameras now tell Runewatt about motion, people, vehicles, tamper, their inputs
  and their other events. Each one becomes a sensor on the camera the first time it's
  heard, and every change, line crossings included, is fired as an `onvif_event` for
  automations.

## v0.3.115 (2026-11-29)

**ONVIF cameras, with pan, tilt and presets** ([plugins/onvif](plugins/onvif/README.md))

- The new `onvif` plugin takes the addresses of ONVIF cameras and NVRs (Hikvision, Dahua,
  Amcrest, Reolink, Axis, Tapo and most others) with their user name and password, asks
  each which streams it has, and shows every H.264 or H.265 stream as a camera with live
  video. Cameras that move pan, tilt, zoom and go to their presets with `onvif.ptz`.

## v0.3.114 (2026-11-29)

**Tuya: lights, covers, fans and climate as one entity each** ([plugins/tuya](plugins/tuya/README.md))

- With a Tuya cloud project, a Tuya bulb is now one light with brightness, white
  temperature and color, instead of a switch, numbers and a select. Curtains become
  covers (with `inverted` for ones that count the other way), fans become fans with speed,
  direction and presets, and thermostats and air conditioners become climate entities
  with their modes, fan speeds and set temperature. Other data points stay as they were.

## v0.3.113 (2026-11-29)

**Shelly: changes as they happen, button presses as events** ([plugins/shelly](plugins/shelly/README.md))

- The `shelly` plugin keeps a WebSocket open to each device, so a relay switched at the
  wall or a power reading shows within a second instead of at the next poll. Inputs in
  button mode fire `shelly_devices_click` (single, double, triple and long presses) for
  automations to trigger on. Devices with a password sign in over it too.

## v0.3.112 (2026-11-29)

**ThermoBeacon, SensorPush and barbecue probes over Bluetooth** ([plugins/ble-sensors](plugins/ble-sensors/README.md))

- ThermoBeacon hygrometers, SensorPush thermometers (HT1, HT.w, HTP.xw with pressure,
  TC.x thermocouple) and Inkbird's iBBQ and xBBQ barbecue thermometers (up to six probes)
  show up by themselves, heard by this machine's adapter or through ESPHome Bluetooth
  proxies. A probe that's unplugged goes unavailable instead of keeping its last
  temperature.

## v0.3.111 (2026-11-29)

**Tuya: keys and data points from the Tuya cloud** ([plugins/tuya](plugins/tuya/README.md))

- Enter a Tuya cloud project's access id and secret, and the `tuya` plugin fetches each
  device's local key, name and what its data points are, once: device lines need only the
  address and id. Data points become switches, numbers (with their ranges), selects and
  sensors with units instead of bare switches and sensors. A device paired in the app
  again gets its new key by itself, and `tuya_local.cloud_devices` lists the devices on
  the account with their ids. Nothing goes to the cloud while running.

## v0.3.110 (2026-11-29)

**Tuya Wi-Fi devices, locally** ([plugins/tuya](plugins/tuya/README.md))

- A new `tuya` plugin controls Tuya Wi-Fi devices (Smart Life and the many brands built
  on Tuya) over their local connection, with no cloud while running: protocol versions
  3.3, 3.4 and 3.5, worked out by itself. Each on/off data point becomes a switch and the
  others sensors, kept up to date by the devices' own status messages; `tuya_local.set_dp`
  sets any data point. Enter each device's address, id and local key.

## v0.3.109 (2026-11-29)

**LG webOS TVs** ([plugins/webos](plugins/webos/README.md))

- A new `webos` plugin controls LG webOS TVs: power (on with Wake-on-LAN), volume and
  mute, inputs and apps as sources, play, pause and channels, remote buttons
  (`webos.button`), messages on the screen (`webos.notify`) and any other request
  (`webos.command`). Accept the prompt on the TV the first time; TVs are found on the
  network and kept up to date by their own change notifications.

## v0.3.108 (2026-11-29)

**Denon HEOS** ([plugins/heos](plugins/heos/README.md))

- A new `heos` plugin controls Denon and Marantz HEOS speakers, soundbars and receivers:
  play, pause and skip, volume and mute, shuffle and repeat, and what's playing, kept up to
  date by the devices' own change events. Enter a HEOS account to get its favorites as
  sources. Devices are found on the network.

## v0.3.107 (2026-11-29)

**Sony BRAVIA TVs** ([plugins/bravia](plugins/bravia/README.md))

- A new `bravia` plugin controls Sony BRAVIA TVs over their local IP control: power,
  volume and mute, inputs and apps as sources, play, pause and skip, and any remote button
  (`bravia.send_command`). TVs are found on the network; enter the pre-shared key set on
  the TV.

## v0.3.106 (2026-11-29)

**Qingping and Inkbird Bluetooth sensors** ([plugins/ble-sensors](plugins/ble-sensors/README.md))

- The Bluetooth sensors plugin now hears Qingping's own format (thermometers, barometers,
  CO2 and air quality monitors, door and motion sensors: temperature, humidity, pressure,
  CO2, PM2.5 and PM10 among others) and Inkbird thermometers (IBS-TH, IBS-TH2, ITH-11-B,
  ITH-13-B, IBS-P02B).
- They work through ESPHome Bluetooth proxies too.
- Updating the plugin asks to approve the new things it listens for: Qingping's service
  data and the names Inkbird thermometers use.

## v0.3.105 (2026-11-29)

**Xiaomi and Govee sensors through ESPHome Bluetooth proxies** ([plugins/esphome](plugins/esphome/README.md))

- The ESPHome plugin now reads Xiaomi sensors (encrypted ones too, with their bindkey under
  the new **Bindkeys** setting) and Govee thermometers from what its Bluetooth proxies hear,
  as well as BTHome. They show up just as they do with the Bluetooth sensors plugin, with
  the proxy that heard them.
- Both plugins share one set of decoders (`plugins/ble-formats`).

## v0.3.104 (2026-11-29)

**Xiaomi and Govee Bluetooth sensors** ([plugins/ble-sensors](plugins/ble-sensors/README.md))

- A new `ble-sensors` plugin hears Xiaomi sensors (Mi thermometers, Flower Care, Qingping
  thermometers, door and motion sensors) and Govee thermometers (H5072, H5074, H5075,
  H5179, H5101 and others) through this machine's Bluetooth adapter: temperature,
  humidity, battery, plant moisture and light, doors and motion.
- Xiaomi devices that encrypt their readings are read with their bindkey, entered in the
  plugin's settings.

## v0.3.103 (2026-11-29)

**Nanoleaf** ([plugins/nanoleaf](plugins/nanoleaf/README.md))

- A new `nanoleaf` plugin for Light Panels, Canvas, Shapes, Elements and Lines over their
  local API: on and off, brightness, color, color temperature and the panels' effects.
- Panels are found on the network. Pairing is holding the power button until the lights
  flash; the plugin keeps the token, so it isn't asked for again after a restart or when
  the panels get a new address.

## v0.3.102 (2026-11-29)

**Modbus TCP** ([plugins/modbus](plugins/modbus/README.md))

- A new `modbus` plugin for solar inverters, batteries, meters, heat pumps and EV chargers.
  SunSpec inverters and meters (SMA, Fronius, SolarEdge and many more) are read by
  themselves once their address is entered: power, energy, voltage, current, frequency, the
  DC side, temperature and operating state.
- Anything else is described one register per line in the plugin's settings, as a sensor,
  binary sensor, switch or number, with its data type, word order, scale and unit.
  Switches and numbers write back to the device.
- Devices behind a Modbus gateway are reached by their unit id, and one that stops
  answering goes unavailable without taking the others with it.

## v0.3.101 (2026-11-29)

**Fuller plugin settings** ([docs/ui.md](docs/ui.md))

- Lists in a plugin's settings, such as the addresses of its devices, are edited one per line.
  Before, they showed as a single text box and were saved as text, which the plugin refused.
- Passwords and tokens are hidden as you type them. A saved one is never shown or sent back:
  the form says it's saved, and leaving the box empty keeps it.
- Settings marked `multiline` get a text box, and lists of numbers are checked line by line.

## v0.3.100 (2026-11-29)

**Shelly** ([docs/integrations.md](docs/integrations.md#25-shelly-shelly-functional))

- A plugin for Shelly Gen2 and later devices (Plus, Pro, Mini, Gen3, Gen4) over their local
  RPC, with no MQTT setup: relays, shutters with their position, dimmers, switch inputs, power
  and energy meters, and temperature and humidity sensors.
- It finds devices on the network by itself, and can use addresses you type instead. If you
  turned on a device password, enter it in the plugin's settings.
- Not tried with a real device yet, only against fakes.

## v0.3.99 (2026-11-29)

**Zigbee2MQTT's own page through Runewatt** ([docs/radios.md](docs/radios.md#the-radio-programs-own-pages))

- **Open Zigbee2MQTT** on Settings › Radios opens Zigbee2MQTT's own page in a new tab, for each
  device's settings and firmware updates, groups, bindings and the network map. It goes through
  Runewatt as Z-Wave JS UI's does, with the same expiring links.
- Runewatt now runs Zigbee2MQTT with its web page on, listening on `127.0.0.1` only.
- `runewatt/radios/zigbee/ui` on the WebSocket API.

## v0.3.98 (2026-11-29)

**Z-Wave devices added by their QR code** ([docs/radios.md](docs/radios.md#adding-and-removing-devices))

- **Add by QR code** on Settings › Radios: paste the text of a device's Z-Wave QR code, or scan
  it with the camera in browsers that can read QR codes. An S2 code adds the device at once with
  no PIN to type; a SmartStart code lists it to join by itself when it's powered.
- When Z-Wave JS UI refuses to add, remove or list a device, the Radios page says why.
- Runewatt's pages may now ask to use the camera (`Permissions-Policy: camera=(self)`); the
  browser still asks first.
- `runewatt/radios/zwave/add_qr` on the WebSocket API.

## v0.3.97 (2026-11-29)

**Updates for plugins from GitHub** ([docs/plugins.md](docs/plugins.md#updates))

- A plugin installed from a GitHub repository says when the repository has a newer release,
  with **Update to vX** on Plugins › Installed. Updating goes through the same attestation
  check, workflow pin and consent sheet as installing.
- GitHub is asked about each repository at most once an hour, and only when an admin opens
  the Plugins page. Nothing updates by itself.
- `runewatt/plugins/github_updates` on the WebSocket API.

## v0.3.96 (2026-11-29)

**Z-Wave JS UI's own page through Runewatt** ([docs/radios.md](docs/radios.md#z-wave-js-uis-own-page))

- **Open Z-Wave JS UI** on Settings › Radios opens Z-Wave JS UI's own page in a new tab, for
  device settings, firmware updates and network health. It goes through Runewatt, websockets
  included, so Z-Wave JS UI still listens on this machine only.
- The link is an unguessable ticket that works for 8 hours, and only while Z-Wave runs.
- `runewatt/radios/zwave/ui` on the WebSocket API.

## v0.3.95 (2026-11-29)

**Z-Wave without another container** ([docs/radios.md](docs/radios.md#z-wave-without-another-container))

- With a Z-Wave stick plugged in, **Settings › Radios › Set up Z-Wave** downloads Z-Wave JS UI
  (checked against a digest built into Runewatt), makes its security keys, connects it to the
  built-in MQTT broker with Home Assistant discovery on, and keeps it running. Devices show up
  through the MQTT plugin.
- **Add a device** and **Remove a device** on the same page, including the security classes
  and PIN a secure (S2) device asks for.
- Backups keep the Z-Wave keys and network data and leave the download out.
- `runewatt/radios/zwave/*` on the WebSocket API.

## v0.3.94 (2026-11-29)

**Plugins from private GitHub repositories** ([docs/plugins.md](docs/plugins.md#private-repositories))

- **Install from GitHub** can sign in to GitHub with a fine-grained, read-only token, so your
  own plugins can live in a private repository. Runewatt checks the token with GitHub, shows
  only the account it belongs to, keeps it out of backups, and never sends it anywhere but
  GitHub's API.
- `runewatt/plugins/github_account`, `github_set_token` and `github_sign_out` on the
  WebSocket API.

## v0.3.93 (2026-11-29)

**A plugin template to start your own** ([templates/plugin](templates/plugin))

- `templates/plugin` is a whole plugin repository: an example switch for a device with a local
  HTTP API, CI, and a release workflow that publishes the `.rwp` (with a build attestation in
  public repositories) that **Install from GitHub** reads.
- Its `AGENTS.md` guides an AI coding assistant through finding out what a device speaks
  (official APIs, open-source integrations, mDNS, captures of the vendor app), choosing the
  fewest capabilities, testing with real device answers, and releasing.
- Runewatt's CI builds and packs the template against the current SDK, so it keeps working.

## v0.3.92 (2026-11-29)

**Install plugins from GitHub** ([docs/plugins.md](docs/plugins.md#install-from-github))

- Plugins › Browse has **Install from GitHub**: paste a repository or a release link, and
  Runewatt installs the release's `.rwp` with the capabilities you approve. No signing key or
  dev mode needed; admins only.
- The build attestation inside the package is checked against that repository. Attested
  plugins show **Built by github.com/owner/repo**; others show as not verified and need an
  acknowledgment. Once a plugin came attested, releases built elsewhere are refused.
- `runewatt/plugins/from_github` on the WebSocket API.

## v0.3.91 (2026-11-29)

**The demo house stays on the demo site**

- The app you install no longer offers the demo house on its sign-in page, ignores `?demo`, and
  forgets a demo session an older version saved, so nobody gets stuck in it. The sign-in page
  links to the [demo site](https://runewatt.github.io/Runewatt/) instead.
- The demo site shows a strip on every page saying it's a demo, with a link to get Runewatt.

## v0.3.90 (2026-11-29)

**Zigbee without another container** ([docs/radios.md](docs/radios.md))

- Settings › Radios has **Set up Zigbee** for a Zigbee stick: Runewatt downloads Zigbee2MQTT
  2.14.3 with its Node runtime (about 60 MB, checked against a digest built into Runewatt),
  sets it up with a network of its own on the built-in MQTT broker, and keeps it running.
- **Pair a device**, the network's state and device count, and Zigbee2MQTT's log, on the same
  page. Devices become entities through the MQTT plugin.
- Backups keep the Zigbee network and leave the download out.
- The packs are built in the open (`.github/workflows/radio-packs.yml`) for amd64 and arm64.

## v0.3.89 (2026-11-28)

**Zigbee and Z-Wave sticks** ([docs/radios.md](docs/radios.md))

- Settings › Radios lists the USB sticks plugged into this machine, says whether each is
  Zigbee or Z-Wave (by name: SONOFF, SkyConnect, ZBT-1 and ZBT-2, ConBee, SLZB-07, Zooz, Aeotec
  and more), and whether Runewatt may open it.
- In Docker, mounting the host's `/dev` read-only at `/host/dev` with two cgroup rules covers
  every stick, plugged in now or later, with no device path to look up. The page shows those
  lines when the container can't see USB devices, and the `group_add` line, with this
  machine's group id, when it can't open one.
- The Docker image's `runewatt` user is in `dialout`.

## v0.3.88 (2026-11-28)

**A built-in MQTT broker** ([docs/mqtt-broker.md](docs/mqtt-broker.md))

- Runewatt runs its own MQTT broker on port 1883, so a SofaBaton X2, ESPHome, Shelly, Tasmota
  or Zigbee2MQTT doesn't need a Mosquitto container beside it. The user name and password are
  in Settings › Local network; the password is made up on first start.
- The MQTT and SofaBaton plugins start with `runewatt` as their broker and reach it inside
  Runewatt: no password, nothing to fill in. Plugins still can't reach anything else on this
  machine.
- MQTT 3.1.1 with retained messages, wills and wildcards; messages go out at QoS 0.
- The Docker image exposes port 1883 too.

## v0.3.87 (2026-11-28)

**SofaBaton X2** ([docs/integrations.md](docs/integrations.md#24-sofabaton-x2-sofabaton-functional))

- A plugin for SofaBaton X2 universal remote hubs, through the MQTT broker the hub is linked
  to in the SofaBaton app: a switch per activity and an activity picker, buttons for macros
  and favorites, and a `sofabaton.send_key` service for any remote key.
- Activities started or stopped on the remote show up too.
- Built from the community's reading of the hub's messages, since SofaBaton hasn't
  published them, and not tried with a real hub yet, only against fakes.

## v0.3.86 (2026-11-28)

**Awair** ([docs/integrations.md](docs/integrations.md#23-awair-awair-functional))

- A plugin for Awair air quality monitors over their Local API, without the cloud: the Awair
  score, temperature, humidity, CO₂, VOCs, PM2.5 and PM10, and light and sound on an Omni.
- It finds monitors on the network by itself, and can use addresses you type instead. Turn
  on the Local API in the Awair Home app first (Awair+ › Awair APIs › Local API).
- Not tried with a real monitor yet, only against fakes.

## v0.3.85 (2026-11-28)

**Yamaha MusicCast** ([docs/integrations.md](docs/integrations.md#22-yamaha-musiccast-musiccast-functional))

- A plugin for Yamaha MusicCast receivers, sound bars and speakers over their local API, one
  media player per zone: power, volume, mute, inputs and sound programs, and on streaming
  and USB inputs play, pause, skip and what's playing with artwork.
- It finds devices on the network by itself, and can use addresses you type instead. Names
  come from the MusicCast app.
- Not tried with a real device yet, only against fakes.

## v0.3.84 (2026-11-28)

**Roku** ([docs/integrations.md](docs/integrations.md#21-roku-roku-functional))

- A plugin for Roku TVs and streaming players over their local control protocol: what's
  playing, the installed apps as sources, play and pause, and on TVs power and volume. A
  `roku_ecp.send_key` service presses any remote button.
- It finds devices on the network by itself, and can use addresses you type instead.
  Newer Roku models need "Control by mobile apps" allowed in their settings first.
- Not tried with a real device yet, only against fakes.

## v0.3.83 (2026-11-28)

**WLED** ([docs/integrations.md](docs/integrations.md#20-wled-wled-functional))

- A plugin for WLED LED controllers over their local API: on and off, brightness, color
  (RGB or RGBW), effects and transitions, plus a select for the presets saved on each
  controller.
- It finds controllers on the network by itself, and can use addresses you type instead.
  Changes made in the WLED app show up within 10 seconds.
- Not tried with a real controller yet, only against fakes.

## v0.3.82 (2026-11-28)

**SwitchBot** ([docs/integrations.md](docs/integrations.md#19-switchbot-switchbot-functional))

- A plugin for SwitchBot devices over Bluetooth, through Runewatt's own adapter and without a
  SwitchBot hub: Bots, Curtains, Meters, Contact Sensors and Motion Sensors.
- Each device shows up by itself. A Bot in switch mode is a switch, in press mode a button;
  Curtains open, close, stop and go to a position; every device shows its battery.
- It hears only SwitchBot devices, and connects only to the Bots and Curtains it heard, to
  send them commands. Bots with a password aren't supported yet.
- Not tried with real devices yet, only against fakes.

## v0.3.81 (2026-11-28)

**BTHome sensors** ([docs/integrations.md](docs/integrations.md#18-bthome-sensors-bthome-functional))

- A plugin for Bluetooth sensors that speak BTHome v2 (Shelly BLU, thermometers with PVVX or
  ATC firmware, b-parasite and others), heard by Runewatt's own Bluetooth adapter, without an
  ESPHome proxy.
- Each sensor shows up by itself, with everything it reports: temperature, humidity,
  battery, doors, windows, motion and more. Button presses fire an event automations can use.
- Encrypted devices work too: add each one's bindkey in the plugin's settings.
- It hears only BTHome devices, nothing else around the house, and never connects to them.
- Not tried with real sensors yet, only against fakes.

## v0.3.80 (2026-11-28)

**Bluetooth for plugins** ([docs/plugins.md](docs/plugins.md#bluetooth-runewattble))

- A new plugin extension, `runewatt:ble@0.1.0`: plugins can hear Bluetooth LE advertisements
  and connect to devices over GATT (read, write, notifications).
- A plugin hears only the devices its permissions name, by service, maker or name prefix, so
  it can't see the phones and watches in the house. It connects only to devices it found that
  way or whose addresses you typed in its settings.
- It works through BlueZ on a Linux host; in Docker, share `/run/dbus` with the container
  ([docs/docker.md](docs/docker.md#bluetooth)). Elsewhere Bluetooth plugins say it's
  unavailable. No pairing yet.
- The plugin SDK has `runewatt_plugin_sdk::ble`, and the test harness has simulated devices.
- Not tried with a real Bluetooth adapter yet, only against fakes. No plugins use it yet.
- The permission sheet now describes UDP and Bluetooth permissions in plain words instead of
  calling them unrecognized.

## v0.3.79 (2026-11-28)

**KNX** ([docs/integrations.md](docs/integrations.md#17-knx-knx-functional))

- A plugin for KNX installations through a KNXnet/IP interface or router: lights (on, off
  and dimming), switches, binary sensors, sensors (temperature, humidity, illuminance,
  percent) and covers (up, down, stop and position).
- KNX devices don't describe themselves, so you list them in the plugin's settings, one per
  line, with their group addresses. States are read when it connects and follow the bus
  after that, wall switches included.
- The tunnel is kept open and opened again after the gateway restarts. KNX IP Secure and
  routing mode aren't supported yet.
- Not tried with a real installation yet, only against a fake gateway.

## v0.3.78 (2026-11-28)

**Yeelight** ([docs/integrations.md](docs/integrations.md#16-yeelight-yeelight-functional))

- A plugin for Yeelight bulbs and strips over their LAN protocol: on and off, brightness,
  color temperature and RGB color, with transitions, from Runewatt without the Yeelight cloud.
- It finds bulbs on the network by itself, and can use addresses you type instead. Each bulb
  shows what it can do (color, color temperature or dimming only). Switch on "LAN Control"
  for each bulb in the Yeelight app first.
- Not tried with real bulbs yet, only against fakes.

## v0.3.77 (2026-11-28)

**Govee lights** ([docs/integrations.md](docs/integrations.md#15-govee-lights-govee-functional))

- A plugin for Govee lights over their LAN API: on and off, brightness, color temperature and
  RGB color, from Runewatt without the Govee cloud.
- It finds lights on the network by itself, and can use addresses you type instead. Switch on
  "LAN Control" for each light in the Govee app first.
- It can't run beside another Govee integration on the same machine, since only one program
  can hear Govee's answers there; it says so if one is.
- Not tried with real lights yet, only against fakes.

## v0.3.76 (2026-11-28)

**LIFX lights** ([docs/integrations.md](docs/integrations.md#14-lifx-lights-lifx-functional))

- A plugin for LIFX bulbs over their local LAN protocol: on and off, brightness, color
  temperature and color, with transitions, from Runewatt without the LIFX cloud.
- It finds bulbs on the network by itself, and can use addresses you type instead. Each bulb
  is a light named by its label; white-only bulbs show color temperature only.
- Not tried with real bulbs yet, only against fakes.

## v0.3.75 (2026-11-28)

**WiZ lights** ([docs/integrations.md](docs/integrations.md#13-wiz-lights-wiz-functional))

- A plugin for WiZ bulbs, the first on UDP: on and off, brightness, color temperature and RGB
  color, from Runewatt without the WiZ cloud.
- It finds bulbs on the network by itself, and can use addresses you type instead. Each bulb
  is a light, showing what it can do (color, tunable white or dimming only).
- Not tried with real bulbs yet, only against fakes.

## v0.3.74 (2026-11-28)

**UDP for plugins** ([docs/plugins.md](docs/plugins.md#udp-runewattudp))

- A new optional plugin extension, `runewatt:udp@0.1.0`, lets plugins talk to devices that
  speak UDP, such as LIFX, WiZ, Govee and KNX. Plugins for them can now be written.
- New permissions: `lan:udp:<target>:<port>` to send to a device and hear its answers,
  `lan:udp-broadcast:<port>` and `lan:udp-multicast:<group>:<port>` to find devices on the
  local network, and `lan:udp-bind:<port>` for devices that always answer to a fixed port.
  Devices that answer a broadcast or multicast count as discovered.
- The LAN safety rules apply as for TCP. A plugin only hears from devices it sent to, or, for
  10 seconds after a broadcast or multicast, from devices on the LAN. Multicasts stay on the
  local network. Sockets, datagrams and broadcasts are limited per plugin.
- The Rust SDK has `udp::UdpSocket`, and the test harness has fake UDP devices.

## v0.3.73 (2026-11-28)

**Running actions and following triggers from outside** ([docs/api.md](docs/api.md#running-actions-and-following-triggers))

- Home Assistant's `execute_script` runs actions once without saving a script, and answers
  when they end.
- `subscribe_trigger` sends an event each time a trigger fires, until unsubscribed.
- Each needs only the scopes its actions or triggers use, not an admin, and changes a run makes
  are the caller's in the activity log. Share links can't use them.

## v0.3.72 (2026-11-28)

**Templates from outside** ([docs/api.md](docs/api.md#templates))

- Home Assistant's `render_template` WebSocket command: a template's result now and again
  each time it changes, as the entities it reads change or the minute turns. Apps and
  dashboard cards that show templates work against Runewatt.
- `POST /api/template` renders one once, as text.
- Both read with the token's permissions, so any token with `states:read` can use them,
  not only admins. Share links can't.

## v0.3.71 (2026-11-28)

**Energy settings come over from Home Assistant** ([docs/migrating-from-home-assistant.md](docs/migrating-from-home-assistant.md))

- The importer brings Home Assistant's energy settings (meters, prices, devices) along with
  everything else, from its config folder, the web app or a running Home Assistant. It does
  this only when Runewatt has none of its own yet, and the import summary says which.

## v0.3.70 (2026-11-28)

**Energy** ([docs/energy.md](docs/energy.md))

- A new **Energy** page: what came from the grid and solar panels, what went back, what a
  battery stored, and what the home and each device used. It shows gas, water and the cost at
  a fixed price, by the hour, day, week, month or year, as a chart or a table.
- **Choose meters** picks them from the sensors that have long-term statistics, and the page
  says when one is missing, unavailable or in the wrong unit.
- Home Assistant's energy settings and commands (`energy/get_prefs`, `energy/save_prefs`,
  `energy/validate`, `energy/info`), kept in `.storage/energy`.
- The demo house has meters, solar panels, gas and water to try it with.

## v0.3.69 (2026-11-28)

**Long-term statistics** ([docs/statistics.md](docs/statistics.md))

- Sensors with a `state_class` get five-minute and hourly statistics, as in Home Assistant: the
  time-weighted mean, min and max of a measurement, or the state and running sum of a meter,
  carried across meter resets and restarts. Hourly rows are kept for good, in their own small
  `statistics.db`, which every backup includes.
- Read with Home Assistant's `recorder/statistics_during_period` (5-minute, hourly, daily,
  weekly and monthly), `recorder/list_statistic_ids` and `recorder/get_statistics_metadata`.

## v0.3.68 (2026-11-28)

**Off-site backups** ([docs/backups.md](docs/backups.md#off-site-copies))

- Each backup can be copied off the machine: to S3-compatible storage (Backblaze B2, Cloudflare
  R2, Wasabi, MinIO, Amazon S3) or a WebDAV folder (Nextcloud, ownCloud, a NAS). Set it up in
  **Settings › Backups › Off-site copies**. The newest copies there are kept, a failed copy is
  tried again an hour later, and the Backups page shows how the last one went.
- **See what's there** and **Bring back** fetch an off-site copy to restore, such as on a new
  machine.
- Backups stay encrypted, and the backup key never leaves.

## v0.3.67 (2026-11-28)

**Groups** ([docs/helpers.md](docs/helpers.md))

- A group puts lights, switches, fans, binary sensors or sensors together as one entity, as in
  Home Assistant. A light, switch or fan group is on when any member is (or only when all are),
  and turning it on or off does that to every member. A sensor group shows its members' average,
  median, lowest, highest, range, sum or most recent value.
- Make one on **Settings › Helpers** by picking its members, or with `group/create`, `/update`,
  `/delete` and `/list`. Groups can hold groups, but never themselves.

## v0.3.66 (2026-11-28)

**Fixed**

- A script whose runs ended at the same moment (one in `parallel` mode that calls itself, say)
  could be left showing on with nothing running. Its state is now written in the order its runs
  end.

## v0.3.65 (2026-11-28)

**Template sensors** ([docs/helpers.md](docs/helpers.md))

- A template sensor works its state out from a template, like
  `{{ states('sensor.outside') | float(0) + 1 }}`: a `sensor.*` with a value and unit, or a
  `binary_sensor.*` that's on or off. It follows the entities it reads as they change, and the
  time if it uses `now()`.
- Make one on **Settings › Helpers**, or with `template/create`, `/update`, `/delete` and
  `/list`.

v0.3.61 to v0.3.64 were never published, because a test hadn't been updated for people. This
release is the first to include them.

## v0.3.64 (2026-11-28)

**Schedules** ([docs/helpers.md](docs/helpers.md))

- A `schedule` helper is on at the times you give each day of the week, in the home's time zone,
  and off between them, turning on and off by itself. `next_event` says when it next changes,
  and a time's `data` shows as attributes while it's on.
- Make one on **Settings › Helpers**: the times for each day, like `7:00-9:00, 17:00-22:30`, with
  a button to use Monday's every weekday.
- Home Assistant's `schedule/list`, `/create`, `/update` and `/delete`, and
  `schedule.get_schedule`. Home Assistant's schedules come over in an import.

## v0.3.63 (2026-11-28)

**Bring over a running Home Assistant** ([docs/migrating-from-home-assistant.md](docs/migrating-from-home-assistant.md#from-a-running-home-assistant))

- Settings › Home Assistant › Bring over a Home Assistant setup can read a running Home
  Assistant instead of its config folder: give its address and an administrator's access token,
  or use the bridge's. Runewatt asks it for the registries, helpers, states, automations,
  scripts and scenes, so ones from YAML packages come too.
- `POST /api/runewatt/import_ha` takes `"from": {"url", "token"}` or `"from": "bridge"` in place
  of `files`.

## v0.3.62 (2026-11-28)

**Runewatt inside Home Assistant's phone app** ([docs/mobile-app.md](docs/mobile-app.md#the-apps-screens))

- The app shows Runewatt's screens signed in with the app's own session, the way it signs in
  Home Assistant's: no second sign-in. New access tokens come from the app as they run out.
- Signing out in Runewatt's screens signs the app out too.

## v0.3.61 (2026-11-28)

**People** ([docs/people.md](docs/people.md))

- Every account gets a person (`person.*`), home, in a zone or away going by their trackers, the
  way Home Assistant works it out. `zone.home` counts who's home.
- A phone registered with Home Assistant's app adds its tracker to its account's person.
- **Settings › Accounts › Who's home** lists everyone with where they are. Admins add people
  without an account, pick trackers, and remove people.
- Home Assistant's `person/list`, `person/create`, `person/update` and `person/delete`.

## v0.3.60 (2026-11-28)

**Notifications to Home Assistant's phone apps** ([docs/mobile-app.md](docs/mobile-app.md#notifications))

- Each phone gets `notify.mobile_app_<phone>`, with Home Assistant's notify fields: `message`,
  `title`, and `data` for the app's options (actions, images, tags, ...).
- It goes over the app's own connection to the home when it has one open, and confirms when the
  app does; otherwise through Home Assistant's push relay. Runewatt posts to no other push
  address, so a phone can't make the server call into the network.
- **Send a test** next to each phone in Settings › This device › Phone apps.

## v0.3.59 (2026-11-28)

**Home Assistant's phone apps** ([docs/mobile-app.md](docs/mobile-app.md))

- Sign in to Home Assistant's iPhone or Android app with your Runewatt username and password, and
  the phone registers itself: a device, a `device_tracker` that says whether it's home, in a zone
  or away, and the sensors you turn on in the app (battery, charging, steps, Wi-Fi, next alarm,
  ...).
- Widgets, shortcuts and watch complications work: templates, actions and events from the app run
  with the signed-in account's permissions. NFC tags fire `tag_scanned`.
- Sensors and the tracker keep their last values through a restart.
- **Settings › This device › Phone apps** lists your phones (an admin sees everyone's) and
  removes them with their entities. Signing out in the app stops the phone.
- Not yet: notifications to the apps, and people (`person.*`).

## v0.3.58 (2026-11-28)

**Temperatures in your units** ([docs/core.md](docs/core.md#temperature-units))

- **Settings › Home › Units** now converts readings. Pick US customary and every temperature
  sensor, thermostat, water heater and weather forecast reads in °F, whatever unit the device
  reports in; pick Metric for °C.
- Setting a thermostat works in your units too: 72 °F reaches a °C thermostat as 22 °C, rounded to
  its own steps.
- Automations, history and the API see the same unit as the web app.
- Home Assistant entities in bridge mode are converted from Home Assistant's units.
- Changing the setting converts everything at once, without a restart.

## v0.3.57 (2026-11-28)

**Themes with more character** ([docs/ui.md](docs/ui.md#theme-json))

- Seven new built-in themes. **Morning Glass** and **Frosted**: see-through panels that blur a
  soft color bloom behind them. **Webring**: tiled wallpaper, silver bevels and Comic Sans.
  **Phosphor**: a green terminal with glowing text and scanlines. **Synthwave**: a magenta sunset
  over a neon grid. **Blueprint**: white lines on drafting blue. **Brutal**: thick black lines and
  hard shadows.
- Your own themes can do the same. New theme settings: `backdrop` (mesh, stars, grid, dots,
  stripes, checker or sunset, in your colors), `glass` (opacity and blur), `effects.border`
  (`line`, `bevel` or `brutal`), `effects.textGlow`, `effects.scanlines`, and the fonts `mono`,
  `rounded` and `comic`.
- Still just data: Runewatt draws the patterns itself from a theme's colors, and checks text
  contrast on the backdrop and on glass over every backdrop color before using a theme.
- Glass themes draw solid panels on devices set to reduce transparency.

## v0.3.56 (2026-11-28)

**Restore a backup from the web app** ([docs/backups.md](docs/backups.md#from-the-web-app))

- **Settings › Backups › Restore**: type the backup key, and Runewatt checks the backup, restarts
  and comes back as the house in it. What was there is kept in a `.before-restore-` folder.
- **Upload a backup** brings one from another machine, for moving to new hardware.
- It works in Docker: the config directory itself never moves, so `/config` can stay a mount.
- The key is asked for even for this server's own backups, so an access token alone can't put an
  older house back.

## v0.3.55 (2026-11-28)

**Passkeys the modern way, and an https guide** ([docs/remote-access.md](docs/remote-access.md))

- Tap the **Username** field on the sign-in page and the browser lists your passkeys in its
  autofill: choosing one signs you in.
- After you sign in with a password where passkeys work, Runewatt offers once on that device to
  **Save a passkey**, in one tap.
- New guide, **Reaching your home over https**: Tailscale (only your own devices), Cloudflare
  Tunnel, or Pangolin (open source, on your own small server), none of which open a port on your
  router. Every "needs an https address" hint in the app links to it.
- At an http address such as `http://192.168.1.20:9288`, the passkey hint now says the address is
  why, instead of blaming the browser.
- Faster releases: the Docker build's cache no longer loses its arm64 half on each build, and no
  longer fills with a build folder that's never reused.

## v0.3.54 (2026-11-28)

**Notifications on your phone** ([docs/notifications.md](docs/notifications.md))

- Turn notifications on in **Settings › This device**, then send them from any automation or
  script with the new **`notify.runewatt`** action: a message, a title, who gets it, and the page
  tapping it opens. It's the Web Push browsers already have, so there's no app store and no
  outside account. On an iPhone or iPad, install Runewatt to your home screen first.
- **Send a test** checks a device, and the page lists every device you get notifications on.
- Each notification is encrypted for its one device and signed with your server's own key, so the
  push service can't read it and nobody else can send to your devices. Runewatt only ever sends
  to the browsers' own push services.

## v0.3.53 (2026-11-28)

**Runewatt as an app** ([docs/ui.md](docs/ui.md#the-app))

- Install Runewatt on your phone, tablet or computer from **Settings › This device**, no app
  store: it opens from your home screen in a window of its own. On an iPhone or iPad the page
  walks through Add to Home Screen. It needs an https address (see the Tailscale guide) or
  `localhost`.
- The app's files are kept on the device, so it opens at once, even on a slow connection, and
  says so plainly when your server can't be reached. Your home's data is never kept.
- When a new version is out, a toast offers **Reload** to switch to it.
- Releases: a late re-run of an older version no longer takes "latest" from the newest one.

## v0.3.52 (2026-11-28)

**HTTPS with Tailscale** ([docs/tailscale.md](docs/tailscale.md))

- A guide to giving Runewatt an https address on your tailnet with `tailscale serve`: a real
  certificate, no ports opened, reachable from your phone anywhere. Passkeys need it.
- **Trusted proxies** (Settings › Home › Addresses): behind `tailscale serve`, Caddy or nginx,
  list the proxy's addresses or network (`127.0.0.1`, `::1`, `172.16.0.0/12`). Requests through
  it are seen as coming from the visitor's own address in `X-Forwarded-For`, so one person's
  wrong passwords no longer ban everyone behind the proxy, the activity log shows who asked, and
  local-only webhooks stay local. The header is ignored from anyone not listed, and only the
  address the proxy itself added is believed.

## v0.3.51 (2026-11-28)

**Sign in with a passkey** ([docs/accounts.md](docs/accounts.md#passkeys))

- Add a passkey in Settings › Accounts › Passkeys, then sign in with **Sign in with a passkey**:
  your device's fingerprint, face or PIN, with no username or password. Rename and remove them
  there too.
- A passkey works only at the address it was made at, so it can't be phished. Passkeys need an
  https address, such as your server's Tailscale one, or `localhost`, and never work at an IP
  address. The page says so when that's why it can't offer one.
- Verified on the server, with no new dependencies: ES256, EdDSA and RS256 passkeys, user
  verification required, copied passkeys refused. A passkey that doesn't work counts towards
  the same ban as a wrong password.
- New: `runewatt/passkeys/list|add/start|add/finish|rename|delete` over the WebSocket, and
  `POST /auth/passkey/start|finish`, which give the same code as the password sign-in.

## v0.3.50 (2026-11-28)

**Settings › Accounts** ([docs/accounts.md](docs/accounts.md#adding-someone))

- Everybody can change their own password there. An owner who signed in with the first-run token
  gives themself a username and password, and signs in with those from then on.
- Admins see everyone who can use the home. Add someone with a name, username and password; give
  a password to an account that has none; reset a password, which signs them out everywhere;
  change a username; make someone an admin or a member; turn an account off, or remove it.
- The owner, and your own account, can't lose their access.
- The sign-in page says how a new home starts: the access token printed on first start, then a
  password in Settings › Accounts. The demo house has accounts to try it on.

## v0.3.49 (2026-11-28)

**Paste where your home is** (Settings › Home › Coordinates)

- Latitude and longitude are one field. Paste what Google Maps copies when you right-click your
  home (`52.37313, 4.89031`), or a Google Maps, Apple Maps or OpenStreetMap link, or a `geo:` link.
  Degrees, minutes and seconds (`52°22'23"N 4°53'25"E`), N/S/E/W and decimal commas work too.
- A paste that reads as a place is saved at once. Anything else is explained, and nothing changes.
- **See it on a map** opens the saved place on OpenStreetMap, to check it's your home.
- `runewatt/settings/update` takes `coordinates` as text or as `[latitude, longitude]`. Home
  Assistant clients still see `latitude` and `longitude` in `get_config`.

## v0.3.48 (2026-11-28)

**More than one address for your home** (Settings › Home › Addresses)

- Many home labs reach Runewatt at several addresses: a LAN name, an IP and a tailnet name. Add
  them under **Other addresses**, one per line, next to the external and internal ones.
- A web page on any of the home's addresses may use its API, and a change applies at once. A page
  anywhere else still may not, unless you allow its origin for other web apps.

**Tests stay off your network.** `cargo test` and `cargo run` in the repo keep plugin sockets on
loopback (`RUNEWATT_LAN_LOOPBACK`, [docs/development.md](docs/development.md)), so a test run no
longer opens ports on the network or makes Windows ask to let each test binary through the firewall.

## v0.3.47 (2026-11-28)

**Sign in with your username and password** ([docs/ui.md](docs/ui.md#connection-layer))

- The web app's sign-in page asks for a username and password. You stay signed in on that device:
  it swaps its short-lived access token for a fresh one before it runs out, and reconnects with it.
- Signing out ends the session on the server. A session ended elsewhere (signed out on another
  device, a changed password, an account turned off) brings the page back to sign-in, which says why.
- Wrong passwords and bans get plain answers. A server that's away is retried and doesn't sign you out.
- **Use an access token instead** still takes the owner token printed on first start, or any
  long-lived token. Access tokens lists each signed-in device, such as "Firefox on Linux".

## v0.3.46 (2026-11-28)

**Accounts: sign in with a username and password** ([docs/accounts.md](docs/accounts.md))

- A home has several accounts: admins, who change how it's set up, and members, who see and
  control it. An admin adds people and gives them a username and password with Home Assistant's
  own commands (`config/auth/*`, `config/auth_provider/homeassistant/*`). The web app's pages for
  this come next.
- People sign in through Home Assistant's login flow (`/auth/login_flow`, `/auth/token`), so its
  login page and phone apps can sign in too. Each sign-in is a session: a refresh token for
  30-minute access tokens, ended by signing out, by turning the account off or by changing its
  password.
- Passwords are hashed with Argon2id. Wrong ones count towards the same ban as wrong tokens. A
  sign-in's code only goes back to the site that asked for it, and nobody can lock out the owner
  or themselves.
- Making someone an admin or a member, or turning their account off, closes their open
  connections at once, so they never keep rights they no longer have.

## v0.3.45 (2026-11-28)

**What's new is for the people who run the home** ([docs/ui.md](docs/ui.md#whats-new))

- Only admins see it, and never on a dashboard: a wall tablet signed in as an admin, or anyone
  looking at the home, isn't asked to clear anything.
- What you've seen is kept with your account on the server, so it's cleared once, not in every
  browser and on every phone.
- Each account's app settings are kept on the server through Home Assistant's
  `frontend/get_user_data` and `frontend/set_user_data`, so its apps can keep theirs too. A share
  link can't read or change them.

## v0.3.44 (2026-11-28)

**Plugins speak five more languages** ([docs/localization.md](docs/localization.md#the-common-dictionary))

- The common dictionary of phrases plugins can point at (`@common.state.locked`,
  `@common.message.cant_connect`, …) now comes in Spanish, Italian, Dutch, Brazilian Portuguese
  and Traditional Chinese, as well as English, German, French, Japanese, Korean and Simplified
  Chinese. A plugin that already uses it is translated into them with no change.
- Regional tags find them: `es-419` and `es-MX` read Spanish, `nl-BE` Dutch, `pt-BR` Portuguese,
  and `zh-TW`, `zh-HK` and `zh-MO` Traditional Chinese.

## v0.3.43 (2026-11-28)

**Import from Home Assistant in the web app** ([docs/migrating-from-home-assistant.md](docs/migrating-from-home-assistant.md))

- **Settings → Home Assistant** has **Bring over a Home Assistant setup**. Choose Home Assistant's
  config folder to see what would come over: areas, devices, entities, helpers, automations,
  scripts and scenes, plus what would be left out and why. **Bring it over** adds it all to the
  running server at once, with no restart and no command line.
- The browser sends only the files the import reads. Home Assistant's database, logs and
  `secrets.yaml` never leave your computer. The server ignores any other file, and deletes the
  ones it reads once it's done.
- `POST /api/runewatt/import_ha` (admin) does the same for scripts: `{files, apply}`.
- `runewatt import-ha` stays, for running outside Docker with the server stopped.

## v0.3.42 (2026-11-28)

**What's new, in the app** ([docs/ui.md](docs/ui.md#whats-new))

- New features glint with a gold pip where they are, and on the way there. The **N new** button
  at the bottom of the navigation (**What's new** in the phone menu) lists them, with **Take me
  there**. Each stops glinting once you've used it, pressed **Got it**, or gone to it from the
  list; **Mark all seen** clears them all, with Undo, and they can be turned off.
- It starts with this week's: the home's location and the sun, scenes, scripts, timers and the
  clearer plugin risk ratings. Server settings are only pointed out to admins.
- The demo's sun is where it really is over the demo house, so its sunrise and sunset are right.

## v0.3.41 (2026-11-28)

- `timer.canceled` is accepted wherever Home Assistant's `timer.cancelled` is: in event
  triggers, in subscriptions (WebSocket and plugins) and when firing it. Events still carry Home
  Assistant's name, so its clients see what they expect ([docs/helpers.md](docs/helpers.md)).
- CI checks that Runewatt's own text is in US English (`scripts/check-words.py`), allowing Home
  Assistant's names as it spells them. The few British spellings left in docs and comments are
  fixed.

## v0.3.40 (2026-11-28)

**Runewatt's port is now 9288** (WATT on a phone keypad) ([docs/docker.md](docs/docker.md))

- 8123 is Home Assistant's port, so the two clashed on one machine. 9288 is free, and spells
  WATT.
- **If you upgrade:** a container started with `-p 8123:8123` needs `-p 9288:9288`, or
  `-p 8123:9288` to keep the old address. With host networking, open `:9288`, or set
  `RUNEWATT_BIND=0.0.0.0:8123`. The systemd unit listens on 9288 too; set `RUNEWATT_BIND` in an
  override to keep 8123. Saved logins in the web app point at the old address, so sign in once
  at the new one.

## v0.3.39 (2026-11-28)

**Where your home is, and the sun** ([docs/automations.md](docs/automations.md#the-sun))

- `sun.sun`, as in Home Assistant: above or below the horizon, the next dawn, dusk, sunrise,
  sunset, solar noon and midnight, and the sun's elevation and azimuth. It follows the home's
  location and changes state right at sunrise and sunset.
- Settings → Home has **Use where this device is** (the browser asks first) and **Use this
  device's time zone**. A new server is still in Amsterdam on UTC, so the app says so until
  the location is set.
- Sunrise, sunset and the sun's position are worked out on your server. No outside service is
  asked, for the sun or anything else built in.

## v0.3.38 (2026-11-28)

**Risk ratings that match what's really exposed**

- Plugins hear events under exactly the same rules as limited tokens, from one shared filter.
  A plugin listening with `*` no longer hears other plugins' own events (which go out as their
  sender wrote them) unless it may read every entity, or asks for that event by name.
- Hearing state changes and actions (`state_changed`, `state_reported`, `call_service`) is now
  rated low, for plugins and tokens alike: they're filtered to the devices it may see, with
  codes and PINs removed, so they show nothing reading those devices doesn't, and that reading
  is rated on its own. Listening to everything, or to another named event, is rated review.
- The permission sheet says what a plugin will hear in plain words, and no longer warns about
  lock codes it never receives.

## v0.3.37 (2026-11-28)

**The demo house online**

- The demo house is on the web at <https://runewatt.github.io/Runewatt/>: the real web app,
  opening straight into the in-browser demo, rebuilt whenever the web UI changes. It never
  asks for a server or a token.
- The web UI can be served from a path other than `/`.

## v0.3.36 (2026-11-28)

**Automations, scripts and scenes from Home Assistant**
([docs/migrating-from-home-assistant.md](docs/migrating-from-home-assistant.md))

- `runewatt import-ha` reads Home Assistant's `automations.yaml`, `scripts.yaml` and
  `scenes.yaml`, as Home Assistant reads them (YAML 1.1, anchors and merges).
- Automations come over turned off, so they don't run twice while Home Assistant still runs
  them. One with problems is kept as a draft to fix in the editor. Scripts and scenes work
  straight away; ones with problems are left out, with the reason in the report.
- Ids stay as Home Assistant had them, so `automation.wake_up`, `script.dim` and
  `scene.movie_night` keep their names. Running it again adds only what's new.
- Entries using `!secret` or `!include` are left out, so secrets never land in Runewatt's files.
  A damaged YAML file is reported, not fatal, and a damaged automations file in Runewatt stops
  the import rather than being saved over.

## v0.3.35 (2026-11-28)

**Scenes in the web app**

- A Scenes page: every scene with **Activate**, and an editor. Add entities one by one or a
  whole room; each starts as it is now. Set states, brightness, positions and temperatures by
  hand, or set the room up and press **Use how they are now**. Problems and the permissions it
  needs are shown as you type; the JSON tab takes Home Assistant's syntax.
- The demo's scenes are real scenes now, applied with the server's rules.

## v0.3.34 (2026-11-28)

**Scenes** ([docs/scenes.md](docs/scenes.md))

- Scenes in Home Assistant's syntax: a `name`, an `icon`, and the state for each entity, with
  attributes (`{"state": "on", "brightness": 40}`). Lights, switches, fans, covers, climate,
  media players, locks, helpers and more.
- Each is `scene.<id>`; `scene.turn_on` sets everything at once, leaving alone what's already
  so. `scene.apply`, `scene.create` (with snapshots of entities as they are), `scene.delete` and
  `scene.reload` work as in Home Assistant.
- Saved over `/api/runewatt/scenes` or WebSocket, checked first, with least-privilege
  permissions: saving a scene takes every call it makes, and `scene.apply` and `scene.create`
  only set entities the caller could set itself. Capture entities as they are now to start one.

## v0.3.33 (2026-11-28)

**Scripts in the web app** ([docs/scripts.md](docs/scripts.md))

- A Scripts page: run a script (it asks for the script's fields first, starting from their
  defaults), stop one that's running, and see when each last ran.
- A script editor with the same step cards as automations (or the JSON), the fields and how it
  runs, problems as you type, the permissions it will run with, and its recent runs.
- The demo has two sample scripts, and runs them.

## v0.3.32 (2026-11-28)

**Scripts** ([docs/scripts.md](docs/scripts.md))

- Scripts in Home Assistant's syntax: `alias`, `icon`, `mode`, `fields`, `variables` and a
  `sequence` of the same actions automations have.
- Each is `script.<id>`, on while it runs. Calling `script.<id>` runs it with the call's data as
  its fields and returns when it ends (failing if it fails); `script.turn_on` starts scripts
  without waiting; `script.turn_off`, `toggle` and `reload` work as in Home Assistant.
  Automations can call scripts.
- Saved over `/api/runewatt/scripts` or WebSocket, checked first, with the least-privilege
  scopes automations have. Changes a script makes show in the activity log as that script.

## v0.3.31 (2026-11-28)

**Automations are never saved over a file that couldn't be read**

- If the stored automations can't be read at start (a disk or permissions error), Runewatt
  runs without them and refuses to save any until a restart can read the file. Before, the
  next automation saved replaced every one in it.

## v0.3.30 (2026-11-28)

**A damaged plugin list no longer stops Runewatt**

- The list of installed plugins is synced to disk and keeps the previous copy, so a power cut
  mid-save leaves a readable list. If it's damaged anyway, the previous copy is used.
- If neither can be read, Runewatt starts without plugins (and won't install or remove any
  until the file is fixed) instead of refusing to start.

## v0.3.29 (2026-11-28)

**Settings and dashboards are never saved over a file that couldn't be read**

- If the server settings, a dashboard, the dashboard themes or the dashboard metadata can't be
  read at start (a disk or permissions error), Runewatt still starts, and refuses to save over
  that file until a restart can read it. Before, the next change saved over it, losing every
  setting or theme in it.

## v0.3.28 (2026-11-28)

**Helpers are never lost to a bad disk or a race**

- If the stored helpers can't be read (a disk or permissions error), Runewatt starts without
  that kind and won't save over the file, instead of starting empty and overwriting every
  helper there with the next one made. `runewatt import-ha` stops in the same case.
- Helpers made, changed or deleted at the same moment are all kept. Before, making several at
  once could lose some.

## v0.3.27 (2026-11-28)

**Stopping never loses a backup**

- Stopping Runewatt while a backup is being made waits for it to finish (up to two minutes)
  instead of cutting it short, and no new backup starts once stopping has begun.
- Unfinished backup files left by a server that was killed are cleared at the next start.
- A bug in following a renamed helper, or in finishing a timer, is logged and counted instead
  of stopping that work for good.

## v0.3.26 (2026-11-28)

**Timers and dates** ([docs/helpers.md](docs/helpers.md))

- `timer` helpers count down by themselves, with `start`, `pause`, `cancel`, `finish` and
  `change`, and fire Home Assistant's `timer.*` events for automations. One set to restore
  carries on through a restart, and finishes as Runewatt starts if its time ran out meanwhile.
- `input_datetime` helpers hold a date, a time or both, set with `set_datetime` (a date, a time,
  a date and time, or a timestamp), with HA's attributes.
- Both on the Helpers page, in the demo, and brought over by `runewatt import-ha`.

## v0.3.25 (2026-11-28)

**Areas, helpers and entity settings in the web app**

- Settings → Areas: add, rename and delete areas, and give them icons.
- Settings → Helpers: make toggles, numbers, dropdowns, text, buttons and counters, and delete
  them.
- An entity's panel has Settings: its name, icon and area, whether dashboards that list
  everything show it, and, for helpers and entities nothing provides yet, its entity id.
  Disabling one takes it away until it's turned back on from the list of disabled entities at
  the bottom of Entities.
- Changes made elsewhere (another browser, an app, an agent) show without a reload.
- The demo does all of this too.

## v0.3.24 (2026-11-28)

**Edit areas, devices and entities** ([docs/api.md](docs/api.md#registries))

- Home Assistant's registry commands: create, rename and delete areas; give a device a name or
  an area; name an entity, change its icon or area, hide or disable it. They need
  `registry:write`.
- A name or icon given to an entity shows in its state at once and stays, whatever provides the
  entity; clearing it brings back the provider's own. A disabled entity has no state.
- Helpers, and entities nothing provides yet (such as ones brought over from Home Assistant),
  can get a new entity id. Entities a plugin provides keep theirs.
- Deleting an area takes it off its devices and entities.

## v0.3.23 (2026-11-28)

**Helpers** ([docs/helpers.md](docs/helpers.md))

- `input_boolean`, `input_number`, `input_select`, `input_text`, `input_button` and `counter`,
  with Home Assistant's services, attributes and storage. Make, change and delete them with HA's
  WebSocket commands (`input_boolean/create` and so on; a page in the web app comes later).
- Values that don't fit are refused and the helper keeps its value. Helpers keep their values
  across restarts (an `initial` value wins, as in HA), and keep working when their entity is
  renamed.
- `runewatt import-ha` brings Home Assistant's helpers over too. Their entities, imported with
  the same unique ids, come back to life at once with HA's last values.

## v0.3.22 (2026-11-28)

**Bring a Home Assistant setup over** ([docs/migrating-from-home-assistant.md](docs/migrating-from-home-assistant.md))

- `runewatt import-ha <ha-config-dir>` reads Home Assistant's `.storage` folder and reports what
  it would add: areas, devices and entities, by integration, and anything it would leave out and
  why. `--apply` adds them (with the server stopped). Home Assistant's folder is only read.
- Imported entities keep their ids, names, icons, areas and disabled and hidden flags. Each one
  shows as `unavailable` with its name, icon and unit (or Home Assistant's own last saved state)
  until an integration or plugin that provides it starts and takes it over.
- Nothing already in Runewatt changes: a matching area, device or entity is left out, and what
  was imported points at the one already here. Running it again adds only what's new.
- The Home Assistant importer reads damaged files without stopping: a value of the wrong type
  leaves out just that entry, and Runewatt's own unreadable saved states are copied aside.

## v0.3.21 (2026-11-28)

**The activity log survives restarts** ([docs/api.md](docs/api.md#activity-log))

- Who changed what (a person in the app, a script, an agent over MCP, an automation) is kept in
  `history.db` with state history, for as long as history is. It used to be in memory and
  started empty at every restart.
- The entity view says who made the last change: "Changed 2 minutes ago by the Porch at sunset
  automation". The logbook card says who made each change.
- `GET /api/runewatt/activity` and `runewatt/activity/list` take `before`, to page back.

## v0.3.20 (2026-11-28)

**Backups on a schedule, and in the web app** ([docs/backups.md](docs/backups.md))

- Runewatt backs itself up every day at 03:00 in the home's time zone, and keeps the newest
  seven. A server that was off at that time makes the backup when it next starts. Old backups
  are deleted only once a new one is made. A backup that fails is tried again an hour later,
  and Settings says why it failed.
- **Settings, Backups**: make one now, download or delete one, and set when they're made, how
  many are kept, whether history goes in, and the folder (a mounted disk or share).
- The backup key is shown once in the web app, to an administrator. After that only
  `runewatt backup key` on the server shows it, so a leaked admin token can't read a backup.
- API: `runewatt/backups/*` over the WebSocket, and `GET /api/runewatt/backups/{name}` to
  download one (admin only).

## v0.3.19 (2026-11-28)

**Backups** ([docs/backups.md](docs/backups.md))

- `runewatt backup create` writes one encrypted file holding the config directory: registries,
  dashboards, automations, settings, plugins and their data, and token digests. `--history`
  adds history and automation runs. It's safe while the server runs: databases are copied
  with `VACUUM INTO`.
- Backups use a random key (no passphrase to guess). It's kept in the config directory, never
  put in a backup, and shown once to keep somewhere else.
- `runewatt backup restore` checks the whole backup before changing anything. A wrong key or a
  damaged, cut-short or edited file restores nothing. It refuses while a server is running,
  and keeps the replaced directory as `<dir>.before-restore-<time>`. Existing access tokens
  work on the restored house.
- **Fixed: two servers could run on one config directory**, each overwriting the other's saves.
  A second server now refuses to start.

## v0.3.18 (2026-11-28)

**Calendar triggers see every event** ([docs/automations.md](docs/automations.md#calendars))

- A `calendar` trigger now asks the calendar for its coming events (`calendar.get_events`,
  30 minutes ahead, refreshed every 15 minutes and whenever the calendar changes). Before, it
  saw only the one event in the calendar entity's attributes, so of two overlapping events only
  one fired. Home Assistant's calendars answer through the bridge. Calendars that don't answer
  still fire from their attributes.
- The file-limit test connects its 400 clients side by side, which takes it from about 70
  seconds to a few.

## v0.3.17 (2026-11-28, not published: its release stopped on a formatting check; these changes are in v0.3.18)

**Replays play in what the automation would have switched** ([docs/automations.md](docs/automations.md#replay))

- A replay now simulates the automation's own effects. What each run would have done, such as
  a light turned on or a lock locked, joins the replayed history. Its next run sees the light
  on, and its own triggers see the change. Before, a light it turned on stayed off in the
  replay, so "only if the light is off" conditions passed every time. The report counts these
  changes in `simulated`, and the editor shows the count. `"simulate_effects": false` replays
  history exactly as recorded.
- Fires past the first 200 are dry-run too, up to 5,000, so `would_run` counts all of them. Only
  the first 200 keep their traces, as before.

## v0.3.16 (2026-11-28)

**WebSockets whose clients vanish are closed** ([docs/resilience.md](docs/resilience.md#connections))

- **Fixed: a WebSocket whose client left without closing stayed open for good.** A phone that
  went out of range or a laptop put to sleep sends nothing. If the connection had no
  subscriptions, nothing was written to it either, so it kept its socket and connection slot
  indefinitely. The server now pings every WebSocket every 30 seconds and closes one that has
  sent nothing back for 90 seconds. Browsers and Home Assistant clients answer pings on their
  own.

## v0.3.15 (2026-11-28)

**"Why didn't the porch light come on?"** ([docs/automations.md](docs/automations.md#traces))

- `GET /api/runewatt/automation_runs` (`search_automation_runs`, WebSocket
  `runewatt/automations/search_runs`) searches runs across every automation by time, outcome
  and entity. Given an entity, it also lists every automation that uses it, including ones
  that never ran in the window, with how often the entities their triggers watch changed. It
  also finds runs that reached the entity indirectly, such as a call to its area. AI agents
  are pointed at it for "why did or didn't this happen?".
- The Automations page has a "Why didn't it happen?" panel. Pick an entity and a span to see
  each automation that uses it and its runs, with a trace for each run. For each automation
  that didn't run, it says why: it was off, nothing it watches changed, or what changed didn't
  match its trigger.

## v0.3.14 (2026-11-28)

**Misbehaving clients can't hold the server down** ([docs/resilience.md](docs/resilience.md#connections))

- **Fixed: a socket that never finished a request stayed open for good.** Sockets that sent
  nothing, sent a request a byte at a time, or sat idle after a response each kept a file
  handle. Enough of them would use up the server's handles, and saves would start failing. Now
  a request's head must arrive within 30 seconds.
- Connections are capped at half the open-file limit (64 to 4096), WebSockets included. The
  other half stays free for the server's own files. At start the server raises its open-file
  limit as far as it's allowed, since containers often start with 1024.
- A new test runs the server with 256 file handles and 400 clients connecting at once. Saves
  made meanwhile must all land.
- **Fixed: a clock correction fired every time trigger it skipped over.** A Raspberry Pi
  starts from the time it last saved, and the network corrects it, often by days. The
  automation engine fired every time trigger in between at once, and fired `for` timers early.
  Setting the clock back stopped time triggers until the clock caught up. The engine now
  notices the jump: it skips the triggers inside it and keeps the time `for` timers had left
  ([docs/resilience.md](docs/resilience.md#the-clock)). The systemd unit now starts after the
  system's clock is synchronized.
- Releases now tag the commit at the start of the run, so a run whose publish step fails can
  just be re-run. (Tagging at the end failed whenever a workflow file changed on `main` during
  the build; v0.3.11 and v0.3.12 were published by hand.)

## v0.3.13 (2026-11-28)

**Run it without Docker, locked down** ([docs/systemd.md](docs/systemd.md))

- The release tarballs now include `runewatt.service`, a systemd unit that runs Runewatt as its
  own user. It can write only to its config folder, and has no capabilities, no device nodes,
  no view of other processes, and only the system calls an ordinary service needs. A new
  workflow installs it on amd64 and arm64 machines, loads a plugin under it, uses the API and
  checks that the server stops cleanly. `systemd-analyze security` scores it 1.1 (0 is the most
  locked down, 10 the least).

## v0.3.12 (2026-11-28)

**Changes that race each other** ([docs/resilience.md](docs/resilience.md#changes-that-race-each-other))

- **Fixed: two home settings changed at the same time could lose one.** Each change copied the
  settings before taking a lock, so the second save could put back a field the first had just
  changed. Now the whole change happens under one lock.
- **Fixed: racing automation changes could leave the older one running.** The engine was
  updated after the stored record was unlocked, so two saves, or a save and an on/off switch,
  could reach the engine in the opposite order. It would run a version other than the one
  stored until the next restart.
- Shutdown now stops the registries' save threads. A process that starts another server, as
  the soak test does, no longer collects three idle threads per restart.

## v0.3.11 (2026-11-28)

**Killing the server loses nothing it confirmed** ([docs/resilience.md](docs/resilience.md#killing-the-process))

- A new test kills the real server under load at a different moment each time, then starts it
  again. Every kill must leave no damaged file, and must keep every token, revoke and
  automation save the server had confirmed. It runs 5 kills with every test run, and 200 in the
  weekly soak.
- **Fixed: a token could stop working right after it was created.** The auth store checks for
  changes made by `runewatt-server token ...` from another process. That check could put back
  a copy of the file read while another request was saving, dropping the new token from memory
  and, at the next save, from disk. The check now holds the store's lock while it reads.
- **WebSocket events no longer wait on the network stack.** The server now sets `TCP_NODELAY`.
  Before, an event sent right after another could wait up to 40 ms (200 ms on Windows) for the
  client to acknowledge the first one.

## v0.3.10 (2026-11-28)

**Token lineage on the tokens page**

- A token that an agent or script made for itself now says which token made it, and that it
  goes when that one is revoked. The token that made it lists what it made.
- Revoking a token that made others says, before you confirm, which tokens go with it.

**Screenshots**

- `docs/reviews/v0.3-review.md` now has screenshots of token lineage, the notice on an
  unverified plugin, and a secret field. A new `screenshots.yml` workflow takes them on a cloud
  runner from any script in `web/scripts`.

## v0.3.9 (2026-11-28)

**Soak runs** ([docs/resilience.md](docs/resilience.md#soak-runs))

- A soak run now runs a real server under load for 30 minutes on a cloud runner every week.
  The load is writes, service calls, automations, history reads and WebSocket clients that come
  and go. It also sends bad requests and damages the databases while they're open. It found
  three problems, all fixed:
  - **A refused upload broke the client's next request.** An oversized or unauthorized request
    with a body was answered without `Connection: close`. The client reused the connection,
    and its next request failed. Errors to requests with a body now close the connection.
  - **A truncated database stopped all history.** A database file truncated or swapped
    underneath the server made every write fail with "no such table", which wasn't treated as
    damage. It is now, and any other unexplained write failure gets the file checked.
  - **Shutdown left the database files open** while anything still held the recorder. Shutdown
    now closes them, so they can be moved or backed up as soon as it returns.

## v0.3.8 (2026-11-28)

**History and automation runs survive a database that goes bad mid-run**
([docs/resilience.md](docs/resilience.md))

- Before, if SQLite found a damaged page while the server was running, every write failed until
  the next restart. Now the damaged file is moved aside as `<name>.corrupt-<time>` and a new one
  starts at once, as already happens at startup. The batch that hit the damage is written to
  the new file.
- A read that finds damage gets the file checked, and replaced if SQLite agrees.

## v0.3.7 (2026-11-28)

**Fuzzing and sandbox measurements** ([docs/security.md](docs/security.md))

- Every parser that takes outside input was fuzzed for 15 minutes on cloud runners, about
  55 million inputs in all. That will now run every week. It found one crash: a malformed color
  could crash the theme contrast check. That's fixed, and the input is kept as a regression.
- The example plugins were measured against the wasm module-shape caps (all under 2% of
  every cap). Plugins were also measured on the Pulley interpreter: service calls are about 4×
  slower than native code, and CPU-heavy work about 16× slower.
- A bug that panics in an HTTP handler now gets a 500 response instead of a dropped
  connection. A panic while writing history or automation runs to disk no longer stops all
  later writes.

## v0.3.6 (2026-11-28)

**The v0.3 security review is closed out** ([docs/reviews/v0.3-review.md](docs/reviews/v0.3-review.md))

- The reviewer's proofs of concept were rerun against this release. Each finding's proof
  now fails, which means the bug no longer reproduces, and the two validators no longer disagree. The two timing runs are left for cloud
  runners.
- Every finding now has a regression test in the tree. New tests cover:
  - call events not leaking a lock code to a light-only token;
  - plugin settings and grants staying within the token's scopes;
  - the MCP batch cap;
  - audit lines that can't be forged;
  - filtered dashboard writers changing nothing.

## v0.3.5 (2026-11-28)

**Runewatt recovers from a damaged config directory** ([docs/resilience.md](docs/resilience.md))

- Every settings and registry file keeps its previous version as a `.bak`. A file left
  truncated, zeroed or missing by a power cut or a failing SD card is restored from it. The
  damaged file is kept as `.corrupt-<time>`.
- If neither copy can be read, registries and home settings start empty instead of stopping
  the server. The auth store is the exception: it refuses to start rather than reset every user
  and token, and says which file is damaged.
- A damaged `history.db` or `traces.db` is moved aside and a new one is started, instead of
  history silently staying in memory.
- Temp files left by an interrupted save are cleaned up at startup, and a failed write no
  longer leaves any behind.
- A bug that panics while handling one event no longer stops the automation engine, the
  history recorder or the registries' save thread for good: the event is skipped and logged.

## v0.3.4 (2026-11-28)

The rest of the v0.3 review's low-severity findings, each with a regression test.

- Theme packs are verified once and reused until something on disk changes, instead of on
  every themes, templates or image request. Removing a signer from the trust store still
  takes effect on the next request.
- Re-encoding a large theme-pack image uses about half the memory it did (a 4096 × 4096 PNG
  peaked at 198 MiB; it now stays under 112 MiB).
- The dashboard editor and the server agree on what's blank and what's a whole number:
  a title of only U+FEFF is refused on both sides, and `16.0` is accepted on both.
- Button cards ask for confirmation before any sensitive action, even if the saved card
  doesn't say to.
- Tests for revoking minted tokens, area filtering and MCP session limits.

## v0.3.3 (2026-11-28)

- The common dictionary now has German, Japanese, Korean and Simplified Chinese as well as
  English and French. Plugins that use `@common.` references get these languages for free.
- Chinese tags without a script choose one from the region: `zh-CN` reads `zh-Hans`, and
  `zh-TW`/`zh-HK` read `zh-Hant`.
- Tests check every dictionary language against English: no missing keys, no blanks, the same
  `{placeholders}`, and every plural form the language needs.
- The Virtual Thermostat example ships all six languages.
- `rwp inspect` lines up its per-language report.

## v0.3.2 (2026-11-28)

**Plugins can be translated** ([docs/localization.md](docs/localization.md))

- A plugin can ship one translation file per language. Runewatt shows the plugin in the
  language set under Settings → Home → Language: its name, description, the reasons on the
  consent sheet, settings titles and choices, entity names and service text.
- A common dictionary of phrases every integration needs (states, device classes, settings
  like *Password*, messages like *Can't reach {host}.*), in English and French. A plugin that
  writes `"@common.config.password"` instead of the text is translated for free.
- Plurals and `{placeholders}`, with plural rules for French, Russian, Polish, Czech, Arabic
  and more. Regional languages fall back to their base language (`fr-CA` → `fr` → English).
- `rwp pack` refuses translation keys that don't match the manifest; `rwp inspect` lists what
  each language still leaves in English.
- Home Assistant clients get plugin entity names, states and service text in their language
  from `frontend/get_translations`. Limited tokens and share links only see plugins whose
  entities they can read.
- Plugins can translate their own text at run time, such as the errors they return:
  the new `runewatt:locale@0.1.0` extension gives the language and regional settings, and
  the SDK's `t!("messages.out_of_range", value = t)` translates. The harness runs plugins in
  any language (`.language("fr")`).
- The Virtual Thermostat example ships English and French and uses both.

## v0.3.1 (2026-11-28)

The first release from this repository. It has everything in v0.3.0, plus the hardening work done
since. That work is part of the v0.4 security pass, whose independent review hasn't run yet
([STATUS.md](STATUS.md)).

**Security**

- `call_service` events no longer reach limited tokens through area or device targets.
- Secret plugin settings are write-only and never returned by `plugins:read`.
- `plugins:manage` can only grant capabilities its own scopes cover; sensitive domains need an
  admin.
- Dashboard actions can't hide targets in their data, and garage doors, valves and buttons ask
  for confirmation. Cards added by someone else show who added them.
- MCP batches are capped at 8 calls and 1 MiB of output.
- Audit log fields are escaped.
- Fuzzing harnesses for packages, schemas, themes and images (`fuzz/`, `scripts/fuzz.sh`).

**Also new**

- Home Assistant bridge mode: mirror and control a running Home Assistant (docs/ha-bridge.md).
- Automations: save-time checks, dry runs, replay against recorded history, traces and versions,
  with a web editor (docs/automations.md).
- History is recorded to disk (`history.db`).
- MIT-0 license.
- A new app icon: the rune R, its front one lightning bolt.

**Images**

- `ghcr.io/runewatt/runewatt:0.3.1` and `:latest`, for amd64 and arm64.
