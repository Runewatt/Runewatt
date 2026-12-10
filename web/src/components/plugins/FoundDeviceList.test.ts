import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, type App } from 'vue'
import FoundDeviceList from './FoundDeviceList.vue'
import type { FoundDevice } from '@/plugins/types'

const setupDevice = vi.fn()
vi.mock('@/stores/plugins', () => ({ usePlugins: () => ({ setupDevice }) }))
vi.mock('@/components/Icon.vue', () => ({ default: { template: '<span />' } }))
vi.mock('@/components/NewPip.vue', () => ({ default: { template: '<span />' } }))
// The sheet itself needs the app theme; here it only shows its contents while open.
vi.mock('@/components/Sheet.vue', () => ({ default: { props: ['open'], template: '<div v-if="open"><slot /></div>' } }))
let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = ''; setupDevice.mockReset() })
async function settle() { for (let i = 0; i < 6; i++) await nextTick() }

function mount(devices: FoundDevice[]) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(FoundDeviceList, { devices }) })
  app.mount(el)
  return el
}

it('lists only devices with a page or a setup, and links the page in a new tab', () => {
  const el = mount([
    { via: 'mdns', label: 'Hue Bridge', address: '192.168.1.2' },
    { via: 'mqtt', label: 'Desk lamp', address: '192.168.1.50', page: 'http://192.168.1.50/' },
  ])
  expect(el.querySelectorAll('.dev')).toHaveLength(1)
  const a = el.querySelector<HTMLAnchorElement>('[data-testid="device-page"]')!
  expect(a.href).toBe('http://192.168.1.50/')
  expect(a.target).toBe('_blank')
  expect(a.rel).toContain('noopener')
  expect(el.querySelector('[data-testid="device-setup"]')).toBeNull()
})

it('points a device at the broker, asking for its web password when it has one', async () => {
  const el = mount([{ via: 'probe', label: 'Kettle', address: '192.168.1.51', page: 'http://192.168.1.51/', setup: { kind: 'tasmota', broker: '192.168.1.5:1883', locked: false } }])
  el.querySelector<HTMLButtonElement>('[data-testid="device-setup"]')!.click()
  await settle()
  const sheet = document.querySelector('[data-testid="device-setup-sheet"]')!
  expect(sheet.textContent).toContain('192.168.1.5:1883')
  expect(sheet.querySelector('input')).toBeNull()
  setupDevice.mockResolvedValueOnce('needs_password').mockResolvedValueOnce('ok')
  sheet.dispatchEvent(new Event('submit'))
  await settle()
  expect(setupDevice).toHaveBeenLastCalledWith('192.168.1.51', undefined)
  const pw = document.querySelector<HTMLInputElement>('#dev-setup-pw')!
  pw.value = 'hunter22'
  pw.dispatchEvent(new Event('input'))
  await settle()
  document.querySelector<HTMLFormElement>('[data-testid="device-setup-sheet"]')!.dispatchEvent(new Event('submit'))
  await settle()
  expect(setupDevice).toHaveBeenLastCalledWith('192.168.1.51', 'hunter22')
  expect(document.querySelector('[data-testid="device-setup-sheet"]')).toBeNull()
})

it('says when a device was set up', () => {
  const el = mount([{ via: 'probe', label: 'Kettle', address: '192.168.1.51', set_up: true }])
  expect(el.querySelector('[role="status"]')).not.toBeNull()
  expect(el.querySelector('[data-testid="device-setup"]')).toBeNull()
})
