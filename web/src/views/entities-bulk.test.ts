import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import EntitiesView from './EntitiesView.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}

let app: App | null = null
let hass: ReturnType<typeof useHass> | null = null
beforeEach(() => {
  window.confirm = () => true
})
afterEach(async () => {
  app?.unmount()
  app = null
  await hass?.disconnect()
  hass = null
  document.body.innerHTML = ''
})

async function mount() {
  const pinia = createPinia()
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/entities', component: EntitiesView }] })
  app = createApp({ template: '<RouterView />' }).use(pinia).use(router)
  hass = useHass(pinia)
  await hass.connectDemo()
  await until(() => hass!.registry.length > 0)
  await router.push('/entities')
  const el = document.createElement('div')
  document.body.appendChild(el)
  app.mount(el)
  await router.isReady()
  await nextTick()
  return { el, hass, ui: useUi(pinia) }
}

const row = (el: HTMLElement, id: string) => el.querySelector<HTMLElement>(`[role="option"][data-entity="${id}"]`)!
const click = (target: HTMLElement, init: MouseEventInit = {}) => target.dispatchEvent(new MouseEvent('click', { bubbles: true, ...init }))
const entry = (id: string) => hass!.registry.find((e) => e.entity_id === id)
const search = async (el: HTMLElement, q: string) => {
  const input = el.querySelector<HTMLInputElement>('input[type="search"]')!
  input.value = q
  input.dispatchEvent(new Event('input'))
  await nextTick()
}

describe('changing several entities at once', () => {
  it('selects with Select, hides, shows, moves to an area and disables, then turns them back on', async () => {
    const { el, ui } = await mount()
    await search(el, 'kitchen')
    await until(() => row(el, 'light.kitchen_pendants') !== null)
    el.querySelector<HTMLButtonElement>('[data-testid="bulk-select"]')!.click()
    await nextTick()
    expect(el.querySelector('[role="listbox"]')!.getAttribute('aria-multiselectable')).toBe('true')
    // While selecting, a click picks the row instead of opening it.
    click(row(el, 'light.kitchen_pendants'))
    click(row(el, 'light.kitchen_counter'))
    await nextTick()
    expect(ui.drawerEntity).toBeNull()
    expect(row(el, 'light.kitchen_pendants').getAttribute('aria-selected')).toBe('true')
    expect(el.querySelector('[data-testid="bulk-bar"]')!.textContent).toContain('2 selected')

    el.querySelector<HTMLButtonElement>('[data-bulk="hide"]')!.click()
    await until(() => entry('light.kitchen_pendants')?.hidden_by === 'user' && entry('light.kitchen_counter')?.hidden_by === 'user')
    await until(() => row(el, 'light.kitchen_counter').textContent!.includes('Hidden'))
    el.querySelector<HTMLButtonElement>('[data-bulk="show"]')!.click()
    await until(() => entry('light.kitchen_pendants')?.hidden_by === null && entry('light.kitchen_counter')?.hidden_by === null)

    const area = el.querySelector<HTMLSelectElement>('[data-bulk="area"]')!
    area.value = 'office'
    area.dispatchEvent(new Event('change'))
    await until(() => entry('light.kitchen_pendants')?.area_id === 'office' && entry('light.kitchen_counter')?.area_id === 'office')

    el.querySelector<HTMLButtonElement>('[data-bulk="disable"]')!.click()
    await until(() => entry('light.kitchen_pendants')?.disabled_by === 'user' && entry('light.kitchen_counter')?.disabled_by === 'user')
    await until(() => el.querySelector('[data-testid="bulk-bar"]')!.textContent!.includes('0 selected'))
    // Disabled ones are picked from their own list to turn back on.
    await until(() => el.querySelector('[data-pick="light.kitchen_pendants"]') !== null)
    for (const id of ['light.kitchen_pendants', 'light.kitchen_counter']) el.querySelector<HTMLInputElement>(`[data-pick="${id}"]`)!.dispatchEvent(new Event('change'))
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-bulk="enable"]')!.click()
    await until(() => entry('light.kitchen_pendants')?.disabled_by === null && entry('light.kitchen_counter')?.disabled_by === null)

    el.querySelector<HTMLButtonElement>('[data-testid="bulk-done"]')!.click()
    await nextTick()
    expect(el.querySelector('[data-testid="bulk-bar"]')).toBeNull()
  })

  it('selects a range with shift-click, all shown with Select all, and toggles with the keyboard', async () => {
    const { el, ui } = await mount()
    await search(el, 'light')
    await until(() => el.querySelectorAll('[role="option"]').length > 4)
    const options = [...el.querySelectorAll<HTMLElement>('[role="option"]')]
    // Ctrl-click starts selecting without the Select button; shift-click takes the rows between.
    click(options[0]!, { ctrlKey: true })
    await nextTick()
    click(options[3]!, { shiftKey: true })
    await nextTick()
    expect(ui.drawerEntity).toBeNull()
    expect(options.slice(0, 4).every((o) => o.getAttribute('aria-selected') === 'true')).toBe(true)
    expect(options[4]!.getAttribute('aria-selected')).toBe('false')
    expect(el.querySelector('[data-testid="bulk-bar"]')!.textContent).toContain('4 selected')

    // Space on the focused row toggles it.
    const list = el.querySelector<HTMLElement>('[role="listbox"]')!
    click(options[1]!, { ctrlKey: true })
    await nextTick()
    expect(options[1]!.getAttribute('aria-selected')).toBe('false')
    list.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true }))
    await nextTick()
    expect(options[1]!.getAttribute('aria-selected')).toBe('true')

    el.querySelector<HTMLButtonElement>('[data-testid="bulk-all"]')!.click()
    await nextTick()
    expect(el.querySelector('[data-testid="bulk-bar"]')!.textContent).toContain(`${options.length} selected`)
    // Nothing here was left behind by a plugin, so there's nothing to remove.
    expect(el.querySelector('[data-bulk="remove"]')).toBeNull()
    list.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await nextTick()
    expect(el.querySelector('[data-testid="bulk-bar"]')).toBeNull()
    // Not selecting: a click opens the entity again.
    click(options[2]!)
    expect(ui.drawerEntity).toBe(options[2]!.dataset.entity)
  })

  it('selects with a long-press on a touch screen', async () => {
    const { el, ui } = await mount()
    await until(() => row(el, 'light.porch') !== null)
    const r = row(el, 'light.porch')
    const down = new MouseEvent('pointerdown', { bubbles: true }) as MouseEvent & { pointerType: string }
    Object.defineProperty(down, 'pointerType', { value: 'touch' })
    r.dispatchEvent(down)
    await wait(600)
    // The click that ends the press doesn't open it.
    click(r)
    await nextTick()
    expect(ui.drawerEntity).toBeNull()
    expect(r.getAttribute('aria-selected')).toBe('true')
    expect(el.querySelector('[data-testid="bulk-bar"]')!.textContent).toContain('1 selected')
  })
})
