import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App as VueApp } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import App from './App.vue'
import { useHass } from './stores/hass'
import { useAccounts } from './stores/accounts'
import { useServerSettings } from './stores/settings'

// Keep the real application gate and account form; these tests do not need dashboard widgets.
vi.mock('@/components/NavRail.vue', () => ({ default: { template: '<nav />' } }))
vi.mock('@/components/PhoneNav.vue', () => ({ default: { template: '<nav />' } }))
vi.mock('@/components/LocationNudge.vue', () => ({ default: { template: '<div />' } }))
vi.mock('@/components/NewsTray.vue', () => ({ default: { template: '<div />' } }))

let app: VueApp | null = null
let hass: ReturnType<typeof useHass> | null = null
afterEach(async () => {
  app?.unmount()
  await hass?.disconnect()
  app = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

async function until(cond: () => boolean) {
  for (let i = 0; i < 150; i++) {
    if (cond()) return
    await new Promise((r) => setTimeout(r, 20))
  }
  throw new Error(`timed out: ${document.body.textContent}`)
}

async function mount(complete = false) {
  const pinia = createPinia()
  const router = createRouter({ history: createMemoryHistory(), routes: [
    { path: '/:path(.*)*', component: { template: '<div data-testid="home">Your home</div>' } },
  ] })
  await router.push('/')
  app = createApp(App).use(pinia).use(router)
  hass = useHass(pinia)
  await hass.connectDemo()
  useServerSettings(pinia).supported = false
  const owner = { id: 'owner', name: 'Owner', is_owner: true, is_active: true, system_generated: false, group_ids: ['system-admin'], username: complete ? 'nick' : null as string | null }
  const conn = hass.conn!
  const original = conn.sendMessagePromise.bind(conn)
  const sent: Record<string, unknown>[] = []
  vi.spyOn(conn, 'sendMessagePromise').mockImplementation(async (m) => {
    sent.push(m)
    switch (m.type) {
      case 'auth/current_user': return { ...owner, is_admin: true, runewatt_setup_required: !owner.username, credentials: owner.username ? [{ auth_provider_type: 'homeassistant' }] : [] } as never
      case 'config/auth/list': return [{ ...owner }] as never
      case 'config/auth_provider/homeassistant/create': owner.username = m.username as string; return null as never
      default: return original(m)
    }
  })
  hass.mode = 'live'
  vi.spyOn(hass, 'resume').mockResolvedValue(true)
  const el = document.createElement('div')
  document.body.appendChild(el)
  app.mount(el)
  await until(() => !!el.querySelector('[data-testid="account-setup"], [data-testid="home"]'))
  return { el, router, sent, pinia }
}

function fill(el: HTMLElement, name: string, value: string) {
  const input = el.querySelector<HTMLInputElement>(`input[name="${name}"]`)!
  input.value = value
  input.dispatchEvent(new Event('input'))
}

describe('unfinished owner setup', () => {
  it('returns a resumed owner to setup on every route and opens the home only after saving', async () => {
    const { el, router, sent, pinia } = await mount()
    expect(el.querySelector('[data-testid="home"]')).toBeNull()
    await router.push('/plugins')
    expect(el.querySelector('[data-testid="account-setup"]')).not.toBeNull()
    fill(el, 'username', 'nick')
    fill(el, 'password', 'a long password')
    fill(el, 'confirm-password', 'different password')
    el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true }))
    await nextTick()
    expect(el.querySelector('[role="alert"]')).not.toBeNull()
    expect(sent.some((m) => m.type === 'config/auth_provider/homeassistant/create')).toBe(false)
    fill(el, 'confirm-password', 'a long password')
    el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true }))
    await until(() => !!el.querySelector('[data-testid="home"]'))
    expect(sent).toContainEqual(expect.objectContaining({ type: 'config/auth_provider/homeassistant/create', user_id: 'owner', username: 'nick', password: 'a long password' }))
    // Refresh/reconnect reads the saved credential instead of showing setup again.
    await useAccounts(pinia).refresh()
    expect(useAccounts(pinia).needsSetup).toBe(false)
    expect(el.querySelector('[data-testid="account-setup"]')).toBeNull()
  })

  it('resets the content scroll position when changing pages', async () => {
    const { el, router } = await mount(true)
    const main = el.querySelector<HTMLElement>('#main')!
    main.scrollTop = 400
    await router.push('/entities')
    await nextTick()
    expect(main.scrollTop).toBe(0)
  })

  it('opens normally for an owner whose account is already complete', async () => {
    const { el } = await mount(true)
    expect(el.querySelector('[data-testid="home"]')).not.toBeNull()
    expect(el.querySelector('[data-testid="account-setup"]')).toBeNull()
  })
})
