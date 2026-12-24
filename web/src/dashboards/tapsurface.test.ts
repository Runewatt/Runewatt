import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { HassEntities, HassEntity } from '@/ha/types'
// The surface reads entities from the store and calls services through it: a stand-in here.
const fakeHass = reactive({
  entities: {} as HassEntities,
  mode: 'normal',
  callService: vi.fn((..._args: unknown[]) => Promise.resolve()),
  pending: (_id: string) => false,
})
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))
vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
import { useUi } from '@/stores/ui'
import { useDashboards } from './store'
import TapSurface from './TapSurface.vue'
import type { Card } from './types'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity

describe('a tappable card, for screen readers', () => {
  let mounted: App | null = null
  afterEach(() => {
    mounted?.unmount()
    mounted = null
    document.body.innerHTML = ''
  })

  async function mount(card: Card, inside: () => ReturnType<typeof h>) {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const pinia = createPinia()
    setActivePinia(pinia)
    mounted = createApp({ render: () => h(TapSurface, { card }, { default: inside }) }).use(pinia)
    mounted.mount(el)
    await nextTick()
    return el
  }
  const describedBy = (el: HTMLElement, owner: Element) =>
    el.querySelector(`[id="${owner.getAttribute('aria-describedby')}"]`)?.textContent

  it('is a button named by what the card shows, with what a tap does as its description', async () => {
    fakeHass.entities = { 'sensor.outside': ent('sensor.outside', '3', { friendly_name: 'Outside' }) }
    const el = await mount({ id: 'g', type: 'gauge', entity: 'sensor.outside' }, () =>
      h('div', [h('span', 'Outside'), h('div', { role: 'meter', 'aria-label': 'Outside: 3 °C' })]),
    )
    const b = el.querySelector('[role="button"]')!
    // No label of its own: that would hide the value inside from a screen reader.
    expect(b.hasAttribute('aria-label')).toBe(false)
    expect(b.querySelector('[role="meter"]')!.getAttribute('aria-label')).toBe('Outside: 3 °C')
    expect(describedBy(el, b)).toBe('Show details')
    expect(b.hasAttribute('aria-pressed')).toBe(false)
    b.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    expect(useUi().drawerEntity).toBe('sensor.outside')
  })

  it('says whether a toggle is on, and what holding does', async () => {
    fakeHass.entities = { 'light.desk': ent('light.desk', 'on', { friendly_name: 'Desk' }) }
    const card: Card = { id: 'b', type: 'button', entity: 'light.desk', tap_action: { action: 'toggle' }, hold_action: { action: 'more-info' } }
    const el = await mount(card, () => h('span', 'Desk'))
    const b = el.querySelector('[role="button"]')!
    expect(b.getAttribute('aria-pressed')).toBe('true')
    expect(describedBy(el, b)).toBe('Turn on or off. Hold, or Shift+Enter: Show details')
    fakeHass.entities['light.desk'] = ent('light.desk', 'off', { friendly_name: 'Desk' })
    await nextTick()
    expect(b.getAttribute('aria-pressed')).toBe('false')
  })

  it('names the dashboard a tap opens', async () => {
    fakeHass.entities = {}
    const el = await mount({ id: 'n', type: 'button', title: 'Upstairs', tap_action: { action: 'navigate', dashboard: 'up' } }, () => h('span', 'Upstairs'))
    useDashboards().list = [{ dashboard_id: 'up', title: 'Upstairs rooms', icon: 'dashboard', generated: false, theme: null, cards: 1 }]
    await nextTick()
    expect(describedBy(el, el.querySelector('[role="button"]')!)).toBe('Open Upstairs rooms')
  })

  it("gives a card with its own controls a separate button, so they aren't inside one", async () => {
    fakeHass.entities = { 'camera.porch': ent('camera.porch', 'idle', { friendly_name: 'Porch' }) }
    const el = await mount({ id: 'i', type: 'image', entity: 'camera.porch' }, () =>
      h('div', [h('span', 'Porch'), h('button', { type: 'button', 'aria-label': 'Front door: locked' })]),
    )
    await nextTick()
    expect(el.querySelector('[role="button"]')).toBeNull()
    expect(el.querySelector('.tap')!.hasAttribute('tabindex')).toBe(false)
    const hit = el.querySelector<HTMLButtonElement>('button.hit')!
    expect(hit.getAttribute('aria-label')).toBe('Porch')
    expect(describedBy(el, hit)).toBe('Show details')
    hit.click()
    expect(useUi().drawerEntity).toBe('camera.porch')
  })

  it('shows a call on its way at once and ignores more taps until the server answers', async () => {
    fakeHass.entities = {}
    let answer!: () => void
    fakeHass.callService.mockImplementationOnce(() => new Promise<void>((r) => (answer = r)))
    const card: Card = {
      id: 'c',
      type: 'button',
      title: 'Gate',
      tap_action: { action: 'call', call: { label: 'Open', service: 'cover.open_cover', target: { entity_id: ['cover.gate'] } } },
    }
    const el = await mount(card, () => h('span', 'Gate'))
    const b = el.querySelector<HTMLElement>('[role="button"]')!
    const calls = fakeHass.callService.mock.calls.length
    b.click()
    await nextTick()
    expect(b.getAttribute('aria-busy')).toBe('true')
    expect(el.querySelector('.tap-busy')!.classList.contains('on')).toBe(true)
    b.click()
    b.click()
    expect(fakeHass.callService.mock.calls.length).toBe(calls + 1)
    answer()
    await new Promise((r) => setTimeout(r))
    await nextTick()
    expect(b.hasAttribute('aria-busy')).toBe(false)
    expect(el.querySelector('.tap-busy')!.classList.contains('on')).toBe(false)
  })
})
