import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App, type Component } from 'vue'
import { createPinia } from 'pinia'
import type { HassEntities, HassEntity } from '@/ha/types'
import { mockCalendarEvents } from '@/ha/mockCalendar'
import { clearCalendarCache } from './calendar/feed'

// The cards read the store's entities and config and send through its connection: stand-ins
// here, answering from the demo calendars.
const sent: Record<string, unknown>[] = []
const conn = {
  sendMessagePromise: (msg: Record<string, unknown>) => {
    sent.push(msg)
    const start = Date.parse(String(msg.start))
    const end = Date.parse(String(msg.end))
    const ids = msg.entity_ids as string[]
    return Promise.resolve(Object.fromEntries(ids.map((id) => [id, id === 'calendar.broken' ? { error: 'unavailable' } : { events: id === 'calendar.school' ? schoolEvents(start, end) : mockCalendarEvents(id, start, end, Date.now(), 'America/Toronto') }])))
  },
}
// A school calendar as some write a break: the same all-day event once a day, from Dec 17 to
// Jan 23, then a long weekend away every week after it.
const day = (n: number) => new Date(Date.UTC(2026, 11, 17 + n)).toISOString().slice(0, 10)
function schoolEvents(start: number, end: number) {
  const out: { summary: string; start: string; end: string }[] = []
  for (let n = 0; n < 38; n++) out.push({ summary: 'Track out', start: day(n), end: day(n + 1) })
  for (let w = 0; w < 30; w++) out.push({ summary: `Trip ${w + 1}`, start: day(40 + 7 * w), end: day(43 + 7 * w) })
  return out.filter((e) => Date.parse(e.start) < end && Date.parse(e.end) > start)
}const ent = (entity_id: string, name: string): HassEntity =>
  ({ entity_id, state: 'off', attributes: { friendly_name: name }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity
const fakeHass = reactive({
  entities: { 'calendar.family': ent('calendar.family', 'Family'), 'calendar.work': ent('calendar.work', 'Work'), 'calendar.broken': ent('calendar.broken', 'Old account'), 'calendar.school': ent('calendar.school', 'School') } as HassEntities,
  conn: conn as unknown,
  config: { time_zone: 'America/Toronto' },
})
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))
import CalendarCard from './cards/CalendarCard.vue'
import ComingUpCard from './cards/ComingUpCard.vue'

const flush = async () => {
  for (let i = 0; i < 4; i++) {
    await Promise.resolve()
    await nextTick()
  }
}

describe('the calendar cards', () => {
  let mounted: App | null = null
  // A fixed Sunday afternoon in Toronto, so the demo's "now" events never land late in a busy
  // day, where a month cell folds them into "+N more", or across midnight.
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(new Date('2026-12-13T20:10:00Z'))
  })
  afterEach(() => {
    vi.useRealTimers()
    mounted?.unmount()
    mounted = null
    sent.length = 0
    clearCalendarCache()
    document.body.innerHTML = ''
  })

  async function mount(comp: Component, type: string, entities: string[], options: Record<string, unknown> = {}) {
    const el = document.createElement('div')
    document.body.appendChild(el)
    mounted = createApp(comp, { card: { id: 'c', type, w: 3, h: 4, entities, options } }).use(createPinia())
    mounted.mount(el)
    await flush()
    return el
  }

  it('reads the visible week once for every calendar, and the views switch', async () => {
    const el = await mount(CalendarCard, 'calendar', ['calendar.family', 'calendar.work', 'calendar.broken'], { view: 'week' })
    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({ type: 'runewatt/calendars/events', entity_ids: ['calendar.broken', 'calendar.family', 'calendar.work'] })
    expect((Date.parse(String(sent[0]!.end)) - Date.parse(String(sent[0]!.start))) / 3_600_000).toBeGreaterThanOrEqual(167)
    expect(el.textContent).toContain('Homework time')
    expect(el.textContent).toContain('Not available right now: Old account')
    const buttons = [...el.querySelectorAll<HTMLButtonElement>('.vb')]
    expect(buttons.map((b) => b.textContent)).toEqual(['Month', 'Week', 'Day', 'List'])
    for (const name of ['Month', 'Day', 'List']) {
      buttons.find((b) => b.textContent === name)!.click()
      await flush()
      expect(el.textContent).toContain('Homework time')
    }
  })

  it('shows now, next, the week and the big things further out', async () => {
    const el = await mount(ComingUpCard, 'coming-up', ['calendar.family', 'calendar.work'], { months: 6 })
    // The week, and the long range after it.
    expect(sent).toHaveLength(2)
    const text = el.textContent ?? ''
    expect(text).toContain('Homework time')
    expect(text).toContain('Video call with Grandma')
    expect(el.querySelector('[role="progressbar"]')).not.toBeNull()
    expect(text).toContain('Summer vacation')
    expect(text).toContain('Ski trip')
    expect(text).not.toContain('Dentist')
    expect(text).not.toContain('Concert')
  })

  it('shows a break the week already has once, and keeps further out short', async () => {
    const el = await mount(ComingUpCard, 'coming-up', ['calendar.school'], { months: 12 })
    const far = el.querySelector('.beyond')!
    expect(far.textContent).not.toContain('Track out')
    expect(el.textContent).toContain('Track out')
    expect(far.querySelectorAll('button').length).toBeLessThanOrEqual(12)
    expect(far.textContent).toMatch(/And \d+ more further out/)
  })
  it('asks for calendars when it has none', async () => {
    const el = await mount(ComingUpCard, 'coming-up', [])
    expect(sent).toHaveLength(0)
    expect(el.textContent).toContain('Pick one or more calendars to show.')
  })
})
