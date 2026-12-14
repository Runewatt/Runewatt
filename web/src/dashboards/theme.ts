// Dashboard themes: validation (mirrors crates/runewatt-pkg/src/dashboard_theme.rs, sharing its
// JSON test vectors) and the compiler that turns a theme into CSS custom properties.
//
// A dashboard theme spans every card on a dashboard, so it must never be a way in. It is pure
// data: colors are hex only, sizes are bounded numbers, everything else is an enum. The compiler
// builds every CSS value itself from those typed values (never by pasting theme text), checks the
// result once more against a strict value grammar, and drops anything that doesn't match.
// Security-critical UI (consent sheets, token reveal, login, sensitive confirmations) is rendered
// outside the dashboard scope in the app theme; see `useAppThemeVars`.

import type { DashboardTheme, ThemeOverride, CardStyle, Background, CardType } from './types'
import { CARD_TYPES } from './types'
import { num, t as tr, type Key } from '@/i18n'
import { controlVars, EDGE_SLOTS, faceFamily, litVars, photoVars, shapeVars, widgetVars } from '@/themes/apply'
import { controlTokens, CORNER_SHAPES, DOT_SHAPES, FACE_SLOTS, MARK_TOKENS, type MarkToken, MAX_SUBTITLE_LEN, METER_STYLES, MIN_MARK_CONTRAST, PILL_SHAPES, isFamilyName, type Theme } from '@/themes/schema'
import { isPlainText } from '@/themes/text'

export const PALETTE_KEYS = ['bg', 'surface', 'surface-2', 'surface-3', 'ink', 'ink-muted', 'line', 'accent', 'accent-ink', 'on', 'warn', 'danger', 'glow'] as const
export const PALETTE_EXTRA_KEYS = ['focus', 'shadow', 'state-light', 'state-heat', 'state-cool', 'state-open', 'state-locked', 'state-alarm', 'state-motion'] as const
export const STATE_KEYS = ['light', 'heat', 'cool', 'open', 'locked', 'alarm', 'motion'] as const
export const FONT_CHOICES = ['bricolage', 'hyperlegible', 'system', 'serif', 'mono'] as const
export const ICON_STYLES = ['outline', 'filled', 'duotone'] as const
export const MOTION = ['none', 'subtle', 'lively'] as const
export const DENSITY = ['compact', 'comfortable', 'spacious'] as const
export const IMAGE_FITS = ['cover', 'contain', 'tile'] as const
export const MAX_SHADOWS = 3
export const MAX_STOPS = 6
export const MIN_TYPE_SCALE = 0.875
export const MAX_TYPE_SCALE = 1.35
export const MIN_IMAGE_DIM = 0.35
export const MAX_THEME_BYTES = 32 * 1024

export type Checked<T> = { ok: true; value: T } | { ok: false; errors: string[] }

type Obj = Record<string, unknown>
const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v)

/** `#rgb` / `#rrggbb` (and `#rrggbbaa` when `alpha`) → lowercase `#rrggbb[aa]`, else null. */
export function normalizeHex(s: unknown, alpha: boolean): string | null {
  if (typeof s !== 'string') return null
  const t = s.trim()
  if (!t.startsWith('#')) return null
  const h = t.slice(1).toLowerCase()
  if (!/^[0-9a-f]+$/.test(h)) return null
  if (h.length === 3) return '#' + [...h].map((c) => c + c).join('')
  if (h.length === 6) return '#' + h
  if (h.length === 8 && alpha) return '#' + h
  return null
}

/** Any color normalizeHex accepts; anything else counts as black (as in the Rust validator). */
function rgb(hex: string): [number, number, number] {
  const h = normalizeHex(hex, true)
  const n = h ? parseInt(h.slice(1, 7), 16) : 0
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
}
function lum([r, g, b]: [number, number, number]) {
  const ch = (v: number) => {
    const s = v / 255
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
  }
  return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
}
/** WCAG contrast of two normalized hex colors (alpha ignored). */
export function contrast(a: string, b: string): number {
  const la = lum(rgb(a))
  const lb = lum(rgb(b))
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05)
}

export function validThemeId(s: unknown): s is string {
  return typeof s === 'string' && /^[a-z0-9][a-z0-9-]{1,40}$/.test(s)
}

/** `assets/x.png` inside a pack, or an installed `asset:<sha256>`. Never a URL. */
export function validAssetRef(s: unknown): s is string {
  if (typeof s !== 'string') return false
  if (s.startsWith('asset:')) return /^asset:[0-9a-f]{64}$/.test(s)
  if (!s.startsWith('assets/')) return false
  const rest = s.slice(7)
  return (
    rest.length <= 120 &&
    !rest.includes('..') &&
    rest.split('/').every((seg) => seg.length > 0 && /^[A-Za-z0-9._-]+$/.test(seg)) &&
    /\.(png|webp|jpe?g)$/i.test(rest)
  )
}

/** Error collector with JSON-path prefixes (same wording style as the Rust validator). */
class V {
  errors: string[] = []
  err(path: string, msg: string) {
    if (this.errors.length < 64) this.errors.push(`${path}: ${msg}`)
  }
  /** An error in the page's language. */
  bad(path: string, key: Key, args?: Record<string, string | number>) {
    this.err(path, tr(key, args))
  }
  only(path: string, o: Obj, allowed: readonly string[]) {
    for (const k of Object.keys(o)) if (!allowed.includes(k)) this.bad(path, 'vx.unknown_key', { key: JSON.stringify(k.slice(0, 40)) })
  }
  obj(path: string, v: unknown): Obj | null {
    if (isObj(v)) return v
    this.bad(path, 'vx.object')
    return null
  }
  num(path: string, v: unknown, min: number, max: number): number | null {
    if (typeof v === 'number' && Number.isFinite(v) && v >= min && v <= max) return v
    this.bad(path, 'tz.number', { min, max })
    return null
  }
  int(path: string, v: unknown, min: number, max: number): number | null {
    if (typeof v === 'number' && Number.isInteger(v) && v >= min && v <= max) return v
    this.bad(path, 'vx.whole', { min, max })
    return null
  }
  bool(path: string, v: unknown): boolean | null {
    if (typeof v === 'boolean') return v
    this.bad(path, 'vx.bool')
    return null
  }
  choice<T extends string>(path: string, v: unknown, options: readonly T[]): T | null {
    if (typeof v === 'string' && (options as readonly string[]).includes(v)) return v as T
    this.bad(path, 'vx.one_of', { list: options.join(', ') })
    return null
  }
  text(path: string, v: unknown, min: number, max: number): string | null {
    // eslint-disable-next-line no-control-regex
    if (typeof v === 'string' && [...v.trim()].length >= min && [...v].length <= max && !/[\u0000-\u001f\u007f-\u009f]/.test(v)) return v.trim()
    this.bad(path, 'tz.text', { min, max })
    return null
  }
  color(path: string, v: unknown, alpha: boolean): string | null {
    const c = normalizeHex(v, alpha)
    if (c) return c
    if (alpha) this.bad(path, 'tz.hex_alpha', { a: '#1a2b3c', b: '#1a2b3c80' })
    else this.bad(path, 'tz.hex', { example: '#1a2b3c' })
    return null
  }
}

function shadows(v: V, path: string, val: unknown) {
  if (!Array.isArray(val)) {
    v.bad(path, 'tz.shadows')
    return null
  }
  if (val.length > MAX_SHADOWS) {
    v.bad(path, 'tz.shadows_max', { max: MAX_SHADOWS })
    return null
  }
  const out: NonNullable<CardStyle['shadow']> = []
  val.forEach((s, i) => {
    const p = `${path}[${i}]`
    const o = v.obj(p, s)
    if (!o) return
    v.only(p, o, ['x', 'y', 'blur', 'spread', 'color', 'inset'])
    const m: Obj = {}
    for (const [k, lo, hi] of [['x', -32, 32], ['y', -32, 32], ['blur', 0, 64], ['spread', -16, 16]] as const) {
      const n = o[k] === undefined ? 0 : v.int(`${p}.${k}`, o[k], lo, hi)
      if (n !== null) m[k] = n
    }
    if (o.color === undefined) v.bad(p, 'tz.key_required', { key: 'color' })
    else {
      const c = v.color(`${p}.color`, o.color, true)
      if (c) m.color = c
    }
    if (o.inset !== undefined) {
      const b = v.bool(`${p}.inset`, o.inset)
      if (b !== null) m.inset = b
    }
    out.push(m as unknown as NonNullable<CardStyle['shadow']>[number])
  })
  return out
}

function cardStyle(v: V, path: string, val: unknown): CardStyle | null {
  const o = v.obj(path, val)
  if (!o) return null
  v.only(path, o, ['surface', 'ink', 'ink_muted', 'border', 'border_width', 'radius', 'shadow', 'blur'])
  const m: CardStyle = {}
  for (const k of ['surface', 'ink', 'ink_muted'] as const) {
    if (o[k] !== undefined) {
      const c = v.color(`${path}.${k}`, o[k], false)
      if (c) m[k] = c
    }
  }
  if (o.border !== undefined) {
    const c = v.color(`${path}.border`, o.border, true)
    if (c) m.border = c
  }
  if (o.border_width !== undefined) {
    const n = v.int(`${path}.border_width`, o.border_width, 0, 4)
    if (n !== null) m.border_width = n
  }
  if (o.radius !== undefined) {
    const n = v.int(`${path}.radius`, o.radius, 0, 40)
    if (n !== null) m.radius = n
  }
  if (o.blur !== undefined) {
    const n = v.int(`${path}.blur`, o.blur, 0, 24)
    if (n !== null) m.blur = n
  }
  if (o.shadow !== undefined) {
    const s = shadows(v, `${path}.shadow`, o.shadow)
    if (s) m.shadow = s
  }
  return m
}

function background(v: V, path: string, val: unknown, allowImage: boolean): Background | null {
  const o = v.obj(path, val)
  if (!o) return null
  const kind = typeof o.kind === 'string' ? o.kind : ''
  if (kind === 'solid') {
    v.only(path, o, ['kind', 'color'])
    const c = v.color(`${path}.color`, o.color, false)
    return c ? { kind: 'solid', color: c } : null
  }
  if (kind === 'gradient') {
    v.only(path, o, ['kind', 'angle', 'stops'])
    const angle = o.angle === undefined ? 180 : v.int(`${path}.angle`, o.angle, 0, 360)
    if (angle === null) return null
    if (!Array.isArray(o.stops)) {
      v.bad(path, 'tz.key_list', { key: 'stops' })
      return null
    }
    if (o.stops.length < 2 || o.stops.length > MAX_STOPS) {
      v.bad(`${path}.stops`, 'tz.stops', { max: MAX_STOPS })
      return null
    }
    const stops: { color: string; at: number }[] = []
    let last = -1
    for (const [i, s] of o.stops.entries()) {
      const p = `${path}.stops[${i}]`
      const so = v.obj(p, s)
      if (!so) return null
      v.only(p, so, ['color', 'at'])
      const c = v.color(`${p}.color`, so.color, false)
      const at = v.int(`${p}.at`, so.at, 0, 100)
      if (c && at !== null) {
        if (at < last) v.bad(p, 'tz.stops_order', { key: 'stops', at: 'at' })
        last = at
        stops.push({ color: c, at })
      }
    }
    return { kind: 'gradient', angle, stops }
  }
  if (kind === 'image' && allowImage) {
    v.only(path, o, ['kind', 'asset', 'fit', 'dim'])
    if (!validAssetRef(o.asset)) {
      v.bad(`${path}.asset`, 'tz.asset', { dir: 'assets/…' })
      return null
    }
    const fit = o.fit === undefined ? 'cover' : v.choice(`${path}.fit`, o.fit, IMAGE_FITS)
    const dim = o.dim === undefined ? 0.5 : v.num(`${path}.dim`, o.dim, MIN_IMAGE_DIM, 0.9)
    if (fit === null || dim === null) return null
    return { kind: 'image', asset: o.asset, fit, dim }
  }
  if (kind === 'image') {
    v.bad(path, 'tz.image_level')
    return null
  }
  v.bad(path, 'tz.key_one_of', { key: 'kind', list: allowImage ? 'solid, gradient, image' : 'solid, gradient' })
  return null
}

function floors(v: V, palette: Record<string, string>, cards: Partial<Record<string, CardStyle>>, bg: Background | null, mark?: string) {
  const { ink, bg: bgc, surface } = palette
  if (!ink || !bgc || !surface) return
  const muted = palette['ink-muted'] ?? ink
  const need = (label: string, fg: string, b: string, min: number) => {
    const r = contrast(fg, b)
    if (r + 1e-9 < min) v.bad(label, 'tz.contrast', { ratio: num(r, 2), min: num(min) })
  }
  need(tr('tz.on', { fg: 'palette.ink', bg: 'palette.bg' }), ink, bgc, 4.5)
  need(tr('tz.on', { fg: 'palette.ink', bg: 'palette.surface' }), ink, surface, 4.5)
  need(tr('tz.on', { fg: 'palette.ink-muted', bg: 'palette.surface' }), muted, surface, 3)
  if (palette.accent && palette['accent-ink']) need(tr('tz.on', { fg: 'palette.accent-ink', bg: 'palette.accent' }), palette['accent-ink'], palette.accent, 4.5)
  for (const [ty, s] of Object.entries(cards)) {
    if (!s) continue
    need(tr('tz.card_ink', { card: `cards.${ty}` }), s.ink ?? ink, s.surface ?? surface, 4.5)
    need(tr('tz.card_muted', { card: `cards.${ty}` }), s.ink_muted ?? muted, s.surface ?? surface, 3)
  }
  if (bg?.kind === 'solid') need(tr('tz.behind', { bg: 'background.color', fg: 'palette.ink' }), ink, bg.color, 4.5)
  if (bg?.kind === 'gradient') bg.stops.forEach((s, i) => need(tr('tz.behind', { bg: `background.stops[${i}]`, fg: 'palette.ink' }), ink, s.color, 4.5))
  // A headline's marked span is large text on the page (themes/text.ts).
  const m = mark ? palette[mark] : undefined
  if (m) {
    const fg = `text.mark (palette.${mark})`
    need(tr('tz.on', { fg, bg: 'palette.bg' }), m, bgc, MIN_MARK_CONTRAST)
    if (bg?.kind === 'solid') need(tr('tz.behind', { bg: 'background.color', fg }), m, bg.color, MIN_MARK_CONTRAST)
    if (bg?.kind === 'gradient') bg.stops.forEach((s, i) => need(tr('tz.behind', { bg: `background.stops[${i}]`, fg }), m, s.color, MIN_MARK_CONTRAST))
  }
}

/**
 * Validate and normalize a dashboard theme. `packFiles` lists a theme pack's files (to check
 * `assets/…` references); pass null for user themes, which may only use installed `asset:` ids.
 */
export function validateDashboardTheme(input: unknown, packFiles: string[] | null = null): Checked<DashboardTheme> {
  const v = new V()
  let size = Infinity
  try {
    size = new TextEncoder().encode(JSON.stringify(input)).length
  } catch {
    /* cyclic */
  }
  if (size > MAX_THEME_BYTES) return { ok: false, errors: [`theme: ${tr('vx.too_big', { size: MAX_THEME_BYTES >> 10 })}`] }
  const o = v.obj('theme', input)
  if (!o) return { ok: false, errors: v.errors }
  v.only('theme', o, ['format', 'id', 'name', 'description', 'family', 'variant', 'scheme', 'palette', 'radius', 'type', 'spacing', 'effects', 'cards', 'states', 'background', 'icons', 'motion', 'text', 'bar', 'dark'])
  const out: Obj = {}
  if (o.format === 1) out.format = 1
  else v.bad('format', 'vx.must_be', { value: 1 })
  if (validThemeId(o.id)) out.id = o.id
  else v.bad('id', 'tz.id')
  const name = v.text('name', o.name, 1, 48)
  if (name !== null) out.name = name
  if (o.description !== undefined) {
    const d = v.text('description', o.description, 0, 120)
    if (d !== null) out.description = d
  }
  for (const key of ['family', 'variant']) {
    if (o[key] !== undefined) { const value = v.text(key, o[key], 1, 48); if (value !== null) out[key] = value }
  }
  const scheme = v.choice('scheme', o.scheme, ['light', 'dark'] as const)
  if (scheme) out.scheme = scheme
  if (o.bar !== undefined) {
    const b = v.choice('bar', o.bar, ['tabs', 'breadcrumb'] as const)
    if (b) out.bar = b
  }
  // A light theme's twin for dark mode: another theme of the same pack, by id.
  if (o.dark !== undefined) {
    if (!validThemeId(o.dark) || o.dark === o.id) v.bad('dark', 'tz.dark_twin')
    else if (scheme === 'dark') v.bad('dark', 'tz.dark_only_light')
    else out.dark = o.dark
  }

  const palette: Record<string, string> = {}
  if (o.palette === undefined) v.bad('palette', 'vx.required')
  else {
    const po = v.obj('palette', o.palette)
    if (po) {
      v.only('palette', po, [...PALETTE_KEYS, ...PALETTE_EXTRA_KEYS])
      for (const k of PALETTE_KEYS) {
        if (po[k] === undefined) v.bad(`palette.${k}`, 'vx.required')
        else {
          const c = v.color(`palette.${k}`, po[k], false)
          if (c) palette[k] = c
        }
      }
      for (const k of PALETTE_EXTRA_KEYS) {
        if (po[k] !== undefined) {
          const c = v.color(`palette.${k}`, po[k], false)
          if (c) palette[k] = c
        }
      }
    }
  }

  if (o.radius !== undefined) {
    const ro = v.obj('radius', o.radius)
    if (ro) {
      v.only('radius', ro, ['s', 'm', 'l'])
      const m: Obj = {}
      for (const k of ['s', 'm', 'l']) {
        if (ro[k] !== undefined) {
          const n = v.int(`radius.${k}`, ro[k], 0, 48)
          if (n !== null) m[k] = n
        }
      }
      out.radius = m
    }
  }
  if (o.type !== undefined) {
    const to = v.obj('type', o.type)
    if (to) {
      v.only('type', to, ['display', 'body', 'mono', 'faces', 'scale', 'display_weight', 'body_weight', 'tracking', 'title_case'])
      const m: Obj = {}
      for (const k of ['display', 'body', 'mono']) {
        if (to[k] !== undefined) {
          const f = v.choice(`type.${k}`, to[k], FONT_CHOICES)
          if (f) m[k] = f
        }
      }
      // A pack's own fonts, before the built-in face. Which families the pack declares is
      // checked with the pack (runewatt-pkg pack_fonts.rs).
      if (to.faces !== undefined) {
        const fo = v.obj('type.faces', to.faces)
        if (fo) {
          v.only('type.faces', fo, FACE_SLOTS)
          const faces: Obj = {}
          for (const k of FACE_SLOTS) {
            if (fo[k] === undefined) continue
            if (isFamilyName(fo[k])) faces[k] = fo[k]
            else v.bad(`type.faces.${k}`, 'tz.face')
          }
          m.faces = faces
        }
      }
      if (to.scale !== undefined) {
        const s = v.num('type.scale', to.scale, MIN_TYPE_SCALE, MAX_TYPE_SCALE)
        if (s !== null) m.scale = s
      }
      if (to.display_weight !== undefined) {
        const w = v.int('type.display_weight', to.display_weight, 300, 900)
        if (w !== null) m.display_weight = w
      }
      if (to.body_weight !== undefined) {
        const w = v.int('type.body_weight', to.body_weight, 300, 700)
        if (w !== null) m.body_weight = w
      }
      if (to.tracking !== undefined) {
        const t = v.num('type.tracking', to.tracking, -0.05, 0.1)
        if (t !== null) m.tracking = t
      }
      if (to.title_case !== undefined) {
        const c = v.choice('type.title_case', to.title_case, ['none', 'upper'] as const)
        if (c) m.title_case = c
      }
      out.type = m
    }
  }
  if (o.spacing !== undefined) {
    const so = v.obj('spacing', o.spacing)
    if (so) {
      v.only('spacing', so, ['density', 'gap', 'padding'])
      const m: Obj = {}
      if (so.density !== undefined) {
        const d = v.choice('spacing.density', so.density, DENSITY)
        if (d) m.density = d
      }
      if (so.gap !== undefined) {
        const g = v.int('spacing.gap', so.gap, 4, 32)
        if (g !== null) m.gap = g
      }
      if (so.padding !== undefined) {
        const p = v.int('spacing.padding', so.padding, 8, 32)
        if (p !== null) m.padding = p
      }
      out.spacing = m
    }
  }
  if (o.effects !== undefined) {
    const eo = v.obj('effects', o.effects)
    if (eo) {
      v.only('effects', eo, ['glow', 'outline', 'elevation', 'corners', 'pills', 'dots', 'meter'])
      const m: Obj = {}
      // The app themes' corner shapes (themes/schema.ts), sized by `radius`, and how gauge cards
      // draw their value (the app themes' widgets.meter).
      for (const [k, list] of [['corners', CORNER_SHAPES], ['pills', PILL_SHAPES], ['dots', DOT_SHAPES], ['meter', METER_STYLES]] as const) {
        if (eo[k] !== undefined) {
          const c = v.choice(`effects.${k}`, eo[k], list as readonly string[])
          if (c) m[k] = c
        }
      }
      if (eo.glow !== undefined) {
        const g = v.num('effects.glow', eo.glow, 0, 2)
        if (g !== null) m.glow = g
      }
      if (eo.outline !== undefined) {
        const b = v.bool('effects.outline', eo.outline)
        if (b !== null) m.outline = b
      }
      if (eo.elevation !== undefined) {
        const l = v.int('effects.elevation', eo.elevation, 0, 2)
        if (l !== null) m.elevation = l
      }
      out.effects = m
    }
  }
  const cards: Partial<Record<string, CardStyle>> = {}
  if (o.cards !== undefined) {
    const co = v.obj('cards', o.cards)
    if (co) {
      const allowed = ['default', ...CARD_TYPES]
      v.only('cards', co, allowed)
      for (const [k, s] of Object.entries(co)) {
        if (!allowed.includes(k)) continue
        const m = cardStyle(v, `cards.${k}`, s)
        if (m) cards[k] = m
      }
    }
  }
  if (o.states !== undefined) {
    const so = v.obj('states', o.states)
    if (so) {
      v.only('states', so, STATE_KEYS)
      const m: Obj = {}
      for (const k of STATE_KEYS) {
        if (so[k] !== undefined) {
          const c = v.color(`states.${k}`, so[k], false)
          if (c) m[k] = c
        }
      }
      out.states = m
    }
  }
  let bg: Background | null = null
  if (o.background !== undefined) {
    bg = background(v, 'background', o.background, true)
    if (bg?.kind === 'image') {
      if (packFiles && bg.asset.startsWith('assets/') && !packFiles.includes(bg.asset)) v.bad('background.asset', 'tz.not_in_pack', { asset: bg.asset })
      if (!packFiles && bg.asset.startsWith('assets/')) v.bad('background.asset', 'tz.user_assets', { form: 'asset:<id>' })
    }
  }
  if (o.icons !== undefined) {
    const i = v.choice('icons', o.icons, ICON_STYLES)
    if (i) out.icons = i
  }
  if (o.motion !== undefined) {
    const m = v.choice('motion', o.motion, MOTION)
    if (m) out.motion = m
  }
  // Theme text: a subtitle under the headline and the color of its marked span (themes/text.ts).
  let mark: string | undefined
  if (o.text !== undefined) {
    const to = v.obj('text', o.text)
    if (to) {
      v.only('text', to, ['subtitle', 'mark'])
      const m: Obj = {}
      if (to.subtitle !== undefined) {
        if (isPlainText(to.subtitle, MAX_SUBTITLE_LEN)) m.subtitle = to.subtitle
        else v.bad('text.subtitle', 'tz.plain_text', { max: MAX_SUBTITLE_LEN })
      }
      if (to.mark !== undefined) {
        const k = v.choice('text.mark', to.mark, MARK_TOKENS)
        if (k) m.mark = mark = k
      }
      out.text = m
    }
  }
  if (!v.errors.length) floors(v, palette, cards, bg, mark)
  if (v.errors.length) return { ok: false, errors: v.errors }
  out.palette = palette
  if (Object.keys(cards).length) out.cards = cards
  if (bg) out.background = bg
  return { ok: true, value: out as unknown as DashboardTheme }
}

/** Validate a section/card override (structure + self-contained contrast pairs). */
export function validateOverride(input: unknown, path = 'theme_overrides'): Checked<ThemeOverride> {
  const v = new V()
  const o = v.obj(path, input)
  if (!o) return { ok: false, errors: v.errors }
  v.only(path, o, ['palette', 'card', 'background', 'scale'])
  const out: ThemeOverride = {}
  if (o.palette !== undefined) {
    const po = v.obj(`${path}.palette`, o.palette)
    if (po) {
      const allowed = [...PALETTE_KEYS, ...PALETTE_EXTRA_KEYS] as readonly string[]
      v.only(`${path}.palette`, po, allowed)
      const m: Record<string, string> = {}
      for (const [k, c] of Object.entries(po)) {
        if (!allowed.includes(k)) continue
        const n = v.color(`${path}.palette.${k}`, c, false)
        if (n) m[k] = n
      }
      if (m.ink && m.surface && contrast(m.ink, m.surface) < 4.5) v.bad(`${path}.palette`, 'tz.floor', { fg: 'ink', bg: 'surface', min: 4.5 })
      out.palette = m
    }
  }
  if (o.card !== undefined) {
    const m = cardStyle(v, `${path}.card`, o.card)
    if (m) {
      if (m.ink && m.surface && contrast(m.ink, m.surface) < 4.5) v.bad(`${path}.card`, 'tz.floor', { fg: 'ink', bg: 'surface', min: 4.5 })
      out.card = m
    }
  }
  if (o.background !== undefined) {
    const b = background(v, `${path}.background`, o.background, false)
    if (b && b.kind !== 'image') out.background = b
  }
  if (o.scale !== undefined) {
    const s = v.num(`${path}.scale`, o.scale, MIN_TYPE_SCALE, MAX_TYPE_SCALE)
    if (s !== null) out.scale = s
  }
  return v.errors.length ? { ok: false, errors: v.errors } : { ok: true, value: out }
}

// ------------------------------------------------------------------ compiler

/**
 * The family name a dashboard theme's pack face is loaded under: its own, so it never meets an
 * app theme's or a face on the device.
 */
export function dashboardFaceFamily(themeId: string, family: string): string {
  return faceFamily(`dashboard ${themeId}`, family)
}

/** The pack families a dashboard theme names in `type.faces`. */
export function dashboardFaces(theme: DashboardTheme | null | undefined): string[] {
  return [...new Set(Object.values(theme?.type?.faces ?? {}).filter(isFamilyName))]
}

export const FONT_STACKS: Record<(typeof FONT_CHOICES)[number], string> = {
  bricolage: "'Bricolage Grotesque Variable', 'Bricolage Grotesque', ui-sans-serif, system-ui, sans-serif",
  hyperlegible: "'Atkinson Hyperlegible', ui-sans-serif, system-ui, sans-serif",
  system: "ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
  serif: "ui-serif, 'Iowan Old Style', 'Palatino Linotype', Georgia, serif",
  mono: "ui-monospace, 'Cascadia Code', 'SF Mono', Menlo, Consolas, 'Liberation Mono', monospace",
}

/**
 * The final gate on every compiled value. The compiler only ever produces hex colors, numbers
 * with units, our own font stacks, `color-mix()`/`linear-gradient()` built from those, and
 * `url("blob:…")` for images Runewatt decoded itself. Anything else is dropped.
 */
const SAFE_VALUE = /^[#a-z0-9 .,%()\-']*$/i
const BLOB_URL = /^url\("blob:[a-z0-9:/.\-]+"\)$/i
export function safeValue(v: string): boolean {
  if (v.length > 2000) return false
  if (BLOB_URL.test(v)) return true
  // The value grammar has no ; { } < > " \ or url( — so it can't end a declaration, open a
  // block, inject markup or load anything.
  return SAFE_VALUE.test(v) && !/(url|expression|var|attr|env|image|element)\s*\(/i.test(v) && !/[;{}<>"\\]/.test(v)
}

function guard(vars: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = {}
  for (const [k, v] of Object.entries(vars)) {
    if (/^--[a-z0-9-]+$/.test(k) && safeValue(v)) out[k] = v
  }
  return out
}

const px = (n: number) => `${Math.round(n * 100) / 100}px`

function shadowCss(list: NonNullable<CardStyle['shadow']>): string {
  if (!list.length) return 'none'
  return list
    .slice(0, MAX_SHADOWS)
    .map((s) => {
      const c = normalizeHex(s.color, true) ?? '#00000000'
      const clamp = (n: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, Math.round(Number(n) || 0)))
      return `${s.inset ? 'inset ' : ''}${px(clamp(s.x, -32, 32))} ${px(clamp(s.y, -32, 32))} ${px(clamp(s.blur, 0, 64))} ${px(clamp(s.spread, -16, 16))} ${c}`
    })
    .join(', ')
}

export interface CompiledTheme {
  /** Variables for the dashboard scope element. */
  vars: Record<string, string>
  /** Card variables per card type (merged with `default`). */
  card: (type: CardType, override?: ThemeOverride | null) => Record<string, string>
  scheme: 'light' | 'dark'
  icons: (typeof ICON_STYLES)[number]
  motion: (typeof MOTION)[number]
  density: (typeof DENSITY)[number]
  /** Errors from overrides that were dropped because they'd break a contrast floor. */
  dropped: string[]
}

/** Used for any palette key an (unvalidated) theme object leaves out or gets wrong. */
const FALLBACK_PALETTE: Record<'light' | 'dark', Record<string, string>> = {
  dark: { bg: '#1c1f33', surface: '#252944', 'surface-2': '#2e3353', 'surface-3': '#3a4066', ink: '#eceaf6', 'ink-muted': '#a3a5c2', line: '#383d5e', accent: '#8ea2ff', 'accent-ink': '#12142a', on: '#8ea2ff', warn: '#f2b45a', danger: '#ff7a8a', glow: '#ffc874' },
  light: { bg: '#e9ecf2', surface: '#ffffff', 'surface-2': '#f1f3f8', 'surface-3': '#dce1eb', ink: '#162036', 'ink-muted': '#56607a', line: '#d2d8e4', accent: '#2747d6', 'accent-ink': '#ffffff', on: '#2747d6', warn: '#a35f00', danger: '#c4314b', glow: '#ffae3d' },
}

/** Resolve the image of a background to a blob URL Runewatt created (or null). */
export type AssetResolver = (assetRef: string) => string | null

function bgCss(b: Background | undefined, assets: AssetResolver, paletteBg: string): Record<string, string> {
  if (!b) return { '--dash-bg': paletteBg }
  if (b.kind === 'solid') return { '--dash-bg': normalizeHex(b.color, false) ?? paletteBg }
  if (b.kind === 'gradient') {
    const stops = b.stops
      .slice(0, MAX_STOPS)
      .map((s) => `${normalizeHex(s.color, false) ?? paletteBg} ${Math.max(0, Math.min(100, Math.round(s.at)))}%`)
      .join(', ')
    return { '--dash-bg': `linear-gradient(${Math.max(0, Math.min(360, Math.round(b.angle)))}deg, ${stops})` }
  }
  const url = assets(b.asset)
  const dim = Math.max(MIN_IMAGE_DIM, Math.min(0.9, b.dim))
  if (!url || !/^blob:[a-z0-9:/.\-]+$/i.test(url)) return { '--dash-bg': paletteBg }
  return {
    '--dash-bg': paletteBg,
    '--dash-bg-image': `url("${url}")`,
    '--dash-bg-dim': String(Math.round(dim * 100) / 100),
    '--dash-bg-size': b.fit === 'tile' ? 'auto' : b.fit,
    '--dash-bg-repeat': b.fit === 'tile' ? 'repeat' : 'no-repeat',
  }
}

const TYPE_STEPS: Record<string, number> = { xs: 0.8, s: 0.9, m: 1, l: 1.25, xl: 1.563, '2xl': 1.953, '3xl': 2.441, '4xl': 3.052 }

/**
 * Compile a (validated) theme plus dashboard-level overrides into CSS variables. Overrides are
 * merged on top; if the merge breaks a contrast floor the override is dropped (and reported).
 */
export function compileTheme(theme: DashboardTheme, assets: AssetResolver = () => null, dashOverride?: ThemeOverride | null): CompiledTheme {
  const dropped: string[] = []
  // Re-normalize every color here too: the compiler never trusts that its input was validated.
  const allowedKeys = [...PALETTE_KEYS, ...PALETTE_EXTRA_KEYS] as readonly string[]
  const base: Record<string, string> = { ...FALLBACK_PALETTE[theme.scheme === 'light' ? 'light' : 'dark'] }
  for (const [k, c] of Object.entries(theme.palette ?? {})) {
    const n = normalizeHex(c, false)
    if (n && allowedKeys.includes(k)) base[k] = n
  }
  const applyPalette = (pal: Record<string, string> | undefined, label: string, target: Record<string, string>) => {
    if (!pal) return target
    const next = { ...target }
    for (const [k, c] of Object.entries(pal)) {
      const n = normalizeHex(c, false)
      if (n && ([...PALETTE_KEYS, ...PALETTE_EXTRA_KEYS] as readonly string[]).includes(k)) next[k] = n
    }
    if (contrast(next.ink!, next.surface!) < 4.5 || contrast(next.ink!, next.bg!) < 4.5) {
      dropped.push(`${label}: palette override would make text unreadable; ignored`)
      return target
    }
    return next
  }
  const pal = applyPalette(dashOverride?.palette, 'dashboard', base)
  const dark = theme.scheme === 'dark'
  const states: Record<string, string> = {}
  for (const [k, c] of Object.entries(theme.states ?? {})) {
    const n = normalizeHex(c, false)
    if (n && (STATE_KEYS as readonly string[]).includes(k)) states[k] = n
  }
  const tok: Record<string, string> = {
    ...pal,
    focus: pal.focus ?? pal.accent!,
    shadow: pal.shadow ?? (dark ? '#000000' : pal.ink!),
    'state-light': states.light ?? pal['state-light'] ?? pal.glow!,
    'state-heat': states.heat ?? pal['state-heat'] ?? pal.warn!,
    'state-cool': states.cool ?? pal['state-cool'] ?? pal.accent!,
    'state-open': states.open ?? pal['state-open'] ?? pal.warn!,
    'state-locked': states.locked ?? pal['state-locked'] ?? pal.on!,
    'state-alarm': states.alarm ?? pal['state-alarm'] ?? pal.danger!,
    'state-motion': states.motion ?? pal['state-motion'] ?? pal.on!,
  }
  const v: Record<string, string> = {}
  for (const [k, c] of Object.entries(tok)) v[`--${k}`] = c
  // Variables derived from others on :root must be re-declared in the scope, or they'd keep
  // the app theme's values.
  v['--ink-faint'] = `color-mix(in oklab, ${tok.ink} 42%, transparent)`
  v['--accent-soft'] = `color-mix(in oklab, ${tok.accent} 18%, transparent)`
  v['--on-soft'] = `color-mix(in oklab, ${tok.on} 20%, transparent)`
  v['--danger-soft'] = `color-mix(in oklab, ${tok.danger} 16%, transparent)`
  v['--warn-soft'] = `color-mix(in oklab, ${tok.warn} 18%, transparent)`
  const outlineW = theme.effects?.outline ? 1.5 : 0
  v['--outline-w'] = px(outlineW)
  v['--outline'] = `${px(outlineW)} solid ${tok.line}`
  const r = theme.radius ?? {}
  v['--radius-s'] = px(r.s ?? 8)
  v['--radius-m'] = px(r.m ?? 16)
  v['--radius-l'] = px(r.l ?? 26)
  const t = theme.type ?? {}
  // A pack face goes before the built-in stack it falls back to (loaded by themes/packSync.ts).
  const withFace = (face: unknown, stack: string) => (isFamilyName(face) && validThemeId(theme.id) ? `'${dashboardFaceFamily(theme.id, face)}', ${stack}` : stack)
  v['--font-display'] = withFace(t.faces?.display, FONT_STACKS[t.display ?? 'bricolage'])
  v['--font-body'] = withFace(t.faces?.body, FONT_STACKS[t.body ?? 'hyperlegible'])
  v['--font-num'] = withFace(t.faces?.numbers, v['--font-display'])
  // A mono face, only when the theme names one: it then sets captions, eyebrows and code tags.
  const mono = t.mono !== undefined || isFamilyName(t.faces?.mono)
  v['--font-mono'] = mono ? withFace(t.faces?.mono, FONT_STACKS[t.mono ?? 'mono']) : 'initial'
  // None of these faces is drawn small, so numbers aren't scaled the way the app theme's may be.
  v['--num-size-adjust'] = 'none'
  const scale = Math.max(MIN_TYPE_SCALE, Math.min(MAX_TYPE_SCALE, dashOverride?.scale ?? t.scale ?? 1))
  for (const [k, step] of Object.entries(TYPE_STEPS)) v[`--t-${k}`] = `${Math.round(step * scale * 1000) / 1000}rem`
  v['--display-weight'] = String(Math.round(t.display_weight ?? 650))
  v['--body-weight'] = String(Math.round(t.body_weight ?? 400))
  v['--tracking'] = `${Math.round((t.tracking ?? 0) * 1000) / 1000}em`
  v['--title-transform'] = t.title_case === 'upper' ? 'uppercase' : 'none'
  // Undo an app theme's small caps and icon weight (themes/apply.ts), which this schema lacks.
  v['--title-caps'] = 'normal'
  // Corner shapes, pills and dots as an app theme draws them: round unless the theme says otherwise.
  const fx = theme.effects ?? {}
  const pick = <T extends string>(x: unknown, list: readonly T[]) => ((list as readonly unknown[]).includes(x) ? (x as T) : undefined)
  Object.assign(v, shapeVars({ radius: { s: r.s ?? 8 }, effects: { corners: pick(fx.corners, CORNER_SHAPES), pills: pick(fx.pills, PILL_SHAPES), dots: pick(fx.dots, DOT_SHAPES) } } as Theme))
  v['--icon-stroke'] = '1.75'
  // An app theme's per-card edge colors (apply.ts edgeSlotVars): cards here keep this theme's edges.
  for (let k = 1; k <= EDGE_SLOTS; k++) v[`--edge-outline-${k}`] = v[`--edge-elev-${k}`] = 'initial'
  const density = theme.spacing?.density ?? 'comfortable'
  const dk = { compact: 0.8, comfortable: 1, spacious: 1.25 }[density]
  v['--dash-gap'] = px(theme.spacing?.gap ?? Math.round(12 * dk))
  v['--card-pad'] = px(theme.spacing?.padding ?? Math.round(14 * dk))
  v['--glow-k'] = String(Math.max(0, Math.min(2, theme.effects?.glow ?? 1)))
  // Undo what an app theme's glass and glowing text set on :root (themes/apply.ts).
  v['--surface-solid'] = tok.surface!
  v['--surface-filter'] = 'none'
  v['--card-blur'] = '0px'
  v['--text-glow'] = 'none'
  // And how an app theme frames area photos: a dashboard theme's cards draw them the default way.
  Object.assign(v, photoVars(undefined))
  // Its text weights, heading icons, selected and lit fills too; body text takes the dashboard's own weight.
  Object.assign(v, { '--weight-body': v['--body-weight'], '--weight-label': '600', '--weight-strong': '700', '--heading-icon': 'inline-flex', '--heading-bar': 'none', '--heading-rule': 'none', '--chosen': tok.ink!, '--chosen-ink': tok.bg! })
  // A headline's marked span (themes/text.ts): the theme's mark token, else accent, as long as it
  // reads on this page; otherwise it takes the headline's own color.
  const markColor = tok[theme.text?.mark && (MARK_TOKENS as readonly string[]).includes(theme.text.mark) ? theme.text.mark : 'accent']
  v['--title-mark'] = markColor && tok.bg && contrast(markColor, tok.bg) >= MIN_MARK_CONTRAST ? markColor : 'inherit'
  Object.assign(v, litVars(undefined, tok))
  // And its small-caption treatment: captions take the dashboard's mono face, else its body face.
  Object.assign(v, { '--label-font': mono ? v['--font-mono'] : v['--font-body'], '--label-transform': 'none', '--label-caps': 'normal', '--label-tracking': '0em' })
  // And its widget forms and readout windows: a dashboard theme's tiles keep the usual ones.
  Object.assign(v, widgetVars(undefined, v))
  // And its control and gauge colors and looks: derived from this palette (themes/schema.ts).
  const ctl = controlTokens(tok as Parameters<typeof controlTokens>[0])
  for (const [k, c] of Object.entries(ctl)) v[`--${k}`] = c
  Object.assign(v, controlVars(undefined, ctl))
  const elev = theme.effects?.elevation ?? 1
  const mix = (pct: number) => `color-mix(in oklab, ${tok.shadow} ${Math.min(90, Math.round(pct * (dark ? 1.6 : 1)))}%, transparent)`
  v['--elev-1'] = elev === 0 ? 'none' : `0 1px 2px ${mix(6 * elev)}, 0 ${2 * elev}px ${8 * elev}px ${mix(5 * elev)}`
  v['--elev-2'] = elev === 0 ? 'none' : `0 2px 4px ${mix(8 * elev)}, 0 ${10 * elev}px ${28 * elev}px ${mix(10 * elev)}`
  const motion = theme.motion ?? 'subtle'
  v['--motion-k'] = { none: '0', subtle: '1', lively: '1.6' }[motion]
  Object.assign(v, bgCss(dashOverride?.background ?? theme.background, assets, tok.bg!))

  const cardVars = (type: CardType, ov?: ThemeOverride | null): Record<string, string> => {
    const merged: CardStyle = { ...(theme.cards?.default ?? {}), ...(theme.cards?.[type] ?? {}) }
    let style = merged
    if (ov?.card) {
      const next = { ...merged, ...ov.card }
      const surf = normalizeHex(next.surface, false) ?? tok.surface!
      const ink = normalizeHex(next.ink, false) ?? tok.ink!
      if (contrast(ink, surf) < 4.5) dropped.push(`card (${type}): override would make text unreadable; ignored`)
      else style = next
    }
    const cv: Record<string, string> = {}
    // Palette overrides at card level (e.g. a different accent for one card).
    if (ov?.palette) {
      const p2 = applyPalette(ov.palette, `card (${type})`, { surface: style.surface ?? tok.surface!, ink: style.ink ?? tok.ink!, bg: tok.bg!, ...ov.palette })
      for (const k of ['accent', 'accent-ink', 'on', 'warn', 'danger', 'glow', 'line'] as const) if (ov.palette[k] && p2[k]) cv[`--${k}`] = normalizeHex(p2[k], false) ?? tok[k]!
    }
    const surf = normalizeHex(style.surface, false)
    const ink = normalizeHex(style.ink, false)
    const muted = normalizeHex(style.ink_muted, false)
    if (surf) cv['--surface'] = surf
    if (ink) {
      cv['--ink'] = ink
      cv['--ink-faint'] = `color-mix(in oklab, ${ink} 42%, transparent)`
    }
    if (muted) cv['--ink-muted'] = muted
    if (typeof style.radius === 'number') cv['--radius-m'] = px(Math.max(0, Math.min(40, style.radius)))
    if (style.border_width !== undefined || style.border) {
      const bw = Math.max(0, Math.min(4, Math.round(Number(style.border_width ?? 1)) || 0))
      cv['--outline-w'] = px(bw)
      cv['--outline'] = `${px(bw)} solid ${normalizeHex(style.border, true) ?? tok.line}`
    }
    if (Array.isArray(style.shadow)) cv['--elev-1'] = shadowCss(style.shadow)
    if (typeof style.blur === 'number' && style.blur > 0) cv['--card-blur'] = px(Math.min(24, style.blur))
    return guard(cv)
  }
  return { vars: guard(v), card: cardVars, scheme: theme.scheme, icons: theme.icons ?? 'outline', motion, density, dropped }
}

/** Section-level override: palette + background + scale as scope variables. */
export function compileSectionOverride(theme: DashboardTheme | null, ov: ThemeOverride | null | undefined): Record<string, string> {
  if (!ov) return {}
  const v: Record<string, string> = {}
  const pal = theme?.palette
  if (ov.palette) {
    // Without a dashboard theme the app's colors are unknown here, so the override must
    // bring both ink and surface for the contrast check.
    const next = { ...(pal ?? {}), ...ov.palette }
    if (next.ink && next.surface && contrast(next.ink, next.surface) >= 4.5) {
      for (const [k, c] of Object.entries(ov.palette)) {
        const n = normalizeHex(c, false)
        if (n) v[`--${k}`] = n
      }
    }
  }
  if (ov.background?.kind === 'solid') {
    const ink = pal?.ink
    const c = normalizeHex(ov.background.color, false)
    if (c && (!ink || contrast(ink, c) >= 4.5)) v['--section-bg'] = c
  }
  if (ov.background?.kind === 'gradient') {
    const stops = ov.background.stops.map((s) => `${normalizeHex(s.color, false)} ${Math.round(s.at)}%`).join(', ')
    v['--section-bg'] = `linear-gradient(${Math.round(ov.background.angle)}deg, ${stops})`
  }
  if (ov.scale !== undefined) {
    const scale = Math.max(MIN_TYPE_SCALE, Math.min(MAX_TYPE_SCALE, ov.scale))
    for (const [k, step] of Object.entries(TYPE_STEPS)) v[`--t-${k}`] = `${Math.round(step * scale * 1000) / 1000}rem`
  }
  return guard(v)
}

/** Turn an app theme (themes/schema.ts) into a dashboard theme, for "start from the app theme". */
export function fromAppTheme(app: { id: string; name: string; scheme: 'light' | 'dark'; tokens: Record<string, string | undefined>; radius?: { s?: number; m?: number; l?: number }; text?: { mark?: string } }): DashboardTheme | null {
  const palette: Record<string, string> = {}
  for (const k of [...PALETTE_KEYS, ...PALETTE_EXTRA_KEYS]) {
    const c = normalizeHex(app.tokens[k], false)
    if (c) palette[k] = c
    else if ((PALETTE_KEYS as readonly string[]).includes(k)) return null
  }
  const r = validateDashboardTheme({ format: 1, id: `${app.id}-custom`.slice(0, 41), name: `${app.name} (custom)`.slice(0, 48), scheme: app.scheme, palette, radius: app.radius })
  if (!r.ok) return null
  // Keep the app theme's headline mark color (checked again when compiled).
  const mark = app.text?.mark
  if (mark && (MARK_TOKENS as readonly string[]).includes(mark)) r.value.text = { mark: mark as MarkToken }
  return r.value
}
