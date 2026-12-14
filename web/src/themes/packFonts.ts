// Fonts that theme packs carry for their app themes (`font.faces`) and dashboard themes
// (`type.faces`, runewatt-pkg pack_fonts.rs).
//
// The server lists, with each pack theme, the faces it uses ({family, weight, style, font_id});
// the bytes come over the WebSocket (`runewatt/dashboards/font`), so nothing is fetched by URL
// and CSP's font-src doesn't come into it. A face is loaded only when a theme that uses it is
// showing, under a per-theme family name (apply.ts faceFamily, dashboards/theme.ts
// dashboardFaceFamily) that the theme's font stacks put
// before its built-in fallback. Bytes are kept in IndexedDB so the look holds at startup and
// offline; anything that fails leaves the built-in face showing.
import { idbDelete, idbGet, idbSet } from '@/utils/idb'
import { faceFamily } from './apply'
import { isFamilyName, type Theme } from './schema'

/** One face of a pack font, as `runewatt/dashboards/app_themes/list` and `themes/list` give it. */
export interface PackFace {
  family: string
  /** A CSS font-weight descriptor: `400`, or `100 900` for a variable font. */
  weight: string
  style: 'normal' | 'italic'
  /** sha256 of the WOFF2 file. */
  font_id: string
}

const FONT_ID = /^[0-9a-f]{64}$/
const WEIGHT = /^\d{1,4}( \d{1,4})?$/
const CACHE_PREFIX = 'runewatt.font.'
const CACHE_INDEX = 'runewatt.fonts.v1'

/** The faces a theme uses, as received or stored: malformed entries and unused families dropped. */
export function checkPackFaces(list: unknown, theme: Theme): PackFace[] {
  return checkFaces(list, Object.values(theme.font?.faces ?? {}))
}

/** The same, for the families any theme names (a dashboard theme's `type.faces`). */
export function checkFaces(list: unknown, families: Iterable<string>): PackFace[] {
  if (!Array.isArray(list)) return []
  const used = new Set(families)
  return list.flatMap((x) => {
    if (!x || typeof x !== 'object') return []
    const { family, weight, style, font_id } = x as Record<string, unknown>
    if (!isFamilyName(family) || !used.has(family)) return []
    if (typeof weight !== 'string' || !WEIGHT.test(weight)) return []
    if (style !== 'normal' && style !== 'italic') return []
    if (typeof font_id !== 'string' || !FONT_ID.test(font_id)) return []
    return [{ family, weight, style, font_id }]
  })
}

/** Where bytes come from when this browser hasn't kept them: the server, or null when it's out of reach. */
export type FetchFont = (fontId: string) => Promise<ArrayBuffer | null>

/** Faces added to the document (or on their way), by family, font and face. */
const loaded = new Map<string, Promise<boolean>>()

async function fontBytes(id: string, fetchFont: FetchFont): Promise<ArrayBuffer | null> {
  const kept = await idbGet<ArrayBuffer>(CACHE_PREFIX + id)
  if (kept instanceof ArrayBuffer && kept.byteLength > 0) return kept
  const bytes = await fetchFont(id)
  if (!bytes) return null
  await idbSet(CACHE_PREFIX + id, bytes)
  await updateIndex((index) => (index.includes(id) ? index : [...index, id]))
  return bytes
}

/** The kept fonts' ids, changed one update at a time. */
let indexing: Promise<void> = Promise.resolve()
function updateIndex(change: (index: string[]) => string[]): Promise<void> {
  indexing = indexing.then(async () => {
    const index = await idbGet<string[]>(CACHE_INDEX)
    const before = Array.isArray(index) ? index : []
    const after = change(before)
    if (after !== before) await idbSet(CACHE_INDEX, after)
  })
  return indexing
}

/**
 * Add a theme's pack faces to the document. Resolves with whether each face loaded; a face that
 * failed is tried again on the next call (the server may be back).
 */
export function loadPackFaces(theme: Theme, faces: PackFace[], fetchFont: FetchFont): Promise<boolean[]> {
  return loadFaces(faces, Object.values(theme.font?.faces ?? {}), (family) => faceFamily(theme.id, family), fetchFont)
}

/**
 * The same for any theme: the faces of `families` in `list`, each added under `familyOf(family)`.
 */
export function loadFaces(list: unknown, families: Iterable<string>, familyOf: (family: string) => string, fetchFont: FetchFont): Promise<boolean[]> {
  if (typeof FontFace === 'undefined' || typeof document === 'undefined' || !document.fonts) return Promise.resolve([])
  return Promise.all(
    checkFaces(list, families).map((f) => {
      const family = familyOf(f.family)
      const key = `${family}|${f.font_id}|${f.weight}|${f.style}`
      let done = loaded.get(key)
      if (!done) {
        done = (async () => {
          const bytes = await fontBytes(f.font_id, fetchFont)
          if (!bytes) return false
          // FontFace takes the bytes as its own; the cache keeps the original.
          const face = new FontFace(family, bytes.slice(0), { weight: f.weight, style: f.style, display: 'swap' })
          await face.load()
          document.fonts.add(face)
          return true
        })().catch(() => false)
        loaded.set(key, done)
        void done.then((ok) => {
          if (!ok) loaded.delete(key)
        })
      }
      return done
    }),
  )
}

/** Forget kept fonts no installed pack theme uses any more. */
export function pruneFontCache(keep: Iterable<string>): Promise<void> {
  const wanted = new Set(keep)
  return updateIndex((index) => {
    const stale = index.filter((id) => !wanted.has(id))
    if (stale.length === 0) return index
    for (const id of stale) void idbDelete(CACHE_PREFIX + id)
    return index.filter((id) => wanted.has(id))
  })
}

/** For tests: forget which faces were added. */
export function resetPackFaces(): void {
  loaded.clear()
}
