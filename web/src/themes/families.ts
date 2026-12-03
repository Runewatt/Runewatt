import type { Theme } from './schema'

// Palette IDs remain stable for saved browser settings, dashboards and exports.
export const CLASSIC_PALETTES = ['porcelain', 'lido', 'dusk', 'sodium', 'terrarium', 'arcade']
const PALETTE_FAMILIES: Record<string, string> = {
  'risograph': 'signal',
  'synthwave': 'frosted',
  'brutal': 'webring',
  'nocturne-slate': 'nocturne',
  'nocturne-graphite': 'nocturne',
  'morning-glass-mint': 'morning-glass',
  'morning-glass-rose': 'morning-glass',
  'morning-glass-glacier': 'morning-glass',
  'frosted-lagoon': 'frosted',
  'frosted-ember': 'frosted',
  'frosted-moonstone': 'frosted',
}

export interface ThemeFamily {
  id: string
  palettes: Theme[]
}

export function themeFamilies(themes: Theme[]): ThemeFamily[] {
  const families = new Map<string, ThemeFamily>()
  for (const theme of themes) {
    const id = CLASSIC_PALETTES.includes(theme.id) ? `classic-${theme.scheme}`
      : PALETTE_FAMILIES[theme.id] ?? theme.id
    const family = families.get(id) ?? { id, palettes: [] }
    // The style's own palette leads, even when a variant appears earlier in the catalog.
    if (theme.id === id) family.palettes.unshift(theme)
    else family.palettes.push(theme)
    families.set(id, family)
  }
  return [...families.values()]
}

/** The Classic palettes share geometry, typography and effects. Only colors vary. */
export function withFamilyStyle(theme: Theme): Theme {
  if (!CLASSIC_PALETTES.includes(theme.id)) return theme
  return {
    ...theme,
    radius: { s: 8, m: 16, l: 26 },
    font: { display: 'bricolage', body: 'hyperlegible' },
    effects: { glow: 1, elevation: 1 },
  }
}
