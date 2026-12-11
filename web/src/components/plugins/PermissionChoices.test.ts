import { afterEach, expect, it } from 'vitest'
import { createApp, h, nextTick, ref, type App } from 'vue'
import { createPinia } from 'pinia'
import PermissionChoices from './PermissionChoices.vue'
import CapabilitySheet from './CapabilitySheet.vue'
import type { CapabilityRequest, RegistryPlugin } from '@/plugins/types'

let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })

it('lets discovered and manual access be declined independently and keeps required choices locked', async () => {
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
  expect(boxes).toHaveLength(3)
  boxes[0]!.click()
  await nextTick()
  expect([...granted.value]).toEqual(['lan:http:{config.hosts}', 'lan:http:192.168.1.0/24'])
  expect(boxes[1]!.checked).toBe(true)
  boxes[1]!.click()
  await nextTick()
  expect([...granted.value]).toEqual(['lan:http:192.168.1.0/24'])
  expect(boxes[2]!.disabled).toBe(true)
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
  document.querySelector<HTMLInputElement>('.ack input')!.click()
  await nextTick()
  expect(confirm.disabled).toBe(false)
  document.querySelector<HTMLInputElement>('[data-grant="lan:http:{discovered}"] input')!.click()
  await nextTick()
  expect(document.querySelector('.ack')).toBeNull()
  confirm.click()
  expect(submitted).toEqual(['lan:http:{config.hosts}'])
})
