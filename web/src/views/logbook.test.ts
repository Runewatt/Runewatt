import { afterEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import LogbookView from './LogbookView.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'

let app: App | null = null
let hass: ReturnType<typeof useHass> | null = null
afterEach(async () => {
  app?.unmount()
  app = null
  await hass?.disconnect()
  hass = null
  document.body.innerHTML = ''
})

async function until(cond: () => boolean, what: string, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}: ${document.body.textContent?.slice(0, 400)}`)
    await new Promise((r) => setTimeout(r, 20))
  }
}

async function mount(path: string) {
  const pinia = createPinia()
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/logbook', component: LogbookView },
      { path: '/history', component: { render: () => null } },
    ],
  })
  app = createApp({ template: '<RouterView />' }).use(pinia).use(router)
  hass = useHass(pinia)
  await hass.connectDemo()
  await router.push(path)
  const el = document.createElement('div')
  document.body.appendChild(el)
  app.mount(el)
  await router.isReady()
  await nextTick()
  return { el, router, hass, ui: useUi(pinia) }
}

const entry = (el: HTMLElement, id: string) => el.querySelector<HTMLElement>(`[data-testid="logbook-entry-${id}"]`)

describe('the Logbook page', () => {
  it('lists changes as sentences with their causes, leaves numeric sensors out, and opens an entity', async () => {
    const { el, ui } = await mount('/logbook')
    await until(() => !!entry(el, 'lock.front_door'), 'the lock')
    const lock = [...el.querySelectorAll('[data-testid="logbook-entry-lock.front_door"]')].map((e) => e.textContent ?? '')
    expect(lock.some((t) => /unlocked by Owner, from the app/.test(t))).toBe(true)
    const light = [...el.querySelectorAll('[data-testid^="logbook-entry-light."]')].map((e) => e.textContent ?? '')
    expect(light.some((t) => /turned off by the Kitchen motion automation/.test(t))).toBe(true)
    expect(el.querySelector('[data-testid^="logbook-entry-sensor."]')).toBeNull()
    expect(el.querySelector('h2.day')).not.toBeNull()
    entry(el, 'lock.front_door')!.click()
    expect(ui.drawerEntity).toBe('lock.front_door')
  })

  it('narrows to what the address names and adds new changes as they happen', async () => {
    const { el, hass } = await mount('/logbook?entity=light.kitchen_counter')
    await until(() => !!entry(el, 'light.kitchen_counter'), 'the light')
    expect(el.querySelector('[data-testid="logbook-entry-lock.front_door"]')).toBeNull()
    const before = el.querySelectorAll('[data-testid="logbook-entry-light.kitchen_counter"]').length
    const on = hass.entities['light.kitchen_counter']!.state === 'on'
    await hass.callService('light', on ? 'turn_off' : 'turn_on', {}, { entity_id: 'light.kitchen_counter' })
    await until(() => el.querySelectorAll('[data-testid="logbook-entry-light.kitchen_counter"]').length > before, 'the live entry')
    const newest = entry(el, 'light.kitchen_counter')!.textContent ?? ''
    expect(newest).toContain(on ? 'turned off by Owner, from the app' : 'turned on by Owner, from the app')
    expect(el.querySelector<HTMLAnchorElement>('[data-testid="logbook-to-history"]')!.getAttribute('href')).toBe('/history?entity=light.kitchen_counter')
  })

  it('says when nothing happened', async () => {
    const { el } = await mount('/logbook?entity=light.kitchen_counter&start=2020-01-01T00:00:00.000Z&end=2020-01-02T00:00:00.000Z')
    await until(() => !!el.querySelector('[data-testid="logbook-empty"]'), 'the empty state')
  })
})
