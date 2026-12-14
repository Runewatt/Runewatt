import { describe, expect, it } from 'vitest'
import {
  HOUR,
  addDays,
  addMonths,
  dayBounds,
  dayKey,
  daysBetween,
  firstDayOfWeek,
  formatLocale,
  isDayKey,
  knownZone,
  startOfDay,
  wallMinutes,
  weekStartOf,
  weekday,
  zonedInstant,
} from './time'

const TO = 'America/Toronto'
const at = (iso: string) => Date.parse(iso)

describe('day keys', () => {
  it('do calendar arithmetic across months, years and leap days', () => {
    expect(addDays('2026-12-31', 1)).toBe('2027-01-01')
    expect(addDays('2028-03-01', -1)).toBe('2028-02-29')
    expect(daysBetween('2026-12-14', '2027-01-14')).toBe(31)
    expect(daysBetween('2026-12-14', '2026-12-01')).toBe(-13)
    expect(weekday('2026-12-14')).toBe(1)
    expect(addMonths('2026-12-14', 1)).toBe('2027-01-01')
    expect(addMonths('2026-01-31', -1)).toBe('2025-12-01')
    expect(isDayKey('2026-02-30')).toBe(true) // Date.UTC rolls it over; providers don't send it
    expect(isDayKey('2026-12-14T09:00:00Z')).toBe(false)
  })

  it('start weeks on the day asked', () => {
    expect(weekStartOf('2026-12-14', 0)).toBe('2026-12-13')
    expect(weekStartOf('2026-12-14', 1)).toBe('2026-12-14')
    expect(weekStartOf('2026-12-14', 6)).toBe('2026-12-12')
    expect(weekStartOf('2026-12-19', 6)).toBe('2026-12-19')
  })

  it('follow the home time zone, not UTC', () => {
    // 03:30 UTC is still the evening before in Toronto.
    expect(dayKey(at('2026-12-15T03:30:00Z'), TO)).toBe('2026-12-14')
    expect(dayKey(at('2026-12-15T03:30:00Z'), 'UTC')).toBe('2026-12-15')
    expect(dayKey(at('2026-12-15T03:30:00Z'), 'Asia/Tokyo')).toBe('2026-12-15')
  })
})

describe('days in a time zone', () => {
  it('are 24 hours most days, 23 when clocks go forward and 25 when they go back', () => {
    const len = (k: string) => {
      const [a, b] = dayBounds(k, TO)
      return (b - a) / HOUR
    }
    expect(len('2026-12-14')).toBe(24)
    expect(len('2026-03-08')).toBe(23)
    expect(len('2026-11-01')).toBe(25)
    expect(startOfDay('2026-03-08', TO)).toBe(at('2026-03-08T05:00:00Z'))
    expect(startOfDay('2026-03-09', TO)).toBe(at('2026-03-09T04:00:00Z'))
  })

  it('place wall-clock times on daylight-saving days', () => {
    // 9:00 is EDT after the spring change, EST after the fall one.
    expect(zonedInstant('2026-03-08', 9 * 60, TO)).toBe(at('2026-03-08T13:00:00Z'))
    expect(zonedInstant('2026-11-01', 9 * 60, TO)).toBe(at('2026-11-01T14:00:00Z'))
    // 2:30 doesn't exist on the spring day: it lands after the jump, at 3:30.
    expect(zonedInstant('2026-03-08', 150, TO)).toBe(at('2026-03-08T07:30:00Z'))
    // 1:30 happens twice on the fall day: the first one.
    expect(zonedInstant('2026-11-01', 90, TO)).toBe(at('2026-11-01T05:30:00Z'))
    expect(wallMinutes(at('2026-03-08T13:00:00Z'), TO)).toBe(540)
    expect(wallMinutes(at('2026-11-01T14:00:00Z'), TO)).toBe(540)
  })

  it('fall back to UTC for a zone the browser does not know', () => {
    expect(knownZone(TO)).toBe(TO)
    expect(knownZone('Nowhere/Atlantis')).toBe('UTC')
    expect(knownZone(undefined)).toBe('UTC')
  })
})

describe('locale', () => {
  it('starts weeks where the language and region do', () => {
    expect(firstDayOfWeek('en-US')).toBe(0)
    expect(firstDayOfWeek('en-GB')).toBe(1)
    expect(firstDayOfWeek('de')).toBe(1)
    expect(firstDayOfWeek('ar-EG')).toBe(6)
    expect(firstDayOfWeek('not a tag')).toBe(1)
  })

  it('takes the region from the browser when the language matches', () => {
    expect(formatLocale('en', ['en-GB', 'fr-FR'])).toBe('en-GB')
    expect(formatLocale('en', ['fr-FR'])).toBe('en')
    expect(formatLocale('fr', ['en-GB', 'fr-CA'])).toBe('fr-CA')
    expect(formatLocale('pt-BR', ['pt-PT'])).toBe('pt-BR')
  })
})
