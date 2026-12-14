// Demo calendars for the calendar cards: a family, a work and a school calendar, made up
// relative to today in the demo home's time zone. Weekly routines, something on right now and
// something next, and a spread of bigger and smaller things further out, some of which the
// coming-up card leaves out on purpose (a dentist visit in a few weeks, a concert in two months).
import type { RawEvent } from '@/dashboards/calendar/events'
import { addDays, dayKey, weekday, zonedInstant, type DayKey } from '@/dashboards/calendar/time'

export const DEMO_CALENDARS = ['calendar.family', 'calendar.work', 'calendar.school'] as const

interface Weekly {
  days: number[]
  from: number
  to: number
  summary: string
  location?: string
}
interface Once {
  /** Days from today. */
  in: number
  summary: string
  /** All-day: how many days. */
  days?: number
  /** Timed: minutes of the day. */
  from?: number
  to?: number
  location?: string
  description?: string
}

const h = (hour: number, min = 0) => hour * 60 + min

const WEEKLY: Record<string, Weekly[]> = {
  'calendar.family': [
    { days: [0], from: h(10), to: h(11, 30), summary: 'Swimming lessons', location: 'Community pool' },
    { days: [2, 4], from: h(18, 30), to: h(19, 30), summary: 'Soccer practice', location: 'Parc Jarry' },
    { days: [6], from: h(9), to: h(10, 30), summary: 'Farmers market' },
  ],
  'calendar.work': [
    { days: [1, 2, 3, 4, 5], from: h(9), to: h(9, 15), summary: 'Standup' },
    { days: [3], from: h(13), to: h(15), summary: 'Planning', location: 'Room 4B' },
    { days: [5], from: h(16), to: h(17), summary: 'Team demo' },
  ],
  'calendar.school': [{ days: [1, 3], from: h(15, 30), to: h(16, 30), summary: 'Piano lesson' }],
}

const ONCE: Record<string, Once[]> = {
  'calendar.family': [
    { in: 2, from: h(19), to: h(21), summary: 'Dinner at Sam and Priya’s', location: '42 Rue Fabre' },
    { in: 5, days: 2, summary: 'Grandparents visiting' },
    { in: 18, from: h(10), to: h(11), summary: 'Dentist' },
    { in: 20, from: h(19), to: h(22, 30), summary: 'Anniversary dinner', location: 'Le Petit Jardin', description: 'Table for two at 7.\nBring the card from the drawer.' },
    { in: 40, days: 4, summary: 'Ski trip', location: 'Mont-Tremblant', description: 'Chalet check-in after 4 PM.' },
    { in: 52, from: h(20), to: h(23), summary: 'Concert' },
    { in: 61, days: 2, summary: 'Cousin’s wedding', location: 'Quebec City' },
    { in: 100, days: 1, summary: 'Birthday party' },
    { in: 150, days: 9, summary: 'Summer vacation', location: 'Prince Edward Island', description: 'Ferry booked both ways.' },
  ],
  'calendar.work': [
    { in: 1, from: h(11), to: h(15), summary: 'Quarterly review workshop', location: 'Main office' },
    { in: 25, days: 2, summary: 'Team offsite' },
    { in: 120, days: 3, summary: 'Conference', location: 'Toronto' },
  ],
  'calendar.school': [
    { in: 3, days: 1, summary: 'PD day, no school' },
    { in: 9, days: 12, summary: 'Winter break' },
    { in: 33, from: h(9), to: h(15), summary: 'Field trip', location: 'Science museum' },
    { in: 95, days: 5, summary: 'Spring break' },
  ],
}

const iso = (ms: number) => new Date(ms).toISOString()

/**
 * Events of `id` overlapping [start, end), as `runewatt/calendars/events` answers them, or
 * null for a calendar the demo doesn't have.
 */
export function mockCalendarEvents(id: string, start: number, end: number, now: number, zone: string): RawEvent[] | null {
  const weekly = WEEKLY[id]
  if (!weekly) return null
  const today = dayKey(now, zone)
  const out: RawEvent[] = []
  const timed = (k: DayKey, from: number, to: number, e: Omit<RawEvent, 'start' | 'end'>) => {
    const s = zonedInstant(k, from, zone)
    const t = zonedInstant(k, to, zone)
    if (s < end && t > start) out.push({ ...e, start: iso(s), end: iso(t) })
  }
  for (let k = dayKey(start, zone), n = 0; k <= dayKey(end - 1, zone) && n < 400; k = addDays(k, 1), n++) {
    for (const w of weekly) if (w.days.includes(weekday(k))) timed(k, w.from, w.to, { summary: w.summary, location: w.location ?? null, uid: `${id}-${w.summary}`, recurrence_id: k })
  }
  for (const o of ONCE[id] ?? []) {
    const k = addDays(today, o.in)
    const extra = { summary: o.summary, location: o.location ?? null, description: o.description ?? null, uid: `${id}-${o.summary}` }
    if (o.days) {
      const s = zonedInstant(k, 0, zone)
      const t = zonedInstant(addDays(k, o.days), 0, zone)
      if (s < end && t > start) out.push({ ...extra, start: k, end: addDays(k, o.days) })
    } else timed(k, o.from!, o.to!, extra)
  }
  // Something on now and something next, so the cards always have them to show.
  if (id === 'calendar.family') {
    const top = Math.floor(now / 3_600_000) * 3_600_000
    for (const [s, t, summary] of [
      [top - 30 * 60_000, top + 60 * 60_000, 'Homework time'],
      [top + 2 * 3_600_000, top + 3 * 3_600_000, 'Video call with Grandma'],
    ] as const)
      if (s < end && t > start) out.push({ summary, start: iso(s), end: iso(t), uid: `${id}-${summary}` })
  }
  return out.sort((a, b) => a.start.localeCompare(b.start))
}
