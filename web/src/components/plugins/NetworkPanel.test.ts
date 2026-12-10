import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import NetworkPanel from './NetworkPanel.vue'
import type { NetworkView } from '@/plugins/types'

const network = reactive({ view: null as NetworkView | null, scanning: false, load: vi.fn(), scan: vi.fn() })
vi.mock('@/stores/network', () => ({ useNetwork: () => network }))
vi.mock('@/stores/plugins', () => ({
  usePlugins: () => ({
    discovered: { found: [{ plugin_id: 'hue', name: 'Philips Hue', installed: false, devices: [] }] },
    installed: [{ id: 'tasmota', name: 'Tasmota' }],
  }),
}))
vi.mock('@/components/Icon.vue', () => ({ default: { template: '<span />' } }))
let app: App | undefined
afterEach(() => {
  app?.unmount()
  document.body.innerHTML = ''
  network.view = null
  network.load.mockReset()
})

function mount(q = '', onReview = vi.fn()) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(NetworkPanel, { q, onReview }) })
  app.mount(el)
  return el
}

const view: NetworkView = {
  scanning: false,
  scanned_at: 1,
  hosts: [
    { address: '192.168.1.40', mac: '00:17:88:01:02:03', maker: 'Philips Lighting', kind: 'hub', services: [{ via: 'mdns', type: '_hue._tcp', port: 443 }], plugins: ['hue'] },
    { address: '192.168.1.9', name: 'Office Printer', model: 'HP LaserJet', kind: 'printer', page: 'http://192.168.1.9/', services: [{ via: 'mdns', type: '_ipp._tcp' }, { via: 'mdns', type: '_http._tcp' }, { via: 'mdns', type: '_device-info._tcp' }] },
    { address: '192.168.1.30', mac: 'da:a1:19:01:02:03', private_mac: true, kind: 'personal', services: [] },
    { address: '192.168.1.20', hostname: 'esp-plug', kind: 'smart', services: [], plugins: ['tasmota'] },
  ],
}

it('loads the last scan and asks for one when there is none', async () => {
  const el = mount()
  expect(network.load).toHaveBeenCalled()
  expect(el.textContent).toContain("hasn't scanned")
  el.querySelector<HTMLButtonElement>('[data-testid="network-scan"]')!.click()
  expect(network.scan).toHaveBeenCalled()
})

it('lists hosts by address with what they offer, their page and their plugins', async () => {
  network.view = view
  const el = mount()
  await nextTick()
  const hosts = [...el.querySelectorAll('.host')] as [Element, Element, Element, Element]
  expect(hosts.map((h) => h.querySelector('.host-name')!.textContent)).toEqual(['Office Printer', 'esp-plug', '192.168.1.30', '192.168.1.40'])
  const printer = hosts[0]
  expect([...printer.querySelectorAll('.chip')].map((c) => c.textContent)).toEqual(['Printing', 'Web page'])
  expect(printer.querySelector('a')!.getAttribute('href')).toBe('http://192.168.1.9/')
  expect(printer.querySelector('.meta')!.textContent).toBe('Printer · HP LaserJet')
  expect(hosts[1].querySelector('.chip-plugin')!.tagName).toBe('SPAN')
  expect(hosts[2].textContent).toContain('Private address')
  expect(hosts[3].querySelector('.meta')!.textContent).toBe('Hub · Philips Lighting')
})

it('finds hosts by any word and filters by kind', async () => {
  network.view = view
  const onReview = vi.fn()
  const el = mount('philips', onReview)
  await nextTick()
  expect(el.querySelectorAll('.host')).toHaveLength(1)
  el.querySelector<HTMLButtonElement>('button.chip-add')!.click()
  expect(onReview).toHaveBeenCalledWith('hue')
  app!.unmount()
  const all = mount()
  await nextTick()
  const chip = [...all.querySelectorAll<HTMLButtonElement>('.kinds .fchip')].find((b) => b.dataset.kind === 'printer')!
  chip.click()
  await nextTick()
  expect(all.querySelectorAll('.host')).toHaveLength(1)
  expect(chip.getAttribute('aria-pressed')).toBe('true')
})
