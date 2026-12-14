import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import AutomationsView from './AutomationsView.vue'
import { useHass } from '@/stores/hass'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

async function mount() {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', component: { render: () => null } },
      { path: '/automations', component: AutomationsView },
      { path: '/automations/:id', component: { render: () => null } },
    ],
  })
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ template: '<RouterView />' })
  app.use(createPinia())
  app.use(router)
  const hass = useHass()
  await hass.connectDemo()
  await router.push('/automations')
  app.mount(el)
  await router.isReady()
  return { el, hass }
}

/** Holds every message of `type` until `answer()`, counting them; the rest go through. */
function hold(type: string) {
  const conn = useHass().conn!
  const passOn = conn.sendMessagePromise.bind(conn) as (msg: Record<string, unknown>) => Promise<unknown>
  const held = { count: 0, answer: () => {} }
  vi.spyOn(conn, 'sendMessagePromise').mockImplementation(((msg: Record<string, unknown>) => {
    if (msg.type !== type) return passOn(msg)
    held.count++
    return new Promise<unknown>((resolve) => (held.answer = () => resolve(passOn(msg))))
  }) as typeof conn.sendMessagePromise)
  return held
}

describe('automations answer at once', () => {
  it('shows approving a proposed draft working, ignores more presses, and closes when done', async () => {
    const { el } = await mount()
    await until(() => el.querySelector('.queue .proposal') !== null)
    el.querySelector<HTMLButtonElement>('.queue .proposal button')!.click()
    const approve = () => document.querySelector<HTMLButtonElement>('.review .foot .btn-primary')
    await until(() => !!approve() && !approve()!.disabled)
    const held = hold('runewatt/automations/enable')
    const button = approve()!
    button.click()
    await nextTick()
    expect(button.getAttribute('aria-busy')).toBe('true')
    expect(button.classList.contains('is-busy')).toBe(true)
    // Rejecting meanwhile isn't offered.
    const reject = [...document.querySelectorAll<HTMLButtonElement>('.review .foot .btn')].find((b) => b !== button && !b.classList.contains('btn-ghost'))!
    expect(reject.disabled).toBe(true)
    button.click()
    button.click()
    await wait(20)
    expect(held.count).toBe(1)
    held.answer()
    await until(() => el.querySelector('.queue .proposal') === null)
  })

  it('flips a switch the moment it is pressed and shows it waiting', async () => {
    const { el } = await mount()
    await until(() => el.querySelector('.list .switch:not([disabled])') !== null)
    const sw = el.querySelector<HTMLButtonElement>('.list .switch:not([disabled])')!
    const was = sw.getAttribute('aria-checked')
    const held = hold('runewatt/automations/enable')
    sw.click()
    await nextTick()
    expect(sw.getAttribute('aria-checked')).not.toBe(was)
    expect(sw.getAttribute('aria-busy')).toBe('true')
    expect(sw.querySelector('.busy-spinner.on')).not.toBeNull()
    sw.click()
    expect(held.count).toBe(1)
    held.answer()
    await until(() => sw.getAttribute('aria-busy') === null)
    expect(sw.getAttribute('aria-checked')).not.toBe(was)
  })
// The demo connection is slow to set up when the whole suite runs at once.
}, 20_000)
