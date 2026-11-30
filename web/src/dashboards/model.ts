// Dashboard model helpers: validation (mirrors crates/runewatt-pkg/src/dashboard.rs), the safe
// `value-text` template subset, card defaults and the generated Home dashboard.

import { MAX_CONFIG as MAX_CODE_CONFIG, validId as validCodeCardId } from '@/codecards/model'
import type { HassEntities, HassEntity } from '@/ha/types'
import type { IconName } from '@/components/icons'
import { t, type Key } from '@/i18n'
import { domainOf, entityName, formatNumber } from '@/utils/entity'
import { CARD_TYPES, type Card, type CardAction, type CardType, type Condition, type Dashboard, type Section, type TapAction } from './types'
import { validateOverride, type Checked } from './theme'
import { MAP_DOMAINS } from './map'

export const MAX_SECTIONS = 20
export const MAX_CARDS_PER_SECTION = 60
export const MAX_CARDS = 300
export const MAX_ACTIONS = 8
export const MAX_CARD_ENTITIES = 24
export const MAX_TEMPLATE_LEN = 500
export const MAX_TEMPLATE_PLACEHOLDERS = 20
export const MAX_MARKDOWN_LEN = 2000
export const MAX_CONDITIONS = 6
export const MAX_BADGES = 8
export const MAX_DASHBOARD_BYTES = 256 * 1024

export const SENSITIVE_SERVICES = new Set([
  'lock.unlock', 'lock.open', 'alarm_control_panel.alarm_disarm', 'alarm_control_panel.alarm_arm_away',
  'alarm_control_panel.alarm_arm_home', 'alarm_control_panel.alarm_arm_night', 'alarm_control_panel.alarm_arm_vacation',
  'alarm_control_panel.alarm_arm_custom_bypass', 'alarm_control_panel.alarm_trigger', 'cover.open_cover', 'cover.toggle',
  'valve.open_valve', 'valve.toggle', 'siren.turn_on', 'siren.toggle',
])
export const TOGGLE_DOMAINS = ['light', 'switch', 'fan', 'input_boolean', 'humidifier']
export const IMAGE_DOMAINS = ['camera', 'media_player', 'image', 'person']
export const GAUGE_DOMAINS = ['sensor', 'number', 'input_number']
export const SLIDER_ATTRS = ['brightness', 'position', 'temperature', 'volume', 'value'] as const
/** Entities a `toggle` tap action can act on (scenes and scripts are activated). */
export const TAP_TOGGLE_DOMAINS = [...TOGGLE_DOMAINS, 'scene', 'script']
/** Card types that take `tap_action` / `hold_action`. */
export const TAP_TYPES: CardType[] = ['button', 'area', 'statistic', 'gauge', 'image', 'weather', 'value-text', 'markdown', 'clock']
export const ALARM_MODES = ['home', 'away', 'night', 'vacation'] as const

/** Option keys each card type accepts (the Rust validator has the same table). */
export const OPTION_KEYS: Record<CardType, string[]> = {
  tile: [],
  toggle: [],
  slider: ['attribute', 'min', 'max', 'step'],
  gauge: ['min', 'max', 'unit', 'bands'],
  chart: ['hours', 'style'],
  list: ['filter', 'empty'],
  'button-row': [],
  'value-text': ['template', 'size'],
  image: ['fit', 'camera_view'],
  glance: ['columns', 'show_name', 'show_state'],
  button: ['icon', 'show_state'],
  area: ['area'],
  weather: ['forecast', 'days'],
  markdown: ['text'],
  logbook: ['hours', 'limit'],
  statistic: ['stat', 'hours', 'unit', 'graph'],
  'alarm-panel': ['modes'],
  clock: ['style', 'seconds', 'date', 'time_zone'],
  map: [],
  code: ['card', 'config'],
}

export const CARD_INFO: Record<CardType, { title: string; blurb: string; icon: IconName; needs: 'entity' | 'entities' | 'actions' | 'template' | 'none' }> = {
  tile: { title: 'Device tile', blurb: 'The rich tile for any device, chosen by type.', icon: 'grid', needs: 'entity' },
  toggle: { title: 'Toggle', blurb: 'A big on/off switch for a light, plug or fan.', icon: 'power', needs: 'entity' },
  slider: { title: 'Slider', blurb: 'Brightness, position, temperature or volume.', icon: 'sliders', needs: 'entity' },
  gauge: { title: 'Gauge', blurb: 'A dial for one number, with colored bands.', icon: 'gauge', needs: 'entity' },
  chart: { title: 'Chart', blurb: 'History of up to six sensors.', icon: 'chart', needs: 'entities' },
  list: { title: 'List', blurb: 'Several devices in one compact card.', icon: 'list', needs: 'entities' },
  'button-row': { title: 'Buttons', blurb: 'One-tap actions that call services.', icon: 'sparkle', needs: 'actions' },
  'value-text': { title: 'Text', blurb: 'A sentence with live values in it.', icon: 'type', needs: 'template' },
  image: { title: 'Image', blurb: 'Live camera video, a snapshot or album art, with device badges on top.', icon: 'image', needs: 'entity' },
  glance: { title: 'Glance', blurb: 'Many devices at a glance: icon, name and state.', icon: 'eye', needs: 'entities' },
  button: { title: 'Button', blurb: 'One big button: toggle, open a dashboard or run an action.', icon: 'command', needs: 'none' },
  area: { title: 'Room', blurb: 'A room at a glance: climate, lights on, doors and motion.', icon: 'home', needs: 'none' },
  weather: { title: 'Weather', blurb: 'Conditions now and the forecast.', icon: 'cloud', needs: 'entity' },
  markdown: { title: 'Note', blurb: 'Formatted text with headings, lists and live values.', icon: 'edit', needs: 'template' },
  logbook: { title: 'Logbook', blurb: 'What changed recently, newest first.', icon: 'clock', needs: 'entities' },
  statistic: { title: 'Statistic', blurb: 'Average, lowest, highest or change over a period.', icon: 'chart', needs: 'entity' },
  'alarm-panel': { title: 'Alarm panel', blurb: 'Arm and disarm, with a keypad when a code is set.', icon: 'shield', needs: 'entity' },
  clock: { title: 'Clock', blurb: 'The time and date here or in another time zone.', icon: 'clock', needs: 'none' },
  map: { title: 'Map', blurb: 'Where people and phones are, around your zones. No map service sees it.', icon: 'map', needs: 'entities' },
  code: { title: 'Code card', blurb: 'A card written in JavaScript, sandboxed, that sees only what it declares.', icon: 'code', needs: 'none' },
}

/** A card type's name in the app's language ("Device tile"). */
export const cardTitle = (type: CardType): string => t(`ct.${type}` as Key)
/** What a card type is for, in the app's language. */
export const cardBlurb = (type: CardType): string => t(`ctb.${type}` as Key)

/** Domains whose every service is sensitive (doors, alarms, cameras, openings, sirens, buttons). */
export const SENSITIVE_DOMAINS = ['lock', 'alarm_control_panel', 'cover', 'valve', 'siren', 'camera', 'button', 'homeassistant']
/** Services in those domains that only make things safer; they need no confirmation. */
export const SAFE_SERVICES = new Set(['lock.lock', 'cover.close_cover', 'cover.stop_cover', 'valve.close_valve', 'siren.turn_off'])
/** Keys that would widen a call past its declared targets; never allowed in `data`. */
export const TARGET_KEYS = ['entity_id', 'device_id', 'area_id', 'floor_id', 'label_id']

export const isSensitiveService = (s: string) => !SAFE_SERVICES.has(s) && (SENSITIVE_SERVICES.has(s) || SENSITIVE_DOMAINS.includes(s.split('.')[0]!))
/** A sensitive service, or a non-safe one aimed at a sensitive domain (e.g. switch.turn_on on a lock). */
export const isSensitiveAction = (s: string, targets: string[]) =>
  !SAFE_SERVICES.has(s) && (isSensitiveService(s) || targets.some((t) => SENSITIVE_DOMAINS.includes(t.split('.')[0]!)))

export function validEntityId(s: unknown): s is string {
  return typeof s === 'string' && s.length <= 255 && /^(?!_)[a-z0-9_]{1,64}(?<!_)\.(?!_)[a-z0-9_]{1,190}(?<!_)$/.test(s)
}
const validService = (s: unknown): s is string => typeof s === 'string' && /^[a-z0-9_]{1,64}\.[a-z0-9_]{1,64}$/.test(s)
const slug = (s: unknown, max: number): s is string => typeof s === 'string' && s.length >= 1 && s.length <= max && /^[a-z0-9][a-z0-9_-]*$/.test(s)

export function validThemeRef(s: unknown): s is string {
  if (typeof s !== 'string') return false
  if (s.startsWith('user:')) return /^user:[a-z0-9][a-z0-9-]{1,40}$/.test(s)
  const m = /^pack:([a-z0-9._-]{3,128})\/([a-z0-9][a-z0-9-]{1,40})$/.exec(s)
  return !!m && m[1]!.split('.').length >= 2
}

// ------------------------------------------------------------------ templates

export type TemplateSource = { kind: 'state'; entity: string } | { kind: 'name'; entity: string } | { kind: 'attr'; entity: string; attr: string }
export interface Placeholder {
  source: TemplateSource
  filters: string[]
}
export type TemplatePart = { text: string } | { ph: Placeholder }

function parseSource(s: string): TemplateSource {
  const call = (name: string) => {
    const m = new RegExp(`^${name}\\((.*)\\)$`).exec(s)
    return m ? m[1]!.trim() : null
  }
  const st = call('state')
  if (st !== null) {
    if (validEntityId(st)) return { kind: 'state', entity: st }
    throw new Error(`state(): bad entity id ${JSON.stringify(String(st).slice(0, 60))}`)
  }
  const nm = call('name')
  if (nm !== null) {
    if (validEntityId(nm)) return { kind: 'name', entity: nm }
    throw new Error(`name(): bad entity id ${JSON.stringify(String(nm).slice(0, 60))}`)
  }
  const at = call('attr')
  if (at !== null) {
    const i = at.indexOf(',')
    if (i < 0) throw new Error('attr() needs (entity_id, attribute)')
    const e = at.slice(0, i).trim()
    const a = at.slice(i + 1).trim()
    if (validEntityId(e) && /^[a-z0-9_]{1,64}$/.test(a)) return { kind: 'attr', entity: e, attr: a }
    throw new Error('attr(): bad entity id or attribute name')
  }
  throw new Error(`unknown source ${JSON.stringify(s.slice(0, 40))} (use state(), attr() or name())`)
}

/** Parse the safe template subset; throws with a readable message. */
export function parseTemplate(t: string, maxLen = MAX_TEMPLATE_LEN): TemplatePart[] {
  if ([...t].length > maxLen) throw new Error(`longer than ${maxLen} characters`)
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u0009\u000b-\u001f\u007f-\u009f]/.test(t)) throw new Error('control characters are not allowed')
  if (['{%', '%}', '{#', '#}'].some((m) => t.includes(m))) throw new Error('only {{ … }} placeholders are supported (no {% %} statements or {# #} comments)')
  const parts: TemplatePart[] = []
  let rest = t
  let count = 0
  for (;;) {
    const start = rest.indexOf('{{')
    if (start < 0) break
    if (rest.slice(0, start).includes('}}')) throw new Error('unbalanced }}')
    if (start > 0) parts.push({ text: rest.slice(0, start) })
    const after = rest.slice(start + 2)
    const end = after.indexOf('}}')
    if (end < 0) throw new Error('unclosed {{')
    const inner = after.slice(0, end).trim()
    if (inner.includes('{{')) throw new Error('nested {{')
    if (++count > MAX_TEMPLATE_PLACEHOLDERS) throw new Error(`at most ${MAX_TEMPLATE_PLACEHOLDERS} placeholders`)
    const [src, ...filters] = inner.split('|').map((x) => x.trim())
    const source = parseSource(src ?? '')
    for (const f of filters) {
      if (['upper', 'lower', 'title'].includes(f)) continue
      if (/^round\(\s*[0-4]\s*\)$/.test(f)) continue
      throw new Error(`unknown filter ${JSON.stringify(f.slice(0, 30))} (use round(0-4), upper, lower or title)`)
    }
    parts.push({ ph: { source, filters } })
    rest = after.slice(end + 2)
  }
  if (rest.includes('}}')) throw new Error('unbalanced }}')
  if (rest) parts.push({ text: rest })
  return parts
}

export function templateEntities(t: string): string[] {
  try {
    return parseTemplate(t).flatMap((p) => ('ph' in p ? [p.ph.source.entity] : []))
  } catch {
    return []
  }
}

/** Render to plain text (the caller puts it in a text node; never HTML). */
export function renderTemplate(t: string, entities: HassEntities, maxLen = MAX_TEMPLATE_LEN): string {
  let parts: TemplatePart[]
  try {
    parts = parseTemplate(t, maxLen)
  } catch {
    return t
  }
  return parts
    .map((p) => {
      if ('text' in p) return p.text
      const { source, filters } = p.ph
      const e = entities[source.entity]
      let val: string
      if (!e) val = '—'
      else if (source.kind === 'state') val = e.state
      else if (source.kind === 'name') val = entityName(e)
      else {
        const a = e.attributes[source.attr]
        val = a === undefined || a === null ? '—' : typeof a === 'object' ? JSON.stringify(a) : String(a)
      }
      for (const f of filters) {
        const m = /^round\(\s*([0-4])\s*\)$/.exec(f)
        if (m) {
          const n = Number(val)
          if (Number.isFinite(n)) val = n.toLocaleString(undefined, { maximumFractionDigits: Number(m[1]), minimumFractionDigits: Number(m[1]) })
        } else if (f === 'upper') val = val.toUpperCase()
        else if (f === 'lower') val = val.toLowerCase()
        else if (f === 'title') val = val.replace(/\b\p{L}/gu, (c) => c.toUpperCase())
      }
      return val
    })
    .join('')
}

// ------------------------------------------------------------------ markdown (safe subset)

/** Inline run: plain, **strong**, *em* or `code`. Always rendered as text nodes. */
export interface Run {
  text: string
  strong?: boolean
  em?: boolean
  code?: boolean
}
export type MdBlock =
  | { kind: 'h'; level: 1 | 2 | 3; runs: Run[] }
  | { kind: 'p'; runs: Run[] }
  | { kind: 'ul'; items: Run[][] }
  | { kind: 'ol'; items: Run[][] }
  | { kind: 'quote'; runs: Run[] }
  | { kind: 'hr' }

/** Split a line into runs. Unclosed markers stay literal. No links, images or HTML. */
export function parseInline(line: string): Run[] {
  const out: Run[] = []
  const re = /(\*\*[^*]+\*\*|\*[^*\s][^*]*\*|`[^`]+`)/g
  let last = 0
  for (const m of line.matchAll(re)) {
    if (m.index! > last) out.push({ text: line.slice(last, m.index) })
    const tok = m[0]
    if (tok.startsWith('**')) out.push({ text: tok.slice(2, -2), strong: true })
    else if (tok.startsWith('`')) out.push({ text: tok.slice(1, -1), code: true })
    else out.push({ text: tok.slice(1, -1), em: true })
    last = m.index! + tok.length
  }
  if (last < line.length) out.push({ text: line.slice(last) })
  return out
}

/** Parse the markdown subset after placeholders were filled in: `#`–`###` headings, paragraphs,
 *  `-`/`*` and `1.` lists, `>` quotes, `---` rules, **strong**, *em* and `code`. */
export function parseMarkdown(text: string): MdBlock[] {
  const blocks: MdBlock[] = []
  let para: string[] = []
  const flush = () => {
    if (para.length) blocks.push({ kind: 'p', runs: parseInline(para.join(' ')) })
    para = []
  }
  for (const raw of text.split('\n')) {
    const line = raw.trimEnd()
    let m: RegExpExecArray | null
    if (!line.trim()) flush()
    else if ((m = /^(#{1,3})\s+(.*)$/.exec(line))) {
      flush()
      blocks.push({ kind: 'h', level: m[1]!.length as 1 | 2 | 3, runs: parseInline(m[2]!) })
    } else if (/^(-{3,}|\*{3,})$/.test(line.trim())) {
      flush()
      blocks.push({ kind: 'hr' })
    } else if ((m = /^\s*[-*]\s+(.*)$/.exec(line))) {
      flush()
      const prev = blocks[blocks.length - 1]
      if (prev?.kind === 'ul') prev.items.push(parseInline(m[1]!))
      else blocks.push({ kind: 'ul', items: [parseInline(m[1]!)] })
    } else if ((m = /^\s*\d{1,3}[.)]\s+(.*)$/.exec(line))) {
      flush()
      const prev = blocks[blocks.length - 1]
      if (prev?.kind === 'ol') prev.items.push(parseInline(m[1]!))
      else blocks.push({ kind: 'ol', items: [parseInline(m[1]!)] })
    } else if ((m = /^>\s?(.*)$/.exec(line))) {
      flush()
      blocks.push({ kind: 'quote', runs: parseInline(m[1]!) })
    } else para.push(line.trim())
  }
  flush()
  return blocks
}

// ------------------------------------------------------------------ conditions

export type ScreenSize = 'phone' | 'tablet' | 'desktop'
export const screenOf = (width: number): ScreenSize => (width < 600 ? 'phone' : width < 1024 ? 'tablet' : 'desktop')
const minutesOf = (hhmm: string) => Number(hhmm.slice(0, 2)) * 60 + Number(hhmm.slice(3, 5))

export interface ConditionContext {
  entities: HassEntities
  screen: ScreenSize
  /** Minutes since local midnight. */
  minute: number
}

export function conditionHolds(c: Condition, ctx: ConditionContext): boolean {
  if ('any' in c) return c.any.some((x) => conditionHolds(x, ctx))
  if ('state' in c) {
    const s = ctx.entities[c.state]?.state ?? 'unavailable'
    return (!c.is || c.is.includes(s)) && (!c.not || !c.not.includes(s))
  }
  if ('numeric' in c) {
    const n = Number(ctx.entities[c.numeric]?.state)
    if (!Number.isFinite(n)) return false
    return (c.above === undefined || n > c.above) && (c.below === undefined || n < c.below)
  }
  if ('screen' in c) return c.screen.includes(ctx.screen)
  if ('time' in c) {
    const a = c.time.after !== undefined ? minutesOf(c.time.after) : null
    const b = c.time.before !== undefined ? minutesOf(c.time.before) : null
    const m = ctx.minute
    if (a !== null && b !== null) return a <= b ? m >= a && m < b : m >= a || m < b
    if (a !== null) return m >= a
    if (b !== null) return m < b
    return true
  }
  return true
}

export const allHold = (list: Condition[] | undefined, ctx: ConditionContext) => !list || list.every((c) => conditionHolds(c, ctx))

/** A short description of a condition list, for the editor. */
export function describeConditions(list: Condition[]): string {
  const one = (c: Condition): string => {
    if ('any' in c) return c.any.map(one).reduce((a, b) => t('vc.or', { a, b }))
    if ('state' in c) {
      const entity = c.state
      const values = c.is?.join('/')
      const others = c.not?.join('/')
      if (values && others) return t('vc.is_not', { entity, values, others })
      if (others) return t('vc.not', { entity, values: others })
      return values ? t('vc.is', { entity, values }) : entity
    }
    if ('numeric' in c) return `${c.numeric}${c.above !== undefined ? ` > ${c.above}` : ''}${c.below !== undefined ? ` < ${c.below}` : ''}`
    if ('screen' in c) return t('vc.screen', { screens: c.screen.map((s) => t(`scr.${s}` as Key)).join('/') })
    const { after, before } = c.time
    if (after && before) return t('vc.between', { after, before })
    return after ? t('vc.after', { time: after }) : before ? t('vc.before', { time: before }) : ''
  }
  return list.map(one).join('; ')
}

// ------------------------------------------------------------------ statistics

export function computeStat(points: { t: number; v: number }[], stat: 'mean' | 'min' | 'max' | 'change' | 'current'): number | null {
  if (!points.length) return null
  const vs = points.map((p) => p.v)
  switch (stat) {
    case 'min':
      return Math.min(...vs)
    case 'max':
      return Math.max(...vs)
    case 'change':
      return vs[vs.length - 1]! - vs[0]!
    case 'current':
      return vs[vs.length - 1]!
    default: {
      // Time-weighted mean: each value holds until the next sample.
      if (points.length === 1) return vs[0]!
      let area = 0
      let span = 0
      for (let i = 0; i < points.length - 1; i++) {
        const dt = points[i + 1]!.t - points[i]!.t
        area += points[i]!.v * dt
        span += dt
      }
      return span > 0 ? area / span : vs[vs.length - 1]!
    }
  }
}

// ------------------------------------------------------------------ validation

class V {
  errors: string[] = []
  err(path: string, msg: string) {
    if (this.errors.length < 64) this.errors.push(`${path}: ${msg}`)
  }
}

function checkAction(v: V, path: string, a: unknown) {
  if (typeof a !== 'object' || !a || Array.isArray(a)) return v.err(path, 'must be an object')
  const o = a as Record<string, unknown>
  for (const k of Object.keys(o)) if (!['label', 'icon', 'service', 'target', 'data', 'confirm'].includes(k)) v.err(path, `unknown key ${JSON.stringify(k)}`)
  if (typeof o.label !== 'string' || !o.label.trim() || o.label.length > 40) v.err(`${path}.label`, 'must be text of 1 to 40 characters')
  if (!validService(o.service)) v.err(`${path}.service`, 'must be domain.service, e.g. light.turn_on')
  const t = o.target as { entity_id?: unknown } | undefined
  const ids = t && Array.isArray(t.entity_id) ? t.entity_id : t?.entity_id !== undefined ? [t.entity_id] : []
  if (!t || !ids.length || ids.length > MAX_CARD_ENTITIES) v.err(`${path}.target`, `needs 1 to ${MAX_CARD_ENTITIES} entity ids (no 'all', areas or devices)`)
  ids.forEach((id, i) => validEntityId(id) || v.err(`${path}.target.entity_id[${i}]`, 'must be an entity id like light.kitchen'))
  if (o.data !== undefined) {
    if (typeof o.data !== 'object' || !o.data || Array.isArray(o.data)) v.err(`${path}.data`, 'must be an object')
    else for (const [k, x] of Object.entries(o.data)) {
      if (TARGET_KEYS.includes(k)) {
        v.err(`${path}.data.${k}`, 'targets go in target.entity_id only (no entity, device, area, floor or label ids in data)')
        continue
      }
      const ok = typeof x === 'string' ? x.length <= 200 : typeof x === 'number' ? Number.isFinite(x) : typeof x === 'boolean' || (Array.isArray(x) && x.length <= 4 && x.every((n) => typeof n === 'number'))
      if (!/^[a-z0-9_]{1,64}$/.test(k) || !ok) v.err(`${path}.data.${k}`, 'must be text, a number, true/false or up to 4 numbers')
    }
  }
  if (typeof o.service === 'string' && isSensitiveAction(o.service, ids.filter((x): x is string => typeof x === 'string')) && o.confirm !== true) v.err(`${path}.confirm`, `${o.service} is a sensitive action and must set confirm: true`)
}

const isObj = (x: unknown): x is Record<string, unknown> => typeof x === 'object' && x !== null && !Array.isArray(x)
const HHMM = /^([01]\d|2[0-3]):[0-5]\d$/
const validTimeZone = (s: unknown) => typeof s === 'string' && s.length <= 40 && /^[A-Za-z][A-Za-z0-9_+-]*(\/[A-Za-z0-9_+-]+){0,2}$/.test(s)

function checkCondition(v: V, path: string, c: unknown, depth: number) {
  if (!isObj(c)) return v.err(path, 'must be an object')
  const kinds = ['state', 'numeric', 'screen', 'time', 'any'].filter((k) => k in c)
  if (kinds.length !== 1) return v.err(path, 'needs exactly one of state, numeric, screen, time or any')
  const kind = kinds[0]!
  const allowed: Record<string, string[]> = { state: ['state', 'is', 'not'], numeric: ['numeric', 'above', 'below'], screen: ['screen'], time: ['time'], any: ['any'] }
  for (const k of Object.keys(c)) if (!allowed[kind]!.includes(k)) v.err(path, `unknown key ${JSON.stringify(k)}`)
  if (kind === 'state') {
    if (!validEntityId(c.state)) v.err(`${path}.state`, 'must be an entity id like light.kitchen')
    if (c.is === undefined && c.not === undefined) v.err(path, 'needs is or not')
    for (const k of ['is', 'not'] as const) {
      const l = c[k]
      if (l !== undefined && (!Array.isArray(l) || !l.length || l.length > 8 || !l.every((s) => typeof s === 'string' && s.length >= 1 && s.length <= 64)))
        v.err(`${path}.${k}`, 'must be a list of 1 to 8 states')
    }
  } else if (kind === 'numeric') {
    if (!validEntityId(c.numeric)) v.err(`${path}.numeric`, 'must be an entity id like sensor.temperature')
    if (c.above === undefined && c.below === undefined) v.err(path, 'needs above or below')
    for (const k of ['above', 'below'] as const) if (c[k] !== undefined && !(typeof c[k] === 'number' && Number.isFinite(c[k]))) v.err(`${path}.${k}`, 'must be a number')
  } else if (kind === 'screen') {
    const l = c.screen
    if (!Array.isArray(l) || !l.length || l.length > 3 || new Set(l).size !== l.length || !l.every((s) => ['phone', 'tablet', 'desktop'].includes(s as string)))
      v.err(`${path}.screen`, 'must list phone, tablet and/or desktop')
  } else if (kind === 'time') {
    const t = c.time
    if (!isObj(t)) return v.err(`${path}.time`, 'must be an object')
    for (const k of Object.keys(t)) if (!['after', 'before'].includes(k)) v.err(`${path}.time`, `unknown key ${JSON.stringify(k)}`)
    if (t.after === undefined && t.before === undefined) v.err(`${path}.time`, 'needs after or before')
    for (const k of ['after', 'before'] as const) if (t[k] !== undefined && !(typeof t[k] === 'string' && HHMM.test(t[k]))) v.err(`${path}.time.${k}`, 'must be a time like 07:30')
  } else {
    if (depth > 0) return v.err(`${path}.any`, 'can’t be nested inside another any')
    const l = c.any
    if (!Array.isArray(l) || !l.length || l.length > MAX_CONDITIONS) return v.err(`${path}.any`, `must be a list of 1 to ${MAX_CONDITIONS} conditions`)
    l.forEach((x, i) => checkCondition(v, `${path}.any[${i}]`, x, depth + 1))
  }
}

function checkConditions(v: V, path: string, list: unknown) {
  if (!Array.isArray(list) || !list.length || list.length > MAX_CONDITIONS) return v.err(path, `must be a list of 1 to ${MAX_CONDITIONS} conditions`)
  list.forEach((c, i) => checkCondition(v, `${path}[${i}]`, c, 0))
}

function checkBadges(v: V, path: string, list: unknown) {
  if (!Array.isArray(list) || list.length > MAX_BADGES) return v.err(path, `must be a list of at most ${MAX_BADGES} entity ids`)
  list.forEach((e, i) => validEntityId(e) || v.err(`${path}[${i}]`, 'must be an entity id like sensor.outdoor_temperature'))
}

function checkTap(v: V, path: string, t: unknown, card: Card) {
  if (!isObj(t)) return v.err(path, 'must be an object')
  const keys: Record<string, string[]> = { none: [], 'more-info': ['entity'], toggle: [], navigate: ['dashboard'], call: ['call'] }
  const a = t.action
  if (typeof a !== 'string' || !(a in keys)) return v.err(`${path}.action`, 'must be none, more-info, toggle, navigate or call')
  for (const k of Object.keys(t)) if (k !== 'action' && !keys[a]!.includes(k)) v.err(path, `unknown key ${JSON.stringify(k)}`)
  if (a === 'more-info') {
    if (t.entity !== undefined && !validEntityId(t.entity)) v.err(`${path}.entity`, 'must be an entity id like light.kitchen')
    if (t.entity === undefined && !card.entity) v.err(path, 'more-info needs an entity (on the card or here)')
  } else if (a === 'toggle') {
    if (!card.entity || !TAP_TOGGLE_DOMAINS.includes(domainOf(card.entity))) v.err(path, `toggle needs the card's entity to be one of: ${TAP_TOGGLE_DOMAINS.join(', ')}`)
  } else if (a === 'navigate') {
    if (!slug(t.dashboard, 40)) v.err(`${path}.dashboard`, 'must be a dashboard id')
  } else if (a === 'call') checkAction(v, `${path}.call`, t.call)
}

function checkOptions(v: V, path: string, o: Card) {
  const op = o.options as Record<string, unknown> | undefined
  if (op === undefined) return
  if (!isObj(op)) return v.err(path, 'must be an object')
  for (const k of Object.keys(op)) if (!OPTION_KEYS[o.type].includes(k)) v.err(path, `unknown key ${JSON.stringify(k)} for a ${o.type} card`)
  const choice = (k: string, list: readonly string[]) => op[k] !== undefined && !list.includes(op[k] as string) && v.err(`${path}.${k}`, `must be one of ${list.join(', ')}`)
  const int = (k: string, lo: number, hi: number) =>
    op[k] !== undefined && !(Number.isInteger(op[k]) && (op[k] as number) >= lo && (op[k] as number) <= hi) && v.err(`${path}.${k}`, `must be a whole number from ${lo} to ${hi}`)
  const bool = (k: string) => op[k] !== undefined && typeof op[k] !== 'boolean' && v.err(`${path}.${k}`, 'must be true or false')
  const text = (k: string, max: number) => op[k] !== undefined && !(typeof op[k] === 'string' && (op[k] as string).length <= max) && v.err(`${path}.${k}`, `must be text of at most ${max} characters`)
  const icon = (k: string) => op[k] !== undefined && !slug(op[k], 32) && v.err(`${path}.${k}`, 'must be an icon name')
  switch (o.type) {
    case 'slider':
      choice('attribute', SLIDER_ATTRS)
      break
    case 'gauge':
      text('unit', 8)
      break
    case 'chart':
      int('hours', 1, 168)
      choice('style', ['line', 'area', 'bar'])
      break
    case 'list':
      choice('filter', ['active', 'inactive', 'unavailable'])
      text('empty', 60)
      break
    case 'value-text':
      choice('size', ['s', 'm', 'l'])
      break
    case 'image':
      choice('fit', ['cover', 'contain'])
      choice('camera_view', ['auto', 'live'])
      break
    case 'glance':
      int('columns', 2, 8)
      bool('show_name')
      bool('show_state')
      break
    case 'button':
      icon('icon')
      bool('show_state')
      break
    case 'area':
      if (!(typeof op.area === 'string' && /^[a-z0-9_]{1,64}$/.test(op.area))) v.err(`${path}.area`, 'must be an area id like living_room')
      break
    case 'weather':
      choice('forecast', ['daily', 'hourly', 'none'])
      int('days', 1, 7)
      break
    case 'markdown':
      break
    case 'code':
      if (op.card !== undefined && !(typeof op.card === 'string' && validCodeCardId(op.card))) v.err(`${path}.card`, "must be a code card's id")
      if (op.config !== undefined && !(isObj(op.config) && new TextEncoder().encode(JSON.stringify(op.config)).length <= MAX_CODE_CONFIG))
        v.err(`${path}.config`, `must be an object of at most ${MAX_CODE_CONFIG} bytes as JSON`)
      break
    case 'logbook':
      int('hours', 1, 168)
      int('limit', 3, 50)
      break
    case 'statistic':
      choice('stat', ['mean', 'min', 'max', 'change', 'current'])
      int('hours', 1, 168)
      text('unit', 8)
      bool('graph')
      break
    case 'alarm-panel': {
      const m = op.modes
      if (m !== undefined && (!Array.isArray(m) || !m.length || m.length > 4 || new Set(m).size !== m.length || !m.every((x) => (ALARM_MODES as readonly string[]).includes(x as string))))
        v.err(`${path}.modes`, 'must list home, away, night and/or vacation')
      break
    }
    case 'clock':
      choice('style', ['digital', 'analog'])
      bool('seconds')
      bool('date')
      if (op.time_zone !== undefined && !validTimeZone(op.time_zone)) v.err(`${path}.time_zone`, 'must be a time zone like Europe/Paris')
      break
  }
}

const NEEDS_ENTITY: CardType[] = ['tile', 'toggle', 'slider', 'gauge', 'image', 'weather', 'statistic', 'alarm-panel']
const NEEDS_ENTITIES: CardType[] = ['chart', 'list', 'glance', 'logbook', 'map']
/** Domains a card's `entity` may be in (types not listed take any). */
const ENTITY_DOMAINS: Partial<Record<CardType, string[]>> = {
  toggle: TOGGLE_DOMAINS,
  image: IMAGE_DOMAINS,
  gauge: GAUGE_DOMAINS,
  statistic: GAUGE_DOMAINS,
  weather: ['weather'],
  'alarm-panel': ['alarm_control_panel'],
}
const MAX_ENTITIES: Partial<Record<CardType, number>> = { chart: 6, image: 6 }

function checkCard(v: V, path: string, c: unknown, ids: Set<string>) {
  if (typeof c !== 'object' || !c || Array.isArray(c)) return v.err(path, 'must be an object')
  const o = c as Card & Record<string, unknown>
  for (const k of Object.keys(o))
    if (!['id', 'type', 'w', 'h', 'title', 'entity', 'entities', 'options', 'actions', 'tap_action', 'hold_action', 'visible', 'theme_overrides'].includes(k)) v.err(path, `unknown key ${JSON.stringify(k)}`)
  if (!slug(o.id, 40)) v.err(`${path}.id`, 'must be 1–40 lowercase letters, numbers, - or _')
  else if (ids.has(o.id)) v.err(`${path}.id`, 'duplicate card id')
  else ids.add(o.id)
  if (!(CARD_TYPES as readonly string[]).includes(o.type)) return v.err(`${path}.type`, `must be one of ${CARD_TYPES.join(', ')}`)
  if (o.w !== undefined && !(Number.isInteger(o.w) && o.w >= 1 && o.w <= 12)) v.err(`${path}.w`, 'must be a whole number from 1 to 12')
  if (o.h !== undefined && !(Number.isInteger(o.h) && o.h >= 1 && o.h <= 6)) v.err(`${path}.h`, 'must be a whole number from 1 to 6')
  if (o.title !== undefined && (typeof o.title !== 'string' || o.title.length > 60)) v.err(`${path}.title`, 'must be text of 0 to 60 characters')
  if (o.entity === undefined) {
    if (NEEDS_ENTITY.includes(o.type)) v.err(`${path}.entity`, 'is required')
  } else if (!validEntityId(o.entity)) v.err(`${path}.entity`, 'must be an entity id like light.kitchen')
  else {
    const d = domainOf(o.entity)
    const allowed = ENTITY_DOMAINS[o.type]
    if (allowed && !allowed.includes(d)) v.err(`${path}.entity`, `a ${o.type} card can't show a ${d} entity`)
  }
  const ents = o.entities ?? []
  if (o.entities !== undefined && (!Array.isArray(o.entities) || o.entities.length > MAX_CARD_ENTITIES)) v.err(`${path}.entities`, `must be a list of at most ${MAX_CARD_ENTITIES} entity ids`)
  else ents.forEach((e, i) => validEntityId(e) || v.err(`${path}.entities[${i}]`, 'must be an entity id like light.kitchen'))
  if (o.type === 'map') ents.forEach((e, i) => typeof e === 'string' && !MAP_DOMAINS.includes(domainOf(e)) && v.err(`${path}.entities[${i}]`, `a map card can't show a ${domainOf(e)} entity`))
  if (NEEDS_ENTITIES.includes(o.type) && !ents.length) v.err(`${path}.entities`, `a ${o.type} card needs at least one entity`)
  const maxEnts = MAX_ENTITIES[o.type]
  if (maxEnts !== undefined && ents.length > maxEnts) v.err(`${path}.entities`, `a ${o.type} card shows at most ${maxEnts} entities`)
  checkOptions(v, `${path}.options`, o)
  if (o.type === 'area' && o.options?.area === undefined) v.err(`${path}.options.area`, 'is required')
  if (o.type === 'code' && o.options?.card === undefined) v.err(`${path}.options.card`, 'is required')
  if (o.type === 'markdown') {
    if (typeof o.options?.text !== 'string') v.err(`${path}.options.text`, 'is required')
    else {
      try {
        parseTemplate(o.options.text, MAX_MARKDOWN_LEN)
      } catch (e) {
        v.err(`${path}.options.text`, (e as Error).message)
      }
    }
  }
  for (const k of ['tap_action', 'hold_action'] as const) {
    if (o[k] === undefined) continue
    if (!TAP_TYPES.includes(o.type)) v.err(`${path}.${k}`, `a ${o.type} card has its own controls (tap actions are for ${TAP_TYPES.join(', ')})`)
    else checkTap(v, `${path}.${k}`, o[k], o)
  }
  if (o.visible !== undefined) checkConditions(v, `${path}.visible`, o.visible)
  if (o.type === 'value-text') {
    if (typeof o.options?.template !== 'string') v.err(`${path}.options.template`, 'is required')
    else {
      try {
        parseTemplate(o.options.template)
      } catch (e) {
        v.err(`${path}.options.template`, (e as Error).message)
      }
    }
  }
  const acts = o.actions ?? []
  if (o.actions !== undefined && (!Array.isArray(o.actions) || o.actions.length > MAX_ACTIONS)) v.err(`${path}.actions`, `must be a list of at most ${MAX_ACTIONS} actions`)
  else acts.forEach((a, i) => checkAction(v, `${path}.actions[${i}]`, a))
  if (o.type === 'button-row' && !acts.length) v.err(`${path}.actions`, 'a button-row card needs at least one action')
  if (o.theme_overrides !== undefined) {
    const r = validateOverride(o.theme_overrides, `${path}.theme_overrides`)
    if (!r.ok) v.errors.push(...r.errors)
  }
}

/** Client-side check before saving (the server re-validates with the Rust rules). */
export function validateDashboard(d: unknown): Checked<Dashboard> {
  const v = new V()
  let size = Infinity
  try {
    size = new TextEncoder().encode(JSON.stringify(d)).length
  } catch {
    /* cyclic */
  }
  if (size > MAX_DASHBOARD_BYTES) return { ok: false, errors: [`dashboard: larger than ${MAX_DASHBOARD_BYTES} bytes`] }
  if (typeof d !== 'object' || !d || Array.isArray(d)) return { ok: false, errors: ['dashboard: must be an object'] }
  const o = d as Dashboard & Record<string, unknown>
  for (const k of Object.keys(o)) if (!['format', 'id', 'title', 'icon', 'theme', 'theme_overrides', 'columns', 'badges', 'sections', 'generated'].includes(k)) v.err('dashboard', `unknown key ${JSON.stringify(k)}`)
  if (o.columns !== undefined && !(Number.isInteger(o.columns) && o.columns >= 1 && o.columns <= 4)) v.err('columns', 'must be a whole number from 1 to 4')
  if (o.badges !== undefined) checkBadges(v, 'badges', o.badges)
  if (o.format !== 1) v.err('format', 'must be 1')
  if (!slug(o.id, 40)) v.err('id', 'must be 1–40 lowercase letters, numbers, - or _')
  if (typeof o.title !== 'string' || !o.title.trim() || o.title.length > 60) v.err('title', 'must be text of 1 to 60 characters')
  if (o.theme !== undefined && o.theme !== null && !validThemeRef(o.theme)) v.err('theme', 'must be pack:<package id>/<theme id>, user:<theme id> or null')
  if (o.theme_overrides !== undefined) {
    const r = validateOverride(o.theme_overrides)
    if (!r.ok) v.errors.push(...r.errors)
  }
  if (!Array.isArray(o.sections) || o.sections.length > MAX_SECTIONS) v.err('sections', `must be a list of at most ${MAX_SECTIONS} sections`)
  else {
    const secIds = new Set<string>()
    const cardIds = new Set<string>()
    let total = 0
    o.sections.forEach((s, i) => {
      const p = `sections[${i}]`
      if (!slug(s.id, 40)) v.err(`${p}.id`, 'must be 1–40 lowercase letters, numbers, - or _')
      else if (secIds.has(s.id)) v.err(`${p}.id`, 'duplicate section id')
      else secIds.add(s.id)
      for (const k of Object.keys(s)) if (!['id', 'title', 'columns', 'span', 'icon', 'badges', 'visible', 'theme_overrides', 'cards'].includes(k)) v.err(p, `unknown key ${JSON.stringify(k)}`)
      if (s.icon !== undefined && !slug(s.icon, 32)) v.err(`${p}.icon`, 'must be an icon name')
      if (s.badges !== undefined) checkBadges(v, `${p}.badges`, s.badges)
      if (s.columns !== undefined && !(Number.isInteger(s.columns) && s.columns >= 2 && s.columns <= 12)) v.err(`${p}.columns`, 'must be a whole number from 2 to 12')
      if (s.span !== undefined && !(Number.isInteger(s.span) && s.span >= 1 && s.span <= 4)) v.err(`${p}.span`, 'must be a whole number from 1 to 4')
      if (s.visible !== undefined) checkConditions(v, `${p}.visible`, s.visible)
      if (s.theme_overrides !== undefined) {
        const r = validateOverride(s.theme_overrides, `${p}.theme_overrides`)
        if (!r.ok) v.errors.push(...r.errors)
      }
      if (!Array.isArray(s.cards) || s.cards.length > MAX_CARDS_PER_SECTION) return v.err(`${p}.cards`, `must be a list of at most ${MAX_CARDS_PER_SECTION} cards`)
      total += s.cards.length
      s.cards.forEach((c, ci) => checkCard(v, `${p}.cards[${ci}]`, c, cardIds))
    })
    if (total > MAX_CARDS) v.err('sections', `at most ${MAX_CARDS} cards in a dashboard`)
  }
  return v.errors.length ? { ok: false, errors: v.errors } : { ok: true, value: o }
}

/** Services an alarm panel card can call. Every one is sensitive and confirmed first. */
export function alarmServices(c: Card): string[] {
  return [...(c.options?.modes ?? ['home', 'away']).map((m) => `alarm_control_panel.alarm_arm_${m}`), 'alarm_control_panel.alarm_disarm']
}

/** The service-call actions a card carries: button-row actions and tap/hold calls. */
export function cardCalls(c: Card): CardAction[] {
  const out = [...(c.actions ?? [])]
  for (const t of [c.tap_action, c.hold_action]) if (t?.action === 'call') out.push(t.call)
  return out
}

/** Every service a dashboard's cards can call: (service, sensitive). */
export function dashboardActions(d: Dashboard): { service: string; sensitive: boolean }[] {
  const out = new Map<string, boolean>()
  for (const s of d.sections)
    for (const c of s.cards) {
      for (const a of cardCalls(c)) out.set(a.service, (out.get(a.service) ?? false) || isSensitiveAction(a.service, a.target.entity_id))
      if (c.type === 'alarm-panel') for (const svc of alarmServices(c)) out.set(svc, true)
    }
  return [...out].map(([service, sensitive]) => ({ service, sensitive }))
}

/** Entities a list of conditions reads. */
export function conditionEntities(list: Condition[] | undefined): string[] {
  const out: string[] = []
  for (const c of list ?? []) {
    if ('any' in c) out.push(...conditionEntities(c.any))
    else if ('state' in c) out.push(c.state)
    else if ('numeric' in c) out.push(c.numeric)
  }
  return out
}

/** Entities a card shows or acts on. */
export function cardEntities(c: Card): string[] {
  const out = new Set<string>()
  if (c.entity) out.add(c.entity)
  for (const e of c.entities ?? []) out.add(e)
  for (const a of cardCalls(c)) for (const e of a.target.entity_id) out.add(e)
  for (const t of [c.tap_action, c.hold_action]) if (t?.action === 'more-info' && t.entity) out.add(t.entity)
  if (c.options?.template) for (const e of templateEntities(c.options.template)) out.add(e)
  if (c.options?.text) for (const e of templateEntitiesIn(c.options.text, MAX_MARKDOWN_LEN)) out.add(e)
  for (const e of conditionEntities(c.visible)) out.add(e)
  return [...out]
}

function templateEntitiesIn(t: string, maxLen: number): string[] {
  try {
    return parseTemplate(t, maxLen).flatMap((p) => ('ph' in p ? [p.ph.source.entity] : []))
  } catch {
    return []
  }
}

/** What a tap does when the card sets nothing. */
export function defaultTap(c: Card): TapAction {
  if (c.type === 'button' && c.entity && TAP_TOGGLE_DOMAINS.includes(domainOf(c.entity))) return { action: 'toggle' }
  if (c.entity) return { action: 'more-info' }
  return { action: 'none' }
}

// ------------------------------------------------------------------ helpers

export function newId(prefix: string, taken: Iterable<string>): string {
  const set = new Set(taken)
  for (let i = 1; ; i++) {
    const id = `${prefix}-${i}`
    if (!set.has(id)) return id
  }
}

export function slugify(title: string): string {
  return (
    title
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 32) || 'dashboard'
  )
}

/** Default spans for a card. */
export function defaultSize(type: CardType, entity?: string): { w: number; h: number } {
  const d = entity ? domainOf(entity) : ''
  if (type === 'tile' && (d === 'climate' || d === 'media_player')) return { w: 2, h: 1 }
  if ((type === 'image' || type === 'tile') && d === 'camera') return { w: 2, h: 2 }
  if (type === 'chart' || type === 'button-row') return { w: 2, h: 1 }
  if (type === 'value-text' || type === 'weather' || type === 'glance' || type === 'area' || type === 'markdown') return { w: 2, h: 1 }
  if (type === 'list') return { w: 1, h: 2 }
  if (type === 'logbook') return { w: 2, h: 2 }
  if (type === 'alarm-panel') return { w: 2, h: 3 }
  if (type === 'map' || type === 'code') return { w: 2, h: 2 }
  return { w: 1, h: 1 }
}

export function emptyAction(entity?: string): CardAction {
  const d = entity ? domainOf(entity) : 'light'
  return { label: 'Turn off', service: `${d}.turn_off`, target: { entity_id: entity ? [entity] : [] } }
}

// ------------------------------------------------------------------ generated home

const ORDER = ['camera', 'climate', 'media_player', 'light', 'switch', 'fan', 'input_boolean', 'cover', 'lock', 'binary_sensor', 'sensor', 'weather']
const HIDDEN = new Set(['scene', 'automation', 'script', 'zone', 'person', 'sun', 'update', 'device_tracker', 'conversation', 'tts', 'event', 'button'])
const rank = (id: string) => {
  const i = ORDER.indexOf(domainOf(id))
  return i === -1 ? 99 : i
}

export interface AreaInput {
  areas: { area_id: string; name: string }[]
  groups: Map<string, HassEntity[]>
  ungrouped: HassEntity[]
}

const sectionId = (s: string) => slugify(s).replace(/^-/, '') || 'section'

/** The Home dashboard Runewatt shows until the owner saves their own: one section per area. */
export function generateHome(input: AreaInput): Dashboard {
  const visible = (e: HassEntity) => !HIDDEN.has(domainOf(e.entity_id))
  const sort = (list: HassEntity[]) => list.filter(visible).sort((a, b) => rank(a.entity_id) - rank(b.entity_id) || a.entity_id.localeCompare(b.entity_id))
  const sections: Section[] = []
  const used = new Set<string>()
  const toCards = (list: HassEntity[]): Card[] =>
    sort(list)
      .slice(0, MAX_CARDS_PER_SECTION)
      .map((e) => {
        let id = `c-${e.entity_id.replace(/[^a-z0-9_]/g, '-')}`.slice(0, 40)
        while (used.has(id)) id = `${id.slice(0, 36)}-${used.size}`
        used.add(id)
        // A camera gets the picture card: a snapshot here, live video when opened.
        const type = domainOf(e.entity_id) === 'camera' ? ('image' as const) : ('tile' as const)
        return { id, type, entity: e.entity_id, ...defaultSize(type, e.entity_id) }
      })
  const secIds = new Set<string>()
  const addSection = (title: string, list: HassEntity[]) => {
    const cards = toCards(list)
    if (!cards.length || sections.length >= MAX_SECTIONS) return
    let id = sectionId(title)
    while (secIds.has(id)) id = `${id}-x`
    secIds.add(id)
    sections.push({ id, title, columns: 6, cards })
  }
  if (input.areas.length) {
    for (const a of input.areas) if (input.groups.has(a.area_id)) addSection(a.name, input.groups.get(a.area_id)!)
    addSection('Whole home', input.ungrouped)
  } else {
    const byDomain = new Map<string, HassEntity[]>()
    for (const e of input.ungrouped.filter(visible)) {
      const d = domainOf(e.entity_id)
      if (!byDomain.has(d)) byDomain.set(d, [])
      byDomain.get(d)!.push(e)
    }
    for (const [d, list] of [...byDomain].sort((a, b) => rank(a[0] + '.x') - rank(b[0] + '.x'))) addSection(d.replace(/_/g, ' ').replace(/^\w/, (c) => c.toUpperCase()) + 's', list)
  }
  return { format: 1, id: 'home', title: 'Home', icon: 'home', sections, generated: true }
}

/** One-line note shown next to a section title. */
export function sectionNote(cards: Card[], entities: HassEntities): string {
  const ents = cards.flatMap((c) => (c.entity ? [entities[c.entity]] : [])).filter((e): e is HassEntity => !!e)
  const lit = ents.filter((e) => domainOf(e.entity_id) === 'light' && e.state === 'on').length
  if (lit) return t('ds.lights_on', { count: lit })
  const temp = ents.find((e) => e.attributes.device_class === 'temperature' && domainOf(e.entity_id) === 'sensor')
  if (temp) return `${formatNumber(Number(temp.state), '°')}°`
  return ''
}
