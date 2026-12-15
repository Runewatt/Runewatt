// The logbook's entries (docs/ui.md, "Logbook"): what `logbook/get_events` and
// `logbook/event_stream` return, said as a sentence ("Front door opened", "Kitchen light turned
// off by the Kitchen motion automation"), and grouped by day for the page.
import type { HassEntity } from '@/ha/types'
import { t, type Key } from '@/i18n'
import { byActor, type ActivityEntry } from '@/tokens/activity'
import { stateLabel } from '@/utils/entity'
import { rangeOf, type HistoryState, type Range } from '@/history/model'

/** One entry, as the server sends it. */
export interface LogbookEntry {
  /** Epoch seconds. */
  when: number
  entity_id: string
  state: string
  name?: string
  context_id?: string
  context_user_id?: string
  context_event_type?: string
  context_domain?: string
  context_service?: string
  context_name?: string
  /** Who or what made the change, as the activity log shows it to this token. */
  context_actor?: ActivityEntry['actor']
}

/** The longest window the server reads at once. */
export const MAX_SPAN = 31 * 86_400_000
/** Entries the server sends at most (the newest), and the page keeps. */
export const MAX_ENTRIES = 5000
/** Entities one request may name. */
export const BATCH = 100

/** The page's window: History's, held to what the server reads at once. */
export function logbookRange(s: Pick<HistoryState, 'preset' | 'start' | 'end'>, now = Date.now()): Range {
  const r = rangeOf(s, now)
  return r.end - r.start > MAX_SPAN ? { start: r.end - MAX_SPAN, end: r.end } : r
}

/** Entities that change all the time aren't in the logbook: counters, proximity, and sensors
 *  with a unit or a state class (as the server leaves them out). */
export function isContinuous(e: HassEntity | undefined, entityId = e?.entity_id ?? ''): boolean {
  const d = entityId.split('.')[0]
  if (d === 'counter' || d === 'proximity') return true
  if (d !== 'sensor' || !e) return false
  const a = e.attributes
  return (a.unit_of_measurement != null && a.unit_of_measurement !== '') || a.state_class != null
}

const OPENINGS = new Set(['door', 'window', 'garage_door', 'opening'])
const MOTION = new Set(['motion', 'occupancy', 'presence'])

/** What happened, after the entity's name: "opened", "turned off", "changed to Heat". */
export function phrase(entityId: string, state: string, e?: HassEntity): string {
  const d = entityId.split('.')[0]
  if (state === 'unavailable') return t('logb.unavailable')
  if (state === 'unknown') return t('logb.unknown')
  const dc = String(e?.attributes.device_class ?? '')
  if (d === 'binary_sensor') {
    const on = state === 'on'
    if (OPENINGS.has(dc)) return t(on ? 'logb.opened' : 'logb.closed')
    if (MOTION.has(dc)) return t(on ? 'logb.motion' : 'logb.clear')
    if (dc === 'moisture') return t(on ? 'logb.wet' : 'logb.dry')
    if (dc === 'smoke' || dc === 'gas' || dc === 'carbon_monoxide') return t(on ? 'logb.detected' : 'logb.clear')
  }
  const fixed: Record<string, Key> = {
    'lock.locked': 'logb.locked',
    'lock.unlocked': 'logb.unlocked',
    'lock.jammed': 'logb.jammed',
    'cover.open': 'logb.opened',
    'cover.closed': 'logb.closed',
    'cover.opening': 'logb.opening',
    'cover.closing': 'logb.closing',
    'person.home': 'logb.arrived',
    'person.not_home': 'logb.left',
    'device_tracker.home': 'logb.arrived',
    'device_tracker.not_home': 'logb.left',
  }
  const key = fixed[`${d}.${state}`]
  if (key) return t(key)
  if (state === 'on') return t('logb.turned_on')
  if (state === 'off') return t('logb.turned_off')
  if (d === 'button' || d === 'input_button' || d === 'scene') return t('logb.pressed')
  const label = e ? stateLabel({ ...e, state }) : state.replace(/_/g, ' ')
  return t('logb.changed_to', { state: label })
}

/** Who or what made it happen, when known: "by the Kitchen motion automation", "by Sam, from the app". */
export function cause(x: LogbookEntry): string {
  if (x.context_actor) return byActor(x.context_actor)
  if (x.context_event_type === 'automation_triggered') return x.context_name ? t('by.automation_named', { name: x.context_name }) : t('by.automation')
  if (x.context_event_type === 'script_started') return x.context_name ? t('by.script_named', { name: x.context_name }) : t('by.script')
  return ''
}

const keyOf = (x: LogbookEntry) => `${x.entity_id}|${x.when}|${x.state}`

/** `more` added to `list` (newest first), without repeats, keeping the newest `max`. */
export function merge(list: LogbookEntry[], more: LogbookEntry[], max = MAX_ENTRIES): LogbookEntry[] {
  if (!more.length) return list
  const seen = new Set(list.map(keyOf))
  const out = list.slice()
  for (const x of more) if (!seen.has(keyOf(x))) (seen.add(keyOf(x)), out.push(x))
  out.sort((a, b) => b.when - a.when || a.entity_id.localeCompare(b.entity_id))
  return out.length > max ? out.slice(0, max) : out
}

/** A row of the feed: a day's heading, an entry, or a run of one thing going back and forth
 *  (a sensor on the edge of a threshold), folded into one row that opens to show each change. */
export type Row =
  | { kind: 'day'; key: string; day: number }
  | { kind: 'entry'; key: string; entry: LogbookEntry; inFlap?: boolean }
  | { kind: 'flap'; key: string; entry: LogbookEntry; other: string; count: number; open: boolean }

/** Changes of one thing this close together, between the same two states, are one run. */
export const FLAP_GAP_S = 15 * 60
/** A run folds once it has this many changes. */
export const FLAP_MIN = 4

const startOfDay = (when: number) => {
  const d = new Date(when * 1000)
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()
}
// Only changes nobody made fold: a person or an automation doing something is always news.
const unprompted = (x: LogbookEntry) => !x.context_actor && !x.context_user_id && !x.context_event_type

/** Runs of `list` (newest first) that fold: each run's entries' indexes, newest first. */
function flaps(list: LogbookEntry[]): number[][] {
  const out: number[][] = []
  const open = new Map<string, { at: number[]; states: Set<string>; day: number }>()
  const close = (id: string) => {
    const r = open.get(id)
    if (r && r.at.length >= FLAP_MIN && r.states.size === 2) out.push(r.at)
    open.delete(id)
  }
  list.forEach((x, i) => {
    const day = startOfDay(x.when)
    const r = open.get(x.entity_id)
    const fits =
      r &&
      unprompted(x) &&
      r.day === day &&
      list[r.at[r.at.length - 1]!]!.when - x.when <= FLAP_GAP_S &&
      (r.states.has(x.state) || r.states.size < 2)
    if (r && fits) {
      r.at.push(i)
      r.states.add(x.state)
      return
    }
    close(x.entity_id)
    if (unprompted(x)) open.set(x.entity_id, { at: [i], states: new Set([x.state]), day })
  })
  for (const id of [...open.keys()]) close(id)
  return out
}

/** The feed's rows for `list` (newest first): day headings, entries, and runs folded unless
 *  their key is in `opened`. */
export function rows(list: LogbookEntry[], opened: ReadonlySet<string> = new Set()): Row[] {
  const head = new Map<number, { run: number[]; key: string }>()
  // A folded run's other changes are left out; an opened run's stay in their place in time.
  const folded = new Set<number>()
  const inner = new Set<number>()
  for (const run of flaps(list)) {
    const key = `f${keyOf(list[run[0]!]!)}`
    head.set(run[0]!, { run, key })
    const open = opened.has(key)
    for (const i of run) if (open) inner.add(i)
    else if (i !== run[0]) folded.add(i)
  }
  const out: Row[] = []
  let day = NaN
  list.forEach((x, i) => {
    if (folded.has(i)) return
    const start = startOfDay(x.when)
    if (start !== day) {
      day = start
      out.push({ kind: 'day', key: `d${start}`, day: start })
    }
    const h = head.get(i)
    if (h) {
      const other = h.run.map((j) => list[j]!.state).find((st) => st !== x.state)!
      out.push({ kind: 'flap', key: h.key, entry: x, other, count: h.run.length, open: opened.has(h.key) })
      if (!opened.has(h.key)) return
    }
    out.push(inner.has(i) ? { kind: 'entry', key: keyOf(x), entry: x, inFlap: true } : { kind: 'entry', key: keyOf(x), entry: x })
  })
  return out
}

/** Splits `ids` into the server's batches. */
export function batches(ids: string[], size = BATCH): string[][] {
  const out: string[][] = []
  for (let i = 0; i < ids.length; i += size) out.push(ids.slice(i, i + size))
  return out
}
