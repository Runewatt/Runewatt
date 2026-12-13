import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { beforeEach, describe, expect, it } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { useDashboards } from './store'
import { validateDashboard } from './model'
import type { Dashboard } from './types'
import packsJson from './demo/packs.json'

const packs = packsJson as unknown as { themes: unknown[]; app_themes: unknown[]; templates: unknown[] }[]

const dash = (): Dashboard => ({
  format: 1,
  id: 'test',
  title: 'Test',
  sections: [
    { id: 'a', title: 'A', columns: 6, cards: [{ id: 'c1', type: 'tile', entity: 'light.one' }, { id: 'c2', type: 'tile', entity: 'light.two' }] },
    { id: 'b', title: 'B', columns: 6, cards: [] },
  ],
})

describe('dashboard editor', () => {
  beforeEach(() => setActivePinia(createPinia()))

  it('edits a draft with undo and redo, leaving the stored dashboard alone', () => {
    const s = useDashboards()
    s.stored = dash()
    s.beginEdit()
    expect(s.editing).toBe(true)
    s.upsertCard('b', { id: '', type: 'toggle', entity: 'switch.coffee' })
    expect(s.draft!.sections[1]!.cards[0]!.id).toBe('card-1')
    s.moveCard('a', 'c2', 'a', 0)
    expect(s.draft!.sections[0]!.cards.map((c) => c.id)).toEqual(['c2', 'c1'])
    s.moveCard('a', 'c1', 'b', 0)
    expect(s.draft!.sections[1]!.cards.map((c) => c.id)).toEqual(['c1', 'card-1'])
    s.resizeCard('b', 'c1', 1, 1)
    s.resizeCard('b', 'c1', 20, 20)
    expect([s.draft!.sections[1]!.cards[0]!.w, s.draft!.sections[1]!.cards[0]!.h]).toEqual([12, 6])
    s.addSection('Garden')
    expect(s.draft!.sections[2]!.id).toBe('garden-1')
    s.moveSection('garden-1', -2)
    expect(s.draft!.sections[0]!.title).toBe('Garden')
    expect(validateDashboard(s.draft).ok).toBe(true)
    // Undo everything, step by step, then redo one.
    while (s.canUndo) s.undo()
    expect(s.draft).toEqual(dash())
    s.redo()
    expect(s.draft!.sections[1]!.cards.length).toBe(1)
    // The stored dashboard was never touched; cancel discards the draft.
    expect(s.stored).toEqual(dash())
    s.cancelEdit()
    expect(s.editing).toBe(false)
    expect(s.current).toEqual(dash())
  })

  it('moves a card from the keyboard, one place at a time and across sections', () => {
    const s = useDashboards()
    s.stored = dash()
    s.beginEdit()
    const ids = () => s.draft!.sections.map((x) => x.cards.map((c) => c.id))
    expect(s.stepCard('a', 'c1', 1)).toMatchObject({ section: { id: 'a' }, index: 1 })
    expect(ids()).toEqual([['c2', 'c1'], []])
    // Past the end of a section, into the start of the next one.
    expect(s.stepCard('a', 'c1', 1)).toMatchObject({ section: { id: 'b' }, index: 0 })
    expect(ids()).toEqual([['c2'], ['c1']])
    // Nowhere further to go: nothing changes, and no undo step is recorded.
    expect(s.stepCard('b', 'c1', 1)).toBeNull()
    expect(s.stepCard('a', 'c2', -Infinity)).toBeNull()
    s.undo()
    expect(ids()).toEqual([['c2', 'c1'], []])
    s.redo()
    // Back before the start of a section, onto the end of the one before.
    expect(s.stepCard('b', 'c1', -1)).toMatchObject({ section: { id: 'a' }, index: 1 })
    expect(s.stepCard('a', 'c1', -Infinity)).toMatchObject({ index: 0 })
    expect(ids()).toEqual([['c1', 'c2'], []])
    s.undo()
    expect(ids()).toEqual([['c2', 'c1'], []])
  })

  it('sets and clears the dashboard theme as an undoable step', () => {
    const s = useDashboards()
    s.stored = dash()
    s.beginEdit()
    s.setTheme('pack:runewatt.theme_linen/linen')
    expect(s.draft!.theme).toBe('pack:runewatt.theme_linen/linen')
    s.setTheme(null)
    expect('theme' in s.draft!).toBe(false)
    s.undo()
    expect(s.draft!.theme).toBe('pack:runewatt.theme_linen/linen')
  })

  it('refuses a malformed asset reference without fetching', () => {
    const s = useDashboards()
    expect(s.resolveAsset('https://evil.example/x.png')).toBeNull()
    expect(s.resolveAsset('asset:../../x')).toBeNull()
  })
})

// The demo mock ships a copy of the official theme packs (scripts/sync-demo-packs.py).
const realThemes = import.meta.glob('../../../plugins/themes/*/pkg/themes/*.json', { eager: true, import: 'default' })
const realAppThemes = import.meta.glob('../../../plugins/themes/*/pkg/app-themes/*.json', { eager: true, import: 'default' })
const realManifests = import.meta.glob('../../../plugins/themes/*/pkg/runewatt-plugin.json', { eager: true, import: 'default' })
const realTemplates = import.meta.glob('../../../plugins/themes/*/pkg/templates/*.json', { eager: true, import: 'default' })
describe('demo theme packs', () => {
  it('match the real packs in plugins/themes (run scripts/sync-demo-packs.py if this fails)', () => {
    const demoThemes = packs.flatMap((p) => p.themes)
    const demoTemplates = packs.flatMap((p) => p.templates)
    const demoAppThemes = packs.flatMap((p) => p.app_themes)
    const sortById = (a: unknown, b: unknown) => String((a as { id: string }).id).localeCompare(String((b as { id: string }).id))
    expect([...demoThemes].sort(sortById)).toEqual(Object.values(realThemes).sort(sortById))
    expect([...demoTemplates].sort(sortById)).toEqual(Object.values(realTemplates).sort(sortById))
    expect([...demoAppThemes].sort(sortById)).toEqual(Object.values(realAppThemes).sort(sortById))
  })

  it('carry the real packs’ fonts', () => {
    type Declared = { family: string; files: { path: string; weight?: number | number[]; style?: string }[] }
    const want = Object.entries(realManifests).flatMap(([path, m]) =>
      ((m as { fonts?: Declared[] }).fonts ?? []).flatMap((fam) =>
        fam.files.map((f) => {
          const bytes = readFileSync(new URL(path.replace('runewatt-plugin.json', f.path), import.meta.url))
          const weight = Array.isArray(f.weight) ? f.weight.join(' ') : String(f.weight ?? 400)
          return { family: fam.family, weight, style: f.style ?? 'normal', font_id: createHash('sha256').update(bytes).digest('hex') }
        }),
      ),
    )
    const demo = (packsJson as unknown as { fonts?: Record<string, unknown>[] }[]).flatMap((p) => (p.fonts ?? []).map(({ file: _file, ...f }) => f))
    expect(want.length).toBeGreaterThan(0)
    const byId = (a: Record<string, unknown>, b: Record<string, unknown>) => String(a.font_id).localeCompare(String(b.font_id))
    expect(demo.sort(byId)).toEqual(want.sort(byId))
  })
})
