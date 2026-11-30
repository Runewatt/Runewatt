// Pure helpers for the automation editor: what each kind of block is called, which fields its
// form shows, a sentence describing it, where problems belong, and a line diff for reviews.

import type { IconName } from '@/components/icons'
import type { AutomationDoc, Block, Missing, Problem } from './types'
import { locale, t, type Key } from '@/i18n'
import { rtf } from '@/utils/time'

export type Section = 'triggers' | 'conditions' | 'actions'

export type FieldType = 'entities' | 'text' | 'number' | 'duration' | 'select' | 'template' | 'json' | 'bool' | 'list'

export interface FieldSpec {
  /** Dotted path inside the block (`target.entity_id`). */
  key: string
  label: string
  type: FieldType
  options?: readonly string[]
  placeholder?: string
  help?: string
}

export interface KindSpec {
  kind: string
  label: string
  icon: IconName
  fields: FieldSpec[]
  /** A new block of this kind. */
  blank: () => Block
  /** Its entry in news.ts while it's new: the menu that adds it points it out. */
  news?: string
}

const DURATION_HELP = 'Seconds, or HH:MM:SS.'
const MODES = ['home', 'away', 'night', 'guests', 'vacation'] as const
const DEVICE_HELP = 'The device, and which of its entities.'
export const DEVICE_TRIGGER_TYPES = ['turned_on', 'turned_off', 'changed_states', 'opened', 'closed', 'locked', 'unlocked'] as const
export const DEVICE_CONDITION_TYPES = ['is_on', 'is_off', 'is_open', 'is_closed', 'is_locked', 'is_unlocked'] as const
export const DEVICE_ACTION_TYPES = ['turn_on', 'turn_off', 'toggle', 'open', 'close', 'lock', 'unlock'] as const

function deviceFields(types: readonly string[], withFor: boolean): FieldSpec[] {
  const f: FieldSpec[] = [
    { key: 'device_id', label: 'Device', type: 'text', help: DEVICE_HELP },
    { key: 'entity_id', label: 'Entity', type: 'entities', placeholder: 'light.porch' },
    { key: 'type', label: 'What', type: 'select', options: types },
  ]
  if (withFor) f.push({ key: 'for', label: 'For at least', type: 'duration', help: DURATION_HELP })
  return f
}

export const TRIGGER_KINDS: KindSpec[] = [
  {
    kind: 'state', label: 'A device changes', icon: 'bolt', blank: () => ({ trigger: 'state', entity_id: '', to: '' }),
    fields: [
      { key: 'entity_id', label: 'Entity', type: 'entities', placeholder: 'binary_sensor.front_door' },
      { key: 'from', label: 'From', type: 'text', placeholder: 'any' },
      { key: 'to', label: 'To', type: 'text', placeholder: 'any' },
      { key: 'attribute', label: 'Attribute', type: 'text', placeholder: 'the state itself' },
      { key: 'for', label: 'For at least', type: 'duration', help: DURATION_HELP },
    ],
  },
  {
    kind: 'numeric_state', label: 'A number crosses a line', icon: 'gauge', blank: () => ({ trigger: 'numeric_state', entity_id: '', above: 0 }),
    fields: [
      { key: 'entity_id', label: 'Entity', type: 'entities', placeholder: 'sensor.living_room_temperature' },
      { key: 'above', label: 'Above', type: 'number' },
      { key: 'below', label: 'Below', type: 'number' },
      { key: 'attribute', label: 'Attribute', type: 'text', placeholder: 'the state itself' },
      { key: 'for', label: 'For at least', type: 'duration', help: DURATION_HELP },
    ],
  },
  {
    kind: 'time', label: 'A time of day', icon: 'clock', blank: () => ({ trigger: 'time', at: '07:00:00' }),
    fields: [{ key: 'at', label: 'At', type: 'list', placeholder: '07:00:00', help: 'One or more times, comma-separated.' }],
  },
  {
    kind: 'time_pattern', label: 'Every so often', icon: 'restart', blank: () => ({ trigger: 'time_pattern', minutes: '/15' }),
    fields: [
      { key: 'hours', label: 'Hours', type: 'text', placeholder: '*' },
      { key: 'minutes', label: 'Minutes', type: 'text', placeholder: '/15' },
      { key: 'seconds', label: 'Seconds', type: 'text', placeholder: '0' },
    ],
  },
  {
    kind: 'sun', label: 'Sunrise or sunset', icon: 'sun', blank: () => ({ trigger: 'sun', event: 'sunset', offset: '0' }),
    fields: [
      { key: 'event', label: 'At', type: 'select', options: ['sunrise', 'sunset'] },
      { key: 'offset', label: 'Offset', type: 'text', placeholder: '-00:30:00', help: 'Before (-) or after.' },
    ],
  },
  {
    kind: 'mode', label: 'The home mode changes', icon: 'home', blank: () => ({ trigger: 'mode', to: 'away' }),
    fields: [
      { key: 'from', label: 'From', type: 'select', options: ['', ...MODES] },
      { key: 'to', label: 'To', type: 'select', options: ['', ...MODES] },
    ],
  },
  {
    kind: 'zone', label: 'Someone arrives or leaves', icon: 'door', blank: () => ({ trigger: 'zone', entity_id: '', zone: 'zone.home', event: 'enter' }),
    fields: [
      { key: 'entity_id', label: 'Who', type: 'entities', placeholder: 'person.ann' },
      { key: 'event', label: 'When they', type: 'select', options: ['enter', 'leave'] },
      { key: 'zone', label: 'Zone', type: 'text', placeholder: 'zone.home' },
    ],
  },
  {
    kind: 'calendar', label: 'A calendar event starts or ends', icon: 'clock', blank: () => ({ trigger: 'calendar', entity_id: '', event: 'start', offset: '0' }),
    fields: [
      { key: 'entity_id', label: 'Calendar', type: 'text', placeholder: 'calendar.family' },
      { key: 'event', label: 'When an event', type: 'select', options: ['start', 'end'] },
      { key: 'offset', label: 'Offset', type: 'text', placeholder: '-00:15:00', help: 'Before (-) or after.' },
    ],
  },
  {
    kind: 'device', label: 'A device does something', icon: 'cpu', blank: () => ({ trigger: 'device', device_id: '', entity_id: '', type: 'turned_on' }),
    fields: deviceFields(DEVICE_TRIGGER_TYPES, true),
  },
  {
    kind: 'template', label: 'A template turns true', icon: 'code', blank: () => ({ trigger: 'template', value_template: "{{ is_state('binary_sensor.front_door', 'on') }}" }),
    fields: [
      { key: 'value_template', label: 'Template', type: 'template' },
      { key: 'for', label: 'For at least', type: 'duration', help: DURATION_HELP },
    ],
  },
  {
    kind: 'webhook', label: 'A webhook is called', icon: 'external', blank: () => ({ trigger: 'webhook', webhook_id: randomWebhookId(), allowed_methods: ['POST', 'PUT'], local_only: true }),
    fields: [
      { key: 'webhook_id', label: 'Webhook id', type: 'text', help: 'Anyone who knows it can call the webhook: keep it long and random.' },
      { key: 'allowed_methods', label: 'Methods', type: 'list', placeholder: 'POST, PUT' },
      { key: 'local_only', label: 'Only from the local network', type: 'bool' },
    ],
  },
  {
    kind: 'event', label: 'An event fires', icon: 'sparkle', blank: () => ({ trigger: 'event', event_type: '' }),
    fields: [
      { key: 'event_type', label: 'Event type', type: 'text', placeholder: 'doorbell_pressed' },
      { key: 'event_data', label: 'With data', type: 'json' },
    ],
  },
  {
    kind: 'tag', label: 'An NFC tag is scanned', icon: 'qr', blank: () => ({ trigger: 'tag', tag_id: '' }),
    fields: [
      { key: 'tag_id', label: 'Tag', type: 'list', placeholder: 'kitchen-door', help: 'One or more tag ids, comma-separated.' },
      { key: 'device_id', label: 'From the device', type: 'list', placeholder: 'any device', help: 'Only scans by these devices.' },
    ],
  },
  {
    kind: 'conversation', label: 'A sentence is said', icon: 'speaker', news: 'conversation-trigger', blank: () => ({ trigger: 'conversation', command: [] }),
    fields: [
      {
        key: 'command', label: 'Sentences', type: 'list', placeholder: "good night, [it's] party time [in the {room}]",
        help: 'Comma-separated. [words] are optional, (this|that) is either, and {name} takes any words, as trigger.slots.name.',
      },
    ],
  },
]

export const CONDITION_KINDS: KindSpec[] = [
  {
    kind: 'state', label: 'A device is in a state', icon: 'bolt', blank: () => ({ condition: 'state', entity_id: '', state: '' }),
    fields: [
      { key: 'entity_id', label: 'Entity', type: 'entities' },
      { key: 'state', label: 'Is', type: 'list', placeholder: 'on' },
      { key: 'attribute', label: 'Attribute', type: 'text', placeholder: 'the state itself' },
      { key: 'for', label: 'For at least', type: 'duration', help: DURATION_HELP },
    ],
  },
  {
    kind: 'numeric_state', label: 'A number is above or below', icon: 'gauge', blank: () => ({ condition: 'numeric_state', entity_id: '', below: 0 }),
    fields: [
      { key: 'entity_id', label: 'Entity', type: 'entities' },
      { key: 'above', label: 'Above', type: 'number' },
      { key: 'below', label: 'Below', type: 'number' },
      { key: 'attribute', label: 'Attribute', type: 'text', placeholder: 'the state itself' },
    ],
  },
  {
    kind: 'time', label: 'It is a certain time', icon: 'clock', blank: () => ({ condition: 'time', after: '22:00:00', before: '06:00:00' }),
    fields: [
      { key: 'after', label: 'After', type: 'text', placeholder: '22:00:00' },
      { key: 'before', label: 'Before', type: 'text', placeholder: '06:00:00' },
      { key: 'weekday', label: 'On', type: 'list', placeholder: 'mon, tue, wed' },
    ],
  },
  {
    kind: 'sun', label: 'Before or after sunrise or sunset', icon: 'sun', blank: () => ({ condition: 'sun', after: 'sunset' }),
    fields: [
      { key: 'after', label: 'After', type: 'select', options: ['', 'sunrise', 'sunset'] },
      { key: 'before', label: 'Before', type: 'select', options: ['', 'sunrise', 'sunset'] },
    ],
  },
  {
    kind: 'mode', label: 'The home is in a mode', icon: 'home', blank: () => ({ condition: 'mode', mode: ['home'] }),
    fields: [{ key: 'mode', label: 'Mode is', type: 'list', placeholder: 'home, guests' }],
  },
  {
    kind: 'zone', label: 'Someone is in a zone', icon: 'door', blank: () => ({ condition: 'zone', entity_id: '', zone: 'zone.home' }),
    fields: [
      { key: 'entity_id', label: 'Who', type: 'entities', placeholder: 'person.ann' },
      { key: 'zone', label: 'Is in', type: 'list', placeholder: 'zone.home' },
    ],
  },
  {
    kind: 'device', label: 'A device is in a state', icon: 'cpu', blank: () => ({ condition: 'device', device_id: '', entity_id: '', type: 'is_on' }),
    fields: deviceFields(DEVICE_CONDITION_TYPES, true),
  },
  {
    kind: 'template', label: 'A template is true', icon: 'code', blank: () => ({ condition: 'template', value_template: '{{ true }}' }),
    fields: [{ key: 'value_template', label: 'Template', type: 'template' }],
  },
  { kind: 'and', label: 'All of these', icon: 'list', blank: () => ({ condition: 'and', conditions: [] }), fields: [{ key: 'conditions', label: 'Conditions', type: 'json' }] },
  { kind: 'or', label: 'Any of these', icon: 'list', blank: () => ({ condition: 'or', conditions: [] }), fields: [{ key: 'conditions', label: 'Conditions', type: 'json' }] },
  { kind: 'not', label: 'None of these', icon: 'list', blank: () => ({ condition: 'not', conditions: [] }), fields: [{ key: 'conditions', label: 'Conditions', type: 'json' }] },
]

export const ACTION_KINDS: KindSpec[] = [
  {
    kind: 'action', label: 'Control a device', icon: 'power', blank: () => ({ action: 'light.turn_on', target: { entity_id: '' }, data: {} }),
    fields: [
      { key: 'action', label: 'Action', type: 'text', placeholder: 'light.turn_on' },
      { key: 'target.entity_id', label: 'On', type: 'entities' },
      { key: 'data', label: 'With', type: 'json' },
    ],
  },
  { kind: 'scene', label: 'Turn on a scene', icon: 'palette', blank: () => ({ scene: '' }), fields: [{ key: 'scene', label: 'Scene', type: 'entities', placeholder: 'scene.movie_night' }] },
  { kind: 'device', label: 'Control a device (device)', icon: 'cpu', blank: () => ({ device_id: '', entity_id: '', type: 'turn_on' }), fields: deviceFields(DEVICE_ACTION_TYPES, false) },
  { kind: 'set_mode', label: 'Set the home mode', icon: 'home', blank: () => ({ set_mode: 'away' }), fields: [{ key: 'set_mode', label: 'Mode', type: 'select', options: MODES }] },
  { kind: 'delay', label: 'Wait a while', icon: 'clock', blank: () => ({ delay: '00:01:00' }), fields: [{ key: 'delay', label: 'For', type: 'duration', help: DURATION_HELP }] },
  {
    kind: 'wait_template', label: 'Wait until', icon: 'code', blank: () => ({ wait_template: "{{ is_state('binary_sensor.front_door', 'off') }}", timeout: '00:10:00', continue_on_timeout: true }),
    fields: [
      { key: 'wait_template', label: 'Until', type: 'template' },
      { key: 'timeout', label: 'Give up after', type: 'duration', help: DURATION_HELP },
      { key: 'continue_on_timeout', label: 'Carry on after giving up', type: 'bool' },
    ],
  },
  {
    kind: 'event', label: 'Fire an event', icon: 'sparkle', blank: () => ({ event: 'my_event', event_data: {} }),
    fields: [
      { key: 'event', label: 'Event type', type: 'text' },
      { key: 'event_data', label: 'With data', type: 'json' },
    ],
  },
  { kind: 'condition', label: 'Continue only if', icon: 'shield', blank: () => ({ condition: 'template', value_template: '{{ true }}' }), fields: [] },
  { kind: 'variables', label: 'Set variables', icon: 'type', blank: () => ({ variables: { name: 'value' } }), fields: [{ key: 'variables', label: 'Variables', type: 'json' }] },
  { kind: 'choose', label: 'Choose', icon: 'more', blank: () => ({ choose: [{ conditions: [], sequence: [] }], default: [] }), fields: [] },
  { kind: 'if', label: 'If / then', icon: 'more', blank: () => ({ if: [], then: [], else: [] }), fields: [] },
  { kind: 'repeat', label: 'Repeat', icon: 'restart', blank: () => ({ repeat: { count: 2, sequence: [] } }), fields: [] },
  { kind: 'parallel', label: 'Do at once', icon: 'grid', blank: () => ({ parallel: [] }), fields: [] },
  { kind: 'stop', label: 'Stop', icon: 'stop', blank: () => ({ stop: 'Done' }), fields: [{ key: 'stop', label: 'Why', type: 'text' }] },
  {
    kind: 'set_conversation_response', label: 'Answer the sentence', icon: 'speaker', news: 'conversation-trigger', blank: () => ({ set_conversation_response: 'Done.' }),
    fields: [{ key: 'set_conversation_response', label: 'Answer', type: 'template', help: 'What the home says back when a sentence started it. Templates work: {{ trigger.slots.room }}.' }],
  },
]

const ACTION_KEYS = ['action', 'set_mode', 'delay', 'wait_template', 'wait_for_trigger', 'event', 'condition', 'variables', 'choose', 'if', 'repeat', 'parallel', 'sequence', 'stop', 'scene', 'set_conversation_response']

export function kindsFor(section: Section): KindSpec[] {
  return section === 'triggers' ? TRIGGER_KINDS : section === 'conditions' ? CONDITION_KINDS : ACTION_KINDS
}

/** The kind of a block: `trigger`/`condition`, or for actions the key that says what it does. */
export function kindOf(section: Section, b: Block): string {
  if (section === 'triggers') return String(b.trigger ?? b.platform ?? '')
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
  if (total < 60) return `${+total.toFixed(1)} s`
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const s = Math.round(total % 60)
  const parts = [h ? `${h} h` : '', m ? `${m} min` : '', s ? `${s} s` : ''].filter(Boolean)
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

function names(v: unknown, name: NameOf): string {
  const ids = Array.isArray(v) ? v.map(String) : typeof v === 'string' && v ? v.split(',').map((s) => s.trim()) : []
  if (!ids.length) return 'something'
  if (ids.some(isTemplate)) return 'entities picked by a template'
  const shown = ids.slice(0, 3).map(name)
  return ids.length > 3 ? `${shown.join(', ')} and ${ids.length - 3} more` : orList(shown)
}

function orList(xs: string[], word = 'or'): string {
  if (xs.length <= 1) return xs[0] ?? ''
  return `${xs.slice(0, -1).join(', ')} ${word} ${xs[xs.length - 1]}`
}

const q = (v: unknown) => (Array.isArray(v) ? orList(v.map((x) => `“${x}”`)) : `“${v}”`)

export function describeTrigger(b: Block, name: NameOf): string {
  const forPart = b.for !== undefined && b.for !== '' ? ` for ${formatDuration(b.for)}` : ''
  switch (kindOf('triggers', b)) {
    case 'state': {
      const what = b.attribute ? `${b.attribute} of ${names(b.entity_id, name)}` : names(b.entity_id, name)
      const from = b.from !== undefined && b.from !== '' ? ` from ${q(b.from)}` : ''
      const to = b.to !== undefined && b.to !== '' && b.to !== null ? ` to ${q(b.to)}` : ''
      return `When ${what} changes${from}${to}${forPart}`
    }
    case 'numeric_state': {
      const what = b.attribute ? `${b.attribute} of ${names(b.entity_id, name)}` : names(b.entity_id, name)
      const parts = [b.above !== undefined ? `above ${b.above}` : '', b.below !== undefined ? `below ${b.below}` : ''].filter(Boolean)
      return `When ${what} goes ${parts.join(' and ') || 'somewhere'}${forPart}`
    }
    case 'time': return `At ${orList(toList(b.at).split(', ').filter(Boolean)) || 'a time'}`
    case 'time_pattern': {
      const p = [b.hours !== undefined ? `hours ${b.hours}` : '', b.minutes !== undefined ? `minutes ${b.minutes}` : '', b.seconds !== undefined ? `seconds ${b.seconds}` : ''].filter(Boolean)
      return `When the clock matches ${p.join(', ') || 'every second'}`
    }
    case 'sun': {
      const off = b.offset && b.offset !== '0' && b.offset !== 0 ? ` (${String(b.offset).startsWith('-') ? 'before' : 'after'} by ${formatDuration(String(b.offset).replace(/^[-+]/, ''))})` : ''
      return `At ${b.event ?? 'sunset'}${off}`
    }
    case 'mode': {
      const from = b.from ? ` from ${b.from}` : ''
      return `When the home mode changes${from}${b.to ? ` to ${b.to}` : ''}`
    }
    case 'zone': return `When ${names(b.entity_id, name)} ${b.event === 'leave' ? 'leaves' : 'arrives at'} ${names(b.zone, name)}`
    case 'calendar': {
      const off = b.offset && b.offset !== '0' && b.offset !== 0 ? ` (${String(b.offset).startsWith('-') ? 'before' : 'after'} by ${formatDuration(String(b.offset).replace(/^[-+]/, ''))})` : ''
      return `When an event on ${names(b.entity_id, name)} ${b.event === 'end' ? 'ends' : 'starts'}${off}`
    }
    case 'device': return `When ${names(b.entity_id, name)} ${deviceWords(b.type)}${forPart}`
    case 'template': return `When the template turns true${forPart}`
    case 'webhook': return `When webhook ${String(b.webhook_id ?? '').slice(0, 8)}… is called${b.local_only === false ? ' (from anywhere)' : ''}`
    case 'event': return `When ${b.event_type ? `the ${b.event_type} event` : 'an event'} fires`
    case 'tag': {
      const tags = toList(b.tag_id).split(', ').filter(Boolean)
      return `When ${tags.length ? `tag ${orList(tags.map((t) => `“${t}”`))}` : 'a tag'} is scanned${b.device_id ? ' by the chosen device' : ''}`
    }
    case 'conversation': {
      const said = toList(b.command).split(', ').filter(Boolean)
      return `When someone says ${said.length ? orList(said.map((s) => `“${s}”`)) : 'a sentence'}`
    }
    default: return `When ${kindOf('triggers', b) || 'something'} happens`
  }
}

export function describeCondition(b: Block, name: NameOf): string {
  if (typeof b === 'string') return 'The template is true'
  switch (kindOf('conditions', b)) {
    case 'state': {
      const what = b.attribute ? `${b.attribute} of ${names(b.entity_id, name)}` : names(b.entity_id, name)
      return `${what} is ${q(b.state ?? '')}${b.for ? ` for ${formatDuration(b.for)}` : ''}`
    }
    case 'numeric_state': {
      const parts = [b.above !== undefined ? `above ${b.above}` : '', b.below !== undefined ? `below ${b.below}` : ''].filter(Boolean)
      return `${names(b.entity_id, name)} is ${parts.join(' and ')}`
    }
    case 'time': {
      const p = [b.after ? `after ${b.after}` : '', b.before ? `before ${b.before}` : ''].filter(Boolean).join(' and ')
      const days = b.weekday ? ` on ${toList(b.weekday)}` : ''
      return `It's ${p || 'any time'}${days}`
    }
    case 'sun': return `It's ${[b.after ? `after ${b.after}` : '', b.before ? `before ${b.before}` : ''].filter(Boolean).join(' and ') || 'any time'}`
    case 'mode': return `The home is in ${orList(toList(b.mode).split(', ').filter(Boolean)) || 'a mode'} mode`
    case 'zone': return `${names(b.entity_id, name)} is in ${names(b.zone, name)}`
    case 'device': return `${names(b.entity_id, name)} ${deviceWords(b.type)}${b.for ? ` for ${formatDuration(b.for)}` : ''}`
    case 'template': return 'The template is true'
    case 'and': return `All of ${count(b.conditions, 'condition')} hold`
    case 'or': return `Any of ${count(b.conditions, 'condition')} holds`
    case 'not': return `None of ${count(b.conditions, 'condition')} hold`
    case 'trigger': return `It was started by trigger ${toList(b.id)}`
    default: return kindOf('conditions', b) || 'A condition'
  }
}

/** `turned_on` → "turns on", `is_locked` → "is locked", `turn_off` → "Turn off". */
function deviceWords(type: unknown): string {
  const t = String(type ?? '')
  const map: Record<string, string> = {
    turned_on: 'turns on', turned_off: 'turns off', changed_states: 'changes', opened: 'opens', closed: 'closes', locked: 'locks', unlocked: 'unlocks',
  }
  return map[t] ?? (t.replace(/_/g, ' ') || 'does something')
}

function count(v: unknown, what: string): string {
  const n = Array.isArray(v) ? v.length : 0
  return `${n} ${what}${n === 1 ? '' : 's'}`
}

export function describeAction(b: Block, name: NameOf): string {
  switch (kindOf('actions', b)) {
    case 'action': {
      const svc = String(b.action ?? b.service ?? '')
      if (isTemplate(svc)) return 'Call an action picked by a template'
      const target = getPath(b, 'target.entity_id') ?? getPath(b, 'entity_id') ?? getPath(b, 'data.entity_id')
      const where = target !== undefined ? ` on ${names(target, name)}` : getPath(b, 'target.area_id') ? ` in ${toList(getPath(b, 'target.area_id'))}` : ''
      if (svc === 'select.select_option' && toList(target) === 'select.home_mode') return `Set the home mode to ${getPath(b, 'data.option')}`
      return `${verb(svc)}${where}`
    }
    case 'set_mode': return `Set the home mode to ${b.set_mode}`
    case 'delay': return `Wait ${formatDuration(b.delay)}`
    case 'wait_template': return `Wait until the template is true${b.timeout ? ` (up to ${formatDuration(b.timeout)})` : ''}`
    case 'wait_for_trigger': return 'Wait for a trigger'
    case 'event': return `Fire the ${b.event} event`
    case 'condition': return `Continue only if ${describeCondition(b, name).replace(/^./, (c) => c.toLowerCase())}`
    case 'variables': return `Set ${Object.keys((b.variables as object) ?? {}).join(', ') || 'variables'}`
    case 'choose': {
      const opts = Array.isArray(b.choose) ? (b.choose as Block[]) : []
      if (opts.length === 1 || opts.length === 2) {
        const parts = opts.map((o, i) => `${i ? 'else if' : 'If'} ${conditionsText(o.conditions, name)}: ${actionsText(o.sequence, name)}`)
        if (Array.isArray(b.default) && b.default.length) parts.push(`otherwise ${lower(actionsText(b.default, name))}`)
        return parts.join('; ')
      }
      return `Choose between ${count(b.choose, 'option')}${Array.isArray(b.default) && b.default.length ? ', with a default' : ''}`
    }
    case 'if': {
      const otherwise = Array.isArray(b.else) && b.else.length ? `; otherwise ${lower(actionsText(b.else, name))}` : ''
      return `If ${conditionsText(b.if, name)}: ${actionsText(b.then, name)}${otherwise}`
    }
    case 'repeat': {
      const r = (b.repeat ?? {}) as Block
      if (r.count !== undefined) return `Repeat ${r.count} times`
      if (r.for_each !== undefined) return 'Repeat for each item'
      if (r.while !== undefined) return 'Repeat while a condition holds'
      if (r.until !== undefined) return 'Repeat until a condition holds'
      return 'Repeat'
    }
    case 'parallel': return `Do ${count(b.parallel, 'thing')} at once`
    case 'sequence': return `Do ${count(b.sequence, 'step')} in order`
    case 'stop': return `Stop${b.stop ? `: ${b.stop}` : ''}`
    case 'set_conversation_response': return `Answer “${String(b.set_conversation_response ?? '')}”`
    case 'scene': return `Turn on ${names(b.scene, name)}`
    case 'device': {
      const t = String(b.type ?? '').replace(/_/g, ' ')
      return `${t ? t[0]!.toUpperCase() + t.slice(1) : 'Control'} ${names(b.entity_id, name)}`
    }
    default: return 'An action'
  }
}

const lower = (s: string) => s.replace(/^./, (c) => c.toLowerCase())

/** A short list of nested conditions as one clause (more than two are counted, not spelled out). */
function conditionsText(v: unknown, name: NameOf): string {
  const list = Array.isArray(v) ? (v as Block[]) : v ? [v as Block] : []
  if (!list.length) return 'always'
  if (list.length > 2) return `${list.length} conditions hold`
  return list.map((c) => lower(describeCondition(c, name))).join(' and ')
}

/** A short list of nested steps as one clause. */
function actionsText(v: unknown, name: NameOf): string {
  const list = Array.isArray(v) ? (v as Block[]) : []
  if (!list.length) return 'nothing'
  if (list.length > 2) return `${list.length} steps`
  return list.map((a, i) => (i ? lower(describeAction(a, name)) : describeAction(a, name))).join(', then ')
}

/** `light.turn_on` → "Turn on (light)", a readable verb for an action. */
export function verb(service: string): string {
  const [domain, svc] = service.split('.')
  if (!svc) return service || 'Call an action'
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

const SECTION_WORDS: Record<string, string> = { triggers: 'When', conditions: 'And if', actions: 'Then' }
const NESTED_WORDS: Record<string, string> = {
  choose: 'option', sequence: 'step', conditions: 'condition', default: 'default step', then: 'then step', else: 'else step', parallel: 'branch', if: 'if',
}

/** `/actions/2/choose/0/sequence/1` → "Then, step 3 › option 1 › step 2". */
export function pathLabel(path: string): string {
  if (!path) return 'The automation'
  const parts = path.split('/').slice(1)
  const out: string[] = []
  let i = 0
  const top = parts[0]
  if (top && SECTION_WORDS[top]) {
    const n = parts[1] !== undefined && /^\d+$/.test(parts[1]) ? Number(parts[1]) + 1 : null
    out.push(n ? `${SECTION_WORDS[top]}, ${top === 'actions' ? 'step' : top === 'triggers' ? 'trigger' : 'condition'} ${n}` : SECTION_WORDS[top]!)
    i = n ? 2 : 1
  }
  for (; i < parts.length; i++) {
    const k = parts[i]!
    const next = parts[i + 1]
    if (NESTED_WORDS[k] && next !== undefined && /^\d+$/.test(next)) {
      out.push(`${NESTED_WORDS[k]} ${Number(next) + 1}`)
      i++
    } else if (k === 'repeat') {
      out.push('repeat')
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

export function blankAutomation(alias = 'New automation'): AutomationDoc {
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
    ...(m.areas ?? []).map((id) => t('aue.m_area', { id })),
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
