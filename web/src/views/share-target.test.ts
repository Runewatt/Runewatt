import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'
import ShareTargetView from './ShareTargetView.vue'
import { useHass } from '@/stores/hass'

async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await new Promise((r) => setTimeout(r, 10))
  }
}

let mounted: App | null = null
afterEach(() => {
  mounted?.unmount()
  mounted = null
  document.body.innerHTML = ''
})

type Msg = { type: string; [k: string]: unknown }

function fakeConn(answer: (m: Msg) => unknown = () => ({ context: {} })) {
  return { sendMessagePromise: vi.fn(async (m: Msg) => (m.type === 'runewatt/push/list' ? [] : answer(m))) }
}

async function mount(url: string, conn: ReturnType<typeof fakeConn> | null) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const pinia = createPinia()
  setActivePinia(pinia)
  const hass = useHass()
  if (conn) {
    hass.conn = conn as never
    hass.ready = true
  }
  const router: Router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/share-target', component: ShareTargetView },
      { path: '/', component: { template: '<p>home</p>' } },
    ],
  })
  await router.push(url)
  await router.isReady()
  mounted = createApp(ShareTargetView).use(pinia).use(router)
  mounted.mount(el)
  await nextTick()
  return { el, hass, router }
}

const shown = (el: HTMLElement, id: string) => el.querySelector(`[data-testid="${id}"]`) !== null
const shares = (conn: ReturnType<typeof fakeConn>) => conn.sendMessagePromise.mock.calls.map(([m]) => m).filter((m) => m.type === 'runewatt/share')

const send = (el: HTMLElement) => el.querySelector<HTMLButtonElement>('[data-testid="share-send"]')!

describe('Sharing to the app', () => {
  it('sends what was shared to the server on a tap, once', async () => {
    const conn = fakeConn()
    const { el, router } = await mount('/share-target?subject=Soup&text=Try%20this&url=https%3A%2F%2Fexample.com%2Fsoup', conn)
    // A link opens this page too, so nothing goes without a tap.
    await new Promise((r) => setTimeout(r, 30))
    expect(shares(conn)).toHaveLength(0)
    send(el).click()
    await until(() => shown(el, 'share-sent'))
    expect(shares(conn)).toEqual([{ type: 'runewatt/share', subject: 'Soup', text: 'Try this', url: 'https://example.com/soup' }])
    expect(el.textContent).toContain('https://example.com/soup')
    // Reloading the page mustn't share it again.
    await until(() => Object.keys(router.currentRoute.value.query).length === 0)
  })

  it('waits for the connection when opened from the share sheet', async () => {
    const { el, hass } = await mount('/share-target?text=hello', null)
    expect(send(el).disabled).toBe(true)
    const conn = fakeConn()
    hass.conn = conn as never
    hass.ready = true
    await until(() => !send(el).disabled)
    send(el).click()
    await until(() => shown(el, 'share-sent'))
    expect(shares(conn)).toHaveLength(1)
  })

  it('says when nothing came with the share, and sends nothing', async () => {
    const conn = fakeConn()
    const { el } = await mount('/share-target?subject=Only%20a%20title', conn)
    expect(shown(el, 'share-nothing')).toBe(true)
    await new Promise((r) => setTimeout(r, 30))
    expect(shares(conn)).toHaveLength(0)
  })

  it('says why it didn’t work, and tries again', async () => {
    let fail = true
    const conn = fakeConn(() => {
      if (fail) throw new Error('unknown_command: Unknown command.')
      return { context: {} }
    })
    const { el } = await mount('/share-target?text=hello', conn)
    send(el).click()
    await until(() => shown(el, 'share-failed'))
    expect(el.textContent).toMatch(/doesn’t take shares/)
    fail = false
    el.querySelector<HTMLButtonElement>('[data-testid="share-retry"]')!.click()
    await until(() => shown(el, 'share-sent'))
  })
})
