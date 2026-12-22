// Dashboard data model (format 1). Mirrors crates/runewatt-pkg/src/dashboard.rs and
// dashboard_theme.rs; the server validates every save with the Rust rules.
//
//   runewatt/dashboards/list                         -> DashboardSummary[]
//   runewatt/dashboards/get {dashboard_id}           -> Dashboard (generated: true for an unsaved home)
//   runewatt/dashboards/save {dashboard}             -> Dashboard
//   runewatt/dashboards/delete {dashboard_id}        -> null
//   runewatt/dashboards/duplicate {dashboard_id, title?} -> Dashboard
//   runewatt/dashboards/import {document}            -> Dashboard
//   runewatt/dashboards/export {dashboard_id}        -> DashboardExport
//   runewatt/dashboards/themes/list                  -> ThemeEntry[]
//   runewatt/dashboards/themes/save {theme}          -> DashboardTheme
//   runewatt/dashboards/themes/delete {theme_id}     -> null
//   runewatt/dashboards/templates/list               -> TemplateEntry[]
//   runewatt/dashboards/templates/adopt {pack_id, template_id, title?} -> Dashboard
//   runewatt/dashboards/asset {asset_id}             -> {content_type, data (base64), width, height}
//   runewatt/dashboards/assets/list                  -> ArtworkEntry[] (the user's pictures first)
//   runewatt/dashboards/pictures/upload {data (base64), name?} -> UserPicture
//   runewatt/dashboards/pictures/rename {asset_id, name} -> UserPicture
//   runewatt/dashboards/pictures/delete {asset_id, force?} -> PictureDeleteResult
//   runewatt/dashboards/font {font_id}               -> {content_type, data (base64)}
//   runewatt/pictures/sources/list                   -> PictureSource[]
//   runewatt/pictures/sources/add {kind, name, path? | url?, every_minutes? | pictures?} -> PictureSource
//   runewatt/pictures/sources/update {source_id, name?, path?, url?, every_minutes?, pictures?} -> PictureSource
//   runewatt/pictures/sources/remove {source_id, force?} -> {removed, used_by}
//   runewatt/pictures/sources/items {source_id}      -> SourceItems
//   runewatt/pictures/sources/rescan {source_id}     -> PictureSource (admins)

import type { CornerShape, DotShape, MeterStyle, PillShape } from '@/themes/schema'
import type { PackFace } from '@/themes/packFonts'

export const CARD_TYPES = [
  'tile', 'toggle', 'slider', 'gauge', 'chart', 'list', 'button-row', 'value-text', 'image',
  'glance', 'button', 'area', 'weather', 'markdown', 'logbook', 'statistic', 'alarm-panel', 'clock', 'map', 'calendar', 'coming-up', 'code', 'plugin',
  'climate', 'mood', 'slideshow', 'todo', 'people', 'floorplan', 'device', 'power-flow',
] as const
export type CardType = (typeof CARD_TYPES)[number]

export interface Shadow {
  x: number
  y: number
  blur: number
  spread: number
  color: string
  inset?: boolean
}

export interface CardStyle {
  surface?: string
  ink?: string
  ink_muted?: string
  border?: string
  border_width?: number
  radius?: number
  shadow?: Shadow[]
  blur?: number
}

export type Background =
  | { kind: 'solid'; color: string }
  | { kind: 'gradient'; angle: number; stops: { color: string; at: number }[] }
  | { kind: 'image'; asset: string; fit: 'cover' | 'contain' | 'tile'; dim: number }

export interface DashboardTheme {
  format: 1
  id: string
  name: string
  description?: string
  /** Related palettes share a family, retaining individual saved references. */
  family?: string
  variant?: string
  scheme: 'light' | 'dark'
  palette: Record<string, string>
  radius?: { s?: number; m?: number; l?: number }
  /** A subtitle under the dashboard headline and the color of its marked span (themes/text.ts). */
  text?: { subtitle?: string; mark?: 'accent' | 'on' | 'warn' | 'danger' | 'glow' }
  type?: {
    display?: 'bricolage' | 'hyperlegible' | 'system' | 'serif' | 'mono'
    body?: 'bricolage' | 'hyperlegible' | 'system' | 'serif' | 'mono'
    /** Captions, eyebrows and code tags; unset, they take the body face. */
    mono?: 'bricolage' | 'hyperlegible' | 'system' | 'serif' | 'mono'
    /** Fonts a theme pack carries, before the built-in faces: a pack theme's own, or a theme made from one (packFaces.ts). */
    faces?: { display?: string; body?: string; numbers?: string; mono?: string }
    scale?: number
    display_weight?: number
    body_weight?: number
    tracking?: number
    title_case?: 'none' | 'upper'
  }
  spacing?: { density?: 'compact' | 'comfortable' | 'spacious'; gap?: number; padding?: number }
  effects?: {
    glow?: number
    outline?: boolean
    elevation?: number
    /** The app themes' corner shapes (themes/schema.ts CORNER_SHAPES, PILL_SHAPES, DOT_SHAPES). */
    corners?: CornerShape
    pills?: PillShape
    dots?: DotShape
    /** How gauge cards draw their value (themes/schema.ts METER_STYLES). */
    meter?: MeterStyle
  }
  cards?: Partial<Record<'default' | CardType, CardStyle>>
  states?: Partial<Record<'light' | 'heat' | 'cool' | 'open' | 'locked' | 'alarm' | 'motion', string>>
  background?: Background
  icons?: 'outline' | 'filled' | 'duotone'
  motion?: 'none' | 'subtle' | 'lively'
  /** The bar over the dashboard: its tabs (default), or a breadcrumb with the home's status. */
  bar?: 'tabs' | 'breadcrumb'
  /** A light theme's twin in the same pack, shown while the app is in dark mode (its id). */
  dark?: string
}

/** Section/card-level override: a subset of a theme, cascading theme → section → card. */
export interface ThemeOverride {
  palette?: Record<string, string>
  card?: CardStyle
  background?: Exclude<Background, { kind: 'image' }>
  scale?: number
}

export interface CardAction {
  label: string
  /** A line under the label on big tiles (plain text, at most 40 characters). */
  subtitle?: string
  icon?: string
  service: string
  target: { entity_id: string[] }
  data?: Record<string, string | number | boolean | number[]>
  /** Required for sensitive services; the confirmation is drawn in the app theme. */
  confirm?: boolean
}

/** What tapping (or holding) a card does. Service calls go through the same checks as
 *  button-row actions (explicit targets, sensitive services confirmed). */
export type TapAction =
  | { action: 'none' }
  | { action: 'more-info'; entity?: string }
  /** Toggle the card's entity (lights, switches, fans…), or activate a scene or script. */
  | { action: 'toggle' }
  /** Open another dashboard by id. */
  | { action: 'navigate'; dashboard: string }
  | { action: 'call'; call: CardAction }

/** Show a card or section only when every condition holds. */
export type Condition =
  | { state: string; is?: string[]; not?: string[] }
  | { numeric: string; above?: number; below?: number }
  | { screen: ('phone' | 'tablet' | 'desktop')[] }
  /** Local time window, "HH:MM"; after > before wraps past midnight. */
  | { time: { after?: string; before?: string } }
  /** Any one of these (one level deep). */
  | { any: Condition[] }

export type AlarmMode = 'home' | 'away' | 'night' | 'vacation' | 'custom_bypass'

/** A device on a floor plan: where it is (fractions of the picture, from its left and top
 *  edge), what it shows by its icon, and what a tap and a hold do (as on a button card). */
export interface PlanItem {
  entity: string
  x: number
  y: number
  label?: string
  /** Next to the icon: nothing (`icon`, the default), its name, or its state. */
  show?: 'icon' | 'name' | 'state'
  icon?: string
  /** In 3D: what it looks like there (unset: the usual lamp, TV and so on for the device). */
  body?: PlanBody
  tap_action?: TapAction
  hold_action?: TapAction
}

/** A room drawn on a floor plan: its outline's corners (fractions of the picture), the area
 *  it is, and what tints it (unset: its lights). */
export interface PlanRoom {
  area: string
  points: [number, number][]
  tint?: 'lights' | 'motion' | 'temperature' | 'none'
  /** How each wall bulges, from the one after the first corner on: out of the room, or into it (below 0);
   *  1 is a half circle. */
  curves?: number[]
  /** In 3D: what its floor is made of (unset: wood), its colors, and whether it has no walls (a patio,
   *  part of a bigger room). */
  material?: 'wood' | 'tile' | 'carpet' | 'stone' | 'grass'
  floor_color?: string
  wall_color?: string
  open?: boolean
}

/** What a thing on a plan looks like in 3D: its kind, a ready-made style, and any settings of its own over
 *  that style's (plan3d/elements.json has every kind's). */
export interface PlanBody {
  kind: string
  style?: string
  [setting: string]: string | number | undefined
}
/** A door, a window, a gap or a piece of furniture on a plan, and where its middle is. */
export interface PlanElement extends PlanBody {
  x: number
  y: number
}

export interface CardOptions {
  attribute?: 'brightness' | 'position' | 'temperature' | 'volume' | 'value'
  min?: number
  max?: number
  step?: number
  unit?: string
  bands?: { from: number; color: string }[]
  /** gauge: the card's own color, a hex or `entity` (the entity's `color` attribute, like an ink's). */
  color?: string
  /** gauge: which end of the scale is bad, colored in the theme's warn and danger colors. */
  severity?: 'low' | 'high' | 'none'
  /** gauge: where a reading turns to a warning, and to danger. */
  warn?: number
  danger?: number
  hours?: number
  template?: string
  size?: 's' | 'm' | 'l'
  fit?: 'cover' | 'contain'
  /** image, for a camera: a refreshing snapshot (auto) or the live video. */
  camera_view?: 'auto' | 'live'
  /** image, floorplan: a picture from the library or a theme pack (`asset:<id>`; `assets/…` only in a pack's own template). */
  asset?: string
  /** floorplan: the floor it shows (a floor registry id), how its picture is drawn, its devices and rooms */
  floor?: string
  image?: 'photo' | 'drawing'
  items?: PlanItem[]
  rooms?: PlanRoom[]
  /** floorplan: whether it opens in 3D, how wide the whole plan really is in meters, and what's in and between its rooms. */
  in_3d?: boolean
  width_m?: number
  openings?: PlanElement[]
  furniture?: PlanElement[]
  /**
   * image: `photo` fills the card; `hero` frames the picture over its title and subtitle.
   * button-row: `chips` in a row or big `tiles` in a grid; unset, the theme picks.
   */
  layout?: 'photo' | 'hero' | 'poster' | 'chips' | 'tiles'
  /** image: a line under the title (at most 80 characters). */
  subtitle?: string
  /** image, as a poster: a frosted chip in its corner (plain text) and its icon. */
  chip?: string
  chip_icon?: string
  /** device: which of Runewatt's drawings it shows (art/art.ts ART_KINDS; unset, the one for the device). */
  art?: string
  /** power-flow: the power sensors for the sun, the grid, a battery and the home, and the battery's
   *  charge (unset, found by their device class and names); a grid or battery meter that counts the
   *  other way round (exporting or charging as positive). */
  solar?: string
  grid?: string
  battery?: string
  battery_level?: string
  home?: string
  invert_grid?: boolean
  invert_battery?: boolean
  /** A power flow card's places on its own picture (art/powerflow.ts). */
  spots?: Partial<Record<'solar' | 'grid' | 'battery' | 'home' | 'hub', [number, number]>>
  /** climate, from sensors: their average (default) or the first one's reading. */
  combine?: 'average' | 'first'
  /** climate: the comfortable range, in the sensors' unit (unset: 68–76 °F or 20–24.5 °C). */
  comfort_low?: number
  comfort_high?: number
  /** mood: names and icons by option (or scene id), and the options to show, in order. */
  labels?: Record<string, string>
  icons?: Record<string, string>
  show?: string[]
  /** chart: line | area | bar; clock: digital | analog; gauge: a meter style (unset, the theme picks) */
  style?: 'line' | 'area' | 'bar' | 'digital' | 'analog' | MeterStyle
  /** list: show only these rows. */
  filter?: 'active' | 'inactive' | 'unavailable'
  /** list: shown when the filter leaves nothing. */
  empty?: string
  /** list: when the filter leaves nothing, the last this many of its entities to change, with when. */
  recent?: number
  /** button */
  icon?: string
  /** glance */
  columns?: number
  show_name?: boolean
  show_state?: boolean
  /** area */
  area?: string
  /** weather */
  forecast?: 'daily' | 'hourly' | 'none'
  /** weather: forecast days; coming-up: days in its week section (3 to 14) */
  days?: number
  /** markdown */
  text?: string
  /** logbook */
  limit?: number
  /** statistic */
  stat?: 'mean' | 'min' | 'max' | 'change' | 'current'
  graph?: boolean
  /** alarm-panel */
  modes?: AlarmMode[]
  /** clock */
  seconds?: boolean
  date?: boolean
  time_zone?: string
  /** calendar: the view it opens on, the week's first day (else the reader's locale's), the hours its time grid shows at least */
  view?: 'month' | 'week' | 'day' | 'list'
  week_start?: 'sunday' | 'monday' | 'saturday'
  day_start?: number
  day_end?: number
  /** calendar, coming-up: a color per calendar, in the order of `entities` */
  colors?: string[]
  /** coming-up: how far ahead it looks, in months (1 to 12), and how long a block of time has to be to show a few weeks out */
  months?: number
  long_hours?: number
  /** code: the code card's id, and what it's handed (docs/code-cards.md) */
  card?: string
  config?: Record<string, unknown>
  plugin_id?: string
  page_id?: string
  /** slideshow: the picture source it shows (runewatt/pictures/sources), seconds per picture, their order */
  source?: string
  interval?: number
  order?: 'shuffle' | 'name' | 'newest'
  /** slideshow: fade from one picture to the next (never with reduced motion) */
  crossfade?: boolean
  /** slideshow: a line over each picture, and the time or date in a corner */
  caption?: 'name' | 'date' | 'both'
  clock?: 'time' | 'date' | 'both'
}

export interface Card {
  id: string
  type: CardType
  w?: number
  h?: number
  title?: string
  entity?: string
  entities?: string[]
  options?: CardOptions
  actions?: CardAction[]
  tap_action?: TapAction
  hold_action?: TapAction
  visible?: Condition[]
  theme_overrides?: ThemeOverride
}

export interface Section {
  id: string
  title?: string
  columns?: number
  /** How many dashboard columns the section spans (with `Dashboard.columns` > 1). */
  span?: number
  icon?: string
  /** Live entity chips beside the title (at most 8). */
  badges?: string[]
  visible?: Condition[]
  theme_overrides?: ThemeOverride
  cards: Card[]
}

export interface Dashboard {
  format: 1
  id: string
  title: string
  /** The span of the title a theme colors (themes/text.ts); marks nothing if the title lacks it. */
  title_mark?: string
  /** A welcome header in place of the title: a line over the greeting and a tagline under it. */
  hero?: { eyebrow?: string; tagline?: string }
  /** The house summary headline: on the home dashboard unless hidden, on another when it has one that isn't. */
  summary?: HouseSummary
  icon?: string
  /** `pack:<package id>/<theme id>` or `user:<theme id>`; absent = follow the app theme. */
  theme?: string | null
  theme_overrides?: ThemeOverride
  /** Sections side by side on wide screens (1–4, default 1). */
  columns?: number
  /** Live entity chips at the top of the dashboard (at most 8). */
  badges?: string[]
  sections: Section[]
  /** Screen mode: one card of the dashboard shown full-bleed, with no app around it (a wall tablet, a photo frame). */
  screen?: { card: string }
  /** Set by the server for the not-yet-saved home dashboard. */
  generated?: boolean
}

/** What the house summary headline says, in its order (dashboard_home.rs SUMMARY_PARTS). */
export const SUMMARY_PARTS = ['lights', 'temperature', 'openings', 'locks', 'scenes'] as const
export type SummaryPart = (typeof SUMMARY_PARTS)[number]
export interface HouseSummary {
  hidden?: boolean
  /** What it says; all of it when absent. */
  parts?: SummaryPart[]
  /** Lights, doors, windows and locks it leaves out. */
  ignore?: string[]
  /** The inside temperature: a thermostat or a temperature sensor. */
  inside?: string
  /** The outside temperature: a weather entity or a temperature sensor. */
  outside?: string
}
export interface DashboardSummary {
  dashboard_id: string
  title: string
  icon?: string
  generated: boolean
  theme: string | null
  cards: number
}

export interface ThemeEntry {
  ref: string
  source: 'user' | 'pack'
  pack_id?: string
  pack_name?: string
  theme: DashboardTheme
  /** The pack fonts the theme's `type.faces` name (themes/packFonts.ts). */
  fonts?: PackFace[]
}

export interface TemplateEntry {
  pack_id: string
  pack_name: string
  template_id: string
  title: string
  actions: { service: string; sensitive: boolean }[]
  dashboard: Dashboard
}

export interface DashboardExport {
  format: 1
  kind: 'runewatt-dashboard-export'
  dashboard: Dashboard
  themes: DashboardTheme[]
}

/** An image an installed theme pack carries, for image cards to show. */
export interface PackArtwork {
  /** Older servers leave it out. */
  source?: 'pack'
  asset_id: string
  pack_id: string
  pack_name: string
  /** Its file in the pack (`assets/…`). */
  path: string
  width: number
  height: number
}

/** Where a picture is shown: a dashboard, or a user theme's background. */
export interface PictureUse {
  kind: 'dashboard' | 'theme'
  id: string
  title: string
}

/** A picture someone uploaded to the picture library (re-encoded by the server). */
export interface UserPicture {
  source: 'user'
  asset_id: string
  name: string
  content_type: 'image/png' | 'image/jpeg'
  width: number
  height: number
  bytes: number
  added_at: string
  used_by: PictureUse[]
  /** The albums (picture sources) it's in, by id. */
  albums?: string[]
}

export type ArtworkEntry = PackArtwork | UserPicture

export interface PictureDeleteResult {
  /** False when it's still shown somewhere and `force` wasn't set: `used_by` says where. */
  deleted: boolean
  used_by: PictureUse[]
}

export interface AssetPayload {
  asset_id: string
  content_type: 'image/png' | 'image/jpeg'
  width: number
  height: number
  data: string
}

/** Where a slideshow's pictures come from (crates/runewatt-server/src/picture_sources). */
export interface PictureSource {
  id: string
  name: string
  kind: 'album' | 'folder' | 'url' | 'eink'
  /** "All my pictures" (`library`) and the e-ink frames' photos (`eink`): always there. */
  builtin: boolean
  count: number
  /** When a folder was last walked or an address fetched, and what went wrong. */
  updated?: string | null
  error?: string | null
  /** A folder with more pictures than are shown. */
  truncated?: boolean
  /** Admins only. */
  path?: string
  url?: string
  every_minutes?: number
}

export interface SourceItem {
  id: string
  name: string
  date?: string
}

/** A source's pictures: each loads from `${path}${id}?w=<width>&token=<token>`. */
export interface SourceItems {
  source: PictureSource
  items: SourceItem[]
  path: string
  token: string
  /** Unix seconds when the token stops working. */
  expires: number
}

export interface SourceRemoveResult {
  removed: boolean
  used_by: { kind: 'dashboard' | 'frame'; id?: string; title: string }[]
}
