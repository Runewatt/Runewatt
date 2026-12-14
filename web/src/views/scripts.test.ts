import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'
import ScriptsView from './ScriptsView.vue'
import ScriptEditorView from './ScriptEditorView.vue'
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

async function mount(path: string): Promise<{ el: HTMLElement; hass: ReturnType<typeof useHass>; router: Router }> {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', component: { render: () => null } },
      { path: '/scripts', component: ScriptsView },
      { path: '/scripts/:id', component: ScriptEditorView },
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

describe('scripts page', () => {
  it('runs a script, asking for its fields first', async () => {
    const { el, hass } = await mount('/scripts')
    await until(() => el.querySelector('[data-script="dim_the_lamp"]') !== null)
    expect(hass.entities['script.dim_the_lamp']?.state).toBe('off')
    const row = el.querySelector<HTMLElement>('[data-script="dim_the_lamp"]')!
    row.querySelector<HTMLButtonElement>('button')!.click()
    await until(() => row.querySelector('[data-field="level"]') !== null)
    // It starts with the field's default.
    expect(row.querySelector<HTMLInputElement>('[data-field="level"]')!.value).toBe('80')
    fill(row, '[data-field="level"]', '33')
    await nextTick()
    row.querySelector<HTMLButtonElement>('button[type="submit"]')!.click()
    await until(() => hass.entities['light.living_room_lamp']?.attributes.brightness === 33)
    await until(() => !!hass.entities['script.dim_the_lamp']?.attributes.last_triggered)
    await until(() => row.querySelector('[data-field="level"]') === null)
  })

  it('makes a script from its JSON, refuses one with problems, and deletes it', async () => {
    const { el, hass, router } = await mount('/scripts/new')
    await until(() => el.querySelector('[data-testid="script-save"]') !== null)
    fill(el, '#alias', 'Goodnight')
    // No steps yet: it can't be saved.
    await until(() => el.textContent!.includes('Add at least one step.'))
    expect(el.querySelector<HTMLButtonElement>('[data-testid="script-save"]')!.disabled).toBe(true)
    el.querySelector<HTMLButtonElement>('[data-testid="script-json"]')!.click()
    await until(() => el.querySelector('textarea.code') !== null)
    fill(
      el,
      'textarea.code',
      JSON.stringify({ alias: 'Goodnight', sequence: [{ action: 'light.turn_off', target: { entity_id: 'light.kitchen_pendants' } }] }),
    )
    await until(() => !el.querySelector<HTMLButtonElement>('[data-testid="script-save"]')!.disabled)
    el.querySelector<HTMLButtonElement>('[data-testid="script-save"]')!.click()
    await until(() => router.currentRoute.value.path === '/scripts/goodnight')
    await until(() => hass.entities['script.goodnight']?.attributes.friendly_name === 'Goodnight')
    await until(() => el.querySelector('[data-testid="script-delete"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-testid="script-delete"]')!.click()
    await until(() => router.currentRoute.value.path === '/scripts')
    expect(hass.entities['script.goodnight']).toBeUndefined()
    // It waits under Recently deleted, and Restore brings it back.
    await until(() => el.querySelector('[data-testid="recently-deleted"] [data-trashed="goodnight"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-trashed="goodnight"] .btn')!.click()
    await until(() => hass.entities['script.goodnight'] !== undefined)
    await until(() => el.querySelector('[data-trashed="goodnight"]') === null)
    await until(() => el.querySelector('[data-script="goodnight"]') !== null)
  })

  it('edits a script as YAML, showing where a mistake is and saving once it is fixed', async () => {
    const { el, hass, router } = await mount('/scripts/new')
    await until(() => el.querySelector('[data-testid="script-save"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-testid="script-yaml"]')!.click()
    await until(() => el.querySelector('textarea.code[data-format="yaml"]') !== null)
    const save = el.querySelector<HTMLButtonElement>('[data-testid="script-save"]')!
    fill(el, 'textarea.code', 'alias: Lights out\nsequence:\n  - action: light.turn_off\n    target: { entity_id: [light.kitchen_pendants\n')
    await until(() => el.querySelector('[role="alert"]') !== null)
    expect(el.querySelector('[role="alert"]')!.textContent).toContain('Line 5')
    expect(el.querySelector('.gutter .at')!.textContent).toBe('5')
    expect(save.disabled).toBe(true)
    // The visual view waits until the YAML is fixed.
    el.querySelector<HTMLButtonElement>('[role="tab"]')!.click()
    await nextTick()
    expect(el.querySelector('textarea.code[data-format="yaml"]')).not.toBeNull()
    fill(el, 'textarea.code', 'alias: Lights out\nsequence:\n  - action: light.turn_off\n    target: { entity_id: [light.kitchen_pendants] }\n')
    await until(() => el.querySelector('[role="alert"]') === null && !save.disabled)
    save.click()
    await until(() => router.currentRoute.value.path === '/scripts/lights_out')
    await until(() => hass.entities['script.lights_out']?.attributes.friendly_name === 'Lights out')
    // Now the visual view opens.
    el.querySelector<HTMLButtonElement>('[role="tab"]')!.click()
    await until(() => el.querySelector('textarea.code') === null)
  })

  it('duplicates a script into a new one and opens it', async () => {
    const { el, hass, router } = await mount('/scripts/movie_time')
    await until(() => el.querySelector('[data-testid="script-duplicate"]') !== null)
    el.querySelector<HTMLButtonElement>('[data-testid="script-duplicate"]')!.click()
    await until(() => router.currentRoute.value.path === '/scripts/movie_time_copy')
    expect(hass.entities['script.movie_time_copy']?.attributes.friendly_name).toBe('Movie time copy')
    await until(() => el.querySelector<HTMLInputElement>('#alias')?.value === 'Movie time copy')
  })
})
