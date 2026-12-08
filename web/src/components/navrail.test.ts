import { afterEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import NavRail from './NavRail.vue'
import { useHass } from '@/stores/hass'
import { usePluginPages } from '@/plugin-ui/pageList'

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
})
