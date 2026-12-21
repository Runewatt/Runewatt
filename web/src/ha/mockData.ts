import type { AreaRegistryEntry, HassAttributes, HassConfig, HassServices } from './types'
import { publicUrl } from '@/utils/demoSite'
import { sunState } from './sun'
import { demoForecast } from '@/energy/mock'
import { pluginDemoSeeds } from '@/plugin-ui/demo'

export interface Seed {
  entity_id: string
  state: string
  area?: string
  attributes: HassAttributes
}

export const DEMO_CONFIG: HassConfig = {
  location_name: 'Maple House',
  latitude: 45.5,
  longitude: -73.57,
  elevation: 40,
  unit_system: { temperature: '°C', length: 'km', mass: 'kg', volume: 'L', pressure: 'hPa', wind_speed: 'km/h', accumulated_precipitation: 'mm' },
  time_zone: 'America/Toronto',
  version: '2025.11.0',
  runewatt_version: import.meta.env.VITE_RUNEWATT_VERSION,
  components: ['light', 'switch', 'fan', 'sensor', 'binary_sensor', 'climate', 'cover', 'media_player', 'lock', 'alarm_control_panel', 'scene', 'weather', 'runewatt'],
  state: 'RUNNING',
  currency: 'CAD',
  language: 'en',
}

export const DEMO_AREAS: AreaRegistryEntry[] = [
  { area_id: 'living_room', name: 'Living room', icon: 'mdi:sofa' },
  { area_id: 'kitchen', name: 'Kitchen', icon: 'mdi:stove' },
  { area_id: 'bedroom', name: 'Bedroom', icon: 'mdi:bed' },
  { area_id: 'office', name: 'Office', icon: 'mdi:desk' },
  { area_id: 'hallway', name: 'Hallway', icon: 'mdi:door' },
  { area_id: 'outside', name: 'Outside', icon: 'mdi:tree' },
]

/** A plausible week ahead, so weather cards have something to show. */
function dailyForecast() {
  const conds = ['partlycloudy', 'rainy', 'cloudy', 'sunny', 'sunny', 'snowy', 'partlycloudy']
  const hi = [9, 6, 5, 8, 11, 2, 4]
  const day = new Date()
  day.setHours(12, 0, 0, 0)
  return conds.map((condition, i) => ({
    datetime: new Date(day.getTime() + i * 86_400_000).toISOString(),
    condition,
    temperature: hi[i],
    templow: hi[i]! - 6 - (i % 3),
    precipitation_probability: condition === 'rainy' || condition === 'snowy' ? 70 : 10,
  }))
}
function hourlyForecast() {
  const start = new Date()
  start.setMinutes(0, 0, 0)
  return Array.from({ length: 12 }, (_, i) => {
    const t = new Date(start.getTime() + (i + 1) * 3_600_000)
    const h = t.getHours()
    return { datetime: t.toISOString(), condition: h >= 18 || h < 7 ? 'clear-night' : i > 6 ? 'rainy' : 'partlycloudy', temperature: Math.round(8 - Math.abs(14 - h) * 0.5) }
  })
}

const light = (name: string, extra: HassAttributes = {}): HassAttributes => ({
  friendly_name: name,
  supported_color_modes: ['color_temp', 'hs'],
  min_color_temp_kelvin: 2000,
  max_color_temp_kelvin: 6500,
  supported_features: 40,
  ...extra,
})

export const DEMO_SEEDS: Seed[] = [
  ...pluginDemoSeeds,
  // Living room
  { entity_id: 'light.living_room_ceiling', state: 'on', area: 'living_room', attributes: light('Ceiling', { brightness: 204, color_mode: 'color_temp', color_temp_kelvin: 2700, rgb_color: [255, 167, 87] }) },
  { entity_id: 'light.living_room_lamp', state: 'on', area: 'living_room', attributes: light('Reading lamp', { brightness: 140, color_mode: 'hs', hs_color: [18, 62], rgb_color: [255, 142, 97] }) },
  { entity_id: 'climate.living_room', state: 'heat', area: 'living_room', attributes: { friendly_name: 'Thermostat', temperature_unit: '°C', hvac_modes: ['off', 'heat', 'cool', 'auto'], min_temp: 7, max_temp: 30, target_temp_step: 0.5, current_temperature: 20.6, temperature: 21.5, hvac_action: 'heating', supported_features: 385 } },
  { entity_id: 'media_player.living_room_speaker', state: 'playing', area: 'living_room', attributes: { friendly_name: 'Speaker', volume_level: 0.34, is_volume_muted: false, media_content_type: 'music', media_title: 'Slow Burn Sunday', media_artist: 'The Lanterns', media_album_name: 'Porch Light', entity_picture: publicUrl('demo/album-porch-light.jpg'), media_duration: 247, media_position: 61, media_position_updated_at: new Date().toISOString(), shuffle: false, repeat: 'all', supported_features: 447423 } },
  { entity_id: 'media_player.living_room_tv', state: 'playing', area: 'living_room', attributes: { friendly_name: 'TV', device_class: 'tv', app_name: 'Kodi', volume_level: 0.22, is_volume_muted: false, media_content_type: 'episode', media_title: 'The Lighthouse Keeper', media_series_title: 'Tidewater', media_season: '2', media_episode: '5', entity_picture: publicUrl('demo/episode-tidewater.jpg'), media_duration: 2580, media_position: 1460, media_position_updated_at: new Date().toISOString(), shuffle: false, repeat: 'off', source: 'Kodi', source_list: ['Kodi', 'HDMI 1', 'HDMI 2', 'Live TV'], supported_features: 318399 } },
  // The same TV, found by its own plugin and by the remote hub: one device (see mockRegistries).
  { entity_id: 'remote.living_room_tv', state: 'on', area: 'living_room', attributes: { friendly_name: 'TV remote', current_activity: 'Watch TV', activity_list: ['Watch TV', 'Play games', 'Listen to music'] } },
  { entity_id: 'sensor.living_room_temperature', state: '20.6', area: 'living_room', attributes: { friendly_name: 'Temperature', device_class: 'temperature', unit_of_measurement: '°C', state_class: 'measurement' } },
  { entity_id: 'number.living_room_fireplace_flame', state: '40', area: 'living_room', attributes: { friendly_name: 'Fireplace flame', icon: 'mdi:fire', min: 1, max: 100, step: 1, mode: 'slider', unit_of_measurement: '%' } },
  { entity_id: 'sensor.living_room_humidity', state: '46', area: 'living_room', attributes: { friendly_name: 'Humidity', device_class: 'humidity', unit_of_measurement: '%', state_class: 'measurement' } },
  // Kitchen
  { entity_id: 'light.kitchen_pendants', state: 'off', area: 'kitchen', attributes: light('Pendants', { color_mode: null, brightness: null }) },
  { entity_id: 'light.kitchen_counter', state: 'on', area: 'kitchen', attributes: light('Under-cabinet strip', { brightness: 255, color_mode: 'color_temp', color_temp_kelvin: 4000, rgb_color: [255, 209, 163] }) },
  { entity_id: 'switch.coffee_machine', state: 'off', area: 'kitchen', attributes: { friendly_name: 'Coffee machine', device_class: 'outlet' } },
  { entity_id: 'binary_sensor.kitchen_window', state: 'off', area: 'kitchen', attributes: { friendly_name: 'Window', device_class: 'window' } },
  { entity_id: 'select.kitchen_dishwasher_program', state: 'Eco', area: 'kitchen', attributes: { friendly_name: 'Dishwasher program', icon: 'mdi:dishwasher', options: ['Eco', 'Auto', 'Intensive', 'Quick', 'Rinse'] } },
  { entity_id: 'sensor.kitchen_dishwasher_power', state: '3.1', area: 'kitchen', attributes: { friendly_name: 'Dishwasher power', device_class: 'power', unit_of_measurement: 'W', state_class: 'measurement' } },
  // Bedroom
  { entity_id: 'light.bedroom_bedside', state: 'on', area: 'bedroom', attributes: light('Bedside', { brightness: 64, color_mode: 'color_temp', color_temp_kelvin: 2200, rgb_color: [255, 146, 39] }) },
  { entity_id: 'light.bedroom_ceiling', state: 'off', area: 'bedroom', attributes: light('Ceiling', { color_mode: null, brightness: null }) },
  { entity_id: 'cover.bedroom_blinds', state: 'open', area: 'bedroom', attributes: { friendly_name: 'Blinds', device_class: 'blind', current_position: 100, supported_features: 15 } },
  { entity_id: 'fan.bedroom', state: 'off', area: 'bedroom', attributes: { friendly_name: 'Ceiling fan', percentage: 0, percentage_step: 100 / 6, direction: 'forward', supported_features: 53 } },
  { entity_id: 'sensor.bedroom_temperature', state: '19.2', area: 'bedroom', attributes: { friendly_name: 'Temperature', device_class: 'temperature', unit_of_measurement: '°C', state_class: 'measurement' } },
  // Office
  { entity_id: 'light.office_desk', state: 'off', area: 'office', attributes: light('Desk lamp', { color_mode: null, brightness: null }) },
  { entity_id: 'switch.office_monitor', state: 'on', area: 'office', attributes: { friendly_name: 'Monitor power', device_class: 'outlet' } },
  { entity_id: 'fan.office_tower', state: 'on', area: 'office', attributes: { friendly_name: 'Tower fan', percentage: 33, percentage_step: 100 / 3, oscillating: true, preset_modes: ['normal', 'sleep', 'breeze'], preset_mode: 'normal', supported_features: 59 } },
  { entity_id: 'number.office_desk_height', state: '74.5', area: 'office', attributes: { friendly_name: 'Desk height', icon: 'mdi:desk', min: 62, max: 127, step: 0.5, mode: 'box', unit_of_measurement: 'cm' } },
  { entity_id: 'button.office_scan_media', state: new Date(Date.now() - 3 * 3600_000).toISOString(), area: 'office', attributes: { friendly_name: 'Scan media libraries', icon: 'mdi:folder-refresh' } },
  { entity_id: 'sensor.office_co2', state: '640', area: 'office', attributes: { friendly_name: 'CO₂', device_class: 'carbon_dioxide', unit_of_measurement: 'ppm', state_class: 'measurement' } },
  { entity_id: 'sensor.office_temperature', state: '21.9', area: 'office', attributes: { friendly_name: 'Temperature', device_class: 'temperature', unit_of_measurement: '°C', state_class: 'measurement' } },
  // The office printer's inks, as a network printer reports them: each with its color and the level it calls low.
  { entity_id: 'sensor.office_printer_black_ink', state: '81', area: 'office', attributes: { friendly_name: 'Black ink', icon: 'mdi:water', unit_of_measurement: '%', state_class: 'measurement', low: 10, color: '#000000', type: 'ink-cartridge' } },
  { entity_id: 'sensor.office_printer_cyan_ink', state: '79', area: 'office', attributes: { friendly_name: 'Cyan ink', icon: 'mdi:water', unit_of_measurement: '%', state_class: 'measurement', low: 10, color: '#00FFFF', type: 'ink-cartridge' } },
  { entity_id: 'sensor.office_printer_magenta_ink', state: '43', area: 'office', attributes: { friendly_name: 'Magenta ink', icon: 'mdi:water', unit_of_measurement: '%', state_class: 'measurement', low: 10, color: '#FF00FF', type: 'ink-cartridge' } },
  { entity_id: 'sensor.office_printer_yellow_ink', state: '8', area: 'office', attributes: { friendly_name: 'Yellow ink', icon: 'mdi:water', unit_of_measurement: '%', state_class: 'measurement', low: 10, color: '#FFFF00', type: 'ink-cartridge' } },
  // Hallway
  { entity_id: 'light.hallway', state: 'off', area: 'hallway', attributes: light('Hallway', { color_mode: null, brightness: null }) },
  { entity_id: 'camera.front_door', state: 'idle', area: 'hallway', attributes: { friendly_name: 'Front door camera', supported_features: 2, frontend_stream_type: 'web_rtc', brand: 'Demo', entity_picture: publicUrl('demo/camera-front-door.jpg') } },
  { entity_id: 'lock.front_door', state: 'locked', area: 'hallway', attributes: { friendly_name: 'Front door', supported_features: 0 } },
  { entity_id: 'binary_sensor.front_door', state: 'off', area: 'hallway', attributes: { friendly_name: 'Front door', device_class: 'door' } },
  { entity_id: 'binary_sensor.hallway_motion', state: 'off', area: 'hallway', attributes: { friendly_name: 'Motion', device_class: 'motion' } },
  { entity_id: 'alarm_control_panel.home', state: 'disarmed', area: 'hallway', attributes: { friendly_name: 'Home alarm', code_format: 'number', code_arm_required: false, supported_features: 63 } },
  // Outside
  { entity_id: 'weather.home', state: 'partlycloudy', area: 'outside', attributes: { friendly_name: 'Home', temperature: 7.8, temperature_unit: '°C', humidity: 71, wind_speed: 14, wind_speed_unit: 'km/h', supported_features: 3, forecast: dailyForecast(), forecast_hourly: hourlyForecast() } },
  { entity_id: 'sensor.outdoor_temperature', state: '7.8', area: 'outside', attributes: { friendly_name: 'Outdoor temperature', device_class: 'temperature', unit_of_measurement: '°C', state_class: 'measurement' } },
  { entity_id: 'cover.garage_door', state: 'closed', area: 'outside', attributes: { friendly_name: 'Garage door', device_class: 'garage', current_position: 0, supported_features: 11 } },
  { entity_id: 'light.porch', state: 'off', area: 'outside', attributes: light('Porch', { color_mode: null, brightness: null, supported_color_modes: ['brightness'] }) },
  // Batteries, for the batteries page.
  { entity_id: 'sensor.front_door_lock_battery', state: '18', area: 'hallway', attributes: { friendly_name: 'Front door lock battery', device_class: 'battery', unit_of_measurement: '%', state_class: 'measurement' } },
  { entity_id: 'sensor.hallway_motion_battery', state: '71', area: 'hallway', attributes: { friendly_name: 'Motion sensor battery', device_class: 'battery', unit_of_measurement: '%', state_class: 'measurement' } },
  { entity_id: 'sensor.kitchen_leak_battery', state: '92', area: 'kitchen', attributes: { friendly_name: 'Leak sensor battery', device_class: 'battery', unit_of_measurement: '%', state_class: 'measurement' } },
  { entity_id: 'sensor.bedroom_blinds_battery', state: '46', area: 'bedroom', attributes: { friendly_name: 'Blinds battery', device_class: 'battery', unit_of_measurement: '%', state_class: 'measurement' } },
  { entity_id: 'binary_sensor.office_remote_battery', state: 'off', area: 'office', attributes: { friendly_name: 'Remote battery', device_class: 'battery' } },
  { entity_id: 'sensor.garden_soil_battery', state: 'unavailable', area: 'outside', attributes: { friendly_name: 'Soil sensor battery', device_class: 'battery', unit_of_measurement: '%', state_class: 'measurement' } },
  // Whole home
  { entity_id: 'sensor.home_power', state: '642', attributes: { friendly_name: 'Home power draw', device_class: 'power', unit_of_measurement: 'W', state_class: 'measurement' } },
  // Solar, the grid and a home battery, live (the power flow card): the sun covers the home, charges the battery and sends the rest out.
  { entity_id: 'sensor.solar_power', state: '3.1', area: 'outside', attributes: { friendly_name: 'Solar power', device_class: 'power', unit_of_measurement: 'kW', state_class: 'measurement' } },
  { entity_id: 'sensor.grid_power', state: '-1158', attributes: { friendly_name: 'Grid power', device_class: 'power', unit_of_measurement: 'W', state_class: 'measurement' } },
  { entity_id: 'sensor.home_battery_power', state: '-1300', attributes: { friendly_name: 'Home battery power', device_class: 'power', unit_of_measurement: 'W', state_class: 'measurement' } },
  { entity_id: 'sensor.home_battery_level', state: '82', attributes: { friendly_name: 'Home battery', device_class: 'battery', unit_of_measurement: '%', state_class: 'measurement' } },
  // A robot vacuum resting in its dock and a mower put away (the device card).
  { entity_id: 'vacuum.downstairs', state: 'docked', area: 'living_room', attributes: { friendly_name: 'Robot vacuum', battery_level: 100, fan_speed: 'standard', fan_speed_list: ['quiet', 'standard', 'max'], supported_features: 14204 } },
  { entity_id: 'lawn_mower.garden', state: 'docked', area: 'outside', attributes: { friendly_name: 'Mower', supported_features: 7 } },
  { entity_id: 'sensor.garden_battery', state: '64', area: 'outside', attributes: { friendly_name: 'Mower battery', device_class: 'battery', unit_of_measurement: '%', state_class: 'measurement' } },
  // Meters, for the energy page (src/energy/mock.ts makes up their statistics).
  { entity_id: 'sensor.grid_energy_in', state: '4821.6', attributes: { friendly_name: 'Grid energy in', device_class: 'energy', unit_of_measurement: 'kWh', state_class: 'total_increasing' } },
  { entity_id: 'sensor.grid_energy_out', state: '1290.2', attributes: { friendly_name: 'Grid energy out', device_class: 'energy', unit_of_measurement: 'kWh', state_class: 'total_increasing' } },
  { entity_id: 'sensor.solar_energy', state: '3518.9', area: 'outside', attributes: { friendly_name: 'Solar production', device_class: 'energy', unit_of_measurement: 'kWh', state_class: 'total_increasing' } },
  { entity_id: 'sensor.heat_pump_energy', state: '2210.4', area: 'outside', attributes: { friendly_name: 'Heat pump energy', device_class: 'energy', unit_of_measurement: 'kWh', state_class: 'total_increasing' } },
  { entity_id: 'sensor.car_charger_energy', state: '1655.0', area: 'outside', attributes: { friendly_name: 'Car charger energy', device_class: 'energy', unit_of_measurement: 'kWh', state_class: 'total_increasing' } },
  { entity_id: 'sensor.dishwasher_energy', state: '311.7', area: 'kitchen', attributes: { friendly_name: 'Dishwasher energy', device_class: 'energy', unit_of_measurement: 'kWh', state_class: 'total_increasing' } },
  { entity_id: 'sensor.gas_meter', state: '1873.42', attributes: { friendly_name: 'Gas meter', device_class: 'gas', unit_of_measurement: 'm³', state_class: 'total_increasing' } },
  { entity_id: 'sensor.water_meter', state: '412880', attributes: { friendly_name: 'Water meter', device_class: 'water', unit_of_measurement: 'L', state_class: 'total_increasing' } },
  // A solar forecast with today's and tomorrow's hours, as the Forecast.Solar plugin makes it.
  demoForecast(),
  { entity_id: 'select.home_mode', state: 'home', attributes: { friendly_name: 'Home mode', icon: 'mdi:home-switch', options: ['home', 'away', 'night', 'guests', 'vacation'] } },
  // Where the sun really is over the demo house right now.
  { entity_id: 'sun.sun', ...sunState(Date.now(), 45.5, -73.57) },
  { entity_id: 'person.alex', state: 'home', attributes: { friendly_name: 'Alex', icon: 'mdi:account', id: 'p-alex', editable: true, device_trackers: [], user_id: null, latitude: 45.50021, longitude: -73.57034, gps_accuracy: 12 } },
  { entity_id: 'person.sam', state: 'work', attributes: { friendly_name: 'Sam', icon: 'mdi:account', id: 'p-sam', editable: true, device_trackers: [], user_id: null, latitude: 45.5049, longitude: -73.5771, gps_accuracy: 20 } },
  { entity_id: 'person.jo', state: 'not_home', attributes: { friendly_name: 'Jo', icon: 'mdi:account', id: 'p-jo', editable: true, device_trackers: [], user_id: null } },
  { entity_id: 'zone.home', state: '1', attributes: { friendly_name: 'Home', icon: 'mdi:home', latitude: 45.5, longitude: -73.57, radius: 100, passive: false, editable: false, persons: ['person.alex'] } },
  { entity_id: 'zone.work', state: '0', attributes: { friendly_name: 'Work', icon: 'mdi:briefcase', latitude: 45.5048, longitude: -73.5772, radius: 150, passive: false, editable: true, id: 'work', persons: ['person.sam'] } },
  { entity_id: 'device_tracker.pixel_8', state: 'not_home', attributes: { friendly_name: 'Pixel 8', source_type: 'gps', latitude: 45.5023, longitude: -73.5598, gps_accuracy: 25, battery_level: 64 } },
  // Calendars, for the calendar cards (events come from mockCalendar.ts).
  { entity_id: 'calendar.family', state: 'on', attributes: { friendly_name: 'Family', message: 'Homework time', all_day: false } },
  { entity_id: 'calendar.work', state: 'off', attributes: { friendly_name: 'Work' } },
  { entity_id: 'calendar.school', state: 'off', attributes: { friendly_name: 'School' } },
  { entity_id: 'scene.movie_night', state: '2026-11-24T21:14:00+00:00', attributes: { friendly_name: 'Movie night', icon: 'mdi:movie-open' } },
  { entity_id: 'scene.good_night', state: '2026-11-24T04:02:00+00:00', attributes: { friendly_name: 'Good night', icon: 'mdi:weather-night' } },
  { entity_id: 'scene.morning', state: '2026-11-24T12:30:00+00:00', attributes: { friendly_name: 'Morning', icon: 'mdi:weather-sunny' } },
]

const target = { target: { entity: {} } }

export const DEMO_SERVICES: HassServices = {
  homeassistant: {
    toggle: { name: 'Toggle', description: 'Toggle any entity on or off.', fields: {}, ...target },
    turn_on: { name: 'Turn on', description: 'Turn any entity on.', fields: {}, ...target },
    turn_off: { name: 'Turn off', description: 'Turn any entity off.', fields: {}, ...target },
  },
  light: {
    turn_on: { name: 'Turn on', description: 'Turn on one or more lights.', fields: { brightness_pct: { name: 'Brightness', selector: { number: { min: 0, max: 100 } } }, color_temp_kelvin: { name: 'Color temperature' }, hs_color: { name: 'Hue/saturation' } } },
    turn_off: { name: 'Turn off', description: 'Turn off one or more lights.', fields: {} },
    toggle: { name: 'Toggle', description: 'Toggle one or more lights.', fields: {} },
  },
  switch: {
    turn_on: { name: 'Turn on', fields: {} },
    turn_off: { name: 'Turn off', fields: {} },
    toggle: { name: 'Toggle', fields: {} },
  },
  climate: {
    set_temperature: { name: 'Set target temperature', fields: { temperature: { required: true } } },
    set_hvac_mode: { name: 'Set mode', fields: { hvac_mode: { required: true } } },
  },
  cover: {
    open_cover: { name: 'Open', fields: {} },
    close_cover: { name: 'Close', fields: {} },
    stop_cover: { name: 'Stop', fields: {} },
    set_cover_position: { name: 'Set position', fields: { position: { required: true } } },
  },
  media_player: {
    media_play_pause: { name: 'Play/pause', fields: {} },
    media_next_track: { name: 'Next track', fields: {} },
    media_previous_track: { name: 'Previous track', fields: {} },
    volume_set: { name: 'Set volume', fields: { volume_level: { required: true } } },
  },
  lock: { lock: { name: 'Lock', fields: {} }, unlock: { name: 'Unlock', fields: {} } },
  fan: {
    turn_on: { name: 'Turn on', fields: { percentage: {}, preset_mode: {} } },
    turn_off: { name: 'Turn off', fields: {} },
    toggle: { name: 'Toggle', fields: {} },
    set_percentage: { name: 'Set speed', fields: { percentage: { required: true } } },
    set_direction: { name: 'Set direction', fields: { direction: { required: true } } },
    oscillate: { name: 'Oscillate', fields: { oscillating: { required: true } } },
    set_preset_mode: { name: 'Set mode', fields: { preset_mode: { required: true } } },
  },
  number: { set_value: { name: 'Set', fields: { value: { required: true } } } },
  button: { press: { name: 'Press', fields: {} } },
  alarm_control_panel: {
    alarm_arm_home: { name: 'Arm home', fields: { code: {} } },
    alarm_arm_away: { name: 'Arm away', fields: { code: {} } },
    alarm_arm_night: { name: 'Arm night', fields: { code: {} } },
    alarm_arm_vacation: { name: 'Arm vacation', fields: { code: {} } },
    alarm_disarm: { name: 'Disarm', fields: { code: {} } },
  },
  scene: { turn_on: { name: 'Activate', fields: {} } },
  select: { select_option: { name: 'Select option', fields: { option: { required: true } } } },
  // Helpers (made on the Helpers page).
  input_boolean: {
    turn_on: { name: 'Turn on', fields: {}, ...target },
    turn_off: { name: 'Turn off', fields: {}, ...target },
    toggle: { name: 'Toggle', fields: {}, ...target },
  },
  input_button: { press: { name: 'Press', fields: {}, ...target } },
  input_number: {
    set_value: { name: 'Set', fields: { value: { required: true } }, ...target },
    increment: { name: 'Increment', fields: {}, ...target },
    decrement: { name: 'Decrement', fields: {}, ...target },
  },
  input_select: { select_option: { name: 'Select option', fields: { option: { required: true } }, ...target } },
  input_text: { set_value: { name: 'Set', fields: { value: { required: true } }, ...target } },
  input_datetime: { set_datetime: { name: 'Set', fields: { date: {}, time: {}, datetime: {} }, ...target } },
  timer: {
    start: { name: 'Start', fields: { duration: {} }, ...target },
    pause: { name: 'Pause', fields: {}, ...target },
    cancel: { name: 'Cancel', fields: {}, ...target },
    finish: { name: 'Finish', fields: {}, ...target },
  },
  todo: {
    add_item: { name: 'Add item', fields: { item: {} }, ...target },
    update_item: { name: 'Update item', fields: { item: {}, rename: {}, status: {} }, ...target },
    remove_item: { name: 'Remove item', fields: { item: {} }, ...target },
    remove_completed_items: { name: 'Remove completed items', fields: {}, ...target },
    move_item: { name: 'Move item', fields: { item: {}, previous_uid: {} }, ...target },
  },
  counter: {
    increment: { name: 'Increment', fields: {}, ...target },
    decrement: { name: 'Decrement', fields: {}, ...target },
    reset: { name: 'Reset', fields: {}, ...target },
  },
  persistent_notification: {
    create: {
      name: 'Show a notification',
      description: 'Show a notification in the Runewatt app that stays until someone dismisses it.',
      fields: {
        message: { required: true, selector: { text: { multiline: true } }, description: 'What it says, in Markdown' },
        title: { selector: { text: {} }, description: 'Its heading' },
        notification_id: { selector: { text: {} }, description: 'Name it to replace it later, or dismiss it from an automation' },
      },
    },
    dismiss: { name: 'Dismiss a notification', fields: { notification_id: { required: true, selector: { text: {} } } } },
    dismiss_all: { name: 'Dismiss all notifications', fields: {} },
  },
}

/** The notification the demo starts with (persistent_notification). */
export const DEMO_NOTE = {
  notification_id: 'demo_dryer',
  title: 'The dryer is done',
  message: 'Notifications like this one stay until someone taps **Dismiss**. Automations can leave them for you, like this one from the laundry room.',
}

export const PLAYLIST = [
  { title: 'Slow Burn Sunday', artist: 'The Lanterns', album: 'Porch Light', duration: 247, art: publicUrl('demo/album-porch-light.jpg') },
  { title: 'Kettle Song', artist: 'Mira Okafor', album: 'Small Hours', duration: 198, art: publicUrl('demo/album-small-hours.jpg') },
  { title: 'Radiator Hum', artist: 'Tin Roof Choir', album: 'Indoor Weather', duration: 263, art: publicUrl('demo/album-indoor-weather.jpg') },
  { title: 'Lamplighter', artist: 'The Lanterns', album: 'Porch Light', duration: 221, art: publicUrl('demo/album-porch-light.jpg') },
]
