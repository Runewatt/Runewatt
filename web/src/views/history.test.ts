import { afterEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import HistoryView from './HistoryView.vue'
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
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/history', component: HistoryView }, { path: '/logbook', component: { render: () => null } }] })
  app = createApp({ template: '<RouterView />' }).use(pinia).use(router)
  hass = useHass(pinia)
  await hass.connectDemo()
  await router.push(path)
  const el = document.createElement('div')
  document.body.appendChild(el)
  app.mount(el)
  await router.isReady()
  await nextTick()
  return { el, router, ui: useUi(pinia) }
}

describe('the History page', () => {
  it('asks what to show, then shows a picked area as charts by unit and timelines', async () => {
    const { el, router } = await mount('/history')
    expect(el.querySelector('[data-testid="history-empty"]')).not.toBeNull()
    const input = el.querySelector<HTMLInputElement>('[data-testid="target-search"]')!
    input.dispatchEvent(new Event('focus'))
    input.value = 'living'
    input.dispatchEvent(new Event('input'))
    await nextTick()
    el.querySelector<HTMLElement>('[data-testid="target-option-area-living_room"]')!.click()
    await until(() => router.currentRoute.value.query.area === 'living_room', 'the address')
    await until(() => el.querySelectorAll('[data-testid="history-chart"]').length >= 2, 'charts')
    // Temperature and humidity: one chart each.
    const charts = [...el.querySelectorAll('[data-testid="history-chart"]')].map((c) => c.getAttribute('aria-label'))
    expect(charts).toContain('Chart in °C')
    expect(charts).toContain('Chart in %')
    await until(() => !!el.querySelector('[data-testid="history-timelines"]'), 'timelines')
    expect(el.querySelector('[data-testid="history-timeline-light.living_room_ceiling"] .seg')).not.toBeNull()
  })

  it('offers readings and rooms to start with, and a pick shows them', async () => {
    const { el, router } = await mount('/history')
    await until(() => !!el.querySelector('[data-testid="history-quick"]'), 'quick picks')
    const buttons = [...el.querySelectorAll<HTMLElement>('[data-testid="history-quick"] button')]
    const labels = buttons.map((b) => b.textContent!.trim())
    expect(labels).toContain('Temperatures')
    expect(labels).toContain('Living room')
    buttons.find((b) => b.textContent!.trim() === 'Temperatures')!.click()
    await until(() => String(router.currentRoute.value.query.entity ?? '').includes('sensor.office_temperature'), 'the temperatures in the address')
    await until(() => el.querySelectorAll('[data-testid="history-chart"]').length === 1, 'one chart')
    expect(el.querySelector('[data-testid="history-chart"]')!.getAttribute('aria-label')).toBe('Chart in °C')
    expect(el.querySelector('[data-testid="history-quick"]')).toBeNull()
  })

  it('falls back to long-term statistics past raw history, and says so', async () => {
    const { el } = await mount('/history?entity=sensor.office_temperature&range=7d')
    await until(() => !!el.querySelector('[data-testid="history-stats-note"]'), 'the statistics note')
    expect(el.querySelector('[data-testid="history-stats-note"]')!.textContent).toContain('hourly averages')
    expect(el.querySelector('[data-testid="range-7d"]')!.getAttribute('aria-checked')).toBe('true')
    // The lows and highs draw as a band behind the line.
    expect(el.querySelectorAll('[data-testid="history-chart"] path[fill-opacity]').length).toBeGreaterThan(0)
  })

  it('needs no statistics within raw history, opens an entity from its legend and changes the window in the address', async () => {
    const { el, router, ui } = await mount('/history?entity=sensor.office_temperature,binary_sensor.front_door&range=1h')
    await until(() => !!el.querySelector('[data-testid="history-legend-sensor.office_temperature"]'), 'the legend')
    expect(el.querySelector('[data-testid="history-stats-note"]')).toBeNull()
    el.querySelector<HTMLElement>('[data-testid="history-legend-sensor.office_temperature"]')!.click()
    expect(ui.drawerEntity).toBe('sensor.office_temperature')
    el.querySelector<HTMLElement>('[data-testid="range-earlier"]')!.click()
    await until(() => router.currentRoute.value.query.start !== undefined, 'a custom window')
    await until(() => !!el.querySelector('[data-testid="history-zoom-out"]'), 'zoom out')
    el.querySelector<HTMLElement>('[data-testid="range-today"]')!.click()
    await until(() => router.currentRoute.value.query.range === 'today', 'today')
    expect(router.currentRoute.value.query.entity).toBe('sensor.office_temperature,binary_sensor.front_door')
  })
})
