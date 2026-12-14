// The bar over the dashboards belongs to the house: it never takes on one dashboard's theme, and
// tabs or breadcrumb are the same on every dashboard (the home dashboard's theme picks).
import { afterEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'
import DashboardView from './DashboardView.vue'
import { useHass } from '@/stores/hass'
import { useDashboards } from '@/dashboards/store'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

async function mount(path: string): Promise<{ el: HTMLElement; router: Router; store: ReturnType<typeof useDashboards> }> {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', component: DashboardView },
      { path: '/d/:id', component: DashboardView },
    ],
  })
  const el = document.createElement('div')
  el.innerHTML = '<div id="appbar-actions"></div>'
  document.body.appendChild(el)
  const host = document.createElement('div')
  el.appendChild(host)
  app = createApp({ template: '<RouterView />' })
  app.use(createPinia())
  app.use(router)
  await useHass().connectDemo()
  await router.push(path)
  app.mount(host)
  await router.isReady()
  const store = useDashboards()
  await until(() => !!el.querySelector('nav.bar') && store.list.length > 1)
  return { el, router, store }
}

const bar = (el: HTMLElement) => el.querySelector<HTMLElement>('nav.bar')!

describe('the dashboards bar', () => {
  it('sits outside the dashboard theme, backed where the dashboard has a look of its own', async () => {
    const { el, router } = await mount('/d/showcase-wall')
    await until(() => !!el.querySelector('.scope.themed'))
    expect(bar(el).closest('[data-dashboard-scope]')).toBeNull()
    expect(bar(el).classList.contains('lifted')).toBe(true)
    expect(bar(el).querySelector('.tabs')).not.toBeNull()
    await router.push('/d/showcase-overview')
    await until(() => !el.querySelector('.scope.themed'))
    expect(bar(el).classList.contains('lifted')).toBe(false)
    expect(bar(el).querySelector('.tabs')).not.toBeNull()
  }, 20_000)

  it('takes tabs or breadcrumb from the home dashboard theme on every dashboard', async () => {
    const { el, router, store } = await mount('/d/showcase-wall')
    await until(() => store.themes.some((t) => t.ref === 'user:aurora'))
    // The wall's own theme asking for a breadcrumb changes nothing while the home has none.
    store.themes = store.themes.map((t) => (t.ref === 'user:aurora' ? { ...t, theme: { ...t.theme, bar: 'breadcrumb' as const } } : t))
    await nextTick()
    expect(bar(el).classList.contains('crumbbar')).toBe(false)
    // Give the home that theme: every dashboard gets the breadcrumb, whatever its own theme.
    store.list = store.list.map((d) => (d.dashboard_id === 'home' ? { ...d, theme: 'user:aurora' } : d))
    await nextTick()
    expect(bar(el).classList.contains('crumbbar')).toBe(true)
    for (const id of ['showcase-overview', 'showcase-rules']) {
      await router.push(`/d/${id}`)
      await until(() => store.current?.id === id)
      await nextTick()
      expect(bar(el).classList.contains('crumbbar')).toBe(true)
    }
  }, 20_000)
})
