import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'
import CommandPalette from './CommandPalette.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { usePlugins } from '@/stores/plugins'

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

async function mount() {
  const pinia = createPinia()
  const Page = defineComponent({ render: () => h('div') })
  const router: Router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:any(.*)*', component: Page }] })
  app = createApp({ render: () => h(CommandPalette) }).use(pinia).use(router)
  hass = useHass(pinia)
  await hass.connectDemo()
  await router.push('/')
  const el = document.createElement('div')
  document.body.appendChild(el)
  app.mount(el)
  await router.isReady()
  const ui = useUi(pinia)
  ui.paletteOpen = true
  await nextTick()
  return { router, ui, pinia }
}

function type(text: string) {
  const input = document.querySelector<HTMLInputElement>('.q')!
  input.value = text
  input.dispatchEvent(new Event('input'))
}
const rows = () => [...document.querySelectorAll<HTMLElement>('#pal-list [role="option"]')]
const row = (title: string) => rows().find((r) => r.querySelector('.title')?.textContent === title)
const enter = () => document.querySelector('.root')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))

describe('quick actions finds everything', () => {
  it('finds an automation by a word of its description and opens it', async () => {
    const { router, ui } = await mount()
    type('goes down')
    await until(() => !!row('Porch light at sunset'))
    expect(row('Porch light at sunset')!.querySelector('.group')!.textContent).toBe('Automations')
    // Found by its description, it still comes before anything that only scatters the letters.
    expect(rows()[0]!.querySelector('.title')!.textContent).toBe('Porch light at sunset')
    enter()
    await until(() => router.currentRoute.value.path.startsWith('/automations/'))
    expect(ui.paletteOpen).toBe(false)
  })

  it('finds devices, areas, scripts, plugins, helpers and settings pages', async () => {
    const { router, pinia } = await mount()
    type('Living room TV')
    await until(() => !!row('Living room TV') && row('Living room TV')!.querySelector('.group')!.textContent === 'Devices')

    type('Movie time')
    await until(() => rows().some((r) => r.querySelector('.title')?.textContent === 'Movie time' && r.querySelector('.group')?.textContent === 'Scripts'))

    type('Batteries')
    await until(() => !!row('Batteries'))
    expect(row('Batteries')!.querySelector('.group')!.textContent).toBe('Settings')
    row('Batteries')!.click()
    await until(() => router.currentRoute.value.path === '/settings/batteries')

    useUi(pinia).paletteOpen = true
    await nextTick()
    const plugins = usePlugins(pinia)
    await until(() => plugins.installed.length > 0)
    const plugin = plugins.installed[0]!
    type(plugin.name)
    await until(() => rows().some((r) => r.querySelector('.title')?.textContent === plugin.name && r.querySelector('.group')?.textContent === 'Plugins'))

    const area = hass!.areas[0]!
    type(area.name)
    await until(() => rows().some((r) => r.querySelector('.title')?.textContent === area.name && r.querySelector('.group')?.textContent === 'Areas'))
    expect(rows()[0]!.querySelector('.title')!.textContent).toBe(area.name)

    // A helper is its own kind, beside its switch.
    await hass!.edit({ type: 'input_boolean/create', name: 'Guests staying' })
    await until(() => !!hass!.entities['input_boolean.guests_staying'])
    type('Guests staying')
    await until(() => rows().some((r) => r.querySelector('.group')?.textContent === 'Helpers'))
    expect(rows().some((r) => r.querySelector('.group')?.textContent === 'Controls')).toBe(true)
  })

  it('announces a message on the speakers, not the TVs', async () => {
    await mount()
    const call = vi.spyOn(hass!, 'callService').mockResolvedValue(undefined as never)
    type('dinner is ready')
    await until(() => !!row('Announce “dinner is ready”'))
    row('Announce “dinner is ready”')!.click()
    await until(() => call.mock.calls.length > 0)
    const [domain, service, data] = call.mock.calls[0]!
    expect([domain, service]).toEqual(['tts', 'speak'])
    const players = (data as { media_player_entity_id: string[] }).media_player_entity_id
    expect(players).toContain('media_player.living_room_speaker')
    expect(players).not.toContain('media_player.living_room_tv')
    expect((data as { message: string }).message).toBe('dinner is ready')
  })
})
