import { afterEach, expect, it, vi } from 'vitest'
import { createApp, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import SetupPanel from './SetupPanel.vue'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import type { InstalledPlugin, SetupStatus } from '@/plugins/types'
import { initialInstalled } from '@/plugins/mockRegistry'
import * as navigate from '@/utils/navigate'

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
  expect(button('Test connection').getAttribute('aria-busy')).toBe('true')
  complete({ state: 'unavailable', runtime: 'running', action_error: 'Check the bridge address.' }); await flush()
  const verdict = el.querySelector('[data-testid="setup-test-result"]')!
  expect(verdict.getAttribute('role')).toBe('alert')
  expect(verdict.textContent).toBe('Connection failedCheck the bridge address.')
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

it('shows the sign-in link and an action error under the button that was pressed', async () => {
  const p: InstalledPlugin = { ...initialInstalled()[0]!, setup: {
    instructions: 'Sign in and paste the returned address into Settings.',
    status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'miele.test_connection',
    actions: [
      { service: 'miele.authorize', title: 'Start sign-in', description: 'Generate a sign-in link.' },
      { service: 'miele.finish', title: 'Finish sign-in', description: 'Exchange the Callback URL.' },
    ],
  } }
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(SetupPanel, { plugin: p }).use(createPinia())
  await useHass().connectDemo()
  let reply: SetupStatus = { state: 'needs_setup', runtime: 'running' }
  vi.spyOn(useHass().conn!, 'sendMessagePromise').mockImplementation(async () => reply as never)
  app.mount(el); await flush()
  const block = (title: string) => [...el.querySelectorAll('.setup-action')].find(b => b.querySelector('button')?.textContent === title)!
  expect(el.querySelector('[data-testid="setup-authorization"]')).toBeNull()
  reply = { state: 'needs_pairing', runtime: 'running', authorization_url: 'https://auth.example/login?client_id=public&state=s' }
  block('Start sign-in').querySelector('button')!.click(); await flush()
  expect(block('Start sign-in').querySelector('[data-testid="setup-authorization"]')?.textContent).toBe('Sign in at auth.example')
  expect(el.querySelectorAll('[data-testid="setup-authorization"]')).toHaveLength(1)
  reply = { state: 'needs_pairing', runtime: 'running', authorization_url: 'https://auth.example/login?client_id=public&state=s', action_error: 'Paste the Callback URL first.' }
  block('Finish sign-in').querySelector('button')!.click(); await flush()
  expect(block('Finish sign-in').querySelector('[role="alert"]')?.textContent).toBe('Paste the Callback URL first.')
  expect(block('Finish sign-in').querySelector('[data-testid="setup-authorization"]')).not.toBeNull()
  expect(el.querySelectorAll('[role="alert"]')).toHaveLength(1)
})

it('goes to the provider in this tab when Runewatt catches the sign-in redirect', async () => {
  const p = reactive<InstalledPlugin>({ ...initialInstalled()[0]!, id: 'runewatt.miele', plugin_id: 'runewatt.miele',
    setup: { instructions: 'Sign in.', status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'miele.test_connection',
      actions: [{ service: 'miele.authorize', title: 'Sign in with Miele', description: 'Approve your appliances.' }], oauth: { start: 'miele.authorize', finish: 'miele.finish' } },
  })
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(SetupPanel, { plugin: p }).use(createPinia())
  await useHass().connectDemo()
  const caught = encodeURIComponent(`${window.location.origin}/api/runewatt/oauth/callback`)
  let reply: SetupStatus = { state: 'needs_setup', runtime: 'running' }
  const send = vi.spyOn(useHass().conn!, 'sendMessagePromise').mockImplementation(async () => reply as never)
  const go = vi.spyOn(navigate, 'openHere').mockImplementation(() => {})
  app.mount(el); await flush()
  const button = () => [...el.querySelectorAll<HTMLButtonElement>('button')].find(b => b.textContent === 'Sign in with Miele')!
  // Pasting by hand (the provider returns elsewhere): the link is shown, the tab stays.
  reply = { state: 'needs_pairing', runtime: 'running', authorization_url: 'https://auth.example/login?redirect_uri=http%3A%2F%2Flocalhost%2Fmiele&state=s' }
  button().click(); await flush()
  expect(go).not.toHaveBeenCalled()
  expect(el.querySelector('[data-testid="setup-authorization"]')).not.toBeNull()
  // An error from the plugin keeps the tab here too.
  reply = { state: 'needs_pairing', runtime: 'running', authorization_url: `https://auth.example/login?redirect_uri=${caught}&state=s`, action_error: 'Enter your client ID.' }
  button().click(); await flush()
  expect(go).not.toHaveBeenCalled()
  reply = { state: 'needs_pairing', runtime: 'running', authorization_url: `https://auth.example/login?redirect_uri=${caught}&state=s` }
  button().click(); await flush()
  expect(go).toHaveBeenCalledWith(`https://auth.example/login?redirect_uri=${caught}&state=s`)
  expect(button().getAttribute('aria-busy')).toBe('true')
  const actions = send.mock.calls.map(([m]) => m).filter(m => m.type === 'runewatt/plugins/setup_action')
  expect(actions.every(m => m.origin === window.location.origin)).toBe(true)
  // Back from the provider's page (restored as it was left): ready to try again.
  window.dispatchEvent(Object.assign(new Event('pageshow'), { persisted: true })); await flush()
  expect(button().getAttribute('aria-busy')).not.toBe('true')
})

it('shows a sign-in code with its address, a QR code and a countdown, and turns to Connected by itself', async () => {
  vi.useFakeTimers({ toFake: ['setInterval', 'Date'] })
  try {
    const p: InstalledPlugin = { ...initialInstalled()[0]!, setup: {
      instructions: 'Sign in to your Microsoft account with a code.',
      status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'onedrive.test_connection',
      actions: [{ service: 'onedrive.sign_in', title: 'Get a new code', description: 'If the code ran out.' }],
    } }
    const el = document.createElement('div'); document.body.appendChild(el)
    app = createApp(SetupPanel, { plugin: p }).use(createPinia())
    await useHass().connectDemo()
    let result: SetupStatus = { state: 'needs_pairing', runtime: 'running', detail: 'Sign in to Microsoft: open https://microsoft.com/devicelogin and enter the code WDJB-MJHT.',
      sign_in: { url: 'https://microsoft.com/devicelogin', code: 'WDJB-MJHT', url_complete: 'https://evil.example/?c=WDJB-MJHT', expires_in: 65 } }
    const send = vi.spyOn(useHass().conn!, 'sendMessagePromise').mockImplementation(async () => result as never)
    app.mount(el); await flush()
    expect(el.querySelector('[data-testid="setup-code"]')?.textContent).toBe('WDJB-MJHT')
    const link = el.querySelector<HTMLAnchorElement>('[data-testid="setup-sign-in-link"]')!
    expect(link.href).toBe('https://microsoft.com/devicelogin')
    expect(link.textContent).toBe('microsoft.com/devicelogin')
    expect(link.rel).toBe('noopener noreferrer')
    expect(el.querySelector('[data-testid="setup-qr"] path')?.getAttribute('d')).toMatch(/^M4 4h7/)
    expect(el.querySelector('.detail')).toBeNull() // The same in words, for older pages.
    expect(el.textContent).toContain('This page updates by itself. The code runs out in 1:05.')
    vi.advanceTimersByTime(1000); await flush()
    expect(el.textContent).toContain('The code runs out in 1:04.')
    // Asks every 2 seconds while the code shows.
    const reads = () => send.mock.calls.filter(([m]) => m.type === 'runewatt/plugins/setup_status').length
    const before = reads()
    vi.advanceTimersByTime(2000); await flush()
    expect(reads()).toBe(before + 1)
    result = { ...result, sign_in: { ...result.sign_in!, expires_in: 0 } }
    vi.advanceTimersByTime(2000); await flush()
    expect(el.textContent).toContain('This code ran out. A new one is on its way.')
    result = { state: 'connected', runtime: 'running' }
    vi.advanceTimersByTime(2000); await flush()
    expect(el.querySelector('[data-testid="setup-sign-in"]')).toBeNull()
    expect(el.querySelector('[role="status"]')?.textContent).toBe('Connected')
    // Back to every 5 seconds.
    const settled = reads()
    vi.advanceTimersByTime(3000); await flush()
    expect(reads()).toBe(settled)
    vi.advanceTimersByTime(2000); await flush()
    expect(reads()).toBe(settled + 1)
  } finally { vi.useRealTimers() }
})

it.each([
  [{ url: 'http://microsoft.com/devicelogin', code: 'WDJB' }],
  [{ url: 'https://user:pw@microsoft.com/devicelogin', code: 'WDJB' }],
  [{ url: 'javascript:alert(1)', code: 'WDJB' }],
  [{ url: 'https://microsoft.com/devicelogin', code: '' }],
])('shows no sign-in step for an unsafe address or no code: %j', async (sign_in) => {
  const p: InstalledPlugin = { ...initialInstalled()[0]!, setup: {
    instructions: 'Sign in.', status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'onedrive.test_connection',
  } }
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(SetupPanel, { plugin: p }).use(createPinia())
  await useHass().connectDemo()
  vi.spyOn(useHass().conn!, 'sendMessagePromise').mockResolvedValue({ state: 'needs_pairing', runtime: 'running', detail: 'Sign in at the address.', sign_in } as never)
  app.mount(el); await flush()
  expect(el.querySelector('[data-testid="setup-sign-in"]')).toBeNull()
  expect(el.textContent).toContain('Sign in at the address.')
})

it('shows what to do at the device with time left', async () => {
  const p: InstalledPlugin = { ...initialInstalled()[0]!, setup: {
    instructions: 'Pair the bridge.', status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'hue_bridge.test_connection',
  } }
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(SetupPanel, { plugin: p }).use(createPinia())
  await useHass().connectDemo()
  vi.spyOn(useHass().conn!, 'sendMessagePromise').mockResolvedValue({ state: 'needs_pairing', runtime: 'running', detail: 'Press the link button on the bridge.',
    prompt: { text: 'Press the link button on the bridge.', expires_in: 30 } } as never)
  app.mount(el); await flush()
  const prompt = el.querySelector('[data-testid="setup-prompt"]')!
  expect(prompt.textContent).toContain('Press the link button on the bridge.')
  expect(prompt.textContent).toContain('0:30 left.')
  expect(el.querySelector('.detail')).toBeNull()
})

it('shows the setup steps and links under the instructions, filled from the saved settings', async () => {
  const p: InstalledPlugin = { ...initialInstalled()[0]!, config: { host: '192.168.1.10' }, config_secrets: { api_key: true },
    config_schema: { type: 'object', properties: { host: { type: 'string', title: 'Console address' }, api_key: { type: 'string', format: 'password' } } },
    setup: {
      instructions: 'Enter the console address and an API key.', status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'unifi_protect.test_connection',
      steps: ['Open UniFi Protect.', 'Create an API key.'], links: [{ title: 'Open UniFi Protect', url: 'https://{config.host}/protect/', qr: true }], help_fields: ['api_key'],
    } }
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(SetupPanel, { plugin: p }).use(createPinia())
  await useHass().connectDemo()
  const send = vi.spyOn(useHass().conn!, 'sendMessagePromise').mockResolvedValue({ state: 'needs_setup', runtime: 'running' } as never)
  app.mount(el); await flush()
  const guide = el.querySelector('[data-testid="plugin-setup"] > [data-testid="setup-guide"]')!
  expect(guide.previousElementSibling?.textContent).toBe('Enter the console address and an API key.')
  expect([...guide.querySelectorAll('li')].map(li => li.textContent?.trim())).toContain('Create an API key.')
  expect(guide.querySelector<HTMLAnchorElement>('a')?.href).toBe('https://192.168.1.10/protect/')
  expect(el.querySelector('[data-testid="cfg-api_key-how"]')).not.toBeNull()
  // A new address works before it's saved (the key is still to come), and a bad one disables it.
  const host = el.querySelector<HTMLInputElement>('[data-testid="cfg-host"]')!
  host.value = 'nvr.local:8443'; host.dispatchEvent(new Event('input')); await flush()
  expect(guide.querySelector<HTMLAnchorElement>('a')?.href).toBe('https://nvr.local:8443/protect/')
  host.value = 'nvr.local/evil'; host.dispatchEvent(new Event('input')); await flush()
  expect(guide.querySelector('a')).toBeNull()
  expect(guide.textContent).toContain('Enter the Console address setting to use this link.')
  // Showing links sends nothing to the server and fetches nothing.
  expect(send.mock.calls.every(([m]) => m.type === 'runewatt/plugins/setup_status')).toBe(true)
})

it('saves typed settings before testing them, even while the plugin waits for setup, and says plainly that it worked', async () => {
  const p = reactive<InstalledPlugin>({ ...initialInstalled()[0]!, id: 'runewatt.hue', plugin_id: 'runewatt.hue', config: {}, grants: [],
    config_schema: { type: 'object', properties: { host: { type: 'string' } } },
    setup: { instructions: 'Enter the address.', status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'hue_bridge.test_connection' },
  })
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp(SetupPanel, { plugin: p }).use(createPinia())
  await useHass().connectDemo()
  let status: SetupStatus = { state: 'needs_setup', runtime: 'stopped' }
  const order: string[] = []
  vi.spyOn(useHass().conn!, 'sendMessagePromise').mockImplementation(async (msg) => {
    if (msg.type === 'runewatt/plugins/setup_action') { order.push('test'); return { state: 'connected', runtime: 'running', detail: 'Bridge 2 found.' } as never }
    return status as never
  })
  const save = vi.spyOn(usePlugins(), 'setConfig').mockImplementation(async (_, config) => {
    order.push('save'); p.config = config; status = { state: 'unavailable', runtime: 'running' }; return true
  })
  app.mount(el); await flush()
  const button = () => el.querySelector<HTMLButtonElement>('[data-testid="setup-test"]')!
  expect(button().disabled).toBe(true)
  const host = el.querySelector<HTMLInputElement>('[data-testid="cfg-host"]')!
  host.value = 'bridge.local'; host.dispatchEvent(new Event('input')); await flush()
  expect(button().textContent).toBe('Save and test')
  expect(button().disabled).toBe(false)
  button().click(); await flush(); await flush()
  expect(save.mock.calls[0]![1]).toEqual({ host: 'bridge.local' })
  expect(order).toEqual(['save', 'test'])
  const verdict = el.querySelector('[data-testid="setup-test-result"]')!
  expect(verdict.getAttribute('role')).toBe('status')
  expect(verdict.textContent).toBe('Connection worksBridge 2 found.')
  expect(button().textContent).toBe('Test connection')
})
