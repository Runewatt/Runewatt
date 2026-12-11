import { shallowRef } from 'vue'
import { ICONS } from '@/components/icons'
// The icons the app and the bundled plugins name themselves (scripts/icons.py), so they draw
// before the whole catalog has loaded.
import core from './mdi-core.json'
import brandCore from './si-core.json'
import lucideCore from './lucide-core.json'

export interface Glyph { path: string; keywords?: string[] }
export interface IconSet { namespace: string; name: string; icons: Record<string, Glyph>; stroke?: boolean }
export const customSets = shallowRef<IconSet[]>([])
export const mdi = shallowRef<Record<string, Glyph>>(core)
export const brands = shallowRef<Record<string, Glyph>>(brandCore)
export const lucide = shallowRef<Record<string, Glyph>>(lucideCore)
const rune: IconSet = { namespace: 'rune', name: 'Runewatt', stroke: true, icons: Object.fromEntries(Object.entries(ICONS).map(([name, path]) => [name, { path }])) }
let loading: Promise<void> | undefined
export function loadMdi() {
  return loading ??= import('./mdi.json?raw').then(data => { mdi.value = JSON.parse(data.default) as Record<string, Glyph> }).catch(e => { loading = undefined; throw e })
}
const loaders: Record<string, () => Promise<{ default: string }>> = {
  si: () => import('./si.json?raw'),
  lucide: () => import('./lucide.json?raw'),
}
const pending: Record<string, Promise<void> | undefined> = {}
export function loadIconSet(namespace: string): Promise<void> {
  if (namespace === 'mdi') return loadMdi()
  const loader = Object.hasOwn(loaders, namespace) ? loaders[namespace] : undefined
  if (!loader) return Promise.resolve()
  return pending[namespace] ??= loader().then(data => {
    const target = namespace === 'si' ? brands : lucide
    target.value = JSON.parse(data.default) as Record<string, Glyph>
  }).catch(e => { delete pending[namespace]; throw e })
}
export const loadCatalogs = () => Promise.all(['mdi', 'si', 'lucide'].map(loadIconSet))
export function sets(): IconSet[] {
  return [
    { namespace: 'mdi', name: 'Material Design', icons: mdi.value },
    { namespace: 'si', name: 'Simple Icons', icons: brands.value },
    { namespace: 'lucide', name: 'Lucide', icons: lucide.value, stroke: true },
    rune, ...customSets.value,
  ]
}
export function resolveIcon(name: string) {
  // Bare names in existing UI code are backwards-compatible rune names.
  const [namespace, key] = name.includes(':') ? name.split(':') : ['rune', name]
  const set = sets().find(s => s.namespace === namespace)
  const glyph = key && set && Object.hasOwn(set.icons, key) ? set.icons[key] : undefined
  return { path: glyph?.path ?? ICONS['dot'], stroke: glyph ? !!set?.stroke : true, missing: !glyph }
}
const slug = /^[a-z][a-z0-9-]{0,47}$/
const path = /^[Mm][MmZzLlHhVvCcSsQqTtAaEe0-9+.,\s-]+$/
export function validateSet(value: unknown): IconSet {
  if (!value || typeof value !== 'object') throw Error('Choose an icon-set JSON file.')
  const s = value as Record<string, unknown>
  if (typeof s.namespace !== 'string' || !slug.test(s.namespace) || ['mdi', 'rune', 'si', 'lucide', 'constructor', 'prototype', '__proto__'].includes(s.namespace)) throw Error('Use a unique namespace: lowercase letters, numbers and hyphens. mdi, rune, si and lucide are reserved.')
  if (typeof s.name !== 'string' || !s.name.trim() || s.name.length > 80) throw Error('Give the set a name (up to 80 characters).')
  if (!s.icons || typeof s.icons !== 'object' || Array.isArray(s.icons)) throw Error('The set must contain an icons object.')
  const entries = Object.entries(s.icons)
  if (!entries.length || entries.length > 2000 || JSON.stringify(s).length > 500_000) throw Error('Sets must contain 1–2,000 icons and be under 500 KB.')
  const icons: Record<string, Glyph> = Object.create(null)
  for (const [name, raw] of entries) {
    if (!slug.test(name) || ['constructor', 'prototype'].includes(name)) throw Error(`Invalid icon name: ${name}`)
    const g = raw as Glyph
    if (!g || typeof g.path !== 'string' || g.path.length > 16000 || !path.test(g.path)) throw Error(`${name}: expected SVG path data, not SVG markup or a URL.`)
    if (g.keywords !== undefined && (!Array.isArray(g.keywords) || g.keywords.length > 20 || g.keywords.some(k => typeof k !== 'string' || k.length > 80))) throw Error(`${name}: invalid search keywords.`)
    icons[name] = { path: g.path, keywords: g.keywords ?? [] }
  }
  return { namespace: s.namespace, name: s.name.trim(), icons, stroke: s.stroke === true }
}
