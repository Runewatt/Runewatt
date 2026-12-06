import { afterEach, describe, expect, it } from 'vitest'
import { createApp, defineComponent, h, type App } from 'vue'
import { createMemoryHistory, createRouter, RouterView } from 'vue-router'
import { focusOnNavigate } from './routeFocus'

const page = (title: string) => defineComponent({ render: () => h('div', [h('h1', title), h('button', 'Do it')]) })
const Layout = defineComponent({
  render: () => h('div', [h('nav', [h('h1', 'Settings')]), h('section', { tabindex: 0, 'data-route-focus': '', 'aria-label': 'Voice' }, [h(RouterView)])]),
})

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

async function mount() {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', component: page('Kitchen'), meta: { title: 'Home' } },
      { path: '/energy', component: page('Energy'), meta: { title: 'Energy' } },
      { path: '/list', component: page('Entities'), meta: { title: 'Entities' } },
      { path: '/settings', component: Layout, children: [{ path: '', component: page('') }, { path: 'voice', component: page('') }] },
    ],
  })
  focusOnNavigate(router)
  const Shell = defineComponent({ render: () => h('div', [h('a', { href: '/energy', id: 'link' }, 'Energy'), h('main', { id: 'main', tabindex: -1 }, [h(RouterView)])]) })
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(Shell).use(router)
  await router.push('/')
  await router.isReady()
  app.mount(el)
  return router
}
const announced = () => document.getElementById('announcer')?.textContent?.trim()
const tick = () => new Promise((r) => setTimeout(r, 0))

describe('moving between pages', () => {
  it('leaves focus alone on the first page', async () => {
    await mount()
    document.getElementById('link')!.focus()
    expect(document.activeElement?.id).toBe('link')
    expect(announced()).toBeUndefined()
  })

  it('moves focus to the new page and says its heading', async () => {
    const router = await mount()
    document.getElementById('link')!.focus()
    await router.push('/energy')
    await tick()
    expect(document.activeElement?.id).toBe('main')
    expect(announced()).toBe('Energy')
  })

  it('leaves focus alone when only the query changes', async () => {
    const router = await mount()
    await router.push('/list')
    await tick()
    document.getElementById('link')!.focus()
    await router.push('/list?q=lamp')
    await tick()
    expect(document.activeElement?.id).toBe('link')
  })

  it('between pages of one layout, moves focus to the part that changed', async () => {
    const router = await mount()
    await router.push('/settings')
    await tick()
    // Opening settings from elsewhere goes to the top of the page, its own menu included.
    expect(document.activeElement?.id).toBe('main')
    await router.push('/settings/voice')
    await tick()
    expect(document.activeElement?.getAttribute('aria-label')).toBe('Voice')
    expect(announced()).toBe('Voice')
  })
})

describe('landmarks and headings', () => {
  const files = import.meta.glob(['../**/*.vue', '!../dev/**'], { eager: true, query: '?raw', import: 'default' }) as Record<string, string>

  it('has one main landmark: the app shell, or a page shown instead of it', () => {
    // Everything else renders inside App.vue's <main>, and a main inside a main is two "main" landmarks.
    const outside = ['../App.vue', '../views/SetupView.vue', '../views/LoginView.vue', '../share/ShareGone.vue']
    const nested = Object.entries(files).filter(([path, src]) => !outside.includes(path) && /<main[\s>]/.test(src)).map(([path]) => path)
    expect(Object.keys(files).length).toBeGreaterThan(100)
    expect(nested).toEqual([])
  })

  it('gives every page a top-level heading', () => {
    // Settings pages share their layout's heading, and a plugin page's heading is the plugin's.
    const pages = Object.entries(files).filter(([path]) => /^\.\.\/views\/[^/]+View\.vue$/.test(path) && !path.endsWith('PluginPageView.vue'))
    const without = pages.filter(([, src]) => !/<h1[\s>]/.test(src)).map(([path]) => path)
    expect(pages.length).toBeGreaterThan(15)
    expect(without).toEqual([])
  })
})
