// Pure helpers for the automation editor: what each kind of block is called, which fields its
// form shows, a sentence describing it, where problems belong, and a line diff for reviews.

import type { IconName } from '@/components/icons'
import type { AutomationDoc, Block, Missing, Problem } from './types'
import { locale, t, type Key } from '@/i18n'
import { rtf } from '@/utils/time'
import { atEntries } from './timeAt'

export type Section = 'triggers' | 'conditions' | 'actions'

export type FieldType = 'entities' | 'text' | 'number' | 'duration' | 'select' | 'template' | 'json' | 'bool' | 'list'

export interface FieldSpec {
  /** Dotted path inside the block (`target.entity_id`). */
  key: string
  label: Key
  type: FieldType
  options?: readonly string[]
  /** Store numeric select values as numbers (for fields such as MQTT QoS). */
  numeric?: boolean
  defaultValue?: string
  /** An example value, shown as is. */
  placeholder?: string
  /** A placeholder in words, translated. */
  placeholderKey?: Key
  help?: Key
  /** The `<datalist>` that suggests values (see TargetDatalists.vue); entity fields have theirs. */
  datalist?: string
}

export interface KindSpec {
  kind: string
  label: Key
  icon: IconName
  fields: FieldSpec[]
  /** A new block of this kind. */
  blank: () => Block
  /** Its entry in news.ts while it's new: the menu that adds it points it out. */
  news?: string
}

const DURATION_HELP: Key = 'ak.h.duration'
const MODES = ['home', 'away', 'night', 'guests', 'vacation'] as const
const DEVICE_HELP: Key = 'ak.h.device'
export const DEVICE_TRIGGER_TYPES = ['turned_on', 'turned_off', 'changed_states', 'opened', 'closed', 'locked', 'unlocked'] as const
export const DEVICE_CONDITION_TYPES = ['is_on', 'is_off', 'is_open', 'is_closed', 'is_locked', 'is_unlocked'] as const
export const DEVICE_ACTION_TYPES = ['turn_on', 'turn_off', 'toggle', 'open', 'close', 'lock', 'unlock'] as const

function deviceFields(types: readonly string[], withFor: boolean): FieldSpec[] {
  const f: FieldSpec[] = [
    { key: 'device_id', label: 'ak.f.device', type: 'text', help: DEVICE_HELP },
    { key: 'entity_id', label: 'ak.f.entity', type: 'entities', placeholder: 'light.porch' },
    { key: 'type', label: 'ak.f.what', type: 'select', options: types },
  ]
  if (withFor) f.push({ key: 'for', label: 'ak.f.for_at_least', type: 'duration', help: DURATION_HELP })
  return f
}

export const TRIGGER_KINDS: KindSpec[] = [
  {
    kind: 'device_event', label: 'ak.t.device_event', icon: 'cpu',
    blank: () => ({ trigger: 'device', domain: 'mqtt', device_id: '', type: '', subtype: '' }),
    fields: [{ key: 'device_id', label: 'ak.f.device', type: 'text' }, { key: 'type', label: 'ak.f.what', type: 'text' }],
  },
  {
    kind: 'state', label: 'ak.t.state', icon: 'bolt', blank: () => ({ trigger: 'state', entity_id: '', to: '' }),
    fields: [
      { key: 'entity_id', label: 'ak.f.entity', type: 'entities', placeholder: 'binary_sensor.front_door' },
      { key: 'from', label: 'ak.f.from', type: 'text', placeholderKey: 'ak.p.any' },
      { key: 'to', label: 'ak.f.to', type: 'text', placeholderKey: 'ak.p.any' },
      { key: 'attribute', label: 'ak.f.attribute', type: 'text', placeholderKey: 'ak.p.state_itself' },
      { key: 'for', label: 'ak.f.for_at_least', type: 'duration', help: DURATION_HELP },
    ],
  },
  {
    kind: 'numeric_state', label: 'ak.t.numeric_state', icon: 'gauge', blank: () => ({ trigger: 'numeric_state', entity_id: '', above: 0 }),
    fields: [
      { key: 'entity_id', label: 'ak.f.entity', type: 'entities', placeholder: 'sensor.living_room_temperature' },
      { key: 'above', label: 'ak.f.above', type: 'number' },
      { key: 'below', label: 'ak.f.below', type: 'number' },
      { key: 'attribute', label: 'ak.f.attribute', type: 'text', placeholderKey: 'ak.p.state_itself' },
      { key: 'for', label: 'ak.f.for_at_least', type: 'duration', help: DURATION_HELP },
    ],
  },
  {
    kind: 'time', label: 'ak.t.time', icon: 'clock', news: 'entity-times', blank: () => ({ trigger: 'time', at: '07:00:00' }),
    fields: [{ key: 'at', label: 'ak.f.at', type: 'list', placeholder: '07:00:00', help: 'ak.h.times' }],
  },
  {
    kind: 'time_pattern', label: 'ak.t.time_pattern', icon: 'restart', blank: () => ({ trigger: 'time_pattern', minutes: '/15' }),
    fields: [
      { key: 'hours', label: 'ak.f.hours', type: 'text', placeholder: '*' },
      { key: 'minutes', label: 'ak.f.minutes', type: 'text', placeholder: '/15' },
      { key: 'seconds', label: 'ak.f.seconds', type: 'text', placeholder: '0' },
    ],
  },
  {
    kind: 'sun', label: 'ak.t.sun', icon: 'sun', blank: () => ({ trigger: 'sun', event: 'sunset', offset: '0' }),
    fields: [
      { key: 'event', label: 'ak.f.at', type: 'select', options: ['sunrise', 'sunset'] },
      { key: 'offset', label: 'ak.f.offset', type: 'text', placeholder: '-00:30:00', help: 'ak.h.offset' },
    ],
  },
  {
    kind: 'mode', label: 'ak.t.mode', icon: 'home', blank: () => ({ trigger: 'mode', to: 'away' }),
    fields: [
      { key: 'from', label: 'ak.f.from', type: 'select', options: ['', ...MODES] },
      { key: 'to', label: 'ak.f.to', type: 'select', options: ['', ...MODES] },
    ],
  },
  {
    kind: 'zone', label: 'ak.t.zone', icon: 'door', blank: () => ({ trigger: 'zone', entity_id: '', zone: 'zone.home', event: 'enter' }),
    fields: [
      { key: 'entity_id', label: 'ak.f.who', type: 'entities', placeholder: 'person.ann' },
      { key: 'event', label: 'ak.f.when_they', type: 'select', options: ['enter', 'leave'] },
      { key: 'zone', label: 'ak.f.zone', type: 'text', placeholder: 'zone.home' },
    ],
  },
  {
    kind: 'calendar', label: 'ak.t.calendar', icon: 'clock', blank: () => ({ trigger: 'calendar', entity_id: '', event: 'start', offset: '0' }),
    fields: [
      { key: 'entity_id', label: 'ak.f.calendar', type: 'text', placeholder: 'calendar.family' },
      { key: 'event', label: 'ak.f.when_an_event', type: 'select', options: ['start', 'end'] },
      { key: 'offset', label: 'ak.f.offset', type: 'text', placeholder: '-00:15:00', help: 'ak.h.offset' },
    ],
  },
  {
    kind: 'device', label: 'ak.t.device', icon: 'cpu', blank: () => ({ trigger: 'device', device_id: '', entity_id: '', type: 'turned_on' }),
    fields: deviceFields(DEVICE_TRIGGER_TYPES, true),
  },
  {
    kind: 'template', label: 'ak.t.template', icon: 'code', blank: () => ({ trigger: 'template', value_template: "{{ is_state('binary_sensor.front_door', 'on') }}" }),
    fields: [
      { key: 'value_template', label: 'ak.f.template', type: 'template' },
      { key: 'for', label: 'ak.f.for_at_least', type: 'duration', help: DURATION_HELP },
    ],
  },
  {
    kind: 'webhook', label: 'ak.t.webhook', icon: 'external', blank: () => ({ trigger: 'webhook', webhook_id: randomWebhookId(), allowed_methods: ['POST', 'PUT'], local_only: true }),
    fields: [
      { key: 'webhook_id', label: 'ak.f.webhook_id', type: 'text', help: 'ak.h.webhook' },
      { key: 'allowed_methods', label: 'ak.f.methods', type: 'list', placeholder: 'POST, PUT' },
      { key: 'local_only', label: 'ak.f.only_from_the_local_network', type: 'bool' },
    ],
  },
  {
    kind: 'event', label: 'ak.t.event', icon: 'sparkle', blank: () => ({ trigger: 'event', event_type: '' }),
    fields: [
      { key: 'event_type', label: 'ak.f.event_type', type: 'text', placeholder: 'doorbell_pressed' },
      { key: 'event_data', label: 'ak.f.with_data', type: 'json' },
    ],
  },
  {
    kind: 'mqtt', label: 'ak.t.mqtt', icon: 'mdi:lan', blank: () => ({ trigger: 'mqtt', topic: '' }),
    fields: [
      { key: 'topic', label: 'ak.f.mqtt_topic', type: 'text', placeholder: 'home/+/button', help: 'ak.h.mqtt_topic' },
      { key: 'payload', label: 'ak.f.mqtt_payload', type: 'text', help: 'ak.h.mqtt_payload' },
      { key: 'value_template', label: 'ak.f.template', type: 'template', help: 'ak.h.mqtt_template' },
      { key: 'qos', label: 'ak.f.mqtt_qos', type: 'select', options: ['0', '1', '2'], numeric: true, defaultValue: '0', help: 'ak.h.mqtt_qos' },
    ],
  },
  {
    kind: 'tag', label: 'ak.t.tag', icon: 'qr', blank: () => ({ trigger: 'tag', tag_id: '' }),
    fields: [
      { key: 'tag_id', label: 'ak.f.tag', type: 'list', placeholder: 'kitchen-door', help: 'ak.h.tags' },
      { key: 'device_id', label: 'ak.f.from_the_device', type: 'list', placeholderKey: 'ak.p.any_device', help: 'ak.h.tag_devices' },
    ],
  },
  {
    kind: 'conversation', label: 'ak.t.conversation', icon: 'speaker', news: 'conversation-trigger', blank: () => ({ trigger: 'conversation', command: [] }),
    fields: [
      {
        key: 'command', label: 'ak.f.sentences', type: 'list', placeholder: "good night, [it's] party time [in the {room}]",
        help: 'ak.h.sentences',
      },
    ],
  },
  {
    kind: 'persistent_notification', label: 'ak.t.notification', icon: 'bell', news: 'notes-in-app', blank: () => ({ trigger: 'persistent_notification', update_type: ['added'] }),
    fields: [
      { key: 'notification_id', label: 'ak.f.notification_id', type: 'text', placeholderKey: 'ak.p.any_notification' },
      { key: 'update_type', label: 'ak.f.update_type', type: 'list', placeholder: 'added, removed', help: 'ak.h.update_types' },
    ],
  },
]

export const CONDITION_KINDS: KindSpec[] = [
  {
    kind: 'state', label: 'ak.c.state', icon: 'bolt', blank: () => ({ condition: 'state', entity_id: '', state: '' }),
    fields: [
      { key: 'entity_id', label: 'ak.f.entity', type: 'entities' },
      { key: 'state', label: 'ak.f.is', type: 'list', placeholder: 'on' },
      { key: 'attribute', label: 'ak.f.attribute', type: 'text', placeholderKey: 'ak.p.state_itself' },
      { key: 'for', label: 'ak.f.for_at_least', type: 'duration', help: DURATION_HELP },
    ],
  },
  {
    kind: 'numeric_state', label: 'ak.c.numeric_state', icon: 'gauge', blank: () => ({ condition: 'numeric_state', entity_id: '', below: 0 }),
    fields: [
      { key: 'entity_id', label: 'ak.f.entity', type: 'entities' },
      { key: 'above', label: 'ak.f.above', type: 'number' },
      { key: 'below', label: 'ak.f.below', type: 'number' },
      { key: 'attribute', label: 'ak.f.attribute', type: 'text', placeholderKey: 'ak.p.state_itself' },
    ],
  },
  {
    kind: 'time', label: 'ak.c.time', icon: 'clock', blank: () => ({ condition: 'time', after: '22:00:00', before: '06:00:00' }),
    fields: [
      { key: 'after', label: 'ak.f.after', type: 'text', placeholder: '22:00:00' },
      { key: 'before', label: 'ak.f.before', type: 'text', placeholder: '06:00:00' },
      { key: 'weekday', label: 'ak.f.on', type: 'list', placeholder: 'mon, tue, wed' },
    ],
  },
  {
    kind: 'sun', label: 'ak.c.sun', icon: 'sun', blank: () => ({ condition: 'sun', after: 'sunset' }),
    fields: [
      { key: 'after', label: 'ak.f.after', type: 'select', options: ['', 'sunrise', 'sunset'] },
      { key: 'before', label: 'ak.f.before', type: 'select', options: ['', 'sunrise', 'sunset'] },
    ],
  },
  {
    kind: 'mode', label: 'ak.c.mode', icon: 'home', blank: () => ({ condition: 'mode', mode: ['home'] }),
    fields: [{ key: 'mode', label: 'ak.f.mode_is', type: 'list', placeholder: 'home, guests' }],
  },
  {
    kind: 'zone', label: 'ak.c.zone', icon: 'door', blank: () => ({ condition: 'zone', entity_id: '', zone: 'zone.home' }),
    fields: [
      { key: 'entity_id', label: 'ak.f.who', type: 'entities', placeholder: 'person.ann' },
      { key: 'zone', label: 'ak.f.is_in', type: 'list', placeholder: 'zone.home' },
    ],
  },
  {
    kind: 'device', label: 'ak.c.device', icon: 'cpu', blank: () => ({ condition: 'device', device_id: '', entity_id: '', type: 'is_on' }),
    fields: deviceFields(DEVICE_CONDITION_TYPES, true),
  },
  {
    kind: 'template', label: 'ak.c.template', icon: 'code', blank: () => ({ condition: 'template', value_template: '{{ true }}' }),
    fields: [{ key: 'value_template', label: 'ak.f.template', type: 'template' }],
  },
  { kind: 'and', label: 'ak.c.and', icon: 'list', blank: () => ({ condition: 'and', conditions: [] }), fields: [{ key: 'conditions', label: 'ak.f.conditions', type: 'json' }] },
  { kind: 'or', label: 'ak.c.or', icon: 'list', blank: () => ({ condition: 'or', conditions: [] }), fields: [{ key: 'conditions', label: 'ak.f.conditions', type: 'json' }] },
  { kind: 'not', label: 'ak.c.not', icon: 'list', blank: () => ({ condition: 'not', conditions: [] }), fields: [{ key: 'conditions', label: 'ak.f.conditions', type: 'json' }] },
]

export const ACTION_KINDS: KindSpec[] = [
  {
    kind: 'action', label: 'ak.a.action', icon: 'power', blank: () => ({ action: 'light.turn_on', target: { entity_id: '' }, data: {} }),
    fields: [
      { key: 'action', label: 'ak.f.action', type: 'text', placeholder: 'light.turn_on' },
      { key: 'target.entity_id', label: 'ak.f.on', type: 'entities' },
      { key: 'target.area_id', label: 'ak.f.in_areas', type: 'list', datalist: 'runewatt-area-ids', placeholder: 'kitchen' },
      { key: 'target.floor_id', label: 'ak.f.on_floors', type: 'list', datalist: 'runewatt-floor-ids', placeholder: 'upstairs' },
      { key: 'target.label_id', label: 'ak.f.with_labels', type: 'list', datalist: 'runewatt-label-ids', help: 'ak.h.targets' },
      { key: 'data', label: 'ak.f.with', type: 'json' },
    ],
    news: 'floors-labels',
  },
  { kind: 'scene', label: 'ak.a.scene', icon: 'palette', blank: () => ({ scene: '' }), fields: [{ key: 'scene', label: 'ak.f.scene', type: 'entities', placeholder: 'scene.movie_night' }] },
  { kind: 'device', label: 'ak.a.device', icon: 'cpu', blank: () => ({ device_id: '', entity_id: '', type: 'turn_on' }), fields: deviceFields(DEVICE_ACTION_TYPES, false) },
  { kind: 'set_mode', label: 'ak.a.set_mode', icon: 'home', blank: () => ({ set_mode: 'away' }), fields: [{ key: 'set_mode', label: 'ak.f.mode', type: 'select', options: MODES }] },
  { kind: 'delay', label: 'ak.a.delay', icon: 'clock', blank: () => ({ delay: '00:01:00' }), fields: [{ key: 'delay', label: 'ak.f.for', type: 'duration', help: DURATION_HELP }] },
  {
    kind: 'wait_template', label: 'ak.a.wait_template', icon: 'code', blank: () => ({ wait_template: "{{ is_state('binary_sensor.front_door', 'off') }}", timeout: '00:10:00', continue_on_timeout: true }),
    fields: [
      { key: 'wait_template', label: 'ak.f.until', type: 'template' },
      { key: 'timeout', label: 'ak.f.give_up_after', type: 'duration', help: DURATION_HELP },
      { key: 'continue_on_timeout', label: 'ak.f.carry_on_after_giving_up', type: 'bool' },
    ],
  },
  {
    kind: 'event', label: 'ak.a.event', icon: 'sparkle', blank: () => ({ event: 'my_event', event_data: {} }),
    fields: [
      { key: 'event', label: 'ak.f.event_type', type: 'text' },
      { key: 'event_data', label: 'ak.f.with_data', type: 'json' },
    ],
  },
  { kind: 'condition', label: 'ak.a.condition', icon: 'shield', blank: () => ({ condition: 'template', value_template: '{{ true }}' }), fields: [] },
  { kind: 'variables', label: 'ak.a.variables', icon: 'type', blank: () => ({ variables: { name: 'value' } }), fields: [{ key: 'variables', label: 'ak.f.variables', type: 'json' }] },
  { kind: 'choose', label: 'ak.a.choose', icon: 'more', blank: () => ({ choose: [{ conditions: [], sequence: [] }], default: [] }), fields: [] },
  { kind: 'if', label: 'ak.a.if', icon: 'more', blank: () => ({ if: [], then: [], else: [] }), fields: [] },
  { kind: 'repeat', label: 'ak.a.repeat', icon: 'restart', blank: () => ({ repeat: { count: 2, sequence: [] } }), fields: [] },
  { kind: 'parallel', label: 'ak.a.parallel', icon: 'grid', blank: () => ({ parallel: [] }), fields: [] },
  { kind: 'stop', label: 'ak.a.stop', icon: 'stop', blank: () => ({ stop: 'Done' }), fields: [{ key: 'stop', label: 'ak.f.why', type: 'text' }] },
  {
    kind: 'set_conversation_response', label: 'ak.a.set_conversation_response', icon: 'speaker', news: 'conversation-trigger', blank: () => ({ set_conversation_response: 'Done.' }),
    fields: [{ key: 'set_conversation_response', label: 'ak.f.answer', type: 'template', help: 'ak.h.answer' }],
  },
]

const ACTION_KEYS = ['action', 'set_mode', 'delay', 'wait_template', 'wait_for_trigger', 'event', 'condition', 'variables', 'choose', 'if', 'repeat', 'parallel', 'sequence', 'stop', 'scene', 'set_conversation_response']

export function kindsFor(section: Section): KindSpec[] {
  return section === 'triggers' ? TRIGGER_KINDS : section === 'conditions' ? CONDITION_KINDS : ACTION_KINDS
}

/** The kind of a block: `trigger`/`condition`, or for actions the key that says what it does. */
export function kindOf(section: Section, b: Block): string {
  if (section === 'triggers') {
    const kind = String(b.trigger ?? b.platform ?? '')
    return kind === 'device' && ('subtype' in b || b.domain === 'mqtt') ? 'device_event' : kind
  }
  if (section === 'conditions') return String(b.condition ?? '')
  if (typeof b.action === 'string') return 'action'
  if (typeof b.service === 'string') return 'action'
  return ACTION_KEYS.find((k) => k in b) ?? ('device_id' in b ? 'device' : '')
}

export function specFor(section: Section, b: Block): KindSpec | undefined {
  const k = kindOf(section, b)
  return kindsFor(section).find((s) => s.kind === k)
}

// ------------------------------------------------------------------ values

export function getPath(b: Block, key: string): unknown {
  let cur: unknown = b
  for (const part of key.split('.')) {
    if (!cur || typeof cur !== 'object' || Array.isArray(cur)) return undefined
    cur = (cur as Record<string, unknown>)[part]
  }
  return cur
}

/** A copy of `b` with `key` set (`undefined` removes it, and empty parent objects with it). */
export function setPath(b: Block, key: string, value: unknown): Block {
  const [head, ...rest] = key.split('.')
  const out: Block = { ...b }
  if (!rest.length) {
    if (value === undefined) delete out[head!]
    else out[head!] = value
    return out
  }
  const child = out[head!] && typeof out[head!] === 'object' && !Array.isArray(out[head!]) ? (out[head!] as Block) : {}
  const next = setPath(child, rest.join('.'), value)
  if (Object.keys(next).length === 0) delete out[head!]
  else out[head!] = next
  return out
}

/** `a, b` ↔ a string (one) or a list (several). */
export function fromList(text: string): string | string[] | undefined {
  const parts = text.split(',').map((s) => s.trim()).filter(Boolean)
  if (!parts.length) return undefined
  return parts.length === 1 ? parts[0] : parts
}

export function toList(v: unknown): string {
  if (Array.isArray(v)) return v.map(String).join(', ')
  if (v === undefined || v === null) return ''
  return String(v)
}

/** A duration as HA writes it: number of seconds, `HH:MM:SS`, or `{hours, minutes, seconds}`. */
export function formatDuration(v: unknown): string {
  if (v === undefined || v === null || v === '') return ''
  if (typeof v === 'number') return humanSeconds(v)
  if (typeof v === 'string') {
    if (v.includes('{{')) return v
    const m = /^(\d+):(\d{1,2})(?::(\d{1,2}(?:\.\d+)?))?$/.exec(v.trim())
    if (m) return humanSeconds(Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3] ?? 0))
    if (/^\d+(\.\d+)?$/.test(v.trim())) return humanSeconds(Number(v))
    return v
  }
  if (typeof v === 'object') {
    const o = v as Record<string, number>
    return humanSeconds((o.days ?? 0) * 86400 + (o.hours ?? 0) * 3600 + (o.minutes ?? 0) * 60 + (o.seconds ?? 0) + (o.milliseconds ?? 0) / 1000)
  }
  return String(v)
}

export function humanSeconds(total: number): string {
  if (!Number.isFinite(total)) return String(total)
  const num = (n: number) => n.toLocaleString(locale.value, { maximumFractionDigits: 1 })
  if (total < 60) return t('as.u_s', { n: num(total) })
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const s = Math.round(total % 60)
  const parts = [h ? t('as.u_h', { n: num(h) }) : '', m ? t('as.u_min', { n: num(m) }) : '', s ? t('as.u_s', { n: num(s) }) : ''].filter(Boolean)
  return parts.join(' ')
}

/** Text typed into a duration field, back to a value (`90` → 90, `00:01:30` stays a string). */
export function parseDuration(text: string): number | string | undefined {
  const t = text.trim()
  if (!t) return undefined
  if (/^\d+(\.\d+)?$/.test(t)) return Number(t)
  return t
}

export function durationText(v: unknown): string {
  if (v === undefined || v === null) return ''
  if (typeof v === 'object') {
    const o = v as Record<string, number>
    const secs = (o.hours ?? 0) * 3600 + (o.minutes ?? 0) * 60 + (o.seconds ?? 0)
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${pad(Math.floor(secs / 3600))}:${pad(Math.floor((secs % 3600) / 60))}:${pad(secs % 60)}`
  }
  return String(v)
}

// ------------------------------------------------------------------ sentences

export type NameOf = (entityId: string) => string

const isTemplate = (v: unknown) => typeof v === 'string' && v.includes('{{')

/** A sentence from `key`, with the gap an empty optional part leaves closed up. */
function say(key: Key, args?: Record<string, string | number>): string {
  return t(key, args).replace(/ {2,}/g, ' ').trim()
}

const joined = (xs: string[], type: 'conjunction' | 'disjunction') =>
  xs.length <= 1 ? (xs[0] ?? '') : new Intl.ListFormat(locale.value, { type }).format(xs)
const orList = (xs: string[]) => joined(xs, 'disjunction')
const andList = (xs: string[]) => joined(xs, 'conjunction')
const count = (v: unknown) => (Array.isArray(v) ? v.length : 0)

/** Lowercase the first letter where a sentence carries on (not in German, where nouns keep it). */
const lower = (s: string) => (locale.value === 'de' ? s : s.replace(/^./, (c) => c.toLocaleLowerCase(locale.value)))

function names(v: unknown, name: NameOf): string {
  const ids = Array.isArray(v) ? v.map(String) : typeof v === 'string' && v ? v.split(',').map((s) => s.trim()) : []
  if (!ids.length) return t('as.something')
  if (ids.some(isTemplate)) return t('as.by_template')
  const shown = ids.slice(0, 3).map(name)
  return ids.length > 3 ? t('as.and_more', { list: shown.join(', '), count: ids.length - 3 }) : orList(shown)
}

const quote = (x: unknown) => t('as.q', { text: String(x) })
const q = (v: unknown) => (Array.isArray(v) ? orList(v.map(quote)) : quote(v))

const word = (map: Record<string, Key>, v: unknown) => {
  const k = map[String(v)]
  return k ? t(k) : String(v)
}
const MODE_WORDS: Record<string, Key> = { home: 'as.m_home', away: 'as.m_away', night: 'as.m_night', guests: 'as.m_guests', vacation: 'as.m_vacation' }
const SUN_WORDS: Record<string, Key> = { sunrise: 'as.sunrise', sunset: 'as.sunset' }
const modeWord = (v: unknown) => word(MODE_WORDS, v)

const OPTION_WORDS: Record<string, Key> = {
  sunrise: 'as.o_sunrise', sunset: 'as.o_sunset', enter: 'as.o_enter', leave: 'as.o_leave', start: 'as.o_start', end: 'as.o_end',
  home: 'ce.mode_home', away: 'ce.mode_away', night: 'ce.mode_night', guests: 'atc.guests', vacation: 'ce.mode_vacation',
}
/** A select option in words (the value itself is stored as is). */
export function optionLabel(o: string): string {
  return OPTION_WORDS[o] ? t(OPTION_WORDS[o]) : DEVICE_WORDS[o] ? t(DEVICE_WORDS[o]) : o
}

const forPart = (v: unknown) => (v === undefined || v === null || v === '' || v === 0 ? '' : t('as.for', { d: formatDuration(v) }))
const subject = (b: Block, name: NameOf) =>
  b.attribute ? t('as.attr_of', { attr: String(b.attribute), what: names(b.entity_id, name) }) : names(b.entity_id, name)
const range = (b: Block) =>
  andList([b.above !== undefined ? t('as.above', { v: String(b.above) }) : '', b.below !== undefined ? t('as.below', { v: String(b.below) }) : ''].filter(Boolean))
const between = (b: Block, show: (v: unknown) => string) =>
  andList([b.after ? t('as.after', { v: show(b.after) }) : '', b.before ? t('as.before', { v: show(b.before) }) : ''].filter(Boolean))
function offsetPart(o: unknown): string {
  if (!o || o === '0') return ''
  const d = formatDuration(String(o).replace(/^[-+]/, ''))
  return String(o).startsWith('-') ? t('as.off_before', { d }) : t('as.off_after', { d })
}

const DAYS = ['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun']
/** `mon, tue` in the language's own short day names (1 January 2024 was a Monday). */
function weekdays(v: unknown): string {
  const f = new Intl.DateTimeFormat(locale.value, { weekday: 'short' })
  return andList(toList(v).split(', ').filter(Boolean).map((d) => (DAYS.includes(d) ? f.format(new Date(2024, 0, 1 + DAYS.indexOf(d))) : d)))
}

const NOTE_WORDS: Record<string, Key> = { added: 'as.n_added', updated: 'as.n_updated', removed: 'as.n_removed' }

export function describeTrigger(b: Block, name: NameOf): string {
  const dur = forPart(b.for)
  switch (kindOf('triggers', b)) {
    case 'state': {
      const from = b.from !== undefined && b.from !== '' ? t('as.from', { v: q(b.from) }) : ''
      const to = b.to !== undefined && b.to !== '' && b.to !== null ? t('as.to', { v: q(b.to) }) : ''
      return say('as.t_state', { what: subject(b, name), from, to, for: dur })
    }
    case 'numeric_state': return say('as.t_numeric', { what: subject(b, name), range: range(b) || t('as.somewhere'), for: dur })
    case 'time': {
      const times = atEntries(b.at).map((e) =>
        e.kind === 'time' ? e.time : say('as.time_in', { name: e.entity_id ? name(e.entity_id) : t('as.something'), offset: offsetPart(e.offset) }),
      )
      return say('as.t_time', { times: orList(times.filter(Boolean)) || t('as.a_time') })
    }
    case 'time_pattern': {
      const p = [
        b.hours !== undefined ? t('as.tp_hours', { v: String(b.hours) }) : '',
        b.minutes !== undefined ? t('as.tp_minutes', { v: String(b.minutes) }) : '',
        b.seconds !== undefined ? t('as.tp_seconds', { v: String(b.seconds) }) : '',
      ].filter(Boolean)
      return say('as.t_pattern', { pattern: p.join(', ') || t('as.every_second') })
    }
    case 'sun': return say('as.t_sun', { event: word(SUN_WORDS, b.event ?? 'sunset'), offset: offsetPart(b.offset) })
    case 'mode':
      return say('as.t_mode', { from: b.from ? t('as.from', { v: modeWord(b.from) }) : '', to: b.to ? t('as.to', { v: modeWord(b.to) }) : '' })
    case 'zone': return say(b.event === 'leave' ? 'as.t_leave' : 'as.t_arrive', { who: names(b.entity_id, name), zone: names(b.zone, name) })
    case 'calendar': return say(b.event === 'end' ? 'as.t_cal_end' : 'as.t_cal_start', { cal: names(b.entity_id, name), offset: offsetPart(b.offset) })
    case 'device': return say('as.t_device', { what: names(b.entity_id, name), does: deviceWords(b.type), for: dur })
    case 'device_event': return say('as.t_device_event', { subtype: String(b.subtype ?? '').replaceAll('_', ' '), type: String(b.type ?? '').replaceAll('_', ' ') })
    case 'template': return say('as.t_template', { for: dur })
    case 'webhook': return say('as.t_webhook', { id: String(b.webhook_id ?? '').slice(0, 8), anywhere: b.local_only === false ? t('as.anywhere') : '' })
    case 'event': return b.event_type ? say('as.t_event', { event: String(b.event_type) }) : t('as.t_event_any')
    case 'mqtt': return say('as.t_mqtt', { topic: String(b.topic || '…') })
    case 'tag': {
      const tags = toList(b.tag_id).split(', ').filter(Boolean)
      const by = b.device_id ? t('as.by_device') : ''
      return tags.length ? say('as.t_tag', { tags: orList(tags.map(quote)), by }) : say('as.t_tag_any', { by })
    }
    case 'conversation': {
      const said = toList(b.command).split(', ').filter(Boolean)
      return said.length ? say('as.t_says', { said: orList(said.map(quote)) }) : t('as.t_says_any')
    }
    case 'persistent_notification': {
      const kinds = toList(b.update_type).split(', ').filter(Boolean)
      const how = orList((kinds.length ? kinds : ['added', 'updated', 'removed']).map((k) => word(NOTE_WORDS, k)))
      return b.notification_id ? say('as.t_note', { id: quote(String(b.notification_id)), how }) : say('as.t_note_any', { how })
    }
    default: return say('as.t_other', { kind: kindOf('triggers', b) || t('as.something') })
  }
}

export function describeCondition(b: Block, name: NameOf): string {
  if (typeof b === 'string') return t('as.c_template')
  switch (kindOf('conditions', b)) {
    case 'state': return say('as.c_state', { what: subject(b, name), state: q(b.state ?? ''), for: forPart(b.for) })
    case 'numeric_state': return say('as.c_numeric', { what: names(b.entity_id, name), range: range(b) })
    case 'time':
      return say('as.c_time', { when: between(b, String) || t('as.any_time'), days: b.weekday ? t('as.on_days', { days: weekdays(b.weekday) }) : '' })
    case 'sun': return say('as.c_time', { when: between(b, (v) => word(SUN_WORDS, v)) || t('as.any_time'), days: '' })
    case 'mode': {
      const modes = toList(b.mode).split(', ').filter(Boolean)
      return modes.length ? say('as.c_mode', { modes: orList(modes.map(modeWord)) }) : t('as.c_mode_any')
    }
    case 'zone': return say('as.c_zone', { who: names(b.entity_id, name), zone: names(b.zone, name) })
    case 'device': return say('as.c_device', { what: names(b.entity_id, name), does: deviceWords(b.type), for: forPart(b.for) })
    case 'template': return t('as.c_template')
    case 'and': return t('as.c_and', { count: count(b.conditions) })
    case 'or': return t('as.c_or', { count: count(b.conditions) })
    case 'not': return t('as.c_not', { count: count(b.conditions) })
    case 'trigger': return t('as.c_trigger', { id: toList(b.id) })
    default: return kindOf('conditions', b) || t('as.a_condition')
  }
}

const DEVICE_WORDS: Record<string, Key> = {
  turned_on: 'as.d_turned_on', turned_off: 'as.d_turned_off', changed_states: 'as.d_changed_states', opened: 'as.d_opened', closed: 'as.d_closed',
  locked: 'as.d_locked', unlocked: 'as.d_unlocked', is_on: 'as.d_is_on', is_off: 'as.d_is_off',
}
/** `turned_on` → "turns on", `is_locked` → "is locked". */
function deviceWords(type: unknown): string {
  const s = String(type ?? '')
  return DEVICE_WORDS[s] ? t(DEVICE_WORDS[s]) : s.replace(/_/g, ' ') || t('as.d_something')
}

const DEVICE_ACTIONS: Record<string, Key> = { turn_on: 'as.da_turn_on', turn_off: 'as.da_turn_off', toggle: 'as.da_toggle', lock: 'as.da_lock', unlock: 'as.da_unlock' }

export function describeAction(b: Block, name: NameOf): string {
  switch (kindOf('actions', b)) {
    case 'action': {
      const svc = String(b.action ?? b.service ?? '')
      if (isTemplate(svc)) return t('as.a_by_template')
      const target = getPath(b, 'target.entity_id') ?? getPath(b, 'entity_id') ?? getPath(b, 'data.entity_id')
      if (svc === 'persistent_notification.create' || svc.startsWith('notify.')) {
        const text = getPath(b, 'data.title') ?? getPath(b, 'data.message')
        return typeof text === 'string' && text && !isTemplate(text) ? t('as.a_notify', { text: quote(text) }) : t('as.a_notify_plain')
      }
      if (svc === 'select.select_option' && toList(target) === 'select.home_mode') return t('as.a_set_mode', { mode: modeWord(getPath(b, 'data.option')) })
      const area = toList(getPath(b, 'target.area_id'))
      const floor = toList(getPath(b, 'target.floor_id'))
      const label = toList(getPath(b, 'target.label_id'))
      const indirect = !!(area || floor || label)
      const where = [
        target !== undefined && (toList(target) || !indirect) ? t('as.on_target', { what: names(target, name) }) : '',
        area ? t('as.in_area', { areas: area }) : '',
        floor ? t('as.on_floor', { floors: floor }) : '',
        label ? t('as.with_label', { labels: label }) : '',
      ].filter(Boolean)
      return say('as.a_call', { verb: verb(svc), where: andList(where) })
    }
    case 'set_mode': return t('as.a_set_mode', { mode: modeWord(b.set_mode) })
    case 'delay': return t('as.a_delay', { d: formatDuration(b.delay) })
    case 'wait_template': return say('as.a_wait_template', { timeout: b.timeout ? t('as.up_to', { d: formatDuration(b.timeout) }) : '' })
    case 'wait_for_trigger': return t('as.a_wait_trigger')
    case 'event': return t('as.a_event', { event: String(b.event) })
    case 'condition': return t('as.a_continue', { cond: lower(describeCondition(b, name)) })
    case 'variables': {
      const keys = Object.keys((b.variables as object) ?? {})
      return keys.length ? t('as.a_variables', { names: keys.join(', ') }) : t('ak.a.variables')
    }
    case 'choose': {
      const opts = Array.isArray(b.choose) ? (b.choose as Block[]) : []
      const withDefault = Array.isArray(b.default) && b.default.length > 0
      if (opts.length === 1 || opts.length === 2) {
        const parts = opts.map((o, i) => t(i ? 'as.else_if' : 'as.if', { cond: conditionsText(o.conditions, name), then: actionsText(o.sequence, name) }))
        if (withDefault) parts.push(t('as.otherwise', { then: lower(actionsText(b.default, name)) }))
        return parts.join('; ')
      }
      return t(withDefault ? 'as.a_choose_default' : 'as.a_choose', { count: count(b.choose) })
    }
    case 'if': {
      const parts = [t('as.if', { cond: conditionsText(b.if, name), then: actionsText(b.then, name) })]
      if (Array.isArray(b.else) && b.else.length) parts.push(t('as.otherwise', { then: lower(actionsText(b.else, name)) }))
      return parts.join('; ')
    }
    case 'repeat': {
      const r = (b.repeat ?? {}) as Block
      if (r.count !== undefined) return t('as.r_count', { count: r.count as number | string })
      if (r.for_each !== undefined) return t('as.r_each')
      if (r.while !== undefined) return t('as.r_while')
      if (r.until !== undefined) return t('as.r_until')
      return t('ak.a.repeat')
    }
    case 'parallel': return t('as.a_parallel', { count: count(b.parallel) })
    case 'sequence': return t('as.a_sequence', { count: count(b.sequence) })
    case 'stop': return b.stop ? t('as.a_stop', { why: String(b.stop) }) : t('ak.a.stop')
    case 'set_conversation_response': return t('as.a_answer', { text: quote(b.set_conversation_response ?? '') })
    case 'scene': return t('as.a_scene', { what: names(b.scene, name) })
    case 'device': {
      const type = String(b.type ?? '')
      const what = names(b.entity_id, name)
      if (DEVICE_ACTIONS[type]) return t(DEVICE_ACTIONS[type], { what })
      const words = type.replace(/_/g, ' ')
      return words ? `${words[0]!.toUpperCase()}${words.slice(1)} ${what}` : t('as.a_control', { what })
    }
    default: return t('as.a_other')
  }
}

/** A short list of nested conditions as one clause (more than two are counted, not spelled out). */
function conditionsText(v: unknown, name: NameOf): string {
  const list = Array.isArray(v) ? (v as Block[]) : v ? [v as Block] : []
  if (!list.length) return t('as.always')
  if (list.length > 2) return t('as.n_conditions', { count: list.length })
  return andList(list.map((c) => lower(describeCondition(c, name))))
}

/** A short list of nested steps as one clause. */
function actionsText(v: unknown, name: NameOf): string {
  const list = Array.isArray(v) ? (v as Block[]) : []
  if (!list.length) return t('as.nothing')
  if (list.length > 2) return t('as.n_steps', { count: list.length })
  const [a, b] = list.map((x) => describeAction(x, name))
  return b === undefined ? a! : t('as.and_then', { a: a!, b: lower(b) })
}

const VERBS: Record<string, Key> = {
  turn_on: 'as.v_turn_on', turn_off: 'as.v_turn_off', toggle: 'as.v_toggle', lock: 'as.v_lock', unlock: 'as.v_unlock',
  open_cover: 'as.v_open', close_cover: 'as.v_close',
}
/** `light.turn_on` → "Turn on (light)", a readable verb for an action. */
export function verb(service: string): string {
  const [domain, svc] = service.split('.')
  if (!svc) return service || t('as.call_action')
  if (VERBS[svc]) return t(VERBS[svc], { domain: domain! })
  const words = svc.replace(/_/g, ' ')
  return `${words[0]!.toUpperCase()}${words.slice(1)} (${domain})`
}

export function describe(section: Section, b: Block, name: NameOf): string {
  return section === 'triggers' ? describeTrigger(b, name) : section === 'conditions' ? describeCondition(b, name) : describeAction(b, name)
}

// ------------------------------------------------------------------ problems and paths

/** Problems at `prefix` or inside it. */
export function problemsUnder(problems: Problem[], prefix: string): Problem[] {
  return problems.filter((p) => p.path === prefix || p.path.startsWith(prefix + '/'))
}

/** Problems that don't belong to any one block (the id, the alias, permissions…). */
export function generalProblems(problems: Problem[]): Problem[] {
  return problems.filter((p) => !/^\/(triggers|conditions|actions)\/\d+/.test(p.path))
}

const SECTION_WORDS: Record<string, Key> = { triggers: 'atc.when', conditions: 'atc.and_if', actions: 'atc.then' }
const ITEM_WORDS: Record<string, Key> = { triggers: 'as.p_trigger', conditions: 'as.p_condition', actions: 'as.p_step' }
const NESTED_WORDS: Record<string, Key> = {
  choose: 'as.p_option', sequence: 'as.p_step', conditions: 'as.p_condition', default: 'as.p_default', then: 'as.p_then', else: 'as.p_else',
  parallel: 'as.p_branch', if: 'as.p_if',
}

/**
 * `/actions/2/choose/0/sequence/1` → "Then, step 3 › option 1 › step 2". Without the section,
 * "step 3 › option 1 › step 2", for a script, whose steps are all it has.
 */
export function pathLabel(path: string, withSection = true): string {
  if (!path) return t('as.the_automation')
  const parts = path.split('/').slice(1)
  const out: string[] = []
  let i = 0
  const top = parts[0]
  if (top && SECTION_WORDS[top]) {
    const n = parts[1] !== undefined && /^\d+$/.test(parts[1]) ? Number(parts[1]) + 1 : null
    const section = t(SECTION_WORDS[top])
    const item = n ? t(ITEM_WORDS[top]!, { n }) : ''
    out.push(item ? (withSection ? t('as.p_section', { section, item }) : item) : section)
    i = n ? 2 : 1
  }
  for (; i < parts.length; i++) {
    const k = parts[i]!
    const next = parts[i + 1]
    if (NESTED_WORDS[k] && next !== undefined && /^\d+$/.test(next)) {
      out.push(t(NESTED_WORDS[k], { n: Number(next) + 1 }))
      i++
    } else if (k === 'repeat') {
      out.push(t('as.p_repeat'))
    } else if (/^\d+$/.test(k)) {
      out.push(`#${Number(k) + 1}`)
    } else {
      out.push(k.replace(/_/g, ' '))
    }
  }
  return out.join(' › ')
}

// ------------------------------------------------------------------ documents

export function slugify(alias: string): string {
  const s = alias
    .toLowerCase()
    .normalize('NFKD')
    .replace(/[̀-ͯ]/g, '')
    .replace(/[^a-z0-9]+/g, '_')
    .replace(/^_+|_+$/g, '')
    .slice(0, 64)
  return s || 'automation'
}

export const VALID_ID = /^[a-z0-9_]{1,64}$/

export function blankAutomation(alias = t('au.new')): AutomationDoc {
  return { alias, description: '', mode: 'single', triggers: [], conditions: [], actions: [] }
}

/** The document's list for a section (always an array). */
export function blocks(doc: AutomationDoc, section: Section): Block[] {
  const v = doc[section]
  if (Array.isArray(v)) return v as Block[]
  if (v && typeof v === 'object') return [v as Block]
  if (typeof v === 'string') return [v as unknown as Block]
  return []
}

export function withBlocks(doc: AutomationDoc, section: Section, list: Block[]): AutomationDoc {
  return { ...doc, [section]: list }
}

export function move<T>(list: T[], from: number, to: number): T[] {
  if (to < 0 || to >= list.length || from === to) return list
  const next = [...list]
  const [x] = next.splice(from, 1)
  next.splice(to, 0, x!)
  return next
}

export function randomWebhookId(): string {
  const bytes = new Uint8Array(18)
  globalThis.crypto.getRandomValues(bytes)
  return 'hook-' + [...bytes].map((b) => b.toString(36).padStart(2, '0')).join('').slice(0, 28)
}

/** Stable, readable JSON for the text view and diffs. */
export function pretty(doc: unknown): string {
  return JSON.stringify(doc, null, 2)
}

// ------------------------------------------------------------------ diff

export interface DiffLine {
  op: ' ' | '+' | '-'
  text: string
}

/** A line diff (longest common subsequence). Large inputs fall back to "all removed, all added". */
export function lineDiff(before: string, after: string): DiffLine[] {
  const a = before ? before.split('\n') : []
  const b = after ? after.split('\n') : []
  if (a.length * b.length > 4_000_000) return [...a.map((text) => ({ op: '-' as const, text })), ...b.map((text) => ({ op: '+' as const, text }))]
  const n = a.length
  const m = b.length
  const dp: Uint32Array[] = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1))
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      dp[i]![j] = a[i] === b[j] ? dp[i + 1]![j + 1]! + 1 : Math.max(dp[i + 1]![j]!, dp[i]![j + 1]!)
    }
  }
  const out: DiffLine[] = []
  let i = 0
  let j = 0
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      out.push({ op: ' ', text: a[i]! })
      i++
      j++
    } else if (dp[i + 1]![j]! >= dp[i]![j + 1]!) {
      out.push({ op: '-', text: a[i++]! })
    } else {
      out.push({ op: '+', text: b[j++]! })
    }
  }
  while (i < n) out.push({ op: '-', text: a[i++]! })
  while (j < m) out.push({ op: '+', text: b[j++]! })
  return out
}

// ------------------------------------------------------------------ needs attention

/** Everything in `missing`, or [] when nothing is. */
export function missingItems(m: Missing | null | undefined): string[] {
  if (!m) return []
  return [
    ...(m.entities ?? []),
    ...(m.devices ?? []).map((id) => t('aue.m_device', { id })),
    ...(m.device_triggers ?? []).map((id) => t('aue.m_device_trigger', { id })),
    ...(m.areas ?? []).map((id) => t('aue.m_area', { id })),
    ...(m.floors ?? []).map((id) => t('aue.m_floor', { id })),
    ...(m.labels ?? []).map((id) => t('aue.m_label', { id })),
    ...(m.services ?? []).map((id) => t('aue.m_action', { id })),
  ]
}

/** "light.old_porch and action hue.scene are gone" (more than three are counted). */
export function missingText(m: Missing | null | undefined): string {
  const items = missingItems(m)
  if (!items.length) return ''
  const shown = items.length > 3 ? [...items.slice(0, 3), t('aue.m_more', { count: items.length - 3 })] : items
  const list = new Intl.ListFormat(locale.value, { type: 'conjunction' }).format(shown)
  return t('aue.gone', { items: list, count: items.length })
}

// ------------------------------------------------------------------ time

export function ago(iso: string | null | undefined, now = Date.now()): string {
  if (!iso) return t('time.never')
  const s = Math.round((now - Date.parse(iso)) / 1000)
  if (!Number.isFinite(s)) return t('time.never')
  if (s < 45) return t('time.just_now')
  if (s < 3600) return rtf().format(-Math.round(s / 60), 'minute')
  if (s < 86400) return rtf().format(-Math.round(s / 3600), 'hour')
  return rtf().format(-Math.round(s / 86400), 'day')
}

const OUTCOME_KEYS: Record<string, Key> = {
  running: 'ls.running',
  finished: 'out.finished',
  condition_failed: 'out.condition_failed',
  error: 'out.error',
  aborted: 'out.aborted',
  refused: 'out.refused',
}
/** How a run ended ("Finished", "Failed"), in the app's language; an unknown outcome as it is. */
export const outcomeWord = (outcome: string): string => (OUTCOME_KEYS[outcome] ? t(OUTCOME_KEYS[outcome]) : outcome)

export const OUTCOME_PILL: Record<string, string> = {
  running: 'pill-accent',
  finished: 'pill-on',
  condition_failed: '',
  error: 'pill-danger',
  aborted: 'pill-warn',
  refused: 'pill-danger',
}
