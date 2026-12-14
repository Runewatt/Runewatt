import { describe, expect, it } from 'vitest'
import { toEvent, type CalEvent } from './events'
import {
  THRESHOLDS,
  bandOf,
  bandTitle,
  bands,
  countdownText,
  durationText,
  freeGaps,
  lengthText,
  nowAndNext,
  progress,
  significant,
  untilText,
  weight,
  withGaps,
} from './comingUp'
import { HOUR, MINUTE, addDays, zonedInstant } from './time'
import { mockCalendarEvents } from '@/ha/mockCalendar'
import { fromAnswers } from './events'

const TO = 'America/Toronto'
const TODAY = '2026-12-14' // a Monday
let n = 0
/** An all-day event `days` long, `away` days from today. */
function allDay(away: number, days = 1, summary = `a${++n}`): CalEvent {
  const k = addDays(TODAY, away)
  return toEvent({ summary, start: k, end: addDays(k, days) }, 'calendar.family', TO, summary)!
}
/** A timed event `hours` long starting at `hour` o'clock, `away` days from today. */
function timed(away: number, hour: number, hours: number, summary = `t${++n}`): CalEvent {
  const s = zonedInstant(addDays(TODAY, away), hour * 60, TO)
  return toEvent({ summary, start: new Date(s).toISOString(), end: new Date(s + hours * HOUR).toISOString() }, 'calendar.family', TO, summary)!
}

describe('what is big enough to show', () => {
  it('shows everything in the first week', () => {
    expect(significant(timed(0, 9, 0.25), TODAY)).toBe(true)
    expect(significant(timed(6, 9, 1), TODAY)).toBe(true)
  })

  it('needs all-day, multi-day or a long block from one to four weeks out', () => {
    expect(significant(timed(7, 9, 1), TODAY)).toBe(false)
    expect(significant(timed(18, 10, 1), TODAY)).toBe(false)
    expect(significant(timed(20, 19, 3.5), TODAY)).toBe(true)
    expect(significant(timed(20, 19, 3), TODAY)).toBe(true)
    expect(significant(timed(20, 19, 2.9), TODAY)).toBe(false)
    expect(significant(allDay(20), TODAY)).toBe(true)
    expect(significant(timed(27, 18, 30), TODAY)).toBe(true)
  })

  it('needs about a day or more from one to three months out', () => {
    expect(significant(timed(28, 19, 3.5), TODAY)).toBe(false)
    expect(significant(timed(52, 20, 3), TODAY)).toBe(false)
    expect(significant(timed(52, 8, 12), TODAY)).toBe(false)
    expect(significant(timed(52, 2, 20), TODAY)).toBe(true)
    expect(significant(allDay(60), TODAY)).toBe(true)
    expect(significant(allDay(90, 2), TODAY)).toBe(true)
  })

  it('needs three days or more from three months out', () => {
    expect(significant(allDay(91), TODAY)).toBe(false)
    expect(significant(allDay(100, 2), TODAY)).toBe(false)
    expect(significant(allDay(100, 3), TODAY)).toBe(true)
    expect(significant(allDay(150, 9), TODAY)).toBe(true)
    expect(significant(timed(120, 9, 48), TODAY)).toBe(false)
    expect(significant(timed(120, 9, 72), TODAY)).toBe(true)
  })

  it('takes other thresholds', () => {
    expect(significant(timed(20, 19, 3.5), TODAY, { ...THRESHOLDS, longHours: 5 })).toBe(false)
    expect(significant(timed(10, 9, 1), TODAY, { ...THRESHOLDS, weekDays: 14 })).toBe(true)
    expect(significant(allDay(100, 2), TODAY, { ...THRESHOLDS, farDays: 2 })).toBe(true)
  })

  it('makes bigger things bigger tiles', () => {
    expect(weight(timed(20, 19, 3.5))).toBe(1)
    expect(weight(allDay(20))).toBe(2)
    expect(weight(allDay(40, 4))).toBe(3)
    expect(weight(allDay(150, 9))).toBe(4)
  })

  it('leaves the small far-off things in the demo calendars out', () => {
    const now = zonedInstant(TODAY, 12 * 60, TO)
    const start = zonedInstant(addDays(TODAY, 7), 0, TO)
    const end = zonedInstant(addDays(TODAY, 183), 0, TO)
    const answers = Object.fromEntries(['calendar.family', 'calendar.work', 'calendar.school'].map((id) => [id, { events: mockCalendarEvents(id, start, end, now, TO)! }]))
    const shown = fromAnswers(answers, TO).events.filter((e) => e.startDay >= addDays(TODAY, 7) && significant(e, TODAY))
    const names = shown.map((e) => e.summary)
    expect(names).toEqual(expect.arrayContaining(['Winter break', 'Anniversary dinner', 'Team offsite', 'Ski trip', 'Cousin’s wedding', 'Spring break', 'Conference', 'Summer vacation']))
    for (const gone of ['Dentist', 'Field trip', 'Concert', 'Birthday party', 'Standup', 'Swimming lessons']) expect(names).not.toContain(gone)
    expect(mockCalendarEvents('calendar.nope', start, end, now, TO)).toBeNull()
  })
})

describe('far section groups', () => {
  it('go next week, later this month, next month, then by month', () => {
    expect(bandOf('2026-12-22', TODAY, 1)).toEqual({ kind: 'next_week' })
    expect(bandOf('2026-12-29', TODAY, 1)).toEqual({ kind: 'this_month' })
    expect(bandOf('2027-01-10', TODAY, 1)).toEqual({ kind: 'next_month' })
    expect(bandOf('2027-02-05', TODAY, 1)).toEqual({ kind: 'month', month: '2027-02-01' })
    // With Sunday weeks, next week ends a day sooner.
    expect(bandOf('2026-12-27', TODAY, 0)).toEqual({ kind: 'this_month' })
    expect(bandOf('2026-12-27', TODAY, 1)).toEqual({ kind: 'next_week' })
  })

  it('keep events in order under their headings', () => {
    const list = [allDay(9, 12, 'break'), allDay(16, 1, 'party'), allDay(40, 4, 'ski'), allDay(61, 2, 'wedding'), allDay(65, 3, 'trip')]
    const got = bands(list, TODAY, 1).map((g) => [bandTitle(g.band, 'en-US'), g.events.map((e) => e.summary)])
    expect(got).toEqual([
      ['Next week', ['break']],
      ['Later this month', ['party']],
      ['Next month', ['ski']],
      ['February 2027', ['wedding', 'trip']],
    ])
  })
})

describe('words for time', () => {
  it('say how far away a day is', () => {
    const away = (d: number) => untilText(addDays(TODAY, d), TODAY)
    expect([0, 1, 2, 12, 13].map(away)).toEqual(['Today', 'Tomorrow', 'In 2 days', 'In 12 days', 'In 13 days'])
    expect([14, 21, 55].map(away)).toEqual(['In 2 weeks', 'In 3 weeks', 'In 8 weeks'])
    expect([56, 61, 150, 365].map(away)).toEqual(['In 2 months', 'In 2 months', 'In 5 months', 'In 12 months'])
    expect(away(-3)).toBe('Today')
  })

  it('say how long', () => {
    expect(durationText(45 * MINUTE)).toBe('45 min')
    expect(durationText(2 * HOUR)).toBe('2 h')
    expect(durationText(90 * MINUTE)).toBe('1 h 30 min')
    expect(lengthText(timed(3, 9, 1.5))).toBe('1 h 30 min')
    expect(lengthText(allDay(40, 4))).toBe('4 days')
    expect(lengthText(allDay(40))).toBe('1 day')
    expect(lengthText(timed(3, 18, 30))).toBe('1 day')
  })

  it('count down, rounding up to the minute', () => {
    const now = Date.parse('2026-12-14T15:00:00Z')
    expect(countdownText(now, now - MINUTE)).toBe('Now')
    expect(countdownText(now, now + 30_000)).toBe('Now')
    expect(countdownText(now, now + 61_000)).toBe('In 2 min')
    expect(countdownText(now, now + 80 * MINUTE)).toBe('In 1 h 20 min')
    expect(countdownText(now, now + 47 * HOUR)).toBe('In 47 h')
    expect(countdownText(now, now + 50 * HOUR)).toBe('In 2 days')
  })
})

describe('today and the week', () => {
  const day = [timed(0, 9, 1, 'standup'), timed(0, 10.25, 0.75, 'review'), timed(0, 13, 1, 'lunch'), timed(0, 13.5, 1, 'call'), allDay(0, 1, 'holiday'), timed(0, 17, 1, 'gym')]

  it('finds free time between events, merging overlaps and skipping short gaps', () => {
    const [from, to] = [zonedInstant(TODAY, 0, TO), zonedInstant(addDays(TODAY, 1), 0, TO)]
    const gaps = freeGaps(day, from, to).map((g) => [(g.start - from) / HOUR, (g.end - from) / HOUR])
    expect(gaps).toEqual([
      [11, 13],
      [14.5, 17],
    ])
    // From now (noon): the gap before lunch is cut short.
    const noon = zonedInstant(TODAY, 12 * 60, TO)
    expect(freeGaps(day, noon, to).map((g) => [(g.start - from) / HOUR, (g.end - from) / HOUR])).toEqual([
      [12, 13],
      [14.5, 17],
    ])
    expect(freeGaps(day, from, to, 150)).toHaveLength(1)
  })

  it('lists events with the free time in between', () => {
    const [from, to] = [zonedInstant(TODAY, 0, TO), zonedInstant(addDays(TODAY, 1), 0, TO)]
    const sorted = [day[4]!, day[0]!, day[1]!, day[2]!, day[3]!, day[5]!]
    expect(withGaps(sorted, from, to).map((x) => (x.kind === 'event' ? x.e.summary : 'free'))).toEqual(['holiday', 'standup', 'review', 'free', 'lunch', 'call', 'free', 'gym'])
  })

  it('knows what is on now, what is next and how far through', () => {
    const at = zonedInstant(TODAY, 13 * 60 + 45, TO)
    const got = nowAndNext([day[4]!, day[0]!, day[1]!, day[2]!, day[3]!, day[5]!], at)
    expect(got.current.map((e) => e.summary)).toEqual(['lunch', 'call'])
    expect(got.next?.summary).toBe('gym')
    expect(progress(day[2]!, at)).toBeCloseTo(0.75)
    expect(progress(day[5]!, at)).toBe(0)
    expect(nowAndNext([day[0]!], at)).toEqual({ current: [], next: null })
  })
})
