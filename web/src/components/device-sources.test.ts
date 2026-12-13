import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import EntitiesView from '@/views/EntitiesView.vue'
import { useHass } from '@/stores/hass'

let app: App | null = null
let hass: ReturnType<typeof useHass> | null = null
afterEach(async () => {
  app?.unmount(); app = null
  await hass?.disconnect(); hass = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

/** The demo's TV, which its own plugin and the remote hub both found. */
async function mount(device = 'living_room_tv') {
  const pinia = createPinia()
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/entities', component: EntitiesView }] })
  app = createApp({ template: '<RouterView />' }).use(pinia).use(router)
  hass = useHass(pinia)
  await hass.connectDemo()
  await vi.waitFor(() => expect(hass!.devices.length).toBeGreaterThan(0))
  await router.push(`/entities?device=${device}`)
  const el = document.createElement('div'); document.body.appendChild(el); app.mount(el)
  await router.isReady(); await nextTick()
  return { el, hass }
}
const rows = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>('[data-testid="device-sources"] li')]
const button = (row: HTMLElement | undefined, label: string) => [...row!.querySelectorAll('button')].find((b) => b.textContent === label)
const entry = (id: string) => hass!.registry.find((e) => e.entity_id === id)!

describe('a device several plugins found', () => {
  it('says which plugins it comes from and which of their entities show', async () => {
    const { el } = await mount()
    const section = el.querySelector('[data-testid="device-sources"]')!
    expect(section.querySelector('h2')?.textContent).toContain('Comes from')
    expect(rows(el).map((r) => r.dataset.platform)).toEqual(['samsung_tv', 'sofabaton'])
    expect(rows(el)[0]!.textContent).toContain('1 entity · shown')
    expect(rows(el)[1]!.textContent).toContain('1 entity · hidden')
    // The shown one can't be picked again; the hidden one can.
    expect(button(rows(el)[0], 'Show only this one')).toBeUndefined()
    expect(button(rows(el)[1], 'Show only this one')).toBeDefined()
    // Both entities are still listed on the device: hidden isn't removed.
    expect(el.querySelectorAll('[role="option"]')).toHaveLength(2)
  })

  it('shows all plugins again, or only another one', async () => {
    const { el } = await mount()
    const all = [...el.querySelectorAll<HTMLButtonElement>('[data-testid="device-sources"] > button')].find((b) => b.textContent === "Show all plugins' entities")!
    all.click()
    await vi.waitFor(() => expect(entry('remote.living_room_tv').hidden_by).toBeNull())
    await vi.waitFor(() => expect(rows(el)[0]!.textContent).not.toContain('shown'))
    button(rows(el)[1], 'Show only this one')!.click()
    await vi.waitFor(() => expect(entry('media_player.living_room_tv').hidden_by).toBe('source'))
    expect(entry('remote.living_room_tv').hidden_by).toBeNull()
    await vi.waitFor(() => expect(rows(el)[1]!.textContent).toContain('shown'))
  })

  it('separates a plugin’s part after asking, and then has nothing to choose', async () => {
    const { el } = await mount()
    const ask = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true)
    button(rows(el)[1], 'Separate')!.click()
    expect(ask).toHaveBeenCalledWith(expect.stringContaining('Sofabaton'))
    await nextTick()
    expect(entry('remote.living_room_tv').device_id).toBe('living_room_tv')
    button(rows(el)[1], 'Separate')!.click()
    await vi.waitFor(() => expect(entry('remote.living_room_tv').device_id).toBe('living_room_remote'))
    expect(entry('remote.living_room_tv').hidden_by).toBeNull()
    await vi.waitFor(() => expect(el.querySelector('[data-testid="device-sources"]')).toBeNull())
    expect(hass!.devices.find((d) => d.id === 'living_room_tv')?.kept_apart).toEqual(['sofabaton'])
    // The remote's old id names its own device again, not the TV.
    expect(hass!.devices.find((d) => d.id === 'living_room_tv')?.former_ids).toEqual([])
  })

  it('says nothing about a device one plugin provides', async () => {
    const { el, hass } = await mount('living_room_tv')
    hass.devices = [{ id: 'living_room_tv', name: 'TV', identifiers: [['samsung_tv', 'x']] }]
    hass.registry = hass.registry.filter((e) => e.platform !== 'sofabaton')
    await nextTick()
    expect(el.querySelector('[data-testid="device-sources"]')).toBeNull()
  })
})
