// A time trigger's `at`: times of day, and entities that hold a time (a date and time helper,
// or a sensor whose device class is timestamp), each with an optional offset.
import type { HassEntities } from '@/ha/types'

export type AtEntry = { kind: 'time'; time: string } | { kind: 'entity'; entity_id: string; offset: string }

/** The domains whose entities can give a time trigger its moment. */
export const TIME_ENTITY_DOMAINS = ['input_datetime', 'sensor']

const isEntityId = (s: string) => /^[a-z0-9_]+\.[a-z0-9_]+$/.test(s.trim())

/** `at` as rows: a string, a list, or `{entity_id, offset}`s. */
export function atEntries(v: unknown): AtEntry[] {
  const xs = Array.isArray(v) ? v : v === undefined || v === null || v === '' ? [] : [v]
  return xs.map((x): AtEntry => {
    if (x && typeof x === 'object') {
      const o = x as Record<string, unknown>
      const offset = o.offset === undefined || o.offset === null ? '' : String(o.offset)
      return { kind: 'entity', entity_id: String(o.entity_id ?? ''), offset: offset === '0' ? '' : offset }
    }
    const s = String(x)
    return isEntityId(s) ? { kind: 'entity', entity_id: s.trim(), offset: '' } : { kind: 'time', time: s }
  })
}

/** Rows back as `at`: one entry alone, more as a list; an entity without an offset as its id. */
export function atValue(entries: AtEntry[]): unknown {
  const xs = entries.map((e) => {
    if (e.kind === 'time') return e.time
    const offset = e.offset.trim()
    return offset && offset !== '0' ? { entity_id: e.entity_id, offset: /^-?\d+(\.\d+)?$/.test(offset) ? Number(offset) : offset } : e.entity_id
  })
  return xs.length === 1 ? xs[0] : xs
}

/** Entities a time trigger can take its moment from, by id. */
export function timeEntityIds(entities: HassEntities): string[] {
  return Object.values(entities)
    .filter((e) => {
      const domain = e.entity_id.split('.')[0]
      return domain === 'input_datetime' || (domain === 'sensor' && e.attributes.device_class === 'timestamp')
    })
    .map((e) => e.entity_id)
    .sort()
}

/** `07:30` from `07:30:00`, for a time input; and back with seconds. */
export function timeInput(v: string): string {
  const m = /^(\d{1,2}):(\d{2})(?::(\d{2}))?$/.exec(v.trim())
  if (!m) return ''
  const hh = m[1]!.padStart(2, '0')
  return m[3] && m[3] !== '00' ? `${hh}:${m[2]}:${m[3]}` : `${hh}:${m[2]}`
}
export function timeOutput(v: string): string {
  const m = /^(\d{2}):(\d{2})(?::(\d{2}))?$/.exec(v.trim())
  return m ? `${m[1]}:${m[2]}:${m[3] ?? '00'}` : v
}
