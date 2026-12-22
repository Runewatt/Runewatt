// Editing the registries and helpers: the shapes the server sends, and the small pure pieces the
// pages share (what changed in a form, which entities can take a new id).

import { locale, t, type Key } from '@/i18n'

/** Physical device metadata returned by the device registry. */
export interface DeviceRegistryEntry {
  id: string
  name?: string | null
  name_by_user?: string | null
  manufacturer?: string | null
  model?: string | null
  area_id?: string | null
  /** `[platform, id]`: one platform each, or several when plugins found the same device. */
  identifiers?: [string, string][]
  /** The plugin whose entities alone show (the others' are hidden with `hidden_by: "source"`). */
  preferred_source?: string | null
  /** Plugins the owner separated from this device, never joined to it again. */
  kept_apart?: string[]
  /** Ids of devices joined into this one; links and automations made with them still name it. */
  former_ids?: string[]
  labels?: string[]
  /** `[type, value]`: `["mac", "aa:bb:cc:dd:ee:ff"]`. */
  connections?: [string, string][]
  /** The device this one is reached through: a bulb's bridge. */
  via_device_id?: string | null
}
export const deviceName = (d: DeviceRegistryEntry) => d.name_by_user || d.name || d.model || d.id
/** The device an id names now: its own, or the one a device with that id was joined into. */
export const findDevice = (devices: DeviceRegistryEntry[], id: string) =>
  devices.find((d) => d.id === id) ?? devices.find((d) => d.former_ids?.includes(id))

/** A full entry from `config/entity_registry/list` or `/get`. */
export interface EntityRegistryEntry {
  entity_id: string
  id?: string
  platform: string
  unique_id: string
  name: string | null
  icon: string | null
  area_id: string | null
  device_id: string | null
  disabled_by: string | null
  hidden_by: string | null
  entity_category?: string | null
  original_name?: string | null
  original_icon?: string | null
  original_device_class?: string | null
  /** Other names voice knows it by. */
  aliases?: string[]
  labels?: string[]
  /** Options by domain: `conversation.should_expose` says whether voice sees it. */
  options?: Record<string, Record<string, unknown> | null>
}

/**
 * Whether voice sees an entity: its `conversation.should_expose` option, else by its domain and
 * device class. The same rule as the server's (`conversation::exposed` in runewatt-server).
 */
export function voiceExposed(e: EntityRegistryEntry, deviceClass?: string | null): boolean {
  if (e.disabled_by || e.hidden_by) return false
  const option = e.options?.conversation?.should_expose
  if (typeof option === 'boolean') return option
  if (e.entity_category) return false
  const domain = e.entity_id.split('.')[0]
  if (domain === 'cover') return !['garage', 'gate', 'door'].includes(deviceClass ?? e.original_device_class ?? '')
  return VOICE_DOMAINS.has(domain ?? '')
}
/** Domains voice never sees unless asked: what opens the house or turns off its alarm. */
export const VOICE_SENSITIVE = new Set(['lock', 'alarm_control_panel'])
const VOICE_DOMAINS = new Set(['light', 'switch', 'fan', 'climate', 'media_player', 'scene', 'script', 'input_boolean', 'humidifier', 'sensor', 'binary_sensor', 'todo', 'weather'])

/** Aliases as the form takes them: comma-separated. */
export function aliasList(text: string): string[] {
  return [...new Set(text.split(',').map((a) => a.trim()).filter(Boolean))]
}

/** The kinds of helper, in the order the Helpers page shows them. */
export const HELPER_DOMAINS = ['input_boolean', 'input_number', 'input_select', 'input_text', 'input_datetime', 'input_button', 'counter', 'timer', 'schedule', 'template', 'group', 'alarm', 'todo'] as const
export type HelperDomain = (typeof HELPER_DOMAINS)[number]

/** Each kind's name and one-line description, in the reader's language (`hp.l_<kind>`, `hp.b_<kind>`). */
export const HELPER_LABELS = Object.fromEntries(
  HELPER_DOMAINS.map((d) => [
    d,
    {
      get label() {
        return t(`hp.l_${d}` as Key)
      },
      get blurb() {
        return t(`hp.b_${d}` as Key)
      },
    },
  ]),
) as Record<HelperDomain, { readonly label: string; readonly blurb: string }>

/** What a group can be a group of, with the key of how the form names each. */
export const GROUP_TYPES = [
  ['light', 'hp.g_light'],
  ['switch', 'hp.g_switch'],
  ['fan', 'hp.g_fan'],
  ['binary_sensor', 'hp.g_binary_sensor'],
  ['sensor', 'hp.g_sensor'],
] as const satisfies readonly (readonly [string, Key])[]
/** How a sensor group combines its members, with the key of how the form names each. */
export const GROUP_AGGREGATES = [
  ['mean', 'hp.a_mean'],
  ['median', 'hp.a_median'],
  ['min', 'hp.f_min'],
  ['max', 'hp.f_max'],
  ['range', 'hp.a_range'],
  ['sum', 'hp.a_sum'],
  ['last', 'hp.a_last'],
] as const satisfies readonly (readonly [string, Key])[]
const groupType = (t: unknown): string | undefined => GROUP_TYPES.find(([g]) => g === t)?.[0]

/** An alarm's modes, as the server names them, with the key of how the form names each. */
export const ALARM_MODES = [
  ['away', 'al.mode_away'],
  ['home', 'al.mode_home'],
  ['night', 'al.mode_night'],
  ['vacation', 'al.mode_vacation'],
  ['custom_bypass', 'al.mode_custom_bypass'],
] as const satisfies readonly (readonly [string, Key])[]
/** An alarm mode's times in seconds as the form names them (`away_arming`), with the server's names and limits. */
const ALARM_TIMES = [
  ['arming', 'arming_time', 'al.f_arming', 3600],
  ['delay', 'delay_time', 'al.f_delay', 3600],
  ['trigger', 'trigger_time', 'al.f_trigger', 86400],
] as const satisfies readonly (readonly [string, string, Key, number])[]
/** The shortest and longest alarm code, as the server takes them. */
export const ALARM_CODE = { min: 4, max: 64 } as const

/** An alarm's settings from the form's text fields, into `out`; or what's wrong with them. */
function alarmFields(f: Record<string, string>, out: Record<string, unknown>): string | null {
  const code = f.code ?? ''
  if (code) {
    if ([...code].length < ALARM_CODE.min || [...code].length > ALARM_CODE.max || code.trim() !== code) return t('al.e_code', ALARM_CODE)
    out.code = code
  } else if (f.remove_code === 'true') out.remove_code = true
  out.code_arm_required = f.code_arm_required !== 'false'
  out.disarm_after_trigger = f.disarm_after_trigger === 'true'
  out.trigger_again = f.trigger_again !== 'false'
  const modes: Record<string, unknown> = {}
  for (const [m, label] of ALARM_MODES) {
    if (f[`${m}_on`] !== 'true') continue
    const mode: Record<string, unknown> = {}
    for (const [k, key, what, max] of ALARM_TIMES) {
      const v = (f[`${m}_${k}`] ?? '').trim()
      if (v === '') continue
      const n = Number(v)
      if (!/^\d+$/.test(v) || n > max) return t('al.e_seconds', { what: `${t(label)}: ${t(what)}`, max })
      mode[key] = n
    }
    mode.sensors = [...new Set((f[`${m}_sensors`] ?? '').split('\n').map((s) => s.trim()).filter(Boolean))]
    modes[m] = mode
  }
  if (!Object.keys(modes).length) return t('al.e_mode')
  out.modes = modes
  return null
}

/** The domain a helper's entity is in: its kind's, except a template sensor's (`sensor` or `binary_sensor`). */
export function helperEntityDomain(domain: HelperDomain, item: Record<string, unknown>): string {
  if (domain === 'group') return groupType(item.group_type) ?? 'binary_sensor'
  if (domain === 'alarm') return 'alarm_control_panel'
  if (domain !== 'template') return domain
  return item.template_type === 'binary_sensor' ? 'binary_sensor' : 'sensor'
}

/** A schedule's days, as the server names them, Monday first, with how the form shows them. */
export const WEEK = [
  ['monday', 'Monday'],
  ['tuesday', 'Tuesday'],
  ['wednesday', 'Wednesday'],
  ['thursday', 'Thursday'],
  ['friday', 'Friday'],
  ['saturday', 'Saturday'],
  ['sunday', 'Sunday'],
] as const

/** A schedule day's name in the reader's language: long for the form, short for a week's line. */
export function weekdayName(day: (typeof WEEK)[number][0], style: 'long' | 'short' = 'long'): string {
  // 1 January 2024 was a Monday.
  return new Date(2024, 0, 1 + WEEK.findIndex(([d]) => d === day)).toLocaleDateString(locale.value, { weekday: style })
}

/** One block of a schedule's day, as the server keeps it. */
export interface ScheduleBlock {
  from: string
  to: string
  data?: Record<string, unknown>
}

/** `7`, `7:30`, `07:30:00`, `24:00` as `HH:MM:SS`, or null. */
function dayTime(s: string): string | null {
  const m = /^(\d{1,2})(?::(\d{2}))?(?::(\d{2}))?$/.exec(s.trim())
  if (!m) return null
  const [h, min, sec] = [Number(m[1]), Number(m[2] ?? 0), Number(m[3] ?? 0)]
  if (min > 59 || sec > 59 || h * 3600 + min * 60 + sec > 24 * 3600) return null
  return [h, min, sec].map((n) => String(n).padStart(2, '0')).join(':')
}

/**
 * A day's times as the form takes them, `7:00-9:00, 17:00-22:30` (a dash, an en dash or "to"
 * between, and `24:00` for the end of the day), as blocks; or what's wrong with them.
 */
export function dayBlocks(text: string): ScheduleBlock[] | string {
  const blocks: ScheduleBlock[] = []
  for (const part of text.split(/[,;\n]/).map((p) => p.trim()).filter(Boolean)) {
    const ends = part.split(/\s*(?:-|–|—|\bto\b)\s*/i)
    const [from, to] = ends.length === 2 ? ends.map((e) => dayTime(e!)) : [null, null]
    if (!from || !to) return t('hp.e_like', { part })
    if (from >= to) return t('hp.e_before', { part })
    blocks.push({ from, to })
  }
  blocks.sort((a, b) => a.from.localeCompare(b.from))
  for (let i = 1; i < blocks.length; i++)
    if (blocks[i]!.from < blocks[i - 1]!.to) return t('hp.e_overlap', { span: `${blocks[i]!.from.slice(0, 5)}-${blocks[i]!.to.slice(0, 5)}` })
  return blocks
}

/** A day's blocks as the form shows them: `07:00-09:00, 17:00-22:30`. */
export function dayText(blocks: ScheduleBlock[] | undefined): string {
  const short = (t: string) => (t.endsWith(':00') ? t.slice(0, 5) : t)
  return (blocks ?? []).map((b) => `${short(b.from)}-${short(b.to)}`).join(', ')
}

export function isHelperDomain(d: string): d is HelperDomain {
  return (HELPER_DOMAINS as readonly string[]).includes(d)
}

/** A helper as `<domain>/list` returns it: its id, name and the kind's settings. */
export interface HelperItem {
  id: string
  name: string
  icon?: string | null
  [setting: string]: unknown
}

/** The entity id a helper shows as: its registry entry's (it may have been renamed), else `<domain>.<id>`. */
export function helperEntityId(domain: HelperDomain, item: HelperItem, registry: EntityRegistryEntry[]): string {
  return registry.find((e) => e.platform === domain && e.unique_id === item.id)?.entity_id ?? `${helperEntityDomain(domain, item)}.${item.id}`
}

/**
 * Whether an entity can take a new id: helpers move themselves, and an entity nothing provides yet
 * (shown as a restored placeholder) has nothing to tell. A plugin keeps the id it registered.
 */
export function canChangeId(entry: EntityRegistryEntry, restored: boolean): boolean {
  const domain = entry.entity_id.split('.')[0]
  const own =
    entry.platform === domain ||
    (entry.platform === 'template' && (domain === 'sensor' || domain === 'binary_sensor')) ||
    (entry.platform === 'group' && groupType(domain) !== undefined) ||
    (entry.platform === 'alarm' && domain === 'alarm_control_panel')
  return (isHelperDomain(entry.platform) && own) || restored
}

/** What the entity settings form holds. Empty text means “use the entity's own”. */
export interface EntityForm {
  name: string
  icon: string
  area_id: string
  shown: boolean
  entity_id: string
  /** Comma-separated. */
  aliases: string
  voice: boolean
  /** Label ids. */
  labels: string[]
}

export function formFor(e: EntityRegistryEntry, deviceClass?: string | null): EntityForm {
  return {
    name: e.name ?? '',
    icon: e.icon ?? '',
    area_id: e.area_id ?? '',
    shown: !e.hidden_by,
    entity_id: e.entity_id,
    aliases: (e.aliases ?? []).join(', '),
    voice: voiceExposed(e, deviceClass),
    labels: [...(e.labels ?? [])],
  }
}

/** The fields of `config/entity_registry/update` for what changed, or null if nothing did. */
export function entityPatch(e: EntityRegistryEntry, f: EntityForm, deviceClass?: string | null): Record<string, unknown> | null {
  const out: Record<string, unknown> = {}
  const text = (v: string) => (v.trim() === '' ? null : v.trim())
  if (text(f.name) !== (e.name ?? null)) out.name = text(f.name)
  if (text(f.icon) !== (e.icon ?? null)) out.icon = text(f.icon)
  if ((f.area_id || null) !== (e.area_id ?? null)) out.area_id = f.area_id || null
  if (f.shown !== !e.hidden_by) out.hidden_by = f.shown ? null : 'user'
  const aliases = aliasList(f.aliases)
  if (JSON.stringify(aliases) !== JSON.stringify(e.aliases ?? [])) out.aliases = aliases
  if (JSON.stringify(f.labels) !== JSON.stringify(e.labels ?? [])) out.labels = [...f.labels]
  // Hiding an entity hides it from voice too; only a visible one's switch is its own.
  if (f.shown && !e.hidden_by && f.voice !== voiceExposed(e, deviceClass)) {
    out.options_domain = 'conversation'
    out.options = { should_expose: f.voice }
  }
  const id = f.entity_id.trim()
  if (id && id !== e.entity_id) out.new_entity_id = id
  return Object.keys(out).length ? out : null
}

/** Whether `id` is a well-formed entity id in `domain` (lowercase letters, digits and underscores). */
export function validEntityId(id: string, domain: string): boolean {
  return new RegExp(`^${domain}\\.[a-z0-9]+(?:_[a-z0-9]+)*$`).test(id.trim())
}

/** Settings for a new helper of a kind, from the form's text fields. Returns an error message instead if one is wrong. */
export function helperFields(domain: HelperDomain, f: Record<string, string>): Record<string, unknown> | string {
  const out: Record<string, unknown> = { name: (f.name ?? '').trim() }
  if (!out.name) return t('hp.e_name')
  if (f.icon?.trim()) out.icon = f.icon.trim()
  const num = (k: string, label: string): number | undefined | string => {
    const v = (f[k] ?? '').trim()
    if (v === '') return undefined
    const n = Number(v)
    return Number.isFinite(n) ? n : t('hp.e_number', { label })
  }
  const put = (k: string, label: string, required = false): string | null => {
    const n = num(k, label)
    if (typeof n === 'string') return n
    if (n === undefined) return required ? t('hp.e_needed', { label }) : null
    out[k] = n
    return null
  }
  let err: string | null = null
  switch (domain) {
    case 'input_boolean':
      if (f.initial === 'on' || f.initial === 'off') out.initial = f.initial === 'on'
      break
    case 'input_number':
      err = put('min', t('hp.f_min')) ?? put('max', t('hp.f_max')) ?? put('step', t('hp.f_step')) ?? put('initial', t('hp.f_start'))
      if (!err && (out.min === undefined || out.max === undefined)) err = t('hp.e_range')
      if (!err && (out.min as number) >= (out.max as number)) err = t('hp.e_order')
      if (!err && out.initial !== undefined && ((out.initial as number) < (out.min as number) || (out.initial as number) > (out.max as number))) err = t('hp.e_initial_range')
      if (f.unit_of_measurement?.trim()) out.unit_of_measurement = f.unit_of_measurement.trim()
      if (f.mode === 'box') out.mode = 'box'
      break
    case 'input_select': {
      const opts = (f.options ?? '')
        .split('\n')
        .map((s) => s.trim())
        .filter(Boolean)
      if (!opts.length) err = t('hp.e_option')
      else if (new Set(opts).size !== opts.length) err = t('hp.e_once')
      out.options = opts
      const initial = (f.initial ?? '').trim()
      if (initial && !opts.includes(initial)) err ??= t('hp.e_initial_option')
      else if (initial) out.initial = initial
      break
    }
    case 'input_text':
      err = put('min', t('hp.f_shortest')) ?? put('max', t('hp.f_longest'))
      if (f.pattern?.trim()) out.pattern = f.pattern.trim()
      if (f.mode === 'password') out.mode = 'password'
      if (f.initial) out.initial = f.initial
      break
    case 'counter':
      err = put('initial', t('hp.f_start')) ?? put('step', t('hp.f_step')) ?? put('minimum', t('hp.f_min')) ?? put('maximum', t('hp.f_max'))
      if (f.restore === 'false') out.restore = false
      break
    case 'input_datetime': {
      const has = f.has ?? 'both'
      out.has_date = has !== 'time'
      out.has_time = has !== 'date'
      if (f.initial?.trim()) out.initial = f.initial.trim()
      break
    }
    case 'template': {
      out.template_type = f.template_type === 'binary_sensor' ? 'binary_sensor' : 'sensor'
      const state = (f.state ?? '').trim()
      if (!state) err = t('hp.e_template', { example: "{{ states('sensor.outside') | float(0) + 1 }}" })
      out.state = state
      if (out.template_type === 'sensor' && f.unit_of_measurement?.trim()) out.unit_of_measurement = f.unit_of_measurement.trim()
      break
    }
    case 'group': {
      const gt = groupType(f.group_type) ?? 'light'
      out.group_type = gt
      const members = [...new Set((f.entities ?? '').split('\n').map((s) => s.trim()).filter(Boolean))]
      if (!members.length) err = t('hp.e_member')
      out.entities = members
      if (gt === 'sensor') {
        out.aggregate = GROUP_AGGREGATES.find(([a]) => a === f.aggregate)?.[0] ?? 'mean'
        if (f.ignore_non_numeric === 'true') out.ignore_non_numeric = true
        if (f.unit_of_measurement?.trim()) out.unit_of_measurement = f.unit_of_measurement.trim()
      } else if (f.all === 'true') out.all = true
      break
    }
    case 'schedule':
      for (const [day] of WEEK) {
        const b = dayBlocks(f[day] ?? '')
        if (typeof b === 'string') {
          err = t('hp.e_day', { day: weekdayName(day), problem: b })
          break
        }
        out[day] = b
      }
      if (!err && WEEK.every(([d]) => !(out[d] as ScheduleBlock[]).length)) err = t('hp.e_times')
      break
    case 'alarm':
      err = alarmFields(f, out)
      break
    case 'timer': {
      const d = (f.duration ?? '').trim()
      if (d && !/^(\d+:)?\d{1,2}:\d{2}$|^\d+$/.test(d)) err = t('hp.e_duration')
      else if (d) out.duration = /^\d+$/.test(d) ? Number(d) : d
      if (f.restore === 'true') out.restore = true
      break
    }
  }
  return err ?? out
}

/** Each kind's settings the form edits: one the form leaves empty is cleared (sent as null) on an edit. */
const EDITABLE: Record<HelperDomain, readonly string[]> = {
  input_boolean: ['initial'],
  input_number: ['step', 'mode', 'unit_of_measurement', 'initial'],
  input_select: ['initial'],
  input_text: ['min', 'max', 'pattern', 'mode', 'initial'],
  input_datetime: ['initial'],
  input_button: [],
  counter: ['initial', 'step', 'minimum', 'maximum', 'restore'],
  timer: ['duration', 'restore'],
  schedule: [],
  template: ['unit_of_measurement'],
  group: ['all', 'aggregate', 'ignore_non_numeric', 'unit_of_measurement'],
  // Each of its settings is always sent; the code only when a new one is typed.
  alarm: [],
  // A list has only its name and icon; its items are changed on the list itself.
  todo: [],
}

/** A helper's settings as the form's text fields, to edit it (the reverse of {@link helperFields}). */
export function helperForm(domain: HelperDomain, item: HelperItem): Record<string, string> {
  const f: Record<string, string> = { name: item.name ?? '' }
  if (item.icon) f.icon = item.icon
  const text = (...keys: string[]) => {
    for (const k of keys) if (item[k] !== undefined && item[k] !== null) f[k] = String(item[k])
  }
  const flag = (k: string, on = true) => {
    if (item[k] === on) f[k] = String(on)
  }
  switch (domain) {
    case 'input_boolean':
      if (typeof item.initial === 'boolean') f.initial = item.initial ? 'on' : 'off'
      break
    case 'input_number':
      text('min', 'max', 'step', 'unit_of_measurement', 'mode', 'initial')
      break
    case 'input_select':
      f.options = ((item.options as string[] | undefined) ?? []).join('\n')
      text('initial')
      break
    case 'input_text':
      text('min', 'max', 'pattern', 'mode', 'initial')
      break
    case 'input_datetime':
      f.has = item.has_date === false ? 'time' : item.has_time === false ? 'date' : 'both'
      text('initial')
      break
    case 'counter':
      text('initial', 'step', 'minimum', 'maximum')
      flag('restore', false)
      break
    case 'timer': {
      // Over a day, the server writes `2 days, 1:00:00`: the form takes the hours (`49:00:00`).
      const m = /^(\d+) days?, (\d+):(\d{2}:\d{2})$/.exec(String(item.duration ?? ''))
      if (m) f.duration = `${Number(m[1]) * 24 + Number(m[2])}:${m[3]}`
      else text('duration')
      flag('restore')
      break
    }
    case 'template':
      text('template_type', 'state', 'unit_of_measurement')
      break
    case 'group':
      f.group_type = groupType(item.group_type) ?? 'light'
      f.entities = ((item.entities as string[] | undefined) ?? []).join('\n')
      text('aggregate', 'unit_of_measurement')
      flag('all')
      flag('ignore_non_numeric')
      break
    case 'schedule':
      for (const [day] of WEEK) f[day] = dayText(item[day] as ScheduleBlock[] | undefined)
      break
    case 'alarm': {
      // The code itself never comes back: only whether there is one.
      if (item.code_format) f.has_code = String(item.code_format)
      flag('code_arm_required', false)
      flag('disarm_after_trigger')
      flag('trigger_again', false)
      const modes = (item.modes ?? {}) as Record<string, Record<string, unknown> | undefined>
      for (const [m] of ALARM_MODES) {
        const mode = modes[m]
        if (!mode) continue
        f[`${m}_on`] = 'true'
        for (const [k, key] of ALARM_TIMES) if (typeof mode[key] === 'number') f[`${m}_${k}`] = String(mode[key])
        f[`${m}_sensors`] = ((mode.sensors as string[] | undefined) ?? []).join('\n')
      }
      break
    }
  }
  return f
}

/**
 * The fields of `<kind>/update` for an edited helper: the form's settings, with null for each one
 * the helper had that the form now leaves empty. A schedule's times keep the data they carried.
 */
export function helperPatch(domain: HelperDomain, item: HelperItem, f: Record<string, string>): Record<string, unknown> | string {
  const out = helperFields(domain, f)
  if (typeof out === 'string') return out
  for (const k of ['icon', ...EDITABLE[domain]]) if (!(k in out) && item[k] !== undefined && item[k] !== null) out[k] = null
  if (domain === 'schedule')
    for (const [day] of WEEK) {
      const before = (item[day] as ScheduleBlock[] | undefined) ?? []
      out[day] = (out[day] as ScheduleBlock[]).map((b) => {
        const data = before.find((o) => o.from === b.from && o.to === b.to)?.data
        return data ? { ...b, data } : b
      })
    }
  return out
}
