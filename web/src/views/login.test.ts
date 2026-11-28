import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'

// The demo site build sets VITE_DEMO_SITE; here each test picks.
const site = vi.hoisted(() => ({ demo: false }))
vi.mock('@/utils/demoSite', () => ({
  get demoSite() {
    return site.demo
  },
  publicUrl: (p: string) => '/' + p,
}))

const { default: LoginView } = await import('./LoginView.vue')

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

async function mount(): Promise<HTMLElement> {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(LoginView).use(createPinia())
  app.mount(el)
  await nextTick()
  return el
}

describe('sign-in', () => {
  it('asks for a server and a token in the app', async () => {
    site.demo = false
    const el = await mount()
    expect(el.querySelector('input[type="password"]')).not.toBeNull()
    expect(el.textContent).toContain('Explore the demo house')
  })

  // A token typed into a page on someone else's domain is a token given away.
  it('never asks for a token on the demo site', async () => {
    site.demo = true
    const el = await mount()
    expect(el.querySelector('input')).toBeNull()
    expect(el.querySelector('form')).toBeNull()
    expect(el.textContent).toContain('Explore the demo house')
    expect(el.querySelector('a[href^="https://github.com/Runewatt/Runewatt"]')).not.toBeNull()
  })
})
