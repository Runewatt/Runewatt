import { afterEach, describe, expect, it } from 'vitest'
import { createApp, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import PluginsView from './PluginsView.vue'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

async function until(cond: () => boolean, ms = 4000) {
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

describe('plugins page', () => {
  it('installs a plugin from a GitHub repository', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ template: '<RouterView />' })
    app.use(createPinia())
    app.use(router)
    await useHass().connectDemo()
    await router.push('/plugins')
    app.mount(el)
    await router.isReady()

    el.querySelector<HTMLButtonElement>('#tab-browse')!.click()
    const form = el.querySelector<HTMLFormElement>('[data-testid="from-github"]')!
    const input = form.querySelector<HTMLInputElement>('input')!
    input.value = 'https://github.com/alice/garage-door'
    input.dispatchEvent(new Event('input'))
    form.dispatchEvent(new Event('submit'))

    // The consent sheet says where it was built, then installs it.
    await until(() => !!document.body.textContent?.includes('Built by github.com/alice/garage-door'))
    const ack = document.querySelector<HTMLInputElement>('.ack input')
    if (ack) {
      ack.checked = true
      ack.dispatchEvent(new Event('change'))
    }
    await until(() => [...document.querySelectorAll<HTMLButtonElement>('.foot .btn-primary')].some((b) => !b.disabled))
    document.querySelector<HTMLButtonElement>('.foot .btn-primary')!.click()
    const plugins = usePlugins()
    await until(() => plugins.installed.some((p) => p.id === 'com.github.alice.garage-door'.replace(/-/g, '_')))
    expect(input.value).toBe('')
  })

  it('signs in to GitHub for private repositories and out again', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ template: '<RouterView />' })
    app.use(createPinia())
    app.use(router)
    await useHass().connectDemo()
    await router.push('/plugins')
    app.mount(el)
    await router.isReady()

    el.querySelector<HTMLButtonElement>('#tab-browse')!.click()
    await until(() => !!el.querySelector('[data-testid="github-account"] details'))
    const box = el.querySelector<HTMLElement>('[data-testid="github-account"]')!
    const tokenInput = box.querySelector<HTMLInputElement>('input[type="password"]')!
    tokenInput.value = 'github_pat_0123456789abcdefghij'
    tokenInput.dispatchEvent(new Event('input'))
    await wait(0)
    box.querySelector<HTMLButtonElement>('button')!.click()
    await until(() => !!box.textContent?.includes('signed in to GitHub as demo-user'))
    expect(box.querySelector('input[type="password"]')).toBeNull()

    box.querySelector<HTMLButtonElement>('.gh-link')!.click()
    await until(() => !!box.querySelector('details'))
  })
})
