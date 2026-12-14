import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import NavRail from '@/components/NavRail.vue'
import NotesTray from '@/components/NotesTray.vue'
import { useHass } from '@/stores/hass'
import { usePersistentNotes } from '@/stores/persistentNotes'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await wait(20)
  }
}

function fakeStorage(): Storage {
  const m = new Map<string, string>()
  return {
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
    clear: () => m.clear(),
    key: (i: number) => [...m.keys()][i] ?? null,
    get length() {
      return m.size
    },
  }
}

let app: App | null = null
beforeEach(() => vi.stubGlobal('localStorage', fakeStorage()))
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe('notifications that stay until dismissed', () => {
  it('shows them from the bell, newest first, as they come and go', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { render: () => null } }] })
    app = createApp(defineComponent({ setup: () => () => h('div', [h(NavRail), h(NotesTray)]) }))
      .use(createPinia())
      .use(router)
    await router.push('/automations')
    app.mount(el)
    const hass = useHass()
    await hass.connectDemo()
    const notes = usePersistentNotes()

    await until(() => !!el.querySelector('[data-testid="notes-open"]'))
    const bell = el.querySelector<HTMLButtonElement>('[data-testid="notes-open"]')!
    expect(bell.title).toBe('1 notification')
    expect(bell.querySelector('[data-testid="notes-count"]')?.textContent).toBe(' (1)')
    bell.click()
    await until(() => !!document.querySelector('[data-testid="notes-tray"]'))
    const tray = () => document.querySelector('[data-testid="notes-tray"]')!
    expect(tray().textContent).toContain('The dryer is done')
    // Markdown is shown as text, bold and all, never as HTML.
    expect(tray().querySelector('.b')?.textContent).toBe('Dismiss')

    await wait(5)
    await hass.callService('persistent_notification', 'create', { message: 'The freezer is open. <img src=x>', title: 'Freezer', notification_id: 'freezer' })
    await until(() => notes.list.length === 2)
    expect(notes.list[0]!.notification_id).toBe('freezer')
    expect(tray().querySelector('img')).toBeNull()
    expect(tray().textContent).toContain('<img src=x>')
    expect(bell.title).toBe('2 notifications')

    tray().querySelector<HTMLButtonElement>('[data-note="freezer"] button')!.click()
    await until(() => notes.list.length === 1)
    expect(notes.list[0]!.notification_id).toBe('demo_dryer')

    await hass.callService('persistent_notification', 'create', { message: 'Again' })
    await until(() => notes.list.length === 2)
    tray().querySelector<HTMLButtonElement>('[data-testid="notes-dismiss-all"]')!.click()
    await until(() => notes.list.length === 0)
    expect(notes.open).toBe(false)
    await until(() => !el.querySelector('[data-testid="notes-open"]'))
  })
})
