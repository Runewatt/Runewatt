import { describe, expect, it } from 'vitest'
import { calendarColor, fromAnswers, isBar, PALETTE, spanDays, toEvent, touching, type CalEvent, type RawEvent } from './events'
import { MIN_MINUTES, barLanes, dayAgenda, hiddenPerDay, hourWindow, monthWeeks, placeDay, step, viewRange } from './layout'
import { zonedInstant } from './time'

const TO = 'America/Toronto'
let n = 0
/** An event in Toronto: `from`/`to` as "YYYY-MM-DD HH:MM", or day keys for all-day ones. */
function ev(from: string, to: string, summary = `e${++n}`, cal = 'calendar.family'): CalEvent {
  const conv = (s: string) => (s.includes(' ') ? new Date(zonedInstant(s.slice(0, 10), Number(s.slice(11, 13)) * 60 + Number(s.slice(14, 16)), TO)).toISOString() : s)
  const e = toEvent({ summary, start: conv(from), end: conv(to) }, cal, TO, summary)
  if (!e) throw new Error('bad event')
  return e
}

describe('provider events', () => {
  it('read all-day events with their exclusive end day', () => {
    const e = ev('2026-12-24', '2026-12-26')
    expect(e).toMatchObject({ allDay: true, startDay: '2026-12-24', endDay: '2026-12-26' })
    expect(spanDays(e)).toBe(2)
    expect(isBar(e)).toBe(true)
    // An end not after the start still means one day.
    expect(ev('2026-12-24', '2026-12-24').endDay).toBe('2026-12-25')
  })

  it('keep a timed event that ends at midnight on its own day', () => {
    const e = ev('2026-12-14 22:00', '2026-12-15 00:00')
    expect(e.startDay).toBe('2026-12-14')
    expect(e.endDay).toBe('2026-12-15')
    expect(isBar(e)).toBe(false)
    expect(ev('2026-12-14 22:00', '2026-12-15 01:00').endDay).toBe('2026-12-16')
  })

  it('drop malformed events and report calendars that could not answer', () => {
    const raw: RawEvent[] = [
      { summary: 'Mixed', start: '2026-12-14', end: '2026-12-15T10:00:00Z' },
      { summary: 'Later', start: '2026-12-15T15:00:00Z', end: '2026-12-15T16:00:00Z' },
      { summary: 'Sooner', start: '2026-12-15T14:00:00Z', end: '2026-12-15T15:00:00Z' },
      { summary: 'Broken', start: 'soon', end: 'later' },
    ]
    const got = fromAnswers({ 'calendar.work': { events: raw }, 'calendar.school': { error: 'unavailable' } }, TO)
    expect(got.events.map((e) => e.summary)).toEqual(['Sooner', 'Later'])
    expect(got.unavailable).toEqual(['calendar.school'])
  })

  it('merge a daily repeat of an all-day event into one event across its days', () => {
    const day = (d: string, summary: string): RawEvent => ({ summary, start: `2026-12-${d}`, end: `2026-12-${String(Number(d) + 1).padStart(2, '0')}`, uid: summary })
    const raw: RawEvent[] = [
      day('19', 'Track Out'), day('20', 'Track Out'), day('21', 'Track Out'),
      day('21', 'Winter break'), day('22', 'Winter break'),
      // A gap starts a new run.
      day('24', 'Track Out'),
      { summary: 'Pick up', start: '2026-12-20T21:00:00Z', end: '2026-12-20T22:00:00Z' },
      { summary: 'Pick up', start: '2026-12-21T21:00:00Z', end: '2026-12-21T22:00:00Z' },
    ]
    const got = fromAnswers({ 'calendar.family': { events: raw }, 'calendar.work': { events: [day('20', 'Track Out')] } }, TO).events
    const brief = got.map((e) => `${e.cal.slice(9)} ${e.summary} ${e.startDay}..${e.endDay}`)
    expect(brief).toEqual([
      'family Track Out 2026-12-19..2026-12-22',
      // Another calendar's event of the same name stays its own.
      'work Track Out 2026-12-20..2026-12-21',
      'family Pick up 2026-12-20..2026-12-21',
      'family Winter break 2026-12-21..2026-12-23',
      'family Pick up 2026-12-21..2026-12-22',
      'family Track Out 2026-12-24..2026-12-25',
    ])
    const merged = got[0]!
    expect(spanDays(merged)).toBe(3)
    expect(merged.end - merged.start).toBe(3 * 24 * 3600_000)
  })

  it('pick colors: the chosen one, else the palette in turn', () => {
    expect(calendarColor(0, ['#123456'])).toBe('#123456')
    expect(calendarColor(1, ['#123456'])).toBe(PALETTE[1])
    expect(calendarColor(PALETTE.length, undefined)).toBe(PALETTE[0])
  })
})

describe('timed events in a day column', () => {
  it('sit at their wall-clock minutes, at least MIN_MINUTES tall', () => {
    const [p] = placeDay([ev('2026-12-14 09:00', '2026-12-14 10:30')], '2026-12-14', TO)
    expect(p).toMatchObject({ top: 540, bottom: 630, col: 0, cols: 1, fromBefore: false, goesOn: false })
    const [short] = placeDay([ev('2026-12-14 09:00', '2026-12-14 09:05')], '2026-12-14', TO)
    expect(short!.bottom - short!.top).toBe(MIN_MINUTES)
  })

  it('line up with the hour labels on daylight-saving days', () => {
    for (const k of ['2026-03-08', '2026-11-01']) {
      const [p] = placeDay([ev(`${k} 09:00`, `${k} 10:00`)], k, TO)
      expect(p).toMatchObject({ top: 540, bottom: 600 })
    }
    // Across the jump: 1:00 to 4:00 on the spring day is two real hours, drawn 1:00 to 4:00.
    const [jump] = placeDay([ev('2026-03-08 01:00', '2026-03-08 04:00')], '2026-03-08', TO)
    expect(jump).toMatchObject({ top: 60, bottom: 240 })
  })

  it('split at midnight across days', () => {
    const late = ev('2026-12-14 22:00', '2026-12-15 02:00')
    expect(placeDay([late], '2026-12-14', TO)[0]).toMatchObject({ top: 1320, bottom: 1440, goesOn: true, fromBefore: false })
    expect(placeDay([late], '2026-12-15', TO)[0]).toMatchObject({ top: 0, bottom: 120, goesOn: false, fromBefore: true })
    // Ending at midnight: not on the next day at all.
    expect(placeDay([ev('2026-12-14 22:00', '2026-12-15 00:00')], '2026-12-15', TO)).toEqual([])
    // A zero-length event at midnight still shows on its day.
    expect(placeDay([ev('2026-12-15 00:00', '2026-12-15 00:00')], '2026-12-15', TO)).toHaveLength(1)
    // All-day events are bars, not column blocks.
    expect(placeDay([ev('2026-12-15', '2026-12-16')], '2026-12-15', TO)).toEqual([])
  })

  it('share columns with the events they overlap', () => {
    const [a, b, c, d] = [
      ev('2026-12-14 09:00', '2026-12-14 11:00', 'a'),
      ev('2026-12-14 10:00', '2026-12-14 12:00', 'b'),
      ev('2026-12-14 11:00', '2026-12-14 13:00', 'c'),
      ev('2026-12-14 14:00', '2026-12-14 15:00', 'd'),
    ]
    const by = Object.fromEntries(placeDay([a!, b!, c!, d!], '2026-12-14', TO).map((p) => [p.e.summary, p]))
    expect(by.a).toMatchObject({ col: 0, cols: 2 })
    expect(by.b).toMatchObject({ col: 1, cols: 2 })
    // c starts as a ends, so it takes a's column back.
    expect(by.c).toMatchObject({ col: 0, cols: 2 })
    expect(by.d).toMatchObject({ col: 0, cols: 1 })
    const three = placeDay([ev('2026-12-14 09:00', '2026-12-14 10:00'), ev('2026-12-14 09:00', '2026-12-14 10:00'), ev('2026-12-14 09:30', '2026-12-14 11:00')], '2026-12-14', TO)
    expect(three.map((p) => [p.col, p.cols])).toEqual([
      [0, 3],
      [1, 3],
      [2, 3],
    ])
  })

  it('widen the hours shown to fit the events', () => {
    expect(hourWindow([])).toEqual([7, 22])
    expect(hourWindow([], 6, 20)).toEqual([6, 20])
    const early = placeDay([ev('2026-12-14 05:30', '2026-12-14 06:00'), ev('2026-12-14 22:30', '2026-12-14 23:10')], '2026-12-14', TO)
    expect(hourWindow(early)).toEqual([5, 24])
  })
})

describe('bars across days', () => {
  const week = '2026-12-13' // a Sunday
  it('clip to the row and say whether they go on', () => {
    const trip = ev('2026-12-10', '2026-12-16', 'trip')
    const fair = ev('2026-12-18', '2026-12-22', 'fair')
    const bars = barLanes([trip, fair], week, 7)
    expect(bars.find((b) => b.e === trip)).toMatchObject({ col: 0, span: 3, fromBefore: true, goesOn: false })
    expect(bars.find((b) => b.e === fair)).toMatchObject({ col: 5, span: 2, fromBefore: false, goesOn: true })
  })

  it('stack overlapping bars in lanes, longest first, and count what does not fit', () => {
    const long = ev('2026-12-14', '2026-12-18', 'long')
    const one = ev('2026-12-15', '2026-12-16', 'one')
    const other = ev('2026-12-15', '2026-12-17', 'other')
    const after = ev('2026-12-18', '2026-12-19', 'after')
    const bars = barLanes([one, other, long, after], week, 7)
    const lane = (e: CalEvent) => bars.find((b) => b.e === e)!.lane
    expect([lane(long), lane(other), lane(one), lane(after)]).toEqual([0, 1, 2, 0])
    expect(hiddenPerDay(bars, 7, 2)).toEqual([0, 0, 1, 0, 0, 0, 0])
  })

  it('include timed events as one-day pieces when asked (the month view)', () => {
    const lunch = ev('2026-12-15 12:00', '2026-12-15 13:00', 'lunch')
    expect(barLanes([lunch], week, 7)).toEqual([])
    expect(barLanes([lunch], week, 7, true)[0]).toMatchObject({ col: 2, span: 1 })
    // A timed event of a day or more is a bar either way.
    expect(barLanes([ev('2026-12-15 18:00', '2026-12-17 09:00')], week, 7)[0]).toMatchObject({ col: 2, span: 3 })
  })

  it('order a day for the list: bars first, longest first, then by time', () => {
    const day = '2026-12-15'
    const list = [ev(`${day} 15:00`, `${day} 16:00`, 'tea'), ev(`${day} 09:00`, `${day} 10:00`, 'run'), ev(day, '2026-12-16', 'day'), ev('2026-12-14', '2026-12-20', 'week')]
    expect(dayAgenda(list, day).map((e) => e.summary)).toEqual(['week', 'day', 'run', 'tea'])
    expect(touching(list, '2026-12-16', 1).map((e) => e.summary)).toEqual(['week'])
  })
})

describe('views', () => {
  it('cover whole weeks of a month', () => {
    expect(monthWeeks('2026-12-14', 0)).toEqual(['2026-11-29', '2026-12-06', '2026-12-13', '2026-12-20', '2026-12-27'])
    expect(monthWeeks('2026-02-10', 0)).toEqual(['2026-02-01', '2026-02-08', '2026-02-15', '2026-02-22'])
    expect(viewRange('month', '2026-12-14', 1)).toEqual({ first: '2026-11-30', days: 35 })
  })

  it('cover the anchor day, week or list', () => {
    expect(viewRange('day', '2026-12-14', 0)).toEqual({ first: '2026-12-14', days: 1 })
    expect(viewRange('week', '2026-12-16', 0)).toEqual({ first: '2026-12-13', days: 7 })
    expect(viewRange('week', '2026-12-16', 1)).toEqual({ first: '2026-12-14', days: 7 })
    expect(viewRange('list', '2026-12-16', 1)).toEqual({ first: '2026-12-16', days: 14 })
  })

  it('step by the view', () => {
    expect(step('day', '2026-12-31', 1)).toBe('2027-01-01')
    expect(step('week', '2026-12-14', -1)).toBe('2026-12-07')
    expect(step('month', '2026-12-14', 1)).toBe('2027-01-01')
    expect(step('list', '2026-12-14', 1)).toBe('2026-12-28')
  })
})
