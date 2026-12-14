import type { Theme } from './schema'

// Palette IDs remain stable for saved browser settings, dashboards and exports.
export const CLASSIC_PALETTES = [
  'porcelain', 'lido', 'dusk', 'sodium', 'terrarium', 'arcade',
  'classic-sherbet', 'classic-citrus', 'classic-bloom', 'classic-garnet', 'classic-abyss', 'classic-hearth',
]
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
  // Extra palettes (palettes.ts)
  'signal-fluoro': 'signal',
  'signal-spearmint': 'signal',
  'signal-apricot': 'signal',
  'meadow-harvest': 'meadow',
  'meadow-blossom': 'meadow',
  'meadow-lavender': 'meadow',
  'nocturne-velvet': 'nocturne',
  'nocturne-jade': 'nocturne',
  'nocturne-sapphire': 'nocturne',
  'morning-glass-tangerine': 'morning-glass',
  'morning-glass-reef': 'morning-glass',
  'morning-glass-peony': 'morning-glass',
  'webring-bubblegum': 'webring',
  'webring-limeade': 'webring',
  'brutal-acid': 'webring',
  'brutal-flamingo': 'webring',
  'frosted-aurora': 'frosted',
  'frosted-orchid': 'frosted',
  'phosphor-amber': 'phosphor',
  'phosphor-ice': 'phosphor',
  'phosphor-plasma': 'phosphor',
  'blueprint-chalkboard': 'blueprint',
  'blueprint-oxide': 'blueprint',
  'blueprint-ultraviolet': 'blueprint',
}

export interface ThemeFamily {
  id: string
  palettes: Theme[]
}

/**
 * Themes grouped into styles, each with its palettes: the built-in ones by the lists above, a
 * theme pack's by their `family` (another theme of the same scheme that heads its own family;
 * a palette whose family isn't here stands alone).
 */
export function themeFamilies(themes: Theme[]): ThemeFamily[] {
  const families = new Map<string, ThemeFamily>()
  const heads = new Map(themes.filter((t) => !t.family).map((t) => [t.id, t.scheme]))
  for (const theme of themes) {
    const id = CLASSIC_PALETTES.includes(theme.id) ? `classic-${theme.scheme}`
      : PALETTE_FAMILIES[theme.id] ?? (theme.family && heads.get(theme.family) === theme.scheme ? theme.family : theme.id)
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
