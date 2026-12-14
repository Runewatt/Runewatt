// The pack fonts a dashboard theme may name in `type.faces`. Pack themes come with the fonts
// they use (ThemeEntry.fonts, PackTheme.fonts); a theme of your own made from one (duplicated,
// or started from a pack's app theme) can pick from the same pack's fonts, and they load for it
// the way they do for the pack's own themes (themes/packSync.ts). Font files are only ever ones
// an installed theme pack carries, checked when it was installed.
import type { PackFace } from '@/themes/packFonts'
import type { DashboardTheme } from './types'
import { FONT_CHOICES, dashboardFaces } from './theme'

/** A theme from a pack with the fonts it uses: a dashboard theme entry or a pack's app theme. */
export interface PackFonts {
  pack_id?: string
  fonts?: PackFace[]
}

/** The fonts a theme pack's themes use, each file once. */
export function packFonts(packId: string, lists: readonly PackFonts[]): PackFace[] {
  const out = new Map<string, PackFace>()
  for (const e of lists) if (e.pack_id === packId) for (const f of e.fonts ?? []) if (!out.has(f.font_id)) out.set(f.font_id, f)
  return [...out.values()]
}

/** The families a theme pack's themes use, in a steady order. */
export function packFamilies(packId: string, lists: readonly PackFonts[]): string[] {
  return [...new Set(packFonts(packId, lists).map((f) => f.family))].sort((a, b) => a.localeCompare(b))
}

/** The installed pack whose fonts carry a family the theme names (the first that does). */
export function facesPack(theme: DashboardTheme | null | undefined, lists: readonly PackFonts[]): string | null {
  const named = new Set(dashboardFaces(theme))
  if (!named.size) return null
  return lists.find((e) => e.pack_id && e.fonts?.some((f) => named.has(f.family)))?.pack_id ?? null
}

/** The pack fonts a theme's `type.faces` name, all from one pack (none when no pack has them). */
export function themeFaces(theme: DashboardTheme | null | undefined, lists: readonly PackFonts[]): PackFace[] {
  const pack = facesPack(theme, lists)
  if (!pack) return []
  const named = new Set(dashboardFaces(theme))
  return packFonts(pack, lists).filter((f) => named.has(f.family))
}

/** A face slot the theme editor sets: built-in choices for display, body and mono, pack fonts for all. */
export type FaceSlot = 'display' | 'body' | 'numbers' | 'mono'

/**
 * What a slot's picker shows: `b:<choice>` for a built-in face, `p:<family>` for a pack font, and
 * `''` for none of its own (numbers follow the headings, captions the text).
 */
export function faceValue(theme: DashboardTheme, slot: FaceSlot): string {
  const family = theme.type?.faces?.[slot]
  if (family) return `p:${family}`
  if (slot === 'numbers') return ''
  const builtIn = theme.type?.[slot]
  if (builtIn) return `b:${builtIn}`
  return slot === 'display' ? 'b:bricolage' : slot === 'body' ? 'b:hyperlegible' : ''
}

/**
 * Set a slot from its picker. A pack font goes before the built-in face, which stays as the
 * fallback; a built-in choice (or none) drops the slot's pack font.
 */
export function setFace(theme: DashboardTheme, slot: FaceSlot, value: string) {
  const type = { ...(theme.type ?? {}) }
  const faces = { ...(type.faces ?? {}) }
  if (value.startsWith('p:')) faces[slot] = value.slice(2)
  else {
    delete faces[slot]
    if (slot !== 'numbers') {
      const choice = value.slice(2) as (typeof FONT_CHOICES)[number]
      if (value.startsWith('b:') && (FONT_CHOICES as readonly string[]).includes(choice)) type[slot] = choice
      else if (slot === 'mono') delete type.mono
    }
  }
  if (Object.keys(faces).length) type.faces = faces
  else delete type.faces
  theme.type = type
}
