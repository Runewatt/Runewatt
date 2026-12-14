import { afterEach, expect, it } from 'vitest'
import { createApp, h, nextTick, ref, type App } from 'vue'
import { createPinia } from 'pinia'
import PermissionChoices from './PermissionChoices.vue'
import CapabilitySheet from './CapabilitySheet.vue'
import type { CapabilityRequest, ConsentDiff, InstalledPlugin, RegistryPlugin } from '@/plugins/types'

let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })

it('lets discovered and manual access be declined independently and describes required access without a false choice', async () => {
  const requests: CapabilityRequest[] = ['{discovered}', '{config.hosts}', '192.168.1.0/24'].map((scope, i) => ({
    id: 'lan:http', capability: `lan:http:${scope}`, scope: [scope], justification: `Reason ${i}`, optional: i !== 2,
  }))
  const granted = ref(new Set(requests.map(c => c.capability!)))
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(PermissionChoices, { requests, granted: granted.value, onToggle: (key, optional) => {
    if (!optional) return
    const next = new Set(granted.value)
    if (next.has(key)) next.delete(key); else next.add(key)
    granted.value = next
  } }) })
  app.mount(el)
  expect(el.querySelectorAll('fieldset')).toHaveLength(1)
  const boxes = [...el.querySelectorAll<HTMLInputElement>('input[type=checkbox]')]
  expect(boxes).toHaveLength(2)
  boxes[0]!.click()
  await nextTick()
  expect([...granted.value]).toEqual(['lan:http:{config.hosts}', 'lan:http:192.168.1.0/24'])
  expect(boxes[1]!.checked).toBe(true)
  boxes[1]!.click()
  await nextTick()
  expect([...granted.value]).toEqual(['lan:http:192.168.1.0/24'])
  const required = el.querySelector('[data-grant="lan:http:192.168.1.0/24"]')!
  expect(required.querySelector('input')).toBeNull()
  expect(required.textContent).toContain('Required')
  expect([...el.querySelectorAll('code')].map(c => c.textContent)).toEqual(requests.map(c => c.capability))
  expect(el.textContent).toContain('Reason 0')
  expect(el.textContent).toContain('discovery is not proof')
})

it('submits exact selected grants and retains acknowledgment for selected high-risk access', async () => {
  const plugin: RegistryPlugin = {
    id: 'example.lights', ref: 'example.lights@1', name: 'Lights', version: '1', publisher: 'Test',
    summary: 'Test lighting plugin', category: 'lights', size_bytes: 10, updated: '2026-12-11',
    provenance: { verified: true, tier: 'verified', source_repo: 'example/lights', digest: 'abc' },
    capabilities: [
      { id: 'lan:http', capability: 'lan:http:{discovered}', scope: ['{discovered}'], justification: 'Found lights', optional: true, risk: 'high' },
      { id: 'lan:http', capability: 'lan:http:{config.hosts}', scope: ['{config.hosts}'], justification: 'Manual lights', optional: true, risk: 'review' },
    ],
  }
  let submitted: string[] | undefined
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(CapabilitySheet, { plugin, mode: 'install', onConfirm: grants => { submitted = grants } }) }).use(createPinia())
  app.mount(el)
  await nextTick()
  const confirm = document.querySelector<HTMLButtonElement>('footer .btn-primary')!
  expect(confirm.disabled).toBe(true)
  expect(document.querySelector('.sheet-footer .ack')).not.toBeNull()
  document.querySelector<HTMLInputElement>('.ack input')!.click()
  await nextTick()
  expect(confirm.disabled).toBe(false)
  document.querySelector<HTMLInputElement>('[data-grant="lan:http:{discovered}"] input')!.click()
  await nextTick()
  expect(document.querySelector('.ack')).toBeNull()
  confirm.click()
  expect(submitted).toEqual(['lan:http:{config.hosts}'])
})

it('keeps unusual connections visible and opens the exact resource details on request', async () => {
  const plugin = lockPlugin()
  plugin.capabilities = [{ id: 'storage', capability: 'storage', justification: 'Keeps pairing information' }]
  plugin.consent = {
    ...plugin.consent!, network_allow: ['api.example.com'], allow_insecure_http: true, memory_mb: 128,
    config_fields: [{ name: 'token', title: 'API token', required: true, type: 'string' }],
  }
  let submitted: string[] | undefined
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(CapabilitySheet, { plugin, mode: 'install', onConfirm: grants => { submitted = grants } }) }).use(createPinia())
  app.mount(el)
  await nextTick()
  const details = document.querySelector<HTMLDetailsElement>('.package-details')!
  const setup = document.querySelector<HTMLDetailsElement>('.setup-details')!
  expect(details.open).toBe(false)
  expect(setup.open).toBe(false)
  expect(setup.textContent).toContain('API token')
  expect(setup.textContent).toContain('(required)')
  expect(details.textContent).toContain('128 MB memory')
  expect(document.querySelector('.connections')?.textContent).toContain('api.example.com')
  expect(document.querySelector('.exception')?.textContent).toContain('unencrypted')
  expect(document.querySelector('.connections')?.closest('details')).toBeNull()
  expect(document.querySelector('.resource-notice')?.closest('details')).toBeNull()
  document.querySelector<HTMLButtonElement>('.resource-notice button')!.click()
  expect(details.open).toBe(true)
  expect(document.activeElement).toBe(details.querySelector('.resource-limits'))
  const confirm = document.querySelector<HTMLButtonElement>('footer .btn-primary')!
  expect(confirm.textContent?.trim()).toBe('Install')
  expect(confirm.disabled).toBe(true)
  document.querySelector<HTMLInputElement>('.ack input')!.click()
  await nextTick()
  confirm.click()
  expect(submitted).toEqual(['storage'])
})

const lockPlugin = (): RegistryPlugin => ({
  id: 'example.doors', ref: 'example.doors@1', name: 'Doors', version: '1', publisher: 'Test',
  summary: 'Test door plugin', category: 'security', size_bytes: 10, updated: '2026-12-11',
  provenance: { verified: true, tier: 'verified', source_repo: 'example/doors', digest: 'abc' },
  capabilities: [],
  consent: {
    domains: ['example_doors'], entity_domains: [{ domain: 'lock', sensitive: true }, { domain: 'cover', sensitive: true }],
    network_allow: [], allow_insecure_http: false, memory_mb: 64, storage_kb: 1024,
  },
})

it('allows trusted lock and cover declarations without an extra acknowledgment', async () => {
  const plugin = lockPlugin()
  let submitted: string[] | undefined
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(CapabilitySheet, { plugin, mode: 'install', onConfirm: grants => { submitted = grants } }) }).use(createPinia())
  app.mount(el)
  await nextTick()
  expect(document.querySelector('.ack')).toBeNull()
  expect([...document.querySelectorAll('.scope .pill')].map(p => p.textContent?.trim())).toEqual(['lock', 'cover'])
  expect(document.querySelector('.scope .pill-danger')).toBeNull()
  const confirm = document.querySelector<HTMLButtonElement>('footer .btn-primary')!
  expect(confirm.disabled).toBe(false)
  confirm.click()
  expect(submitted).toEqual([])
})

it.each(['high-risk grant', 'untrusted package', 'insecure HTTP', 'upgrade'] as const)(
  'still requires acknowledgment for %s when declaring lock and cover entities', async reason => {
    const plugin = lockPlugin()
    let diff: ConsentDiff | undefined
    if (reason === 'high-risk grant') plugin.capabilities = [{
      id: 'services:call', capability: 'services:call:lock.unlock', scope: ['lock.unlock'],
      justification: 'Unlock an existing lock', risk: 'high',
    }]
    if (reason === 'untrusted package') plugin.provenance = { verified: false, tier: 'sideloaded', digest: 'abc' }
    if (reason === 'insecure HTTP') {
      plugin.consent!.allow_insecure_http = true
      plugin.consent!.network_allow = ['example.com']
    }
    if (reason === 'upgrade') diff = {
      new_capabilities: [], removed_capabilities: [], network_allow_added: [], insecure_http_enabled: false,
      domains_added: [], entity_domains_added: ['lock'], sensitive_entity_domains_added: ['lock'],
      summary: ['Adds lock entities'], max_risk: 'high',
    }
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ render: () => h(CapabilitySheet, { plugin, mode: 'install', diff }) }).use(createPinia())
    app.mount(el)
    await nextTick()
    const confirm = document.querySelector<HTMLButtonElement>('footer .btn-primary')!
    expect(confirm.disabled).toBe(true)
    expect(document.querySelector('.ack')?.textContent).not.toContain('will create')
    if (reason === 'high-risk grant') expect(document.querySelector('.ack')?.textContent).toContain('control devices')
    if (reason === 'upgrade') expect(document.querySelector('.ack')?.textContent).toContain('what this update adds')
    document.querySelector<HTMLInputElement>('.ack input')!.click()
    await nextTick()
    expect(confirm.disabled).toBe(false)
  },
)

it('says what a plugin without a setup step waits for, as its own start reported it', async () => {
  const plugin: InstalledPlugin = {
    id: 'runewatt.ecobee', ref: 'runewatt.ecobee@1', name: 'ecobee', version: '1', publisher: 'Test',
    summary: 'Thermostats', category: 'climate', size_bytes: 10, updated: '2026-12-13',
    provenance: { verified: true, tier: 'verified', source_repo: 'example/ecobee', digest: 'abc' }, capabilities: [],
    plugin_id: 'runewatt.ecobee', status: 'retrying', needs_setup: true, grants: [], entities: 0,
    resources: { cpu_pct: 0, mem_bytes: 0, mem_limit_bytes: 0, restarts: 0 },
    last_error: 'init failed: invalid: not set up yet: enter your ecobee account\'s email and password',
  }
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(CapabilitySheet, { plugin, mode: 'edit' }) }).use(createPinia())
  app.mount(el)
  await nextTick()
  expect(document.querySelector('#cap-title')?.textContent).toBe('Set up ecobee')
  expect(document.querySelector('[data-testid="setup-waiting"]')?.textContent).toBe('Needs setup. Enter your ecobee account\'s email and password.')
  app.unmount()
  app = createApp({ render: () => h(CapabilitySheet, { plugin: { ...plugin, needs_setup: false, status: 'running', last_error: undefined }, mode: 'edit' }) }).use(createPinia())
  app.mount(el)
  await nextTick()
  expect(document.querySelector('[data-testid="setup-waiting"]')).toBeNull()
})
