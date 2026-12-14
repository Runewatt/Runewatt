// Dates and times in words for the calendar cards, in the home's time zone and the reader's
// locale (12 or 24 hours and the week's first day come from it).
import { computed } from 'vue'
import { locale } from '@/i18n'
import { isBar, type CalEvent } from './events'
import { WEEK_STARTS, addDays, firstDayOfWeek, formatLocale, parseKey, type DayKey, type Weekday } from './time'

const formats = new Map<string, Intl.DateTimeFormat>()
function fmt(loc: string, zone: string, o: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const key = `${loc}|${zone}|${JSON.stringify(o)}`
  let f = formats.get(key)
  if (!f) formats.set(key, (f = new Intl.DateTimeFormat(loc, { ...o, timeZone: zone })))
  return f
}
/** A day key as a date to format in UTC (it has no zone of its own). */
const noon = (k: DayKey) => {
  const [y, m, d] = parseKey(k)
  return Date.UTC(y, m - 1, d, 12)
}

/** "9:30 AM" or "09:30". */
export const timeText = (ms: number, zone: string, loc: string) => fmt(loc, zone, { hour: 'numeric', minute: '2-digit' }).format(ms)
/** "9 AM" or "09", for hour lines. */
export const hourText = (h: number, loc: string) => fmt(loc, 'UTC', { hour: 'numeric' }).format(Date.UTC(2000, 0, 1, h))
/** A day in the given style ("Mon", "Monday, March 2", …). */
export const dayText = (k: DayKey, loc: string, o: Intl.DateTimeFormatOptions) => fmt(loc, 'UTC', o).format(noon(k))

/** When an event is, in full: "Monday, March 2", "March 2 – 9", "Monday, March 2, 9:00 – 10:00 AM". */
export function whenText(e: CalEvent, zone: string, loc: string): string {
  if (isBar(e) && e.allDay) {
    const last = addDays(e.endDay, -1)
    const long: Intl.DateTimeFormatOptions = { weekday: 'long', month: 'long', day: 'numeric' }
    if (last === e.startDay) return dayText(e.startDay, loc, long)
    return fmt(loc, 'UTC', { month: 'long', day: 'numeric' }).formatRange(noon(e.startDay), noon(last))
  }
  const o: Intl.DateTimeFormatOptions = { weekday: 'long', month: 'long', day: 'numeric', hour: 'numeric', minute: '2-digit' }
  return e.end > e.start ? fmt(loc, zone, o).formatRange(e.start, e.end) : fmt(loc, zone, o).format(e.start)
}

/** Short dates for a tile: "Mar 2" or "Mar 2 – 9". */
export function datesText(e: CalEvent, loc: string): string {
  const last = addDays(e.endDay, -1)
  const o: Intl.DateTimeFormatOptions = { month: 'short', day: 'numeric' }
  return last <= e.startDay ? dayText(e.startDay, loc, o) : fmt(loc, 'UTC', o).formatRange(noon(e.startDay), noon(last))
}

/** The locale dates are written in, and the day weeks start on unless the card says. */
export function useCalendarLocale(weekStart: () => keyof typeof WEEK_STARTS | undefined) {
  const loc = computed(() => formatLocale(locale.value, typeof navigator === 'undefined' ? [] : navigator.languages ?? [navigator.language]))
  const first = computed<Weekday>(() => {
    const w = weekStart()
    return w ? WEEK_STARTS[w] : firstDayOfWeek(loc.value)
  })
  return { loc, first }
}
