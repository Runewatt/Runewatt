import { describe, expect, it } from 'vitest'
import { BUILTIN_THEMES } from './builtin'
import { themeFamilies } from './families'

describe('theme families', () => {
  it('keeps every saved palette available exactly once', () => {
    const families = themeFamilies(BUILTIN_THEMES)
    expect(families.flatMap((f) => f.palettes.map((p) => p.id)).sort()).toEqual(BUILTIN_THEMES.map((t) => t.id).sort())
    expect(families.find((f) => f.id === 'classic-dark')!.palettes.map((p) => p.id)).toEqual(['dusk', 'sodium', 'terrarium', 'arcade'])
    expect(families.find((f) => f.id === 'webring')!.palettes.map((p) => p.id)).toEqual(['webring', 'brutal'])
    expect(families.some((f) => f.id === 'brutal')).toBe(false)
    expect(families.find((f) => f.id === 'signal')!.palettes.map((p) => p.id)).toEqual(['signal', 'risograph'])
    expect(families.some((f) => f.id === 'risograph')).toBe(false)
    expect(families.find((f) => f.id === 'frosted')!.palettes.some((p) => p.id === 'synthwave')).toBe(true)
    expect(families.some((f) => f.id === 'synthwave')).toBe(false)
  })

  it('changes only colors within a family and keeps expressive styles separate', () => {
    const families = themeFamilies(BUILTIN_THEMES)
    for (const family of families.filter((f) => f.id.startsWith('classic-'))) {
      const base = family.palettes[0]!
      for (const palette of family.palettes) {
        expect(palette.radius).toEqual(base.radius)
        expect(palette.font).toEqual(base.font)
        expect(palette.effects).toEqual(base.effects)
      }
    }
    expect(families.find((f) => f.id === 'phosphor')!.palettes).toHaveLength(1)
    const imported = { ...BUILTIN_THEMES[0]!, id: 'my-import' }
    expect(themeFamilies([...BUILTIN_THEMES, imported]).at(-1)!.palettes).toEqual([imported])
  })
})
