import { afterEach, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import DependencyLicenses from './DependencyLicenses.vue'
import inventory from '@/generated/licenses.json'

let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = ''; vi.unstubAllGlobals() })

it('filters by component and license, expands bundled notices, and handles no matches', async () => {
  const host = document.createElement('div')
  document.body.append(host)
  app = createApp(DependencyLicenses)
  app.mount(host)
  await vi.waitFor(() => expect(host.querySelectorAll('[data-testid="dependency"]').length).toBe(inventory.packages.length))
  expect(host.querySelector('pre')).toBeNull()
  const search = host.querySelector<HTMLInputElement>('input')!
  const group = host.querySelector<HTMLSelectElement>('select')!
  group.value = 'web'
  group.dispatchEvent(new Event('change'))
  search.value = 'vue MIT'
  search.dispatchEvent(new Event('input'))
  await nextTick()
  const rows = [...host.querySelectorAll('[data-testid="dependency"]')]
  expect(rows.length).toBeGreaterThan(0)
  expect(rows.every(row => row.textContent?.toLowerCase().includes('vue') && row.textContent.includes('MIT'))).toBe(true)
  const details = rows[0]!.querySelector('details')!
  details.open = true
  details.dispatchEvent(new Event('toggle'))
  await nextTick()
  expect(details.querySelector('pre')?.textContent).toContain('Permission is hereby granted')
  expect(details.querySelector<HTMLAnchorElement>('.references a:not(.homepage)')?.href).toBe('https://spdx.org/licenses/MIT.html')
  search.value = 'no-such-package-123'
  search.dispatchEvent(new Event('input'))
  await nextTick()
  expect(host.querySelectorAll('[data-testid="dependency"]')).toHaveLength(0)
  expect(host.textContent).toContain('No dependencies match')
})

it('ships uniquely identified packages and valid local license references including fonts and maps', () => {
  expect(new Set(inventory.packages.map(p => p.id)).size).toBe(inventory.packages.length)
  for (const p of inventory.packages) {
    expect(p.name).toBeTruthy()
    expect(p.version).toBeTruthy()
    expect(p.texts.every(id => !!inventory.texts[id])).toBe(true)
  }
  expect(inventory.packages.some(p => p.name === 'Natural Earth' && p.groups.includes('data'))).toBe(true)
  expect(inventory.packages.some(p => p.name === '@fontsource/atkinson-hyperlegible' && p.texts.length)).toBe(true)
  expect(inventory.packages.some(p => p.name === 'tokio' && p.groups.includes('server'))).toBe(true)
})

it('lays out the full known list from the start and restores it after filtering', async () => {
  const host = document.createElement('div')
  document.body.append(host)
  app = createApp(DependencyLicenses)
  app.mount(host)
  await vi.waitFor(() => expect(host.querySelectorAll('[data-testid="dependency"]')).toHaveLength(inventory.packages.length))
  const input = host.querySelector('input')!
  input.value = 'leaflet'
  input.dispatchEvent(new Event('input'))
  await nextTick()
  expect(host.querySelectorAll('[data-testid="dependency"]')).toHaveLength(1)
  input.value = ''
  input.dispatchEvent(new Event('input'))
  await nextTick()
  expect(host.querySelectorAll('[data-testid="dependency"]')).toHaveLength(inventory.packages.length)
  expect(host.textContent).not.toContain('Show 50 more')
})
