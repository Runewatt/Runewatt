import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import NetworkPanel from './NetworkPanel.vue'
import type { Inspection, NetworkView } from '@/plugins/types'
import { agentBrief } from '@/plugins/network'

const network = reactive({ view: null as NetworkView | null, scanning: false, load: vi.fn(), scan: vi.fn(), inspect: vi.fn() })
vi.mock('@/stores/network', () => ({ useNetwork: () => network }))
vi.mock('@/stores/plugins', () => ({
  usePlugins: () => ({
    discovered: { found: [{ plugin_id: 'hue', name: 'Philips Hue', installed: false, devices: [] }] },
    installed: [{ id: 'tasmota', name: 'Tasmota' }],
  }),
}))
vi.mock('@/components/Icon.vue', () => ({ default: { template: '<span />' } }))
vi.mock('@/components/NewPip.vue', () => ({ default: { template: '<span />' } }))
vi.mock('@/news', () => ({ markSeen: vi.fn() }))
vi.mock('@/themes/appVars', () => ({ useAppThemeVars: () => ({}) }))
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

const looked: Inspection = {
  host: { ...view.hosts[3]!, services: [{ via: 'mdns', type: '_http._tcp', port: 80, txt: { md: 'Plug S', fw: '13.1' } }] },
  ports: [
    { port: 23, usually: 'telnet', greeting: 'Tasmota console' },
    { port: 80, usually: 'http', http: { url: 'http://192.168.1.20/', status: 401, server: 'Tasmota/13.1', title: 'Plug', auth: 'Basic realm="Tasmota"' } },
  ],
}

it('inspects a host: its open ports, what they say, and a brief for an AI agent', async () => {
  network.view = view
  network.inspect.mockResolvedValue(looked)
  const el = mount()
  await nextTick()
  const host = [...el.querySelectorAll('.host')].find((h) => h.textContent!.includes('esp-plug'))!
  host.querySelector<HTMLButtonElement>('[data-testid="network-inspect"]')!.click()
  await vi.waitFor(() => expect(document.querySelector('[data-testid="inspect-ports"]')).not.toBeNull())
  expect(network.inspect).toHaveBeenCalledWith('192.168.1.20')
  const sheet = document.querySelector('[data-testid="device-inspector"]')!
  expect(sheet.querySelector('h2')!.textContent).toBe('esp-plug')
  const ports = [...sheet.querySelectorAll('.port')]
  expect(ports.map((p) => p.querySelector('.num')!.textContent)).toEqual(['23', '80'])
  expect(ports[0]!.textContent).toContain('Tasmota console')
  expect(ports[1]!.textContent).toContain('HTTP 401')
  expect(ports[1]!.textContent).toContain('Wants a login')
  expect(sheet.querySelector('dl')!.textContent).toContain('13.1')
  expect(sheet.querySelector('[data-testid="copy-agent-brief"]')).not.toBeNull()
})

it('writes a brief with the facts and the tools to try them with', () => {
  const b = agentBrief(looked)
  expect(b).toContain('- Address: 192.168.1.20')
  expect(b).toContain('- Hostname: esp-plug')
  expect(b).toContain('mDNS _http._tcp on port 80 (TXT: md=Plug S, fw=13.1)')
  expect(b).toContain('- 23 (usually telnet): greets with "Tasmota console"')
  expect(b).toContain('wants a login (Basic realm="Tasmota")')
  expect(b).toContain('`probe_network_host`')
  expect(b).toContain('"address": "192.168.1.20"')
  expect(b).toContain('HTTP devices plugin (`dev.runewatt.examples.rest`)')
})

it('never offers to inspect this machine', async () => {
  network.view = { ...view, hosts: [{ address: '192.168.1.2', kind: 'this', services: [] }] }
  const el = mount()
  await nextTick()
  expect(el.querySelector('[data-testid="network-inspect"]')).toBeNull()
})

it('says what a console is doing, and finds it by that', async () => {
  network.view = {
    scanning: false,
    scanned_at: 1,
    hosts: [
      { address: '192.168.1.80', name: 'Living Room PS5', model: 'PS5', kind: 'game', services: [], console: { platform: 'playstation', model: 'PS5', state: 'on', playing: 'Astro Bot' } },
      { address: '192.168.1.81', name: 'steamdeck', model: 'Steam Deck', kind: 'game', services: [], console: { platform: 'steam', model: 'Steam Deck', state: 'on' } },
      { address: '192.168.1.82', name: 'PS4-123', model: 'PS4', kind: 'game', services: [], console: { platform: 'playstation', model: 'PS4', state: 'standby' } },
    ],
  }
  const el = mount()
  await nextTick()
  expect([...el.querySelectorAll('[data-testid="console-status"]')].map((s) => s.textContent!.trim())).toEqual(['Playing Astro Bot', 'Steam is open', 'In rest mode'])
  app!.unmount()
  const found = mount('astro')
  await nextTick()
  expect(found.querySelectorAll('.host')).toHaveLength(1)
})
