import { afterEach, expect, it } from 'vitest'
import { createApp, h, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import CapabilitySheet from './CapabilitySheet.vue'
import type { InstalledPlugin } from '@/plugins/types'

let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })

const installed = (): InstalledPlugin => ({
  id: 'example.lamp', plugin_id: 'example.lamp', ref: 'example.lamp@1', name: 'Lamp', version: '1', publisher: 'Test',
  summary: 'Test lamp plugin', category: 'lighting', size_bytes: 10, updated: '2026-12-14', status: 'running', enabled: true,
  provenance: { verified: true, tier: 'verified', source_repo: 'example/lamp', digest: 'abc' },
  capabilities: [{ id: 'storage', capability: 'storage', justification: 'Keeps the pairing', optional: true }],
  grants: ['storage'],
  config_schema: { type: 'object', properties: { host: { type: 'string', title: 'Lamp address' } } },
  config: { host: 'lamp.local' },
} as unknown as InstalledPlugin)

type Changes = { grants: string[] | null; config: Record<string, unknown> | null }

function mount(plugin: InstalledPlugin) {
  const saved: Changes[] = []
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(CapabilitySheet, { plugin, mode: 'edit', onSave: (c: Changes) => saved.push(c) }) }).use(createPinia())
  app.mount(el)
  return saved
}

it('saves an installed plugin with one button: its settings and permissions together, only what changed', async () => {
  const saved = mount(installed())
  await nextTick()
  const primaries = [...document.querySelectorAll<HTMLButtonElement>('.btn-primary')]
  expect(primaries, 'one Save, no second save in the settings form').toHaveLength(1)
  const save = primaries[0]!
  const footer = (sel: string) => document.querySelector<HTMLButtonElement>(`footer ${sel}`)!
  const close = footer('.btn-ghost')
  expect(save.textContent?.trim()).toBe('Save')
  expect(save.disabled, 'nothing to save yet').toBe(true)
  expect(close.textContent?.trim()).toBe('Close')

  document.querySelector<HTMLInputElement>('[data-grant="storage"] input')!.click()
  await nextTick()
  const host = document.querySelector<HTMLInputElement>('.cfg input')!
  host.value = 'lamp.lan'
  host.dispatchEvent(new Event('input'))
  await nextTick()
  await nextTick()
  expect(footer('.btn-primary').disabled).toBe(false)
  expect(footer('.btn-ghost').textContent?.trim(), 'leaving now drops the change').toBe('Cancel')

  footer('.btn-primary').click()
  expect(saved).toEqual([{ grants: [], config: { host: 'lamp.lan' } }])
})

it('sends only the permissions when the settings are unchanged', async () => {
  const saved = mount(installed())
  await nextTick()
  document.querySelector<HTMLInputElement>('[data-grant="storage"] input')!.click()
  await nextTick()
  document.querySelector<HTMLButtonElement>('footer .btn-primary')!.click()
  expect(saved).toEqual([{ grants: [], config: null }])
})
