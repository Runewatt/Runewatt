import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'
import TagView from './TagView.vue'
import NfcTagsCard from '@/components/settings/NfcTagsCard.vue'
import { useHass } from '@/stores/hass'
import { tagIdFrom, tagUrl } from '@/nfc'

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
  delete (window as unknown as { NDEFReader?: unknown }).NDEFReader
})

type Msg = { type: string; [k: string]: unknown }

function fakeConn(answer: (m: Msg) => unknown = () => ({ context: {} })) {
  return { sendMessagePromise: vi.fn(async (m: Msg) => (m.type === 'runewatt/push/list' ? [] : answer(m))) }
}

async function mount(component: object, url: string, conn: ReturnType<typeof fakeConn> | null) {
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
      { path: '/tag/:id', component: TagView },
      { path: '/settings/device', component: NfcTagsCard },
      { path: '/', component: { template: '<p>home</p>' } },
      { path: '/automations/new', component: { template: '<p>new</p>' } },
    ],
  })
  await router.push(url)
  await router.isReady()
  mounted = createApp(component).use(pinia).use(router)
  mounted.mount(el)
  await nextTick()
  return { el, hass, router }
}

// The test DOM has no isSecureContext; Web NFC needs one.
function secureContext() {
  Object.defineProperty(window, 'isSecureContext', { value: true, configurable: true })
  return { mockRestore: () => delete (window as unknown as { isSecureContext?: boolean }).isSecureContext }
}

const shown = (el: HTMLElement, id: string) => el.querySelector(`[data-testid="${id}"]`) !== null
const scans = (conn: ReturnType<typeof fakeConn>) =>
  conn.sendMessagePromise.mock.calls.map(([m]) => m).filter((m) => m.type === 'runewatt/tag/scanned')

const run = (el: HTMLElement) => el.querySelector<HTMLButtonElement>('[data-testid="tag-run"]')!

describe('A tag’s page', () => {
  it('tells the server the tag was scanned on a tap, once', async () => {
    const conn = fakeConn()
    const { el, router } = await mount(TagView, '/tag/front-door', conn)
    // A link opens this page too, so nothing runs without a tap.
    await new Promise((r) => setTimeout(r, 30))
    expect(scans(conn)).toHaveLength(0)
    run(el).click()
    await until(() => shown(el, 'tag-sent'))
    expect(scans(conn)).toEqual([{ type: 'runewatt/tag/scanned', tag_id: 'front-door' }])
    await until(() => router.currentRoute.value.query.scanned !== undefined)
  })

  it('doesn’t scan again when reloaded', async () => {
    const conn = fakeConn()
    const { el } = await mount(TagView, '/tag/front-door?scanned', conn)
    expect(shown(el, 'tag-sent')).toBe(true)
    await new Promise((r) => setTimeout(r, 30))
    expect(scans(conn)).toHaveLength(0)
  })

  it('waits for the connection when the tag opened the app', async () => {
    const { el, hass } = await mount(TagView, '/tag/kitchen', null)
    expect(run(el).disabled).toBe(true)
    const conn = fakeConn()
    hass.conn = conn as never
    hass.ready = true
    await until(() => !run(el).disabled)
    expect(scans(conn)).toHaveLength(0)
    run(el).click()
    await until(() => shown(el, 'tag-sent'))
    expect(scans(conn)).toHaveLength(1)
  })

  it('says why it didn’t work, and tries again', async () => {
    let fail = true
    const conn = fakeConn(() => {
      if (fail) throw new Error('unknown_command: Unknown command.')
      return { context: {} }
    })
    const { el } = await mount(TagView, '/tag/kitchen', conn)
    run(el).click()
    await until(() => shown(el, 'tag-failed'))
    expect(el.textContent).toMatch(/doesn’t take NFC tags/)
    fail = false
    el.querySelector<HTMLButtonElement>('[data-testid="tag-retry"]')!.click()
    await until(() => shown(el, 'tag-sent'))
  })
})

describe('Tag addresses', () => {
  it('reads the id from Runewatt’s and Home Assistant’s tags', () => {
    expect(tagIdFrom(tagUrl('front door'))).toBe('front door')
    expect(tagIdFrom('https://www.home-assistant.io/tag/5f0ba733-172f-430d-a7f8-e4ad940c88d7')).toBe('5f0ba733-172f-430d-a7f8-e4ad940c88d7')
    expect(tagIdFrom('https://home.example/runewatt/tag/kitchen/')).toBe('kitchen')
  })

  it('refuses anything else', () => {
    for (const bad of ['https://example.com/', 'mailto:a@b.c', 'not a url', 'https://x.example/tag/', `https://x.example/tag/${'a'.repeat(129)}`, 'https://x.example/tag/%0A'])
      expect(tagIdFrom(bad), bad).toBeNull()
  })
})

describe('Settings › This device › NFC tags', () => {
  it('gives the address to write where the browser can’t', async () => {
    const { el } = await mount(NfcTagsCard, '/settings/device', fakeConn())
    expect(shown(el, 'nfc-unsupported')).toBe(true)
    expect(el.textContent).toContain(tagUrl('front-door'))
    expect(shown(el, 'nfc-write')).toBe(false)
  })

  it('writes a tag holding the tag’s page', async () => {
    const written: unknown[] = []
    let hold: () => void = () => {}
    class FakeReader extends EventTarget {
      write(message: unknown) {
        written.push(message)
        return new Promise<void>((r) => (hold = r))
      }
      scan() {
        return Promise.resolve()
      }
    }
    ;(window as unknown as { NDEFReader: unknown }).NDEFReader = FakeReader
    const secure = secureContext()
    try {
      const { el } = await mount(NfcTagsCard, '/settings/device', fakeConn())
      const input = el.querySelector<HTMLInputElement>('[data-testid="nfc-id"]')!
      input.value = 'front-door'
      input.dispatchEvent(new Event('input'))
      el.querySelector<HTMLButtonElement>('[data-testid="nfc-write"]')!.click()
      await until(() => shown(el, 'nfc-hold'))
      hold()
      await until(() => shown(el, 'nfc-said'))
      expect(written).toEqual([{ records: [{ recordType: 'url', data: tagUrl('front-door') }] }])
      expect(el.textContent).toContain('Tag “front-door” is written')
      expect(input.value).not.toBe('front-door')
    } finally {
      secure.mockRestore()
    }
  })

  it('scans a tag and tells the server', async () => {
    class FakeReader extends EventTarget {
      write() {
        return Promise.resolve()
      }
      scan() {
        setTimeout(() => {
          const e = new Event('reading') as Event & { message: unknown }
          e.message = { records: [{ recordType: 'url', data: new DataView(new TextEncoder().encode('https://www.home-assistant.io/tag/garage').buffer) }] }
          this.dispatchEvent(e)
        }, 10)
        return Promise.resolve()
      }
    }
    ;(window as unknown as { NDEFReader: unknown }).NDEFReader = FakeReader
    const secure = secureContext()
    try {
      const conn = fakeConn()
      const { el } = await mount(NfcTagsCard, '/settings/device', conn)
      el.querySelector<HTMLButtonElement>('[data-testid="nfc-scan"]')!.click()
      await until(() => shown(el, 'nfc-said'))
      expect(el.textContent).toContain('Scanned tag “garage”')
      expect(scans(conn)).toEqual([{ type: 'runewatt/tag/scanned', tag_id: 'garage' }])
    } finally {
      secure.mockRestore()
    }
  })
})
