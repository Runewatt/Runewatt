// Editing the registries and helpers: the shapes the server sends, and the small pure pieces the
// pages share (what changed in a form, which entities can take a new id).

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
const VOICE_DOMAINS = new Set(['light', 'switch', 'fan', 'climate', 'media_player', 'scene', 'script', 'input_boolean', 'humidifier', 'sensor', 'binary_sensor'])

/** Aliases as the form takes them: comma-separated. */
export function aliasList(text: string): string[] {
  return [...new Set(text.split(',').map((a) => a.trim()).filter(Boolean))]
}

/** The kinds of helper, in the order the Helpers page shows them. */
export const HELPER_DOMAINS = ['input_boolean', 'input_number', 'input_select', 'input_text', 'input_datetime', 'input_button', 'counter', 'timer', 'schedule', 'template', 'group'] as const
export type HelperDomain = (typeof HELPER_DOMAINS)[number]

export const HELPER_LABELS: Record<HelperDomain, { label: string; blurb: string }> = {
  input_boolean: { label: 'Toggle', blurb: 'On or off, like “Guests staying”.' },
  input_number: { label: 'Number', blurb: 'A number in a range, like a target temperature.' },
  input_select: { label: 'Dropdown', blurb: 'One of a list of options, like a house mode.' },
  input_text: { label: 'Text', blurb: 'A line of text, like a message for a display.' },
  input_datetime: { label: 'Date and time', blurb: 'A date, a time or both, like when the alarm goes off.' },
  input_button: { label: 'Button', blurb: 'Something to press that automations listen for.' },
  counter: { label: 'Counter', blurb: 'A whole number that goes up and down, like a cup count.' },
  timer: { label: 'Timer', blurb: 'Counts down and lets automations know when it runs out.' },
  schedule: { label: 'Schedule', blurb: 'On at the times you set for each day of the week, like heating hours.' },
  template: { label: 'Template sensor', blurb: 'A value worked out from other entities, like the warmest room.' },
  group: { label: 'Group', blurb: 'Several lights, switches, fans or sensors as one, like all the downstairs lights.' },
}

/** What a group can be a group of, with how the form names each. */
export const GROUP_TYPES = [
  ['light', 'Lights'],
  ['switch', 'Switches'],
  ['fan', 'Fans'],
  ['binary_sensor', 'On-or-off sensors'],
  ['sensor', 'Sensors'],
] as const
/** How a sensor group combines its members, with how the form names each. */
export const GROUP_AGGREGATES = [
  ['mean', 'Average'],
  ['median', 'Median'],
  ['min', 'Lowest'],
  ['max', 'Highest'],
  ['range', 'Range'],
  ['sum', 'Sum'],
  ['last', 'Most recent'],
] as const
const groupType = (t: unknown): string | undefined => GROUP_TYPES.find(([g]) => g === t)?.[0]

/** The domain a helper's entity is in: its kind's, except a template sensor's (`sensor` or `binary_sensor`). */
export function helperEntityDomain(domain: HelperDomain, item: Record<string, unknown>): string {
  if (domain === 'group') return groupType(item.group_type) ?? 'binary_sensor'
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
    if (!from || !to) return `“${part}” isn't like 7:00-9:00.`
    if (from >= to) return `In “${part}”, the start must come before the end.`
    blocks.push({ from, to })
  }
  blocks.sort((a, b) => a.from.localeCompare(b.from))
  for (let i = 1; i < blocks.length; i++)
    if (blocks[i]!.from < blocks[i - 1]!.to) return `${blocks[i]!.from.slice(0, 5)}-${blocks[i]!.to.slice(0, 5)} overlaps the time before it.`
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
    (entry.platform === 'group' && groupType(domain) !== undefined)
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
  if (!out.name) return 'Give it a name.'
  if (f.icon?.trim()) out.icon = f.icon.trim()
  const num = (k: string, label: string): number | undefined | string => {
    const v = (f[k] ?? '').trim()
    if (v === '') return undefined
    const n = Number(v)
    return Number.isFinite(n) ? n : `${label} must be a number.`
  }
  const put = (k: string, label: string, required = false): string | null => {
    const n = num(k, label)
    if (typeof n === 'string') return n
    if (n === undefined) return required ? `${label} is needed.` : null
    out[k] = n
    return null
  }
  let err: string | null = null
  switch (domain) {
    case 'input_number':
      err = put('min', 'Lowest') ?? put('max', 'Highest') ?? put('step', 'Step')
      if (!err && (out.min === undefined || out.max === undefined)) err = 'Give the lowest and highest values.'
      if (!err && (out.min as number) >= (out.max as number)) err = 'The lowest value must be below the highest.'
      if (f.unit_of_measurement?.trim()) out.unit_of_measurement = f.unit_of_measurement.trim()
      break
    case 'input_select': {
      const opts = (f.options ?? '')
        .split('\n')
        .map((s) => s.trim())
        .filter(Boolean)
      if (!opts.length) err = 'Give at least one option, one per line.'
      else if (new Set(opts).size !== opts.length) err = 'Each option can appear only once.'
      out.options = opts
      break
    }
    case 'input_text':
      err = put('min', 'Shortest') ?? put('max', 'Longest')
      if (f.pattern?.trim()) out.pattern = f.pattern.trim()
      break
    case 'counter':
      err = put('initial', 'Starts at') ?? put('step', 'Step') ?? put('minimum', 'Lowest') ?? put('maximum', 'Highest')
      break
    case 'input_datetime': {
      const has = f.has ?? 'both'
      out.has_date = has !== 'time'
      out.has_time = has !== 'date'
      break
    }
    case 'template': {
      out.template_type = f.template_type === 'binary_sensor' ? 'binary_sensor' : 'sensor'
      const state = (f.state ?? '').trim()
      if (!state) err = 'Give the template, like {{ states(\'sensor.outside\') | float(0) + 1 }}.'
      out.state = state
      if (out.template_type === 'sensor' && f.unit_of_measurement?.trim()) out.unit_of_measurement = f.unit_of_measurement.trim()
      break
    }
    case 'group': {
      const t = groupType(f.group_type) ?? 'light'
      out.group_type = t
      const members = [...new Set((f.entities ?? '').split('\n').map((s) => s.trim()).filter(Boolean))]
      if (!members.length) err = 'Pick at least one member.'
      out.entities = members
      if (t === 'sensor') {
        out.aggregate = GROUP_AGGREGATES.find(([a]) => a === f.aggregate)?.[0] ?? 'mean'
        if (f.ignore_non_numeric === 'true') out.ignore_non_numeric = true
        if (f.unit_of_measurement?.trim()) out.unit_of_measurement = f.unit_of_measurement.trim()
      } else if (f.all === 'true') out.all = true
      break
    }
    case 'schedule':
      for (const [day, label] of WEEK) {
        const b = dayBlocks(f[day] ?? '')
        if (typeof b === 'string') {
          err = `${label}: ${b}`
          break
        }
        out[day] = b
      }
      if (!err && WEEK.every(([d]) => !(out[d] as ScheduleBlock[]).length)) err = 'Give the times for at least one day, like 7:00-9:00.'
      break
    case 'timer': {
      const d = (f.duration ?? '').trim()
      if (d && !/^(\d+:)?\d{1,2}:\d{2}$|^\d+$/.test(d)) err = 'Give the duration like 0:05:00, or a number of seconds.'
      else if (d) out.duration = /^\d+$/.test(d) ? Number(d) : d
      if (f.restore === 'true') out.restore = true
      break
    }
  }
  return err ?? out
}
