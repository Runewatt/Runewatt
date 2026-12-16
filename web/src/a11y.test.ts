// The accessibility check: the whole app, in the demo house, page by page, through axe (the engine browsers'
// accessibility tools use). Any rule axe can check without a real browser fails the test: missing names and labels,
// broken ARIA, landmarks, headings, lists, tables, duplicate ids. Color contrast needs real rendering, so it's left
// to the themes' own checks (themes/themes.test.ts checks every theme against WCAG AA).
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import { createApp, type App as VueApp } from 'vue'
import { createPinia } from 'pinia'
import axe from 'axe-core'

const db = vi.hoisted(() => new Map<string, unknown>())
vi.mock('@/utils/idb', () => ({
  idbGet: async (k: string) => db.get(k),
  idbSet: async (k: string, v: unknown) => void db.set(k, v),
  idbDelete: async (k: string) => void db.delete(k),
}))

const { default: App } = await import('./App.vue')
const { router } = await import('./router')
const { useHass } = await import('./stores/hass')
const { startI18n } = await import('./i18n')

function fakeStorage(): Storage {
  const m = new Map<string, string>()
  return {
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
    clear: () => m.clear(),
    key: (i: number) => [...m.keys()][i] ?? null,
    get length() {
      return m.size
    },
  }
}

async function until(cond: () => boolean, what: string, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}: ${document.body.textContent?.slice(0, 300)}`)
    await new Promise((r) => setTimeout(r, 25))
  }
}
const settle = () => new Promise((r) => setTimeout(r, 150))

const RULES_OFF = {
  // Needs layout and real colors.
  'color-contrast': { enabled: false },
  'color-contrast-enhanced': { enabled: false },
  // jsdom can't tell what's scrolled or clipped.
  'scrollable-region-focusable': { enabled: false },
}

async function check(): Promise<string[]> {
  // A page that didn't draw would pass: make sure there's a page to check.
  expect(document.querySelectorAll('#main *').length).toBeGreaterThan(5)
  const results = await axe.run(document, { rules: RULES_OFF, resultTypes: ['violations'] })
  return results.violations.flatMap((v) => v.nodes.map((n) => `${v.id}: ${n.target.join(' ')} (${v.help})`))
}

let app: VueApp | null = null
let hass: ReturnType<typeof useHass> | null = null

beforeAll(async () => {
  vi.stubGlobal('localStorage', fakeStorage())
  startI18n() // <html lang>, as main.ts does
  // The app opens the demo house for ?demo in a development build (tests are one).
  await router.push({ path: '/', query: { demo: '' } })
  const el = document.createElement('div')
  document.body.appendChild(el)
  const pinia = createPinia()
  app = createApp(App).use(pinia).use(router)
  app.mount(el)
  hass = useHass(pinia)
  await until(() => !!document.querySelector('#main h1'), 'the demo house')
}, 30_000)

afterAll(async () => {
  await hass?.disconnect()
  app?.unmount()
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const PAGES: [path: string, ready: string][] = [
  ['/', '#main h1'],
  ['/entities', '#main h1'],
  ['/automations', '#main h1'],
  ['/scripts', '#main h1'],
  ['/scenes', '#main h1'],
  ['/energy', '#main h1'],
  ['/history?area=living_room', '#main h1'],
  ['/logbook', '#main h1'],
  ['/plugins', '#main h1'],
  ['/plugin-pages', '#main h1'],
  ['/dashboards/themes', '#main h1'],
  // The showcase's floor plan: its devices are buttons (in a list here, where the picture doesn't load).
  ['/d/showcase-rooms', '.floorplan [role="button"]'],
  ['/settings', '[data-route-focus]'],
  ['/settings/performance', '[data-route-focus]'],
  ['/settings/audit', '[data-route-focus]'],
  ['/settings/logs', '[data-route-focus]'],
  ['/settings/health', '[data-route-focus]'],
  ['/settings/zones', '[data-route-focus]'],
  ['/settings/device', '[data-route-focus]'],
  ['/settings/accounts', '[data-route-focus]'],
  ['/settings/tokens', '[data-route-focus]'],
  ['/settings/developer', '[data-route-focus]'],
  ['/settings/areas', '[data-route-focus]'],
  ['/settings/code-cards', '[data-route-focus]'],
  ['/settings/voice', '[data-route-focus]'],
  ['/settings/helpers', '[data-route-focus]'],
  ['/settings/about', '[data-route-focus]'],
  ['/settings/connection', '[data-route-focus]'],
]

describe('accessibility (axe)', () => {
  for (const [path, ready] of PAGES) {
    it(`${path} has no problems axe can find`, async () => {
      await router.push(path)
      await until(() => !!document.querySelector(ready), path)
      await settle()
      expect(await check()).toEqual([])
    }, 30_000)
  }

  // An editor, opened from its list.
  for (const kind of ['automations', 'scripts', 'scenes']) {
    it(`the first of ${kind} open in its editor has no problems axe can find`, async () => {
      await router.push(`/${kind}`)
      await until(() => !!document.querySelector(`#main a[href^="/${kind}/"]`), `a link in ${kind}`)
      const href = document.querySelector<HTMLAnchorElement>(`#main a[href^="/${kind}/"]`)!.getAttribute('href')!
      await router.push(href)
      await until(() => !!document.querySelector('#main h1'), href)
      await settle()
      expect(await check()).toEqual([])
    }, 30_000)
  }

  it('an entity drawer has no problems axe can find', async () => {
    await router.push('/')
    await until(() => !!document.querySelector('#main h1'), 'home')
    const id = Object.keys(hass!.entities).find((e) => e.startsWith('sensor.'))!
    const { useUi } = await import('./stores/ui')
    useUi().openEntity(id)
    await until(() => !!document.querySelector('[role="dialog"]'), 'the drawer')
    await settle()
    expect(await check()).toEqual([])
    useUi().closeEntity()
  }, 30_000)
})
