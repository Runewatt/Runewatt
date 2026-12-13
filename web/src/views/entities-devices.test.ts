import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import EntitiesView from './EntitiesView.vue'
import HomeDevices from '@/dashboards/HomeDevices.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'

let app: App | null = null
let hass: ReturnType<typeof useHass> | null = null
afterEach(async () => {
  app?.unmount(); app = null
  await hass?.disconnect(); hass = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})
async function mount(home = false) {
  const pinia = createPinia()
  const router = createRouter({ history: createMemoryHistory(), routes: [
    { path: '/', component: HomeDevices }, { path: '/entities', component: EntitiesView },
  ] })
  app = createApp({ template: '<RouterView />' }).use(pinia).use(router)
  hass = useHass(pinia)
  await hass.connectDemo()
  const ids = hass.entityList.slice(0, 3).map((e) => e.entity_id)
  hass.devices = [
    { id: 'dimmer', name: 'Node 8', name_by_user: 'Living room dimmer', manufacturer: 'Zooz', model: 'RGB dimmer' },
    { id: 'bridge', name: 'Zigbee bridge', manufacturer: 'Zigbee2MQTT' },
  ]
  hass.registry = ids.map((entity_id, i) => ({ entity_id, platform: 'runewatt.mqtt', unique_id: entity_id,
    name: i === 2 ? 'My setting' : null, original_name: 'config_number_220', icon: null, area_id: null,
    device_id: i === 1 ? 'bridge' : 'dimmer', disabled_by: null, hidden_by: null }))
  await router.push(home ? '/' : '/entities?plugin=runewatt.mqtt')
  const el = document.createElement('div'); document.body.appendChild(el); app.mount(el)
  await router.isReady(); await nextTick()
  return { el, router, hass, ids, ui: useUi(pinia) }
}
describe('device context', () => {
  it('groups entities under device names and models, preserves custom names and opens the correct keyboard selection', async () => {
    const { el, ids, ui } = await mount()
    expect([...el.querySelectorAll('.device-head h2')].map((e) => e.textContent)).toEqual(['Living room dimmer', 'Zigbee bridge'])
    expect(el.querySelector('.device-head')?.textContent).toContain('Zooz · RGB dimmer · MQTT')
    expect(el.textContent).toContain('Config number 220')
    expect(el.textContent).toContain('My setting')
    expect(el.textContent).not.toContain('(with device discovery)')
    const list = el.querySelector<HTMLElement>('[role="listbox"]')!
    const last = el.querySelector<HTMLElement>('[data-idx="2"]')!
    last.scrollIntoView = vi.fn()
    list.dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true }))
    await nextTick()
    expect(document.activeElement).toBe(last)
    list.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    expect(ui.drawerEntity).toBe(ids[1])
  })
  it('searches manufacturer/model context and filters exact device links with scoped counts', async () => {
    const { el, router } = await mount()
    const search = el.querySelector<HTMLInputElement>('input[type="search"]')!
    search.value = 'Zooz'; search.dispatchEvent(new Event('input')); await nextTick()
    expect(el.querySelectorAll('[role="option"]')).toHaveLength(2)
    expect(el.querySelectorAll('.device-head')).toHaveLength(1)
    search.value = ''; search.dispatchEvent(new Event('input')); await nextTick()
    await router.push('/entities?device=bridge'); await nextTick()
    expect(el.querySelectorAll('[role="option"]')).toHaveLength(1)
    expect(el.querySelector('.chip span')?.textContent).toBe('1')
    expect(el.querySelector('.device-head h2')?.textContent).toBe('Zigbee bridge')
  })
  it('opens a link made with the id a device had before it was joined into another', async () => {
    const { el, router, hass } = await mount()
    hass.devices = hass.devices.map((d) => d.id === 'bridge' ? { ...d, former_ids: ['old_bridge'] } : d)
    await router.push('/entities?device=old_bridge'); await nextTick()
    expect(el.querySelectorAll('[role="option"]')).toHaveLength(1)
    expect(el.querySelector('.device-head h2')?.textContent).toBe('Zigbee bridge')
    expect(el.textContent).not.toContain('old_bridge')
  })
  it('shows registered devices on an empty Home and links directly to their entities', async () => {
    const { el, router, hass } = await mount(true)
    expect(el.textContent).toContain('Your devices')
    expect(el.textContent).not.toContain('No devices yet')
    el.querySelector<HTMLAnchorElement>('a[href="/entities?device=dimmer"]')!.click()
    await vi.waitFor(() => expect(router.currentRoute.value.query.device).toBe('dimmer'))
    expect(el.querySelectorAll('[role="option"]')).toHaveLength(2)
    await router.push('/'); hass.devices = []; await nextTick()
    expect(el.textContent).toContain('No dashboard controls yet')
    expect(el.textContent).not.toContain('No devices yet')
    expect(el.querySelector('a[href="/entities"]')).not.toBeNull()
  })
  it('keeps entities without device metadata accessible without inventing a device', async () => {
    const { el, hass } = await mount()
    hass.registry = hass.registry.map((e) => ({ ...e, device_id: null })); await nextTick()
    expect(el.querySelectorAll('.device-head')).toHaveLength(1)
    expect(el.querySelector('.device-head h2')?.textContent).toBe('MQTT')
    expect(el.textContent).toContain('No device information provided')
    expect(el.querySelectorAll('[role="option"]')).toHaveLength(3)
  })
})
