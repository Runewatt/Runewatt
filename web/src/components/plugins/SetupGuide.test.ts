import { afterEach, expect, it } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import SetupGuide from './SetupGuide.vue'
import ConfigForm from './ConfigForm.vue'
import type { JsonSchema, PluginSetup } from '@/plugins/types'
import { qrMatrix, qrPath } from '@/utils/qr'

let app: App | null = null
afterEach(() => { app?.unmount(); app = null; document.body.innerHTML = '' })

const setup: PluginSetup = {
  instructions: 'Enter the console address and an API key.',
  status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'unifi_protect.test_connection',
  steps: ['Open UniFi Protect on your console.', 'Go to Settings › Control Plane › Integrations.', 'Create an API key and copy it.'],
  links: [{ title: 'Open UniFi Protect', url: 'https://{config.host}/protect/', qr: true }, { title: 'Read the docs', url: 'https://example.com/keys' }],
  help_fields: ['api_key'],
}
const schema: JsonSchema = { type: 'object', properties: { host: { type: 'string', title: 'Console address' }, api_key: { type: 'string', format: 'password', title: 'Protect API key' } } }

function mount(component: object, props: Record<string, unknown>) {
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(component, props).use(createPinia())
  app.mount(el)
  return el
}

it('numbers the steps and shows each link with its destination host', () => {
  const el = mount(SetupGuide, { setup, config: { host: '192.168.1.10' }, schema })
  const steps = [...el.querySelectorAll('[data-testid="setup-steps"] li')].map((li) => li.textContent)
  expect(el.querySelector('[data-testid="setup-steps"]')?.tagName).toBe('OL')
  expect(steps).toEqual(setup.steps)
  const links = [...el.querySelectorAll<HTMLAnchorElement>('a[data-testid="setup-link-open"]')]
  expect(links.map((a) => a.href)).toEqual(['https://192.168.1.10/protect/', 'https://example.com/keys'])
  for (const a of links) {
    expect(a.target).toBe('_blank')
    expect(a.rel).toBe('noopener noreferrer')
    expect(a.getAttribute('referrerpolicy')).toBe('no-referrer')
  }
  expect([...el.querySelectorAll('[data-testid="setup-link-host"]')].map((h) => h.textContent)).toEqual(['192.168.1.10', 'example.com'])
  // A QR code only where the manifest asks for one, and only on request.
  expect(el.querySelectorAll('[data-testid="setup-link-qr-toggle"]')).toHaveLength(1)
  expect(el.querySelector('[data-testid="setup-link-qr"]')).toBeNull()
})

it('draws the QR code of the filled-in address in the page when asked', async () => {
  const el = mount(SetupGuide, { setup, config: { host: 'nvr.local:8443' }, schema })
  const toggle = el.querySelector<HTMLButtonElement>('[data-testid="setup-link-qr-toggle"]')!
  expect(toggle.textContent).toContain('Show QR code')
  expect(toggle.getAttribute('aria-expanded')).toBe('false')
  toggle.click(); await nextTick()
  const svg = el.querySelector('[data-testid="setup-link-qr"]')!
  expect(svg.tagName.toLowerCase()).toBe('svg')
  expect(svg.getAttribute('aria-label')).toBe('QR code that opens nvr.local:8443')
  expect(svg.querySelector('path')?.getAttribute('d')).toBe(qrPath(qrMatrix('https://nvr.local:8443/protect/', 'M')!))
  expect(svg.querySelector('image, use, foreignObject')).toBeNull()
  expect(toggle.textContent).toContain('Hide QR code')
  expect(toggle.getAttribute('aria-expanded')).toBe('true')
  toggle.click(); await nextTick()
  expect(el.querySelector('[data-testid="setup-link-qr"]')).toBeNull()
})

it('shows a link disabled, with no address and no QR code, until its setting is a plain host', async () => {
  const config = reactive<Record<string, unknown>>({ host: 'https://nvr.local/protect' })
  const el = mount(SetupGuide, { setup, config, schema })
  const first = el.querySelector('[data-testid="setup-link"]')!
  const button = first.querySelector<HTMLButtonElement>('[data-testid="setup-link-open"]')!
  expect(button.tagName).toBe('BUTTON')
  expect(button.disabled).toBe(true)
  expect(first.querySelector('a')).toBeNull()
  expect(first.querySelector('[data-testid="setup-link-qr-toggle"]')).toBeNull()
  expect(first.textContent).toContain('Enter the Console address setting to use this link.')
  expect(el.innerHTML).not.toContain('nvr.local')
  config.host = 'nvr.local'; await nextTick()
  expect(el.querySelector<HTMLAnchorElement>('a[data-testid="setup-link-open"]')?.href).toBe('https://nvr.local/protect/')
})

it('drops links that are not safe to show and renders nothing without steps or links', () => {
  const el = mount(SetupGuide, { setup: { ...setup, steps: [], links: [{ title: 'Bad', url: 'javascript:alert(1)' }, { title: 'Key', url: 'https://{config.api_key}/' }] }, config: { api_key: 'nvr.local' }, secrets: { api_key: true }, schema })
  expect(el.querySelector('[data-testid="setup-guide"]')).toBeNull()
})

it('puts a How to get this disclosure under the settings the setup names', async () => {
  const el = mount(ConfigForm, { schema, value: { host: 'nvr.local' }, secrets: { api_key: false }, setup })
  expect(el.querySelector('[data-testid="cfg-host-how"]')).toBeNull()
  const how = el.querySelector('[data-testid="cfg-api_key-how"]')!
  const toggle = how.querySelector<HTMLButtonElement>('button')!
  expect(toggle.textContent).toContain('How to get this')
  expect(how.querySelector('[data-testid="setup-steps"]')).toBeNull()
  toggle.click(); await nextTick()
  expect(toggle.getAttribute('aria-expanded')).toBe('true')
  expect([...how.querySelectorAll('[data-testid="setup-steps"] li')].map((li) => li.textContent)).toEqual(setup.steps)
  expect(how.querySelector<HTMLAnchorElement>('a[data-testid="setup-link-open"]')?.href).toBe('https://nvr.local/protect/')
  // The address as typed, before it is saved: the key it explains is still missing.
  const host = el.querySelector<HTMLInputElement>('[data-testid="cfg-host"]')!
  host.value = '10.0.0.7'; host.dispatchEvent(new Event('input')); await nextTick()
  expect(how.querySelector<HTMLAnchorElement>('a[data-testid="setup-link-open"]')?.href).toBe('https://10.0.0.7/protect/')
})
