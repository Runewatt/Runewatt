import { afterEach, expect, it, vi } from 'vitest'
import { createApp, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import SetupPanel from './SetupPanel.vue'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import type { InstalledPlugin, SetupStatus } from '@/plugins/types'
import { initialInstalled } from '@/plugins/mockRegistry'

let app: App | null = null
afterEach(() => { app?.unmount(); app = null; document.body.innerHTML = ''; vi.restoreAllMocks() })
const flush = () => new Promise(resolve => setTimeout(resolve, 20))

it('keeps setup open through save, failed tests and pairing without sending hidden secrets or granting access', async () => {
  const p = reactive<InstalledPlugin>({ ...initialInstalled()[0]!, id: 'runewatt.hue', plugin_id: 'runewatt.hue', config: { host: 'bridge.local' }, config_secrets: { app_key: true }, grants: ['lan:http:{config.host}'],
    config_schema: { type: 'object', properties: { host: { type: 'string' }, app_key: { type: 'string', format: 'password' } } },
    setup: { instructions: 'Press the link button.', status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'hue_bridge.test_connection', actions: [{ service: 'hue_bridge.pair', title: 'Pair bridge', description: 'Press the bridge button first.' }] },
  })
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(SetupPanel, { plugin: p }).use(createPinia())
  await useHass().connectDemo()
  let result: SetupStatus = { state: 'needs_pairing', runtime: 'running', config_choices: {
    host: [{ value:'192.168.1.25', label:'Kitchen bridge', description:'Identity checked' }],
  } }
  let complete!: (value: SetupStatus) => void
  const send = vi.spyOn(useHass().conn!, 'sendMessagePromise').mockImplementation(async (msg) => {
    if (msg.type === 'runewatt/plugins/setup_action') return new Promise(resolve => { complete = resolve }) as never
    return result as never
  })
  const save = vi.spyOn(usePlugins(), 'setConfig').mockImplementation(async (_, config) => {
    p.config = config; result = { state: 'unavailable', runtime: 'running', detail: 'Bridge refused the key.' }; return true
  })
  app.mount(el); await flush()
  expect(el.textContent).toContain('Needs pairing')
  const host = el.querySelector<HTMLInputElement>('[data-testid="cfg-host"]')!
  const picker = el.querySelector<HTMLSelectElement>('[data-testid="cfg-host-choices"]')!
  expect(picker.textContent).toContain('Kitchen bridge')
  picker.value='192.168.1.25'; picker.dispatchEvent(new Event('change')); await flush()
  expect(host.value).toBe('192.168.1.25')
  expect(save).not.toHaveBeenCalled()
  expect(p.grants).toEqual(['lan:http:{config.host}'])
  host.value = 'other.local'; host.dispatchEvent(new Event('input')); await flush()
  el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })); await flush()
  expect(save.mock.calls[0]![1]).toEqual({ host: 'other.local' })
  expect(el.querySelector('[data-testid="plugin-setup"]')).not.toBeNull()
  expect(el.textContent).toContain('Bridge refused the key.')
  const button = (text: string) => [...el.querySelectorAll<HTMLButtonElement>('button')].find(b => b.textContent === text)!
  button('Test connection').click(); await flush()
  expect(button('Test connection').disabled).toBe(true)
  complete({ state: 'unavailable', runtime: 'running', action_error: 'Check the bridge address.' }); await flush()
  expect(el.querySelector('[role="alert"]')?.textContent).toBe('Check the bridge address.')
  button('Pair bridge').click(); await flush()
  complete({ state: 'connected', runtime: 'running' }); await flush()
  expect(el.querySelector('[role="status"]')?.textContent).toBe('Connected')
  expect(el.querySelector('[role="alert"]')).toBeNull()
  expect(p.grants).toEqual(['lan:http:{config.host}'])
  expect(send.mock.calls.filter(([m]) => m.type === 'runewatt/plugins/setup_action').map(([m]) => m.service)).toEqual(['hue_bridge.test_connection', 'hue_bridge.pair'])
})

it.each([
  ['https://auth.example/authorize?client_id=public&state=random&scope=read', true],
  ['http://auth.example/authorize', false],
  ['javascript:alert(1)', false],
  ['https://user:password@auth.example/', false],
  ['https://auth.example/#access_token=private', false],
  ['https://auth.example/?client_secret=private', false],
  ['https://auth.example/?%61ccess_token=private', false],
  ['https://auth.example/?code=private', false],
  [`https://auth.example/${'x'.repeat(4096)}`, false],
])('renders safe external sign-in handoffs: %s', async (authorization_url, allowed) => {
  const p: InstalledPlugin = { ...initialInstalled()[0]!, setup: {
    instructions: 'Sign in and paste the returned address into Settings.',
    status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'miele.test_connection',
  } }
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(SetupPanel, { plugin: p }).use(createPinia())
  await useHass().connectDemo()
  vi.spyOn(useHass().conn!, 'sendMessagePromise').mockResolvedValue({
    state: 'needs_pairing', runtime: 'running', authorization_url,
  } as never)
  app.mount(el); await flush()
  const link = el.querySelector<HTMLAnchorElement>('[data-testid="setup-authorization"]')
  expect(!!link).toBe(allowed)
  if (link) {
    expect(link.textContent).toBe('Sign in at auth.example')
    expect(link.href).toBe(authorization_url)
    expect(link.rel).toBe('noopener noreferrer')
    expect(link.target).toBe('_blank')
    expect(link.getAttribute('referrerpolicy')).toBe('no-referrer')
  }
  expect(el.textContent).not.toContain(authorization_url)
})
