import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import HaImportPanel from '@/components/settings/HaImportPanel.vue'
import { useHass } from '@/stores/hass'
import { MAX_FILE_BYTES, choose, sendImport, sendImportFrom, summary, type ImportReport, type Picked } from './haImport'

const file = (path: string, text = '{}', size = text.length): Picked => ({ path, size, text: async () => text })
const paths = (m: Map<string, Picked>) => [...m.keys()].sort()

describe('choosing what to send from HA’s folder', () => {
  it('takes only the files an import reads', () => {
    const { send } = choose([
      file('config/configuration.yaml'),
      file('config/secrets.yaml'),
      file('config/home-assistant_v2.db'),
      file('config/.storage/core.entity_registry'),
      file('config/.storage/auth'),
      file('config/.storage/input_boolean'),
      file('config/.storage/energy'),
      file('config/automations.yaml'),
      file('config/custom_components/x/automations.yaml'),
    ])
    expect(paths(send)).toEqual(['.storage/core.entity_registry', '.storage/energy', '.storage/input_boolean', 'automations.yaml'])
  })

  it('works whether the folder chosen is HA’s or one holding it', () => {
    const { send } = choose([file('backup/old/scenes.yaml'), file('backup/data/.storage/core.area_registry'), file('backup/data/scenes.yaml')])
    // Two folders at the same level: the one with more of HA's files, and nothing from the other.
    expect(paths(send)).toEqual(['.storage/core.area_registry', 'scenes.yaml'])
    expect(send.get('scenes.yaml')!.path).toBe('backup/data/scenes.yaml')
    const { send: top } = choose([file('scripts.yaml'), file('deeper/scripts.yaml')])
    expect(top.get('scripts.yaml')!.path).toBe('scripts.yaml')
  })

  it('leaves out files too big to send, and says so', () => {
    const { send, tooBig } = choose([file('c/.storage/core.entity_registry', '{}', MAX_FILE_BYTES + 1), file('c/scripts.yaml')])
    expect(paths(send)).toEqual(['scripts.yaml'])
    expect(tooBig).toEqual(['.storage/core.entity_registry'])
  })

  it('finds nothing in a folder that isn’t HA’s', () => {
    expect(choose([file('photos/a.jpg'), file('photos/.storage/auth')]).send.size).toBe(0)
  })
})

function report(over: Partial<ImportReport> = {}): ImportReport {
  return {
    found: { areas: 1, devices: 1, entities: 2 },
    areas: ['kitchen'],
    devices: ['dev1'],
    entities: ['light.kitchen', 'sensor.kitchen_temperature'],
    states: 2,
    states_from_ha: 2,
    platforms: [['hue', 2]],
    found_helpers: 0,
    helpers: [],
    found_automations: 3,
    automations: ['wake_up', 'broken'],
    automation_drafts: ['broken'],
    found_scripts: 0,
    scripts: [],
    found_scenes: 0,
    scenes: [],
    skipped: [{ kind: 'automation', what: 'Alarm code', why: 'uses !secret' }],
    ...over,
  }
}

describe('sending', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('posts the files’ text by path, with the token', async () => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ applied: false, report: report() }), { status: 200 }))
    vi.stubGlobal('fetch', fetch)
    const send = choose([file('c/scripts.yaml', 'dim: {}')]).send
    const r = await sendImport({ baseUrl: 'http://h:9288', token: 't' }, send, false)
    expect(r.areas).toEqual(['kitchen'])
    const [url, init] = fetch.mock.calls[0] as unknown as [string, RequestInit]
    expect(url).toBe('http://h:9288/api/runewatt/import_ha')
    expect((init.headers as Record<string, string>).Authorization).toBe('Bearer t')
    expect(JSON.parse(init.body as string)).toEqual({ files: { 'scripts.yaml': 'dim: {}' }, apply: false })
  })

  it('shows the server’s reason when it refuses', async () => {
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ message: 'reading HA: bad JSON' }), { status: 400 }))
    await expect(sendImport({ baseUrl: '', token: 't' }, new Map(), true)).rejects.toThrow('reading HA: bad JSON')
  })

  it('asks for a running Home Assistant by address and token, or the bridge’s', async () => {
    const fetch = vi.fn(async () => new Response(JSON.stringify({ applied: false, report: report() }), { status: 200 }))
    vi.stubGlobal('fetch', fetch)
    await sendImportFrom({ baseUrl: 'http://h', token: 't' }, { url: 'http://ha:8123', token: 'ha' }, false)
    await sendImportFrom({ baseUrl: 'http://h', token: 't' }, 'bridge', true)
    const bodies = (fetch.mock.calls as unknown as [string, RequestInit][]).map(([, init]) => JSON.parse(init.body as string))
    expect(bodies).toEqual([
      { from: { url: 'http://ha:8123', token: 'ha' }, apply: false },
      { from: 'bridge', apply: true },
    ])
  })

  it('says to update when an older server finds nothing in a running Home Assistant', async () => {
    const empty = report({ found: { areas: 0, devices: 0, entities: 0 }, found_automations: 0 })
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ report: empty }), { status: 200 }))
    await expect(sendImportFrom({ baseUrl: '', token: 't' }, 'bridge', false)).rejects.toThrow('v0.3.63')
  })

  it('sums up what comes, leaving out kinds HA had none of', () => {
    expect(summary(report()).map((l) => [l.label, l.n, l.of])).toEqual([
      ['Areas', 1, 1],
      ['Devices', 1, 1],
      ['Entities', 2, 2],
      ['Automations', 2, 3],
    ])
    const withFloors = { ...report(), found: { ...report().found, floors: 2, labels: 1 }, floors: ['ground'], labels: [] }
    expect(summary(withFloors).slice(0, 3).map((l) => [l.label, l.n, l.of])).toEqual([
      ['Floors', 1, 2],
      ['Labels', 0, 1],
      ['Areas', 1, 1],
    ])
    expect(summary({ ...report(), found_energy: 1, energy: 1 }).at(-1)).toEqual({ label: 'Energy settings', n: 1, of: 1 })
  })
})

// ------------------------------------------------------------------------------- the panel

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(10)
  }
}

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

async function mountPanel(live: boolean, bridgeUrl = '') {
  const store = new Map<string, string>()
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => store.set(k, v),
    removeItem: (k: string) => store.delete(k),
  })
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { template: '<div />' } }] })
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(HaImportPanel)
  app.use(createPinia())
  app.use(router)
  const hass = useHass()
  if (live) {
    vi.spyOn(hass, 'httpSession').mockReturnValue({ baseUrl: 'http://h', token: 't' })
    vi.spyOn(hass, 'freshHttpSession').mockResolvedValue({ baseUrl: 'http://h', token: 't' })
    // The bridge's status, for its address.
    ;(hass as unknown as { conn: unknown }).conn = { sendMessagePromise: async () => ({ url: bridgeUrl }) }
  }
  app.mount(el)
  await nextTick()
  return el
}

function pickFolder(el: HTMLElement, files: { path: string; text: string }[]) {
  const input = el.querySelector<HTMLInputElement>('[data-testid="ha-import-folder"]')!
  const list = files.map((f) => {
    const blob = new File([f.text], f.path.split('/').pop()!)
    Object.defineProperty(blob, 'webkitRelativePath', { value: f.path })
    return blob
  })
  Object.defineProperty(input, 'files', { value: list, configurable: true })
  input.dispatchEvent(new Event('change'))
}

describe('the import panel', () => {
  it('previews, then brings it over when asked', async () => {
    const el = await mountPanel(true)
    const sent: { files: Record<string, string>; apply: boolean }[] = []
    vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => {
      const body = JSON.parse(init.body as string)
      sent.push(body)
      return new Response(JSON.stringify({ applied: body.apply, report: report() }), { status: 200 })
    })
    pickFolder(el, [
      { path: 'config/automations.yaml', text: '[]' },
      { path: 'config/secrets.yaml', text: 'code: 1' },
    ])
    await until(() => !!el.querySelector('[data-testid="ha-import-apply"]'))
    expect(sent).toEqual([{ files: { 'automations.yaml': '[]' }, apply: false }])
    expect(el.querySelector('[data-testid="ha-import-status"]')!.textContent).toContain('Nothing has changed yet')
    expect(el.querySelector('[data-count="Automations"]')!.textContent!.replace(/\s+/g, ' ').trim()).toBe('2 of 3')
    expect(el.textContent).toContain('come over turned off')

    el.querySelector<HTMLButtonElement>('[data-testid="ha-import-apply"]')!.click()
    await until(() => sent.length === 2 && !el.querySelector('[data-testid="ha-import-apply"]'))
    expect(sent[1]!.apply).toBe(true)
    expect(el.querySelector('[data-testid="ha-import-status"]')!.textContent).toContain('Brought over from “config”')
  })

  it('says so when the folder isn’t HA’s, and sends nothing', async () => {
    const el = await mountPanel(true)
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    pickFolder(el, [{ path: 'Pictures/cat.jpg', text: 'x' }])
    await until(() => !!el.querySelector('[role="alert"]'))
    expect(el.querySelector('[role="alert"]')!.textContent).toContain('configuration.yaml')
    expect(fetch).not.toHaveBeenCalled()
  })

  it('reads a running Home Assistant, and the bridge’s when it has one', async () => {
    const el = await mountPanel(true, 'http://ha.lan:8123')
    const sent: { from: unknown; apply: boolean }[] = []
    vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => {
      const body = JSON.parse(init.body as string)
      sent.push(body)
      return new Response(JSON.stringify({ applied: body.apply, report: report() }), { status: 200 })
    })
    // Without a token it says what's missing, and sends nothing.
    el.querySelector<HTMLButtonElement>('[data-testid="ha-import-read"]')!.click()
    await until(() => !!el.querySelector('[role="alert"]'))
    expect(sent).toEqual([])

    const type = (id: string, v: string) => {
      const i = el.querySelector<HTMLInputElement>(`[data-testid="${id}"]`)!
      i.value = v
      i.dispatchEvent(new Event('input'))
    }
    type('ha-import-url', 'http://ha.lan:8123')
    type('ha-import-token', 'long-lived')
    el.querySelector<HTMLButtonElement>('[data-testid="ha-import-read"]')!.click()
    await until(() => !!el.querySelector('[data-testid="ha-import-apply"]'))
    expect(sent).toEqual([{ from: { url: 'http://ha.lan:8123', token: 'long-lived' }, apply: false }])
    expect(el.querySelector('[data-testid="ha-import-status"]')!.textContent).toContain('From “http://ha.lan:8123”')
    el.querySelector<HTMLButtonElement>('[data-testid="ha-import-apply"]')!.click()
    await until(() => sent.length === 2 && !el.querySelector('[data-testid="ha-import-apply"]'))
    expect(sent[1]).toEqual({ from: { url: 'http://ha.lan:8123', token: 'long-lived' }, apply: true })

    // Done: start over, and use the bridge's this time.
    ;[...el.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.trim() === 'Done')!.click()
    await until(() => !!el.querySelector('[data-testid="ha-import-bridge"]'))
    expect(el.querySelector<HTMLInputElement>('[data-testid="ha-import-token"]')!.value).toBe('')
    el.querySelector<HTMLButtonElement>('[data-testid="ha-import-bridge"]')!.click()
    await until(() => sent.length === 3)
    expect(sent[2]).toEqual({ from: 'bridge', apply: false })
  })

  it('isn’t offered in the demo', async () => {
    const el = await mountPanel(false)
    expect(el.querySelector('[data-testid="ha-import-folder"]')).toBeNull()
    expect(el.textContent).toContain('needs a Runewatt server')
  })
})
