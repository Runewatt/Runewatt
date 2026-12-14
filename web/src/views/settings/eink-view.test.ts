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
  entities: {} as Record<string, { entity_id: string; state: string; attributes: Record<string, unknown> }>,
  get entityList() {
    return Object.values(this.entities)
  },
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
    const select = q('[data-frame="f1"] [data-testid="eink-palette"]') as HTMLSelectElement
    select.value = 'gray4'
    select.dispatchEvent(new Event('change'))
    await nextTick()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/eink/update', id: 'f1', palette: 'gray4' })
  })

  it('picks what a dashboard shows, in order', async () => {
    fakeHass.entities = {
      'weather.home': { entity_id: 'weather.home', state: 'sunny', attributes: { friendly_name: 'Home' } },
      'sensor.kitchen': { entity_id: 'sensor.kitchen', state: '21', attributes: { friendly_name: 'Kitchen temperature' } },
      'binary_sensor.front_door': { entity_id: 'binary_sensor.front_door', state: 'off', attributes: { friendly_name: 'Front door' } },
    }
    send.mockImplementation(async (m: { type: string }) => {
      if (m.type === 'runewatt/eink/list') {
        return { frames: [frame({ added: true, name: 'Hall', show: 'dashboard', entities: ['sensor.kitchen', 'weather.home'] })], photos: [] }
      }
      if (m.type === 'runewatt/eink/update') return frame({ added: true })
      throw new Error(m.type)
    })
    await mount()
    const board = q('[data-board="f1"]')!
    const items = [...board.querySelectorAll('.picked li')].map((li) => li.querySelector('.pn')!.textContent)
    expect(items).toEqual(['Kitchen temperature', 'Home'])
    expect(board.textContent).toContain('shown big at the top')
    // No photo order or fit for a dashboard.
    expect(q('[data-frame="f1"]')!.textContent).not.toContain('Shuffled')
    const find = board.querySelector('input[type="search"]') as HTMLInputElement
    find.value = 'door'
    find.dispatchEvent(new Event('input'))
    await nextTick()
    const found = [...board.querySelectorAll('.found button')]
    expect(found.map((b) => b.querySelector('.pid')!.textContent)).toEqual(['binary_sensor.front_door'])
    ;(found[0] as HTMLButtonElement).click()
    await nextTick()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/eink/update', id: 'f1', entities: ['sensor.kitchen', 'weather.home', 'binary_sensor.front_door'] })
    // Weather up to the top.
    ;(board.querySelectorAll('.picked li')[1]!.querySelector('button') as HTMLButtonElement).click()
    await nextTick()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/eink/update', id: 'f1', entities: ['weather.home', 'sensor.kitchen'] })
    fakeHass.entities = {}
  })

  it('finds OpenEPaperLink tags on an access point and adds one', async () => {
    let frames: unknown[] = []
    const tags = [
      { mac: '00000197E5CB3B38', alias: 'Pantry', hw_type: 1, model: 'M2 2.9"', width: 296, height: 128, colors: ['white', 'black', 'red'], battery: 92, rssi: -61, last_seen: new Date().toISOString(), added: false },
      { mac: '0000021A2B3C4D5E', alias: '', hw_type: 51, model: null, width: null, height: null, colors: [], battery: null, rssi: null, last_seen: null, added: false },
    ]
    send.mockImplementation(async (m: { type: string }) => {
      if (m.type === 'runewatt/eink/list') return { frames, photos: [] }
      if (m.type === 'runewatt/eink/oepl_tags') return { ap: 'http://192.168.1.40', tags }
      if (m.type === 'runewatt/eink/add') {
        frames = [frame({ id: 'f2', kind: 'oepl', added: true, name: 'Pantry', mac: '00000197E5CB3B38', ap: 'http://192.168.1.40', model: 'M2 2.9"', width: 296, height: 128, palette: 'color' })]
        return frames[0]
      }
      throw new Error(m.type)
    })
    await mount()
    ;(q('[data-testid="eink-add-tags"]') as HTMLButtonElement).click()
    await nextTick()
    const input = q('[data-testid="eink-ap"]') as HTMLInputElement
    input.value = '192.168.1.40'
    input.dispatchEvent(new Event('input'))
    await nextTick()
    ;(q('[data-testid="eink-tags"] form') as HTMLFormElement).dispatchEvent(new Event('submit'))
    for (let i = 0; i < 6; i++) await nextTick()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/eink/oepl_tags', ap: '192.168.1.40' })
    const pantry = q('[data-tag="00000197E5CB3B38"]')!
    expect(pantry.textContent).toContain('Pantry')
    expect(pantry.textContent).toContain('296 × 128')
    expect(pantry.textContent).toContain('battery 92%')
    // A tag whose size the access point didn't say can't be added.
    expect((q('[data-tag="0000021A2B3C4D5E"] button') as HTMLButtonElement).disabled).toBe(true)
    ;(pantry.querySelector('button') as HTMLButtonElement).click()
    for (let i = 0; i < 8; i++) await nextTick()
    expect(send).toHaveBeenCalledWith({
      type: 'runewatt/eink/add', ap: '192.168.1.40', mac: '00000197E5CB3B38', name: 'Pantry', width: 296, height: 128, model: 'M2 2.9"',
    })
    expect(q('[data-tag="00000197E5CB3B38"]')!.textContent).toContain('Added')
    const card = q('[data-frame="f2"]')!
    expect(card.textContent).toContain('OpenEPaperLink M2 2.9"')
    // The access point fits pictures to the tag's inks: no colors to choose.
    expect(card.querySelector('[data-testid="eink-palette"]')).toBeNull()
  })

  it('points a frame at a picture source, or back at its own photos', async () => {
    send.mockImplementation(async (m: { type: string }) => {
      if (m.type === 'runewatt/eink/list') return { frames: [frame({ added: true, name: 'Kitchen', show: 'photos', source: null })], photos: [] }
      if (m.type === 'runewatt/pictures/sources/list')
        return [
          { id: 'library', name: 'All my pictures', kind: 'album', builtin: true, count: 3 },
          { id: 'eink', name: 'E-ink frame photos', kind: 'eink', builtin: true, count: 0 },
          { id: 'garden', name: 'Garden', kind: 'folder', builtin: false, count: 12 },
        ]
      if (m.type === 'runewatt/eink/update') return frame({ added: true })
      throw new Error(m.type)
    })
    await mount()
    const select = q('[data-frame="f1"] [data-testid="eink-source"]') as HTMLSelectElement
    expect([...select.options].map((o) => o.textContent)).toEqual(['The photos below', 'All my pictures', 'Garden'])
    expect(select.value).toBe('')
    select.value = 'garden'
    select.dispatchEvent(new Event('change'))
    await nextTick()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/eink/update', id: 'f1', source: 'garden' })
  })

  it('says there’s nothing to set up in the demo', async () => {
    fakeHass.mode = 'demo'
    await mount()
    expect(q('[data-testid="eink-demo"]')).not.toBeNull()
    expect(send).not.toHaveBeenCalled()
  })
})
