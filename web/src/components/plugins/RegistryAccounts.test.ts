import { afterEach, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import RegistryAccounts from './RegistryAccounts.vue'

const send = vi.fn()
vi.mock('@/stores/hass', () => ({ useHass: () => ({ conn: { sendMessagePromise: send } }) }))
vi.mock('@/components/Icon.vue', () => ({ default: { template: '<span />' } }))
let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = ''; send.mockReset() })
async function settle() { for (let i = 0; i < 6; i++) await nextTick() }

it('masks tokens, explicitly reveals them, and clears them after saving or removing credentials', async () => {
  send.mockResolvedValueOnce([]).mockResolvedValueOnce([{ registry: 'ghcr.io', username: 'alice' }]).mockResolvedValueOnce([])
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(RegistryAccounts)
  app.mount(el)
  await settle()
  expect(el.querySelector('form')).toBeNull()
  ;(el.querySelector('[data-testid="registry-add"]') as HTMLButtonElement).click()
  await settle()
  const inputs = el.querySelectorAll('input')
  inputs[1]!.value = 'alice'
  inputs[1]!.dispatchEvent(new Event('input'))
  const secret = inputs[2]!
  secret.value = 'private-token'
  secret.dispatchEvent(new Event('input'))
  await settle()
  expect(secret.type).toBe('password')
  ;(el.querySelector('[aria-label="Reveal token"]') as HTMLButtonElement).click()
  await settle()
  expect(secret.type).toBe('text')
  el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true }))
  await settle()
  expect(send).toHaveBeenCalledWith({ type: 'runewatt/plugins/registry_set_credentials', registry: 'ghcr.io', username: 'alice', token: 'private-token' })
  // Saved: the form closes, and opens again empty and masked.
  expect(el.querySelector('form')).toBeNull()
  expect(el.textContent).not.toContain('private-token')
  ;(el.querySelector('[data-testid="registry-add"]') as HTMLButtonElement).click()
  await settle()
  expect(el.querySelectorAll('input')[2]!.value).toBe('')
  expect(el.querySelectorAll('input')[2]!.type).toBe('password')
  ;(el.querySelector('li button') as HTMLButtonElement).click()
  await settle()
  expect(send).toHaveBeenLastCalledWith({ type: 'runewatt/plugins/registry_remove_credentials', registry: 'ghcr.io' })
  expect(el.querySelector('li')).toBeNull()
})
