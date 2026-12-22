// Dashboard model helpers: validation (mirrors crates/runewatt-pkg/src/dashboard.rs), the safe
// `value-text` template subset, card defaults and the generated Home dashboard.

import { MAX_CONFIG as MAX_CODE_CONFIG, validId as validCodeCardId } from '@/codecards/model'
import type { HassEntities, HassEntity } from '@/ha/types'
import type { IconName } from '@/components/icons'
import { locale, t, type Key } from '@/i18n'
import { domainOf, entityName, formatNumber } from '@/utils/entity'
import { CARD_TYPES, SUMMARY_PARTS, type Card, type CardAction, type CardType, type Condition, type Dashboard, type TapAction } from './types'
import { normalizeHex, validAssetRef, validateOverride, type Checked } from './theme'
import { ENTITY_COLOR, SEVERITY_ENDS } from './meter'
import { MAP_DOMAINS } from './map'
import { MAX_TITLE_MARK_LEN, METER_STYLES } from '@/themes/schema'
import { isPlainText } from '@/themes/text'
import { ART_KINDS, isArtKind } from '@/art/art'
import { FLOW_OPTIONS, SPOT_KEYS } from '@/art/powerflow'
import {
  IMAGE_KINDS,
  ITEM_SHOWS,
  MAX_CURVE,
  MAX_FURNITURE,
  MAX_ITEM_LABEL_LEN,
  MAX_OPENINGS,
  MAX_PLAN_ITEMS,
  MAX_PLAN_ROOMS,
  MAX_ROOM_POINTS,
  PLAN_WIDTH_M,
  ROOM_FLOORS,
  ROOM_TINTS,
} from './floorplan'
import { problemsOf, type Group } from './plan3d/elements'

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
/** An image card's caption under its title. */
export const MAX_SUBTITLE_LEN = 80
/** `photo` fills the card with the picture; `hero` frames it over a caption; `poster` lays the captions over it. */
export const IMAGE_LAYOUTS = ['photo', 'hero', 'poster'] as const
/** A button-row card's actions as small `chips` in a row or big `tiles` in a grid (unset: the theme's). */
export const ACTION_LAYOUTS = ['chips', 'tiles'] as const
export type ActionLayout = (typeof ACTION_LAYOUTS)[number]
/** An action's line under its label on a big tile. */
export const MAX_ACTION_SUBTITLE_LEN = 40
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
export const ALARM_MODES = ['home', 'away', 'night', 'vacation', 'custom_bypass'] as const
/** A slideshow's seconds per picture (the Rust validator has the same bounds), and its orders. */
export const MIN_SLIDE_SECONDS = 5
export const MAX_SLIDE_SECONDS = 3600
export const SLIDE_ORDERS = ['shuffle', 'name', 'newest'] as const

/** Option keys each card type accepts (the Rust validator has the same table). */
export const OPTION_KEYS: Record<CardType, string[]> = {
  tile: [],
  toggle: [],
  slider: ['attribute', 'min', 'max', 'step'],
  gauge: ['min', 'max', 'unit', 'bands', 'style', 'color', 'severity', 'warn', 'danger'],
  chart: ['hours', 'style'],
  list: ['filter', 'empty', 'recent'],
  'button-row': ['layout'],
  'value-text': ['template', 'size'],
  image: ['fit', 'camera_view', 'asset', 'layout', 'subtitle', 'chip', 'chip_icon'],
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
  calendar: ['view', 'week_start', 'day_start', 'day_end', 'colors'],
  'coming-up': ['days', 'months', 'long_hours', 'colors'],
  code: ['card', 'config'],
  plugin: ['plugin_id', 'page_id'],
  climate: ['combine', 'comfort_low', 'comfort_high'],
  mood: ['labels', 'icons', 'show'],
  slideshow: ['source', 'interval', 'order', 'fit', 'crossfade', 'caption', 'clock'],
  todo: [],
  people: [],
  floorplan: ['asset', 'floor', 'image', 'items', 'rooms', 'in_3d', 'width_m', 'openings', 'furniture'],
  device: ['art', 'asset', 'fit'],
  'power-flow': [...FLOW_OPTIONS],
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
  calendar: { title: 'Calendar', blurb: 'Month, week, day or list of your calendars, each in its own color.', icon: 'calendar', needs: 'entities' },
  'coming-up': { title: 'Coming up', blurb: 'The week ahead, then the big things further out, with how far away they are.', icon: 'calendar', needs: 'entities' },
  code: { title: 'Code card', blurb: 'A card written in JavaScript, sandboxed, that sees only what it declares.', icon: 'code', needs: 'none' },
  plugin: { title: 'Plugin card', blurb: 'An interactive card provided by an installed plugin.', icon: 'package', needs: 'none' },
  climate: { title: 'Home climate', blurb: 'A thermostat, or how warm the home is from its sensors.', icon: 'thermometer', needs: 'none' },
  mood: { title: 'Mood', blurb: 'A tile per home mode or scene; the one in use is marked.', icon: 'sparkle', needs: 'none' },
  slideshow: { title: 'Slideshow', blurb: 'Pictures from an album, a folder or a web address, one after another.', icon: 'image', needs: 'none' },
  people: { title: "Who's home", blurb: "Everyone at a glance: who's home, who's out, and since when.", icon: 'people', needs: 'entities' },
  floorplan: { title: 'Floor plan', blurb: 'A picture of your home with live devices on it, and rooms that light up.', icon: 'floorplan', needs: 'none' },
  device: { title: 'Device', blurb: 'A device with its picture, what it is doing and its everyday controls.', icon: 'grid', needs: 'entity' },
  'power-flow': { title: 'Power flow', blurb: "Your home's power live on a drawing of the house: solar, grid, battery and home.", icon: 'bolt', needs: 'none' },
  todo: { title: 'To-do list', blurb: 'A shared list, like the groceries: add to it and check things off from any screen.', icon: 'list', needs: 'entity' },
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
export const validIconName = (s: unknown): s is string => typeof s === 'string' && (slug(s, 32) || /^[a-z][a-z0-9-]{0,47}:[a-z0-9][a-z0-9_-]{0,127}$/.test(s))

export function validThemeRef(s: unknown): s is string {
  if (typeof s !== 'string') return false
  if (s.startsWith('app:')) return /^app:[a-z0-9][a-z0-9-]{1,40}$/.test(s)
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
    throw new Error(t('tx.bad_entity', { fn: 'state()', value: JSON.stringify(String(st).slice(0, 60)) }))
  }
  const nm = call('name')
  if (nm !== null) {
    if (validEntityId(nm)) return { kind: 'name', entity: nm }
    throw new Error(t('tx.bad_entity', { fn: 'name()', value: JSON.stringify(String(nm).slice(0, 60)) }))
  }
  const at = call('attr')
  if (at !== null) {
    const i = at.indexOf(',')
    if (i < 0) throw new Error(t('tx.attr_args', { fn: 'attr()', args: '(entity_id, attribute)' }))
    const e = at.slice(0, i).trim()
    const a = at.slice(i + 1).trim()
    if (validEntityId(e) && /^[a-z0-9_]{1,64}$/.test(a)) return { kind: 'attr', entity: e, attr: a }
    throw new Error(t('tx.attr_bad', { fn: 'attr()' }))
  }
  throw new Error(t('tx.source', { value: JSON.stringify(s.slice(0, 40)), list: 'state(), attr(), name()' }))
}

/** Parse the safe template subset; throws with a readable message. */
export function parseTemplate(text: string, maxLen = MAX_TEMPLATE_LEN): TemplatePart[] {
  if ([...text].length > maxLen) throw new Error(t('tx.too_long', { max: maxLen }))
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u0009\u000b-\u001f\u007f-\u009f]/.test(text)) throw new Error(t('tx.control'))
  if (['{%', '%}', '{#', '#}'].some((m) => text.includes(m))) throw new Error(t('tx.statements', { ph: '{{ … }}', stmt: '{% %}', cmt: '{# #}' }))
  const parts: TemplatePart[] = []
  let rest = text
  let count = 0
  for (;;) {
    const start = rest.indexOf('{{')
    if (start < 0) break
    if (rest.slice(0, start).includes('}}')) throw new Error(t('tx.unbalanced', { mark: '}}' }))
    if (start > 0) parts.push({ text: rest.slice(0, start) })
    const after = rest.slice(start + 2)
    const end = after.indexOf('}}')
    if (end < 0) throw new Error(t('tx.unclosed', { mark: '{{' }))
    const inner = after.slice(0, end).trim()
    if (inner.includes('{{')) throw new Error(t('tx.nested', { mark: '{{' }))
    if (++count > MAX_TEMPLATE_PLACEHOLDERS) throw new Error(t('tx.too_many', { max: MAX_TEMPLATE_PLACEHOLDERS }))
    const [src, ...filters] = inner.split('|').map((x) => x.trim())
    const source = parseSource(src ?? '')
    for (const f of filters) {
      if (['upper', 'lower', 'title'].includes(f)) continue
      if (/^round\(\s*[0-4]\s*\)$/.test(f)) continue
      throw new Error(t('tx.filter', { value: JSON.stringify(f.slice(0, 30)), list: 'round(0-4), upper, lower, title' }))
    }
    parts.push({ ph: { source, filters } })
    rest = after.slice(end + 2)
  }
  if (rest.includes('}}')) throw new Error(t('tx.unbalanced', { mark: '}}' }))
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
          if (Number.isFinite(n)) val = n.toLocaleString(locale.value, { maximumFractionDigits: Number(m[1]), minimumFractionDigits: Number(m[1]) })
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
  /** An error in the page's language. */
  bad(path: string, key: Key, args?: Record<string, string | number>) {
    this.err(path, t(key, args))
  }
}

// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/

function checkAction(v: V, path: string, a: unknown) {
  if (typeof a !== 'object' || !a || Array.isArray(a)) return v.bad(path, 'vx.object')
  const o = a as Record<string, unknown>
  for (const k of Object.keys(o)) if (!['label', 'subtitle', 'icon', 'service', 'target', 'data', 'confirm'].includes(k)) v.bad(path, 'vx.unknown_key', { key: JSON.stringify(k) })
  if (typeof o.label !== 'string' || !o.label.trim() || o.label.length > 40) v.bad(`${path}.label`, 'vx.text_len', { min: 1, max: 40 })
  if (o.subtitle !== undefined && !(typeof o.subtitle === 'string' && o.subtitle.trim() && [...o.subtitle].length <= MAX_ACTION_SUBTITLE_LEN && !CONTROL.test(o.subtitle)))
    v.bad(`${path}.subtitle`, 'vx.text_len', { min: 1, max: MAX_ACTION_SUBTITLE_LEN })
  if (!validService(o.service)) v.bad(`${path}.service`, 'dz.service', { example: 'light.turn_on' })
  const t = o.target as { entity_id?: unknown } | undefined
  const ids = t && Array.isArray(t.entity_id) ? t.entity_id : t?.entity_id !== undefined ? [t.entity_id] : []
  if (!t || !ids.length || ids.length > MAX_CARD_ENTITIES) v.bad(`${path}.target`, 'dz.target', { max: MAX_CARD_ENTITIES })
  ids.forEach((id, i) => validEntityId(id) || v.bad(`${path}.target.entity_id[${i}]`, 'vx.entity', { example: 'light.kitchen' }))
  if (o.data !== undefined) {
    if (typeof o.data !== 'object' || !o.data || Array.isArray(o.data)) v.bad(`${path}.data`, 'vx.object')
    else for (const [k, x] of Object.entries(o.data)) {
      if (TARGET_KEYS.includes(k)) {
        v.bad(`${path}.data.${k}`, 'dz.data_target', { field: 'target.entity_id' })
        continue
      }
      const ok = typeof x === 'string' ? x.length <= 200 : typeof x === 'number' ? Number.isFinite(x) : typeof x === 'boolean' || (Array.isArray(x) && x.length <= 4 && x.every((n) => typeof n === 'number'))
      if (!/^[a-z0-9_]{1,64}$/.test(k) || !ok) v.bad(`${path}.data.${k}`, 'dz.data_value')
    }
  }
  if (typeof o.service === 'string' && isSensitiveAction(o.service, ids.filter((x): x is string => typeof x === 'string')) && o.confirm !== true) v.bad(`${path}.confirm`, 'dz.confirm', { service: String(o.service), flag: 'confirm: true' })
}

const isObj = (x: unknown): x is Record<string, unknown> => typeof x === 'object' && x !== null && !Array.isArray(x)
const HHMM = /^([01]\d|2[0-3]):[0-5]\d$/
const validTimeZone = (s: unknown) => typeof s === 'string' && s.length <= 40 && /^[A-Za-z][A-Za-z0-9_+-]*(\/[A-Za-z0-9_+-]+){0,2}$/.test(s)

function checkCondition(v: V, path: string, c: unknown, depth: number) {
  if (!isObj(c)) return v.bad(path, 'vx.object')
  const kinds = ['state', 'numeric', 'screen', 'time', 'any'].filter((k) => k in c)
  if (kinds.length !== 1) return v.bad(path, 'dz.one_kind', { list: 'state, numeric, screen, time, any' })
  const kind = kinds[0]!
  const allowed: Record<string, string[]> = { state: ['state', 'is', 'not'], numeric: ['numeric', 'above', 'below'], screen: ['screen'], time: ['time'], any: ['any'] }
  for (const k of Object.keys(c)) if (!allowed[kind]!.includes(k)) v.bad(path, 'vx.unknown_key', { key: JSON.stringify(k) })
  if (kind === 'state') {
    if (!validEntityId(c.state)) v.bad(`${path}.state`, 'vx.entity', { example: 'light.kitchen' })
    if (c.is === undefined && c.not === undefined) v.bad(path, 'dz.either', { a: 'is', b: 'not' })
    for (const k of ['is', 'not'] as const) {
      const l = c[k]
      if (l !== undefined && (!Array.isArray(l) || !l.length || l.length > 8 || !l.every((s) => typeof s === 'string' && s.length >= 1 && s.length <= 64)))
        v.bad(`${path}.${k}`, 'dz.states', { max: 8 })
    }
  } else if (kind === 'numeric') {
    if (!validEntityId(c.numeric)) v.bad(`${path}.numeric`, 'vx.entity', { example: 'sensor.temperature' })
    if (c.above === undefined && c.below === undefined) v.bad(path, 'dz.either', { a: 'above', b: 'below' })
    for (const k of ['above', 'below'] as const) if (c[k] !== undefined && !(typeof c[k] === 'number' && Number.isFinite(c[k]))) v.bad(`${path}.${k}`, 'vx.number')
  } else if (kind === 'screen') {
    const l = c.screen
    if (!Array.isArray(l) || !l.length || l.length > 3 || new Set(l).size !== l.length || !l.every((s) => ['phone', 'tablet', 'desktop'].includes(s as string)))
      v.bad(`${path}.screen`, 'dz.some_of', { list: 'phone, tablet, desktop' })
  } else if (kind === 'time') {
    const t = c.time
    if (!isObj(t)) return v.bad(`${path}.time`, 'vx.object')
    for (const k of Object.keys(t)) if (!['after', 'before'].includes(k)) v.bad(`${path}.time`, 'vx.unknown_key', { key: JSON.stringify(k) })
    if (t.after === undefined && t.before === undefined) v.bad(`${path}.time`, 'dz.either', { a: 'after', b: 'before' })
    for (const k of ['after', 'before'] as const) if (t[k] !== undefined && !(typeof t[k] === 'string' && HHMM.test(t[k]))) v.bad(`${path}.time.${k}`, 'dz.time', { example: '07:30' })
  } else {
    if (depth > 0) return v.bad(`${path}.any`, 'dz.nested', { key: 'any' })
    const l = c.any
    if (!Array.isArray(l) || !l.length || l.length > MAX_CONDITIONS) return v.bad(`${path}.any`, 'dz.conditions', { max: MAX_CONDITIONS })
    l.forEach((x, i) => checkCondition(v, `${path}.any[${i}]`, x, depth + 1))
  }
}

function checkConditions(v: V, path: string, list: unknown) {
  if (!Array.isArray(list) || !list.length || list.length > MAX_CONDITIONS) return v.bad(path, 'dz.conditions', { max: MAX_CONDITIONS })
  list.forEach((c, i) => checkCondition(v, `${path}[${i}]`, c, 0))
}

function checkBadges(v: V, path: string, list: unknown) {
  if (!Array.isArray(list) || list.length > MAX_BADGES) return v.bad(path, 'dz.entities', { max: MAX_BADGES })
  list.forEach((e, i) => validEntityId(e) || v.bad(`${path}[${i}]`, 'vx.entity', { example: 'sensor.outdoor_temperature' }))
}

export const MAX_SUMMARY_IGNORE = 32

// The house summary headline's settings (dashboard_home.rs `summary`).
function checkSummary(v: V, s: unknown) {
  if (!isObj(s)) return v.bad('summary', 'vx.object')
  for (const k of Object.keys(s)) if (!['hidden', 'parts', 'ignore', 'inside', 'outside'].includes(k)) v.bad('summary', 'vx.unknown_key', { key: JSON.stringify(k) })
  if (s.hidden !== undefined && typeof s.hidden !== 'boolean') v.bad('summary.hidden', 'vx.bool')
  if (s.parts !== undefined) {
    if (!Array.isArray(s.parts)) v.bad('summary.parts', 'vx.list')
    else
      s.parts.forEach((p, i) => {
        if (!(SUMMARY_PARTS as readonly unknown[]).includes(p)) v.bad(`summary.parts[${i}]`, 'vx.one_of', { list: SUMMARY_PARTS.join(', ') })
        else if ((s.parts as unknown[]).indexOf(p) < i) v.bad(`summary.parts[${i}]`, 'vx.twice', { value: String(p) })
      })
  }
  if (s.ignore !== undefined) {
    if (!Array.isArray(s.ignore) || s.ignore.length > MAX_SUMMARY_IGNORE) v.bad('summary.ignore', 'dz.entities', { max: MAX_SUMMARY_IGNORE })
    else s.ignore.forEach((e, i) => validEntityId(e) || v.bad(`summary.ignore[${i}]`, 'vx.entity', { example: 'binary_sensor.dishwasher_door' }))
  }
  for (const k of ['inside', 'outside'] as const) if (s[k] !== undefined && !validEntityId(s[k])) v.bad(`summary.${k}`, 'vx.entity', { example: 'sensor.hall_temperature' })
}
function checkTap(v: V, path: string, t: unknown, card: Card) {
  if (!isObj(t)) return v.bad(path, 'vx.object')
  const keys: Record<string, string[]> = { none: [], 'more-info': ['entity'], toggle: [], navigate: ['dashboard'], call: ['call'] }
  const a = t.action
  if (typeof a !== 'string' || !(a in keys)) return v.bad(`${path}.action`, 'vx.one_of', { list: 'none, more-info, toggle, navigate, call' })
  for (const k of Object.keys(t)) if (k !== 'action' && !keys[a]!.includes(k)) v.bad(path, 'vx.unknown_key', { key: JSON.stringify(k) })
  if (a === 'more-info') {
    if (t.entity !== undefined && !validEntityId(t.entity)) v.bad(`${path}.entity`, 'vx.entity', { example: 'light.kitchen' })
    if (t.entity === undefined && !card.entity) v.bad(path, 'dz.more_info', { action: 'more-info' })
  } else if (a === 'toggle') {
    if (!card.entity || !TAP_TOGGLE_DOMAINS.includes(domainOf(card.entity))) v.bad(path, 'dz.toggle', { action: 'toggle', list: TAP_TOGGLE_DOMAINS.join(', ') })
  } else if (a === 'navigate') {
    if (!slug(t.dashboard, 40)) v.bad(`${path}.dashboard`, 'dz.dashboard_id')
  } else if (a === 'call') checkAction(v, `${path}.call`, t.call)
}

function checkOptions(v: V, path: string, o: Card) {
  const op = o.options as Record<string, unknown> | undefined
  if (op === undefined) return
  if (!isObj(op)) return v.bad(path, 'vx.object')
  for (const k of Object.keys(op)) if (!OPTION_KEYS[o.type].includes(k)) v.bad(path, 'dz.unknown_option', { key: JSON.stringify(k), type: String(o.type) })
  const choice = (k: string, list: readonly string[]) => op[k] !== undefined && !list.includes(op[k] as string) && v.bad(`${path}.${k}`, 'vx.one_of', { list: list.join(', ') })
  const int = (k: string, lo: number, hi: number) =>
    op[k] !== undefined && !(Number.isInteger(op[k]) && (op[k] as number) >= lo && (op[k] as number) <= hi) && v.bad(`${path}.${k}`, 'vx.whole', { min: lo, max: hi })
  const bool = (k: string) => op[k] !== undefined && typeof op[k] !== 'boolean' && v.bad(`${path}.${k}`, 'vx.bool')
  const text = (k: string, max: number) => op[k] !== undefined && !(typeof op[k] === 'string' && (op[k] as string).length <= max) && v.bad(`${path}.${k}`, 'vx.text_max', { max })
  const icon = (k: string) => op[k] !== undefined && !validIconName(op[k]) && v.bad(`${path}.${k}`, 'vx.icon')
  const colors = () => {
    const c = op.colors
    if (c === undefined) return
    if (!Array.isArray(c) || c.length > MAX_CARD_ENTITIES) return v.bad(`${path}.colors`, 'dz.colors', { max: MAX_CARD_ENTITIES })
    c.forEach((x, i) => (typeof x === 'string' && /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i.test(x.trim())) || v.bad(`${path}.colors[${i}]`, 'dz.color'))
  }
  switch (o.type) {
    case 'slider':
      choice('attribute', SLIDER_ATTRS)
      break
    case 'gauge':
      text('unit', 8)
      choice('style', METER_STYLES)
      choice('severity', SEVERITY_ENDS)
      for (const k of ['warn', 'danger']) if (op[k] !== undefined && !(typeof op[k] === 'number' && Math.abs(op[k] as number) <= 1e9)) v.bad(`${path}.${k}`, 'vx.number')
      if (op.color !== undefined && op.color !== ENTITY_COLOR && !normalizeHex(op.color, false)) v.bad(`${path}.color`, 'tz.hex', { example: '#1a2b3c' })
      break
    case 'chart':
      int('hours', 1, 168)
      choice('style', ['line', 'area', 'bar'])
      break
    case 'list':
      choice('filter', ['active', 'inactive', 'unavailable'])
      text('empty', 60)
      int('recent', 1, 10)
      break
    case 'value-text':
      choice('size', ['s', 'm', 'l'])
      break
    case 'image':
      choice('fit', ['cover', 'contain'])
      choice('camera_view', ['auto', 'live'])
      // Theme-pack artwork: an installed `asset:<id>`, or `assets/…` in a pack's own template. Never a URL.
      if (op.asset !== undefined && !validAssetRef(op.asset)) v.bad(`${path}.asset`, 'tz.asset', { dir: 'assets/…' })
      choice('layout', IMAGE_LAYOUTS)
      text('subtitle', MAX_SUBTITLE_LEN)
      if (op.chip !== undefined && !isPlainText(op.chip, MAX_CHIP_LEN)) v.bad(`${path}.chip`, 'tz.plain_text', { max: MAX_CHIP_LEN })
      icon('chip_icon')
      break
    case 'climate': {
      choice('combine', ['average', 'first'])
      const n = (k: string) => op[k] !== undefined && !(typeof op[k] === 'number' && Number.isFinite(op[k]) && (op[k] as number) >= -50 && (op[k] as number) <= 150) && v.bad(`${path}.${k}`, 'vx.number_range', { min: -50, max: 150 })
      n('comfort_low')
      n('comfort_high')
      if (typeof op.comfort_low === 'number' && typeof op.comfort_high === 'number' && op.comfort_low >= op.comfort_high) v.bad(`${path}.comfort_high`, 'dz.comfort_range')
      break
    }
    case 'mood': {
      const name = (s: unknown) => isPlainText(s, MAX_OPTION_LEN)
      for (const k of ['labels', 'icons'] as const) {
        const m = op[k]
        if (m === undefined) continue
        if (!isObj(m) || Object.keys(m).length > MAX_MOOD_OPTIONS) {
          v.bad(`${path}.${k}`, 'dz.mood_names', { max: MAX_MOOD_OPTIONS })
          continue
        }
        for (const [key, val] of Object.entries(m)) {
          if (!name(key)) v.bad(`${path}.${k}`, 'dz.mood_names', { max: MAX_MOOD_OPTIONS })
          else if (k === 'labels' ? !isPlainText(val, MAX_MOOD_LABEL_LEN) : !validIconName(val))
            k === 'labels' ? v.bad(`${path}.${k}.${key}`, 'tz.plain_text', { max: MAX_MOOD_LABEL_LEN }) : v.bad(`${path}.${k}.${key}`, 'vx.icon')
        }
      }
      const sh = op.show
      if (sh !== undefined && !(Array.isArray(sh) && sh.length >= 1 && sh.length <= MAX_MOOD_OPTIONS && sh.every(name) && new Set(sh).size === sh.length))
        v.bad(`${path}.show`, 'dz.mood_show', { max: MAX_MOOD_OPTIONS })
      break
    }
    case 'button-row':
      choice('layout', ACTION_LAYOUTS)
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
      if (!(typeof op.area === 'string' && /^[a-z0-9_]{1,64}$/.test(op.area))) v.bad(`${path}.area`, 'dz.area', { example: 'living_room' })
      break
    case 'weather':
      choice('forecast', ['daily', 'hourly', 'none'])
      int('days', 1, 7)
      break
    case 'markdown':
      break
    case 'code':
      if (op.card !== undefined && !(typeof op.card === 'string' && validCodeCardId(op.card))) v.bad(`${path}.card`, 'dz.code_card')
      if (op.config !== undefined && !(isObj(op.config) && new TextEncoder().encode(JSON.stringify(op.config)).length <= MAX_CODE_CONFIG))
        v.bad(`${path}.config`, 'dz.config', { size: MAX_CODE_CONFIG >> 10 })
      break
    case 'plugin':
      if (typeof op.plugin_id !== 'string' || op.plugin_id.length > 128 || !/^[a-z0-9_-]+(?:\.[a-z0-9_-]+)+$/.test(op.plugin_id)) v.bad(`${path}.plugin_id`, 'vx.required')
      if (typeof op.page_id !== 'string' || !/^[a-z0-9_-]{1,64}$/.test(op.page_id)) v.bad(`${path}.page_id`, 'vx.required')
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
      if (m !== undefined && (!Array.isArray(m) || !m.length || m.length > ALARM_MODES.length || new Set(m).size !== m.length || !m.every((x) => (ALARM_MODES as readonly string[]).includes(x as string))))
        v.bad(`${path}.modes`, 'dz.some_of', { list: 'home, away, night, vacation, custom_bypass' })
      break
    }
    case 'calendar':
      choice('view', ['month', 'week', 'day', 'list'])
      choice('week_start', ['sunday', 'monday', 'saturday'])
      int('day_start', 0, 12)
      int('day_end', 12, 24)
      colors()
      break
    case 'coming-up':
      int('days', 3, 14)
      int('months', 1, 12)
      int('long_hours', 1, 12)
      colors()
      break
    case 'slideshow':
      if (op.source !== undefined && !slug(op.source, 64)) v.bad(`${path}.source`, 'dz.source_id')
      int('interval', MIN_SLIDE_SECONDS, MAX_SLIDE_SECONDS)
      choice('order', SLIDE_ORDERS)
      choice('fit', ['cover', 'contain'])
      bool('crossfade')
      choice('caption', ['name', 'date', 'both'])
      choice('clock', ['time', 'date', 'both'])
      break
    case 'clock':
      choice('style', ['digital', 'analog'])
      bool('seconds')
      bool('date')
      if (op.time_zone !== undefined && !validTimeZone(op.time_zone)) v.bad(`${path}.time_zone`, 'dz.time_zone', { example: 'Europe/Paris' })
      break
    case 'floorplan':
      checkPlan(v, path, op)
      break
    case 'device':
      if (op.art !== undefined && !isArtKind(op.art)) v.bad(`${path}.art`, 'vx.one_of', { list: ART_KINDS.join(', ') })
      // The device's own picture from the library, in place of the drawing. Never a URL.
      if (op.asset !== undefined && !validAssetRef(op.asset)) v.bad(`${path}.asset`, 'tz.asset', { dir: 'assets/…' })
      choice('fit', ['cover', 'contain'])
      break
    case 'power-flow':
      for (const k of ['solar', 'grid', 'battery', 'battery_level', 'home'] as const)
        if (op[k] !== undefined && !(validEntityId(op[k]) && domainOf(op[k] as string) === 'sensor')) v.bad(`${path}.${k}`, 'vx.entity', { example: 'sensor.solar_power' })
      bool('invert_grid')
      bool('invert_battery')
      // A picture of the home in place of the drawing, and where each reading sits on it.
      if (op.asset !== undefined && !validAssetRef(op.asset)) v.bad(`${path}.asset`, 'tz.asset', { dir: 'assets/…' })
      if (op.spots !== undefined) {
        if (!isObj(op.spots)) v.bad(`${path}.spots`, 'vx.object')
        else
          for (const [k, p] of Object.entries(op.spots)) {
            if (!(SPOT_KEYS as readonly string[]).includes(k)) v.bad(`${path}.spots.${k}`, 'vx.one_of', { list: SPOT_KEYS.join(', ') })
            else if (!Array.isArray(p) || p.length !== 2 || !p.every((n) => typeof n === 'number' && Number.isFinite(n) && n >= 0 && n <= 1))
              v.bad(`${path}.spots.${k}`, 'vx.number_range', { min: 0, max: 1 })
          }
      }
      break
  }
}

/** A floor plan card's picture, devices and rooms (the Rust validator: dashboard_floorplan.rs). */
function checkPlan(v: V, path: string, op: Record<string, unknown>) {
  const frac = (x: unknown) => typeof x === 'number' && Number.isFinite(x) && x >= 0 && x <= 1
  const registryId = (x: unknown) => typeof x === 'string' && /^[a-z0-9_]{1,64}$/.test(x)
  const one = (at: string, o: Record<string, unknown>, k: string, list: readonly string[]) => {
    if (o[k] !== undefined && !list.includes(o[k] as string)) v.bad(`${at}.${k}`, 'vx.one_of', { list: list.join(', ') })
  }
  const within = (at: string, o: Record<string, unknown>, k: string, [min, max]: readonly [number, number]) => {
    const n = o[k]
    if (n !== undefined && !(typeof n === 'number' && Number.isFinite(n) && n >= min && n <= max)) v.bad(`${at}.${k}`, 'vx.number_range', { min, max })
  }
  /** A door, window, piece of furniture or a device's body: its kind, style and settings. */
  const element = (p: string, o: unknown, group: Group, spot: boolean) => {
    if (!isObj(o)) return v.bad(p, 'vx.object')
    if (spot) for (const k of ['x', 'y']) if (!frac(o[k])) v.bad(`${p}.${k}`, o[k] === undefined ? 'vx.required' : 'vx.number_range', { min: 0, max: 1 })
    for (const e of problemsOf(group, o, spot ? ['x', 'y'] : [])) {
      const at = `${p}.${e.key}`
      if (e.why === 'unknown') v.bad(p, 'vx.unknown_key', { key: JSON.stringify(e.key) })
      else if (e.why === 'required') v.bad(at, 'vx.required')
      else if (e.why === 'color') v.bad(at, 'tz.hex', { example: '#1a2b3c' })
      else if (e.why === 'of') v.bad(at, 'vx.one_of', { list: e.list.join(', ') })
      else if (e.why === 'whole' || e.why === 'number') v.bad(at, e.why === 'whole' ? 'vx.whole' : 'vx.number_range', { min: e.min, max: e.max })
    }
  }
  if (op.asset !== undefined && !validAssetRef(op.asset)) v.bad(`${path}.asset`, 'tz.asset', { dir: 'assets/…' })
  if (op.floor !== undefined && !registryId(op.floor)) v.bad(`${path}.floor`, 'dz.floor', { example: 'ground_floor' })
  if (op.image !== undefined && !(IMAGE_KINDS as readonly unknown[]).includes(op.image)) v.bad(`${path}.image`, 'vx.one_of', { list: IMAGE_KINDS.join(', ') })
  if (op.items !== undefined) {
    if (!Array.isArray(op.items) || op.items.length > MAX_PLAN_ITEMS) v.bad(`${path}.items`, 'dz.plan_items', { max: MAX_PLAN_ITEMS })
    else
      op.items.forEach((it, i) => {
        const p = `${path}.items[${i}]`
        if (!isObj(it)) return v.bad(p, 'vx.object')
        for (const k of Object.keys(it)) if (!['entity', 'x', 'y', 'label', 'show', 'icon', 'body', 'tap_action', 'hold_action'].includes(k)) v.bad(p, 'vx.unknown_key', { key: JSON.stringify(k) })
        if (it.entity === undefined) v.bad(`${p}.entity`, 'vx.required')
        else if (!validEntityId(it.entity)) v.bad(`${p}.entity`, 'vx.entity', { example: 'light.kitchen' })
        for (const k of ['x', 'y']) if (!frac(it[k])) v.bad(`${p}.${k}`, it[k] === undefined ? 'vx.required' : 'vx.number_range', { min: 0, max: 1 })
        if (it.label !== undefined && !isPlainText(it.label, MAX_ITEM_LABEL_LEN)) v.bad(`${p}.label`, 'tz.plain_text', { max: MAX_ITEM_LABEL_LEN })
        if (it.show !== undefined && !(ITEM_SHOWS as readonly unknown[]).includes(it.show)) v.bad(`${p}.show`, 'vx.one_of', { list: ITEM_SHOWS.join(', ') })
        if (it.icon !== undefined && !validIconName(it.icon)) v.bad(`${p}.icon`, 'vx.icon')
        if (it.body !== undefined) element(`${p}.body`, it.body, 'body', false)
        const entity = validEntityId(it.entity) ? it.entity : undefined
        for (const k of ['tap_action', 'hold_action'] as const) if (it[k] !== undefined) checkTap(v, `${p}.${k}`, it[k], { id: '', type: 'button', entity })
      })
  }
  if (op.rooms !== undefined) {
    if (!Array.isArray(op.rooms) || op.rooms.length > MAX_PLAN_ROOMS) v.bad(`${path}.rooms`, 'dz.plan_rooms', { max: MAX_PLAN_ROOMS })
    else
      op.rooms.forEach((r, i) => {
        const p = `${path}.rooms[${i}]`
        if (!isObj(r)) return v.bad(p, 'vx.object')
        for (const k of Object.keys(r)) if (!['area', 'points', 'curves', 'tint', 'material', 'open', 'wall_color', 'floor_color'].includes(k)) v.bad(p, 'vx.unknown_key', { key: JSON.stringify(k) })
        if (r.area === undefined) v.bad(`${p}.area`, 'vx.required')
        else if (!registryId(r.area)) v.bad(`${p}.area`, 'dz.area', { example: 'living_room' })
        const pts = r.points
        if (!Array.isArray(pts) || pts.length < 3 || pts.length > MAX_ROOM_POINTS) v.bad(`${p}.points`, 'dz.room_points', { min: 3, max: MAX_ROOM_POINTS })
        else pts.forEach((xy, j) => (Array.isArray(xy) && xy.length === 2 && frac(xy[0]) && frac(xy[1])) || v.bad(`${p}.points[${j}]`, 'dz.room_point'))
        if (r.tint !== undefined && !(ROOM_TINTS as readonly unknown[]).includes(r.tint)) v.bad(`${p}.tint`, 'vx.one_of', { list: ROOM_TINTS.join(', ') })
        one(p, r, 'material', ROOM_FLOORS)
        if (r.open !== undefined && typeof r.open !== 'boolean') v.bad(`${p}.open`, 'vx.bool')
        for (const k of ['wall_color', 'floor_color']) if (r[k] !== undefined && !normalizeHex(r[k], false)) v.bad(`${p}.${k}`, 'tz.hex', { example: '#1a2b3c' })
        if (r.curves !== undefined) {
          if (!Array.isArray(r.curves) || r.curves.length > (Array.isArray(pts) ? pts.length : 0)) v.bad(`${p}.curves`, 'dz.room_curves')
          else r.curves.forEach((c, j) => (typeof c === 'number' && Math.abs(c) <= MAX_CURVE) || v.bad(`${p}.curves[${j}]`, 'vx.number_range', { min: -MAX_CURVE, max: MAX_CURVE }))
        }
      })
  }
  // What the 3D view is made from: the plan's real width, its doors and windows, and its furniture.
  if (op.in_3d !== undefined && typeof op.in_3d !== 'boolean') v.bad(`${path}.in_3d`, 'vx.bool')
  within(path, op, 'width_m', PLAN_WIDTH_M)
  const placed = (key: string, max: number, message: 'dz.plan_openings' | 'dz.plan_furniture', group: Group) => {
    const list = op[key]
    if (list === undefined) return
    if (!Array.isArray(list) || list.length > max) return v.bad(`${path}.${key}`, message, { max })
    list.forEach((o, i) => element(`${path}.${key}[${i}]`, o, group, true))
  }
  placed('openings', MAX_OPENINGS, 'dz.plan_openings', 'opening')
  placed('furniture', MAX_FURNITURE, 'dz.plan_furniture', 'furniture')
}

/** The climate card's sensors; the mood card's options, labels and tiles. */
export const MAX_CHIP_LEN = 40
export const MAX_CLIMATE_SENSORS = 6
export const MAX_MOOD_OPTIONS = 12
export const MAX_MOOD_LABEL_LEN = 40
export const MAX_OPTION_LEN = 64
export const MAX_EYEBROW_LEN = 40
export const MAX_TAGLINE_LEN = 120
export const MOOD_SELECT_DOMAINS = ['select', 'input_select']
export const MOOD_ENTITY_DOMAINS = ['scene', 'script']

const NEEDS_ENTITY: CardType[] = ['tile', 'toggle', 'slider', 'gauge', 'image', 'weather', 'statistic', 'alarm-panel', 'todo', 'device']
const NEEDS_ENTITIES: CardType[] = ['chart', 'list', 'glance', 'logbook', 'map', 'calendar', 'coming-up', 'people']
/** Domains a card's `entities` may be in (types not listed take any). */
const LIST_DOMAINS: Partial<Record<CardType, string[]>> = { map: MAP_DOMAINS, calendar: ['calendar'], 'coming-up': ['calendar'], people: ['person'] }
/** Domains a card's `entity` may be in (types not listed take any). */
const ENTITY_DOMAINS: Partial<Record<CardType, string[]>> = {
  toggle: TOGGLE_DOMAINS,
  image: IMAGE_DOMAINS,
  gauge: GAUGE_DOMAINS,
  statistic: GAUGE_DOMAINS,
  weather: ['weather'],
  'alarm-panel': ['alarm_control_panel'],
  climate: ['climate'],
  mood: MOOD_SELECT_DOMAINS,
  todo: ['todo'],
}
const MAX_ENTITIES: Partial<Record<CardType, number>> = { chart: 6, image: 6, climate: MAX_CLIMATE_SENSORS, mood: MAX_MOOD_OPTIONS }

function checkCard(v: V, path: string, c: unknown, ids: Set<string>) {
  if (typeof c !== 'object' || !c || Array.isArray(c)) return v.bad(path, 'vx.object')
  const o = c as Card & Record<string, unknown>
  for (const k of Object.keys(o))
    if (!['id', 'type', 'w', 'h', 'title', 'entity', 'entities', 'options', 'actions', 'tap_action', 'hold_action', 'visible', 'theme_overrides'].includes(k)) v.bad(path, 'vx.unknown_key', { key: JSON.stringify(k) })
  if (!slug(o.id, 40)) v.bad(`${path}.id`, 'vx.id')
  else if (ids.has(o.id)) v.bad(`${path}.id`, 'dz.dup_card')
  else ids.add(o.id)
  if (!(CARD_TYPES as readonly string[]).includes(o.type)) return v.bad(`${path}.type`, 'vx.one_of', { list: CARD_TYPES.join(', ') })
  if (o.w !== undefined && !(Number.isInteger(o.w) && o.w >= 1 && o.w <= 12)) v.bad(`${path}.w`, 'vx.whole', { min: 1, max: 12 })
  if (o.h !== undefined && !(Number.isInteger(o.h) && o.h >= 1 && o.h <= 6)) v.bad(`${path}.h`, 'vx.whole', { min: 1, max: 6 })
  if (o.title !== undefined && (typeof o.title !== 'string' || o.title.length > 60)) v.bad(`${path}.title`, 'vx.text_len', { min: 0, max: 60 })
  if (o.entity === undefined) {
    // An image card showing theme-pack artwork needs no device.
    if (NEEDS_ENTITY.includes(o.type) && !(o.type === 'image' && isObj(o.options) && o.options.asset !== undefined)) v.bad(`${path}.entity`, 'vx.required')
  } else if (!validEntityId(o.entity)) v.bad(`${path}.entity`, 'vx.entity', { example: 'light.kitchen' })
  else {
    const d = domainOf(o.entity)
    const allowed = ENTITY_DOMAINS[o.type]
    if (allowed && !allowed.includes(d)) v.bad(`${path}.entity`, 'dz.cant_show', { type: String(o.type), domain: d })
  }
  const ents = o.entities ?? []
  if (o.entities !== undefined && (!Array.isArray(o.entities) || o.entities.length > MAX_CARD_ENTITIES)) v.bad(`${path}.entities`, 'dz.entities', { max: MAX_CARD_ENTITIES })
  else ents.forEach((e, i) => validEntityId(e) || v.bad(`${path}.entities[${i}]`, 'vx.entity', { example: 'light.kitchen' }))
  const listDomains = LIST_DOMAINS[o.type]
  if (listDomains) ents.forEach((e, i) => typeof e === 'string' && !listDomains.includes(domainOf(e)) && v.bad(`${path}.entities[${i}]`, 'dz.cant_show', { type: String(o.type), domain: domainOf(e) }))
  if (o.type === 'climate') {
    if (o.entity === undefined && !ents.length) v.bad(`${path}.entities`, 'dz.climate_needs')
    ents.forEach((e, i) => typeof e === 'string' && domainOf(e) !== 'sensor' && v.bad(`${path}.entities[${i}]`, 'dz.cant_show', { type: 'climate', domain: domainOf(e) }))
  }
  if (o.type === 'mood') {
    if (o.entity === undefined && !ents.length) v.bad(`${path}.entity`, 'dz.mood_needs')
    else if (o.entity !== undefined && ents.length) v.bad(`${path}.entities`, 'dz.mood_both')
    ents.forEach((e, i) => typeof e === 'string' && !MOOD_ENTITY_DOMAINS.includes(domainOf(e)) && v.bad(`${path}.entities[${i}]`, 'dz.cant_show', { type: 'mood', domain: domainOf(e) }))
  }
  if (NEEDS_ENTITIES.includes(o.type) && !ents.length) v.bad(`${path}.entities`, 'dz.needs_entity', { type: String(o.type) })
  const maxEnts = MAX_ENTITIES[o.type]
  if (maxEnts !== undefined && ents.length > maxEnts) v.bad(`${path}.entities`, 'dz.too_many_entities', { type: String(o.type), max: maxEnts })
  checkOptions(v, `${path}.options`, o)
  if (o.type === 'area' && o.options?.area === undefined) v.bad(`${path}.options.area`, 'vx.required')
  if (o.type === 'slideshow' && o.options?.source === undefined) v.bad(`${path}.options.source`, 'dz.slideshow_source')
  if (o.type === 'code' && o.options?.card === undefined) v.bad(`${path}.options.card`, 'vx.required')
  if (o.type === 'plugin' && (!o.options?.plugin_id || !o.options?.page_id)) v.bad(`${path}.options`, 'vx.required')
  if (o.type === 'markdown') {
    if (typeof o.options?.text !== 'string') v.bad(`${path}.options.text`, 'vx.required')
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
    if (!TAP_TYPES.includes(o.type)) v.bad(`${path}.${k}`, 'dz.own_controls', { type: String(o.type), list: TAP_TYPES.join(', ') })
    else checkTap(v, `${path}.${k}`, o[k], o)
  }
  if (o.visible !== undefined) checkConditions(v, `${path}.visible`, o.visible)
  if (o.type === 'value-text') {
    if (typeof o.options?.template !== 'string') v.bad(`${path}.options.template`, 'vx.required')
    else {
      try {
        parseTemplate(o.options.template)
      } catch (e) {
        v.err(`${path}.options.template`, (e as Error).message)
      }
    }
  }
  const acts = o.actions ?? []
  if (o.actions !== undefined && (!Array.isArray(o.actions) || o.actions.length > MAX_ACTIONS)) v.bad(`${path}.actions`, 'dz.actions', { max: MAX_ACTIONS })
  else acts.forEach((a, i) => checkAction(v, `${path}.actions[${i}]`, a))
  if (o.type === 'button-row' && !acts.length) v.bad(`${path}.actions`, 'dz.needs_action', { type: 'button-row' })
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
  if (size > MAX_DASHBOARD_BYTES) return { ok: false, errors: [`dashboard: ${t('vx.too_big', { size: MAX_DASHBOARD_BYTES >> 10 })}`] }
  if (typeof d !== 'object' || !d || Array.isArray(d)) return { ok: false, errors: [`dashboard: ${t('vx.object')}`] }
  const o = d as Dashboard & Record<string, unknown>
  for (const k of Object.keys(o)) if (!['format', 'id', 'title', 'title_mark', 'hero', 'summary', 'icon', 'theme', 'theme_overrides', 'columns', 'badges', 'sections', 'screen', 'generated'].includes(k)) v.bad('dashboard', 'vx.unknown_key', { key: JSON.stringify(k) })
  if (o.columns !== undefined && !(Number.isInteger(o.columns) && o.columns >= 1 && o.columns <= 4)) v.bad('columns', 'vx.whole', { min: 1, max: 4 })
  if (o.badges !== undefined) checkBadges(v, 'badges', o.badges)
  if (o.format !== 1) v.bad('format', 'vx.must_be', { value: 1 })
  if (!slug(o.id, 40)) v.bad('id', 'vx.id')
  if (typeof o.title !== 'string' || !o.title.trim() || o.title.length > 60) v.bad('title', 'vx.text_len', { min: 1, max: 60 })
  if (o.title_mark !== undefined && !isPlainText(o.title_mark, MAX_TITLE_MARK_LEN)) v.bad('title_mark', 'tz.plain_text', { max: MAX_TITLE_MARK_LEN })
  if (o.hero !== undefined) {
    if (!isObj(o.hero)) v.bad('hero', 'vx.object')
    else
      for (const [k, val] of Object.entries(o.hero)) {
        const max = k === 'eyebrow' ? MAX_EYEBROW_LEN : k === 'tagline' ? MAX_TAGLINE_LEN : 0
        if (!max) v.bad('hero', 'vx.unknown_key', { key: JSON.stringify(k) })
        else if (!isPlainText(val, max)) v.bad(`hero.${k}`, 'tz.plain_text', { max })
      }
  }
  if (o.summary !== undefined) checkSummary(v, o.summary)
  if (o.theme !== undefined && o.theme !== null && !validThemeRef(o.theme)) v.bad('theme', 'dz.theme')
  if (o.theme_overrides !== undefined) {
    const r = validateOverride(o.theme_overrides)
    if (!r.ok) v.errors.push(...r.errors)
  }
  if (!Array.isArray(o.sections) || o.sections.length > MAX_SECTIONS) v.bad('sections', 'dz.sections', { max: MAX_SECTIONS })
  else {
    const secIds = new Set<string>()
    const cardIds = new Set<string>()
    let total = 0
    o.sections.forEach((s, i) => {
      const p = `sections[${i}]`
      if (!slug(s.id, 40)) v.bad(`${p}.id`, 'vx.id')
      else if (secIds.has(s.id)) v.bad(`${p}.id`, 'dz.dup_section')
      else secIds.add(s.id)
      for (const k of Object.keys(s)) if (!['id', 'title', 'columns', 'span', 'icon', 'badges', 'visible', 'theme_overrides', 'cards'].includes(k)) v.bad(p, 'vx.unknown_key', { key: JSON.stringify(k) })
      if (s.icon !== undefined && !validIconName(s.icon)) v.bad(`${p}.icon`, 'vx.icon')
      if (s.badges !== undefined) checkBadges(v, `${p}.badges`, s.badges)
      if (s.columns !== undefined && !(Number.isInteger(s.columns) && s.columns >= 2 && s.columns <= 12)) v.bad(`${p}.columns`, 'vx.whole', { min: 2, max: 12 })
      if (s.span !== undefined && !(Number.isInteger(s.span) && s.span >= 1 && s.span <= 4)) v.bad(`${p}.span`, 'vx.whole', { min: 1, max: 4 })
      if (s.visible !== undefined) checkConditions(v, `${p}.visible`, s.visible)
      if (s.theme_overrides !== undefined) {
        const r = validateOverride(s.theme_overrides, `${p}.theme_overrides`)
        if (!r.ok) v.errors.push(...r.errors)
      }
      if (!Array.isArray(s.cards) || s.cards.length > MAX_CARDS_PER_SECTION) return v.bad(`${p}.cards`, 'dz.cards', { max: MAX_CARDS_PER_SECTION })
      total += s.cards.length
      s.cards.forEach((c, ci) => checkCard(v, `${p}.cards[${ci}]`, c, cardIds))
    })
    if (total > MAX_CARDS) v.bad('sections', 'dz.cards_total', { max: MAX_CARDS })
    if (o.screen !== undefined) {
      const sc = o.screen as unknown
      if (!isObj(sc) || Object.keys(sc).some((k) => k !== 'card') || typeof sc.card !== 'string' || !cardIds.has(sc.card)) v.bad('screen.card', 'dz.screen_card')
    }
  }
  return v.errors.length ? { ok: false, errors: v.errors } : { ok: true, value: o }
}

/** Services an alarm panel card can call. Every one is sensitive and confirmed first. */
export function alarmServices(c: Card): string[] {
  return [...(c.options?.modes ?? ['home', 'away']).map((m) => `alarm_control_panel.alarm_arm_${m}`), 'alarm_control_panel.alarm_disarm']
}

/** Services a mood card (choose an option, turn on a scene) or a thermostat climate card calls. None is sensitive. */
export function homeCardServices(c: Card): string[] {
  if (c.type === 'climate') return c.entity ? ['climate.set_temperature', 'climate.set_hvac_mode'] : []
  if (c.type !== 'mood') return []
  const out = c.entity ? [`${domainOf(c.entity)}.select_option`] : []
  for (const e of c.entities ?? []) if (!out.includes(`${domainOf(e)}.turn_on`)) out.push(`${domainOf(e)}.turn_on`)
  return out
}

/** The service-call actions a card carries: button-row actions and tap/hold calls (a floor
 *  plan's devices' too). */
export function cardCalls(c: Card): CardAction[] {
  const out = [...(c.actions ?? [])]
  const taps = [c.tap_action, c.hold_action, ...planItems(c).flatMap((i) => [i.tap_action, i.hold_action])]
  for (const t of taps) if (t?.action === 'call') out.push(t.call)
  return out
}

/** A floor plan card's devices (none for any other card). */
export const planItems = (c: Card) => (c.type === 'floorplan' ? (c.options?.items ?? []) : [])

/** What a to-do card does to its list (the Rust validator has the same list). */
export const TODO_SERVICES = ['todo.add_item', 'todo.update_item', 'todo.remove_item', 'todo.remove_completed_items', 'todo.move_item']

/** Every service a dashboard's cards can call: (service, sensitive). */
export function dashboardActions(d: Dashboard): { service: string; sensitive: boolean }[] {
  const out = new Map<string, boolean>()
  for (const s of d.sections)
    for (const c of s.cards) {
      for (const a of cardCalls(c)) out.set(a.service, (out.get(a.service) ?? false) || isSensitiveAction(a.service, a.target.entity_id))
      if (c.type === 'alarm-panel') for (const svc of alarmServices(c)) out.set(svc, true)
      if (c.type === 'todo') for (const svc of TODO_SERVICES) out.set(svc, out.get(svc) ?? false)
      for (const svc of homeCardServices(c)) out.set(svc, out.get(svc) ?? false)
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
  for (const i of planItems(c)) out.add(i.entity)
  for (const t of [c.tap_action, c.hold_action, ...planItems(c).flatMap((i) => [i.tap_action, i.hold_action])]) if (t?.action === 'more-info' && t.entity) out.add(t.entity)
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
  if (type === 'map' || type === 'code' || type === 'plugin') return { w: 2, h: 2 }
  if (type === 'calendar') return { w: 3, h: 4 }
  if (type === 'coming-up') return { w: 2, h: 4 }
  if (type === 'climate') return { w: 2, h: 3 }
  if (type === 'mood') return { w: 6, h: 1 }
  if (type === 'slideshow') return { w: 2, h: 2 }
  if (type === 'todo') return { w: 2, h: 3 }
  if (type === 'people') return { w: 2, h: 1 }
  if (type === 'floorplan') return { w: 4, h: 4 }
  if (type === 'device') return { w: 2, h: 1 }
  if (type === 'power-flow') return { w: 2, h: 2 }
  return { w: 1, h: 1 }
}

export function emptyAction(entity?: string): CardAction {
  const d = entity ? domainOf(entity) : 'light'
  return { label: t('dv.turn_off'), service: `${d}.turn_off`, target: { entity_id: entity ? [entity] : [] } }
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
