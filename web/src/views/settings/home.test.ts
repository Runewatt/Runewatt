import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createApp, defineComponent, h, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import AreasView from './AreasView.vue'
import HelpersView from './HelpersView.vue'
import EntitySettings from '@/components/EntitySettings.vue'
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
      { path: '/settings/helpers', component: HelpersView },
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
  const input = el.querySelector<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>(sel)!
  input.value = value
  input.dispatchEvent(new Event(event))
}

describe('home settings', () => {
  it('adds, renames and deletes an area', async () => {
    const { el, hass } = await mount('/settings/areas')
    await until(() => el.querySelector('[data-area="kitchen"]') !== null)
    fill(el, '[data-testid="area-name"]', 'Attic')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="area-add"]')!.click()
    await until(() => el.querySelector('[data-area="attic"]') !== null)
    fill(el, '[data-area="attic"] input', 'Loft', 'change')
    await until(() => hass.areas.some((a) => a.name === 'Loft'))
    el.querySelector<HTMLButtonElement>('[data-area="attic"] .icon-btn')!.click()
    await until(() => el.querySelector('[data-area="attic"]') === null)
  })

  it('makes a dropdown helper, says what is wrong first, and deletes it', async () => {
    const { el, hass } = await mount('/settings/helpers')
    await until(() => el.querySelector('[data-kind="input_select"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-kind="input_select"]')!.click()
    await nextTick()
    fill(el, '[data-testid="helper-name"]', 'House mode')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[role="alert"]')?.textContent?.includes('option') ?? false)
    fill(el, '[data-testid="helper-options"]', 'Home\nAway\nNight')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[data-helper="input_select.house_mode"]') !== null)
    expect(hass.entities['input_select.house_mode']?.state).toBe('Home')
    el.querySelector<HTMLButtonElement>('[data-helper="input_select.house_mode"] [data-testid="helper-delete"]')!.click()
    await until(() => el.querySelector('[data-helper="input_select.house_mode"]') === null)
    expect(hass.entities['input_select.house_mode']).toBeUndefined()
  })

  it('changes a helper’s settings and keeps its entity id', async () => {
    const { el, hass } = await mount('/settings/helpers')
    await until(() => el.querySelector('[data-kind="input_number"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-kind="input_number"]')!.click()
    await nextTick()
    fill(el, '[data-testid="helper-name"]', 'Target')
    fill(el, '[data-testid="helper-min"]', '0')
    fill(el, '[data-testid="helper-max"]', '30')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[data-helper="input_number.target"]') !== null)
    await hass.callService('input_number', 'set_value', { entity_id: 'input_number.target', value: 25 })
    el.querySelector<HTMLButtonElement>('[data-helper="input_number.target"] [data-testid="helper-edit"]')!.click()
    await nextTick()
    await nextTick()
    // The form holds its settings, and its kind can't change.
    expect(el.querySelector<HTMLInputElement>('[data-testid="helper-name"]')!.value).toBe('Target')
    expect(el.querySelector<HTMLInputElement>('[data-testid="helper-max"]')!.value).toBe('30')
    expect(el.querySelector('[data-kind="input_number"]')).toBeNull()
    fill(el, '[data-testid="helper-name"]', 'Goal')
    fill(el, '[data-testid="helper-max"]', '20')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => hass.entities['input_number.target']?.attributes.friendly_name === 'Goal')
    expect(Number(hass.entities['input_number.target']?.state)).toBe(20)
    expect(hass.entities['input_number.target']?.attributes.max).toBe(20)
    await until(() => el.querySelector('[data-kind="input_number"]') !== null)
  })

  it('makes a schedule from the week’s times', async () => {
    const { el, hass } = await mount('/settings/helpers')
    await until(() => el.querySelector('[data-kind="schedule"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-kind="schedule"]')!.click()
    await nextTick()
    fill(el, '[data-testid="helper-name"]', 'Heating')
    fill(el, '[data-testid="helper-monday"]', '7:00-9:00, 8-10')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[role="alert"]')?.textContent?.includes('overlaps') ?? false)
    fill(el, '[data-testid="helper-monday"]', '6:00-7:00, 17:00-22:00')
    await nextTick()
    ;[...el.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.includes('every weekday'))!.click()
    await nextTick()
    expect(el.querySelector<HTMLInputElement>('[data-testid="helper-friday"]')!.value).toBe('6:00-7:00, 17:00-22:00')
    expect(el.querySelector<HTMLInputElement>('[data-testid="helper-saturday"]')!.value).toBe('')
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[data-helper="schedule.heating"]') !== null)
    expect(['on', 'off']).toContain(hass.entities['schedule.heating']?.state)
    expect(el.querySelector('[data-helper="schedule.heating"] .week')!.textContent).toContain('Mon 06:00-07:00, 17:00-22:00 · Tue')
  })

  it('makes a template sensor, a value or on and off', async () => {
    const { el, hass } = await mount('/settings/helpers')
    await until(() => el.querySelector('[data-kind="template"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-kind="template"]')!.click()
    await nextTick()
    fill(el, '[data-testid="helper-name"]', 'Front door copy')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[role="alert"]')?.textContent?.includes('template') ?? false)
    fill(el, '[data-testid="helper-template"]', "{{ states('light.living_room_ceiling') }}")
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    // A value is a sensor; the demo shows the state it reads.
    await until(() => el.querySelector('[data-helper="sensor.front_door_copy"]') !== null)
    expect(hass.entities['sensor.front_door_copy']?.state).toBe(hass.entities['light.living_room_ceiling']?.state)
    // The list can show it before the form is ready for the next one.
    await until(() => el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.getAttribute('aria-busy') !== 'true')
    fill(el, '[data-testid="helper-name"]', 'Anyone home')
    fill(el, '[data-testid="helper-template-type"]', 'binary_sensor', 'change')
    fill(el, '[data-testid="helper-template"]', "{{ is_state('person.alex', 'home') }}")
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[data-helper="binary_sensor.anyone_home"]') !== null)
  })

  it('makes a group from the entities picked', async () => {
    const { el, hass } = await mount('/settings/helpers')
    await until(() => el.querySelector('[data-kind="group"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-kind="group"]')!.click()
    await nextTick()
    fill(el, '[data-testid="helper-name"]', 'Downstairs')
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[role="alert"]')?.textContent?.includes('member') ?? false)
    const boxes = [...el.querySelectorAll<HTMLInputElement>('[data-testid="helper-group-members"] input[type="checkbox"]')]
    expect(boxes.length).toBeGreaterThan(1)
    const ceiling = boxes.find((b) => b.parentElement!.textContent!.includes('light.living_room_ceiling'))!
    ceiling.click()
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="helper-create"]')!.click()
    await until(() => el.querySelector('[data-helper="light.downstairs"]') !== null)
    expect(hass.entities['light.downstairs']?.state).toBe(hass.entities['light.living_room_ceiling']?.state)
    expect(hass.entities['light.downstairs']?.attributes.entity_id).toEqual(['light.living_room_ceiling'])
  })

  it("names an entity from its settings, and disabling takes away its state", async () => {
    const id = 'light.living_room_ceiling'
    const { el, hass } = await mount(`/entity/${id}`)
    await until(() => el.querySelector('[data-testid="entity-name"]') !== null)
    // An entity a plugin or integration provides keeps its id.
    expect(el.querySelector('[data-testid="entity-id"]')).toBeNull()
    const save = el.querySelector<HTMLButtonElement>('[data-testid="entity-save"]')!
    expect(save.disabled).toBe(true)
    fill(el, '[data-testid="entity-name"]', 'Big light')
    fill(el, '[data-testid="entity-area"]', 'office', 'change')
    await nextTick()
    expect(save.disabled).toBe(false)
    save.click()
    await until(() => hass.entities[id]?.attributes.friendly_name === 'Big light')
    await until(() => hass.areaName(id) === 'Office')
    el.querySelector<HTMLButtonElement>('[data-testid="entity-disable"]')!.click()
    await until(() => !hass.entities[id])
    await until(() => hass.registry.some((e) => e.entity_id === id && e.disabled_by === 'user'))
  })
})
