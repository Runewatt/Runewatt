import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import NetworkMap from './NetworkMap.vue'
import NetworkPanel from './NetworkPanel.vue'
import { networkRows } from '@/plugins/networkGroups'
import type { NetworkHost, NetworkView } from '@/plugins/types'

const hass = reactive({ mode: 'live', ready: true, devices: [] as unknown[], areas: [] as unknown[], entities: {} as Record<string, unknown> })
const network = reactive({ view: null as NetworkView | null, scanning: false, load: vi.fn(), scan: vi.fn(), inspect: vi.fn() })
const seen = vi.hoisted(() => vi.fn())
vi.mock('@/stores/hass', () => ({ useHass: () => hass }))
vi.mock('@/stores/network', () => ({ useNetwork: () => network }))
vi.mock('@/stores/networkIcons', () => ({ useNetworkIcons: () => ({ ready: true, icon: () => 'mdi:lan' }) }))
vi.mock('@/stores/plugins', () => ({ usePlugins: () => ({ discovered: { found: [] }, installed: [] }) }))
vi.mock('@/components/Icon.vue', () => ({ default: { props: ['name'], template: '<span :data-icon="name" />' } }))
vi.mock('@/components/NewPip.vue', () => ({ default: { template: '<span />' } }))
vi.mock('./DeviceInspector.vue', () => ({ default: { props: ['host'], template: '<div data-testid="look">{{ host?.address }}</div>' } }))
vi.mock('@/news', () => ({ markSeen: seen }))

const hosts: NetworkHost[] = [
  { address: '192.168.1.1', name: 'Router', kind: 'router', mac: '00:00:00:00:00:01', services: [] },
  { address: '192.168.1.2', kind: 'this', services: [] },
  { address: '192.168.1.11', name: 'TV', kind: 'tv', mac: '00:00:00:00:00:11', services: [] },
  { address: '192.168.1.12', name: 'Printer', kind: 'printer', services: [] },
  { address: '172.18.0.2', name: 'database', kind: 'unknown', services: [], network: { kind: 'container', evidence: 'interface', interface: 'br-1' } },
]
const rows = networkRows(hosts)
let app: App | undefined
beforeEach(() => localStorage.clear())
afterEach(() => {
  app?.unmount()
  document.body.innerHTML = ''
  Object.assign(hass, { devices: [], areas: [], entities: {} })
  network.view = null
  seen.mockClear()
})
async function mount(component: Parameters<typeof h>[0], props: Record<string, unknown>) {
  const el = document.body.appendChild(document.createElement('div'))
  app = createApp({ render: () => h(component as never, props) })
  app.directive('roving', {})
  app.mount(el)
  await nextTick()
  return el
}
const spot = (el: Element, address: string) => el.querySelector<HTMLElement>(`[data-host="${address}"]`)!

it('draws every host, and opens the closer look on all but this machine', async () => {
  const onInspect = vi.fn()
  const el = await mount(NetworkMap, { hosts: rows, matching: rows, onInspect })
  expect(el.querySelector('[data-testid="map-gateway"]')!.textContent).toContain('Router')
  expect(spot(el, '192.168.1.2').tagName).toBe('DIV')
  expect(spot(el, '192.168.1.11').getAttribute('aria-label')).toContain('192.168.1.11')
  spot(el, '192.168.1.11').click()
  el.querySelector<HTMLElement>('button.kid')!.click()
  expect(onInspect.mock.calls.map(([x]) => x.address)).toEqual(['192.168.1.11', '172.18.0.2'])
  // Nothing says how devices connect, so there's no such grouping, and a hint about it.
  expect(el.querySelector('[data-mode]')).toBeNull()
  expect(el.querySelector('.hint')).not.toBeNull()
})

it('dims what a search leaves out, in place', async () => {
  const el = await mount(NetworkMap, { hosts: rows, matching: rows.filter((r) => r.address === '192.168.1.12') })
  expect(spot(el, '192.168.1.11').classList.contains('dim')).toBe(true)
  expect(spot(el, '192.168.1.12').classList.contains('dim')).toBe(false)
})

it('groups by connection once a plugin reports it, and remembers another choice', async () => {
  hass.entities = {
    'sensor.ap': { entity_id: 'sensor.ap', state: 'online', attributes: { device_id: 'u', mac_address: '00:00:00:00:00:bb', model: 'U6 Pro', site_id: 's' } },
    'device_tracker.tv': { entity_id: 'device_tracker.tv', state: 'home', attributes: { mac: '00:00:00:00:00:11', uplink_device_id: 'u', connection_type: 'WIRELESS' } },
  }
  const el = await mount(NetworkMap, { hosts: rows, matching: rows })
  const chosen = () => el.querySelector('[data-mode][aria-checked="true"]')!.getAttribute('data-mode')
  expect(chosen()).toBe('link')
  expect(spot(el, '192.168.1.11').querySelector('[data-icon="mdi:wifi"]')).not.toBeNull()
  el.querySelector<HTMLElement>('[data-mode="kind"]')!.click()
  await nextTick()
  expect(chosen()).toBe('kind')
  expect(JSON.parse(localStorage.getItem('runewatt.network_map_by')!)).toBe('kind')
})

it('is a view of the Network tab, which a link can ask for', async () => {
  network.view = { scanning: false, scanned_at: 1, hosts }
  const el = await mount(NetworkPanel, { q: '' })
  expect(el.querySelector('[data-testid="network-hosts"]')).not.toBeNull()
  el.querySelector<HTMLElement>('[data-view="map"]')!.click()
  await nextTick()
  expect(el.querySelector('[data-testid="network-hosts"]')).toBeNull()
  expect(seen).toHaveBeenCalledWith('network-map')
  spot(el, '192.168.1.12').click()
  await nextTick()
  expect(el.querySelector('[data-testid="look"]')!.textContent).toBe('192.168.1.12')
  app!.unmount()
  localStorage.clear()
  expect((await mount(NetworkPanel, { q: '', map: true })).querySelector('[data-testid="network-map"]')).not.toBeNull()
})
