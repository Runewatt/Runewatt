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

/** A row of the feed: a day's heading, or an entry. */
export type Row = { kind: 'day'; key: string; day: number } | { kind: 'entry'; key: string; entry: LogbookEntry }

/** Entries (newest first) with a heading before each local day's first. */
export function rows(list: LogbookEntry[]): Row[] {
  const out: Row[] = []
  let day = NaN
  for (const x of list) {
    const d = new Date(x.when * 1000)
    const start = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()
    if (start !== day) {
      day = start
      out.push({ kind: 'day', key: `d${start}`, day: start })
    }
    out.push({ kind: 'entry', key: keyOf(x), entry: x })
  }
  return out
}

/** Splits `ids` into the server's batches. */
export function batches(ids: string[], size = BATCH): string[][] {
  const out: string[][] = []
  for (let i = 0; i < ids.length; i += size) out.push(ids.slice(i, i + size))
  return out
}
