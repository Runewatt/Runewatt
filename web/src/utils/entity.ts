import type { HassEntity } from '@/ha/types'
import type { IconName } from '@/components/icons'

export const domainOf = (entityId: string) => entityId.slice(0, entityId.indexOf('.'))

export function prettyObjectId(entityId: string): string {
  const obj = entityId.slice(entityId.indexOf('.') + 1).replace(/_/g, ' ')
  return obj.charAt(0).toUpperCase() + obj.slice(1)
}

export function entityName(e: HassEntity, areaName?: string): string {
  const raw = typeof e.attributes.friendly_name === 'string' && e.attributes.friendly_name ? e.attributes.friendly_name : prettyObjectId(e.entity_id)
  if (areaName && raw.toLowerCase().startsWith(areaName.toLowerCase() + ' ') && raw.length > areaName.length + 1) {
    const rest = raw.slice(areaName.length + 1)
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
      return e.state === 'on'
    case 'cover':
      return e.state === 'open' || e.state === 'opening' || e.state === 'closing'
    case 'lock':
      return e.state === 'unlocked' || e.state === 'unlocking'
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

const BINARY_LABELS: Record<string, [string, string]> = {
  door: ['Closed', 'Open'],
  window: ['Closed', 'Open'],
  garage_door: ['Closed', 'Open'],
  opening: ['Closed', 'Open'],
  motion: ['Clear', 'Motion'],
  occupancy: ['Clear', 'Occupied'],
  presence: ['Away', 'Home'],
  moisture: ['Dry', 'Wet'],
  smoke: ['Clear', 'Smoke'],
  lock: ['Locked', 'Unlocked'],
  connectivity: ['Offline', 'Online'],
  battery: ['Normal', 'Low'],
}

export function formatNumber(value: number, unit?: string): string {
  const abs = Math.abs(value)
  const digits = unit === 'ppm' || unit === 'W' || unit === '%' ? 0 : abs >= 100 ? 0 : 1
  return value.toLocaleString(undefined, { maximumFractionDigits: digits, minimumFractionDigits: digits })
}

export function stateLabel(e: HassEntity): string {
  if (e.state === 'unavailable') return 'Unavailable'
  if (e.state === 'unknown') return 'Unknown'
  const d = domainOf(e.entity_id)
  const unit = e.attributes.unit_of_measurement as string | undefined
  if (d === 'sensor') {
    const n = Number(e.state)
    if (!Number.isNaN(n) && e.state.trim() !== '') return `${formatNumber(n, unit)}${unit ? (unit === '%' || unit.startsWith('°') ? unit : ` ${unit}`) : ''}`
    return e.state
  }
  if (d === 'binary_sensor') {
    const labels = BINARY_LABELS[String(e.attributes.device_class)] ?? ['Off', 'On']
    return e.state === 'on' ? labels[1] : labels[0]
  }
  if (d === 'light' && e.state === 'on' && typeof e.attributes.brightness === 'number') {
    return `${Math.round((e.attributes.brightness / 255) * 100)}%`
  }
  if (d === 'cover' && typeof e.attributes.current_position === 'number' && e.state === 'open' && e.attributes.current_position < 100) {
    return `${e.attributes.current_position}% open`
  }
  if (d === 'climate') {
    const t = e.attributes.temperature
    return e.state === 'off' ? 'Off' : `${cap(e.state)} to ${typeof t === 'number' ? `${t}°` : ''}`.trim()
  }
  if ((d === 'person' || d === 'device_tracker') && e.state === 'not_home') return 'Away'
  if (d === 'scene') return 'Scene'
  if (d === 'alarm_control_panel') return cap(e.state.replace('armed_', 'armed ').replace(/_/g, ' '))
  if (d === 'weather') return cap(e.state.replace('partlycloudy', 'partly cloudy').replace(/-/g, ' '))
  return cap(e.state.replace(/_/g, ' '))
}

export const cap = (s: string) => (s ? s.charAt(0).toUpperCase() + s.slice(1) : s)

export function iconFor(e: HassEntity): IconName {
  const d = domainOf(e.entity_id)
  const dc = String(e.attributes.device_class ?? '')
  switch (d) {
    case 'light': return 'bulb'
    case 'switch': return dc === 'outlet' ? 'plug' : 'power'
    case 'climate': return 'thermostat'
    case 'media_player': return 'speaker'
    case 'camera': return 'camera'
    case 'lock': return e.state === 'unlocked' ? 'unlock' : 'lock'
    case 'scene': return 'sparkle'
    case 'weather': return 'cloud'
    case 'fan': return 'sparkle'
    case 'alarm_control_panel': return 'shield'
    case 'cover': return dc === 'garage' ? 'garage' : 'blinds'
    case 'binary_sensor':
      if (dc === 'motion' || dc === 'occupancy') return 'motion'
      if (dc === 'window') return 'window'
      return 'door'
    case 'sensor':
      if (dc === 'temperature') return 'thermometer'
      if (dc === 'humidity') return 'droplet'
      if (dc === 'power' || dc === 'energy') return 'bolt'
      if (dc === 'carbon_dioxide') return 'leaf'
      return 'gauge'
    default:
      return 'dot'
  }
}

/** The color a light is emitting, as an rgb() string, or null when off. */
export function lightColor(e: HassEntity): string | null {
  if (domainOf(e.entity_id) !== 'light' || e.state !== 'on') return null
  const rgb = e.attributes.rgb_color
  if (Array.isArray(rgb) && rgb.length === 3) return `rgb(${rgb.join(' ')})`
  return 'var(--glow)'
}

export function brightnessPct(e: HassEntity): number {
  if (e.state !== 'on') return 0
  const b = e.attributes.brightness
  return typeof b === 'number' ? Math.round((b / 255) * 100) : 100
}

export function relativeTime(iso: string, now = Date.now()): string {
  const s = Math.round((now - Date.parse(iso)) / 1000)
  if (s < 45) return 'just now'
  const m = Math.round(s / 60)
  if (m < 60) return `${m} min ago`
  const h = Math.round(m / 60)
  if (h < 24) return `${h} h ago`
  const d = Math.round(h / 24)
  return `${d} d ago`
}
