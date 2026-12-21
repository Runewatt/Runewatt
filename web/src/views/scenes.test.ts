import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'
import ScenesView from './ScenesView.vue'
import SceneEditorView from './SceneEditorView.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'

vi.mock('@/ha/mockData', async (original) => {
  const data = await original<typeof import('@/ha/mockData')>()
  return { ...data, DEMO_SEEDS: [...data.DEMO_SEEDS, ...Array.from({ length: 30 }, (_, i) => ({
    entity_id: `scene.device_${i}`, state: 'unknown', attributes: { friendly_name: `Device scene ${i}` },
  }))] }
})

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}

let app: App | null = null
beforeEach(() => {
  window.confirm = () => true
})
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

async function mount(path: string): Promise<{ el: HTMLElement; hass: ReturnType<typeof useHass>; router: Router }> {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', component: { render: () => null } },
      { path: '/scenes', component: ScenesView },
      { path: '/scenes/:id', component: SceneEditorView },
    ],
  })
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ template: '<RouterView />' })
  app.use(createPinia())
  app.use(router)
  const hass = useHass()
  await hass.connectDemo()
  await router.push(path)
  app.mount(el)
  await router.isReady()
  return { el, hass, router }
}

function fill(el: HTMLElement, sel: string, value: string, event = 'input') {
  const input = el.querySelector<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>(sel)!
  input.value = value
  input.dispatchEvent(new Event(event))
}

describe('scenes page', () => {
  it('lists every device scene, filters them and opens exact details without offering an editor', async () => {
    const { el, hass, router } = await mount('/scenes')
    await until(() => el.querySelector('[data-scene="morning"]') !== null)
    expect(el.querySelectorAll('[data-scene^="scene.device_"]')).toHaveLength(30)
    const call = vi.spyOn(hass, 'callService').mockResolvedValue(null)
    const row = el.querySelector<HTMLElement>('[data-scene="scene.device_29"]')!
    row.querySelector<HTMLButtonElement>('button')!.click(); await nextTick()
    expect(call).toHaveBeenCalledWith('scene', 'turn_on', {}, { entity_id: 'scene.device_29' })
    row.querySelector<HTMLButtonElement>('button.main')!.click(); await nextTick()
    expect(useUi().drawerEntity).toBe('scene.device_29'); expect(router.currentRoute.value.path).toBe('/scenes')
    fill(el, 'input[type=search]', 'scene.device_29'); await nextTick()
    expect(el.querySelectorAll('[data-scene^="scene.device_"]')).toHaveLength(1)
    call.mockRestore()
  })

  it('activates a scene from the list', async () => {
    const { el, hass } = await mount('/scenes')
    await until(() => el.querySelector('[data-scene="morning"]') !== null)
    expect(hass.entities['switch.coffee_machine']?.state).toBe('off')
    el.querySelector<HTMLElement>('[data-scene="morning"]')!.querySelector<HTMLButtonElement>('button')!.click()
    await until(() => hass.entities['switch.coffee_machine']?.state === 'on')
    await until(() => hass.entities['light.kitchen_pendants']?.attributes.brightness === 179)
    await until(() => el.querySelector('[data-scene="morning"]')!.textContent!.includes('Activated'))
  })

  it('makes a scene from how things are now, edits it, saves it and deletes it', async () => {
    const { el, hass, router } = await mount('/scenes/new')
    await until(() => el.querySelector('[data-testid="scene-save"]') !== null)
    fill(el, '#scene-name', 'Desk time')
    // No entities yet: it can't be saved.
    await until(() => el.textContent!.includes('Add at least one entity.'))
    expect(el.querySelector<HTMLButtonElement>('[data-testid="scene-save"]')!.disabled).toBe(true)
    // Added entities start as they are now.
    fill(el, '[data-testid="scene-add"]', 'switch.office_monitor')
    await nextTick()
    el.querySelector<HTMLFormElement>('.adder')!.dispatchEvent(new Event('submit'))
    await until(() => el.querySelector('[data-entity="switch.office_monitor"]') !== null)
    const was = hass.entities['switch.office_monitor']!.state
    expect(el.querySelector<HTMLSelectElement>('[data-entity="switch.office_monitor"] [data-state]')!.value).toBe(was)
    fill(el, '[data-testid="scene-add"]', 'light.office_desk')
    await nextTick()
    el.querySelector<HTMLFormElement>('.adder')!.dispatchEvent(new Event('submit'))
    await until(() => el.querySelector('[data-entity="light.office_desk"]') !== null)
    // Changed by hand: the desk lamp on, dimmed; the monitor the other way round.
    fill(el, '[data-entity="light.office_desk"] [data-state]', 'on', 'change')
    await until(() => el.querySelector('[data-entity="light.office_desk"] [data-brightness]') !== null)
    fill(el, '[data-entity="light.office_desk"] [data-brightness]', '64', 'change')
    const want = was === 'on' ? 'off' : 'on'
    fill(el, '[data-entity="switch.office_monitor"] [data-state]', want, 'change')
    await until(() => !el.querySelector<HTMLButtonElement>('[data-testid="scene-save"]')!.disabled)
    // The check runs again after each change, so wait for it to catch up with the last one.
    await until(() => el.textContent!.includes('Run light.turn_on'))
    el.querySelector<HTMLButtonElement>('[data-testid="scene-save"]')!.click()
    await until(() => router.currentRoute.value.path === '/scenes/desk_time')
    await until(() => hass.entities['scene.desk_time']?.attributes.friendly_name === 'Desk time')

    await until(() => el.querySelector('[data-testid="scene-activate"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-testid="scene-activate"]')!.click()
    await until(() => hass.entities['light.office_desk']?.attributes.brightness === 64)
    expect(hass.entities['switch.office_monitor']?.state).toBe(want)

    el.querySelector<HTMLButtonElement>('[data-testid="scene-delete"]')!.click()
    await until(() => router.currentRoute.value.path === '/scenes')
    expect(hass.entities['scene.desk_time']).toBeUndefined()
  })
})
