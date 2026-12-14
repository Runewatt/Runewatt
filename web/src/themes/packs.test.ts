import { describe, expect, it } from 'vitest'
import { BUILTIN_THEMES } from './builtin'
import { themeFamilies } from './families'
import { MOVED_THEMES } from './moved'
import { auditTheme, validateTheme, EXTRA_TOKEN_KEYS, TOKEN_KEYS, type Theme } from './schema'
import { themeVars } from './apply'

// The official theme packs' app themes (plugins/themes/*/pkg/app-themes), held to the same
// rules as the built-in themes. The server checks them again when a pack is installed.
const files = import.meta.glob('../../../plugins/themes/*/pkg/app-themes/*.json', { eager: true, import: 'default' })
const manifests = import.meta.glob('../../../plugins/themes/*/pkg/runewatt-plugin.json', { eager: true, import: 'default' }) as Record<string, { id: string; name: string; app_themes?: string[] }>
const packDir = (path: string) => path.split('/plugins/themes/')[1]!.split('/')[0]!
// The server swaps a pack texture's path for the stored image's id when it installs the pack.
const installed = (raw: unknown) => {
  const t = raw as { texture?: { image?: string } }
  return t.texture?.image?.startsWith('assets/') ? { ...t, texture: { ...t.texture, image: `asset:${'0'.repeat(64)}` } } : raw
}
const PACK_THEMES = Object.entries(files).map(([path, raw]) => {
  const r = validateTheme(installed(raw))
  if (!r.ok) throw new Error(`${path}: ${r.errors.join('; ')}`)
  return { dir: packDir(path), theme: r.theme }
})
const manifestOf = (dir: string) => Object.entries(manifests).find(([path]) => packDir(path) === dir)?.[1]

describe('official app-theme packs', () => {
  it('ship every moved style and only fresh ids', () => {
    expect(PACK_THEMES.length).toBeGreaterThanOrEqual(Object.keys(MOVED_THEMES).length)
    const ids = PACK_THEMES.map((p) => p.theme.id)
    expect(new Set(ids).size).toBe(ids.length)
    for (const id of ids) expect(BUILTIN_THEMES.some((b) => b.id === id), id).toBe(false)
  })

  for (const { dir, theme: t } of PACK_THEMES) {
    it(`${t.name} (${dir}) passes every WCAG AA contrast check and defines every token`, () => {
      const failing = auditTheme(t).filter((row) => !row.pass)
      expect(failing.map((f) => `${f.fg} on ${f.bg}: ${f.ratio?.toFixed(2)} < ${f.min}`)).toEqual([])
      for (const k of [...TOKEN_KEYS, ...EXTRA_TOKEN_KEYS]) expect(t.tokens[k], k).toBeTruthy()
      expect(t.description?.length).toBeGreaterThan(10)
      for (const v of Object.values(themeVars(t))) expect(v, t.id).not.toMatch(/url\(|@import|expression\(|[{};]/)
      expect(manifestOf(dir)?.app_themes, dir).toContain(`app-themes/${t.id}.json`)
    })
  }

  it('keep each moved style under its old id, scheme and name, in the pack the app installs', () => {
    for (const [id, moved] of Object.entries(MOVED_THEMES)) {
      const found = PACK_THEMES.find((p) => p.theme.id === id)
      expect(found, id).toBeTruthy()
      expect([found!.theme.scheme, found!.theme.name]).toEqual([moved.scheme, moved.name])
      expect(manifestOf(found!.dir)?.id).toBe(moved.pack)
      // Its stand-in is built in and of the same scheme, so the slot never flips light/dark.
      expect(BUILTIN_THEMES.find((b) => b.id === moved.fallback)?.scheme, id).toBe(moved.scheme)
    }
  })

  it('moved styles differ in structure, not only color, and stay their own families', () => {
    const styles: Theme[] = Object.keys(MOVED_THEMES).map((id) => PACK_THEMES.find((p) => p.theme.id === id)!.theme)
    const looks = new Set(styles.map((t) => JSON.stringify([t.font, t.headings, t.effects?.border, t.effects?.corners, t.effects?.shadow, t.backdrop?.pattern])))
    expect(looks.size).toBe(styles.length)
    const families = themeFamilies([...BUILTIN_THEMES, ...styles])
    for (const t of styles) expect(families.find((f) => f.id === t.id)?.palettes.map((p) => p.id), t.id).toEqual([t.id])
  })
})
