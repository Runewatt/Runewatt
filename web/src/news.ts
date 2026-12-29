// What's new in Runewatt: three recent highlights, with older releases in a quiet history.
// Highlights stay pointed out until used, dismissed, or opened from the navigation's tray.
//
// Add one with each release that brings something people will see (docs/development.md).
//
// It's for the people who run the home, not for everyone who looks at it: only an admin sees it, and never on a
// dashboard, except first-step guidance. What's been seen is kept with the account on the
// server, so it's cleared once, not once per browser; the demo keeps a browser copy.
import { computed, reactive, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { useServerSettings } from '@/stores/settings'
import { useAccounts } from '@/stores/accounts'
import { useToasts } from '@/stores/toasts'
import { loadJSON, saveJSON } from '@/utils/storage'

export interface NewThing {
  kind?: 'intro'
  /** Kept in the record of what's been seen: short, lowercase, never reused. */
  id: string
  /** When the release that brought it came out (YYYY-MM-DD). It's new for NEW_FOR_DAYS after. */
  date: string
  /** The page it's on. */
  where: string
  title: string
  body: string
  /** Where it is, as the tray shows it ("Settings › Home"). */
  crumb: string[]
}

/** Settings that are new, by key: their field carries the pip, and saving one counts as using it. */
/** Plugins new to the catalog, by id: their catalog card carries the pip. */
export const NEW_PLUGINS: Record<string, string[]> = { 'runewatt.theme_hana': ['home-cards', 'theme-text', 'rounded-keys', 'scene-tiles', 'dashboard-theme-fonts', 'pack-artwork-cards', 'hana'], 'runewatt.theme_nightwire': ['theme-controls', 'hud-pictures', 'themeable-meters', 'theme-text', 'mono-captions', 'scene-tiles', 'card-edge-colors', 'dashboard-theme-fonts', 'pack-artwork-cards', 'nightwire'], 'runewatt.theme_shipboard': ['scene-tiles', 'card-edge-colors', 'pack-artwork-cards', 'shipboard'], 'runewatt.theme_farmhouse_modern': ['farmhouse-modern'], 'runewatt.theme_cassette_futurism': ['cassette-office', 'theme-fonts-shapes', 'cassette-futurism'], 'runewatt.theme_bauhaus': ['theme-fonts-shapes'], 'runewatt.theme_swiss': ['theme-fonts-shapes'], 'runewatt.theme_teletext': ['theme-fonts-shapes'], 'runewatt.theme_deco': ['theme-fonts-shapes'], 'runewatt.theme_letterpress': ['theme-fonts-shapes'], 'runewatt.mqtt': ['mqtt-controls-triggers'], 'runewatt.ir': ['uc-docks', 'ir-air-conditioners', 'ir-catalog', 'ir-blasters'], 'runewatt.consoles': ['steam-wake', 'game-consoles'], 'runewatt.kasa': ['kasa-tapo'], 'runewatt.nut': ['nut-ups'], 'runewatt.ipp': ['printers'], 'runewatt.pihole': ['pihole'], 'runewatt.adguard': ['adguard'], 'runewatt.jellyfin': ['jellyfin'], 'runewatt.fronius': ['fronius'], 'runewatt.elgato': ['elgato'], 'runewatt.denon-avr': ['denon-avr'], 'runewatt.tesla-wall-connector': ['tesla-wall-connector'], 'runewatt.octoprint': ['octoprint'], 'runewatt.unfolded-circle': ['unfolded-circle'], 'runewatt.moonraker': ['moonraker'], 'runewatt.rest': ['http-devices'], 'runewatt.kodi': ['kodi'], 'runewatt.plex': ['plex'], 'runewatt.bond': ['bond'], 'runewatt.ecowitt': ['ecowitt'], 'runewatt.reolink': ['reolink'], 'runewatt.daikin': ['daikin'], 'runewatt.frigate': ['frigate'], 'runewatt.twinkly': ['twinkly'], 'runewatt.redfish': ['redfish-logins', 'redfish'], 'runewatt.unifi_protect': ['security-dashboard', 'unifi-protect'], 'runewatt.night-sky': ['night-sky'], 'runewatt.xsense': ['xsense-push', 'xsense'], 'runewatt.pushover': ['pushover'], 'runewatt.gotify': ['gotify'], 'runewatt.openwrt': ['openwrt'], 'runewatt.fritzbox': ['fritzbox'], 'runewatt.email': ['email'], 'runewatt.calendars': ['calendars'], 'runewatt.google-cast': ['google-cast'], 'runewatt.apple-tv': ['apple-tv'], 'runewatt.spotify': ['spotify'], 'runewatt.subsonic': ['subsonic'], 'runewatt.enphase': ['home-solar'], 'runewatt.solaredge': ['home-solar'], 'runewatt.powerwall': ['home-solar'], 'runewatt.forecast-solar': ['energy-forecast'], 'runewatt.nuki': ['smart-locks'], 'runewatt.august': ['smart-locks'], 'runewatt.schlage': ['smart-locks'], 'runewatt.roborock': ['robot-vacuums'], 'runewatt.roomba': ['robot-vacuums'], 'runewatt.tesla': ['tesla-cars'] }

/** Plugin dashboard suggestions that are new, by plugin id: their proposal under New dashboard carries the pip. */
export const NEW_SUGGESTIONS: Record<string, string> = { 'runewatt.unifi_protect': 'security-dashboard', 'runewatt.sonos': 'room-suggestions', 'runewatt.google-cast': 'room-suggestions', 'runewatt.spotify': 'spotify', 'runewatt.powerview': 'room-suggestions', 'runewatt.hue': 'room-suggestions', 'runewatt.lutron': 'room-suggestions', 'runewatt.kasa': 'room-suggestions', 'runewatt.ecobee': 'room-suggestions' }

export const NEW_SETTINGS: Record<string, string> = { lan_agent: 'lan-agent', backup_offsite: 'sftp-backups', plugin_isolation: 'plugin-process', plugin_auto_update: 'plugin-auto-update', server_updates: 'server-updates', unit_system: 'temperature-units', coordinates: 'paste-coordinates', other_urls: 'other-addresses', trusted_proxies: 'trusted-proxies', mqtt_broker: 'mqtt-broker', community_catalog_url: 'community-plugins', picture_folders: 'slideshow' }

/** Newest first. Older entries remain available in release history. */
export const NEWS: NewThing[] = [
  {
    id: 'floor-plans-3d', date: '2026-12-28', where: '/', crumb: ['Home', 'Edit', 'Floor plan', 'Open the floor planner'],
    title: 'Your floor plan as a house in 3D',
    body: 'A floor plan card with rooms can be shown as a house: walls, doors, windows and furniture, with your devices in their live state. Lamps light their own room, a TV shows the app or picture it\'s on, and doors and shades move. The new floor planner draws it all on one screen: drag out rooms, bend walls, add sliding glass with any number of panels, and choose furniture at any size and in any color.',
  },
  {
    id: 'network-map', date: '2026-12-28', where: '/plugins?network', crumb: ['Plugins', 'Network', 'Map'],
    title: 'A map of your network',
    body: 'Plugins › Network can now draw what a scan found: the internet, your router and every device, each with its own picture, grouped by kind or by room. Lights branch off their bridge, and containers off the Runewatt server. With the UniFi Network plugin it also groups devices by the access point or switch they use, and shows which are wired. Choose a device to look closer, or open the map full screen.',
  },
  {
    id: 'picture-cards', date: '2026-12-28', where: '/', crumb: ['Home', 'Edit', 'Add a card', 'Device or Power flow'],
    title: 'Pictures on your dashboards, built in',
    body: 'Two new cards draw your home for you, in your theme\'s colors. Power flow shows solar, grid, battery and home power live on a drawing of a house, with moving lines that show which way it runs; it finds your power sensors by itself. Device shows a vacuum, mower, speaker, TV, lamp and a dozen more with a matching picture, what it\'s doing and its everyday controls. A floor plan no longer needs a picture: lay out your rooms with one tap and they\'re drawn as a plan that lights up.',
  },
  {
    id: 'tesla-cars', date: '2026-12-16', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Tesla cars',
    body: 'A new Tesla plugin shows your cars\' charge, range, location, climate, doors and locks, and can lock, unlock, warm up or charge them, through your own Tesla Fleet API app. Reading never wakes a sleeping car, and today\'s billed requests are counted for you. It needs Runewatt reachable over public HTTPS (Cloudflare Tunnel or Pangolin), since Tesla checks a key Runewatt serves. Not yet tried with a real car.',
  },
  {
    id: 'robot-vacuums', date: '2026-12-16', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Robot vacuums',
    body: 'New Roborock and iRobot Roomba and Braava plugins control robots directly on your network: start, pause, stop, send home, find the robot, change suction and clean chosen rooms, with battery, status, error and bin sensors, and brush and filter wear for Roborock. Roborock reads its robots\' keys from your account after an emailed code; a Roomba gives its password while you hold its Home button. Not yet tried with real robots.',
  },
  {
    id: 'smart-locks', date: '2026-12-16', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Smart locks by brand',
    body: 'New plugins for Nuki bridges (Smart Locks and Openers, with unlatch and instant updates, all on your own network), August and Yale Access, and Schlage Encode. August, Yale and Schlage go through their companies\' unofficial cloud services. The cloud ones say who locked or unlocked, by name, in the logbook. Unlocking still asks you to confirm, and you can require a code. Not yet tried with real locks.',
  },
  {
    id: 'energy-forecast', date: '2026-12-16', where: '/energy', crumb: ['Energy', 'Choose meters', 'Solar forecast'],
    title: 'A solar forecast on the Energy page',
    body: 'Choose a forecast sensor, such as one from the new Forecast.Solar plugin, and the Energy page shows today\'s and tomorrow\'s forecast beside what your panels actually made. Forecast.Solar is free: give each set of panels its tilt, direction and size.',
  },
  {
    id: 'energy-rates', date: '2026-12-16', where: '/energy', crumb: ['Energy', 'Choose meters', 'Pricing'],
    title: 'Energy prices that change with the clock',
    body: 'Set time-of-use and tiered rate plans, with seasons, for what you buy and what you sell, or use a price sensor. Cost is worked out hour by hour, and the Energy page shows the rate now and when it changes next.',
  },
  {
    id: 'home-solar', date: '2026-12-16', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Solar panels and home batteries',
    body: 'New Enphase, SolarEdge and Tesla Powerwall plugins read your system on your own network: solar, grid, home and battery power, battery charge, and energy totals to pick on the Energy page. Enphase gets its gateway token from your Enlighten account, or takes one you paste. SolarEdge reads the inverter over Modbus TCP, once it is turned on in SetApp. Powerwall 2 and Powerwall+ sign in with the gateway\'s password. Powerwall 3 has no local connection, so it can\'t be read yet. Not yet tried with real systems.',
  },
  {
    id: 'floor-plans', date: '2026-12-16', where: '/', crumb: ['Home', 'Edit', 'Add a card', 'Floor plan'],
    title: 'A floor plan card',
    body: 'Put a picture of your home on a dashboard and place your devices on it: drag them from the list onto the picture, or move them with the arrow keys. Lights glow in their color, sensors show their readings, and rooms you draw light up with their lights, motion or warmth. Use a photo, a scan or an SVG drawing; line drawings turn light on dark themes. Every device is a button you can tap, and the plan can also be shown as a list.',
  },
  {
    id: 'camera-talk', date: '2026-12-16', where: '/', crumb: ['Home', 'A camera', 'Hold to talk'],
    title: 'Talk through a camera',
    body: 'Cameras with a speaker now have a hold-to-talk button: hold it and speak, and the camera says it out loud. ONVIF cameras with an audio output work through their RTSP backchannel. It needs the page opened over https and an account allowed to call camera.talk; guest share links never can. Turn it off under Settings › Server › Cameras. Not yet tried with a physical camera.',
  },
  {
    id: 'camera-sound', date: '2026-12-16', where: '/', crumb: ['Home', 'A camera', 'Sound'],
    title: 'Cameras bring their sound',
    body: 'Camera players now carry the camera\'s sound along with its picture. They start muted, and a sound button appears once the camera\'s audio arrives. AAC sound is turned into a form every browser plays, at home, with nothing extra to install. Turn it off under Settings › Server › Cameras.',
  },
  {
    id: 'device-lists', date: '2026-12-15', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'Devices as lists, each with its own fields',
    body: 'More plugins now take a list of devices, each with its own boxes, instead of lines of text with parts to separate yourself: encrypted Bluetooth sensors in BLE Sensors, BTHome and ESPHome (an address and its bindkey), accessories in HomeKit Bridge (an entity, what to show it as and its name), local devices in Tuya (an id, address, local key and protocol version), group addresses in KNX, and registers in Modbus, with their options as choices and switches. Settings saved the old way keep working, and a device added to the new list takes the place of its old line.',
  },
  {
    id: 'setting-lists', date: '2026-12-15', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'Lists you can add to',
    body: 'Plugin settings that take several values, such as device addresses or email recipients, now give each one its own box with Add and Remove, instead of one per line in a text box. Press Enter to start the next, or paste several lines at once and each becomes its own.',
  },
  {
    id: 'calendars', date: '2026-12-15', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'One plugin for every calendar',
    body: 'The new Calendars plugin reads any calendar by its address. Add each calendar with a name and its address: a hosted calendar\'s private iCal address, or a CalDAV account\'s address with that account\'s own username and app password. Mix feeds and accounts on different servers freely. Each feed and each calendar in an account becomes a read-only calendar for dashboards and calendar triggers. Recurring events are worked out at home for both, so CalDAV servers that can\'t expand them work too. It replaces the separate CalDAV and Calendar feed plugins.',
  },
  {
    id: 'clear-skies-splashes', date: '2026-12-15', where: '/settings', crumb: ['Settings', 'Appearance', 'Sky preview'],
    title: 'Bluer clear days, splashier rain',
    body: 'In the Skyscape theme a clear day is now a bright blue sky instead of a dim grey one, fading back as clouds or fog come in. Rain on your cards looks more like water: rounder beads that catch the light, and drops that land with a crown and a spray.',
  },
  {
    id: 'not-answering', date: '2026-12-15', where: '/settings/health', crumb: ['Settings', 'Health'],
    title: 'See what\'s stopped answering',
    body: 'Settings › Health now lists the devices that have been unavailable for 10 minutes or more, like a camera that dropped off the network or a sensor with a flat battery, with how long each has been gone and a link to its entities. If anything is on the list, the summary at the top says so.',
  },
  {
    id: 'sky-fine-tune', date: '2026-12-15', where: '/settings', crumb: ['Settings', 'Appearance', 'Sky preview'],
    title: 'Set the sky\'s weather by hand',
    body: 'With the Skyscape theme on, Sky preview has a new Fine-tune section: sliders for clouds, rain, snow, fog, lightning, wind and temperature, starting from the weather showing. It only changes the sky on this screen, and a reload brings back the real weather.',
  },
  {
    id: 'real-hills', date: '2026-12-15', where: '/settings', crumb: ['Settings', 'Appearance', 'Sky preview'],
    title: 'Your own hills in the sky',
    body: 'The Skyscape theme now draws the real land around your home instead of made-up hills: mountains where you have mountains, open plains where it\'s flat. Your server fetches public elevation maps of the area once and keeps only the skyline. It needs online maps turned on (Settings › Home › Maps and places), and the hills are drawn twice as tall so they show on a screen.',
  },
  {
    id: 'apple-tv', date: '2026-12-15', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Apple TV on your dashboard',
    body: 'The new Apple TV plugin finds the Apple TVs on your network by itself and pairs with the PIN each one shows. Turn them on and off, play, pause and skip, step the volume, open its apps from the card, and press any Siri Remote button from automations. It talks to the Apple TV directly, not through the cloud. It doesn\'t show what is playing: the Apple TV only shares that over AirPlay. It hasn\'t been tried on a real Apple TV yet, so treat it as a preview.',
  },
  {
    id: 'subsonic', date: '2026-12-15', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Play your own music library on your speakers',
    body: 'The new Subsonic plugin connects to the music server you run yourself, like Navidrome, Gonic, Airsonic-Advanced or Ampache. Search or browse your artists, albums and playlists from its page and play them on a speaker in your home, next, or at the end of the queue. Speakers get a short-lived address from Runewatt, never your server\'s sign-in.',
  },
  {
    id: 'voice-brain', date: '2026-12-15', where: '/settings/voice', crumb: ['Settings', 'Voice', 'Local AI'],
    title: 'Your own AI behind the voice assistant',
    body: 'When voice doesn\'t understand a sentence, it can now ask a language model you run yourself, on another computer or in its own container, like Ollama with a small model such as Qwen 3. It turns what you said into commands voice already knows, so “it\'s too dark in here” or “I\'m heading to bed, shut it all down” work, with the same limits as speaking, and anything risky still asks you first. Nothing goes to the cloud.',
  },
  {
    id: 'voice-media', date: '2026-12-15', where: '/settings/voice', crumb: ['Settings', 'Voice'],
    title: 'Pause the music, skip a song, ask the weather',
    body: 'Your voice assistant now runs the music: say “pause”, “resume”, “next song”, “turn it up” or “set the volume to 30”, and it goes to whatever is playing, in the room you\'re in. Ask “what\'s playing?”, “what time is it?”, “what\'s the date?” or “what\'s the weather like?” too. All of it is understood on your server, with nothing sent to the cloud.',
  },
  {
    id: 'announce', date: '2026-12-15', where: '/', crumb: ['Quick actions'],
    title: 'Announcements on every speaker',
    body: 'Type a message in quick actions (Ctrl+K, or the search button), like “dinner is ready”, and choose Announce: it\'s spoken on every speaker in your home, in the voice assistant\'s voice, but not on TVs. Or say it: “announce dinner is ready”, or “announce dinner is ready in the kitchen” for just the kitchen\'s speakers.',
  },
  {
    id: 'whos-home', date: '2026-12-15', where: '/', crumb: ['Home', 'Edit', 'Add a card'],
    title: "Who's home card",
    body: "A new Who's home card shows everyone at a glance: their picture or initials, whether they're home, out or at a place like Work, and since when. It starts with everyone in your home; tap a person for their history. On a shared dashboard link it shows the same, without opening anyone's history.",
  },
  {
    id: 'shared-lists', date: '2026-12-15', where: '/settings/helpers', crumb: ['Settings', 'Helpers'],
    title: 'Shared lists, like the groceries',
    body: 'Make a list, like Groceries or Chores, under Helpers, then put it on a dashboard with the new To-do list card. Anyone at any screen can add to it, check things off and clear what\'s done, and every other screen showing it changes at once. Lists live on your server, with no account anywhere, and a shared dashboard link with controls can edit them too. Drag an item by its handle, or use the arrow keys on it, to put the list in order. You can also use your voice: say "add milk to the groceries", "check off milk" or "what\'s on the groceries?"',
  },
  {
    id: 'skyscape', date: '2026-12-15', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Skyscape: the live sky behind your home',
    body: 'A new dark theme draws the sky over your home as it is right now: the sun and moon where they really are, stars at night, and the weather outside, from passing clouds to rain, snow, fog and lightning. Rain beads on the tops of cards and drips off their corners, snow settles on them, and they cast soft shadows in the sun. Pick Skyscape under Dark theme, then try other weather and hours under Sky preview. Text stays as readable as in any theme, and the sky holds still when your device asks for less motion.',
  },
  {
    id: 'spotify', date: '2026-12-15', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Spotify on your speakers, from the dashboard',
    body: 'The new Spotify plugin shows what Spotify is playing on your phone, computer, Sonos, Cast speakers or TV, with the album art, and with Spotify Premium plays, pauses, skips, seeks and sets the volume, shuffle and repeat. Pick the speaker to play on from the card, and start your playlists, or anything you search for, from its Play on Spotify page. It signs in to a Spotify developer app of your own.',
  },
  {
    id: 'automation-ideas', date: '2026-12-15', where: '/automations', crumb: ['Automations'],
    title: 'Ideas for your first automations and scenes',
    body: 'While you have only a few, the Automations and Scenes pages suggest some made from what your home has: close the shades at sunset, turn the lights on as it gets dark, tell you when someone is at the door, a Good night scene, or Movie time in a room with a TV. Each opens in the editor ready to change, and nothing runs until you save it.',
  },
  {
    id: 'energy-start', date: '2026-12-15', where: '/energy', crumb: ['Energy'],
    title: 'Energy says what it found',
    body: 'Before you choose meters, the Energy page now looks for them: it names the ones it found, or, when nothing in your home measures energy yet, says so and offers the plugins that add plugs, meters, solar panels and batteries that do.',
  },
  {
    id: 'logbook-runs', date: '2026-12-15', where: '/logbook', crumb: ['Logbook'],
    title: 'The logbook folds back-and-forth into one line',
    body: 'A sensor that keeps flipping between two states, like a health check on the edge of a threshold, now takes one line in the Logbook: it says which two states and how many times. Select it to see each change in its place. Changes a person or an automation made always show on their own.',
  },
  {
    id: 'home-lately', date: '2026-12-14', where: '/', crumb: ['Home', 'Right now'],
    title: 'A quiet home says what happened lately',
    body: 'When nothing is happening, Right now on the Home page lists the last few things that did, and when: the door that closed, the motion that cleared. Restarts are left out there, in logbook cards and in the Logbook, so a few minutes offline and back as before isn\'t news; a real outage still shows.',
  },
  {
    id: 'history-quick-picks', date: '2026-12-14', where: '/history', crumb: ['History'],
    title: 'History suggests where to start',
    body: 'An empty History page now offers one-tap starts from what your home has: all the temperatures, humidity, air quality, doors and windows, motion and presence, or power use, side by side, or everything in one room.',
  },
  {
    id: 'room-suggestions', date: '2026-12-14', where: '/', crumb: ['Home', 'Suggestions'],
    title: 'Speakers, shades and lights by room',
    body: 'More plugins now suggest a dashboard, laid out room by room: Sonos and Google Cast a Speakers tab, PowerView a Shades tab, Hue and Lutron a Lights tab (Hue with its scenes, motion, buttons and readings), Kasa your plugs with what they draw, and ecobee your thermostats with who\'s home and each room\'s readings. Things with no room set go last. Preview them under Suggestions and choose Add dashboard to keep one.',
  },
  {
    id: 'home-layout', date: '2026-12-14', where: '/', crumb: ['Home'],
    title: 'A Home page laid out from what you have',
    body: 'Until you save your own, Home now leads with what\'s happening (open doors, leaks, people home) beside the weather, then up to six cameras with the doorbell first, then the thermostats together. Each room with two or more things to control gets its own section, and the rest are grouped by kind: speakers and TVs, lights, shades, switches. Sensors and settings stay in Entities instead of burying the controls, and something with no room set that\'s named for one, like Pool Pump, goes with that room.',
  },
  {
    id: 'redfish-logins', date: '2026-12-14', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'A login for each server\'s BMC',
    body: 'Server management (Redfish) now takes each BMC with its own address, user name and password, and its own certificate fingerprint if you pin one, so BMCs with different logins work side by side. Add and remove BMCs in the plugin\'s settings; a saved password stays with its BMC and is asked for again when the address or user name changes. Settings from before keep working until you add BMCs to the new list. BMCs that redirect their requests, or refuse to list all their servers at once, are read too.',
  },
  {
    id: 'security-dashboard', date: '2026-12-14', where: '/', crumb: ['Home', 'New dashboard'],
    title: 'A security dashboard for UniFi Protect',
    body: 'UniFi Protect now suggests a Security dashboard built from your cameras and sensors: a big live view of your doorbell camera beside snapshots of the others, a list of the motion, people, vehicles, packages and rings happening right now, a log of the last day\'s detections and rings, then doors and windows, leaks and temperatures, floodlights and device health, with the alarm state and connection at the top. Preview it under New dashboard and choose Add dashboard to keep it.',
  },
  {
    id: 'save-and-test', date: '2026-12-14', where: '/plugins', crumb: ['Plugins'],
    title: 'Test connection says whether it worked',
    body: 'Test connection in a plugin\'s settings now tries the settings you just typed: when they aren\'t saved yet the button reads Save and test, saves them and then tests, even while the plugin is still waiting to be set up. The answer shows right under the button, in green with Connection works or in red with Connection failed and the reason. On a catalog card, Installed now opens that plugin\'s settings, or the themes a theme pack added.',
  },
  {
    id: 'google-cast', date: '2026-12-14', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Chromecasts and Nest speakers, as media players',
    body: 'The new Google Cast plugin finds the Chromecasts, Google TVs, Nest and Google Home speakers, TVs with Chromecast built-in and speaker groups on your network by themselves. Each becomes a media player showing what is playing, with its artwork, and the app running, with play, pause, seek, volume and turn off. Runewatt\'s spoken announcements can play on them too.',
  },
  {
    id: 'slideshow', date: '2026-12-14', where: '/', crumb: ['Home'],
    title: 'Slideshows, picture sources and screen mode',
    body: 'A new Slideshow card shows pictures one after another, fading between them, with an optional caption and clock. It shows a picture source: an album of your own pictures, a folder on the server or a web address fetched again every few minutes. Make one from the card\'s editor; folders and addresses are for admins, and folders must sit inside the picture folders in Settings › Server › Pictures (in Docker, mount your photos at /pictures). Pick Screen mode in the editing bar to show one card over the whole page, with no app around it, keeping the screen awake; it suits a wall tablet or a share link. E-ink frames can show a picture source too.',
  },
  {
    id: 'picture-library', date: '2026-12-14', where: '/', crumb: ['Home'],
    title: 'Your own pictures on Image cards',
    body: 'An Image card can now show a picture of your own, not just the device’s picture or theme-pack artwork. Edit the dashboard, open an Image card and, under Picture, press Add picture to choose a file, drag a JPEG, PNG or WebP onto the pictures or paste one from the clipboard. Your pictures sit under Your pictures, above the ones From theme packs, and each has a menu to rename or remove it; removing one that a dashboard shows tells you where first. Runewatt keeps a clean copy of each picture, without its location or camera details, and backups include them.',
  },
  {
    id: 'theme-controls', date: '2026-12-14', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Controls drawn by the theme',
    body: 'Switches, check boxes, radio buttons, sliders, gauges, progress bars and scrollbars now take their colors and look from the theme and its palette, instead of the browser\'s or a separate accent color. A theme can fill a control that is on or light it in its own color, give it an outline and a glow, and square off its gauge ends. The accent color picker is gone: pick a palette of your theme to change its colors. Nightwire 0.6 lights its controls in cyan with a glow and adds an Ultraviolet palette. Update the pack from Plugins to see it.',
  },
  {
    id: 'map-search', date: '2026-12-14', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'Find your home by its address',
    body: 'Pick on a map now searches addresses, streets and places on OpenStreetMap, under the built-in city list, and shows a street map you can zoom right in on. Pinch to zoom, or hold Ctrl (⌘ on a Mac) and scroll; once you click the map, the wheel zooms it too. The pin shows the address it’s on. Your Runewatt server does the looking up, so your browser only talks to Runewatt; turn it off under Settings › Home › Maps and places to keep the picker offline.',
  },
  {
    id: 'busy-buttons', date: '2026-12-14', where: '/plugins', crumb: ['Plugins'],
    title: 'Buttons show they are working',
    body: 'A button that asks the server to do something now answers the moment you press it: a spinner takes the place of its label until the work is done, and pressing it again meanwhile does nothing. Approving a plugin or an update, installing, starting, stopping and removing plugins, saving settings, backups and the rest all work this way, so it\'s clear something is happening even when it takes a few seconds. Dashboard tiles and buttons show a ring while their command waits for the server. With reduced motion on, the spinner shows without turning.',
  },
  {
    id: 'voice-try-plays', date: '2026-12-14', where: '/settings/voice', crumb: ['Settings', 'Voice'],
    title: 'Try it plays out loud, in the voice you pick',
    body: 'Try it in Settings › Voice now plays the sentence: the page\'s security rules had been blocking the audio without a word. A bar fills as it plays, with Stop while it does and Played when it ends, and a problem playing it says so. Pick any of the service\'s voices to hear it in. Push-to-talk had the same problem with the microphone, and works again too.',
  },
  {
    id: 'hud-pictures', date: '2026-12-14', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Heads-up pictures, ruled headings and staggered corners',
    body: 'A theme can now frame the picture at the top of a dashboard like a heads-up display, with a fine grid, a dark veil and corner brackets; rule each section heading with a hairline and a short colored stub; and cut its cards at corners that alternate from one card to the next. Nightwire now does all three, colors its headline words cyan and darkens the city behind the page a little more. Update the pack from Plugins to see it.',
  },
  {
    id: 'themeable-meters', date: '2026-12-14', where: '/', crumb: ['Home', 'Edit'],
    title: 'Gauges with a look of their own',
    body: 'A gauge card can now draw its reading as a smooth arc, a ruled arc of ticks, a row of LED segments or a flat bar, in the theme\'s accent, a color you pick or the device\'s own color, like each ink in a printer. It turns to the theme\'s warning colors when a reading runs low or high, and ink and toner warn at the level the printer reports. A theme can pick the look for all its gauges; Nightwire now draws LED segments. Update the pack from Plugins to see it.',
  },
  {
    id: 'home-cards', date: '2026-12-14', where: '/', crumb: ['Home', 'Edit'],
    title: 'A welcome, home climate and mood tiles',
    body: 'A dashboard can now open with a welcome: a short line, "Welcome home" with your name, and a tagline. Turn it on under the name while editing. Two new cards go with it: Home climate shows the temperature in large type with a word for how it feels, from a thermostat or from your temperature and humidity sensors together, and Set the mood draws a tile for each home mode or scene, with the one in use marked. Picture cards can lay their caption over the picture with a frosted chip on top. Hana 0.4 uses all of it on Little spaces, keeps its picture in a card instead of behind the page, adds a quiet top bar with a mute button and a Hana night look for dark mode. Update the pack from Plugins to see it.',
  },
  {
    id: 'calendar-cards', date: '2026-12-14', where: '/', crumb: ['Home', 'Edit', 'Add a card'],
    title: 'Calendar and Coming up cards',
    body: 'Two new dashboard cards show your calendars. Calendar has month, week, day and list views, puts every calendar in its own color, draws trips and all-day events as bars across the days and marks the time now; tap an event for its details. Coming up shows what\'s on now and next with a countdown, the week ahead with the free time between events, and the big things further out, like trips and weddings, as tiles that say how far away they are. Both suit a screen on the wall.',
  },
  {
    id: 'setup-links', date: '2026-12-14', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'Where to get the key, step by step',
    body: 'A plugin that needs an API key or token now shows numbered steps for getting one, and a button to the page where you make it, with the address it opens next to it. Show QR code opens the same page on your phone. Settings that need a key have a How to get this link under them. UniFi Protect opens Protect on your own console, and UniFi, Pushover, LG ThinQ, Miele, Discord, Slack, Telegram and Gotify have steps too, among others.',
  },
  {
    id: 'email', date: '2026-12-14', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Email notifications',
    body: 'The new Email plugin sends notifications through your own mail server, on the internet or your local network. Enter the server, its encryption, your sign-in and the sender address, test the connection, then use email.send in automations with a subject, a message and up to 10 recipients.',
  },
  {
    id: 'alarm-helper', date: '2026-12-14', where: '/settings/helpers', crumb: ['Settings', 'Helpers'],
    title: 'A home alarm from your own sensors',
    body: 'Settings › Helpers can now make an alarm: pick the door, window and motion sensors each mode watches (away, home, night, vacation), how long you have to leave and to get in, and how long it goes off. Give it a code to disarm it, kept only as a salted hash, and a run of wrong codes locks it for a while. Its panel shows a keypad and a countdown, says which sensor is open if you try to arm with one, and offers to arm anyway. It stays armed through a restart, and an automation that runs when it goes off can sound a siren or send a notification.',
  },
  {
    id: 'fritzbox', date: '2026-12-14', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Who is home, from your FRITZ!Box',
    body: 'The new FRITZ!Box plugin tells who is home from the phones connected to your FRITZ!Box, with no app on the phones. Pick the phones from the devices the box sees, and add each tracker to its person in Settings › Accounts › Who\'s home. It also shows whether the internet is up, your external IP address and the line speeds, and can add a switch for the guest Wi-Fi.',
  },
  {
    id: 'openwrt', date: '2026-12-14', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Who is home, from your OpenWrt router',
    body: 'The new OpenWrt plugin tells who is home from the phones on your Wi-Fi, with no app on the phones. Enter the router\'s address and login, pick the phones from the devices it sees, and add each tracker to its person in Settings › Accounts › Who\'s home. A phone counts as away once it has been off the Wi-Fi for 3 minutes, which you can change. Other OpenWrt access points can be added too.',
  },
  {
    id: 'yaml-editor', date: '2026-12-14', where: '/automations', crumb: ['Automations'],
    title: 'Edit automations, scripts and scenes as YAML',
    body: 'Each editor has a YAML tab next to JSON. Paste or type YAML, and a mistake shows its line and column; saving checks it the same way the visual editor does. Copy YAML takes it out again.',
  },
  {
    id: 'registry-templates', date: '2026-12-14', where: '/automations', crumb: ['Automations'],
    title: 'Templates that know your areas, floors and labels',
    body: 'Templates in automations and scripts can now ask about the home\'s layout: area_entities(\'Kitchen\') lists what\'s in a room, area_name(\'light.porch\') says where something is, and floor_areas, label_entities, device_attr and the rest work the way imported templates expect. Each one shows only what the automation may read.',
  },
  {
    id: 'gotify', date: '2026-12-14', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Gotify notifications',
    body: 'The new Gotify plugin sends notifications through your own Gotify server, on the internet or your local network. Enter the server and the token of an application you made for Runewatt, test the connection, then use gotify.send in automations with a title and a priority from 0 to 10.',
  },
  {
    id: 'pushover', date: '2026-12-14', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Pushover notifications',
    body: 'The new Pushover plugin sends notifications to your phones and computers through Pushover. Paste an application token and your user key (or a group key), test the connection, then use pushover.send in automations with a title, a priority from quiet to emergency alerts that repeat until acknowledged, a sound, chosen devices and a link.',
  },
  {
    id: 'floors-labels', date: '2026-12-14', where: '/settings/areas', crumb: ['Settings', 'Areas'],
    title: 'Floors and labels',
    body: 'Settings › Areas now has floors, which group your areas from the basement up, and labels, which you can give any entity or device, such as "Night lights". An action in an automation or script can reach everything on a floor or with a label, and the scene editor adds a whole floor or label at once. Give an entity its labels in its settings, and a device on its page. Bringing a Home Assistant setup over copies its floors and labels too.',
  },
  {
    id: 'entity-times', date: '2026-12-14', where: '/automations', crumb: ['Automations'],
    title: 'Time triggers that follow a helper or sensor',
    body: 'A time trigger can now go off at the time held by a date and time helper, or by a sensor that reports a moment such as a phone\'s next alarm, with an offset to go off a little before or after. A helper with only a time goes off every day; change it and the automation follows. Pick "The time in a helper or sensor" under At in a time trigger.',
  },
  {
    id: 'edit-helpers', date: '2026-12-14', where: '/settings/helpers', crumb: ['Settings', 'Helpers'],
    title: 'Change a helper after making it',
    body: 'Each helper in Settings › Helpers now has a pencil that opens it to change its name, icon and settings: a number\'s range, step and slider or box, a dropdown\'s options, a timer\'s length, a schedule\'s times, what a helper starts as, and so on. Its entity id stays the same, so automations and dashboards keep working, and a value that no longer fits is brought into the new range or starts over.',
  },
  {
    id: 'zones', date: '2026-12-14', where: '/settings/zones', crumb: ['Settings', 'Zones'],
    title: 'Zones beyond home',
    body: 'Settings › Zones adds places like work or school. Type the coordinates or use where someone is right now, then drag the circle to the right size. People inside show the zone’s name, each zone counts who’s there, and zone triggers and conditions work with all of them.',
  },
  {
    id: 'health-restart', date: '2026-12-14', where: '/settings/health', crumb: ['Settings', 'Health'],
    title: 'Server health at a glance, and a restart button',
    body: 'Settings › Health shows how long Runewatt has been running, free disk space and database sizes, the last backup, plugins that need setting up or have stopped, updates, the MQTT broker and LAN agent, whether the clock is right, and recent errors, each with a link to put it right. Restart Runewatt restarts the server, and the app reconnects by itself.',
  },
  {
    id: 'server-logs', date: '2026-12-14', where: '/settings/logs', crumb: ['Settings', 'Logs'],
    title: 'Runewatt’s own log, in Settings',
    body: 'Settings › Logs shows the server’s recent messages, warnings and errors as they happen. Filter by level, search, copy or download what you see. Access tokens and passwords are removed before anything is kept, and each plugin still has its own log under Plugins.',
  },
  {
    id: 'search-everything', date: '2026-12-14', where: '/', crumb: ['Quick actions'],
    title: 'Quick actions finds everything',
    body: 'Quick actions (Ctrl+K, or the search button) now finds automations, scripts, dashboards, areas, devices, helpers, plugins and every settings page, down to single settings, as well as lights and scenes. Pick one to open it.',
  },
  {
    id: 'bulk-entities', date: '2026-12-14', where: '/entities', crumb: ['Entities'],
    title: 'Change many entities at once',
    body: 'On Entities, press Select (or long-press a row on a phone, or Shift-click a range) to pick several entities, then hide or show them, disable or turn them back on, move them to an area, or remove the ones nothing provides any more, all in one go. Select all takes everything your search shows.',
  },
  {
    id: 'device-settings', date: '2026-12-14', where: '/entities', crumb: ['Entities'],
    title: 'Rename a device and move it to another area',
    body: 'A device\'s page, opened from the device name in any of its entities, now has a name and an area for the whole device. Moving the device moves its entities that have no area of their own; ones you put in an area yourself stay there.',
  },
  {
    id: 'undo-delete', date: '2026-12-14', where: '/automations', crumb: ['Automations'],
    title: 'Undo a delete, and duplicate in one click',
    body: 'Deleting an automation, script or scene now shows Undo for a few seconds, and what you delete waits under Recently deleted at the bottom of its list for 30 days, with its versions and its run history, until you restore it or delete it for good. Duplicate, next to Delete in the editor, makes a copy to change; a copied automation starts turned off.',
  },
  {
    id: 'drawer-history', date: '2026-12-14', where: '/entities', crumb: ['Entities', 'An entity'],
    title: 'A week or a month of history in the entity view',
    body: 'Open any entity and its history now covers the last 24 hours, 7 days or 30 days. Past the few days of full history, a sensor\'s line comes from hourly averages, with its lows and highs as a band, and the view says from when. Show in History opens the History page on that entity and window.',
  },
  {
    id: 'logbook', date: '2026-12-14', where: '/logbook', crumb: ['Logbook'],
    title: 'A Logbook page',
    body: 'The Logbook lists what changed in your home as plain sentences, such as "Front door opened" or "Kitchen light turned off by the Kitchen motion automation", with who or what caused it when Runewatt knows. Pick areas, devices or entities and a window to narrow it down; while the window reaches now, new entries arrive as they happen. Click one to open that entity. Sensors that change all the time stay in History.',
  },
  {
    id: 'history', date: '2026-12-14', where: '/history', crumb: ['History'],
    title: 'A History page',
    body: 'History shows what any entities, areas or devices did over the last hour, today, yesterday, a week, a month or any window you choose. Sensors with readings draw as lines, one chart per unit, and everything else as bars of its states. Past the few days of full history, hourly averages, lows and highs from long-term statistics fill in, and the page says where. Drag across a chart to zoom in, and copy the address to share the view.',
  },
  {
    id: 'xsense-push', date: '2026-12-14', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'X-Sense leaks show within seconds',
    body: 'The X-Sense plugin now keeps a connection to the X-Sense cloud open, so a wet sensor turns on within a second or two instead of at the next check. Everything is still read again every five minutes. If the connection can\'t be made, the plugin checks at its refresh interval instead, and its Connection sensor shows which is in use. Update X-Sense from Plugins to get it.',
  },
  {
    id: 'theme-editor-faces', date: '2026-12-14', where: '/dashboards/themes', crumb: ['Home', 'Theme', 'Make or edit a theme'],
    title: 'Fonts and corner shapes in the theme editor',
    body: 'The dashboard theme editor now picks faces for headings, text, numbers and captions, and a theme you make from a theme pack can use the pack\'s own fonts. Under Layout, pick the corner shape and how buttons, chips and status dots are drawn.',
  },
  {
    id: 'theme-text', date: '2026-12-14', where: '/', crumb: ['Home', 'Edit'],
    title: 'Theme brands, subtitles and colored headline words',
    body: 'A theme can now put a short brand at the top of the side rail, a subtitle under each dashboard\'s name, and a color for words you pick from that name. Pick them under the name while editing a dashboard, in Colored words. Hana and Nightwire now carry their own brand and subtitle. Update the pack from Plugins to see it.',
  },
  {
    id: 'rounded-keys', date: '2026-12-14', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Keys in soft pill tracks',
    body: 'A theme can now set rows of keys, like a thermostat\'s modes and its minus and plus, in one rounded track, with the selected key raised as a light pill. Hana now draws its keys this way. Update the pack from Plugins to see it.',
  },
  {
    id: 'mono-captions', date: '2026-12-14', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Monospaced captions in themes',
    body: 'A theme can now name a monospaced face for its small captions, section notes and the short codes on tiles, either a built-in one or a font its pack carries. Nightwire now sets its captions in IBM Plex Mono, on the whole app and on its dashboard theme. Update the pack from Plugins to see it.',
  },
  {
    id: 'scene-tiles', date: '2026-12-14', where: '/', crumb: ['Home'],
    title: 'Scenes as big tiles',
    body: 'A Buttons card can now draw its scenes and scripts as big tiles in a grid, each with its icon, its name and a short line under it, instead of small buttons in a row. Edit the dashboard, open a Buttons card and pick a Layout; a theme can also make big tiles the default. Shipboard, Nightwire and Hana use them on their starter dashboards.',
  },
  {
    id: 'xsense', date: '2026-12-14', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'X-Sense water leak detectors',
    body: 'The new X-Sense plugin brings in X-Sense Wi-Fi water leak detectors, such as the SWS54 kit: a leak sensor for each detector that turns on when it gets wet, with its battery, signal and whether it is online, plus the base station\'s connection. Buttons self-test a detector or silence its alarm. Sign in with your X-Sense account; a second account that your main one shares the devices with is best, since signing in can sign the X-Sense app out on your phone. The X-Sense cloud is checked every 30 seconds by default.',
  },
  {
    id: 'card-edge-colors', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Cards that take turns with their edge colors',
    body: 'A theme can now give its cards and tiles a short list of edge colors to take in turn, so neighboring cards are edged in different colors whatever border the theme draws. Shipboard rules its cards in peach, lavender and orange, and Nightwire in hot pink, cyan and acid yellow. Update either pack from Plugins to see it.',
  },
  {
    id: 'dashboard-theme-fonts', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Dashboard themes with their pack\'s own fonts and corners',
    body: 'A dashboard theme from a theme pack can now use the fonts that pack carries and the same corner shapes as the app themes, such as panels cut at opposite corners. Hana\'s dashboard theme now sets its text in Nunito, and Nightwire\'s in Antonio and Space Grotesk with chamfered cards. Update the pack from Plugins, then pick its theme for a dashboard.',
  },
  {
    id: 'pack-artwork-cards', date: '2026-12-13', where: '/', crumb: ['Home'],
    title: 'Theme-pack artwork on your dashboards',
    body: 'An Image card can now show artwork from a theme pack you have installed, as a large framed hero with a title and a line under it. Edit the dashboard, add or open an Image card and pick the artwork under Picture. Hana, Nightwire and Shipboard put one on their starter dashboards.',
  },
  {
    id: 'community-plugins', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Browse'],
    title: 'Plugins from the community',
    body: 'Browse now lists plugins other people publish on GitHub. Runewatt finds them every day and lists only those built by the repository they name, which install checks again. No one reviews them, so their cards say who built them, how many stars and downloads they have and when they were last released, and the details point out a fork, an archived repository or a name that looks like another plugin\'s. They never update by themselves. Emptying the community catalog address in Settings turns the list off.',
  },
  {
    id: 'hana', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Hana, an anime slice-of-life theme pack',
    body: 'A cozy, light look for the whole app: soft paper cards, lavender ink and coral warmth, rounded Nunito type, round corners and gentle shadows, with an original illustration of a sunlit apartment glowing softly behind the page. It comes with a Little spaces dashboard to start from. Install it from Plugins › Browse › Themes, then pick it in Settings › Appearance.',
  },
  {
    id: 'nightwire', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Nightwire, a cyberpunk theme pack',
    body: 'A rain-dark terminal look for the whole app: cyan instruments, acid-yellow controls and hot-pink edges across the top of every card, panels cut at opposite corners, Antonio capitals over Space Grotesk, and an original neon megacity illustration behind the page. It comes with an Afterhours dashboard to start from. Install it from Plugins › Browse › Themes, then pick it in Settings › Appearance.',
  },
  {
    id: 'shipboard', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Shipboard, a new theme pack',
    body: 'A sci-fi bridge console for the whole app: flat pastel panels in peach, amber, lavender and periwinkle on black. The navigation rail becomes a column of color blocks joined by a rounded elbow to a bar across the top, headings and numbers are tall condensed caps with a bar after each section title, text is set in a monospace face, and buttons are round pills with no gradients or bevels. Install it from Plugins › Browse › Themes, then pick it in Settings › Appearance.',
  },
  {
    id: 'cassette-office', date: '2026-12-13', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Cassette Futurism goes flat',
    body: 'Cassette Futurism trades its bevels and racing stripes for a flat, civic-retro office look, and its controls change shape to match: the thermostat is a ruled dial with a pointer and a target notch, modes and media keys sit in joined banks of square keys, big numbers glow amber in dark readout windows, sliders become stepped level bars, sensor history is drawn as bars, and tiles carry small code tags. Office (light) lays manila and cream paper beside a walnut rail; Terminal (dark) is amber phosphor on near-black panels. Update the pack in Plugins, then pick it in Settings › Appearance.',
  },
  {
    id: 'plugin-needs-setup', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'Plugins say what they need',
    body: 'A plugin that is missing an account, a key or a password, or whose password was turned down, now shows Needs setup with what to fix, instead of saying it couldn\'t start and trying again and again. Its settings open with the reason at the top, and it starts as soon as you save them.',
  },
  {
    id: 'plugin-sign-in-code', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'Sign in with a code',
    body: 'Plugins that sign in to an online account, such as OneDrive and Google Drive, or Plex when a server wants a token, now show a large code, the address to open on your phone or computer, and a QR code to scan. Enter the code there and setup turns to Connected by itself, with no restart. A countdown shows how long the code lasts, and a new one comes when it runs out.',
  },
  {
    id: 'plugin-settings-order', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'Plugin settings in a sensible order',
    body: 'A plugin\'s settings now come in the order the plugin lists them, such as your account before your password, with a plain name for each. How often to check and how long to wait sit under Advanced, closed until you need them.',
  },
  {
    id: 'update-review', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'Plugin updates that need your OK',
    body: 'When an official plugin\'s update asks for more than you approved, Runewatt holds it back instead of installing it by itself. Its card on the Plugins page now says the update needs your OK, with a banner and a count on Plugins to point it out, and Review update shows what it adds in plain words, each with its risk, before you approve and update. Not now keeps it on the card but stops the count. With automatic updates off, cards say when an update is available.',
  },
  {
    id: 'farmhouse-modern', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Farmhouse Modern, a new theme pack',
    body: 'A calm, homey look for the whole app: warm plaster, cream cards and sage green by day, deep olive with brass by night. Headings are set in Cormorant Garamond over DM Sans, corners are soft, the navigation rail turns olive, and each area card shows its room\'s photo across the top, with a faint plaster texture where a room has none. Text is light and quiet, selected tabs turn olive, and lights and heating glow in soft honey and terracotta. Install it from Plugins › Browse › Themes, then pick it in Settings › Appearance.',
  },
  {
    id: 'area-photos', date: '2026-12-13', where: '/settings/areas', crumb: ['Settings', 'Areas'],
    title: 'Photos for your rooms',
    body: 'Give each area a photo in Settings › Areas, and its area cards show it behind the room\'s name, temperature and lights. Pictures are shrunk and kept as JPEGs on your Runewatt server, with nothing else from the file, and backups include them.',
  },
  {
    id: 'night-sky', date: '2026-12-13', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Is tonight good for stargazing?',
    body: 'The new Night sky forecast plugin scores tonight and the next six nights for stargazing and astrophotography. It works out darkness, moonrise, moonset and the Moon\'s phase for your home, adds cloud, haze, dew, wind and seeing forecasts, and shows the best window to set up. An on/off sensor turns on when tonight is good, so automations can use it. Open-Meteo needs no account; a meteoblue API key works too.',
  },
  {
    id: 'updates-compact', date: '2026-12-13', where: '/settings/about', crumb: ['Settings', 'About'],
    title: 'Updates at a glance',
    body: 'About now says whether Runewatt is up to date and when it last checked, with Check now. Settings › Server › Updates puts everything in one compact panel: what\'s out, when Runewatt updates itself, whether official plugins do, and what the last check did with each plugin.',
  },
  {
    id: 'theme-fonts-shapes', date: '2026-12-13', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Cassette Futurism brings its own fonts',
    body: 'Theme packs can now carry typefaces. Cassette Futurism sets Putty in wide Michroma capitals over Saira text, and CRT in IBM Plex Mono under its amber readouts. Its buttons, chips and lights now take its beveled corners instead of turning round, and Bauhaus, Swiss, Teletext, Deco and Letterpress do the same with their own corners. Update the packs in Plugins, then pick it in Settings › Appearance.',
  },
  {
    id: 'unifi-protect', date: '2026-12-13', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'UniFi Protect cameras and doorbells',
    body: 'The new UniFi Protect plugin brings your Protect cameras in with snapshots and live video, motion and person, vehicle, animal and package detections, and doorbell rings you can start automations from. Floodlights, sensors and chimes come too. It needs a Protect Integration API key.',
  },
  {
    id: 'redfish', date: '2026-12-13', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Servers through their management controller',
    body: 'The new Server management (Redfish) plugin reads a server\'s power state, health, temperatures, fans and power draw from its BMC, and gives you power on, shutdown and restart buttons. Forced power off and restart only appear when you allow them.',
  },
  {
    id: 'twinkly', date: '2026-12-13', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Twinkly lights',
    body: 'The new Twinkly plugin finds your Twinkly lights on the network and turns them on and off, sets their brightness and one color for the whole string, and plays the movies saved on them or their built-in effects. No account.',
  },
  {
    id: 'check-updates', date: '2026-12-13', where: '/settings/server', crumb: ['Settings', 'Server', 'Updates'],
    title: 'Check for updates when you want',
    body: 'Runewatt now looks for new releases once a day instead of every few hours. Settings › Server › Updates shows what you\'re running, what\'s out and when it last looked, and Check now looks right away: it updates official plugins and downloads a new Runewatt as your Updates setting says.',
  },
  {
    id: 'cassette-futurism', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Browse', 'Themes'],
    title: 'Cassette Futurism, a new theme pack',
    body: 'A chunky control-panel look for the whole app, in two versions: Putty, with charcoal keys and orange, brown and tan racing stripes, and CRT, with amber readouts, green lights and scanlines. Both use squared capitals and beveled keys. Install it from Plugins › Browse › Themes, then pick it in Settings › Appearance.',
  },
  {
    id: 'theme-packs-styles', date: '2026-12-13', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Era themes are theme packs now',
    body: 'Deco, Bauhaus, Letterpress, Teletext, Memphis, Atomic, Millennium, Cottage, Swiss, Diner and Solarpunk now come as theme packs, so the app stays small and you add only the looks you use. If you were using one, Runewatt installs its pack for you, even without internet, and shows a similar built-in theme until it arrives. Find them all in Plugins › Browse › Themes.',
  },
  {
    id: 'device-sources', date: '2026-12-13', where: '/entities', crumb: ['Entities', 'A device'],
    title: 'One device, even when several plugins find it',
    body: 'When two plugins find the same device on your network, like a TV that its own plugin and your remote both control, Runewatt now puts them together as one device. Its page says which plugins it comes from, can show only one plugin\'s entities to hide the duplicates, and can separate them again. Automations, scripts and links made with either device keep working.',
  },
  {
    id: 'frame-gallery-tvs', date: '2026-12-13', where: '/plugin-pages', crumb: ['Plugin pages'],
    title: 'The Frame gallery says when a TV needs pairing',
    body: 'Each Frame TV now shows whether it is paired, waiting for you to choose Allow on its screen, turned Runewatt away or not answering, with a Pair button right there. With more than one Samsung TV, the gallery lists them all and switches to another TV\'s art in one click.',
  },
  {
    id: 'installed-kinds', date: '2026-12-13', where: '/plugins', crumb: ['Plugins', 'Installed'],
    title: 'Installed works like Browse',
    body: 'Plugins has two tabs now, Installed and Browse, and each has Plugins and Themes underneath with how many of each, so installed theme packs are one tap from your plugins.',
  },
  {
    id: 'nav-attention', date: '2026-12-13', where: '/plugins', crumb: ['Plugins'],
    title: 'A count of what needs you',
    body: 'Plugins in the navigation now shows how many plugins wait for you, either to be set up or because they stopped working. A plugin still missing its settings says “Needs setup” and which settings to enter, instead of looking crashed.',
  },
  {
    id: 'theme-styles-2', date: '2026-12-13', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Three more themes with a look of their own',
    body: 'Swiss sets heavy black type and red on a strict column grid, Diner brings script signs, chrome trim and a checkered floor, and Solarpunk grows leaf-shaped cards over sunlit honeycomb. Themes can now also change the keyboard focus ring and how heavy icons are drawn. Install one from Plugins › Browse › Themes, then pick it in Settings › Appearance.',
  },
  {
    id: 'theme-styles', date: '2026-12-13', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Eight themes from other eras',
    body: 'New themes change more than color: gold Deco with a sunburst, Bauhaus shapes, inked Letterpress, blocky Teletext, Memphis confetti, an Atomic living room, glossy Millennium and a stitched Cottage. Each brings its own type, corners, borders and shadows. Install one from Plugins › Browse › Themes, then pick it in Settings › Appearance.',
  },
  {
    id: 'theme-palettes', date: '2026-12-13', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Thirty bolder palettes for the built-in themes',
    body: 'Every theme style has new colors to try: jewel-toned darks, candy pastels, sun-faded prints, an amber terminal, a chalkboard blueprint and a palette for each season. Each one recolors the whole theme, down to the glass, the backdrop and the colors of heating, locks and alarms. Pick one from the swatches under a style in Settings › Appearance.',
  },
  {
    id: 'server-updates', date: '2026-12-12', where: '/settings/server', crumb: ['Settings', 'Server'],
    title: 'Runewatt can update itself',
    body: 'Turn on Settings › Server › Updates and new releases arrive without pulling a new image: Runewatt downloads each one, checks it is its own, and restarts into it right away or at an hour you pick. A release that doesn\'t stay up goes back to the version you had, and the audit log notes each step.',
  },
  {
    id: 'plugin-auto-update', date: '2026-12-12', where: '/settings/plugins', crumb: ['Settings', 'Plugins'],
    title: 'Official plugins update by themselves',
    body: 'When an official plugin has a new release that asks for no new permissions, Runewatt installs it after its next catalog check and keeps your settings. Releases that ask for more still wait for your review. The audit log lists each update, and Settings › Plugins can turn this off.',
  },
  {
    id: 'audit-log', date: '2026-12-12', where: '/settings/audit', crumb: ['Settings', 'Audit log'],
    title: 'See every settings change',
    body: 'Settings › Audit log lists each change to settings, plugins, dashboards, rooms, accounts and tokens: who made it, from where, whether it worked and which fields it touched. It also notes each time Runewatt starts or is updated. Values such as passwords are never kept.',
  },
  {
    id: 'notification-delivery-methods', date: '2026-12-11', where: '/plugins', crumb: ['Plugins'],
    title: 'Choose bots or webhooks for chat notifications',
    body: 'Discord and Slack now offer both bot and webhook delivery in plugin settings. Existing setups keep their current method. Bots can choose another destination; webhooks use their configured channel.',
  },
  {
    id: 'mqtt-controls-triggers', date: '2026-12-11', where: '/plugins', crumb: ['Plugins', 'MQTT'],
    title: 'More MQTT controls and automation events',
    body: 'MQTT now discovers number, select and text controls. Discovered buttons and selected topics can start Event automations. Availability and reconnects are more reliable, and retained history does not replay button presses.',
  },
  {
    id: 'messaging-notifications', date: '2026-12-11', where: '/plugins', crumb: ['Plugins'],
    title: 'Send notifications to your chat apps',
    body: 'Telegram, Discord, Slack and Matrix are available as official plugins. Each adds a send page and an automation action. Matrix currently requires a matrix.org account and an unencrypted room.',
  },
  {
    id: 'official-plugin-ids', date: '2026-12-11', where: '/plugins', crumb: ['Plugins'],
    title: 'Official plugins have simpler IDs',
    body: 'Shipped plugins now use names such as runewatt.hue and runewatt.esphome. Compatible installs keep their settings, paired devices and permissions as they move to the new IDs.',
  },
  {
    id: 'quieter-entity-declarations', date: '2026-12-11', where: '/plugins', crumb: ['Plugins'],
    title: 'Less friction when adding devices',
    body: 'A plugin listing lock or cover entities no longer adds red labels or an extra confirmation checkbox. The repeated sandbox notice is gone, too. Acknowledgments still apply to high-risk access, untrusted packages and changes introduced by updates.',
  },
  {
    id: 'plugin-panel-layout', date: '2026-12-11', where: '/plugins', crumb: ['Plugins'],
    title: 'Plugin setup fits the window',
    body: 'Long labels wrap inside plugin panels, including ESPHome setup. Install, save and cancel stay at the bottom while permissions and other details scroll above them.',
  },
  {
    id: 'compact-permissions', date: '2026-12-11', where: '/plugins', crumb: ['Plugins', 'Permissions'],
    title: 'Clearer permission choices',
    body: 'Related permissions now share a heading, with separate choices for discovered devices and addresses you enter. Every grant stays independent. Open a choice’s details for its reason and exact scope, or see how discovery is limited.',
  },
  {
    id: 'cleaner-plugin-cards', date: '2026-12-11', where: '/plugins', crumb: ['Plugins'],
    title: 'Cleaner plugin cards',
    body: 'Versions sit in a small badge beside the name. Repeated publisher labels, entity counts and permission totals are gone. Build summaries are shorter, with a linked commit and technical information under Build details.',
  },
  {
    id: 'quieter-news', date: '2026-12-11', where: '/plugins', crumb: ['What’s new'],
    title: 'Fewer announcements, better directions',
    body: 'Only three recent highlights ask for your attention. Dismiss them individually, browse older updates in Release history, and use feature links to open the exact plugin or setting. Updates without a useful destination stay as notes.',
  },
  {
    id: 'network-groups', date: '2026-12-11', where: '/plugins?network', crumb: ['Plugins', 'Local network'],
    title: 'A clearer view of your network',
    body: 'Devices are grouped by what they do, the Runewatt server appears once with all its addresses, and container or virtual networks are labeled when the scan has evidence. Apple devices, Awair, Plex and Onkyo are easier to recognize.',
  },
  {
    id: 'network-device-icons', date: '2026-12-11', where: '/plugins?network', crumb: ['Plugins', 'Local network'],
    title: 'Recognize devices at a glance',
    body: 'Local network devices now show icons matched to their models, with brand badges for phones, printers and more. Open Inspect to choose your own icon or restore the automatic choice. Your choices follow your account and stay with the device when its IP address changes.',
  },
  {
    id: 'offline-icon-packs', date: '2026-12-11', where: '/entities', crumb: ['Entities'],
    title: 'More icons, ready offline',
    body: 'The icon picker now includes thousands of brand marks from Simple Icons and device shapes from Lucide, alongside Material Design. Pick them for entities, helpers and dashboards without an internet connection.',
  },
  {
    id: 'frigate', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Frigate cameras and what they see',
    body: 'The new Frigate plugin brings in each of your Frigate cameras with live video, and shows when a person, car, pet or anything else Frigate tracks is in view, how many, and in which zone, ready for automations. It works with Frigate’s open port or with a Frigate user and password.',
  },
  {
    id: 'daikin', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Daikin air conditioners and heat pumps',
    body: 'The new Daikin plugin finds Daikin units with a Wi-Fi adapter on your network and lets you turn them on and off, pick the mode, set the temperature, fan speed and swing, and see the room and outdoor temperatures and today’s energy use. No account.',
  },
  {
    id: 'reolink', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Reolink cameras, doorbells and NVRs',
    body: 'The new Reolink plugin shows live video from your Reolink cameras and doorbells, with motion and the camera’s own person, vehicle and animal detection, doorbell presses, and the spotlight, night vision lights and siren on models that have them. Each camera on an NVR or Home Hub shows up on its own. No account; your password stays on the server.',
  },
  {
    id: 'ecowitt', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Ecowitt weather stations',
    body: 'The new Ecowitt plugin finds your weather station’s gateway on the network and brings in everything it hears: temperature, wind, rain, sun and UV outside, the readings indoors, and add-on sensors like soil moisture, leak alarms, air quality and lightning. No account, and each battery tells you when it’s low.',
  },
  {
    id: 'more-controls', date: '2026-12-10', where: '/', crumb: ['Home'],
    title: 'Fans, settings and buttons on their cards',
    body: 'Fans get a speed slider on their card, and their details offer each speed by number, which way they turn, sweeping and their modes. Settings a device offers, like a fireplace’s flame height, a desk’s height or a dishwasher program, change right from the card, and buttons press with a tap.',
  },
  {
    id: 'bond', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Bond fans, shades and fireplaces',
    body: 'The new Bond plugin finds your Bond Bridge and brings in the ceiling fans, shades, fireplaces and lights it controls by radio: fan speed, direction and light, shade position and flame height. If someone used the remote that came with the fan, tell Runewatt what it’s really doing.',
  },
  {
    id: 'plex', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Plex',
    body: 'The new Plex plugin finds your Plex Media Server and shows what each app is playing and who’s watching. Pause, seek and skip on apps that take commands, see how big each library is, and scan for new files from an automation.',
  },
  {
    id: 'media-controls', date: '2026-12-10', where: '/', crumb: ['Home'],
    title: 'Fuller media controls',
    body: 'Media cards now offer only what the player can do: drag to seek, mute, and wake a TV that’s off. Open one for power, stop, shuffle, repeat, a full volume slider, and its inputs and sound modes to pick from.',
  },
  {
    id: 'kodi', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Kodi',
    body: 'The new Kodi plugin finds Kodi and LibreELEC boxes on your network and shows what’s playing with its picture. Play, pause, seek, skip and change the volume, open a stream, press remote buttons, or put a notification on the TV from an automation.',
  },
  {
    id: 'found-media', date: '2026-12-10', where: '/plugins', crumb: ['Plugins'],
    title: 'Jellyfin and Denon found for you',
    body: 'Runewatt now finds Jellyfin and Emby servers and Denon and Marantz receivers on your network, suggests their plugins, and fills in the address for you.',
  },
  {
    id: 'http-devices', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Any device with a web API',
    body: 'The new HTTP devices plugin turns a device’s local web API into sensors, switches, buttons and numbers from a short JSON description, no plugin to write. Inspect the device under Plugins › Network and an AI agent can work out the description for you.',
  },
  {
    id: 'found-addresses', date: '2026-12-10', where: '/plugins', crumb: ['Plugins'],
    title: 'Addresses found for you',
    body: 'When Runewatt has heard a plugin’s device on your network, its settings offer the address under the address box: tap it instead of looking it up. Unfolded Circle remotes, OctoPrint and Klipper printers are now found on the network too.',
  },
  {
    id: 'moonraker', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Klipper 3D printers',
    body: 'The new Moonraker plugin follows Klipper printers, the ones you run with Mainsail or Fluidd: the file, progress, time left, and nozzle and bed temperatures. Pause, resume or cancel a print, or run a macro from an automation.',
  },
  {
    id: 'unfolded-circle', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Unfolded Circle remotes',
    body: 'The new Unfolded Circle plugin shows your Remote Two or Remote 3: its battery, whether it’s charging, and your activities as switches, so an automation can start "Watch TV" for you.',
  },
  {
    id: 'uc-docks', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Unfolded Circle docks as IR blasters',
    body: 'The IR Blasters plugin now sends through an Unfolded Circle Remote Two or Remote 3 and its docks. Add the remote and its PIN, and the remote catalog, air conditioners and buttons all work through your dock.',
  },
  {
    id: 'octoprint', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'OctoPrint 3D printers',
    body: 'The new OctoPrint plugin shows what your 3D printer is up to: the file, how far along it is, the time left and the nozzle and bed temperatures. Pause, resume or cancel a print, or have an automation tell you when it finishes.',
  },
  {
    id: 'tesla-wall-connector', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Tesla Wall Connector',
    body: 'The new Wall Connector plugin reads your Tesla charger on the local network: whether a car is plugged in and charging, how much power it draws, the energy of this session, and a lifetime total you can pick on the Energy page. No Tesla account needed.',
  },
  {
    id: 'denon-avr', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Denon and Marantz receivers',
    body: 'The new Denon and Marantz plugin controls your AV receiver on the local network: power, volume, mute, inputs with the names you gave them, surround mode, and Zone 2 and 3 as their own players.',
  },
  {
    id: 'batteries', date: '2026-12-10', where: '/settings/batteries', crumb: ['Settings', 'Batteries'],
    title: 'Every battery in one list',
    body: 'Settings has a new Batteries page: every battery in the home, emptiest first, so you know what to buy before something stops working. Sensors that went quiet are listed too, since a flat battery is the usual reason. Tap one to see its history.',
  },
  {
    id: 'elgato', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Elgato lights',
    body: 'The new Elgato plugin finds your Key Lights, Ring Lights and Light Strips on the network by itself: turn them on with your camera, set brightness and warmth, color a Light Strip, and press Identify to make one blink so you know which is which.',
  },
  {
    id: 'fronius', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Fronius solar',
    body: 'The new Fronius plugin reads your solar inverter on the local network: what the panels make, what the home uses, what goes to the grid, and the battery’s charge, with energy totals you can pick on the Energy page. Works with Gen24 and Datamanager inverters, no cloud account.',
  },
  {
    id: 'area-entities', date: '2026-12-10', where: '/settings/areas', crumb: ['Settings', 'Areas'],
    title: 'What’s in each area',
    body: 'Settings › Areas now shows how many things are in each room. Tap the count to see them all on the Entities page, and tap a room’s icon to change it.',
  },
  {
    id: 'media-art', date: '2026-12-10', where: '/', crumb: ['Home'],
    title: 'Cover art on media cards',
    body: 'Media cards now show the album cover, poster or show art for what’s playing, from Sonos, Jellyfin, Kodi and anything else that shares a picture. A player that’s idle folds down to a slim card so the playing ones stand out.',
  },
  {
    id: 'jellyfin', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Jellyfin and Emby',
    body: 'The new Jellyfin plugin shows what every TV, phone and browser is watching or listening to on your Jellyfin or Emby server, with the poster, and lets you pause, skip, seek or turn it down from Runewatt. Dim the lights when a movie starts, or put “Dinner’s ready” on the TV.',
  },
  {
    id: 'adguard', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'AdGuard Home',
    body: 'The new AdGuard Home plugin shows how many DNS queries it answered and blocked, and gives you switches for protection, safe browsing, parental control and safe search. Pause protection for a few minutes when a site won’t load, from a dashboard or an automation.',
  },
  {
    id: 'pihole', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Pi-hole',
    body: 'The new Pi-hole plugin shows how many DNS queries your Pi-hole answered today and how many it blocked, and gives you a switch that pauses ad blocking, for a few minutes or until you turn it back on. Works with Pi-hole 6 and 5.',
  },
  {
    id: 'printers', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Printers',
    body: 'The new Printers (IPP) plugin finds the printers on your network by itself and shows how much ink or toner each cartridge has left, whether the printer is idle or printing, and when it’s stuck on a paper jam, an empty tray or an open cover. Any AirPrint printer works.',
  },
  {
    id: 'nut-ups', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Your UPS',
    body: 'The new UPS (Network UPS Tools) plugin shows whether your UPS is on mains or battery, how much charge and runtime it has left, and how much power it’s supplying. It reads the NUT server a NAS, a Raspberry Pi or the computer the UPS is plugged into runs. Give it a user name from that server and it can run a battery test too.',
  },
  {
    id: 'kasa-tapo', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'TP-Link Kasa and Tapo',
    body: 'The new TP-Link Kasa and Tapo plugin runs their plugs, power strips, wall switches, dimmers and bulbs on your network, without the cloud, with power and energy from plugs that measure it. It finds them by itself. Newer firmware asks for the TP-Link account the device was set up with; enter it in the plugin’s settings and it’s only used to sign in to the device itself.',
  },
  {
    id: 'steam-wake', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Wake a gaming PC',
    body: 'The Game Consoles plugin can now turn on a computer running Steam with Wake-on-LAN. Each one shows its MAC addresses; copy one into the plugin’s Wake-on-LAN MAC addresses setting, and turning the computer on wakes it. Wake-on-LAN has to be switched on in the computer’s own settings, and it works best over a cable.',
  },
  {
    id: 'ir-air-conditioners', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Air conditioners with an IR remote',
    body: 'The IR Blasters plugin can now run about 400 air conditioners as thermostats, with their modes, fan speeds and temperatures. On its Air conditioners page, search for yours by maker or model, press Try on, and when it starts cooling, Add it. Its codes are fetched once from SmartIR on GitHub and then kept, so it works without the internet after that.',
  },
  {
    id: 'eink-oepl', date: '2026-12-10', where: '/settings/eink', crumb: ['Settings', 'E-ink frames'],
    title: 'OpenEPaperLink e-ink tags',
    body: 'Runewatt can now keep OpenEPaperLink e-ink tags supplied, the small shelf-label screens that run open firmware. Choose Add OpenEPaperLink tags, enter your access point’s address and add tags from the list. Each shows photos or a dashboard like any frame, and Runewatt sends it a new picture whenever that changes. Their battery and signal show up as sensors.',
  },
  {
    id: 'eink-dashboards', date: '2026-12-10', where: '/settings/eink', crumb: ['Settings', 'E-ink frames'],
    title: 'Dashboards on e-ink frames',
    body: 'An e-ink frame can now show a dashboard instead of photos: set Shows to A dashboard and pick what it shows. It gets the day and date, the weather big at the top, and a tile for each thing you picked, written the way you’d say it: the front door Closed, Sam Away, the kitchen at 21.5 °C.',
  },
  {
    id: 'game-consoles', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Game consoles as media players',
    body: 'The new Game Consoles plugin finds PlayStations, Xboxes, Steam Decks and computers running Steam by themselves and shows each as a media player: on, in rest mode or off, and the game being played, so an automation can dim the lights when a game starts. It can turn an Xbox on when the Xbox is set to sleep rather than shut down.',
  },
  {
    id: 'eink-frames', date: '2026-12-10', where: '/settings/eink', crumb: ['Settings', 'E-ink frames'],
    title: 'Photos on e-ink frames',
    body: 'Runewatt can now be the server for TRMNL e-ink frames. Point one at Runewatt in its Wi-Fi setup and add it by the code it shows, then add photos in Settings › E-ink frames: each frame takes turns through them, fitted and dithered for its screen (black and white, grays, or the six colors of Spectra photo frames). Frames that fetch a picture from a link, like ESPHome or Inkplate ones, get a link of their own.',
  },
  {
    id: 'ir-catalog', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Find your remote’s codes in a catalog',
    body: 'The IR Blasters plugin now has about 1,400 remotes built in, from TVs and receivers to fans and lights. Its page under Plugin pages has a search box: type a brand and a kind of device, like “samsung tv”, press Try power on a result, and when your device turns on or off, Add gives it a button for every command. Plugin pages can have search boxes like it now.',
  },
  {
    id: 'ir-blasters', date: '2026-12-10', where: '/plugins?browse', crumb: ['Plugins', 'Browse'],
    title: 'Control anything with an IR remote',
    body: 'The new IR Blasters plugin sends infrared codes through a Global Caché iTach or a Broadlink RM on your network, so TVs, amplifiers, fans and air conditioners with a plain remote can be run from Runewatt. Broadlink blasters are found by themselves and can learn codes from your own remote; codes from other apps and databases work in any of their usual forms (Pronto, Broadlink, sendir, NEC and the like). Each command gets a button.',
  },
  {
    id: 'network-consoles', date: '2026-12-10', where: '/plugins', crumb: ['Plugins', 'Network'],
    title: 'Game consoles and Steam Decks on your network',
    body: 'A network scan now asks PlayStations, Xboxes and Steam what they are. A PlayStation says whether it’s on or in rest mode and what it’s playing, an Xbox gives its name, and every computer running Steam says whether a game is running and whether it’s a Steam Deck. Search the Network tab for a game’s name to find the console playing it.',
  },
  {
    id: 'device-inspector', date: '2026-12-09', where: '/plugins', crumb: ['Plugins', 'Network', 'Inspect'],
    title: 'Look closer at a device, and let an AI agent help you add it',
    body: 'Inspect on a device in Plugins › Network shows which common ports it answers on, what its web server says (and whether it wants a login), what services greet with, and the details it announces. Copy for an AI agent copies a summary to paste into a chat with one, with the Runewatt tools it can use through MCP to try the device’s protocol out. Those tools only reach devices the scan listed.',
  },
  {
    id: 'network-tab', date: '2026-12-09', where: '/plugins', crumb: ['Plugins', 'Network'],
    title: 'Everything on your network, in one findable list',
    body: 'Plugins › Network scans your network and lists every device on it: what it calls itself, who made it (from its MAC address), what it offers, like AirPlay, printing or a web page, and which plugin works with it. Search by any of it, filter by kind, and open a device’s own page.',
  },
  {
    id: 'device-pages', date: '2026-12-09', where: '/plugins', crumb: ['Plugins', 'Browse'],
    title: 'Open a found device’s page, and point Tasmota plugs at Runewatt',
    body: 'Devices found on your network that have a web page of their own (Tasmota and Shelly devices, and others that advertise one) now have an Open its page button. Runewatt also finds Tasmota devices by asking the machines it knows, and Look again asks every address on your network. Use Runewatt’s broker then points one at the built-in MQTT broker for you, asking for its web password if it has one; it restarts and the Tasmota plugin picks it up.',
  },
  {
    id: 'verified-plugins', date: '2026-12-09', where: '/plugins', crumb: ['Plugins', 'Browse'],
    title: 'Runewatt’s own plugins are Verified builds',
    body: 'Each release now proves, through a public build attestation, that its plugins were built from the Runewatt repository by its release workflow. Those plugins show Verified, and their details say the commit they were built from. Cards no longer mark the ordinary signed case; they mark only Verified builds and plugins that need a second look: community listings and sideloaded files.',
  },
  {
    id: 'plugin-sources', date: '2026-12-09', where: '/plugins', crumb: ['Plugins', 'Browse'],
    title: 'Plugin sources in one place, out of the way',
    body: 'Install from GitHub and private plugin registries have moved off the Browse page into Sources, a button beside Plugins and Themes. It lists the plugins installed from GitHub, each linking to its repository, and the registries you have signed in to, with the forms to add another underneath.',
  },
  {
    id: 'notes-in-app', date: '2026-12-09', where: '/automations', crumb: ['Automations'],
    title: 'Notifications that stay until dismissed',
    body: 'Automations and scripts can now show a notification in the app with the Show a notification action (persistent_notification.create). It stays under the bell in the menu, on every device, until someone dismisses it, and survives the server restarting. Give it an id to replace it or dismiss it from an automation later. The trigger A notification in the app changes starts an automation when one is shown, replaced or dismissed.',
  },
  {
    id: 'found-nearby', date: '2026-12-09', where: '/plugins', crumb: ['Plugins', 'Browse'],
    title: 'Plugins for what’s on your network',
    body: 'Runewatt now listens for devices announcing themselves on your network, and looks at what’s plugged into its USB ports. Browse shows the catalog plugins for what it found, and an installed plugin’s card names the devices it’s for. Only Runewatt listens: no plugin runs and nothing leaves your network. Turn it off under Settings › Network › Finding devices.',
  },
  {
    id: 'names-your-language', date: '2026-12-09', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Plugin entity names in your language',
    body: 'Names a plugin gives its entities, such as Temperature or Battery, now read in the language picked here, when the plugin has it, even if the server is set to another. Names you have given entities yourself stay as you wrote them.',
  },
  {
    id: 'theme-previews', date: '2026-12-08', where: '/plugins', crumb: ['Plugins'],
    title: 'Theme previews side by side',
    body: 'A theme pack’s previews now sit side by side across its card, rather than stacked in a narrow column. When there are more than fit, scroll or swipe along them, or use the arrows at either end.',
  },
  {
    id: 'plugin-retrying', date: '2026-12-08', where: '/plugins', crumb: ['Plugins'],
    title: 'A plugin that can’t reach its service waits, not crashes',
    body: 'When a plugin can’t start because the network is down or a device or cloud service doesn’t answer, it now shows Retrying with the reason, and tries again on its own until it gets through. It’s no longer counted as a crash or turned off after a few tries. Try now starts it straight away.',
  },
  {
    id: 'settings-your-language', date: '2026-12-06', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'Server settings in your language',
    body: 'The server’s settings pages, from Home and Network to Limits and Backups, now read in the language picked under Settings › Appearance, with their help text, their choices and the reason when a change is refused.',
  },
  {
    id: 'accessibility', date: '2026-12-06', where: '/settings/about', crumb: ['Settings', 'About'],
    title: 'Better with a screen reader and the keyboard',
    body: 'Every control now has a name, and changing page announces the new one and moves focus there. Charts have a one-line summary and a table to show instead. Tabs, choices and menus take the arrow keys, and dashboard cards move with them in edit mode. A field with a problem says why. Windows contrast themes keep focus, choices and switches visible.',
  },
  {
    id: 'plugins-your-language', date: '2026-12-06', where: '/plugins', crumb: ['Plugins'],
    title: 'Plugins in your language',
    body: 'Plugin names, descriptions, settings and the permissions sheet now come in the language picked under Settings › Appearance, when the plugin has it, even if the server is set to another. Entity names still follow the server’s language.',
  },
  {
    id: 'sftp-backups', date: '2026-12-06', where: '/settings/backups', crumb: ['Settings', 'Backups'],
    title: 'Backups to a NAS over SFTP',
    body: 'There’s now a plugin for keeping copies on a NAS or any machine on your network with an SSH server. Install it, enter the address and an account, add the key line it shows to that account’s authorized_keys (or give a password), and choose “SFTP (a plugin)” under Copy each backup to. It checks the server’s host key every time, and copies are encrypted before they leave.',
  },
  {
    id: 'google-drive-backups', date: '2026-12-06', where: '/settings/backups', crumb: ['Settings', 'Backups'],
    title: 'Backups to Google Drive',
    body: 'There’s now a plugin for keeping off-site copies in Google Drive. Install it, give it a Google OAuth client of your own (type TVs and Limited Input devices), enter the code it shows at google.com/device, and choose “Google Drive (a plugin)” under Copy each backup to. It sees only the folder it makes, and copies are encrypted before they leave.',
  },
  {
    id: 'onedrive-backups', date: '2026-12-06', where: '/settings/backups', crumb: ['Settings', 'Backups'],
    title: 'Backups to OneDrive',
    body: 'There’s now a plugin for keeping off-site copies in OneDrive. Install it, give it the ID of a Microsoft app of your own, enter the code it shows at microsoft.com/devicelogin, and choose “OneDrive (a plugin)” under Copy each backup to. Copies are encrypted before they leave.',
  },
  {
    id: 'plugin-pages', date: '2026-12-05', where: '/plugin-pages', crumb: ['Plugin pages'],
    title: 'Pages and cards from plugins',
    body: 'A plugin can now offer its own controls: a page, a section in a device’s details or a dashboard card. Runewatt draws them itself and asks before any change. The Samsung TV plugin uses it for a Frame gallery: browse your photos, upload new ones and show them in Art Mode.',
  },
  {
    id: 'performance', date: '2026-12-05', where: '/settings/performance', crumb: ['Settings', 'Performance'],
    title: 'How hard Runewatt is working',
    body: 'Settings › Performance charts the CPU and memory Runewatt uses, and its container’s, over the last ten minutes.',
  },
  {
    id: 'plugin-dashboards', date: '2026-12-05', where: '/plugins', crumb: ['Plugins'],
    title: 'Dashboards suggested by plugins',
    body: 'A plugin can propose a dashboard built from the devices it found, starting with iAqualink’s pool page. Preview it under New dashboard; nothing is added until you choose Add dashboard. Theme packs with several palettes now show as one choice with a swatch for each.',
  },
  {
    id: 'home-map-picker', date: '2026-12-02', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'Pick your home on a map',
    body: 'Zoom in, place a pin and adjust it before saving. You can still paste coordinates or use this device’s location.',
  },
  {
    id: 'lan-agent', date: '2026-11-30', where: '/settings/network', crumb: ['Settings', 'Local network'],
    title: 'A LAN agent',
    body: 'Runewatt can now run with no network of its own, while a small LAN agent reaches your devices for it within limits you set in its lan-agent.toml. Point Settings › Local network › LAN agent at it. The deployment guide has the setup, and the HomeKit bridge works through it too.',
  },
  {
    id: 'web-language', date: '2026-11-30', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Pick a language',
    body: 'Runewatt now follows your browser’s language, or the one you pick in Settings › Appearance › Language: 21 languages so far. The menus, the quick actions palette, What’s new, the sign-in page, the NFC tag and share pages, dashboards (their menus, editing bar, card and section tools, the card editor and its options, and empty pages), the greeting and summary on Home, the new dashboard, share and theme sheets, shared links’ PIN and unavailable pages, the entity drawer, the Entities page, the automation, script and scene lists, the automation, scene, script and dashboard theme editors, run traces, the review sheet for proposed automations, the trigger, condition and action menus and fields, the sentences that sum up each block, “Why didn’t it happen?”, the home mode switch, the Energy page, the Plugins page with its permission sheet, trust notes and plugin settings, the Connection and Areas settings pages, where your home is, the Home Assistant bridge status and import, the USB sticks, Zigbee and Z-Wave panels, backups with their off-site copies and restoring, writing and scanning NFC tags, the This device page with installing the app, the wall tablet, notifications and phone apps, the settings search, token permissions and their activity, creating a token, the Tokens page, the Helpers page, the Code cards page, the Settings page descriptions, the Voice page, the Accounts page, the Developer page, the code card editor’s error messages, the theme preview, the dashboard editor’s error messages, the theme checker’s error messages, the messages when you import an app theme, the errors when connecting or signing in, the generated Home dashboard’s sections, the errors when signing in with a password or passkey, the dashboard and theme save messages, an entity’s settings, the messages when a plugin is installed or a script stopped, the weather and alarm panel cards, weather conditions, the light, lock, blind, thermostat and media player tiles, the camera player, the code card messages, the reminder to set your home’s location, the room card, the checks on server settings, the voice assistant’s own replies, the built-in themes’ descriptions, the offer to reload for a new version, the button card’s confirmation hint, page titles in the browser tab and on a phone, the statistic card’s labels, the logbook and button cards’ default names, the chart card’s screen reader label, the script run form’s field checks, the map card’s distances and directions, decimal numbers on thermostats and in theme checks, the message when a change can’t be made offline, each server setting’s buttons, and the states of things (On, Locked, Away) come first; most other pages are still in English.',
  },
  {
    id: 'plugin-backups', date: '2026-11-30', where: '/settings/backups', crumb: ['Settings', 'Backups'],
    title: 'Backups to Dropbox',
    body: 'Off-site copies can now go to a plugin, and there’s one for Dropbox. Install it, give it the key of a Dropbox app of your own, and choose “Dropbox (a plugin)” under Copy each backup to. Copies are encrypted before they leave.',
  },
  {
    id: 'agent-presets', date: '2026-11-30', where: '/settings/tokens', crumb: ['Settings', 'Access tokens'],
    title: 'Tokens for AI assistants',
    body: 'New token presets for AI assistants: look only, writes automations, and runs the home. Whatever an assistant may do, a change to a lock, alarm or cover, to tokens, or to more than 10 things at once now shows it a preview first, which it must show you and repeat to go ahead.',
  },
  {
    id: 'voice-exposure', date: '2026-11-30', where: '/settings/voice', crumb: ['Settings', 'Voice'],
    title: 'What voice can use',
    body: 'Settings › Voice now lists everything voice can use, room by room, with a switch on each. Search to add something it can’t use yet, like a lock: voice still asks “are you sure?” before unlocking it.',
  },
  {
    id: 'voice-push-to-talk', date: '2026-11-30', where: '/', crumb: ['Quick actions'],
    title: 'Push-to-talk',
    body: 'Open quick actions (Ctrl+K, or the search button) and press the microphone to say a command instead of typing it. It goes through the preferred pipeline in Settings › Voice, so that needs speech-to-text, and works where the app is opened over https.',
  },
  {
    id: 'voice-timers', date: '2026-11-30', where: '/settings/voice', crumb: ['Settings', 'Voice'],
    title: 'Timers on voice satellites',
    body: 'Say “set a 5 minute pizza timer” to a voice satellite and it rings there. Ask how much time is left, pause, resume, add or take off time, or cancel one or all. What a satellite is told to do now shows in history as “by voice, on Kitchen”.',
  },
  {
    id: 'voice-satellites', date: '2026-11-30', where: '/settings/voice', crumb: ['Settings', 'Voice'],
    title: 'Voice satellites',
    body: 'Add a voice satellite (wyoming-satellite on a Raspberry Pi, say) in Settings › Voice, as you would a speech service. Runewatt keeps it connected, hears what’s said after its wake word, and answers through its speaker. Each has a Mute switch, a choice of pipeline, and a room, which is where “turn on the lights” means.',
  },
  {
    id: 'voice-speak', date: '2026-11-30', where: '/settings/voice', crumb: ['Settings', 'Voice'],
    title: 'Spoken answers',
    body: 'Quick actions can say their answers out loud, through the preferred pipeline’s text-to-speech. Turn on Speak answers in Settings › Voice, on each device you want it on.',
  },
  {
    id: 'voice-pipelines', date: '2026-11-30', where: '/settings/voice', crumb: ['Settings', 'Voice'],
    title: 'Voice pipelines',
    body: 'Settings › Voice now has pipelines: which speech-to-text service hears you, and which text-to-speech service and voice answer. One per language, say, and one preferred. HA’s apps read them too.',
  },
  {
    id: 'voice-services', date: '2026-11-30', where: '/settings/voice', crumb: ['Settings', 'Voice'],
    title: 'Speech services',
    body: 'Settings › Voice adds the Wyoming services Runewatt will hear and speak through (faster-whisper, Piper, openWakeWord), by address or found on your network, shows what each offers, and tries them: it says a sentence and hears it back. Talking to the home comes in the next releases.',
  },
  {
    id: 'conversation-trigger', date: '2026-11-30', where: '/automations', crumb: ['Automations'],
    title: 'Automations that answer a sentence',
    body: 'A new trigger, A sentence is said, starts an automation when you say “good night” (or type it in quick actions), and Answer the sentence says what the home answers.',
  },
  {
    id: 'voice-confirm', date: '2026-11-30', where: '/', crumb: ['Quick actions'],
    title: 'Voice asks before the risky things',
    body: 'Unlocking a door, disarming an alarm, opening a garage door or gate, or changing more than 20 things at once now asks “are you sure?” first; choose Yes on the answer to go ahead. Voice can also lock, unlock, arm and disarm, though not anything that needs a code.',
  },
  {
    id: 'voice-agent', date: '2026-11-30', where: '/', crumb: ['Quick actions'],
    title: 'Tell the home what to do',
    body: 'Type a sentence in quick actions (Ctrl+K, or the search button), like “turn off the kitchen lights” or “is the back door open?”, and choose Say. An entity’s settings choose whether voice can use it and give it other names. Speech comes in later releases.',
  },
  {
    id: 'plugin-workers', date: '2026-11-30', where: '/plugins', crumb: ['Plugins'],
    title: 'A plugin process per trust tier',
    body: 'With Separate plugin process on, verified and signed plugins, community plugins and sideloaded plugins each run in a process of their own, so a plugin that breaks out of its sandbox can’t reach more trusted ones. Experimental async plugins run there too now.',
  },
  {
    id: 'code-cards', date: '2026-11-30', where: '/settings/code-cards', crumb: ['Settings', 'Code cards'],
    title: 'Code cards, a preview',
    body: 'Write a dashboard card in JavaScript and try it as you go. It runs sandboxed and sees only the entities and services it lists, which you approve. Turn them on in Settings › Server › Code cards.',
  },
  {
    id: 'first-run-token', date: '2026-11-30', where: '/settings/accounts', crumb: ['Settings', 'Accounts'],
    title: 'Put away the first-run token',
    body: 'The access token printed on first start never expires. Once you sign in with a password or passkey, Settings › Accounts offers to revoke it, and its initial_token file goes with it.',
  },
  {
    id: 'plugin-process', date: '2026-11-30', where: '/settings/plugins', crumb: ['Settings', 'Plugins'],
    title: 'A separate plugin process',
    body: 'On Linux, turn on Separate plugin process to run plugins in a process of their own. It can’t open files, reach the network or start programs, and has a memory cap where Runewatt’s cgroup is delegated to it. The Plugins page shows how it’s doing. Experimental for now.',
  },
  {
    id: 'map-card', date: '2026-11-30', where: '/settings/accounts', crumb: ['Settings', 'Accounts'],
    title: 'A map card',
    body: 'Add a Map card to a dashboard to see where everyone is, around your zones. It’s drawn without map tiles, so no map service learns where anyone is.',
  },
  {
    id: 'nfc-tags', date: '2026-11-30', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'NFC tags',
    body: 'Write a tag from This device with Chrome on Android, stick it by the door, and holding a phone to it runs the automations it triggers, even with the app closed.',
  },
  {
    id: 'tag-trigger', date: '2026-11-30', where: '/automations', crumb: ['Automations'],
    title: 'A trigger for NFC tags',
    body: 'Automations can start when an NFC tag is scanned: pick “An NFC tag is scanned” as the trigger. Tags scanned with Home Assistant’s phone apps work too.',
  },
  {
    id: 'share-target', date: '2026-11-30', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Share to your home',
    body: 'Installed, Runewatt is in other apps’ share menus. Share a page or some text to it, and automations listening for mobile_app.share get it, as from Home Assistant’s phone apps.',
  },
  {
    id: 'last-state', date: '2026-11-29', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Opens away from home',
    body: 'When Runewatt can’t reach your server, it opens on what your home last showed, says when that was, and catches up by itself once the server is back. Dashboards you opened before show too.',
  },
  {
    id: 'app-badge', date: '2026-11-29', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'A count on the app’s icon',
    body: 'Installed, Runewatt’s icon shows how many notifications came while it was closed. An automation can set its own number with data.push.badge.',
  },
  {
    id: 'notification-buttons', date: '2026-11-29', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Buttons on notifications',
    body: 'Notifications from notify.runewatt can have up to two buttons. Tapping one fires mobile_app_notification_action, so an automation can close the garage without opening the app.',
  },
  {
    id: 'wall-tablet', date: '2026-11-29', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Wall tablets stay on',
    body: 'A tablet on the wall can keep its screen on while Runewatt is open, and fill the screen. Installed, the app also has shortcuts to Energy, Automations and Entities on its icon.',
  },
  {
    id: 'plugin-settings', date: '2026-11-29', where: '/plugins', crumb: ['Plugins'],
    title: 'Fuller plugin settings',
    body: "A plugin's settings take lists one per line, such as the addresses of its devices, and passwords stay hidden: a saved one is kept until you type a new one.",
  },
  {
    id: 'zigbee-ui', date: '2026-11-29', where: '/settings/radios', crumb: ['Settings', 'Radios'],
    title: "Zigbee2MQTT's own page",
    body: "Open Zigbee2MQTT from the Radios page for each device's settings and firmware updates, groups, bindings and a map of the network. It opens through Runewatt, with nothing else to set up.",
  },
  {
    id: 'zwave-qr', date: '2026-11-29', where: '/settings/radios', crumb: ['Settings', 'Radios'],
    title: 'Z-Wave devices by QR code',
    body: "Add by QR code on the Radios page takes the code on a device or its box. A secure device is added with no PIN to type, and a SmartStart one joins by itself once it's powered.",
  },
  {
    id: 'github-updates', date: '2026-11-29', where: '/plugins', crumb: ['Plugins'],
    title: 'Updates for plugins from GitHub',
    body: "A plugin you installed from a GitHub repository says when the repository has a newer release. Update to it in one press, after seeing what it was built by and what changes.",
  },
  {
    id: 'zwave-ui', date: '2026-11-29', where: '/settings/radios', crumb: ['Settings', 'Radios'],
    title: "Z-Wave JS UI's own page",
    body: "Open Z-Wave JS UI from the Radios page for each device's settings, firmware updates and the network's health. It opens through Runewatt, with nothing else to set up.",
  },
  {
    id: 'zwave', date: '2026-11-29', where: '/settings/radios', crumb: ['Settings', 'Radios'],
    title: 'Z-Wave without another container',
    body: 'With a Z-Wave stick plugged in, press Set up Z-Wave: Runewatt downloads Z-Wave JS UI, makes its security keys and keeps it running. Add and remove devices from the same page, PIN for secure ones included; they show up through the MQTT plugin.',
  },
  {
    id: 'github-private', date: '2026-11-29', where: '/plugins', crumb: ['Plugins', 'Browse'],
    title: 'Plugins from private GitHub repositories',
    body: 'Keep your own plugins in a private repository: sign in to GitHub with a read-only token under Install from GitHub, and Runewatt can install their releases too.',
  },
  {
    id: 'from-github', date: '2026-11-29', where: '/plugins', crumb: ['Plugins', 'Browse'],
    title: 'Install plugins from GitHub',
    body: 'Paste a GitHub repository under Plugins › Browse and Runewatt installs its latest release, checking it was built in that repository. Handy for a plugin you or your AI wrote for a device nobody supports yet.',
  },
  {
    id: 'zigbee', date: '2026-11-29', where: '/settings/radios', crumb: ['Settings', 'Radios'],
    title: 'Zigbee without another container',
    body: 'With a Zigbee stick plugged in, press Set up Zigbee: Runewatt downloads Zigbee2MQTT, gives it a network of its own and keeps it running on its built-in broker. Pair devices from the same page; they show up through the MQTT plugin.',
  },
  {
    id: 'radios', date: '2026-11-28', where: '/settings/radios', crumb: ['Settings', 'Radios'],
    title: 'Zigbee and Z-Wave sticks',
    body: "See the USB sticks plugged into this machine and whether Runewatt can use them. In Docker, it gives you the lines to add to your compose file, so there's no device path to look up.",
  },
  {
    id: 'mqtt-broker', date: '2026-11-28', where: '/settings/network', crumb: ['Settings', 'Local network'],
    title: 'A built-in MQTT broker',
    body: 'Devices that talk MQTT, such as a SofaBaton X2 hub, ESPHome or Shelly, can connect to Runewatt itself on port 1883 with the user name and password shown here. The MQTT and SofaBaton plugins use it with nothing to fill in.',
  },
  {
    id: 'energy', date: '2026-11-28', where: '/energy', crumb: ['Energy'],
    title: 'Energy',
    body: 'See what came from the grid and your solar panels, what went back, and what the home and each device used, by the hour, day, week, month or year, with gas, water and cost. Works with the meters Home Assistant uses.',
  },
  {
    id: 'offsite-backups', date: '2026-11-28', where: '/settings/backups', crumb: ['Settings', 'Backups'],
    title: 'Off-site backups',
    body: 'Copy each backup to Backblaze B2, Cloudflare R2, another S3-compatible service or a WebDAV folder such as Nextcloud, so the house survives losing this machine.',
  },
  {
    id: 'groups', date: '2026-11-28', where: '/settings/helpers', crumb: ['Settings', 'Helpers'],
    title: 'Groups',
    body: 'Put several lights, switches, fans or sensors together as one: turn all the downstairs lights off at once, or see the warmest room or whether any window is open.',
  },
  {
    id: 'template-sensors', date: '2026-11-28', where: '/settings/helpers', crumb: ['Settings', 'Helpers'],
    title: 'Template sensors',
    body: 'A template sensor works its value out from other entities, like the warmest room or whether any door is open, and keeps it up to date as they change.',
  },
  {
    id: 'schedules', date: '2026-11-28', where: '/settings/helpers', crumb: ['Settings', 'Helpers'],
    title: 'Schedules',
    body: 'A schedule helper is on at the times you set for each day of the week, like heating hours, and off between them. Automations can start when it turns on or off, and Home Assistant’s schedules come over in an import.',
  },
  {
    id: 'ha-import-running', date: '2026-11-28', where: '/settings/homeassistant', crumb: ['Settings', 'Home Assistant'],
    title: 'Bring over a running Home Assistant',
    body: 'Importing a Home Assistant setup can read it from Home Assistant while it runs, with its address and an access token, or the bridge’s. No folder to find, and YAML packages come too.',
  },
  {
    id: 'phone-app-screens', date: '2026-11-28', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Runewatt inside the phone app',
    body: 'Home Assistant’s phone app shows Runewatt’s screens signed in with the app’s own sign-in, so you don’t sign in twice. Signing out there signs the app out.',
  },
  {
    id: 'people', date: '2026-11-28', where: '/settings/accounts', crumb: ['Settings', 'Accounts'],
    title: 'Who’s home',
    body: 'Everyone has a person now, home, in a zone or away going by their phone with Home Assistant’s app or other trackers. zone.home counts who’s home, for automations.',
  },
  {
    id: 'phone-notifications', date: '2026-11-28', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Notifications to your phone',
    body: 'Each phone with Home Assistant’s app gets a notify action, so automations can send it notifications. Try one with Send a test under Phone apps.',
  },
  {
    id: 'phone-apps', date: '2026-11-28', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Home Assistant’s phone apps',
    body: 'Sign in to Home Assistant’s iPhone or Android app with your Runewatt username and password. Your phone’s battery, steps and where it is become sensors and a tracker for automations.',
  },
  {
    id: 'temperature-units', date: '2026-11-28', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'Temperatures in °F or °C',
    body: 'Choose Metric (°C, km) or US units (°F, mi). Sensors, thermostats and the weather show in the unit you pick, whatever the device reports in. Setting a thermostat works in your units too.',
  },
  {
    id: 'themes-art', date: '2026-11-28', where: '/settings', crumb: ['Settings', 'Appearance'],
    title: 'Glass, neon and 1998',
    body: 'Seven new themes: frosted glass in light and dark, a tiled homepage with silver bevels, a green-screen terminal, a synthwave sunset, a blueprint and a brutalist one.',
  },
  {
    id: 'restore', date: '2026-11-28', where: '/settings/backups', crumb: ['Settings', 'Backups'],
    title: 'Restore a backup from here',
    body: 'Press Restore next to a backup and type its key: Runewatt restarts as the house in it. Upload a backup to move to a new machine.',
  },
  {
    id: 'passkey-autofill', date: '2026-11-28', where: '/settings/accounts', crumb: ['Settings', 'Accounts'],
    title: 'Passkeys from the username field',
    body: 'On the sign-in page, tap Username and choose your passkey from the browser’s list. Passkeys need an https address: the guide linked here covers Tailscale, Cloudflare Tunnel and Pangolin.',
  },
  {
    id: 'notifications', date: '2026-11-28', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Notifications on your phone',
    body: 'Turn notifications on for this device, then send them from automations and scripts with the notify.runewatt action. On an iPhone or iPad, install Runewatt first.',
  },
  {
    id: 'app', date: '2026-11-28', where: '/settings/device', crumb: ['Settings', 'This device'],
    title: 'Install Runewatt as an app',
    body: 'Put Runewatt on your home screen or app list, in a window of its own, with no app store. It opens at once and updates itself. Needs an https address, such as your Tailscale one.',
  },
  {
    id: 'trusted-proxies', date: '2026-11-28', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'HTTPS with Tailscale',
    body: "Run tailscale serve for an https address on your tailnet, then list it under Trusted proxies so bans and the activity log see each person's own address. The Tailscale guide in the docs walks through it.",
  },
  {
    id: 'passkeys', date: '2026-11-28', where: '/settings/accounts', crumb: ['Settings', 'Accounts'],
    title: 'Sign in with a passkey',
    body: "Add a passkey in Settings › Accounts, then sign in with your phone or laptop's fingerprint, face or PIN instead of a password. Passkeys need Runewatt's https address, such as its Tailscale one.",
  },
  {
    id: 'accounts', date: '2026-11-28', where: '/settings/accounts', crumb: ['Settings', 'Accounts'],
    title: 'Accounts for everyone at home',
    body: 'Give yourself a username and password, then add the people you live with: admins set the home up, members use it. Change passwords, turn accounts off, or remove them.',
  },
  {
    id: 'paste-coordinates', date: '2026-11-28', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'Paste where your home is',
    body: 'Coordinates is one field now. Paste the numbers Google Maps copies when you right-click your home, a map link, or degrees, minutes and seconds.',
  },
  {
    id: 'other-addresses', date: '2026-11-28', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'More than one address',
    body: "Reach Runewatt at a LAN name, an IP and a tailnet name? List them under Other addresses, and pages on any of them may use the home's API.",
  },
  {
    id: 'ha-import', date: '2026-11-28', where: '/settings/homeassistant', crumb: ['Settings', 'Home Assistant'],
    title: 'Bring your Home Assistant setup over',
    body: "Choose Home Assistant's config folder and see what would come: areas, devices, entities, helpers, automations, scripts and scenes. Then bring it over, without restarting.",
  },
  {
    id: 'home-location', date: '2026-11-28', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'Where your home is, and the sun',
    body: "Fill in the home's location and time zone from this device, and see the next sunrise and sunset. sun.sun works as it does in Home Assistant, worked out on your server.",
  },
  {
    id: 'risk-ratings', date: '2026-11-28', where: '/plugins', crumb: ['Plugins'],
    title: 'Risk ratings that match what a plugin can see',
    body: 'Following state changes is low risk now, because a plugin only hears about what it may read. Listening to every event still gets a closer look.',
  },
  {
    id: 'scenes', date: '2026-11-28', where: '/scenes', crumb: ['Scenes'],
    title: 'Scenes',
    body: 'Save how a room should look and bring it back in one go. Start from how things are now, then adjust. Automations and scripts can use them too.',
  },
  {
    id: 'scripts', date: '2026-11-28', where: '/scripts', crumb: ['Scripts'],
    title: 'Scripts',
    body: 'A sequence of actions to run by hand or from an automation, with fields for what changes each time. Edit it with the same steps as automations.',
  },
  {
    id: 'timers', date: '2026-11-28', where: '/settings/helpers', crumb: ['Settings', 'Helpers'],
    title: 'Timers and dates',
    body: 'Timer helpers count down by themselves and tell automations when they finish. Date and time helpers hold a date, a time or both.',
  },
]

/** First steps use the same flags, tray, dismissal and account storage as release notes. */
export const INTRO: NewThing[] = [
  {
    id: 'intro-account', kind: 'intro', date: '2026-12-02', where: '/settings/accounts', crumb: ['Settings', 'Accounts'],
    title: 'Make it easy to get back in',
    body: 'Check your username and password, add a passkey if you like, and invite the people at home. Put away the first-run token once you have checked that you can sign in.',
  },
  {
    id: 'intro-home', kind: 'intro', date: '2026-12-02', where: '/settings/home', crumb: ['Settings', 'Home'],
    title: 'Tell Runewatt about your home',
    body: 'Set your home’s name, location, time zone and units so times, weather and sun-based automations make sense where you live.',
  },
  {
    id: 'intro-devices', kind: 'intro', date: '2026-12-02', where: '/plugins', crumb: ['Plugins'],
    title: 'Connect your first devices',
    body: 'Install an integration for something in your home, then follow its setup. Already use Home Assistant? Settings › Home Assistant can bring your existing setup over.',
  },
  {
    id: 'intro-rooms', kind: 'intro', date: '2026-12-02', where: '/settings/areas', crumb: ['Settings', 'Areas'],
    title: 'Give your devices a room',
    body: 'Create areas such as Kitchen or Living room and assign your devices. Rooms keep the home organized as you add more.',
  },
  {
    id: 'intro-backups', kind: 'intro', date: '2026-12-02', where: '/settings/backups', crumb: ['Settings', 'Backups'],
    title: 'Keep a way back',
    body: 'Make your first backup and keep its recovery key somewhere safe outside this server. Set up automatic backups as your home grows.',
  },
]

/** How long after its release a thing counts as new, and how long the tray keeps what's been seen. */
export const NEW_FOR_DAYS = 14
export const HIGHLIGHT_LIMIT = 3
const SEEN_FOR_DAYS = 30
const DAY = 24 * 60 * 60 * 1000

interface NewsRecord {
  /** Each new thing seen, with when (ISO). */
  seen: Record<string, string>
  /** Asked not to have new things pointed out. */
  off: boolean
  /** Features already present on this account's first visit. Missing on legacy records. */
  baseline?: string[]
}

const KEY = 'runewatt.news'

function stored(): NewsRecord {
  const r = loadJSON<Partial<NewsRecord> | null>(KEY, null)
  return normalize(r)
}

function normalize(r: Partial<NewsRecord> | null): NewsRecord {
  if (!r || typeof r !== 'object') return { seen: {}, off: false, baseline: NEWS.map((n) => n.id) }
  return {
    seen: r.seen && typeof r.seen === 'object' ? { ...r.seen } : {}, off: !!r.off,
    baseline: Array.isArray(r.baseline) ? r.baseline.filter((id) => typeof id === 'string') : undefined,
  }
}

export const news = reactive<NewsRecord>(stored())
/** The tray is open. */
export const newsTray = ref(false)

/** Only what's still on the list is worth keeping. */
function record(): NewsRecord {
  const ids = new Set([...NEWS, ...INTRO].map((n) => n.id))
  return { seen: Object.fromEntries(Object.entries(news.seen).filter(([id]) => ids.has(id))), off: news.off, baseline: news.baseline }
}

/** The account's copy on the server has been read, so changes go there too. */
let synced = false
const loaded = ref(false)
let generation = 0

function save() {
  const r = record()
  if (useHass().mode === 'demo') saveJSON(KEY, r)
  if (synced) void push(r)
}

async function push(r: NewsRecord) {
  try {
    await useHass().conn?.sendMessagePromise({ type: 'frontend/set_user_data', key: KEY, value: r })
  } catch {
    // Keep the current view; a later change will retry saving the whole record.
  }
}

/** Read the account's copy: what's been seen anywhere counts here, and the switch follows the account. */
async function pull(epoch: number) {
  const c = useHass().conn
  if (!c) return
  let v: Partial<NewsRecord> | null = null
  try {
    v = (await c.sendMessagePromise<{ value: Partial<NewsRecord> | null }>({ type: 'frontend/get_user_data', key: KEY }))?.value ?? null
  } catch {
    // No account storage: use a fresh baseline rather than borrowing another account's history.
    if (epoch === generation) {
      Object.assign(news, normalize(null))
      loaded.value = true
    }
    return
  }
  if (epoch !== generation || c !== useHass().conn) return
  // Live accounts are authoritative. A shared browser's previous account or demo must not
  // hide this person's first steps, or make all the current features look new to them.
  const finishingSetup = useAccounts().me?.setupRequired === true && !v?.baseline
  Object.assign(news, finishingSetup ? normalize({ ...v, baseline: NEWS.map((n) => n.id) }) : normalize(v))
  synced = true
  loaded.value = true
  if (!v || finishingSetup) {
    void push(record())
    newsTray.value = true
  }
}

/** Where a dashboard is shown: only introductory notes are pointed out there. */
const DASHBOARD = /^\/(d\/[^/]+|share(\/.*)?)?\/?$/
const onDashboard = ref(false)
/** Bumped when an app shell starts, so what's new is worked out from that app's stores, not an earlier one's. */
const shell = ref(0)

const now = ref(Date.now())
setInterval(() => (now.value = Date.now()), 60 * 60 * 1000)

/**
 * Starts pointing out what's new, from the app's shell. Only admins see it (whether this token may change the server's
 * settings tells), so it asks once signed in, and then reads what the account has seen.
 */
export function watchNews() {
  const hass = useHass()
  const settings = useServerSettings()
  const accounts = useAccounts()
  const route = useRoute()
  shell.value++
  watch(
    () => route.path,
    (p) => (onDashboard.value = DASHBOARD.test(p)),
    { immediate: true },
  )
  watch(
    () => hass.ready && hass.mode !== 'share',
    (signedIn) => {
      synced = false
      if (signedIn && settings.supported === null) void settings.refresh()
    },
    { immediate: true },
  )
  watch(
    () => [hass.ready, hass.mode, hass.conn, settings.supported, accounts.me?.setupRequired] as const,
    (_current, previous) => {
      const epoch = ++generation
      synced = false
      loaded.value = false
      if (!hass.ready || previous?.[1] !== hass.mode || previous?.[2] !== hass.conn) newsTray.value = false
      if (!hass.ready || settings.supported !== true) return
      if (hass.mode === 'live') void pull(epoch)
      else if (hass.mode === 'demo') {
        Object.assign(news, stored())
        loaded.value = true
        save()
      }
    },
    { immediate: true },
  )
}

/** The new things to point out to whoever is signed in, here. */
function forMe() {
  void shell.value
  const hass = useHass()
  if (!hass.ready || hass.mode === 'share' || !loaded.value) return []
  if (useServerSettings().supported !== true) return []
  const intro = news.baseline ? INTRO : []
  // First steps must be reachable on the initial dashboard too. Release flags stay off it.
  if (onDashboard.value) return intro
  // Cap before filtering seen records: dismissing a highlight must not reveal a backlog.
  return [...intro, ...NEWS.filter((n) => now.value - Date.parse(n.date) < NEW_FOR_DAYS * DAY)
    .slice(0, HIGHLIGHT_LIMIT).filter(n => !news.baseline?.includes(n.id))]
}

/** New things still to see, newest first. */
export const unseen = computed(() => forMe().filter((n) => !news.seen[n.id]))
/** Keep history reachable after every highlight has been dismissed, without a count badge. */
export const newsAvailable = computed(() => useHass().ready && useHass().mode !== 'share' && loaded.value
  && useServerSettings().supported === true && !onDashboard.value)
export const newsHistory = computed(() => NEWS.filter(n => !forMe().some(current => current.id === n.id)))
export const hasIntro = computed(() => unseen.value.some((n) => n.kind === 'intro'))
export const notesTitle = computed(() => t(hasIntro.value ? 'nt.first_steps' : 'nav.whats_new'))
export const notesCount = computed(() => hasIntro.value ? t('nt.steps_count', { count: unseen.value.length }) : t('nav.new_count', { count: unseen.value.length }))
/** New things seen lately, most recently seen first. */
export const seenLately = computed(() =>
  forMe()
    .filter((n) => news.seen[n.id] && now.value - Date.parse(news.seen[n.id]!) < SEEN_FOR_DAYS * DAY)
    .sort((a, b) => news.seen[b.id]!.localeCompare(news.seen[a.id]!)),
)
const unseenIds = computed(() => new Set(unseen.value.map((n) => n.id)))

/** Whether to point out this new thing. */
export function isNew(id: string): boolean {
  return !news.off && unseenIds.value.has(id)
}
/** The new thing with this id. */
export function newThing(id: string): NewThing | undefined {
  return [...INTRO, ...NEWS].find((n) => n.id === id)
}
/** The new things still to see on this page or under it (`/settings` covers every settings page). */
export function newUnder(path: string): string[] {
  const p = path.replace(/\/$/, '')
  return unseen.value.filter((n) => {
    const path = n.where.split(/[?#]/)[0]!
    return path === p || (p !== '' && path.startsWith(`${p}/`))
  }).map((n) => n.id)
}

/** The new things still to see on exactly this page. */
export function newOn(path: string): string[] {
  const p = path.replace(/\/$/, '')
  return unseen.value.filter((n) => n.where.split(/[?#]/)[0] === p).map((n) => n.id)
}

export function markSeen(id: string) {
  if (!loaded.value || !newThing(id) || news.seen[id]) return
  news.seen = { ...news.seen, [id]: new Date().toISOString() }
  save()
}
/** Mark everything new as seen; answers with what was, for Undo. */
export function markAllSeen(): string[] {
  const ids = unseen.value.map((n) => n.id)
  if (!ids.length) return ids
  const when = new Date().toISOString()
  news.seen = { ...news.seen, ...Object.fromEntries(ids.map((id) => [id, when])) }
  save()
  return ids
}
/** Mark everything new as seen, with Undo on the note that says so. */
export function markAllSeenWithUndo() {
  const ids = markAllSeen()
  if (ids.length) {
    useToasts().push(t(ids.some((id) => newThing(id)?.kind === 'intro') ? 'nt.steps_marked' : 'nt.marked', { count: ids.length }), 'info', {
      label: t('nt.undo'),
      run: () => unsee(ids),
    })
  }
}
/** Point these out again (Undo). */
export function unsee(ids: string[]) {
  const seen = { ...news.seen }
  for (const id of ids) delete seen[id]
  news.seen = seen
  save()
}
export function setPointingOut(on: boolean) {
  news.off = !on
  save()
}

// Another tab marked something seen: follow it.
if (typeof window !== 'undefined') {
  window.addEventListener('storage', (e) => {
    if (e.key !== KEY) return
    if (useHass().mode !== 'demo') return
    const r = stored()
    news.seen = r.seen
    news.off = r.off
    news.baseline = r.baseline
  })
}
