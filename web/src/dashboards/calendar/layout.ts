// Where the calendar card draws things: timed events in a day's column, bars across days,
// the month grid and the visible range of each view. Pure functions of events and day keys.
import { isBar, spanDays, type CalEvent } from './events'
import { addDays, addMonths, dayBounds, dayKey, daysBetween, monthStart, wallMinutes, weekStartOf, type DayKey, type Weekday } from './time'

export type View = 'month' | 'week' | 'day' | 'list'
export const VIEWS: View[] = ['month', 'week', 'day', 'list']
/** Days the list view shows at once. */
export const LIST_DAYS = 14
/** The shortest an event is drawn in a day column, in minutes, so it can be read and tapped. */
export const MIN_MINUTES = 20

/** A timed event's piece on one day, in wall-clock minutes from that day's midnight. */
export interface Placed {
  e: CalEvent
  top: number
  bottom: number
  /** Side-by-side position among the events it overlaps. */
  col: number
  cols: number
  /** It began on an earlier day / goes on past this one. */
  fromBefore: boolean
  goesOn: boolean
}

/**
 * Timed events on day `k`, each clipped to the day and placed by wall-clock time (so 9:00 sits
 * on the 9:00 line even on a daylight-saving day), with overlapping ones side by side.
 */
export function placeDay(events: CalEvent[], k: DayKey, zone: string): Placed[] {
  const [from, to] = dayBounds(k, zone)
  const out: Placed[] = []
  for (const e of events) {
    // A zero-length event at midnight still shows; one that ends at midnight belongs to the day before.
    if (isBar(e) || e.start >= to || (e.end <= from && e.start !== from)) continue
    const fromBefore = e.start < from
    const goesOn = e.end > to
    const top = fromBefore ? 0 : wallMinutes(e.start, zone)
    // A wall-clock end at or before the start only happens across a clock change.
    const end = goesOn ? 1440 : e.end === to ? 1440 : wallMinutes(e.end, zone)
    out.push({ e, top, bottom: Math.min(1440, Math.max(end, top + MIN_MINUTES)), col: 0, cols: 1, fromBefore, goesOn })
  }
  return columns(out)
}

/**
 * Side-by-side columns for overlapping items: each group of items that overlap one another
 * (directly or through others) is split into as few columns as fit, first come first placed.
 */
export function columns<T extends { top: number; bottom: number; col: number; cols: number }>(items: T[]): T[] {
  const sorted = [...items].sort((a, b) => a.top - b.top || b.bottom - a.bottom)
  let group: T[] = []
  let ends: number[] = []
  let groupEnd = -Infinity
  const close = () => {
    for (const x of group) x.cols = ends.length
    group = []
    ends = []
  }
  for (const x of sorted) {
    if (x.top >= groupEnd) close()
    let col = ends.findIndex((end) => end <= x.top)
    if (col === -1) col = ends.push(x.bottom) - 1
    else ends[col] = x.bottom
    x.col = col
    group.push(x)
    groupEnd = group.length === 1 ? x.bottom : Math.max(groupEnd, x.bottom)
  }
  close()
  return sorted
}

/** An event drawn across the days of a row (a week of the month, or the week view's top). */
export interface Bar {
  e: CalEvent
  /** First column (day) in the row and how many it covers. */
  col: number
  span: number
  lane: number
  fromBefore: boolean
  goesOn: boolean
}

/**
 * Lanes for the events in the row of `days` days from `first`. Bars (all-day, a day or longer)
 * always; timed events too when `timed`, one column each (the month view lists them under the
 * bars). Longer bars go first so they stay on top, then the earlier ones.
 */
export function barLanes(events: CalEvent[], first: DayKey, days: number, timed = false): Bar[] {
  const end = addDays(first, days)
  const bars: Bar[] = []
  for (const e of events) {
    if (!(timed || isBar(e)) || e.startDay >= end || e.endDay <= first) continue
    const col = Math.max(0, daysBetween(first, e.startDay))
    const last = isBar(e) ? Math.min(days, daysBetween(first, e.endDay)) : col + 1
    bars.push({ e, col, span: Math.max(1, last - col), lane: 0, fromBefore: e.startDay < first, goesOn: e.endDay > end })
  }
  bars.sort((a, b) => a.col - b.col || Number(isBar(b.e)) - Number(isBar(a.e)) || b.span - a.span || a.e.start - b.e.start)
  const lanes: number[] = []
  for (const b of bars) {
    let lane = lanes.findIndex((free) => free <= b.col)
    if (lane === -1) lane = lanes.push(0) - 1
    lanes[lane] = b.col + b.span
    b.lane = lane
  }
  return bars
}

/** How many of a row's bars don't fit in `lanes` lanes, per day. */
export function hiddenPerDay(bars: Bar[], days: number, lanes: number): number[] {
  const hidden = Array.from({ length: days }, () => 0)
  for (const b of bars) if (b.lane >= lanes) for (let c = b.col; c < b.col + b.span; c++) hidden[c]!++
  return hidden
}

/**
 * The hours a time grid shows: the configured day (7 to 22 unless set), widened to fit every
 * event that's on screen.
 */
export function hourWindow(placed: Placed[], dayStart = 7, dayEnd = 22): [number, number] {
  let lo = Math.min(dayStart, dayEnd - 1)
  let hi = Math.max(dayEnd, lo + 1)
  for (const p of placed) {
    lo = Math.min(lo, Math.floor(p.top / 60))
    hi = Math.max(hi, Math.ceil(p.bottom / 60))
  }
  return [Math.max(0, lo), Math.min(24, hi)]
}

/** Where the now line is in day `k`'s column, in wall-clock minutes, or null on other days. */
export function nowMinutes(now: number, k: DayKey, zone: string): number | null {
  return dayKey(now, zone) === k ? wallMinutes(now, zone) : null
}

/** The first day of each week row of `anchor`'s month. */
export function monthWeeks(anchor: DayKey, first: Weekday): DayKey[] {
  const start = monthStart(anchor)
  const next = addMonths(anchor, 1)
  const out: DayKey[] = []
  for (let k = weekStartOf(start, first); k < next; k = addDays(k, 7)) out.push(k)
  return out
}

/** The days a view shows around `anchor`: its first day and how many. */
export function viewRange(view: View, anchor: DayKey, first: Weekday): { first: DayKey; days: number } {
  switch (view) {
    case 'day':
      return { first: anchor, days: 1 }
    case 'week':
      return { first: weekStartOf(anchor, first), days: 7 }
    case 'list':
      return { first: anchor, days: LIST_DAYS }
    case 'month': {
      const weeks = monthWeeks(anchor, first)
      return { first: weeks[0]!, days: weeks.length * 7 }
    }
  }
}

/** The anchor one step back (-1) or on (1) in a view. */
export function step(view: View, anchor: DayKey, dir: -1 | 1): DayKey {
  switch (view) {
    case 'day':
      return addDays(anchor, dir)
    case 'week':
      return addDays(anchor, 7 * dir)
    case 'list':
      return addDays(anchor, LIST_DAYS * dir)
    case 'month':
      return addMonths(anchor, dir)
  }
}

/** A day's events for the list view: bars first (the days they span), then by time. */
export function dayAgenda(events: CalEvent[], k: DayKey): CalEvent[] {
  return events
    .filter((e) => e.startDay <= k && e.endDay > k)
    .sort((a, b) => Number(isBar(b)) - Number(isBar(a)) || (isBar(a) ? spanDays(b) - spanDays(a) : 0) || a.start - b.start)
}
