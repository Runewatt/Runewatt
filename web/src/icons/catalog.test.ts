import { afterEach, expect, it } from 'vitest'
import { customSets, loadMdi, mdi, resolveIcon, validateSet } from './catalog'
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
  for (const namespace of ['mdi', 'rune', '__proto__', 'constructor', '../test', 'Bad Name']) expect(() => validateSet({ ...sample(), namespace })).toThrow()
  for (const path of ['<svg onload="evil()">', 'https://example.com/icon.svg', 'M0 0<script>', '']) expect(() => validateSet({ ...sample(), icons: { leaf: { path } } })).toThrow()
  expect(() => validateSet({ ...sample(), icons: {} })).toThrow()
  expect(() => validateSet({ ...sample(), icons: { leaf: { path: 'M0 0', keywords: [42] } } })).toThrow()
})
it('uses saved namespaces and defaults entities to MDI', () => {
  const entity = { entity_id: 'light.desk', state: 'on', attributes: {} } as HassEntity
  expect(iconFor(entity)).toBe('mdi:lightbulb')
  entity.attributes.icon = 'garden:leaf'
  expect(iconFor(entity)).toBe('garden:leaf')
})
