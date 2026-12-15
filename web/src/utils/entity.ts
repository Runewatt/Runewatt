import type { HassEntity } from '@/ha/types'
import type { IconName } from '@/components/icons'
import { common, locale, t, type Key } from '@/i18n'
import { rtf } from '@/utils/time'
import { colorMode, lightHex } from '@/utils/light'

export const domainOf = (entityId: string) => entityId.slice(0, entityId.indexOf('.'))

export function prettyObjectId(entityId: string): string {
  const obj = entityId.slice(entityId.indexOf('.') + 1).replace(/_/g, ' ')
  return obj.charAt(0).toUpperCase() + obj.slice(1)
}

/**
 * A short code for a tile's title tag, like a panel label: the domain's first letter and two
 * digits that stay the same for the entity ("light.ceiling" → "L-05"). Decoration only.
 */
export function tileCode(entityId: string): string {
  const dot = entityId.indexOf('.')
  const domain = dot > 0 ? entityId.slice(0, dot) : 'x'
  let h = 0
  for (const c of entityId.slice(dot + 1)) h = (h * 31 + c.charCodeAt(0)) >>> 0
  return `${domain[0]!.toUpperCase()}-${String(h % 100).padStart(2, '0')}`
}

/**
 * The name to show. Shown under its area, the area's name is left off the front ("Kitchen
 * Lamp" is "Lamp"), unless what's left is only a number: "Kitchen 1" stays whole. A word said
 * twice at the start, from a device and entity both named after the place ("Pool Pool
 * Heater"), is said once.
 */
export function entityName(e: HassEntity, areaName?: string): string {
  let raw = typeof e.attributes.friendly_name === 'string' && e.attributes.friendly_name ? e.attributes.friendly_name : prettyObjectId(e.entity_id)
  const twice = /^(\S+) (\S+)(?= )/.exec(raw)
  if (twice && twice[1]!.toLowerCase() === twice[2]!.toLowerCase()) raw = raw.slice(twice[1]!.length + 1)
  if (areaName && raw.toLowerCase().startsWith(areaName.toLowerCase() + ' ') && raw.length > areaName.length + 1) {
    const rest = raw.slice(areaName.length + 1)
    if (/^[\d\s#.-]+$/.test(rest)) return raw
    return rest.charAt(0).toUpperCase() + rest.slice(1)
  }
  return raw
}

export const UNAVAILABLE = new Set(['unavailable', 'unknown'])

export function isActive(e: HassEntity): boolean {
  const d = domainOf(e.entity_id)
  switch (d) {
    case 'light':
    case 'switch':
    case 'fan':
    case 'input_boolean':
    case 'binary_sensor':
    case 'update':
      return e.state === 'on'
    case 'cover':
      return e.state === 'open' || e.state === 'opening' || e.state === 'closing'
    case 'lock':
      return e.state === 'unlocked' || e.state === 'unlocking'
    case 'lawn_mower':
      return e.state === 'mowing' || e.state === 'returning'
    case 'media_player':
      return e.state === 'playing'
    case 'climate':
      return e.state !== 'off'
    case 'alarm_control_panel':
      return e.state.startsWith('armed') || e.state === 'triggered'
    default:
      return false
  }
}

export const TOGGLEABLE = new Set(['light', 'switch', 'fan', 'input_boolean'])

// What a binary sensor's off and on read as, by device class: phrases of the plugin common
// dictionary, so they're translated (docs/localization.md).
const BINARY_LABELS: Record<string, [string, string]> = {
  door: ['state.closed', 'state.open'],
  window: ['state.closed', 'state.open'],
  garage_door: ['state.closed', 'state.open'],
  opening: ['state.closed', 'state.open'],
  motion: ['state.clear', 'device_class.motion'],
  occupancy: ['state.clear', 'state.detected'],
  presence: ['state.not_home', 'state.home'],
  moisture: ['state.dry_state', 'state.wet'],
  smoke: ['state.clear', 'device_class.smoke'],
  lock: ['state.locked', 'state.unlocked'],
  connectivity: ['word.offline', 'word.online'],
  battery: ['state.normal', 'state.low'],
}

/** A state as the common dictionary words it (`locked` → "Locked", in the app's language), or else as it is, capitalized. */
export function stateWord(state: string): string {
  return common(`state.${state}`) ?? cap(state.replace(/_/g, ' '))
}

export function formatNumber(value: number, unit?: string): string {
  const abs = Math.abs(value)
  const digits = unit === 'ppm' || unit === 'W' || unit === '%' ? 0 : abs >= 100 ? 0 : 1
  return value.toLocaleString(locale.value, { maximumFractionDigits: digits, minimumFractionDigits: digits })
}

export function stateLabel(e: HassEntity): string {
  if (e.state === 'unavailable' || e.state === 'unknown') return stateWord(e.state)
  const d = domainOf(e.entity_id)
  const unit = e.attributes.unit_of_measurement as string | undefined
  if (d === 'sensor') {
    const n = Number(e.state)
    if (!Number.isNaN(n) && e.state.trim() !== '') return `${formatNumber(n, unit)}${unit ? (unit === '%' || unit.startsWith('°') ? unit : ` ${unit}`) : ''}`
    return e.state
  }
  if (d === 'binary_sensor') {
    const labels = BINARY_LABELS[String(e.attributes.device_class)] ?? ['state.off', 'state.on']
    return common(e.state === 'on' ? labels[1] : labels[0])!
  }
  if (d === 'update') return t(e.attributes.in_progress === true ? 'device_update.installing' : e.state === 'on' ? 'device_update.available' : e.attributes.skipped_version ? 'device_update.skipped_state' : 'device_update.current')
  if (d === 'light' && e.state === 'on' && typeof e.attributes.brightness === 'number') {
    return `${Math.round((e.attributes.brightness / 255) * 100)}%`
  }
  if (d === 'fan' && e.state === 'on' && typeof e.attributes.percentage === 'number') return `${Math.round(e.attributes.percentage)}%`
  if (d === 'button' || d === 'input_button') {
    return Number.isFinite(Date.parse(e.state)) ? t('state.pressed_when', { when: relativeTime(e.state) }) : t('state.never_pressed')
  }
  if (d === 'cover' && typeof e.attributes.current_position === 'number' && e.state === 'open' && e.attributes.current_position < 100) {
    return t('state.percent_open', { pct: e.attributes.current_position })
  }
  if (d === 'climate') {
    const to = e.attributes.temperature
    if (e.state === 'off' || typeof to !== 'number') return stateWord(e.state)
    return t('state.mode_to', { mode: stateWord(e.state), temp: `${to}°` })
  }
  if (d === 'image' && Number.isFinite(Date.parse(e.state))) return t('image.updated', { when: relativeTime(e.state) })
  if (d === 'infrared' && Number.isFinite(Date.parse(e.state))) return t(e.attributes.device_class === 'receiver' ? 'infrared.received_when' : 'mqtt_actions.sent', { when: relativeTime(e.state) })
  if (d === 'notify' && Number.isFinite(Date.parse(e.state))) return t('mqtt_actions.sent', { when: relativeTime(e.state) })
  if (d === 'scene') return common('entity.scene')!
  if (d === 'weather') return weatherWord(e.state)
  return stateWord(e.state)
}

const WEATHER: Record<string, Key> = {
  sunny: 'wx.sunny', 'clear-night': 'wx.clear_night', partlycloudy: 'wx.partlycloudy', cloudy: 'wx.cloudy', fog: 'wx.fog',
  windy: 'wx.windy', 'windy-variant': 'wx.windy', rainy: 'wx.rainy', pouring: 'wx.pouring', snowy: 'wx.snowy',
  'snowy-rainy': 'wx.snowy_rainy', hail: 'wx.hail', lightning: 'wx.lightning', 'lightning-rainy': 'wx.lightning_rainy', exceptional: 'wx.exceptional',
}
/** A weather condition ("partlycloudy") as a word in the app's language ("Partly cloudy"). */
export const weatherWord = (c: string): string => (WEATHER[c] ? t(WEATHER[c]) : cap(c.replace(/[-_]/g, ' ')))

export const cap = (s: string) => (s ? s.charAt(0).toUpperCase() + s.slice(1) : s)

export function iconFor(e: HassEntity): IconName {
  if (typeof e.attributes.icon === 'string' && /^[a-z][a-z0-9-]*:[a-z][a-z0-9-]*$/.test(e.attributes.icon)) return e.attributes.icon as IconName
  return defaultIconFor(e)
}
/** Icons by device class, where the domain's own icon says too little. */
const BINARY_SENSOR_ICONS: Record<string, IconName> = {
  motion: 'mdi:motion-sensor', occupancy: 'mdi:motion-sensor', presence: 'mdi:home-account',
  door: 'mdi:door', opening: 'mdi:door', garage_door: 'mdi:garage', window: 'mdi:window-closed',
  battery: 'mdi:battery-alert', battery_charging: 'mdi:battery-charging', plug: 'mdi:power-plug', power: 'mdi:flash',
  connectivity: 'mdi:lan-connect', problem: 'mdi:alert-circle-outline', safety: 'mdi:shield-check', tamper: 'mdi:shield-alert',
  smoke: 'mdi:smoke-detector', carbon_monoxide: 'mdi:molecule-co', gas: 'mdi:gas-cylinder', moisture: 'mdi:water-alert',
  heat: 'mdi:fire', cold: 'mdi:snowflake', light: 'mdi:brightness-5', lock: 'mdi:lock', sound: 'mdi:music-note',
  vibration: 'mdi:vibrate', running: 'mdi:play-circle-outline', moving: 'mdi:axis-arrow', update: 'mdi:package-up',
}
const SENSOR_ICONS: Record<string, IconName> = {
  temperature: 'mdi:thermometer', humidity: 'mdi:water-percent', moisture: 'mdi:water-percent',
  power: 'mdi:lightning-bolt', energy: 'mdi:lightning-bolt', apparent_power: 'mdi:lightning-bolt', reactive_power: 'mdi:lightning-bolt',
  voltage: 'mdi:sine-wave', current: 'mdi:current-ac', power_factor: 'mdi:angle-acute', frequency: 'mdi:sine-wave',
  battery: 'mdi:battery', carbon_dioxide: 'mdi:molecule-co2', carbon_monoxide: 'mdi:molecule-co',
  pm25: 'mdi:blur', pm10: 'mdi:blur', pm1: 'mdi:blur', volatile_organic_compounds: 'mdi:air-filter', volatile_organic_compounds_parts: 'mdi:air-filter',
  aqi: 'mdi:air-filter', illuminance: 'mdi:brightness-5', pressure: 'mdi:gauge', atmospheric_pressure: 'mdi:gauge',
  signal_strength: 'mdi:wifi', duration: 'mdi:timer-outline', timestamp: 'mdi:clock-outline', date: 'mdi:calendar',
  monetary: 'mdi:cash', gas: 'mdi:meter-gas', water: 'mdi:water', distance: 'mdi:ruler', speed: 'mdi:speedometer',
  wind_speed: 'mdi:weather-windy', precipitation: 'mdi:weather-rainy', precipitation_intensity: 'mdi:weather-rainy',
  data_size: 'mdi:database', data_rate: 'mdi:transfer', weight: 'mdi:weight', volume: 'mdi:cup-water', sound_pressure: 'mdi:ear-hearing',
  enum: 'mdi:format-list-bulleted',
}
const COVER_ICONS: Record<string, IconName> = {
  garage: 'mdi:garage', gate: 'mdi:gate', door: 'mdi:door', window: 'mdi:window-open', curtain: 'mdi:curtains',
  shade: 'mdi:roller-shade', shutter: 'mdi:window-shutter', awning: 'mdi:awning-outline', damper: 'mdi:valve',
}

function defaultIconFor(e: HassEntity): IconName {
  const d = domainOf(e.entity_id)
  const dc = String(e.attributes.device_class ?? '')
  switch (d) {
    case 'light': return 'mdi:lightbulb'
    case 'switch': return dc === 'outlet' ? 'mdi:power-socket' : 'mdi:power'
    case 'climate': return 'mdi:thermostat'
    case 'media_player': return dc === 'tv' ? 'mdi:television' : dc === 'receiver' ? 'mdi:audio-video' : 'mdi:speaker'
    case 'camera': return 'mdi:camera'
    case 'lock': return e.state === 'unlocked' ? 'mdi:lock-open' : 'mdi:lock'
    case 'notify': return 'mdi:message-text-outline'
    case 'scene': return 'mdi:creation'
    case 'weather': return 'mdi:weather-cloudy'
    case 'fan': return 'mdi:fan'
    case 'alarm_control_panel': return 'mdi:shield-home'
    case 'cover': return COVER_ICONS[dc] ?? 'mdi:blinds'
    case 'binary_sensor': return BINARY_SENSOR_ICONS[dc] ?? 'mdi:checkbox-blank-circle-outline'
    case 'sensor': return SENSOR_ICONS[dc] ?? 'mdi:gauge'
    case 'remote': return 'mdi:remote'
    case 'lawn_mower': return 'mdi:robot-mower'
    case 'device_tracker': return e.attributes.source_type === 'router' ? 'mdi:lan-connect' : 'mdi:cellphone'
    case 'person': return 'mdi:account'
    case 'zone': return 'mdi:map-marker-radius'
    case 'sun': return e.state === 'below_horizon' ? 'mdi:weather-night' : 'mdi:white-balance-sunny'
    case 'script': return 'mdi:script-text'
    case 'automation': return 'mdi:robot'
    case 'select':
    case 'input_select': return 'mdi:format-list-bulleted'
    case 'number':
    case 'input_number': return 'mdi:ray-vertex'
    case 'input_boolean': return 'mdi:toggle-switch'
    case 'input_text':
    case 'text': return 'mdi:form-textbox'
    case 'button':
    case 'input_button': return 'mdi:gesture-tap-button'
    case 'timer': return 'mdi:timer-outline'
    case 'counter': return 'mdi:counter'
    case 'vacuum': return 'mdi:robot-vacuum'
    case 'humidifier': return 'mdi:air-humidifier'
    case 'date': return 'mdi:calendar'
    case 'time': return 'mdi:clock-outline'
    case 'datetime': return 'mdi:calendar-clock'
    case 'water_heater': return 'mdi:water-boiler'
    case 'siren': return 'mdi:bullhorn'
    case 'infrared': return 'mdi:remote'
    case 'update': return 'mdi:package-up'
    case 'event': return 'mdi:bell-ring'
    case 'image': return 'mdi:image'
    case 'calendar': return 'mdi:calendar'
    case 'todo': return 'mdi:clipboard-list'
    case 'valve': return 'mdi:valve'
    default:
      return 'mdi:circle-small'
  }
}

/** The color a light is emitting, as an rgb() string, or null when off. */
export function lightColor(e: HassEntity): string | null {
  if (domainOf(e.entity_id) !== 'light' || e.state !== 'on') return null
  if (e.attributes.color_mode === 'color_temp' || e.attributes.color_mode === 'white') return 'var(--glow)'
  const rgb = e.attributes.rgb_color
  if ((!e.attributes.color_mode || e.attributes.color_mode === 'rgb') && Array.isArray(rgb) && rgb.length === 3) return `rgb(${rgb.join(' ')})`
  if (colorMode(e)) return lightHex(e)
  return 'var(--glow)'
}

export function brightnessPct(e: HassEntity): number {
  if (e.state !== 'on') return 0
  const b = e.attributes.brightness
  return typeof b === 'number' ? Math.round((b / 255) * 100) : 100
}

export function relativeTime(iso: string, now = Date.now()): string {
  const s = Math.round((now - Date.parse(iso)) / 1000)
  if (s < 45) return t('time.just_now')
  const m = Math.round(s / 60)
  if (m < 60) return rtf('short').format(-m, 'minute')
  const h = Math.round(m / 60)
  if (h < 24) return rtf('short').format(-h, 'hour')
  return rtf('short').format(-Math.round(h / 24), 'day')
}
