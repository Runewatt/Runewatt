import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import TemporalExtras from './TemporalExtras.vue'
import type { HassEntity } from '@/ha/types'
import { localDateTime, validOffset } from '@/utils/temporal'
const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown> }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
let store: { stale: boolean; config: { time_zone: string }; callService: ReturnType<typeof vi.fn> }
let app: App | undefined
const entity = (domain = 'datetime', state = '2026-07-01T16:30:45.123Z'): HassEntity => ({ entity_id: `${domain}.test`, state, attributes: {}, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { store = reactive({ stale: false, config: { time_zone: 'America/New_York' }, callService: vi.fn().mockResolvedValue(null) }); mock.store = store })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div'); document.body.appendChild(el)
  app = createApp({ render: () => h(TemporalExtras, props) }); app.mount(el); await flush(); return { el, props }
}
function input(el: HTMLElement, value: string, type = 'datetime-local') {
  const control = el.querySelector<HTMLInputElement>(`input[type="${type}"]`)!
  control.value = value; control.dispatchEvent(new Event('input', { bubbles: true }))
}
function submit(el: HTMLElement) { el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })) }
it('formats instants in the home zone, preserving seconds and fractions', () => {
  expect(localDateTime('2026-07-01T16:30:45.123456Z', 'America/New_York')).toBe('2026-07-01T12:30:45.123456')
  expect(localDateTime('2026-01-01T00:30:00Z', 'America/Los_Angeles')).toBe('2025-12-31T16:30:00')
  expect(localDateTime('2026-07-01T16:30:00Z', 'Asia/Kolkata')).toBe('2026-07-01T22:00:00')
  expect(localDateTime('unknown', 'UTC')).toBe(''); expect(localDateTime('2026-07-01T16:30', 'UTC')).toBe('')
  expect(localDateTime('2026-07-01T16:30:00Z', 'bad/zone')).toBe('')
  for (const value of ['', 'Z', '+05:30', '-04:00']) expect(validOffset(value)).toBe(true)
  for (const value of ['UTC', '+24:00', '-04:60', '4']) expect(validOffset(value)).toBe(false)
})
it('stages home-local date/time and sends only after the explicit set action', async () => {
  const { el, props } = await mount()
  expect(el.querySelector('input')!.value).toBe('2026-07-01T12:30:45.123')
  expect(el.textContent).toContain('America/New_York')
  input(el, '2026-07-02T09:15'); await flush(); expect(store.callService).not.toHaveBeenCalled()
  props.entity.state = '2026-07-01T17:00:00Z'; await flush(); expect(el.querySelector('input')!.value).toBe('2026-07-02T09:15')
  submit(el); await flush()
  expect(store.callService).toHaveBeenCalledWith('datetime', 'set_value', { datetime: '2026-07-02T09:15' }, { entity_id: 'datetime.test' })
  expect(el.querySelector('input')!.value).toBe('2026-07-01T13:00')
})
it('supports an explicit offset for repeated times and describes invalid offsets', async () => {
  const { el } = await mount()
  input(el, '2026-11-01T01:30'); input(el, '+25:00', 'text'); await flush(); submit(el); await flush()
  expect(store.callService).not.toHaveBeenCalled()
  const offset = el.querySelector<HTMLInputElement>('input[type=text]')!
  expect(document.getElementById(offset.getAttribute('aria-describedby')!)?.textContent).toContain('Use Z')
  input(el, '-05:00', 'text'); submit(el); await flush()
  expect(store.callService.mock.lastCall![2]).toEqual({ datetime: '2026-11-01T01:30:00-05:00' })
})
it('uses date and time service fields without adding timezone conversion', async () => {
  const { el, props } = await mount(entity('date', '2028-02-29'))
  input(el, '2028-03-01', 'date'); submit(el); await flush()
  expect(store.callService.mock.lastCall).toEqual(['date', 'set_value', { date: '2028-03-01' }, { entity_id: 'date.test' }])
  props.entity = entity('time', '07:30:00'); await flush()
  input(el, '08:45:30.123', 'time'); submit(el); await flush()
  expect(store.callService.mock.lastCall).toEqual(['time', 'set_value', { time: '08:45:30.123' }, { entity_id: 'time.test' }])
  expect(el.querySelector('details')).toBeNull()
})
it('blocks invalid, pending and unavailable actions and resets navigation drafts', async () => {
  const { el, props } = await mount(entity('date', 'unknown'))
  submit(el); await flush(); expect(store.callService).not.toHaveBeenCalled()
  input(el, '2027-02-29', 'date'); submit(el); await flush(); expect(store.callService).not.toHaveBeenCalled()
  let reject!: (error: Error) => void
  store.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  input(el, '2028-02-29', 'date'); submit(el); await flush(); expect(el.querySelector('button')!.getAttribute('aria-busy')).toBe('true')
  submit(el); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  reject(new Error('lost reply')); await flush(); expect(el.querySelector('input')!.value).toBe('2028-02-29')
  store.stale = true; await flush(); submit(el); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  store.stale = false; props.entity = entity('date', 'unavailable'); await flush(); submit(el); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  props.entity = { ...entity('date', '2029-01-01'), entity_id: 'date.other' }; await flush()
  expect(el.querySelector('input')!.value).toBe('2029-01-01')
})

it('preserves microseconds in exact editing instead of blanking or rounding the browser input', async () => {
  const { el } = await mount(entity('datetime', '2026-07-01T16:30:45.123456Z'))
  const value = el.querySelector<HTMLInputElement>('[data-temporal-value]')!
  expect(value.type).toBe('text'); expect(value.value).toBe('2026-07-01T12:30:45.123456')
  submit(el); await flush()
  expect(store.callService.mock.lastCall![2]).toEqual({ datetime: '2026-07-01T12:30:45.123456' })
})
