import { afterEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import EntitiesView from './EntitiesView.vue'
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
let hass: ReturnType<typeof useHass> | null = null
afterEach(async () => {
  app?.unmount()
  app = null
  await hass?.disconnect()
  hass = null
  document.body.innerHTML = ''
})

async function mount(path: string) {
  const pinia = createPinia()
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/entities', component: EntitiesView }] })
  app = createApp({ template: '<RouterView />' }).use(pinia).use(router)
  hass = useHass(pinia)
  await hass.connectDemo()
  await router.push(path)
  const el = document.createElement('div')
  document.body.appendChild(el)
  app.mount(el)
  await router.isReady()
  await nextTick()
  return { el, hass }
}

function fill(el: HTMLElement, sel: string, value: string, event = 'input') {
  const input = el.querySelector<HTMLInputElement | HTMLSelectElement>(sel)!
  input.value = value
  input.dispatchEvent(new Event(event))
}

describe('device settings', () => {
  it('renames a device and moves it to another area, taking the entities without an area of their own', async () => {
    const { el, hass } = await mount('/entities?device=living_room_tv')
    // The remote follows its device; the TV keeps its own area.
    await hass.edit({ type: 'config/entity_registry/update', entity_id: 'remote.living_room_tv', area_id: null })
    await until(() => hass.registry.find((e) => e.entity_id === 'remote.living_room_tv')?.area_id === null)
    await until(() => el.querySelector('[data-testid="device-settings"]') !== null)
    expect(el.querySelector<HTMLSelectElement>('[data-testid="device-area"]')!.value).toBe('living_room')
    expect(el.querySelector('[data-testid="device-area-hint"]')!.textContent).toContain('Its 1 entity without an area of its own')
    expect(el.querySelector('[data-testid="device-area-hint"]')!.textContent).toContain('1 entity with its own area keeps it.')
    expect(el.querySelector<HTMLButtonElement>('[data-testid="device-save"]')!.disabled).toBe(true)

    fill(el, '[data-testid="device-name"]', 'Big TV')
    fill(el, '[data-testid="device-area"]', 'kitchen', 'change')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="device-save"]')!.click()
    await until(() => hass.devices.find((d) => d.id === 'living_room_tv')?.name_by_user === 'Big TV')
    expect(hass.devices.find((d) => d.id === 'living_room_tv')?.area_id).toBe('kitchen')
    await until(() => hass.areaName('remote.living_room_tv') === 'Kitchen')
    expect(hass.areaName('media_player.living_room_tv')).toBe('Living room')
    await until(() => el.textContent!.includes('Big TV'))

    // An empty name gives the device back the name its plugin gave it.
    fill(el, '[data-testid="device-name"]', '')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="device-save"]')!.click()
    await until(() => hass.devices.find((d) => d.id === 'living_room_tv')?.name_by_user === null)
  })

  it('refuses an area that does not exist', async () => {
    const { hass } = await mount('/entities?device=living_room_tv')
    await expect(hass.edit({ type: 'config/device_registry/update', device_id: 'living_room_tv', area_id: 'attic' })).rejects.toThrow()
  })
})
