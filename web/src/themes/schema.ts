// Theme definition + validation. Themes are plain JSON so users can share and import them.
// See docs/ui.md for the schema reference.

import { num, t as tr } from '@/i18n'
import { isPlainText } from './text'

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
  'on', // "this is on/active" color for switches, toggles, badges
  'warn',
  'danger',
  'glow', // fallback bulb color for lights without color info
] as const

export type TokenKey = (typeof TOKEN_KEYS)[number]

/**
 * Optional tokens added in v0.3. Themes that omit them get values derived from the core tokens
 * (see `resolveTokens`), so every theme written for v0.1/v0.2 keeps validating and rendering.
 */
export const EXTRA_TOKEN_KEYS = [
  'selection', // selected controls and navigation
  'selection-ink', // text and checkmarks on selection fills
  'link', // readable inline links, independent of button accents
  'notice', // first steps and new-feature indicators
  'notice-ink', // text on notice badges
  'focus', // keyboard focus ring
  'shadow', // color of elevation shadows (usually a deep tint of bg)
  'state-light', // a light that is on (fallback when the bulb reports no color)
  'state-heat', // heating, warm temperatures
  'state-cool', // cooling, cold temperatures, humidity
  'state-open', // doors, windows, covers and locks that are open or unlocked
  'state-locked', // locked, closed and secured
  'state-alarm', // alarms, smoke, leaks, triggered security
  'state-motion', // motion and occupancy detected
] as const

export type ExtraTokenKey = (typeof EXTRA_TOKEN_KEYS)[number]

/**
 * Optional colors for form controls and gauges, so a theme can draw them in its own colors rather
 * than the generic ones. Each defaults to a palette token (`resolveTokens`), so themes that leave
 * them out look as they did.
 */
export const CONTROL_TOKEN_KEYS = [
  'control-on', // the fill of a switch that is on, a ticked box, a chosen radio, a slider's filled part (default: on)
  'control-on-ink', // the knob and tick drawn on control-on (default: readable on it)
  'control-off', // the track of a switch that is off, an empty box, a slider's empty part (default: surface-3)
  'control-knob', // a switch's knob while off, a slider's thumb (default: ink)
  'control-edge', // the outline of tracks, boxes and radios (default: ink over line)
  'gauge-track', // the unlit part of gauges, meters and progress bars (default: surface-3)
  'gauge-fill', // a gauge's lit part and progress bars, unless a band or severity colors it (default: accent)
  'gauge-needle', // a dial's needle, pointer and knob (default: ink)
  'gauge-tick', // a dial's numbered major marks (default: ink-muted)
  'scrollbar', // the scrollbar thumb (default: ink-muted over line)
] as const
export type ControlTokenKey = (typeof CONTROL_TOKEN_KEYS)[number]
export type AnyTokenKey = TokenKey | ExtraTokenKey | ControlTokenKey

/**
 * How on controls are filled (`controls.fill`): solidly with `control-on` (the knob or tick in
 * `control-on-ink`), or as a tint of it with the knob, tick and outline in `control-on` itself,
 * like a lit tube on a dark panel.
 */
export const CONTROL_FILLS = ['solid', 'tint'] as const
export type ControlFill = (typeof CONTROL_FILLS)[number]

/** The ends of gauge arcs, meter bars, progress bars and slider tracks (`controls.caps`). */
export const CAP_STYLES = ['round', 'square'] as const
export type CapStyle = (typeof CAP_STYLES)[number]
/** The widest outline `controls.edge` may give tracks, boxes and radios, in px. */
export const MAX_CONTROL_EDGE = 3

/**
 * Typefaces a theme can name. The later ones are self-hosted faces for period styles: `deco` (a
 * 1920s geometric display face), `slab` (slab serif), `pixel` (a bitmap terminal face, for
 * headings), `typewriter`, `condensed` (a condensed grotesk), `geometric` (a 1920s geometric
 * sans), `oldstyle` (a soft old-style serif), `wide` (a wide techno face, for headings),
 * `grotesk` (a tight neo-grotesk sans), `script` (a sign-painter script, for headings) and
 * `humanist` (a warm face with a pen's contrast).
 */
export const FONT_CHOICES = [
  'bricolage', 'hyperlegible', 'system', 'serif', 'mono', 'rounded', 'comic',
  'deco', 'slab', 'pixel', 'typewriter', 'condensed', 'geometric', 'oldstyle', 'wide',
  'grotesk', 'script', 'humanist',
] as const
export type FontChoice = (typeof FONT_CHOICES)[number]

/**
 * Where a theme from a theme pack can use one of the pack's own fonts (`font.faces`): headings,
 * body text, numbers (which follow `display` when unset) and `mono`, for eyebrows, captions and
 * code tags (which keep the other faces when unset). The built-in `font.display`, `font.body` and
 * `font.mono` are the fallback where the face isn't loaded: a theme exported without its pack, or
 * before the face arrives.
 */
export const FACE_SLOTS = ['display', 'body', 'numbers', 'mono'] as const
export type FaceSlot = (typeof FACE_SLOTS)[number]

/** A font family name that's safe in CSS (`valid_family` in runewatt-pkg). */
export function isFamilyName(v: unknown): v is string {
  return typeof v === 'string' && v.length <= 40 && /^[A-Za-z0-9][A-Za-z0-9 -]*$/.test(v) && !v.endsWith(' ') && !v.includes('  ')
}

/**
 * Page backdrops, drawn by Runewatt from the theme's colors (apply.ts `pageArt`): a theme names a
 * pattern and gives colors, never CSS or an image.
 * - mesh: soft blobs of color (what glass looks best over)
 * - stars: a night sky
 * - grid, dots, stripes, checker: repeating patterns, `size` px apart
 * - sunset: a sky fading into a glowing perspective-free horizon grid
 * - grain: paper fiber specks in every color
 * - halftone: a dot screen that fades out across the page
 * - shapes: a big circle, quarter disc and wedge, one color each
 * - terrazzo: confetti chips in every color
 * - sunburst: thin rays fanning up from below the page
 * - waves: rows of scalloped lines
 * - columns: a layout grid of columns and gutters, every other column tinted
 * - cells: round cells packed like a honeycomb
 * - bands: racing stripes, a band of each color `size` px tall across the page below the middle
 * - skyscape: the live sky over the home (sun, moon and stars where they are, the weather
 *   outside), drawn by the app with WebGPU (src/skyscape) and kept between the darkest and the
 *   brightest of the colors; the colors are the night tint, the brightest the sky may get, and
 *   the land. Without WebGPU it's a gradient for the hour and the weather.
 */
export const BACKDROP_PATTERNS = [
  'mesh', 'stars', 'grid', 'dots', 'stripes', 'checker', 'sunset',
  'grain', 'halftone', 'shapes', 'terrazzo', 'sunburst', 'waves', 'columns', 'cells', 'bands', 'skyscape',
] as const
export type BackdropPattern = (typeof BACKDROP_PATTERNS)[number]

/**
 * Card edges: a hairline, a raised 3D bevel, thick ink lines with a hard offset shadow, a double
 * rule, a dashed (stitched) line, a groove cut into the page, or a heavy rule across the top
 * (`rule`, like a section head in a printed grid).
 */
export const BORDER_STYLES = ['line', 'bevel', 'brutal', 'double', 'dashed', 'engraved', 'rule'] as const
export type BorderStyle = (typeof BORDER_STYLES)[number]

/**
 * The shape of rounded corners, sized by `radius`: rounded, cut off at 45° (`bevel`), cut in
 * one square step (`notch`), curved inward (`scoop`), a squircle, a leaf (`leaf`: the top-left
 * and bottom-right corners round, the other two square) or a chamfer (`chamfer`: the top-right and
 * bottom-left corners cut at 45°, the other two square). Browsers that can't draw a shape get
 * the nearest they can: small round corners for bevel, notch and scoop (and a chamfer's cut
 * ones), round ones for a squircle, and the square corners of a leaf or a chamfer stay square. Pills and dots stay round unless `pills`
 * and `dots` say otherwise.
 */
/** `staggered` is a chamfer whose cut corners alternate from one card to the next (styles/tiles.css). */
export const CORNER_SHAPES = ['round', 'bevel', 'notch', 'scoop', 'squircle', 'leaf', 'chamfer', 'staggered'] as const
export type CornerShape = (typeof CORNER_SHAPES)[number]

/**
 * Pills (buttons, chips, badges, tabs, search fields, switch and slider tracks): fully round, or
 * with the theme's small radius and corner shape (`corners`), like keys on a panel.
 */
export const PILL_SHAPES = ['round', 'corners'] as const
export type PillShape = (typeof PILL_SHAPES)[number]

/**
 * Dots and round knobs (status lights, switch and slider thumbs, icon buttons, avatars): round, or
 * square with the theme's small radius and corner shape (`square`). Spinners, map pins and color
 * pickers stay round.
 */
export const DOT_SHAPES = ['round', 'square'] as const
export type DotShape = (typeof DOT_SHAPES)[number]

/**
 * How cards cast shadows, scaled by `elevation`: soft and blurred, a hard offset print (`hard`),
 * a long diagonal shadow, pressed into the page, or a glossy top sheen with a soft drop.
 */
export const SHADOW_STYLES = ['soft', 'hard', 'long', 'pressed', 'gloss'] as const
export type ShadowStyle = (typeof SHADOW_STYLES)[number]

/** The keyboard focus ring's line: solid, a double line, dashed or dotted. */
export const FOCUS_RINGS = ['solid', 'double', 'dashed', 'dotted'] as const
export type FocusRing = (typeof FOCUS_RINGS)[number]

/**
 * What fills selected tabs, chips and segmented choices: the ink color (with the page color on
 * it), or the theme's `selection` color with `selection-ink`.
 */
export const SELECTED_FILLS = ['ink', 'selection'] as const
export type SelectedFill = (typeof SELECTED_FILLS)[number]

/**
 * How lit controls show a light that is on: filled with `state-light`, or a soft tint of it with
 * the light color, deepened until it reads, as text.
 */
export const LIT_STYLES = ['fill', 'tint'] as const
export type LitStyle = (typeof LIT_STYLES)[number]

/**
 * The color card edges are drawn in (`border`, including the top `rule`): the hairline color, or
 * one of the theme's accent, glow, on or selection colors for lit, neon edges.
 */
export const EDGE_COLORS = ['line', 'accent', 'glow', 'on', 'selection'] as const
export type EdgeColor = (typeof EDGE_COLORS)[number]

/** The most edge colors `effects.edges` may list for cards to take in turn (at least 2). */
export const MAX_EDGE_CYCLE = 4

/**
 * How a thermostat draws its scale (`widgets.gauge`): a smooth arc with a round knob, or a ruled
 * dial with tick marks, numbered majors, a pointer for the reading and a notch for the target.
 */
export const GAUGE_STYLES = ['arc', 'ticks'] as const
export type GaugeStyle = (typeof GAUGE_STYLES)[number]

/**
 * How rows of keys on tiles are set (`widgets.keys`): a thermostat's modes and target, a player's
 * transport, a cover's buttons. Separate rounded keys, a joined bank of square keys, framed in
 * `line` and lettered like captions (`labels`), or keys in one pill-shaped track with the selected
 * key raised as a `surface` pill.
 */
export const KEY_STYLES = ['separate', 'bank', 'rounded'] as const
export type KeyStyle = (typeof KEY_STYLES)[number]

/** Sliders (`widgets.slider`): a round knob on a smooth track, or a flat bar on a stepped track. */
export const SLIDER_STYLES = ['round', 'bar'] as const
export type SliderStyle = (typeof SLIDER_STYLES)[number]

/** Tile history charts (`widgets.chart`): a smooth line, steps, or bars. */
export const CHART_STYLES = ['line', 'steps', 'bars'] as const
export type ChartStyle = (typeof CHART_STYLES)[number]

/** A tag on tile titles (`widgets.tag`): none, or a short code made from the entity ("L-07"). */
export const TILE_TAGS = ['none', 'code'] as const
export type TileTag = (typeof TILE_TAGS)[number]

/**
 * How a dashboard's button-row cards draw their actions unless a card picks (`widgets.actions`):
 * small chips in a row, or big tiles with an icon, a title and a subtitle in a grid.
 */
export const ACTION_STYLES = ['chips', 'tiles'] as const
export type ActionStyle = (typeof ACTION_STYLES)[number]

/**
 * How dashboard gauge cards draw their value (`widgets.meter`): a smooth arc with round caps, a
 * ruled arc of square ticks lit up to the value, a row of LED segments under a readout, or a flat
 * square-ended bar under a readout. A card's own `style` option wins over the theme's.
 */
export const METER_STYLES = ['arc', 'ticks', 'segments', 'bar'] as const
export type MeterStyle = (typeof METER_STYLES)[number]

/**
 * How a hero picture card frames its artwork (`widgets.picture`): plain, or a HUD with a fine
 * grid in the accent, a veil of the page color toward the glow, a vignette and corner brackets.
 */
export const PICTURE_FRAMES = ['plain', 'hud'] as const
export type PictureFrame = (typeof PICTURE_FRAMES)[number]

/** Palette tokens a theme may color a dashboard headline's marked span with (`text.mark`). */
export const MARK_TOKENS = ['accent', 'on', 'warn', 'danger', 'glow'] as const
export type MarkToken = (typeof MARK_TOKENS)[number]
/** Theme text lengths in characters (`text`, a dashboard's `title_mark`; theme_text.rs). */
export const MAX_BRAND_LEN = 24
export const MAX_SUBTITLE_LEN = 80
export const MAX_TITLE_MARK_LEN = 60
/** The marked span is headline-sized: the large-text floor, on the page. */
export const MIN_MARK_CONTRAST = 3

/** The `widgets` settings and their choices; the first choice is the default. */
export const WIDGET_CHOICES = [['gauge', GAUGE_STYLES], ['keys', KEY_STYLES], ['slider', SLIDER_STYLES], ['chart', CHART_STYLES], ['tag', TILE_TAGS], ['actions', ACTION_STYLES], ['meter', METER_STYLES], ['picture', PICTURE_FRAMES]] as const

/** Text weights a theme can set (`weights`), with their allowed range (app_theme.rs). */
export const WEIGHT_RANGES = [['body', 300, 500], ['label', 400, 700], ['strong', 500, 800]] as const

/** Heading lettercase: as written, all capitals, or small capitals. */
export const HEADING_CASES = ['normal', 'upper', 'small-caps'] as const
export type HeadingCase = (typeof HEADING_CASES)[number]

/** Where an area's photo goes on its card: behind the text, a band at the top, or nowhere. */
export const PHOTO_LAYOUTS = ['cover', 'top', 'hidden'] as const
export type PhotoLayout = (typeof PHOTO_LAYOUTS)[number]

/** How a top band is framed: edge to edge, inset with rounded corners, or an arch. */
export const PHOTO_FRAMES = ['flush', 'inset', 'arch'] as const
export type PhotoFrame = (typeof PHOTO_FRAMES)[number]

/** What darkens a cover photo under the text: black, or the theme's accent. */
export const PHOTO_OVERLAYS = ['shade', 'tint'] as const
export type PhotoOverlay = (typeof PHOTO_OVERLAYS)[number]

/** What a top band shows for an area without a photo: nothing, or the area's icon on a tint or on the theme's texture. */
export const PHOTO_FALLBACKS = ['none', 'tint', 'texture'] as const
export type PhotoFallback = (typeof PHOTO_FALLBACKS)[number]

/**
 * Where a top band's card shows the area's temperature: on the line under the name, or as a badge
 * on the band (the line then counts the area's devices).
 */
export const PHOTO_READINGS = ['line', 'badge'] as const
export type PhotoReading = (typeof PHOTO_READINGS)[number]

/** The shade over a cover photo when the theme gives none, and the least it may be. */
export const DEFAULT_PHOTO_SHADE = 0.62
export const MIN_PHOTO_SHADE = 0.55
/**
 * How a pack image lies behind the page: tiled at `size` px (a texture), or covering the window
 * as artwork, centered and fixed.
 */
export const TEXTURE_FITS = ['tile', 'cover'] as const
export type TextureFit = (typeof TEXTURE_FITS)[number]
/** The most of `bg` a texture's veil lays over it (1 would hide it). */
export const MAX_TEXTURE_VEIL = 0.95
/** Muted nav text: the nav ink this much over the nav background. */
export const NAV_MUTED = 0.74
/** The selected nav item: the nav ink this much over the nav background. */
export const NAV_SELECTION = 0.14
/**
 * How the navigation rail and phone menu are framed: `none` (a plain column in the nav colors)
 * or `elbow` (flat color blocks on the page, the rail joined by a rounded corner to a bar across
 * the top of the page, like a sci-fi console). Kept in step with the server.
 */
export const NAV_FRAMES = ['none', 'elbow'] as const
export type NavFrame = (typeof NAV_FRAMES)[number]
/** The most colors `nav.blocks` may list. */
export const MAX_NAV_BLOCKS = 6

export interface Theme {
  id: string
  name: string
  scheme: 'light' | 'dark'
  tokens: Record<TokenKey, string> & Partial<Record<ExtraTokenKey | ControlTokenKey, string>>
  /** One line about the theme's character, shown in the picker. */
  description?: string
  /**
   * The id of the theme this one is a palette of (same scheme): the picker shows it as a swatch
   * under that theme's card instead of a card of its own. Theme packs use it to ship one look in
   * several color schemes.
   */
  family?: string
  /**
   * How form controls and gauges are drawn: `fill` (see CONTROL_FILLS, `solid` by default), a
   * `glow` of `control-on` around on controls and slider thumbs (0–1, 0 by default), the `edge`
   * outline width of tracks, boxes and radios (0–MAX_CONTROL_EDGE px; 0 by default, boxes and
   * radios keep at least 1.5) and the `caps` of gauge arcs and bars (see CAP_STYLES, `round`).
   */
  controls?: { fill?: ControlFill; glow?: number; edge?: number; caps?: CapStyle }
  radius?: { s?: number; m?: number; l?: number }
  /** `mono` (optional) sets eyebrows, captions and code tags; without it they keep the other faces. */
  font?: { display?: FontChoice; body?: FontChoice; mono?: FontChoice; faces?: Partial<Record<FaceSlot, string>> }
  effects?: {
    /** Multiplier for the light glow effect, 0 disables. */
    glow?: number
    /** Draw strong outlines around surfaces (print / high-contrast looks). */
    outline?: boolean
    /** Card elevation: 0 flat, 1 soft, 2 lifted. */
    elevation?: number
    /** How card edges are drawn (`line` is the outline above). */
    border?: BorderStyle
    /** The color card edges are drawn in (see EDGE_COLORS); `line` by default. */
    edge?: EdgeColor
    /**
     * Edge colors cards and tiles take in turn, 2 to MAX_EDGE_CYCLE of EDGE_COLORS: the first
     * card in a row gets the first, the next the second, and so on round. `edge` still colors
     * everything else drawn with the theme's outline.
     */
    edges?: EdgeColor[]
    /** Text glows in the accent color, 0–1 (neon, CRT). */
    textGlow?: number
    /** Faint CRT scanlines over everything. */
    scanlines?: boolean
    /** Corner shape for cards, buttons and fields (see CORNER_SHAPES). */
    corners?: CornerShape
    /** How pills are drawn (see PILL_SHAPES); `round` by default. */
    pills?: PillShape
    /** How dots and round knobs are drawn (see DOT_SHAPES); `round` by default. */
    dots?: DotShape
    /** Shadow style for cards (see SHADOW_STYLES). */
    shadow?: ShadowStyle
    /** How the keyboard focus ring is drawn (see FOCUS_RINGS). */
    focusRing?: FocusRing
    /** What fills selected tabs, chips and segments (see SELECTED_FILLS). */
    selected?: SelectedFill
    /** How lit controls show a light that is on (see LIT_STYLES); `fill` by default. */
    lit?: LitStyle
    /** Line weight of outline icons, 1–3 (1.75 by default). */
    iconStroke?: number
  }
  /**
   * How headings are set: `case`, `tracking` (letter spacing in em, -0.05 to 0.3), `weight`
   * (300 to 900), whether section headings show their icon (`icons`, true by default) and
   * whether they run into a rounded bar in the accent color across the rest of the line (`bar`,
   * false by default), or sit over a hairline rule with a short glowing stub under the title
   * (`rule`, false by default).
   */
  headings?: { case?: HeadingCase; tracking?: number; weight?: number; icons?: boolean; bar?: boolean; rule?: boolean }
  /**
   * How heavy text is drawn: `body` text (300–500, 400 by default), `label`s such as tile names,
   * chips and field labels (400–700, 600 by default) and `strong` text such as buttons, tabs,
   * navigation and values (500–800, 700 by default).
   */
  weights?: { body?: number; label?: number; strong?: number }
  /**
   * How small captions are set: the line over a field, a card's kind or source, a section's note
   * and the hero's greeting. `case` and `tracking` (letter spacing in em, -0.05 to 0.3) work as
   * they do for headings; `font` is which of the theme's faces they use (see FACE_SLOTS; the
   * `mono` face when the theme has one, else `body`, by default).
   */
  labels?: { case?: HeadingCase; tracking?: number; font?: FaceSlot }
  /** A pattern behind everything, in the theme's own colors. */
  backdrop?: { pattern: BackdropPattern; colors: string[]; size?: number }
  /**
   * See-through surfaces that blur what's behind them. `opacity` is how much of the surface
   * color shows (0.4–0.95); `blur` is in px (0–32). Text contrast is checked against the surface
   * mixed over each backdrop color.
   */
  glass?: { opacity: number; blur: number }
  /**
   * How area photos sit on area cards. `layout` cover (behind the text, under a `shade` of black
   * or a `tint` of the accent, 0.55–0.85), top (a band `height` px tall, 72–240, framed `flush`,
   * `inset` or as an `arch`; `fallback` says what an area without a photo shows there, `reading`
   * whether the temperature sits on it as a badge) or hidden.
   */
  photos?: { layout?: PhotoLayout; frame?: PhotoFrame; height?: number; shade?: number; overlay?: PhotoOverlay; fallback?: PhotoFallback; reading?: PhotoReading }
  /**
   * The navigation rail's (and phone menu's) own background and text color, and optionally the
   * selected item's fill (by default the ink at NAV_SELECTION over the background) and the text
   * and icon on it (`selectedInk`, by default the nav ink), like dark text on a bright block. `frame`
   * says how the rail is drawn (see NAV_FRAMES); an `elbow` frame fills its links, in turn, with
   * the `blocks` colors (1 to MAX_NAV_BLOCKS, `bg` by default), and the nav ink must read on
   * each of them.
   */
  nav?: { bg: string; ink: string; selected?: string; selectedInk?: string; frame?: NavFrame; blocks?: string[] }
  /**
   * The form of tile widgets (see GAUGE_STYLES, KEY_STYLES, SLIDER_STYLES, CHART_STYLES and
   * TILE_TAGS), of dashboard button rows (ACTION_STYLES), gauge cards (METER_STYLES) and hero
   * pictures (PICTURE_FRAMES); each defaults to its first choice.
   */
  widgets?: { gauge?: GaugeStyle; keys?: KeyStyle; slider?: SliderStyle; chart?: ChartStyle; tag?: TileTag; actions?: ActionStyle; meter?: MeterStyle; picture?: PictureFrame }
  /**
   * Big readings (a thermostat's temperature and target, sensor values, a player's times) sit in
   * an inset window of `bg` with `ink` digits in the numbers face. The ink must reach 4.5:1.
   */
  readout?: { bg: string; ink: string }
  /**
   * Theme text (themes/text.ts), all plain text: a `brand` at the top of the navigation rail
   * (MAX_BRAND_LEN), a `subtitle` under the page headline (MAX_SUBTITLE_LEN), and the token
   * that colors a dashboard headline's marked span (`mark`, MARK_TOKENS, 3:1 on the page).
   */
  text?: { brand?: string; subtitle?: string; mark?: MarkToken }
  /**
   * An image from the theme's pack behind the page: a small one tiled `size` px wide (16–512), or
   * artwork covering the window (`fit: "cover"`). `veil` (0–MAX_TEXTURE_VEIL) lays `bg` over it at
   * that opacity, so busy artwork can sit quietly behind the text. Served by the server as
   * `asset:<id>` after it checked that ink reads over it (veil included), so it's drawn only for
   * themes from an installed pack (themes/packSync.ts).
   */
  texture?: { image: string; size?: number; fit?: TextureFit; veil?: number }
}

/** Fill in any optional token the theme leaves out, derived from its core tokens. */
export function resolveTokens(theme: Theme): Record<AnyTokenKey, string> {
  const t = theme.tokens
  const dark = theme.scheme === 'dark'
  const base = {
    ...t,
    selection: t.selection ?? t.accent,
    'selection-ink': t['selection-ink'] ?? (t.selection ? readableInk(t.selection) : t['accent-ink']),
    link: t.link ?? mixOver(t.accent, t.ink, 0.35) ?? t.ink,
    notice: t.notice ?? t.accent,
    'notice-ink': t['notice-ink'] ?? (t.notice ? readableInk(t.notice) : t['accent-ink']),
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
  return { ...base, ...controlTokens(base) }
}

/** The control and gauge colors (CONTROL_TOKEN_KEYS) a palette gives or implies. */
export function controlTokens(t: Partial<Record<AnyTokenKey, string>> & Record<TokenKey, string>): Record<ControlTokenKey, string> {
  const on = t['control-on'] ?? t.on
  // The ink the theme already pairs with this color, else whichever of its page and ink reads better on it.
  const best = [t.bg, t.ink].map((c) => [c, contrastRatio(c, on)] as const).sort((a, b) => (b[1] ?? 0) - (a[1] ?? 0))[0]!
  const onInk = on === t.accent ? t['accent-ink'] : on === t.selection && t['selection-ink'] ? t['selection-ink'] : best[1] === null ? readableInk(on) : best[0]
  return {
    'control-on': on,
    'control-on-ink': t['control-on-ink'] ?? onInk,
    'control-off': t['control-off'] ?? t['surface-3'],
    'control-knob': t['control-knob'] ?? t.ink,
    'control-edge': t['control-edge'] ?? mixOver(t.ink, t.line, 0.34) ?? t.line,
    'gauge-track': t['gauge-track'] ?? t['surface-3'],
    'gauge-fill': t['gauge-fill'] ?? t.accent,
    'gauge-needle': t['gauge-needle'] ?? t.ink,
    'gauge-tick': t['gauge-tick'] ?? t['ink-muted'],
    scrollbar: t.scrollbar ?? mixOver(t['ink-muted'], t.line, 0.5) ?? t['ink-muted'],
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

/** Parse hex / rgb() into [r,g,b] 0–255; returns null for color forms we can't evaluate. */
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
  if (!isObj(input)) return { ok: false, errors: [tr('ty.object')] }

  const { id, name, scheme, tokens, radius, font, effects, description, backdrop, glass, headings, weights, labels, photos, nav, texture, widgets, readout, text, family, controls } = input
  if (description !== undefined && (typeof description !== 'string' || description.length > 120))
    errors.push(tr('ty.text_max', { key: '"description"', max: 120 }))
  if (typeof id !== 'string' || !/^[a-z0-9][a-z0-9-]{1,40}$/.test(id))
    errors.push(tr('ty.id', { key: '"id"', example: '"midnight-garden"' }))
  if (typeof name !== 'string' || name.trim().length === 0 || name.length > 48) errors.push(tr('ty.chars', { key: '"name"', min: 1, max: 48 }))
  if (scheme !== 'light' && scheme !== 'dark') errors.push(tr('ty.either', { key: '"scheme"', a: '"light"', b: '"dark"' }))

  const outTokens = {} as Record<TokenKey, string>
  if (!isObj(tokens)) errors.push(tr('ty.colors_obj', { key: '"tokens"' }))
  else {
    for (const key of TOKEN_KEYS) {
      const v = tokens[key]
      if (v === undefined) errors.push(tr('ty.missing', { key: `tokens.${key}` }))
      else if (!isColor(v)) errors.push(tr('ty.color', { key: `tokens.${key}`, value: JSON.stringify(v).slice(0, 40) }))
      else outTokens[key] = v.trim()
    }
    for (const key of [...EXTRA_TOKEN_KEYS, ...CONTROL_TOKEN_KEYS]) {
      const v = tokens[key]
      if (v === undefined) continue
      if (!isColor(v)) errors.push(tr('ty.color', { key: `tokens.${key}`, value: JSON.stringify(v).slice(0, 40) }))
      else (outTokens as Record<string, string>)[key] = v.trim()
    }
    const known = [...TOKEN_KEYS, ...EXTRA_TOKEN_KEYS, ...CONTROL_TOKEN_KEYS] as readonly string[]
    for (const key of Object.keys(tokens)) if (!known.includes(key)) warnings.push(tr('ty.unknown_token', { key: `tokens.${key}` }))
  }

  if (family !== undefined && (typeof family !== 'string' || !/^[a-z0-9][a-z0-9-]{1,40}$/.test(family)))
    errors.push(tr('ty.id', { key: '"family"', example: '"midnight-garden"' }))

  let outControls: Theme['controls']
  if (controls !== undefined) {
    if (!isObj(controls)) errors.push(tr('ty.object_like', { key: '"controls"', example: '{"fill": "tint", "glow": 0.6, "edge": 1.5, "caps": "square"}' }))
    else {
      outControls = {}
      if (controls.fill !== undefined) {
        if (!(CONTROL_FILLS as readonly unknown[]).includes(controls.fill)) errors.push(tr('ty.one_of', { key: 'controls.fill', list: CONTROL_FILLS.join(', ') }))
        else outControls.fill = controls.fill as ControlFill
      }
      if (controls.caps !== undefined) {
        if (!(CAP_STYLES as readonly unknown[]).includes(controls.caps)) errors.push(tr('ty.one_of', { key: 'controls.caps', list: CAP_STYLES.join(', ') }))
        else outControls.caps = controls.caps as CapStyle
      }
      if (controls.glow !== undefined) {
        if (typeof controls.glow !== 'number' || !(controls.glow >= 0 && controls.glow <= 1)) errors.push(tr('ty.number', { key: 'controls.glow', min: 0, max: 1 }))
        else outControls.glow = controls.glow
      }
      if (controls.edge !== undefined) {
        if (typeof controls.edge !== 'number' || !(controls.edge >= 0 && controls.edge <= MAX_CONTROL_EDGE)) errors.push(tr('ty.pixels', { key: 'controls.edge', min: 0, max: MAX_CONTROL_EDGE }))
        else outControls.edge = controls.edge
      }
      for (const k of Object.keys(controls)) if (!['fill', 'glow', 'edge', 'caps'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `controls.${k}` }))
    }
  }

  let outRadius: Theme['radius']
  if (radius !== undefined) {
    if (!isObj(radius)) errors.push(tr('ty.object_like', { key: '"radius"', example: '{"s": 6, "m": 12, "l": 22}' }))
    else {
      outRadius = {}
      for (const k of ['s', 'm', 'l'] as const) {
        const v = radius[k]
        if (v === undefined) continue
        if (typeof v !== 'number' || !Number.isFinite(v) || v < 0 || v > 48) errors.push(tr('ty.pixels', { key: `radius.${k}`, min: 0, max: 48 }))
        else outRadius[k] = v
      }
    }
  }

  let outFont: Theme['font']
  if (font !== undefined) {
    if (!isObj(font)) errors.push(tr('ty.object_key', { key: '"font"' }))
    else {
      outFont = {}
      for (const k of ['display', 'body', 'mono'] as const) {
        const v = font[k]
        if (v === undefined) continue
        if (!(FONT_CHOICES as readonly unknown[]).includes(v)) errors.push(tr('ty.one_of', { key: `font.${k}`, list: FONT_CHOICES.join(', ') }))
        else outFont[k] = v as FontChoice
      }
      const faces = font.faces
      if (faces !== undefined) {
        if (!isObj(faces)) errors.push(tr('ty.object_key', { key: 'font.faces' }))
        else {
          const out: Partial<Record<FaceSlot, string>> = {}
          for (const k of Object.keys(faces)) {
            const v = faces[k]
            if (!(FACE_SLOTS as readonly string[]).includes(k)) warnings.push(tr('ty.unknown_setting', { key: `font.faces.${k}` }))
            else if (!isFamilyName(v)) errors.push(tr('ty.face', { key: `font.faces.${k}` }))
            else out[k as FaceSlot] = v
          }
          outFont.faces = out
        }
      }
    }
  }

  let outEffects: Theme['effects']
  if (effects !== undefined) {
    if (!isObj(effects)) errors.push(tr('ty.object_key', { key: '"effects"' }))
    else {
      outEffects = {}
      if (effects.glow !== undefined) {
        if (typeof effects.glow !== 'number' || effects.glow < 0 || effects.glow > 2) errors.push(tr('ty.number', { key: 'effects.glow', min: 0, max: 2 }))
        else outEffects.glow = effects.glow
      }
      if (effects.elevation !== undefined) {
        if (typeof effects.elevation !== 'number' || effects.elevation < 0 || effects.elevation > 2) errors.push(tr('ty.number', { key: 'effects.elevation', min: 0, max: 2 }))
        else outEffects.elevation = effects.elevation
      }
      if (effects.outline !== undefined) {
        if (typeof effects.outline !== 'boolean') errors.push(tr('ty.bool', { key: 'effects.outline' }))
        else outEffects.outline = effects.outline
      }
      if (effects.border !== undefined) {
        if (!(BORDER_STYLES as readonly unknown[]).includes(effects.border)) errors.push(tr('ty.one_of', { key: 'effects.border', list: BORDER_STYLES.join(', ') }))
        else outEffects.border = effects.border as BorderStyle
      }
      if (effects.edge !== undefined) {
        if (!(EDGE_COLORS as readonly unknown[]).includes(effects.edge)) errors.push(tr('ty.one_of', { key: 'effects.edge', list: EDGE_COLORS.join(', ') }))
        else outEffects.edge = effects.edge as EdgeColor
      }
      if (effects.edges !== undefined) {
        const list = effects.edges
        const ok = Array.isArray(list) && list.length >= 2 && list.length <= MAX_EDGE_CYCLE && list.every((x) => (EDGE_COLORS as readonly unknown[]).includes(x))
        if (!ok) errors.push(tr('ty.edges', { key: 'effects.edges', max: MAX_EDGE_CYCLE, list: EDGE_COLORS.join(', ') }))
        else outEffects.edges = [...(list as EdgeColor[])]
      }
      if (effects.textGlow !== undefined) {
        if (typeof effects.textGlow !== 'number' || !(effects.textGlow >= 0 && effects.textGlow <= 1)) errors.push(tr('ty.number', { key: 'effects.textGlow', min: 0, max: 1 }))
        else outEffects.textGlow = effects.textGlow
      }
      if (effects.scanlines !== undefined) {
        if (typeof effects.scanlines !== 'boolean') errors.push(tr('ty.bool', { key: 'effects.scanlines' }))
        else outEffects.scanlines = effects.scanlines
      }
      if (effects.corners !== undefined) {
        if (!(CORNER_SHAPES as readonly unknown[]).includes(effects.corners)) errors.push(tr('ty.one_of', { key: 'effects.corners', list: CORNER_SHAPES.join(', ') }))
        else outEffects.corners = effects.corners as CornerShape
      }
      if (effects.pills !== undefined) {
        if (!(PILL_SHAPES as readonly unknown[]).includes(effects.pills)) errors.push(tr('ty.one_of', { key: 'effects.pills', list: PILL_SHAPES.join(', ') }))
        else outEffects.pills = effects.pills as PillShape
      }
      if (effects.dots !== undefined) {
        if (!(DOT_SHAPES as readonly unknown[]).includes(effects.dots)) errors.push(tr('ty.one_of', { key: 'effects.dots', list: DOT_SHAPES.join(', ') }))
        else outEffects.dots = effects.dots as DotShape
      }
      if (effects.shadow !== undefined) {
        if (!(SHADOW_STYLES as readonly unknown[]).includes(effects.shadow)) errors.push(tr('ty.one_of', { key: 'effects.shadow', list: SHADOW_STYLES.join(', ') }))
        else outEffects.shadow = effects.shadow as ShadowStyle
      }
      if (effects.focusRing !== undefined) {
        if (!(FOCUS_RINGS as readonly unknown[]).includes(effects.focusRing)) errors.push(tr('ty.one_of', { key: 'effects.focusRing', list: FOCUS_RINGS.join(', ') }))
        else outEffects.focusRing = effects.focusRing as FocusRing
      }
      if (effects.selected !== undefined) {
        if (!(SELECTED_FILLS as readonly unknown[]).includes(effects.selected)) errors.push(tr('ty.one_of', { key: 'effects.selected', list: SELECTED_FILLS.join(', ') }))
        else outEffects.selected = effects.selected as SelectedFill
      }
      if (effects.lit !== undefined) {
        if (!(LIT_STYLES as readonly unknown[]).includes(effects.lit)) errors.push(tr('ty.one_of', { key: 'effects.lit', list: LIT_STYLES.join(', ') }))
        else outEffects.lit = effects.lit as LitStyle
      }
      if (effects.iconStroke !== undefined) {
        if (typeof effects.iconStroke !== 'number' || !(effects.iconStroke >= 1 && effects.iconStroke <= 3)) errors.push(tr('ty.number', { key: 'effects.iconStroke', min: 1, max: 3 }))
        else outEffects.iconStroke = effects.iconStroke
      }
    }
  }

  let outHeadings: Theme['headings']
  if (headings !== undefined) {
    if (!isObj(headings)) errors.push(tr('ty.object_like', { key: '"headings"', example: '{"case": "upper", "tracking": 0.1, "weight": 500}' }))
    else {
      outHeadings = {}
      const { case: kase, tracking, weight, icons, bar, rule } = headings
      if (kase !== undefined) {
        if (!(HEADING_CASES as readonly unknown[]).includes(kase)) errors.push(tr('ty.one_of', { key: 'headings.case', list: HEADING_CASES.join(', ') }))
        else outHeadings.case = kase as HeadingCase
      }
      if (tracking !== undefined) {
        if (typeof tracking !== 'number' || !(tracking >= -0.05 && tracking <= 0.3)) errors.push(tr('ty.number', { key: 'headings.tracking', min: num(-0.05), max: num(0.3) }))
        else outHeadings.tracking = tracking
      }
      if (weight !== undefined) {
        if (typeof weight !== 'number' || !(weight >= 300 && weight <= 900)) errors.push(tr('ty.number', { key: 'headings.weight', min: 300, max: 900 }))
        else outHeadings.weight = weight
      }
      if (icons !== undefined) {
        if (typeof icons !== 'boolean') errors.push(tr('ty.bool', { key: 'headings.icons' }))
        else outHeadings.icons = icons
      }
      if (bar !== undefined) {
        if (typeof bar !== 'boolean') errors.push(tr('ty.bool', { key: 'headings.bar' }))
        else outHeadings.bar = bar
      }
      if (rule !== undefined) {
        if (typeof rule !== 'boolean') errors.push(tr('ty.bool', { key: 'headings.rule' }))
        else outHeadings.rule = rule
      }
      for (const k of Object.keys(headings)) if (!['case', 'tracking', 'weight', 'icons', 'bar', 'rule'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `headings.${k}` }))
    }
  }

  let outWeights: Theme['weights']
  if (weights !== undefined) {
    if (!isObj(weights)) errors.push(tr('ty.object_like', { key: '"weights"', example: '{"body": 400, "label": 500, "strong": 600}' }))
    else {
      outWeights = {}
      for (const [k, min, max] of WEIGHT_RANGES) {
        const w = weights[k]
        if (w === undefined) continue
        if (typeof w !== 'number' || !(w >= min && w <= max)) errors.push(tr('ty.number', { key: `weights.${k}`, min, max }))
        else outWeights[k] = w
      }
      for (const k of Object.keys(weights)) if (!WEIGHT_RANGES.some(([n]) => n === k)) warnings.push(tr('ty.unknown_setting', { key: `weights.${k}` }))
    }
  }

  let outLabels: Theme['labels']
  if (labels !== undefined) {
    if (!isObj(labels)) errors.push(tr('ty.object_like', { key: '"labels"', example: '{"case": "upper", "tracking": 0.12, "font": "numbers"}' }))
    else {
      outLabels = {}
      const { case: kase, tracking, font: face } = labels
      if (kase !== undefined) {
        if (!(HEADING_CASES as readonly unknown[]).includes(kase)) errors.push(tr('ty.one_of', { key: 'labels.case', list: HEADING_CASES.join(', ') }))
        else outLabels.case = kase as HeadingCase
      }
      if (tracking !== undefined) {
        if (typeof tracking !== 'number' || !(tracking >= -0.05 && tracking <= 0.3)) errors.push(tr('ty.number', { key: 'labels.tracking', min: num(-0.05), max: num(0.3) }))
        else outLabels.tracking = tracking
      }
      if (face !== undefined) {
        if (!(FACE_SLOTS as readonly unknown[]).includes(face)) errors.push(tr('ty.one_of', { key: 'labels.font', list: FACE_SLOTS.join(', ') }))
        else outLabels.font = face as FaceSlot
      }
      for (const k of Object.keys(labels)) if (!['case', 'tracking', 'font'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `labels.${k}` }))
    }
  }

  let outBackdrop: Theme['backdrop']
  if (backdrop !== undefined) {
    if (!isObj(backdrop)) errors.push(tr('ty.object_like', { key: '"backdrop"', example: '{"pattern": "mesh", "colors": ["#3b1d6e", "#0f6f7a"]}' }))
    else {
      const { pattern, colors, size } = backdrop
      const okPattern = (BACKDROP_PATTERNS as readonly unknown[]).includes(pattern)
      if (!okPattern) errors.push(tr('ty.one_of', { key: 'backdrop.pattern', list: BACKDROP_PATTERNS.join(', ') }))
      const okColors = Array.isArray(colors) && colors.length >= 1 && colors.length <= 4 && colors.every(isColor)
      if (!okColors) errors.push(tr('ty.colors', { key: 'backdrop.colors', max: 4 }))
      const okSize = size === undefined || (typeof size === 'number' && size >= 8 && size <= 160)
      if (!okSize) errors.push(tr('ty.pixels', { key: 'backdrop.size', min: 8, max: 160 }))
      for (const k of Object.keys(backdrop)) if (!['pattern', 'colors', 'size'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `backdrop.${k}` }))
      if (okPattern && okColors && okSize) {
        outBackdrop = { pattern: pattern as BackdropPattern, colors: (colors as string[]).map((c) => c.trim()) }
        if (size !== undefined) outBackdrop.size = size as number
      }
    }
  }

  let outGlass: Theme['glass']
  if (glass !== undefined) {
    if (!isObj(glass)) errors.push(tr('ty.object_like', { key: '"glass"', example: '{"opacity": 0.6, "blur": 18}' }))
    else {
      const { opacity, blur } = glass
      if (typeof opacity !== 'number' || !(opacity >= 0.4 && opacity <= 0.95)) errors.push(tr('ty.number', { key: 'glass.opacity', min: 0.4, max: 0.95 }))
      if (typeof blur !== 'number' || !(blur >= 0 && blur <= 32)) errors.push(tr('ty.pixels', { key: 'glass.blur', min: 0, max: 32 }))
      if (typeof opacity === 'number' && typeof blur === 'number' && opacity >= 0.4 && opacity <= 0.95 && blur >= 0 && blur <= 32) outGlass = { opacity, blur }
    }
  }

  let outPhotos: Theme['photos']
  if (photos !== undefined) {
    if (!isObj(photos)) errors.push(tr('ty.object_like', { key: '"photos"', example: '{"layout": "top", "height": 140}' }))
    else {
      outPhotos = {}
      const lists = { layout: PHOTO_LAYOUTS, frame: PHOTO_FRAMES, overlay: PHOTO_OVERLAYS, fallback: PHOTO_FALLBACKS, reading: PHOTO_READINGS } as const
      for (const [k, list] of Object.entries(lists) as [keyof typeof lists, readonly string[]][]) {
        const val = photos[k]
        if (val === undefined) continue
        if (!list.includes(val as string)) errors.push(tr('ty.one_of', { key: `photos.${k}`, list: list.join(', ') }))
        else (outPhotos as Record<string, unknown>)[k] = val
      }
      const { height, shade } = photos
      if (height !== undefined) {
        if (typeof height !== 'number' || !(height >= 72 && height <= 240)) errors.push(tr('ty.pixels', { key: 'photos.height', min: 72, max: 240 }))
        else outPhotos.height = height
      }
      if (shade !== undefined) {
        if (typeof shade !== 'number' || !(shade >= MIN_PHOTO_SHADE && shade <= 0.85)) errors.push(tr('ty.number', { key: 'photos.shade', min: num(MIN_PHOTO_SHADE), max: num(0.85) }))
        else outPhotos.shade = shade
      }
      for (const k of Object.keys(photos)) if (!['layout', 'frame', 'height', 'shade', 'overlay', 'fallback', 'reading'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `photos.${k}` }))
    }
  }

  let outNav: Theme['nav']
  if (nav !== undefined) {
    if (!isObj(nav)) errors.push(tr('ty.object_like', { key: '"nav"', example: '{"bg": "#434e3d", "ink": "#f6f5eb"}' }))
    else {
      for (const k of ['bg', 'ink'] as const) if (!isColor(nav[k])) errors.push(tr('ty.color', { key: `nav.${k}`, value: JSON.stringify(nav[k] ?? null).slice(0, 40) }))
      for (const k of ['selected', 'selectedInk'] as const) if (nav[k] !== undefined && !isColor(nav[k])) errors.push(tr('ty.color', { key: `nav.${k}`, value: JSON.stringify(nav[k]).slice(0, 40) }))
      const okFrame = nav.frame === undefined || (NAV_FRAMES as readonly unknown[]).includes(nav.frame)
      if (!okFrame) errors.push(tr('ty.one_of', { key: 'nav.frame', list: NAV_FRAMES.join(', ') }))
      const blocks = nav.blocks
      const okBlocks = blocks === undefined || (Array.isArray(blocks) && blocks.length >= 1 && blocks.length <= MAX_NAV_BLOCKS && blocks.every(isColor))
      if (!okBlocks) errors.push(tr('ty.colors', { key: 'nav.blocks', max: MAX_NAV_BLOCKS }))
      for (const k of Object.keys(nav)) if (!['bg', 'ink', 'selected', 'selectedInk', 'frame', 'blocks'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `nav.${k}` }))
      if (isColor(nav.bg) && isColor(nav.ink) && (nav.selected === undefined || isColor(nav.selected)) && (nav.selectedInk === undefined || isColor(nav.selectedInk)) && okFrame && okBlocks) {
        outNav = { bg: nav.bg.trim(), ink: nav.ink.trim() }
        if (isColor(nav.selected)) outNav.selected = nav.selected.trim()
        if (isColor(nav.selectedInk)) outNav.selectedInk = nav.selectedInk.trim()
        if (nav.frame !== undefined) outNav.frame = nav.frame as NavFrame
        if (blocks !== undefined) outNav.blocks = (blocks as string[]).map((c) => c.trim())
      }
    }
  }

  let outTexture: Theme['texture']
  if (texture !== undefined) {
    if (!isObj(texture)) errors.push(tr('ty.object_like', { key: '"texture"', example: '{"image": "asset:…", "size": 240}' }))
    else {
      const { image, size, fit, veil } = texture
      const okImage = typeof image === 'string' && /^asset:[0-9a-f]{64}$/.test(image)
      if (!okImage) errors.push(tr('ty.texture', { key: 'texture.image' }))
      const okSize = size === undefined || (typeof size === 'number' && size >= 16 && size <= 512)
      if (!okSize) errors.push(tr('ty.pixels', { key: 'texture.size', min: 16, max: 512 }))
      const okFit = fit === undefined || (TEXTURE_FITS as readonly unknown[]).includes(fit)
      if (!okFit) errors.push(tr('ty.one_of', { key: 'texture.fit', list: TEXTURE_FITS.join(', ') }))
      const okVeil = veil === undefined || (typeof veil === 'number' && veil >= 0 && veil <= MAX_TEXTURE_VEIL)
      if (!okVeil) errors.push(tr('ty.number', { key: 'texture.veil', min: 0, max: MAX_TEXTURE_VEIL }))
      for (const k of Object.keys(texture)) if (!['image', 'size', 'fit', 'veil'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `texture.${k}` }))
      if (okImage && okSize && okFit && okVeil) {
        outTexture = { image }
        if (size !== undefined) outTexture.size = size as number
        if (fit !== undefined) outTexture.fit = fit as TextureFit
        if (veil !== undefined) outTexture.veil = veil as number
      }
    }
  }
  let outWidgets: Theme['widgets']
  if (widgets !== undefined) {
    if (!isObj(widgets)) errors.push(tr('ty.object_like', { key: '"widgets"', example: '{"gauge": "ticks", "keys": "bank"}' }))
    else {
      const picked: Record<string, string> = {}
      for (const [k, list] of WIDGET_CHOICES) {
        const w = widgets[k]
        if (w === undefined) continue
        if (!(list as readonly unknown[]).includes(w)) errors.push(tr('ty.one_of', { key: `widgets.${k}`, list: list.join(', ') }))
        else picked[k] = w as string
      }
      for (const k of Object.keys(widgets)) if (!WIDGET_CHOICES.some(([n]) => n === k)) warnings.push(tr('ty.unknown_setting', { key: `widgets.${k}` }))
      outWidgets = picked as Theme['widgets']
    }
  }

  let outReadout: Theme['readout']
  if (readout !== undefined) {
    if (!isObj(readout)) errors.push(tr('ty.object_like', { key: '"readout"', example: '{"bg": "#1a120b", "ink": "#f4bc62"}' }))
    else {
      for (const k of ['bg', 'ink'] as const) if (!isColor(readout[k])) errors.push(tr('ty.color', { key: `readout.${k}`, value: JSON.stringify(readout[k] ?? null).slice(0, 40) }))
      for (const k of Object.keys(readout)) if (!['bg', 'ink'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `readout.${k}` }))
      if (isColor(readout.bg) && isColor(readout.ink)) outReadout = { bg: readout.bg.trim(), ink: readout.ink.trim() }
    }
  }

  let outText: Theme['text']
  if (text !== undefined) {
    if (!isObj(text)) errors.push(tr('ty.object_like', { key: '"text"', example: '{"brand": "hana home", "subtitle": "おかえりなさい", "mark": "on"}' }))
    else {
      const o: NonNullable<Theme['text']> = {}
      for (const [k, max] of [['brand', MAX_BRAND_LEN], ['subtitle', MAX_SUBTITLE_LEN]] as const) {
        if (text[k] === undefined) continue
        if (isPlainText(text[k], max)) o[k] = text[k]
        else errors.push(tr('ty.plain_text', { key: `text.${k}`, max }))
      }
      if (text.mark !== undefined) {
        if ((MARK_TOKENS as readonly unknown[]).includes(text.mark)) o.mark = text.mark as MarkToken
        else errors.push(tr('ty.one_of', { key: 'text.mark', list: MARK_TOKENS.join(', ') }))
      }
      for (const k of Object.keys(text)) if (!['brand', 'subtitle', 'mark'].includes(k)) warnings.push(tr('ty.unknown_setting', { key: `text.${k}` }))
      outText = o
    }
  }

  if (outPhotos?.fallback === 'texture' && !outTexture && texture === undefined) errors.push(tr('ty.needs_texture', { key: 'photos.fallback' }))

  if (errors.length === 0) {
    // Text over photos and in the nav rail must read too.
    for (const [fg, label, ink, under] of photoNavPairs({ tokens: outTokens, photos: outPhotos, nav: outNav, readout: outReadout })) {
      const r = contrastRatio(ink, under)
      if (r !== null && r < 4.5) errors.push(tr('ty.contrast', { fg, bg: label, ratio: num(r, 1), min: num(4.5) }))
    }
    // Text sits on the backdrop and on glass over it: both must stay readable.
    for (const [label, fg, bg] of backdropPairs({ tokens: outTokens, backdrop: outBackdrop, glass: outGlass })) {
      const r = contrastRatio(fg, bg)
      if (r !== null && r < 4.5) errors.push(tr('ty.contrast', { fg: 'ink', bg: label, ratio: num(r, 1), min: num(4.5) }))
    }
    // A headline's marked span is large text on the page and its backdrop.
    if (outText?.mark) {
      const c = outTokens[outText.mark]
      for (const [label, under] of [['bg', outTokens.bg], ...backdropFields(outBackdrop).map((f) => [`backdrop color ${f}`, f])]) {
        const r = contrastRatio(c, under!)
        if (r !== null && r < MIN_MARK_CONTRAST) errors.push(tr('ty.contrast', { fg: `text.mark (${outText.mark})`, bg: label!, ratio: num(r, 1), min: num(MIN_MARK_CONTRAST) }))
      }
    }
    const pairs: [TokenKey, TokenKey, number, 'error' | 'warn'][] = [
      ['ink', 'bg', 4.5, 'error'],
      ['ink', 'surface', 4.5, 'error'],
      ['ink-muted', 'surface', 3, 'warn'],
      ['accent-ink', 'accent', 4.5, 'warn'],
    ]
    for (const [fg, bg, min, level] of pairs) {
      const r = contrastRatio(outTokens[fg], outTokens[bg])
      if (r === null) {
        if (level === 'error') warnings.push(tr('ty.cant_check', { fg, bg }))
        continue
      }
      if (r < min) {
        const msg = tr('ty.contrast', { fg, bg, ratio: num(r, 1), min: num(min) })
        if (level === 'error') errors.push(msg)
        else warnings.push(msg)
      }
    }
  }

  if (errors.length) return { ok: false, errors }
  const theme: Theme = { id: id as string, name: (name as string).trim(), scheme: scheme as Theme['scheme'], tokens: outTokens }
  if (typeof description === 'string' && description.trim()) theme.description = description.trim()
  if (typeof family === 'string' && family !== theme.id) theme.family = family
  if (outControls) theme.controls = outControls
  if (outRadius) theme.radius = outRadius
  if (outFont) theme.font = outFont
  if (outEffects) theme.effects = outEffects
  if (outBackdrop) theme.backdrop = outBackdrop
  if (outGlass) theme.glass = outGlass
  if (outHeadings) theme.headings = outHeadings
  if (outWeights) theme.weights = outWeights
  if (outLabels) theme.labels = outLabels
  if (outPhotos) theme.photos = outPhotos
  if (outNav) theme.nav = outNav
  if (outTexture) theme.texture = outTexture
  if (outWidgets) theme.widgets = outWidgets
  if (outReadout) theme.readout = outReadout
  if (outText) theme.text = outText
  return { ok: true, theme, warnings }
}

/**
 * The (text, label, text color, background) pairs a photo tint, nav colors and readout windows add
 * to the contrast checks: accent ink over the tint laid on the darkest and lightest photo, nav
 * text, muted nav text and the selected item's text on its fill, nav text on each nav block, and
 * readout digits on their window. Colors we can't evaluate are left out.
 */
export function photoNavPairs(t: Pick<Theme, 'photos' | 'nav' | 'readout'> & { tokens: Pick<Theme['tokens'], 'accent' | 'accent-ink'> }): [string, string, string, string][] {
  const out: [string, string, string, string][] = []
  if (t.photos?.overlay === 'tint') {
    const shade = t.photos.shade ?? DEFAULT_PHOTO_SHADE
    for (const under of ['#000000', '#ffffff']) {
      const tint = mixOver(t.tokens.accent, under, shade)
      if (tint) out.push(['accent-ink', `the photo tint over ${under}`, t.tokens['accent-ink'], tint])
    }
  }
  if (t.nav) {
    const { bg, ink } = t.nav
    out.push(['nav.ink', 'nav.bg', ink, bg])
    const muted = mixOver(ink, bg, NAV_MUTED)
    if (muted) out.push(['nav.ink muted', 'nav.bg', muted, bg])
    const selected = t.nav.selected ?? mixOver(ink, bg, NAV_SELECTION)
    const on = t.nav.selectedInk
    if (selected) out.push([on ? 'nav.selectedInk' : 'nav.ink', 'the selected nav item', on ?? ink, selected])
    for (const [i, c] of (t.nav.blocks ?? []).entries()) out.push(['nav.ink', `nav.blocks[${i}]`, ink, c])
  }
  if (t.readout) out.push(['readout.ink', 'readout.bg', t.readout.ink, t.readout.bg])
  return out
}

/** `a` laid over `b` at `opacity`, as hex (for checking glass); null for colors we can't evaluate. */
export function mixOver(a: string, b: string, opacity: number): string | null {
  const ra = parseRgb(a)
  const rb = parseRgb(b)
  if (!ra || !rb) return null
  const hex = (i: number) => Math.round(ra[i]! * opacity + rb[i]! * (1 - opacity)).toString(16).padStart(2, '0')
  return `#${hex(0)}${hex(1)}${hex(2)}`
}

/**
 * The backdrop colors that fill areas text can sit on. The rest only draw thin marks (grid lines,
 * dots, stars, rays, specks), which needn't contrast with text: the first color of stars, grid,
 * dots, halftone, sunburst, waves, columns and cells, every color of grain and terrazzo, and the last of
 * a sunset with more than one.
 */
export function backdropFields(b: Theme['backdrop']): string[] {
  if (!b) return []
  if (b.pattern === 'grain' || b.pattern === 'terrazzo') return []
  if (['stars', 'grid', 'dots', 'halftone', 'sunburst', 'waves', 'columns', 'cells'].includes(b.pattern)) return b.colors.slice(1)
  if (b.pattern === 'sunset' && b.colors.length > 1) return b.colors.slice(0, -1)
  return b.colors
}

/** What glass surfaces can end up looking like: the surface over the page and over each backdrop field. */
function glassUnders(t: Pick<Theme, 'backdrop' | 'glass'> & { tokens: Pick<Theme['tokens'], 'bg' | 'surface'> }): [string, string][] {
  if (!t.glass) return []
  const out: [string, string][] = []
  for (const [label, c] of [['bg', t.tokens.bg] as const, ...backdropFields(t.backdrop).map((c) => [c, c] as const)]) {
    const over = mixOver(t.tokens.surface, c, t.glass.opacity)
    if (over) out.push([`glass over ${label}`, over])
  }
  return out
}

/** The (label, text, background) pairs a backdrop and glass add to the contrast checks. */
function backdropPairs(t: Pick<Theme, 'backdrop' | 'glass'> & { tokens: Pick<Theme['tokens'], 'ink' | 'bg' | 'surface'> }): [string, string, string][] {
  const out: [string, string, string][] = backdropFields(t.backdrop).map((c) => [`backdrop color ${c}`, t.tokens.ink, c])
  for (const [label, under] of glassUnders(t)) out.push([label, t.tokens.ink, under])
  return out
}

export interface AuditRow {
  /** A token, or `nav.ink` for the nav rail's text. */
  fg: string
  /** A token, or a backdrop label like `glass over backdrop.colors[0]`. */
  bg: string
  ratio: number | null
  min: number
  pass: boolean
}

/**
 * The full contrast audit for a theme, at WCAG AA: 4.5:1 for text, 3:1 for controls and state
 * colors drawn on cards. Built-in themes must pass every row (enforced in tests); imported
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
    ['link', 'bg', 4.5],
    ['link', 'surface', 4.5],
    ['link', 'surface-2', 4.5],
    ['accent-ink', 'accent', 4.5],
    ['selection-ink', 'selection', 4.5],
    ['selection', 'surface', 3],
    ['selection', 'bg', 3],
    ['notice-ink', 'notice', 4.5],
    ['notice', 'surface', 3],
    ['notice', 'bg', 3],
    ['accent', 'surface', 3],
    ['accent', 'bg', 3],
    ['on', 'surface', 3],
    ['control-on', 'surface', 3],
    ['control-on-ink', 'control-on', 3],
    ['gauge-fill', 'surface', 3],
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
  const audit: AuditRow[] = rows.map(([fg, bg, min]) => {
    const ratio = contrastRatio(t[fg], t[bg])
    return { fg, bg, ratio, min, pass: ratio === null ? false : ratio >= min }
  })
  const add = (fg: AnyTokenKey, bg: string, label: string, min: number) => {
    const ratio = contrastRatio(t[fg], bg)
    audit.push({ fg, bg: label, ratio, min, pass: ratio === null ? false : ratio >= min })
  }
  // Text on the backdrop, and muted text and controls on glass over it.
  for (const c of backdropFields(theme.backdrop)) {
    add('ink', c, `backdrop color ${c}`, 4.5)
    add('ink-muted', c, `backdrop color ${c}`, 4.5)
    add('accent', c, `backdrop color ${c}`, 3)
    add('notice', c, `backdrop color ${c}`, 3)
    add('link', c, `backdrop color ${c}`, 4.5)
  }
  for (const [label, under] of glassUnders({ ...theme, tokens: t })) {
    add('ink', under, label, 4.5)
    add('ink-muted', under, label, 4.5)
    add('accent', under, label, 3)
    add('notice', under, label, 3)
    add('link', under, label, 4.5)
    for (const k of ['on', 'danger', 'state-heat', 'state-cool', 'state-locked', 'state-alarm'] as const) add(k, under, label, 3)
  }
  // Text over a photo tint, in the nav rail (whose focus ring is drawn in the nav ink) and in readout windows.
  for (const [fg, label, ink, under] of photoNavPairs({ ...theme, tokens: t })) {
    const ratio = contrastRatio(ink, under)
    audit.push({ fg, bg: label, ratio, min: 4.5, pass: ratio === null ? false : ratio >= 4.5 })
  }
  return audit
}
