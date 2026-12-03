import { afterEach, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import SecretValue from './SecretValue.vue'
import SettingField from './SettingField.vue'
import type { Setting } from '@/settings/model'

let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = ''; vi.restoreAllMocks(); vi.unstubAllGlobals() })

it('requires reveal, hides again, and resets when a credential changes or remounts', async () => {
  const props = reactive({ value: 'private-token', label: 'Access token' })
  const host = document.createElement('div')
  document.body.append(host)
  app = createApp(SecretValue, props)
  app.mount(host)
  expect(host.textContent).not.toContain(props.value)
  host.querySelector('button')!.click()
  await nextTick()
  expect(host.textContent).toContain(props.value)
  host.querySelector('button')!.click()
  await nextTick()
  expect(host.textContent).not.toContain(props.value)
  host.querySelector('button')!.click()
  await nextTick()
  props.value = 'replacement-token'
  await nextTick()
  expect(host.textContent).not.toContain(props.value)
  app.unmount()
  app = createApp(SecretValue, props)
  app.mount(host)
  expect(host.textContent).not.toContain(props.value)
})

it('masks readable MQTT passwords and defaults while copying the actual value', async () => {
  const setting: Setting = {
    key: 'mqtt_password', page: 'network', section: 'MQTT', label: 'Password', help: '', unit: null,
    kind: { type: 'text', min_len: 0, max_len: 128, format: null }, applies: 'restart',
    value: 'device-password', default: 'generated-password', saved: true,
  }
  const writeText = vi.fn().mockResolvedValue(undefined)
  vi.stubGlobal('navigator', Object.assign(Object.create(navigator), { clipboard: { writeText } }))
  const host = document.createElement('div')
  document.body.append(host)
  app = createApp(SettingField, { setting, pending: false }).use(createPinia())
  app.mount(host)
  const input = host.querySelector('input')!
  expect(input.type).toBe('password')
  expect(host.textContent).not.toContain(setting.default)
  expect(host.innerHTML).not.toContain('generated-password')
  host.querySelector<HTMLButtonElement>('.copy')!.click()
  await nextTick()
  expect(writeText).toHaveBeenCalledWith('device-password')
  expect(input.type).toBe('password')
  host.querySelector<HTMLButtonElement>('[aria-controls]')!.click()
  await nextTick()
  expect(input.type).toBe('text')
  expect(input.value).toBe('device-password')
})
