// Calendar dates in the home's time zone, with Intl only (no date library). A day is a
// `YYYY-MM-DD` key; its bounds are real instants, so a daylight-saving day is 23 or 25 hours
// long, while event placement goes by wall-clock time so it lines up with the hour labels.

/** A calendar day, `YYYY-MM-DD`. */
export type DayKey = string
/** 0 = Sunday … 6 = Saturday. */
export type Weekday = number

export const MINUTE = 60_000
export const HOUR = 60 * MINUTE
export const DAY = 24 * HOUR

const formats = new Map<string, Intl.DateTimeFormat>()
function partsFormat(zone: string): Intl.DateTimeFormat {
  let f = formats.get(zone)
  if (!f) {
    f = new Intl.DateTimeFormat('en-US', {
      timeZone: zone, calendar: 'iso8601', numberingSystem: 'latn', hourCycle: 'h23',
      year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric', second: 'numeric',
    })
    formats.set(zone, f)
  }
  return f
}

/** A zone the browser knows, else UTC. */
export function knownZone(zone: string | undefined | null): string {
  if (!zone) return 'UTC'
  try {
    partsFormat(zone)
    return zone
  } catch {
    return 'UTC'
  }
}

export interface WallTime {
  y: number
  m: number
  d: number
  h: number
  min: number
  s: number
}

/** The wall-clock date and time at `ms` in `zone`. */
export function wallTime(ms: number, zone: string): WallTime {
  const p: Record<string, number> = {}
  for (const x of partsFormat(zone).formatToParts(new Date(ms))) if (x.type !== 'literal') p[x.type] = Number(x.value)
  return { y: p.year!, m: p.month!, d: p.day!, h: p.hour! % 24, min: p.minute!, s: p.second! }
}

const pad = (n: number, w = 2) => String(n).padStart(w, '0')
export const keyOf = (y: number, m: number, d: number): DayKey => `${pad(y, 4)}-${pad(m)}-${pad(d)}`
export function parseKey(k: DayKey): [number, number, number] {
  const [y, m, d] = k.split('-').map(Number)
  return [y!, m!, d!]
}
export const isDayKey = (s: unknown): s is DayKey => typeof s === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(s) && Number.isFinite(Date.UTC(...splitUtc(s)))
const splitUtc = (k: string): [number, number, number] => {
  const [y, m, d] = parseKey(k)
  return [y, m - 1, d]
}

/** The day `ms` falls on in `zone`. */
export function dayKey(ms: number, zone: string): DayKey {
  const w = wallTime(ms, zone)
  return keyOf(w.y, w.m, w.d)
}

/** Calendar arithmetic on day keys (no time zone involved). */
export function addDays(k: DayKey, n: number): DayKey {
  const t = new Date(Date.UTC(...splitUtc(k)) + n * DAY)
  return keyOf(t.getUTCFullYear(), t.getUTCMonth() + 1, t.getUTCDate())
}
/** Whole days from `a` to `b` (negative when `b` is earlier). */
export const daysBetween = (a: DayKey, b: DayKey): number => Math.round((Date.UTC(...splitUtc(b)) - Date.UTC(...splitUtc(a))) / DAY)
export const weekday = (k: DayKey): Weekday => new Date(Date.UTC(...splitUtc(k))).getUTCDay()
/** The first day of the month `n` months after `k`'s. */
export function addMonths(k: DayKey, n: number): DayKey {
  const [y, m] = parseKey(k)
  const i = y * 12 + (m - 1) + n
  return keyOf(Math.floor(i / 12), (i % 12) + 1, 1)
}
export const monthStart = (k: DayKey): DayKey => `${k.slice(0, 8)}01`
/** The day the week holding `k` starts on. */
export const weekStartOf = (k: DayKey, first: Weekday): DayKey => addDays(k, -((weekday(k) - first + 7) % 7))

/** Offset of `zone` from UTC at `ms`, in ms (seconds dropped). */
function offset(ms: number, zone: string): number {
  const w = wallTime(ms, zone)
  return Date.UTC(w.y, w.m - 1, w.d, w.h, w.min, w.s) - Math.floor(ms / 1000) * 1000
}

/**
 * The instant of wall-clock `minutes` after midnight on day `k` in `zone`. A time skipped by a
 * clock change lands just after it; a repeated one picks its first occurrence.
 */
export function zonedInstant(k: DayKey, minutes: number, zone: string): number {
  const guess = Date.UTC(...splitUtc(k)) + minutes * MINUTE
  // The offsets in force a day either side; a time is real under one or both of them.
  const before = offset(guess - DAY, zone)
  const after = offset(guess + DAY, zone)
  const real = [before, after].map((o) => guess - o).filter((t) => offset(t, zone) === guess - t)
  return real.length ? Math.min(...real) : guess - before
}

/** When day `k` starts in `zone` (its first instant, even where midnight is skipped). */
export function startOfDay(k: DayKey, zone: string): number {
  let t = zonedInstant(k, 0, zone)
  for (let i = 0; i < 3 && dayKey(t, zone) < k; i++) t += HOUR
  return t
}

/** The instants day `k` covers in `zone`, end excluded. */
export const dayBounds = (k: DayKey, zone: string): [number, number] => [startOfDay(k, zone), startOfDay(addDays(k, 1), zone)]

/** Minutes since the wall-clock midnight of the day `ms` falls on. */
export function wallMinutes(ms: number, zone: string): number {
  const w = wallTime(ms, zone)
  return w.h * 60 + w.min + w.s / 60
}

// Regions whose weeks start on Sunday or Saturday; everywhere else, Monday (CLDR).
const SUNDAY = new Set('AG AS BD BR BS BT BW BZ CA CN CO DM DO ET GT GU HK HN ID IL IN JM JP KE KH KR LA MH MM MO MT MX MZ NI NP PA PE PH PK PR PT PY SA SG SV TH TT TW UM US VE VI WS YE ZA ZW'.split(' '))
const SATURDAY = new Set('AE AF BH DJ DZ EG IQ IR JO KW LY OM QA SD SY'.split(' '))

/** The day weeks start on where `tag` (a BCP 47 locale) is spoken. */
export function firstDayOfWeek(tag: string): Weekday {
  try {
    const l = new Intl.Locale(tag) as Intl.Locale & { getWeekInfo?: () => { firstDay: number }; weekInfo?: { firstDay: number } }
    const info = l.getWeekInfo?.() ?? l.weekInfo
    if (info && Number.isInteger(info.firstDay)) return info.firstDay % 7
    const region = l.maximize().region ?? ''
    return SUNDAY.has(region) ? 0 : SATURDAY.has(region) ? 6 : 1
  } catch {
    return 1
  }
}

/**
 * The locale to format dates with: the app's language, with the browser's region when the
 * browser reads the same language ("en" + "en-GB" → "en-GB"), so the clock and the week's
 * first day follow where the person is.
 */
export function formatLocale(app: string, browser: readonly string[]): string {
  if (app.includes('-')) return app
  const lang = app.toLowerCase()
  return browser.find((b) => b.includes('-') && b.split('-')[0]!.toLowerCase() === lang) ?? app
}

export const WEEK_STARTS: Record<'sunday' | 'monday' | 'saturday', Weekday> = { sunday: 0, monday: 1, saturday: 6 }
