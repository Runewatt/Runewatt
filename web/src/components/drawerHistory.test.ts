import { afterEach, describe, expect, it } from 'vitest'
import { createApp, h, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import DrawerHistory from './DrawerHistory.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { isNumeric } from '@/history/model'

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

async function mount(id: string) {
  const pinia = createPinia()
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/', component: { render: () => null } }, { path: '/history', component: { render: () => null } }] })
  hass = useHass(pinia)
  await hass.connectDemo()
  const ui = useUi(pinia)
  ui.openEntity(id)
  const entity = hass.entities[id]!
  app = createApp({ render: () => h(DrawerHistory, { entity: hass!.entities[id]!, numeric: isNumeric(entity) }) }).use(pinia).use(router)
  await router.push('/')
  const el = document.createElement('div')
  document.body.appendChild(el)
  app.mount(el)
  await router.isReady()
  await nextTick()
  return { el, router, ui }
}

describe("the entity view's history", () => {
  it('shows 24 hours from raw history, then statistics past it for 30 days, and links to History', async () => {
    const { el, router, ui } = await mount('sensor.office_temperature')
    await until(() => !!el.querySelector('[data-testid="history-legend-sensor.office_temperature"]'), 'the chart')
    expect(el.querySelector('[data-testid="drawer-range-24h"]')!.getAttribute('aria-checked')).toBe('true')
    expect(el.querySelector('[data-testid="drawer-stats-note"]')).toBeNull()
    el.querySelector<HTMLElement>('[data-testid="drawer-range-30d"]')!.click()
    await until(() => !!el.querySelector('[data-testid="drawer-stats-note"]'), 'the statistics note')
    expect(el.querySelectorAll('path[fill-opacity]').length).toBeGreaterThan(0)
    const link = el.querySelector<HTMLAnchorElement>('[data-testid="drawer-to-history"]')!
    expect(link.getAttribute('href')).toBe('/history?entity=sensor.office_temperature&range=30d')
    link.click()
    await until(() => router.currentRoute.value.path === '/history', 'History')
    expect(ui.drawerEntity).toBeNull()
  })

  it('keeps the readings on screen while another window loads', async () => {
    const { el } = await mount('sensor.office_temperature')
    await until(() => !!el.querySelector('svg path[stroke-width]'), 'the chart')
    el.querySelector<HTMLElement>('[data-testid="drawer-range-7d"]')!.click()
    await nextTick()
    expect(el.querySelector('[data-testid="drawer-history"]')!.getAttribute('aria-busy')).toBe('true')
    expect(el.textContent).not.toContain('No readings')
    expect(el.querySelectorAll('path').length).toBeGreaterThan(0)
    await until(() => !el.querySelector('[data-testid="drawer-history"]')!.hasAttribute('aria-busy'), 'the 7 days')
  })

  it('shows states as a bar across the window picked', async () => {
    const { el } = await mount('lock.front_door')
    await until(() => !!el.querySelector('.timeline .seg'), 'the timeline')
    el.querySelector<HTMLElement>('[data-testid="drawer-range-7d"]')!.click()
    await nextTick()
    expect(el.querySelector('[data-testid="drawer-range-7d"]')!.getAttribute('aria-checked')).toBe('true')
    await until(() => !!el.querySelector('.timeline .seg'), 'the timeline again')
    expect(el.querySelector('.tl-labels')!.textContent).toMatch(/7 days ago/)
  })
})
