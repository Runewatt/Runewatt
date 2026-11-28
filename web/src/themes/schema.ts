// Theme definition + validation. Themes are plain JSON so users can share and import them.
// See docs/ui.md for the schema reference.

export const TOKEN_KEYS = [
  'bg', // page background
  'surface', // resting card surface
  'surface-2', // raised / hovered surface, inputs
  'surface-3', // pressed / selected surface, tracks
  'ink', // primary text
  'ink-muted', // secondary text
  'line', // hairlines and outlines
  'accent', // interactive accent (links, focus, primary buttons)
  'accent-ink', // text drawn on top of accent
  'on', // "this is on/active" colour for switches, toggles, badges
  'warn',
  'danger',
  'glow', // fallback bulb colour for lights without colour info
] as const

export type TokenKey = (typeof TOKEN_KEYS)[number]

/**
 * Optional tokens added in v0.3. Themes that omit them get values derived from the core tokens
 * (see `resolveTokens`), so every theme written for v0.1/v0.2 keeps validating and rendering.
 */
export const EXTRA_TOKEN_KEYS = [
  'focus', // keyboard focus ring
  'shadow', // colour of elevation shadows (usually a deep tint of bg)
  'state-light', // a light that is on (fallback when the bulb reports no colour)
  'state-heat', // heating, warm temperatures
  'state-cool', // cooling, cold temperatures, humidity
  'state-open', // doors, windows, covers and locks that are open or unlocked
  'state-locked', // locked, closed and secured
  'state-alarm', // alarms, smoke, leaks, triggered security
  'state-motion', // motion and occupancy detected
] as const

export type ExtraTokenKey = (typeof EXTRA_TOKEN_KEYS)[number]
export type AnyTokenKey = TokenKey | ExtraTokenKey

export const FONT_CHOICES = ['bricolage', 'hyperlegible', 'system', 'serif'] as const
export type FontChoice = (typeof FONT_CHOICES)[number]

export interface Theme {
  id: string
  name: string
  scheme: 'light' | 'dark'
  tokens: Record<TokenKey, string> & Partial<Record<ExtraTokenKey, string>>
  /** One line about the theme's character, shown in the picker. */
  description?: string
  radius?: { s?: number; m?: number; l?: number }
  font?: { display?: FontChoice; body?: FontChoice }
  effects?: {
    /** Multiplier for the light glow effect, 0 disables. */
    glow?: number
    /** Draw strong outlines around surfaces (print / high-contrast looks). */
    outline?: boolean
    /** Card elevation: 0 flat, 1 soft, 2 lifted. */
    elevation?: number
  }
}

/** Fill in any optional token the theme leaves out, derived from its core tokens. */
export function resolveTokens(theme: Theme): Record<AnyTokenKey, string> {
  const t = theme.tokens
  const dark = theme.scheme === 'dark'
  return {
    ...t,
    focus: t.focus ?? t.accent,
    shadow: t.shadow ?? (dark ? '#000000' : t.ink),
    'state-light': t['state-light'] ?? t.glow,
    'state-heat': t['state-heat'] ?? t.warn,
    'state-cool': t['state-cool'] ?? t.accent,
    'state-open': t['state-open'] ?? t.warn,
    'state-locked': t['state-locked'] ?? t.on,
    'state-alarm': t['state-alarm'] ?? t.danger,
    'state-motion': t['state-motion'] ?? t.on,
  }
}

export type ValidationResult =
  | { ok: true; theme: Theme; warnings: string[] }
  | { ok: false; errors: string[] }

const COLOR_RE = new RegExp(
  [
    '^#(?:[0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$',
    '^rgba?\\(\\s*\\d{1,3}(?:\\.\\d+)?%?(?:\\s*[, ]\\s*\\d{1,3}(?:\\.\\d+)?%?){2}(?:\\s*[,/]\\s*(?:0|1|0?\\.\\d+|\\d{1,3}%))?\\s*\\)$',
    '^hsla?\\(\\s*\\d{1,3}(?:\\.\\d+)?(?:deg)?(?:\\s*[, ]\\s*\\d{1,3}(?:\\.\\d+)?%){2}(?:\\s*[,/]\\s*(?:0|1|0?\\.\\d+|\\d{1,3}%))?\\s*\\)$',
    '^oklch\\(\\s*\\d{1,3}(?:\\.\\d+)?%?\\s+\\d(?:\\.\\d+)?\\s+\\d{1,3}(?:\\.\\d+)?(?:\\s*/\\s*(?:0|1|0?\\.\\d+|\\d{1,3}%))?\\s*\\)$',
  ].join('|'),
  'i',
)

export function isColor(v: unknown): v is string {
  return typeof v === 'string' && v.length <= 64 && COLOR_RE.test(v.trim())
}

/** Parse hex / rgb() into [r,g,b] 0–255; returns null for colour forms we can't evaluate. */
export function parseRgb(color: string): [number, number, number] | null {
  const c = color.trim().toLowerCase()
  if (c.startsWith('#')) {
    let hex = c.slice(1)
    if (hex.length === 3 || hex.length === 4) hex = [...hex.slice(0, 3)].map((ch) => ch + ch).join('')
    hex = hex.slice(0, 6)
    const n = parseInt(hex, 16)
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
  }
  const m = c.match(/^rgba?\(\s*([\d.]+)\s*[, ]\s*([\d.]+)\s*[, ]\s*([\d.]+)/)
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])]
  return null
}

export function luminance([r, g, b]: [number, number, number]): number {
  const ch = (v: number) => {
    const s = v / 255
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
  }
  return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
}

export function contrastRatio(a: string, b: string): number | null {
  const ra = parseRgb(a)
  const rb = parseRgb(b)
  if (!ra || !rb) return null
  const la = luminance(ra)
  const lb = luminance(rb)
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05)
}

/** Pick readable text (near-black or near-white) for a given background. */
export function readableInk(bg: string): string {
  const rgb = parseRgb(bg)
  if (!rgb) return '#ffffff'
  return luminance(rgb) > 0.4 ? '#14161f' : '#ffffff'
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)

export function validateTheme(input: unknown): ValidationResult {
  const errors: string[] = []
  const warnings: string[] = []
  if (!isObj(input)) return { ok: false, errors: ['A theme must be a JSON object.'] }

  const { id, name, scheme, tokens, radius, font, effects, description } = input
  if (description !== undefined && (typeof description !== 'string' || description.length > 120))
    errors.push('"description" must be text of at most 120 characters.')
  if (typeof id !== 'string' || !/^[a-z0-9][a-z0-9-]{1,40}$/.test(id))
    errors.push('"id" must be 2–41 lowercase letters, numbers or dashes, e.g. "midnight-garden".')
  if (typeof name !== 'string' || name.trim().length === 0 || name.length > 48) errors.push('"name" must be 1–48 characters.')
  if (scheme !== 'light' && scheme !== 'dark') errors.push('"scheme" must be "light" or "dark".')

  const outTokens = {} as Record<TokenKey, string>
  if (!isObj(tokens)) errors.push('"tokens" must be an object of colours.')
  else {
    for (const key of TOKEN_KEYS) {
      const v = tokens[key]
      if (v === undefined) errors.push(`tokens.${key} is missing.`)
      else if (!isColor(v)) errors.push(`tokens.${key} must be a hex, rgb(), hsl() or oklch() colour; got ${JSON.stringify(v).slice(0, 40)}.`)
      else outTokens[key] = v.trim()
    }
    for (const key of EXTRA_TOKEN_KEYS) {
      const v = tokens[key]
      if (v === undefined) continue
      if (!isColor(v)) errors.push(`tokens.${key} must be a hex, rgb(), hsl() or oklch() colour; got ${JSON.stringify(v).slice(0, 40)}.`)
      else (outTokens as Record<string, string>)[key] = v.trim()
    }
    const known = [...TOKEN_KEYS, ...EXTRA_TOKEN_KEYS] as readonly string[]
    for (const key of Object.keys(tokens)) if (!known.includes(key)) warnings.push(`tokens.${key} is not a known token and was ignored.`)
  }

  let outRadius: Theme['radius']
  if (radius !== undefined) {
    if (!isObj(radius)) errors.push('"radius" must be an object like {"s": 6, "m": 12, "l": 22}.')
    else {
      outRadius = {}
      for (const k of ['s', 'm', 'l'] as const) {
        const v = radius[k]
        if (v === undefined) continue
        if (typeof v !== 'number' || !Number.isFinite(v) || v < 0 || v > 48) errors.push(`radius.${k} must be a number of pixels between 0 and 48.`)
        else outRadius[k] = v
      }
    }
  }

  let outFont: Theme['font']
  if (font !== undefined) {
    if (!isObj(font)) errors.push('"font" must be an object.')
    else {
      outFont = {}
      for (const k of ['display', 'body'] as const) {
        const v = font[k]
        if (v === undefined) continue
        if (!(FONT_CHOICES as readonly unknown[]).includes(v)) errors.push(`font.${k} must be one of ${FONT_CHOICES.join(', ')}.`)
        else outFont[k] = v as FontChoice
      }
    }
  }

  let outEffects: Theme['effects']
  if (effects !== undefined) {
    if (!isObj(effects)) errors.push('"effects" must be an object.')
    else {
      outEffects = {}
      if (effects.glow !== undefined) {
        if (typeof effects.glow !== 'number' || effects.glow < 0 || effects.glow > 2) errors.push('effects.glow must be a number from 0 to 2.')
        else outEffects.glow = effects.glow
      }
      if (effects.elevation !== undefined) {
        if (typeof effects.elevation !== 'number' || effects.elevation < 0 || effects.elevation > 2) errors.push('effects.elevation must be a number from 0 to 2.')
        else outEffects.elevation = effects.elevation
      }
      if (effects.outline !== undefined) {
        if (typeof effects.outline !== 'boolean') errors.push('effects.outline must be true or false.')
        else outEffects.outline = effects.outline
      }
    }
  }

  if (errors.length === 0) {
    const pairs: [TokenKey, TokenKey, number, 'error' | 'warn'][] = [
      ['ink', 'bg', 4.5, 'error'],
      ['ink', 'surface', 4.5, 'error'],
      ['ink-muted', 'surface', 3, 'warn'],
      ['accent-ink', 'accent', 4.5, 'warn'],
    ]
    for (const [fg, bg, min, level] of pairs) {
      const r = contrastRatio(outTokens[fg], outTokens[bg])
      if (r === null) {
        if (level === 'error') warnings.push(`Couldn't check contrast of ${fg} on ${bg}; use hex or rgb() to enable the check.`)
        continue
      }
      if (r < min) {
        const msg = `${fg} on ${bg} has a contrast of ${r.toFixed(1)}:1; it needs at least ${min}:1 to stay readable.`
        if (level === 'error') errors.push(msg)
        else warnings.push(msg)
      }
    }
  }

  if (errors.length) return { ok: false, errors }
  const theme: Theme = { id: id as string, name: (name as string).trim(), scheme: scheme as Theme['scheme'], tokens: outTokens }
  if (typeof description === 'string' && description.trim()) theme.description = description.trim()
  if (outRadius) theme.radius = outRadius
  if (outFont) theme.font = outFont
  if (outEffects) theme.effects = outEffects
  return { ok: true, theme, warnings }
}

export interface AuditRow {
  fg: AnyTokenKey
  bg: AnyTokenKey
  ratio: number | null
  min: number
  pass: boolean
}

/**
 * The full contrast audit for a theme, at WCAG AA: 4.5:1 for text, 3:1 for controls and state
 * colours drawn on cards. Built-in themes must pass every row (enforced in tests); imported
 * themes only hard-fail on the rows `validateTheme` treats as errors.
 */
export function auditTheme(theme: Theme): AuditRow[] {
  const t = resolveTokens(theme)
  const rows: [AnyTokenKey, AnyTokenKey, number][] = [
    ['ink', 'bg', 4.5],
    ['ink', 'surface', 4.5],
    ['ink', 'surface-2', 4.5],
    ['ink-muted', 'surface', 4.5],
    ['ink-muted', 'bg', 4.5],
    ['accent-ink', 'accent', 4.5],
    ['accent', 'surface', 3],
    ['accent', 'bg', 3],
    ['on', 'surface', 3],
    ['focus', 'bg', 3],
    ['warn', 'surface', 3],
    ['danger', 'surface', 3],
    ['state-heat', 'surface', 3],
    ['state-cool', 'surface', 3],
    ['state-open', 'surface', 3],
    ['state-locked', 'surface', 3],
    ['state-alarm', 'surface', 3],
    ['state-motion', 'surface', 3],
  ]
  return rows.map(([fg, bg, min]) => {
    const ratio = contrastRatio(t[fg], t[bg])
    return { fg, bg, ratio, min, pass: ratio === null ? false : ratio >= min }
  })
}
