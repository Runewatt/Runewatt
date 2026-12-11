import { afterEach, expect, it } from 'vitest'
import { customSets, loadMdi, loadCatalogs, mdi, brands, lucide, resolveIcon, validateSet } from './catalog'
import { iconFor } from '@/utils/entity'
import type { HassEntity } from '@/ha/types'

const sample = () => ({ namespace: 'garden', name: 'Garden', icons: { leaf: { path: 'M0 0L24 24Z', keywords: ['plant'] } } })
afterEach(() => { customSets.value = [] })
it('loads bundled MDI names, aliases and paths, and keeps rune compatibility', async () => {
  await loadMdi()
  expect(Object.keys(mdi.value).length).toBeGreaterThan(7000)
  expect(resolveIcon('mdi:bed')).toMatchObject({ stroke: false, missing: false })
  expect(resolveIcon('rune:home')).toEqual(resolveIcon('home'))
  expect(resolveIcon('unknown:bed').missing).toBe(true)
  // Parsing the whole 3 MB catalog is slow on a busy machine.
}, 30_000)
it('validates namespaces and rejects active content and external resources', () => {
  customSets.value = [validateSet(sample())]
  expect(resolveIcon('garden:leaf')).toMatchObject({ path: 'M0 0L24 24Z', missing: false })
  for (const namespace of ['mdi', 'rune', 'si', 'lucide', '__proto__', 'constructor', '../test', 'Bad Name']) expect(() => validateSet({ ...sample(), namespace })).toThrow()
  for (const path of ['<svg onload="evil()">', 'https://example.com/icon.svg', 'M0 0<script>', '']) expect(() => validateSet({ ...sample(), icons: { leaf: { path } } })).toThrow()
  expect(() => validateSet({ ...sample(), icons: {} })).toThrow()
  expect(() => validateSet({ ...sample(), icons: { leaf: { path: 'M0 0', keywords: [42] } } })).toThrow()
})
it('loads offline brands and device shapes without admitting restricted upstream entries', async () => {
  await loadCatalogs()
  expect(Object.keys(brands.value).length).toBeGreaterThan(3000)
  expect(Object.keys(lucide.value).length).toBeGreaterThan(1500)
  for (const name of ['si:hp', 'si:playstation5', 'si:apple', 'lucide:smartphone', 'lucide:printer']) {
    expect(resolveIcon(name).missing, name).toBe(false)
  }
  expect(resolveIcon('lucide:smartphone').stroke).toBe(true)
  expect(resolveIcon('si:hp').stroke).toBe(false)
  expect(resolveIcon('si:constructor').missing).toBe(true)
  expect(resolveIcon('si:30secondsofcode').missing).toBe(true) // CC-BY, excluded by the generator
  // Upstream uses both space-separated and comma-separated polyline coordinates.
  expect(lucide.value.inbox!.path).toContain('M22 12 L16 12 L14 15 L10 15 L8 12 L2 12')
  expect(lucide.value.mailbox!.path).toContain('M15 9 L18 9 L18 11')
}, 30_000)
it('uses saved namespaces and defaults entities to MDI', () => {
  const entity = { entity_id: 'light.desk', state: 'on', attributes: {} } as HassEntity
  expect(iconFor(entity)).toBe('mdi:lightbulb')
  entity.attributes.icon = 'garden:leaf'
  expect(iconFor(entity)).toBe('garden:leaf')
})
