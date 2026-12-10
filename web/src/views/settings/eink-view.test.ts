// Settings › E-ink frames: pairing a waiting frame by its code, and changing a frame.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import EinkView from './EinkView.vue'

const send = vi.fn()
const fakeHass = reactive({
  mode: 'live' as 'live' | 'demo',
  conn: { sendMessagePromise: send } as unknown,
  freshHttpSession: async () => ({ baseUrl: 'http://rw.local:8123', token: 't' }),
})
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  send.mockReset()
  fakeHass.mode = 'live'
})

const frame = (over: Record<string, unknown>) => ({
  id: 'f1', kind: 'trmnl', name: 'E-ink frame', added: false, mac: 'AA:BB:CC:DD:EE:01', code: 'ABC234', model: 'og', firmware: '1.6.2',
  width: 800, height: 480, palette: 'mono', fit: 'cover', refresh_minutes: 15, shuffle: false, seen: new Date().toISOString(),
  battery: 70, rssi: -60, link: '/api/eink/tok/latest', showing: null, ...over,
})

async function mount() {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(EinkView).use(createPinia())
  app.mount(el)
  for (let i = 0; i < 10; i++) await nextTick()
  await new Promise((r) => setTimeout(r, 0))
  for (let i = 0; i < 4; i++) await nextTick()
  return el
}
const q = (sel: string) => document.querySelector(sel)

describe('the e-ink frames page', () => {
  it('shows where to point a frame, and adds a waiting one by name', async () => {
    let frames = [frame({})]
    send.mockImplementation(async (m: { type: string; code?: string; name?: string }) => {
      if (m.type === 'runewatt/eink/list') return { frames, photos: [] }
      if (m.type === 'runewatt/eink/add') {
        frames = [frame({ added: true, name: m.name, showing: '/api/eink/tok/rw-1.png' })]
        return frames[0]
      }
      throw new Error(m.type)
    })
    await mount()
    expect(q('[data-testid="eink-server-url"]')?.textContent).toBe('http://rw.local:8123')
    const waiting = q('[data-testid="eink-waiting"]')!
    expect(waiting.textContent).toContain('ABC234')
    expect(waiting.textContent).toContain('battery 70%')
    const name = waiting.querySelector('input') as HTMLInputElement
    name.value = 'Hall'
    name.dispatchEvent(new Event('input'))
    ;(waiting.querySelector('button') as HTMLButtonElement).click()
    for (let i = 0; i < 8; i++) await nextTick()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/eink/add', code: 'ABC234', name: 'Hall' })
    expect(q('[data-testid="eink-waiting"]')).toBeNull()
    const img = q('[data-frame="f1"] img') as HTMLImageElement
    expect(img.getAttribute('src')).toBe('http://rw.local:8123/api/eink/tok/rw-1.png')
  })

  it('changes a frame’s colors', async () => {
    send.mockImplementation(async (m: { type: string }) => {
      if (m.type === 'runewatt/eink/list') return { frames: [frame({ added: true, name: 'Kitchen' })], photos: [] }
      if (m.type === 'runewatt/eink/update') return frame({ added: true })
      throw new Error(m.type)
    })
    await mount()
    const select = q('[data-frame="f1"] select') as HTMLSelectElement
    select.value = 'gray4'
    select.dispatchEvent(new Event('change'))
    await nextTick()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/eink/update', id: 'f1', palette: 'gray4' })
  })

  it('says there’s nothing to set up in the demo', async () => {
    fakeHass.mode = 'demo'
    await mount()
    expect(q('[data-testid="eink-demo"]')).not.toBeNull()
    expect(send).not.toHaveBeenCalled()
  })
})
