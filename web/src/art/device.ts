// What the device card shows and offers for a device: the state its drawing shows, a line of
// detail (a battery's charge, what's playing), and the few everyday controls for its kind. Locks,
// doors, covers, cameras and alarms get no buttons here: a tap opens their details, where the
// controls ask before acting.
import type { HassEntity } from '@/ha/types'
import type { Key } from '@/i18n'
import { domainOf, isActive } from '@/utils/entity'
import type { ArtState } from './art'

export interface DeviceAction {
  domain: string
  service: string
  label: Key
  icon?: 'play' | 'pause' | 'prev' | 'next' | 'power'
  /** The control for what the device would do next: drawn filled. */
  primary?: boolean
}

const has = (features: number, bit: number) => (features & bit) === bit

/** A device's battery charge, 0 to 100: its own attribute, or a sibling `sensor.<name>_battery`. */
export function batteryOf(e: HassEntity, all: Record<string, HassEntity | undefined>): number | null {
  const own = Number(e.attributes.battery_level)
  if (e.attributes.battery_level !== undefined && Number.isFinite(own)) return Math.round(own)
  const name = e.entity_id.split('.')[1]
  const s = all[`sensor.${name}_battery`] ?? all[`sensor.${name}_battery_level`]
  const v = s ? Number(s.state) : NaN
  return Number.isFinite(v) ? Math.round(v) : null
}

/** What the drawing shows: lit when the device is busy or on, a level for a battery or cover. */
export function artState(e: HassEntity | undefined, battery: number | null): ArtState {
  if (!e) return {}
  const d = domainOf(e.entity_id)
  const on = d === 'vacuum' ? e.state === 'cleaning' : d === 'lawn_mower' ? e.state === 'mowing' : d === 'media_player' ? e.state === 'playing' || e.state === 'on' : isActive(e)
  const pos = Number(e.attributes.current_position)
  const level = d === 'cover' && Number.isFinite(pos) ? pos / 100 : d === 'cover' ? (e.state === 'open' ? 1 : 0) : battery !== null ? battery / 100 : undefined
  return { on, level }
}

/** The everyday controls for a device, in order, as far as it says it supports them. */
export function deviceActions(e: HassEntity | undefined): DeviceAction[] {
  if (!e || e.state === 'unavailable') return []
  const d = domainOf(e.entity_id)
  const f = Number(e.attributes.supported_features) || 0
  const out: DeviceAction[] = []
  if (d === 'vacuum') {
    const busy = e.state === 'cleaning' || e.state === 'returning'
    if (has(f, 8192)) out.push({ domain: d, service: 'start', label: 'vacuum.start', primary: !busy })
    if (has(f, 4)) out.push({ domain: d, service: 'pause', label: 'dt.pause', primary: e.state === 'cleaning' })
    if (has(f, 16)) out.push({ domain: d, service: 'return_to_base', label: 'devc.dock' })
  } else if (d === 'lawn_mower') {
    if (has(f, 1)) out.push({ domain: d, service: 'start_mowing', label: 'devc.mow', primary: e.state !== 'mowing' })
    if (has(f, 2)) out.push({ domain: d, service: 'pause', label: 'dt.pause', primary: e.state === 'mowing' })
    if (has(f, 4)) out.push({ domain: d, service: 'dock', label: 'devc.dock' })
  } else if (d === 'media_player') {
    if (e.state === 'off') return has(f, 128) ? [{ domain: d, service: 'turn_on', label: 'dt.turn_on', icon: 'power', primary: true }] : []
    const playing = e.state === 'playing'
    if (has(f, 16)) out.push({ domain: d, service: 'media_previous_track', label: 'dt.prev', icon: 'prev' })
    if (has(f, 1) || has(f, 16384)) out.push({ domain: d, service: 'media_play_pause', label: playing ? 'dt.pause' : 'dt.play', icon: playing ? 'pause' : 'play', primary: true })
    if (has(f, 32)) out.push({ domain: d, service: 'media_next_track', label: 'dt.next', icon: 'next' })
  } else if (['light', 'switch', 'fan', 'input_boolean', 'humidifier'].includes(d)) {
    const on = e.state === 'on'
    out.push({ domain: d, service: on ? 'turn_off' : 'turn_on', label: on ? 'dt.turn_off' : 'dt.turn_on', icon: 'power', primary: !on })
  }
  return out
}

/** A line under the state: what's playing, or nothing. */
export function deviceDetail(e: HassEntity | undefined): string {
  if (!e || domainOf(e.entity_id) !== 'media_player') return ''
  const a = e.attributes
  return [a.media_title, a.media_artist ?? a.app_name].filter((x) => typeof x === 'string' && x).join(' · ')
}
