// The coming-up card's rules: what's big enough to show at a distance, how far away it is in
// words, how the far section is grouped, and the free time between the week's events.
import { t } from '@/i18n'
import { isBar, spanDays, type CalEvent } from './events'
import { HOUR, MINUTE, addDays, addMonths, daysBetween, parseKey, weekStartOf, type DayKey, type Weekday } from './time'

/**
 * How big an event has to be to show, by how far away it starts. Nearer than `weekDays`,
 * everything; nearer than `monthDays`, all-day and multi-day events and blocks of `longHours`
 * or more; nearer than `quarterDays`, multi-day events and ones of about a day (`dayHours`);
 * further, only multi-day events of about `farDays` days or more.
 */
export interface Thresholds {
  weekDays: number
  monthDays: number
  quarterDays: number
  longHours: number
  dayHours: number
  farDays: number
}
export const THRESHOLDS: Thresholds = { weekDays: 7, monthDays: 28, quarterDays: 91, longHours: 3, dayHours: 20, farDays: 3 }

/** How long an event is in days (whole ones when all-day, else hours over 24). */
export const lengthDays = (e: CalEvent): number => (e.allDay ? spanDays(e) : (e.end - e.start) / (24 * HOUR))
const hours = (e: CalEvent) => (e.end - e.start) / HOUR
const multiDay = (e: CalEvent) => (e.allDay ? spanDays(e) >= 2 : hours(e) >= 24)

/** Whether `e` is big enough to show from `today`, by the rules above. */
export function significant(e: CalEvent, today: DayKey, rules: Thresholds = THRESHOLDS): boolean {
  const away = daysBetween(today, e.startDay)
  if (away < rules.weekDays) return true
  if (away < rules.monthDays) return e.allDay || multiDay(e) || hours(e) >= rules.longHours
  if (away < rules.quarterDays) return e.allDay || multiDay(e) || hours(e) >= rules.dayHours
  return e.allDay ? spanDays(e) >= rules.farDays : hours(e) >= rules.farDays * rules.dayHours
}

/** A tile's size, 1 (a few hours) to 4 (a week or more): bigger things look bigger. */
export function weight(e: CalEvent, rules: Thresholds = THRESHOLDS): 1 | 2 | 3 | 4 {
  const days = e.allDay ? spanDays(e) : hours(e) / rules.dayHours
  return days >= 7 ? 4 : days >= rules.farDays ? 3 : days >= 1 ? 2 : 1
}

/** A group of the far section. */
export type Band = { kind: 'next_week' | 'this_month' | 'next_month' } | { kind: 'month'; month: DayKey }

/** The group an event starting on `day` goes in: next week, later this month, next month, then by month. */
export function bandOf(day: DayKey, today: DayKey, first: Weekday): Band {
  if (day < addDays(weekStartOf(today, first), 14)) return { kind: 'next_week' }
  if (day.slice(0, 7) === today.slice(0, 7)) return { kind: 'this_month' }
  if (day < addMonths(today, 2)) return { kind: 'next_month' }
  return { kind: 'month', month: `${day.slice(0, 7)}-01` }
}
const bandId = (b: Band) => (b.kind === 'month' ? b.month : b.kind)

/** Events in their groups, in order (the events are already in time order). */
export function bands(events: CalEvent[], today: DayKey, first: Weekday): { band: Band; events: CalEvent[] }[] {
  const out: { band: Band; events: CalEvent[] }[] = []
  for (const e of events) {
    const band = bandOf(e.startDay, today, first)
    const last = out[out.length - 1]
    if (last && bandId(last.band) === bandId(band)) last.events.push(e)
    else out.push({ band, events: [e] })
  }
  return out
}

/** A group's heading. */
export function bandTitle(b: Band, locale: string): string {
  if (b.kind !== 'month') return t(`cu.band_${b.kind}`)
  const [y, m] = parseKey(b.month)
  return new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric', timeZone: 'UTC' }).format(Date.UTC(y, m - 1, 15))
}

/** How far away a day is: "today", "tomorrow", "in 12 days", "in 3 weeks", "in 2 months". */
export function untilText(day: DayKey, today: DayKey): string {
  const d = daysBetween(today, day)
  if (d <= 0) return t('cu.today')
  if (d === 1) return t('cu.tomorrow')
  if (d < 14) return t('cu.in_days', { count: d })
  if (d < 56) return t('cu.in_weeks', { count: Math.round(d / 7) })
  return t('cu.in_months', { count: Math.round(d / 30.44) })
}

/** A span of time in words: "45 min", "2 h", "1 h 30 min". */
export function durationText(ms: number): string {
  const total = Math.max(0, Math.round(ms / MINUTE))
  const h = Math.floor(total / 60)
  const m = total % 60
  if (!h) return t('cu.min', { count: m })
  return m ? t('cu.h_min', { h, m }) : t('cu.h', { count: h })
}

/** Time until `at`, rounded up to the minute: "in 5 min", "in 1 h 20 min", "in 3 days". */
export function countdownText(now: number, at: number): string {
  const ms = Math.max(0, at - now)
  if (ms < MINUTE) return t('cu.now')
  const rounded = Math.ceil(ms / MINUTE) * MINUTE
  if (rounded >= 48 * HOUR) return t('cu.in_days', { count: Math.round(rounded / (24 * HOUR)) })
  return t('cu.in', { time: durationText(rounded) })
}

/** An event's length in words: "3 days" for all-day and multi-day ones, else hours and minutes. */
export function lengthText(e: CalEvent): string {
  if (isBar(e)) return t('cu.days', { count: Math.max(1, Math.round(lengthDays(e))) })
  return durationText(e.end - e.start)
}

/** How far through `e` it is at `now`, 0 to 1. */
export const progress = (e: CalEvent, now: number): number => (e.end <= e.start ? 1 : Math.min(1, Math.max(0, (now - e.start) / (e.end - e.start))))

/** A stretch of free time between a day's events. */
export interface Gap {
  start: number
  end: number
}

/**
 * Free time of at least `minMinutes` between the timed events in `[from, to)`: the gaps
 * between one event's end and the next one's start, with overlapping events merged. Time
 * before the first event and after the last isn't counted; `from` (now, for today) cuts a gap
 * short, so between events that already ended and the next one it's the time left until then.
 */
export function freeGaps(events: CalEvent[], from: number, to: number, minMinutes = 30): Gap[] {
  const busy = events
    .filter((e) => !isBar(e) && e.start < to)
    .map((e) => [e.start, e.end] as [number, number])
    .sort((a, b) => a[0] - b[0])
  const merged: [number, number][] = []
  for (const b of busy) {
    const last = merged[merged.length - 1]
    if (last && b[0] <= last[1]) last[1] = Math.max(last[1], b[1])
    else merged.push([...b])
  }
  const gaps: Gap[] = []
  for (let i = 1; i < merged.length; i++) {
    const start = Math.max(merged[i - 1]![1], from)
    const end = Math.min(merged[i]![0], to)
    if (end - start >= minMinutes * MINUTE) gaps.push({ start, end })
  }
  return gaps
}

/** A day's list for the week section: its events in order, with the free time between them. */
export type AgendaItem = { kind: 'event'; e: CalEvent } | { kind: 'free'; gap: Gap }
export function withGaps(events: CalEvent[], from: number, to: number, minMinutes = 30): AgendaItem[] {
  const out: AgendaItem[] = []
  const gaps = freeGaps(events, from, to, minMinutes)
  let g = 0
  for (const e of events) {
    while (!isBar(e) && g < gaps.length && gaps[g]!.end <= e.start) out.push({ kind: 'free', gap: gaps[g++]! })
    out.push({ kind: 'event', e })
  }
  return out
}

/** What's on now and what's next, from timed events (all-day ones are the day's backdrop). */
export function nowAndNext(events: CalEvent[], now: number): { current: CalEvent[]; next: CalEvent | null } {
  const timed = events.filter((e) => !isBar(e))
  return {
    current: timed.filter((e) => e.start <= now && e.end > now),
    next: timed.find((e) => e.start > now) ?? null,
  }
}
