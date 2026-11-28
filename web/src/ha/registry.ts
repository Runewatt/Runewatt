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
}

/** The kinds of helper, in the order the Helpers page shows them. */
export const HELPER_DOMAINS = ['input_boolean', 'input_number', 'input_select', 'input_text', 'input_datetime', 'input_button', 'counter', 'timer'] as const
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
  return registry.find((e) => e.platform === domain && e.unique_id === item.id)?.entity_id ?? `${domain}.${item.id}`
}

/**
 * Whether an entity can take a new id: helpers move themselves, and an entity nothing provides yet
 * (shown as a restored placeholder) has nothing to tell. A plugin keeps the id it registered.
 */
export function canChangeId(entry: EntityRegistryEntry, restored: boolean): boolean {
  return (isHelperDomain(entry.platform) && entry.platform === entry.entity_id.split('.')[0]) || restored
}

/** What the entity settings form holds. Empty text means “use the entity's own”. */
export interface EntityForm {
  name: string
  icon: string
  area_id: string
  shown: boolean
  entity_id: string
}

export function formFor(e: EntityRegistryEntry): EntityForm {
  return { name: e.name ?? '', icon: e.icon ?? '', area_id: e.area_id ?? '', shown: !e.hidden_by, entity_id: e.entity_id }
}

/** The fields of `config/entity_registry/update` for what changed, or null if nothing did. */
export function entityPatch(e: EntityRegistryEntry, f: EntityForm): Record<string, unknown> | null {
  const out: Record<string, unknown> = {}
  const text = (v: string) => (v.trim() === '' ? null : v.trim())
  if (text(f.name) !== (e.name ?? null)) out.name = text(f.name)
  if (text(f.icon) !== (e.icon ?? null)) out.icon = text(f.icon)
  if ((f.area_id || null) !== (e.area_id ?? null)) out.area_id = f.area_id || null
  if (f.shown !== !e.hidden_by) out.hidden_by = f.shown ? null : 'user'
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
