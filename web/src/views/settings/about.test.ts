import { afterEach, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { useHass } from '@/stores/hass'
import { DEMO_CONFIG } from '@/ha/mockData'
import AboutView from './AboutView.vue'
import ConnectionView from './ConnectionView.vue'

let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })

it('distinguishes the app, native server, and API compatibility versions', async () => {
  const host = document.createElement('div')
  document.body.append(host)
  const pinia = createPinia()
  app = createApp(AboutView).use(pinia)
  const hass = useHass(pinia)
  hass.mode = 'live'
  hass.config = { ...DEMO_CONFIG, runewatt_version: '0.5.1', version: '2025.11.0' }
  app.mount(host)
  expect(host.querySelector('[data-testid="app-version"]')?.textContent).toBe(import.meta.env.VITE_RUNEWATT_VERSION)
  expect(host.querySelector('[data-testid="server-version"]')?.textContent).toBe('0.5.1')
  expect(host.textContent).toContain('Home Assistant API compatibility')
  delete hass.config.runewatt_version
  await nextTick()
  expect(host.textContent).toContain('Home Assistant version')
  expect(host.textContent).not.toContain('Server version')
  hass.mode = 'demo'
  await nextTick()
  expect(host.querySelector('[data-testid="server-version"]')).toBeNull()
  expect(host.textContent).toContain('no live server')
})

it('uses the native server release on Connection instead of the compatibility number', () => {
  const host = document.createElement('div')
  document.body.append(host)
  const pinia = createPinia()
  app = createApp(ConnectionView).use(pinia)
  const hass = useHass(pinia)
  hass.mode = 'live'
  hass.config = { ...DEMO_CONFIG, runewatt_version: '0.5.1', version: '2025.11.0' }
  app.mount(host)
  expect(host.textContent).toContain('0.5.1')
  expect(host.textContent).not.toContain('2025.11.0')
})

it('says how updates stand, with Check now and a link to the update settings', async () => {
  const { createMemoryHistory, createRouter } = await import('vue-router')
  const host = document.createElement('div')
  document.body.append(host)
  const pinia = createPinia()
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:any(.*)*', component: { template: '<div />' } }] })
  app = createApp(AboutView).use(pinia).use(router)
  const hass = useHass(pinia)
  await hass.connectDemo()
  app.mount(host)
  const state = () => host.querySelector('[data-testid="about-updates-state"]')?.textContent
  for (let i = 0; i < 100 && !state(); i++) await new Promise((r) => setTimeout(r, 20))
  expect(state()).toBe("It's the newest release.")
  expect(host.querySelector('[data-testid="about-updates"]')!.textContent).toMatch(/checked .*Check now\s*Update settings/)
  expect(host.querySelector<HTMLAnchorElement>('[data-testid="about-updates"] a')!.getAttribute('href')).toBe('/settings/server')
})
