import { afterEach, describe, expect, it, vi } from 'vitest'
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
  vi.restoreAllMocks()
})

describe('plugins page', () => {
  it('opens the selected plugin logs in a full-screen viewer and returns to its card', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div'); document.body.append(el)
    app = createApp({ template: '<RouterView />' }).use(createPinia()).use(router)
    await useHass().connectDemo(); await router.push('/plugins'); app.mount(el)
    await until(() => usePlugins().installed.length > 0 && !!el.querySelector('.installed .inst'))
    const card = el.querySelector('.installed .inst')!
    const logs = [...card.querySelectorAll<HTMLButtonElement>('button')].find(b => b.textContent === 'Logs')!
    logs.focus(); logs.click()
    await until(() => !!document.querySelector('.panel.fullscreen .log-viewer'))
    expect(document.querySelector('#plugin-log-title')?.textContent).toContain(card.querySelector('.pname')!.textContent)
    expect(document.querySelector('input[type="search"]')).not.toBeNull()
    document.querySelector<HTMLButtonElement>('[aria-label="Close logs"]')!.click()
    await until(() => !document.querySelector('.panel.fullscreen'))
    expect(document.activeElement).toBe(logs)
  })

  it('moves installation straight into setup and ignores late results after closing the sheet', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div'); document.body.appendChild(el)
    app = createApp({ template: '<RouterView />' }).use(createPinia()).use(router)
    await useHass().connectDemo(); await router.push('/plugins?browse'); app.mount(el)
    await until(() => usePlugins().results.length > 0)
    const plugins = usePlugins()
    const available = plugins.results.find(p => !plugins.installed.some(i => i.id === p.id) && p.kind !== 'theme')!
    const plugin = { ...available, setup: { instructions: 'Enter the bridge address.', status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'example.test' }, config_schema: { type: 'object', properties: { host: { type: 'string' } } } }
    vi.spyOn(plugins, 'prepare').mockResolvedValue({ plugin, diff: null })
    vi.spyOn(plugins, 'install').mockImplementation(async () => {
      plugins.installed.push({ ...plugins.installed[0]!, ...plugin, plugin_id: plugin.id, config: {} }); return true
    })
    await router.push(`/plugins?plugin=${plugin.id}`)
    await until(() => !!document.getElementById(`feature-plugin-${plugin.id}`))
    const ack = document.querySelector<HTMLInputElement>('.foot .ack input'); if (ack) { ack.click(); await wait(20) }
    document.querySelector<HTMLButtonElement>('.foot .btn-primary')!.click()
    await until(() => !!document.querySelector('[data-testid="plugin-setup"]'))
    expect(document.querySelector('[data-testid="cfg-host"]')).not.toBeNull()
    expect(document.querySelector('[data-testid="plugin-setup"]')?.textContent).not.toContain('Connected')
    // The asynchronous install must not reopen a sheet the person has dismissed.
    await router.push('/plugins?browse')
    await until(() => !document.getElementById(`feature-plugin-${plugin.id}`))
    let finish!: (value: boolean) => void
    vi.mocked(plugins.install).mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    plugins.installed = plugins.installed.filter(p => p.id !== plugin.id)
    await router.push(`/plugins?plugin=${plugin.id}`)
    await until(() => !!document.getElementById(`feature-plugin-${plugin.id}`) && !!document.querySelector('.foot .btn-primary'))
    const secondAck = document.querySelector<HTMLInputElement>('.foot .ack input'); if (secondAck) { secondAck.click(); await wait(20) }
    document.querySelector<HTMLButtonElement>('.foot .btn-primary')!.click()
    await router.push('/plugins?network'); finish(true); await wait(30)
    expect(document.querySelector('[data-testid="plugin-setup"]')).toBeNull()
  })
  it('follows same-page links to tabs and the exact plugin without installing it', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ template: '<RouterView />' }).use(createPinia()).use(router)
    await useHass().connectDemo()
    await router.push('/plugins?browse')
    app.mount(el)
    await until(() => usePlugins().results.length > 0)
    expect(el.querySelector('#tab-browse')?.getAttribute('aria-selected')).toBe('true')
    await router.push('/plugins?network')
    await until(() => !!el.querySelector('#network-panel'))
    expect(el.querySelector('#tab-network')?.getAttribute('aria-selected')).toBe('true')
    const plugins = usePlugins()
    const install = vi.spyOn(plugins, 'install')
    const existing = plugins.installed[0]!
    await router.push(`/plugins?plugin=${existing.id}`)
    await until(() => !!document.getElementById(`feature-plugin-${existing.id}`))
    const available = plugins.results.find(p => !plugins.installed.some(i => i.id === p.id))!
    await router.push(`/plugins?plugin=${available.id}`)
    await until(() => !!document.getElementById(`feature-plugin-${available.id}`))
    expect(document.getElementById(`feature-plugin-${existing.id}`)).toBeNull()
    expect(install).not.toHaveBeenCalled()
    await router.push('/plugins?browse=theme')
    await until(() => document.getElementById(`feature-plugin-${available.id}`) === null)
    expect(el.querySelector('#tab-browse')?.getAttribute('aria-selected')).toBe('true')
    expect([...el.querySelectorAll('.catalog .entry')].every(e => e.classList.contains('theme'))).toBe(true)
    // A slow catalog inspection must not reopen a sheet after leaving its link.
    let finish!: (value: Awaited<ReturnType<typeof plugins.prepare>>) => void
    const prepare = vi.spyOn(plugins, 'prepare').mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    await router.push(`/plugins?plugin=${available.id}`)
    await until(() => prepare.mock.calls.length > 0)
    await router.push('/plugins?network')
    finish({ plugin: available, diff: null })
    await wait(30)
    expect(document.getElementById(`feature-plugin-${available.id}`)).toBeNull()
  })

  it('keeps CPU percentages proportional, links entities, and separates themes', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ template: '<RouterView />' })
    app.use(createPinia()).use(router)
    await useHass().connectDemo()
    await router.push('/plugins')
    app.mount(el)
    await until(() => usePlugins().installed.length > 0)
    const plugins = usePlugins()
    const p = plugins.installed.find((p) => p.kind !== 'theme')!
    p.resources.cpu_pct = 48
    await wait(30)
    expect([...el.querySelectorAll<HTMLElement>('.meter .bar > span')].some((s) => s.style.width === '48%')).toBe(true)
    expect(el.querySelector<HTMLAnchorElement>('.entity-count')?.getAttribute('href')).toContain('plugin=')
    // Installed theme packs are under Installed › Themes.
    const names = () => [...el.querySelectorAll('.installed .inst .pname')].map((h) => h.textContent)
    const themes = plugins.installed.filter((p) => p.kind === 'theme' || p.category === 'theme').map((p) => p.name)
    expect(themes.length).toBeGreaterThan(0)
    expect(names().some((n) => themes.includes(n!))).toBe(false)
    el.querySelector<HTMLButtonElement>('[data-testid="installed-themes"]')!.click()
    await wait(30)
    expect(names()).toEqual(themes)
    expect(el.querySelector('#tab-themes')).toBeNull()
    // Browsing the catalog: plugins, or theme packs.
    el.querySelector<HTMLButtonElement>('#tab-browse')!.click()
    await wait(30)
    expect(el.querySelector('.catalog .entry.theme')).toBeNull()
    el.querySelector<HTMLButtonElement>('[data-testid="browse-themes"]')!.click()
    await wait(30)
    expect([...el.querySelectorAll('.catalog .entry')].every((e) => e.classList.contains('theme'))).toBe(true)
  })

  it('names the devices found on the network, and suggests catalog plugins for the rest', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ template: '<RouterView />' })
    app.use(createPinia()).use(router)
    await useHass().connectDemo()
    await router.push('/plugins')
    app.mount(el)
    await until(() => !!el.querySelector('[data-testid="found-devices"]'))
    const lines = [...el.querySelectorAll('[data-testid="found-devices"]')].map((p) => p.textContent)
    expect(lines.some((l) => l!.includes('Hue Bridge - 1A2B3C'))).toBe(true)
    el.querySelector<HTMLButtonElement>('#tab-browse')!.click()
    await wait(30)
    const found = el.querySelector('[data-testid="found-nearby"]')!
    // Installed plugins aren't suggested again.
    expect([...found.querySelectorAll('.found-item b')].map((b) => b.textContent)).toEqual(['Everything bridge'])
    expect(found.textContent).toContain('Mosquitto on nas')
    // Turned off on the server: no section.
    usePlugins().discovered = { enabled: false, scanning: false, scanned_at: null, found: [] }
    await wait(30)
    expect(el.querySelector('[data-testid="found-nearby"]')).toBeNull()
  })

  it('searches what is installed', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ template: '<RouterView />' })
    app.use(createPinia()).use(router)
    await useHass().connectDemo()
    await router.push('/plugins')
    app.mount(el)
    await until(() => el.querySelectorAll('.installed .inst').length > 1)
    const box = el.querySelector<HTMLInputElement>('[data-testid="plugin-search"]')!
    box.value = 'hue'
    box.dispatchEvent(new Event('input'))
    await wait(30)
    expect([...el.querySelectorAll('.installed .inst .pname')].map((h) => h.textContent)).toEqual(['Philips Hue'])
    box.value = 'nothing like this'
    box.dispatchEvent(new Event('input'))
    await wait(30)
    expect(el.querySelector('.installed .inst')).toBeNull()
    await until(() => !!el.querySelector('.installed .none'))
    expect(el.querySelector('.installed .none')!.textContent).toContain('Nothing installed matches')
  })

  it('keeps one search across installed and catalog tabs with matching counts and empty states', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/plugins', component: PluginsView }] })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ template: '<RouterView />' }).use(createPinia()).use(router)
    await useHass().connectDemo()
    await router.push('/plugins')
    app.mount(el)
    const plugins = usePlugins()
    await until(() => plugins.results.length > 0 && plugins.installed.length > 0)
    const base = plugins.installed.find(p => p.kind !== 'theme')!
    const installed = { ...base, id: 'test.installed', plugin_id: 'test.installed', name: 'Installed panel', summary: 'Garden controls', tags: ['orchid'], ref: 'test:installed' }
    const available = { ...installed, id: 'test.available', name: 'Available panel', ref: 'test:available' }
    const theme = { ...installed, id: 'test.theme', plugin_id: 'test.theme', name: 'Garden palette', kind: 'theme' as const, category: 'theme' as const, ref: 'test:theme' }
    plugins.installed = [installed, theme]
    plugins.results = [installed, available, theme, { ...available, id: 'test.other', ref: 'test:other', tags: [], summary: 'Unrelated' }]
    const search = vi.spyOn(plugins, 'search')
    const box = el.querySelector<HTMLInputElement>('[data-testid="plugin-search"]')!
    box.value = ' ORCHID   garden '
    box.dispatchEvent(new Event('input'))
    await wait(20)
    const count = (selector: string) => el.querySelector(`${selector} .count`)?.textContent
    expect(count('#tab-installed')).toBe('2')
    expect(count('[data-testid="installed-plugins"]')).toBe('1')
    expect(count('[data-testid="installed-themes"]')).toBe('1')
    expect(count('#tab-browse')).toBe('3')
    expect([...el.querySelectorAll('.installed .pname')].map(n => n.textContent)).toEqual(['Installed panel'])
    el.querySelector<HTMLButtonElement>('#tab-browse')!.click()
    await wait(20)
    expect(count('[data-testid="browse-plugins"]')).toBe('2')
    expect(count('[data-testid="browse-themes"]')).toBe('1')
    expect([...el.querySelectorAll('.catalog .pname')].map(n => n.textContent)).toEqual(['Installed panel', 'Available panel'])
    expect(el.querySelector('[data-testid="found-nearby"]')).toBeNull()
    el.querySelector<HTMLButtonElement>('[data-testid="browse-themes"]')!.click()
    await wait(20)
    expect([...el.querySelectorAll('.catalog .pname')].map(n => n.textContent)).toEqual(['Garden palette'])
    // Back on Installed, it stays on theme packs, as Browse was.
    el.querySelector<HTMLButtonElement>('#tab-installed')!.click()
    await wait(20)
    expect([...el.querySelectorAll('.installed .pname')].map(n => n.textContent)).toEqual(['Garden palette'])
    el.querySelector<HTMLButtonElement>('[data-testid="installed-plugins"]')!.click()
    await wait(20)
    expect(box.value).toBe(' ORCHID   garden ')
    await wait(200)
    expect(search).not.toHaveBeenCalled() // local catalog matching cannot race server queries
    box.value = 'no such device'; box.dispatchEvent(new Event('input'))
    await wait(20)
    for (const selector of ['#tab-installed', '[data-testid="installed-plugins"]', '[data-testid="installed-themes"]', '#tab-browse', '[data-testid="browse-plugins"]', '[data-testid="browse-themes"]']) expect(count(selector)).toBe('0')
    expect(el.querySelector('.installed .none')?.textContent).toContain('Nothing installed matches')
    el.querySelector<HTMLButtonElement>('#tab-browse')!.click()
    await wait(20)
    expect(el.querySelector('.catalog .entry')).toBeNull()
    expect(el.querySelector('.catalog .none')?.textContent).toContain('no such device')
    box.value = ''; box.dispatchEvent(new Event('input'))
    await wait(20)
    expect(count('#tab-browse')).toBe('4')
    expect(count('[data-testid="browse-plugins"]')).toBe('3')
    expect(count('[data-testid="browse-themes"]')).toBe('1')
  })

  it('shows how the separate plugin process is doing', async () => {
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

    await until(() => !!el.querySelector('[data-testid="plugin-process"]'))
    const card = el.querySelector('[data-testid="plugin-process"]')!.textContent ?? ''
    expect(card).toContain('Together they use 156 MB of the 1,024 MB of memory they’re allowed.')
    const tiers = [...el.querySelectorAll('[data-testid="plugin-workers"] li')].map((li) => li.textContent?.replace(/\s+/g, ' ').trim())
    expect(tiers).toEqual([
      'Verified and signed plugins: 7 plugins, running for 3 h, using 118 MB.',
      'Community plugins: 1 plugin, running for 3 h, using 38 MB.',
    ])
    expect(card).toContain('Can’t open files')
    expect(card).toContain('Can’t open network connections or start programs')
    expect(card).not.toContain('off (')
  })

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
    el.querySelector<HTMLButtonElement>('[data-testid="plugin-sources"]')!.click()
    await until(() => !!document.querySelector('[data-testid="from-github"]'))
    const form = document.querySelector<HTMLFormElement>('[data-testid="from-github"]')!
    const input = form.querySelector<HTMLInputElement>('input')!
    input.value = 'https://github.com/alice/garage-door'
    input.dispatchEvent(new Event('input'))
    form.dispatchEvent(new Event('submit'))

    // The consent sheet says where it was built, then installs it; the sources sheet makes way for it.
    await until(() => !!document.querySelector('.prov .source')?.textContent?.includes('alice/garage-door'))
    expect(document.querySelector('.prov .pt')?.textContent).toContain('Built on GitHub')
    await until(() => !document.querySelector('[data-testid="sources-sheet"]'))
    const ack = document.querySelector<HTMLInputElement>('.ack input')
    if (ack) {
      ack.checked = true
      ack.dispatchEvent(new Event('change'))
    }
    await until(() => [...document.querySelectorAll<HTMLButtonElement>('.foot .btn-primary')].some((b) => !b.disabled))
    document.querySelector<HTMLButtonElement>('.foot .btn-primary')!.click()
    const plugins = usePlugins()
    await until(() => plugins.installed.some((p) => p.id === 'com.github.alice.garage-door'.replace(/-/g, '_')))
    el.querySelector<HTMLButtonElement>('[data-testid="plugin-sources"]')!.click()
    await until(() => !!document.querySelector('[data-testid="sources-sheet"]'))
    expect(document.querySelector<HTMLInputElement>('#gh-repo')!.value).toBe('')
  })

  it('updates a plugin installed from GitHub to its newer release', async () => {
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

    // The demo's Pool pump is one release behind.
    await until(() => !!el.querySelector('[data-testid="github-update"]'))
    expect(el.querySelector('[data-testid="github-update"]')!.textContent).toContain('v1.1.0 is out on github.com/sam/pool-pump')
    const btn = el.querySelector<HTMLButtonElement>('[data-testid="github-update-btn"]')!
    expect(btn.textContent).toContain('Update to v1.1.0')
    btn.click()
    // The same sheet as installing it: where it was built, then install.
    await until(() => !!document.querySelector('.prov .source')?.textContent?.includes('sam/pool-pump'))
    expect(document.querySelector('.prov .pt')?.textContent).toContain('Built on GitHub')
    const ack = document.querySelector<HTMLInputElement>('.ack input')
    if (ack) {
      ack.checked = true
      ack.dispatchEvent(new Event('change'))
    }
    await until(() => [...document.querySelectorAll<HTMLButtonElement>('.foot .btn-primary')].some((b) => !b.disabled))
    document.querySelector<HTMLButtonElement>('.foot .btn-primary')!.click()
    const plugins = usePlugins()
    await until(() => plugins.installed.some((p) => p.id === 'com.github.sam.pool_pump' && p.version === '1.1.0'))
    await until(() => !el.querySelector('[data-testid="github-update"]'), 6000)
  }, 15_000)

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
    el.querySelector<HTMLButtonElement>('[data-testid="plugin-sources"]')!.click()
    await until(() => !!document.querySelector('[data-testid="github-account"] details'))
    const box = document.querySelector<HTMLElement>('[data-testid="github-account"]')!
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

  it('keeps GitHub repositories and private registries behind Sources, listing what was added', async () => {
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
    await until(() => usePlugins().installed.length > 0)
    // Not in the page's flow any more.
    expect(document.querySelector('[data-testid="from-github"]')).toBeNull()
    expect(document.querySelector('[data-testid="registries"]')).toBeNull()

    el.querySelector<HTMLButtonElement>('[data-testid="plugin-sources"]')!.click()
    await until(() => !!document.querySelector('[data-testid="sources-sheet"]'))
    // The demo's Pool pump came from GitHub: listed with a link to its repository.
    const repoLink = [...document.querySelectorAll<HTMLAnchorElement>('[data-testid="github-installed"] a')].find((a) => a.textContent === 'github.com/sam/pool-pump')!
    expect(repoLink.getAttribute('href')).toBe('https://github.com/sam/pool-pump')

    // Registries: none yet, and the form only once asked for.
    await until(() => !!document.querySelector('[data-testid="registries"]')?.textContent?.includes('No private registries yet.'))
    const regs = document.querySelector<HTMLElement>('[data-testid="registries"]')!
    expect(regs.querySelector('form')).toBeNull()
    regs.querySelector<HTMLButtonElement>('[data-testid="registry-add"]')!.click()
    await until(() => !!regs.querySelector('form'))
    const inputs = regs.querySelectorAll<HTMLInputElement>('input')
    inputs[1]!.value = 'alice'
    inputs[1]!.dispatchEvent(new Event('input'))
    inputs[2]!.value = 'ghp_registrytoken'
    inputs[2]!.dispatchEvent(new Event('input'))
    await wait(0)
    regs.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true }))
    await until(() => !regs.querySelector('form'))
    expect(regs.querySelector('li')!.textContent).toContain('ghcr.io')
    expect(regs.textContent).not.toContain('ghp_registrytoken')
  })
})
