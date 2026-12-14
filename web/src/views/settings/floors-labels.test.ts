import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createApp, defineComponent, h, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import AreasView from './AreasView.vue'
import EntitySettings from '@/components/EntitySettings.vue'
import DeviceLabels from '@/components/DeviceLabels.vue'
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
beforeEach(() => {
  window.confirm = () => true
})
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

async function mount(path: string) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', component: { render: () => null } },
      { path: '/settings/areas', component: AreasView },
      { path: '/entities', component: { render: () => null } },
      {
        path: '/entity/:id',
        component: defineComponent({
          props: ['id'],
          setup(props: { id: string }) {
            const hass = useHass()
            return () => (hass.entities[props.id] ? h(EntitySettings, { entity: hass.entities[props.id]! }) : h('p', 'gone'))
          },
        }),
        props: true,
      },
      { path: '/device/:id', component: DeviceLabels, props: (r) => ({ deviceId: r.params.id }) },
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
  return { el, hass }
}

function fill(el: HTMLElement, sel: string, value: string, event = 'input') {
  const input = el.querySelector<HTMLInputElement | HTMLSelectElement>(sel)!
  input.value = value
  input.dispatchEvent(new Event(event))
}

const groupOf = (el: HTMLElement, area: string) => {
  // The heading of the floor group an area is listed under.
  let n: Element | null = el.querySelector(`li[data-area="${area}"]`)!.parentElement
  while (n && n.tagName !== 'H3') n = n.previousElementSibling
  return n?.textContent
}

describe('floors and labels', () => {
  it('groups areas by floor, and adds, moves and deletes floors', async () => {
    const { el, hass } = await mount('/settings/areas')
    await until(() => el.querySelector('li[data-area="kitchen"]') !== null && hass.floors.length > 0)
    await nextTick()
    expect(groupOf(el, 'kitchen')).toBe('Ground floor')
    expect(groupOf(el, 'bedroom')).toBe('Upstairs')
    expect(groupOf(el, 'outside')).toBe('On no floor')
    // Floors are listed from the lowest up.
    expect([...el.querySelectorAll('h3.floor-h')].map((x) => x.textContent)).toEqual(['Ground floor', 'Upstairs', 'On no floor'])

    fill(el, '[data-testid="floor-name"]', 'Basement')
    fill(el, '[data-testid="floor-level"]', '-1')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="floor-add"]')!.click()
    await until(() => hass.floors.some((f) => f.floor_id === 'basement' && f.level === -1))
    await nextTick()
    expect(el.querySelector('h3.floor-h')!.textContent).toBe('Basement')

    fill(el, 'li[data-area="outside"] [data-testid="area-floor"]', 'basement', 'change')
    await until(() => hass.areas.find((a) => a.area_id === 'outside')?.floor_id === 'basement')
    await nextTick()
    expect(groupOf(el, 'outside')).toBe('Basement')

    el.querySelector<HTMLButtonElement>('li[data-floor="basement"] .icon-btn')!.click()
    await until(() => !hass.floors.some((f) => f.floor_id === 'basement'))
    await until(() => hass.areas.find((a) => a.area_id === 'outside')?.floor_id === null)
  })

  it('makes labels, gives them to an entity, targets them and deletes them', async () => {
    const id = 'light.living_room_ceiling'
    const first = await mount('/settings/areas')
    fill(first.el, '[data-testid="label-name"]', 'Night lights')
    await nextTick()
    first.el.querySelector<HTMLButtonElement>('[data-testid="label-create"]')!.click()
    await until(() => first.hass.labels.some((l) => l.label_id === 'night_lights'))
    app!.unmount()
    document.body.innerHTML = ''

    const { el, hass } = await mount(`/entity/${id}`)
    await until(() => el.querySelector('[data-testid="label-add"]') !== null)
    fill(el, '[data-testid="label-add"]', 'night_lights', 'change')
    await nextTick()
    expect(el.querySelector('[data-label="night_lights"]')?.textContent).toContain('Night lights')
    el.querySelector<HTMLButtonElement>('[data-testid="entity-save"]')!.click()
    await until(() => hass.registry.find((e) => e.entity_id === id)?.labels?.includes('night_lights') ?? false)

    // A new label made from the menu goes straight on.
    window.prompt = () => 'Kids'
    fill(el, '[data-testid="label-add"]', '\u0000new', 'change')
    await until(() => el.querySelector('[data-label="kids"]') !== null)

    // Turning on a label reaches what has it.
    await hass.callService('light', 'turn_off', {}, { entity_id: id })
    await hass.callService('light', 'turn_on', {}, { label_id: 'night_lights' })
    await until(() => hass.entities[id]?.state === 'on')

    await hass.edit({ type: 'config/label_registry/delete', label_id: 'night_lights' })
    await until(() => !hass.registry.find((e) => e.entity_id === id)?.labels?.includes('night_lights'))
  })

  it("sets a device's labels on its page", async () => {
    const { el, hass } = await mount('/device/living_room_tv')
    await hass.edit({ type: 'config/label_registry/create', name: 'Media' })
    await until(() => el.querySelector('[data-testid="label-add"] option[value="media"]') !== null)
    fill(el, '[data-testid="label-add"]', 'media', 'change')
    await until(() => hass.devices.find((d) => d.id === 'living_room_tv')?.labels?.includes('media') ?? false)
    await until(() => el.querySelector('[data-label="media"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-label="media"] button')!.click()
    await until(() => hass.devices.find((d) => d.id === 'living_room_tv')?.labels?.length === 0)
  })
})
