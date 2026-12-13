import { afterEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import NavRail from './NavRail.vue'
import { useHass } from '@/stores/hass'
import { usePluginPages } from '@/plugin-ui/pageList'
import { useAttention } from '@/stores/attention'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 4000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await wait(20)
  }
}

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

describe('nav rail', () => {
  it('shows plugin pages only once a plugin has one, and settings without a connection badge', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { template: '<div />' } }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(NavRail).use(createPinia()).use(router)
    await router.push('/')
    app.mount(el)
    const pagesLink = () => el.querySelector('a[href="/plugin-pages"]')
    expect(pagesLink()).toBeNull()
    await useHass().connectDemo()
    // The demo house has a plugin with a page.
    await until(() => !!pagesLink())
    usePluginPages().all = []
    await nextTick()
    expect(pagesLink()).toBeNull()
    const settings = el.querySelector('a[href="/settings"]')!
    expect(settings.textContent?.trim()).toBe('Settings')
    expect(el.querySelector('.status-dot')).toBeNull()
  })

  it('counts the plugins that need the owner on Plugins, and says it in words', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { template: '<div />' } }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(NavRail).use(createPinia()).use(router)
    await router.push('/')
    app.mount(el)
    const count = () => el.querySelector('a[href="/plugins"] [data-testid="attention-count"]')
    expect(count()).toBeNull()
    await useHass().connectDemo()
    // The demo house has one plugin waiting for setup and one that stopped.
    await until(() => !!count())
    expect(count()!.querySelector('[aria-hidden="true"]')!.textContent).toBe('2')
    expect(el.querySelector('a[href="/plugins"]')!.textContent).toContain('2 need your attention')
    // Only Plugins has a count.
    expect(el.querySelectorAll('[data-testid="attention-count"]').length).toBe(1)
    useAttention().apply({ plugins: { setup: 120, broken: 0 } })
    await nextTick()
    expect(count()!.querySelector('[aria-hidden="true"]')!.textContent).toBe('99+')
    useAttention().apply({ plugins: { setup: 0, broken: 0 } })
    await nextTick()
    expect(count()).toBeNull()
  })
})
