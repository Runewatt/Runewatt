// What a scene's entities mean: the calls that bring each to its state (the same rules as
// crates/runewatt-core/src/reproduce.rs, which the server uses), how to write an entity's state
// now as a scene does, and words for the editor.

import type { SceneDoc, SceneTarget } from './types'
import { t as tr } from '@/i18n'
import { stateWord } from '@/utils/entity'

/** The kinds of entity a scene can set. */
export const SCENE_DOMAINS = [
  'alarm_control_panel', 'climate', 'counter', 'cover', 'fan', 'humidifier', 'input_boolean', 'input_datetime', 'input_number',
  'input_select', 'input_text', 'light', 'lock', 'media_player', 'number', 'remote', 'select', 'siren', 'switch', 'text', 'vacuum',
  'valve', 'water_heater',
]

/** Ids taken by the `scene.*` services. */
export const RESERVED_IDS = ['turn_on', 'apply', 'create', 'delete', 'reload']

export const domainOf = (entityId: string) => entityId.split('.')[0] ?? ''
export const canSet = (entityId: string) => SCENE_DOMAINS.includes(domainOf(entityId))

export function blankScene(): SceneDoc {
  return { name: '', entities: {} }
}

export interface Target {
  state: string | null
  attributes: Record<string, unknown>
}

/** A scene's value for one entity, split into its state and attributes. */
export function parseTarget(v: SceneTarget): Target {
  if (typeof v === 'string') return { state: v, attributes: {} }
  if (typeof v === 'boolean') return { state: v ? 'on' : 'off', attributes: {} }
  if (typeof v === 'number') return { state: String(v), attributes: {} }
  if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('a state is a string, or an object with a state and attributes')
  const { state, ...attributes } = v
  if (state !== undefined && state !== null && typeof state !== 'string' && typeof state !== 'number' && typeof state !== 'boolean') {
    throw new Error('state must be a string')
  }
  const s = state === undefined || state === null ? null : typeof state === 'boolean' ? (state ? 'on' : 'off') : String(state)
  if (s === null && !Object.keys(attributes).length) throw new Error('give a state, or attributes to set')
  return { state: s, attributes }
}

/** Back to how a scene writes it: just the state when there are no attributes. */
export function writeTarget(t: Target): SceneTarget {
  if (!Object.keys(t.attributes).length && t.state !== null) return t.state
  return t.state === null ? { ...t.attributes } : { state: t.state, ...t.attributes }
}

const LIGHT_COLORS: [string, string][] = [
  ['color_temp', 'color_temp_kelvin'],
  ['hs', 'hs_color'],
  ['rgb', 'rgb_color'],
  ['rgbw', 'rgbw_color'],
  ['rgbww', 'rgbww_color'],
  ['xy', 'xy_color'],
]

/** Attributes each kind's services set (and so the ones compared and captured). */
export function settable(domain: string): string[] {
  switch (domain) {
    case 'light': return ['brightness', 'color_temp_kelvin', 'hs_color', 'rgb_color', 'rgbw_color', 'rgbww_color', 'xy_color', 'effect']
    case 'fan': return ['percentage', 'preset_mode', 'oscillating', 'direction']
    case 'humidifier': return ['humidity', 'mode']
    case 'media_player': return ['volume_level', 'is_volume_muted', 'source']
    case 'climate': return ['temperature', 'target_temp_high', 'target_temp_low', 'preset_mode', 'fan_mode', 'humidity', 'swing_mode', 'swing_horizontal_mode']
    case 'cover':
    case 'valve': return ['current_position']
    case 'water_heater': return ['temperature']
    default: return []
  }
}

/** The states a kind can be set to, when there's a short list (for the editor's picker). */
export function stateChoices(domain: string): string[] | null {
  switch (domain) {
    case 'light':
    case 'switch':
    case 'input_boolean':
    case 'siren':
    case 'remote':
    case 'fan':
    case 'humidifier': return ['on', 'off']
    case 'media_player': return ['on', 'off', 'playing', 'paused', 'idle']
    case 'climate': return ['off', 'heat', 'cool', 'heat_cool', 'auto', 'dry', 'fan_only']
    case 'cover':
    case 'valve': return ['open', 'closed']
    case 'lock': return ['locked', 'unlocked', 'open']
    case 'alarm_control_panel': return ['disarmed', 'armed_home', 'armed_away', 'armed_night']
    case 'vacuum': return ['cleaning', 'docked', 'paused', 'idle']
    default: return null
  }
}

export type Call = [service: string, data: Record<string, unknown>]

const present = (v: unknown) => v !== undefined && v !== null
const copy = (a: Record<string, unknown>, keys: string[]) => Object.fromEntries(keys.filter((k) => present(a[k])).map((k) => [k, a[k]]))
function oneOf(state: string, allowed: string[]): string {
  if (!allowed.includes(state)) throw new Error(`the state is one of ${allowed.join(', ')}`)
  return state
}
function num(state: string): number {
  const n = Number(state.trim())
  if (state.trim() === '' || Number.isNaN(n)) throw new Error(`"${state}" isn't a number`)
  return n
}

/** The calls that bring `entityId` to `t`, in order; throws saying why it can't be. */
export function calls(entityId: string, t: Target): Call[] {
  const domain = domainOf(entityId)
  const a = t.attributes
  const state = t.state
  const need = () => {
    if (state === null) throw new Error('give the state')
    return state
  }
  const out: Call[] = []
  switch (domain) {
    case 'light': {
      const s = state ?? 'on'
      if (s === 'off') out.push(['turn_off', {}])
      else if (s === 'on') {
        const data = copy(a, ['brightness', 'effect'])
        const mode = a.color_mode
        const chosen = LIGHT_COLORS.find(([m, attr]) => m === mode && present(a[attr])) ?? LIGHT_COLORS.find(([, attr]) => present(a[attr]))
        if (chosen) data[chosen[1]] = a[chosen[1]]
        else if (typeof a.color_temp === 'number' && a.color_temp > 0) data.color_temp_kelvin = Math.round(1_000_000 / a.color_temp)
        out.push(['turn_on', data])
      } else throw new Error(`a light is on or off, not "${s}"`)
      break
    }
    case 'switch':
    case 'input_boolean':
    case 'siren':
    case 'remote':
      out.push([oneOf(need(), ['on', 'off']) === 'on' ? 'turn_on' : 'turn_off', {}])
      break
    case 'fan':
      if (oneOf(state ?? 'on', ['on', 'off']) === 'off') out.push(['turn_off', {}])
      else {
        out.push(['turn_on', {}])
        if (typeof a.percentage === 'number') out.push(['set_percentage', { percentage: a.percentage }])
        if (typeof a.preset_mode === 'string') out.push(['set_preset_mode', { preset_mode: a.preset_mode }])
        if (typeof a.oscillating === 'boolean') out.push(['oscillate', { oscillating: a.oscillating }])
        if (typeof a.direction === 'string') out.push(['set_direction', { direction: a.direction }])
      }
      break
    case 'humidifier':
      if (oneOf(state ?? 'on', ['on', 'off']) === 'off') out.push(['turn_off', {}])
      else {
        out.push(['turn_on', {}])
        if (typeof a.humidity === 'number') out.push(['set_humidity', { humidity: a.humidity }])
        if (typeof a.mode === 'string') out.push(['set_mode', { mode: a.mode }])
      }
      break
    case 'media_player': {
      const s = oneOf(state ?? 'on', ['off', 'standby', 'on', 'idle', 'playing', 'paused'])
      if (s === 'off' || s === 'standby') out.push(['turn_off', {}])
      else {
        out.push(['turn_on', {}])
        if (typeof a.volume_level === 'number') out.push(['volume_set', { volume_level: a.volume_level }])
        if (typeof a.is_volume_muted === 'boolean') out.push(['volume_mute', { is_volume_muted: a.is_volume_muted }])
        if (typeof a.source === 'string') out.push(['select_source', { source: a.source }])
        if (s === 'playing') out.push(['media_play', {}])
        if (s === 'paused') out.push(['media_pause', {}])
      }
      break
    }
    case 'climate': {
      if (state !== null) out.push(['set_hvac_mode', { hvac_mode: oneOf(state, ['off', 'heat', 'cool', 'heat_cool', 'auto', 'dry', 'fan_only']) }])
      if (state === 'off') return out
      const temps = copy(a, ['target_temp_high', 'target_temp_low'])
      if (Object.keys(temps).length) out.push(['set_temperature', temps])
      else if (typeof a.temperature === 'number') out.push(['set_temperature', { temperature: a.temperature }])
      for (const [attr, svc] of [['preset_mode', 'set_preset_mode'], ['fan_mode', 'set_fan_mode'], ['humidity', 'set_humidity'], ['swing_mode', 'set_swing_mode'], ['swing_horizontal_mode', 'set_swing_horizontal_mode']] as const) {
        if (present(a[attr])) out.push([svc, { [attr]: a[attr] }])
      }
      if (!out.length) throw new Error('give the mode (heat, cool, off, ...) or a temperature')
      break
    }
    case 'cover':
    case 'valve': {
      const s = state === 'opening' ? 'open' : state === 'closing' ? 'closed' : state
      if (s !== null) oneOf(s, ['open', 'closed'])
      const pos = typeof a.current_position === 'number' ? a.current_position : typeof a.position === 'number' ? a.position : null
      const kind = domain === 'cover' ? 'cover' : 'valve'
      if (s === 'closed') out.push([`close_${kind}`, {}])
      else if (pos !== null) out.push([`set_${kind}_position`, { position: pos }])
      else if (s !== null) out.push([`open_${kind}`, {}])
      else throw new Error('give the state: open or closed')
      break
    }
    case 'lock': {
      const s = oneOf(need(), ['locked', 'unlocked', 'open'])
      out.push([s === 'locked' ? 'lock' : s === 'unlocked' ? 'unlock' : 'open', {}])
      break
    }
    case 'input_number':
    case 'number':
      out.push(['set_value', { value: num(need()) }])
      break
    case 'counter': {
      const n = num(need())
      if (!Number.isInteger(n)) throw new Error("a counter's state is a whole number")
      out.push(['set_value', { value: n }])
      break
    }
    case 'input_select':
    case 'select':
      out.push(['select_option', { option: need() }])
      break
    case 'input_text':
    case 'text':
      out.push(['set_value', { value: need() }])
      break
    case 'input_datetime': {
      const s = need()
      out.push(['set_datetime', { [s.includes(' ') || s.includes('T') ? 'datetime' : s.includes(':') ? 'time' : 'date']: s }])
      break
    }
    case 'alarm_control_panel': {
      const s = oneOf(need(), ['disarmed', 'armed_home', 'armed_away', 'armed_night'])
      out.push([s === 'disarmed' ? 'alarm_disarm' : `alarm_arm_${s.replace('armed_', '')}`, {}])
      break
    }
    case 'vacuum': {
      const s = oneOf(need(), ['cleaning', 'docked', 'returning', 'paused', 'idle'])
      out.push([s === 'cleaning' ? 'start' : s === 'docked' || s === 'returning' ? 'return_to_base' : s === 'paused' ? 'pause' : 'stop', {}])
      break
    }
    case 'water_heater':
      if (state !== null) out.push(['set_operation_mode', { operation_mode: state }])
      if (typeof a.temperature === 'number') out.push(['set_temperature', { temperature: a.temperature }])
      if (!out.length) throw new Error('give the operation mode or a temperature')
      break
    default:
      throw new Error(`a scene can't set ${domain} entities`)
  }
  return out
}

function same(a: unknown, b: unknown): boolean {
  if (typeof a === 'number' && typeof b === 'number') return Math.abs(a - b) <= 1e-3 * Math.max(Math.abs(a), Math.abs(b), 1)
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((x, i) => same(x, b[i]))
  return a === b
}

/** Whether an entity already is `t`, so applying it would change nothing. */
export function matches(entityId: string, state: string, attributes: Record<string, unknown>, t: Target): boolean {
  const domain = domainOf(entityId)
  const want = t.state === null && ['light', 'fan', 'humidifier'].includes(domain) ? 'on' : domain === 'media_player' && t.state === 'on' ? null : t.state
  if (want !== null && want !== state) return false
  if (domain === 'media_player' && t.state === 'on' && (state === 'off' || state === 'standby')) return false
  if (want === 'off') return true
  return settable(domain)
    .filter((k) => present(t.attributes[k]))
    .every((k) => {
      const key = k === 'current_position' && !(k in attributes) ? 'position' : k
      return present(attributes[key]) && same(attributes[key], t.attributes[k])
    })
}

/** An entity's state now, written as a scene writes it (a light that's off is just "off"). */
export function capture(entityId: string, state: string, attributes: Record<string, unknown>): Record<string, unknown> {
  const domain = domainOf(entityId)
  const out: Record<string, unknown> = { state }
  if (state !== 'off') {
    Object.assign(out, copy(attributes, settable(domain)))
    if (domain === 'light' && typeof attributes.color_mode === 'string') out.color_mode = attributes.color_mode
  }
  return out
}

/** A short line for what a scene does to an entity: "On, brightness 40%". */
export function describe(entityId: string, v: SceneTarget): string {
  let t: Target
  try {
    t = parseTarget(v)
  } catch (e) {
    return e instanceof Error ? e.message : String(e)
  }
  const domain = domainOf(entityId)
  const a = t.attributes
  const parts: string[] = []
  const s = t.state ?? (['light', 'fan', 'humidifier'].includes(domain) ? 'on' : null)
  if (s !== null) parts.push(stateWord(s))
  if (s !== 'off') {
    if (typeof a.brightness === 'number') parts.push(tr('se.d_brightness', { pct: Math.round((a.brightness / 255) * 100) }))
    if (typeof a.color_temp_kelvin === 'number' && (a.color_mode === undefined || a.color_mode === 'color_temp')) parts.push(`${a.color_temp_kelvin} K`)
    else if (a.color_mode && a.color_mode !== 'color_temp' && a.color_mode !== 'brightness' && a.color_mode !== 'onoff') parts.push(tr('se.d_color'))
    if (typeof a.current_position === 'number') parts.push(tr('se.d_open', { pct: a.current_position }))
    if (typeof a.temperature === 'number') parts.push(`${a.temperature}°`)
    if (typeof a.percentage === 'number') parts.push(`${a.percentage}%`)
    if (typeof a.volume_level === 'number') parts.push(tr('se.d_volume', { pct: Math.round(a.volume_level * 100) }))
    for (const k of ['preset_mode', 'fan_mode', 'source', 'effect', 'mode']) if (typeof a[k] === 'string') parts.push(String(a[k]))
  }
  return parts.join(', ')
}

/** A problem's path as words: `/entities/light.lamp` → `light.lamp`. */
export function scenePathLabel(path: string, name: (eid: string) => string = (e) => e): string {
  const m = /^\/entities\/(.+)$/.exec(path)
  if (m) return name(m[1]!.replace(/~1/g, '/').replace(/~0/g, '~'))
  if (path === '/name') return tr('nd.name')
  if (path === '/icon') return tr('ce.icon')
  if (!path) return tr('se.the_scene')
  return path
}

/** A scene's entities in order, as [entity_id, value]. */
export const entitiesOf = (doc: SceneDoc): [string, SceneTarget][] =>
  doc.entities && typeof doc.entities === 'object' && !Array.isArray(doc.entities) ? Object.entries(doc.entities) : []
