import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import PluginLogs from './PluginLogs.vue'
const mock = vi.hoisted(() => ({ send: vi.fn() }))
vi.mock('@/stores/hass', () => ({ useHass: () => ({ conn: { sendMessagePromise: mock.send } }) }))
vi.mock('@/themes/appVars', () => ({ useAppThemeVars: () => ({}) }))
vi.mock('@/components/Icon.vue', () => ({ default: { template: '<span />' } }))
let app: App | undefined
const line = (message: string, level = 'Info', time = '2026-12-12T16:42:51.724850+00:00') => ({ time, level, message })
async function settle() { for (let n = 0; n < 8; n++) await nextTick() }
function mount() {
  const state = reactive<{ plugin: { id: string; name: string } | null }>({ plugin: { id: 'runewatt.mqtt', name: 'MQTT' } })
  const el = document.createElement('div'); document.body.append(el)
  app = createApp({ render: () => h(PluginLogs, { plugin: state.plugin, onClose: () => { state.plugin = null } }) })
  app.mount(el)
  return state
}
function button(text: string) { return [...document.querySelectorAll<HTMLButtonElement>('button')].find(b => b.textContent === text)! }
async function search(text: string) {
  const input = document.querySelector<HTMLInputElement>('input[type="search"]')!
  input.value = text; input.dispatchEvent(new Event('input')); await settle()
}
afterEach(() => { app?.unmount(); app = undefined; document.body.replaceChildren(); document.body.style.overflow = ''; vi.useRealTimers(); vi.restoreAllMocks(); mock.send.mockReset() })
it('opens full-screen, highlights severity and literal searches safely, filters and copies exact raw messages', async () => {
  const raw = 'ignoring invalid MQTT light config <img src=x onerror=alert(1)> [rgb]'
  mock.send.mockResolvedValue([line('connected'), line(raw, 'Warn'), line('failed', 'Error'), line('trace', 'Debug')])
  const copy = vi.fn().mockResolvedValue(undefined)
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: copy } })
  const trigger = document.createElement('button'); document.body.append(trigger); trigger.focus()
  mount(); await settle()
  expect(document.querySelector('[role="dialog"]')?.classList.contains('fullscreen')).toBe(true)
  expect(document.activeElement).toBe(document.querySelector('input[type="search"]'))
  expect(document.querySelectorAll('.log-row')).toHaveLength(4)
  expect(document.querySelectorAll('.level-warn')).toHaveLength(1)
  expect(document.querySelectorAll('.level-error')).toHaveLength(1)
  expect(document.querySelector('.log-message img')).toBeNull()
  const select = document.querySelector('select')!
  select.value = 'problems'; select.dispatchEvent(new Event('change')); await settle()
  expect(document.querySelectorAll('.log-row')).toHaveLength(2)
  await search('[RGB]')
  expect(document.querySelectorAll('.log-row')).toHaveLength(1)
  expect(document.querySelector('mark')?.textContent).toBe('[rgb]')
  expect(document.querySelector('time')?.title).toBe('2026-12-12T16:42:51.724850+00:00')
  button('Copy filtered').click(); await settle()
  expect(copy).toHaveBeenCalledWith(`2026-12-12T16:42:51.724850+00:00 [Warn] ${raw}`)
  expect(document.querySelector('[role="status"]')?.textContent).toBe('Copied')
  await search('nothing matches'); expect(document.body.textContent).toContain('No messages match')
  button('Clear filters').click(); await settle(); expect(document.querySelectorAll('.log-row')).toHaveLength(4)
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })); await settle()
  expect(document.activeElement).toBe(trigger)
  expect(document.body.style.overflow).toBe('')
})
it('ignores late responses and errors when switching plugins or closing and stops timers after unmount', async () => {
  vi.useFakeTimers()
  let rejectFirst!: (reason: Error) => void
  mock.send.mockImplementationOnce(() => new Promise((_, reject) => { rejectFirst = reject }))
  const state = mount(); await settle()
  let resolveSecond!: (rows: ReturnType<typeof line>[]) => void
  mock.send.mockImplementationOnce(() => new Promise(resolve => { resolveSecond = resolve }))
  state.plugin = { id: 'runewatt.other', name: 'Other' }; await settle()
  rejectFirst(new Error('old failure')); await settle()
  expect(document.querySelector('[role="alert"]')).toBeNull()
  expect(button('Refresh').getAttribute('aria-busy')).toBe('true')
  state.plugin = null; await settle(); resolveSecond([line('private old output')]); await settle()
  mock.send.mockResolvedValue([line('current output')])
  state.plugin = { id: 'runewatt.mqtt', name: 'MQTT' }; await settle()
  expect(document.body.textContent).toContain('current output')
  expect(document.body.textContent).not.toContain('private old output')
  expect(document.body.textContent).not.toContain('old failure')
  app?.unmount(); app = undefined
  await vi.advanceTimersByTimeAsync(30_000)
  expect(mock.send).toHaveBeenCalledTimes(3)
})
it('polls without overlap, pauses, keeps data on failure and requires an explicit retry', async () => {
  vi.useFakeTimers(); mock.send.mockResolvedValueOnce([line('first')]); mount(); await settle()
  let finish!: (rows: ReturnType<typeof line>[]) => void
  mock.send.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
  await vi.advanceTimersByTimeAsync(5000); await settle()
  await vi.advanceTimersByTimeAsync(20_000); expect(mock.send).toHaveBeenCalledTimes(2)
  button('Pause').click(); await settle(); finish([line('arrived after pause')]); await settle()
  expect(document.body.textContent).toContain('first'); expect(document.body.textContent).not.toContain('arrived after pause')
  await vi.advanceTimersByTimeAsync(20_000); expect(mock.send).toHaveBeenCalledTimes(2)
  mock.send.mockRejectedValueOnce(new Error('Permission denied'))
  button('Resume').click(); await settle()
  expect(document.querySelector('[role="alert"]')?.textContent).toBe('Permission denied')
  expect(document.body.textContent).toContain('first')
  await vi.advanceTimersByTimeAsync(20_000); expect(mock.send).toHaveBeenCalledTimes(3)
  mock.send.mockResolvedValue([line('recovered')]); button('Refresh').click(); await settle()
  expect(document.querySelector('[role="alert"]')).toBeNull(); expect(document.body.textContent).toContain('recovered')
  expect(button('Resume')).toBeDefined()
})
it('renders the entire local snapshot, follows the tail only at the bottom and preserves an anchored row on rotation', async () => {
  mock.send.mockResolvedValue(Array.from({ length: 200 }, (_, i) => line(`message ${i}`)))
  mount(); await settle(); expect(document.querySelectorAll('.log-row')).toHaveLength(200)
  const scroll = document.querySelector<HTMLElement>('.log-scroll')!
  Object.defineProperties(scroll, { scrollHeight: { configurable: true, value: 4000 }, clientHeight: { configurable: true, value: 400 } })
  scroll.scrollTop = 3600; scroll.dispatchEvent(new Event('scroll')); await settle()
  mock.send.mockResolvedValue(Array.from({ length: 200 }, (_, i) => line(`message ${i + 1}`)))
  button('Refresh').click(); await settle(); expect(scroll.scrollTop).toBe(4000)
  scroll.scrollTop = 1000; scroll.dispatchEvent(new Event('scroll')); await settle()
  // Visible row 51 shifts up by one row when the oldest entry rolls out.
  vi.spyOn(scroll, 'getBoundingClientRect').mockReturnValue({ top: 100 } as DOMRect)
  for (const row of document.querySelectorAll<HTMLElement>('[data-log-index]')) {
    vi.spyOn(row, 'getBoundingClientRect').mockImplementation(() => {
      const top = 100 + Number(row.dataset.logIndex) * 20 - scroll.scrollTop
      return { top, bottom: top + 20 } as DOMRect
    })
  }
  mock.send.mockResolvedValue(Array.from({ length: 200 }, (_, i) => line(`message ${i + 2}`)))
  button('Refresh').click(); await settle(); expect(scroll.scrollTop).toBe(980)
  expect(button('Jump to latest')).toBeDefined()
  button('Jump to latest').click(); await settle(); expect(scroll.scrollTop).toBe(4000)
})
