// Events as the calendar cards use them, from `runewatt/calendars/events` answers.
import { DAY, addDays, dayKey, daysBetween, isDayKey, startOfDay, type DayKey } from './time'

/** One event as a calendar provider answers it (docs/calendars.md). */
export interface RawEvent {
  summary: string
  start: string
  end: string
  description?: string | null
  location?: string | null
  uid?: string | null
  recurrence_id?: string | null
}

/** Each calendar's answer: its events, or why it has none. */
export type CalendarAnswers = Record<string, { events?: RawEvent[]; error?: string }>

export interface CalEvent {
  /** Unique within one answer. */
  key: string
  /** The calendar entity it's from. */
  cal: string
  summary: string
  description: string
  location: string
  allDay: boolean
  /** Instants; an all-day event's are its days' bounds in the home time zone. */
  start: number
  end: number
  /** First day it's on. */
  startDay: DayKey
  /** The day after the last day it's on. */
  endDay: DayKey
}

/** Days an event covers (at least 1). */
export const spanDays = (e: CalEvent): number => Math.max(1, daysBetween(e.startDay, e.endDay))
/** Drawn as a bar across days rather than placed by its time: all-day, or a day or longer. */
export const isBar = (e: CalEvent): boolean => e.allDay || e.end - e.start >= DAY

const text = (v: unknown, max: number): string => (typeof v === 'string' ? v.slice(0, max) : '')

/** One provider event in the home zone, or null when it's malformed. */
export function toEvent(raw: RawEvent, cal: string, zone: string, key: string): CalEvent | null {
  if (!raw || typeof raw !== 'object') return null
  const base = { key, cal, summary: text(raw.summary, 300).trim(), description: text(raw.description, 4000), location: text(raw.location, 300) }
  if (isDayKey(raw.start) && isDayKey(raw.end)) {
    const endDay = raw.end > raw.start ? raw.end : addDays(raw.start, 1)
    return { ...base, allDay: true, start: startOfDay(raw.start, zone), end: startOfDay(endDay, zone), startDay: raw.start, endDay }
  }
  const start = Date.parse(raw.start)
  const end = Date.parse(raw.end)
  if (!Number.isFinite(start) || !Number.isFinite(end) || isDayKey(raw.start) || isDayKey(raw.end)) return null
  const stop = Math.max(start, end)
  // The day holding its last instant; an event ending at midnight isn't on the next day.
  const last = dayKey(stop > start ? stop - 1 : start, zone)
  return { ...base, allDay: false, start, end: stop, startDay: dayKey(start, zone), endDay: addDays(last, 1) }
}

/** Chronological; all-day before timed on the same start, longer first. */
export function byStart(a: CalEvent, b: CalEvent): number {
  return a.start - b.start || Number(b.allDay) - Number(a.allDay) || b.end - a.end || a.summary.localeCompare(b.summary)
}

/**
 * All-day events with the same name on the same calendar that meet or overlap become one
 * event across all their days. Calendars often write a break or a trip as one all-day event a
 * day (a daily repeat), which would otherwise show as a tile or bar per day. `events` must be
 * in `byStart` order; the result is too.
 */
export function mergeRepeats(events: CalEvent[]): CalEvent[] {
  const out: CalEvent[] = []
  const open = new Map<string, CalEvent>()
  for (const e of events) {
    if (!e.allDay || !e.summary) {
      out.push(e)
      continue
    }
    const id = `${e.cal}\u0000${e.summary}`
    const run = open.get(id)
    if (run && e.startDay <= run.endDay) {
      if (e.endDay > run.endDay) {
        run.endDay = e.endDay
        run.end = e.end
      }
      continue
    }
    const copy = { ...e }
    open.set(id, copy)
    out.push(copy)
  }
  return out
}

/** Every calendar's events in the home zone, and the calendars that couldn't answer. */
export function fromAnswers(answers: CalendarAnswers, zone: string): { events: CalEvent[]; unavailable: string[] } {
  const events: CalEvent[] = []
  const unavailable: string[] = []
  for (const [cal, answer] of Object.entries(answers)) {
    if (!Array.isArray(answer?.events)) {
      unavailable.push(cal)
      continue
    }
    answer.events.forEach((raw, i) => {
      const e = toEvent(raw, cal, zone, `${cal}#${i}`)
      if (e) events.push(e)
    })
  }
  return { events: mergeRepeats(events.sort(byStart)), unavailable: unavailable.sort() }
}

/** Events that touch the days `[first, first + days)`. */
export const touching = (events: CalEvent[], first: DayKey, days: number): CalEvent[] => {
  const end = addDays(first, days)
  return events.filter((e) => e.startDay < end && e.endDay > first)
}

/**
 * Colors for calendars: picked ones first, then a palette that reads on light and dark
 * surfaces. Always hex, so the editor's color input can show it.
 */
export const PALETTE = ['#4f7cff', '#e5484d', '#30a46c', '#f2a33a', '#8e4ec6', '#12a594', '#d6409f', '#978365']
export function calendarColor(index: number, picked: readonly string[] | undefined): string {
  return picked?.[index] ?? PALETTE[index % PALETTE.length]!
}
