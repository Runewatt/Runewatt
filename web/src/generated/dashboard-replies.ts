// Written by crates/runewatt-server/src/web_types.rs from the types the server sends. Don't edit:
// change the type in Rust and run `cargo test -p runewatt-server web_types`.

import type { Dashboard, DashboardTheme } from '@/dashboards/types'
import type { Theme } from '@/themes/schema'

/** A dashboard, as the list shows it. */
export type DashboardSummary = {
  dashboard_id: string
  title: string
  icon: string
  /** The home dashboard nobody saved yet: the app makes it from the areas. */
  generated: boolean
  /** Its theme's `ref`; null follows the app's. */
  theme: string | null
  /** How many cards the asker can see. */
  cards: number
}

/** A dashboard was saved or deleted (`runewatt/dashboards/subscribe`). */
export type DashboardEvent = {
  event: 'saved' | 'deleted'
  dashboard_id: string
}

/** A dashboard to take elsewhere, with the user theme it uses. */
export type DashboardExport = {
  format: 1
  kind: 'runewatt-dashboard-export'
  dashboard: Dashboard
  themes: DashboardTheme[]
}

/** One face of a pack's font, for the browser to load. */
export type PackFace = {
  family: string
  /** A CSS `font-weight` descriptor: `400`, or `100 900` for a variable font. */
  weight: string
  style: 'normal' | 'italic'
  /** The sha256 of the WOFF2 file, to ask for it by. */
  font_id: string
}

/** A dashboard theme: a user's own, or from an installed theme pack. */
export type ThemeEntry = {
  /** What a dashboard's `theme` holds: `user:<theme id>` or `pack:<pack id>/<theme id>`. */
  ref: string
  source: 'user' | 'pack'
  pack_id?: string
  pack_name?: string
  theme: DashboardTheme
  /** The pack's fonts that its `type.faces` names. */
  fonts?: Array<PackFace>
}

/** An app theme (Settings › Appearance) from an installed theme pack. */
export type AppThemeEntry = {
  pack_id: string
  pack_name: string
  theme: Theme
  /** The pack's fonts that the theme names. */
  fonts?: Array<PackFace>
}

/** A service a template's buttons call. */
export type TemplateAction = {
  service: string
  /** It always asks for confirmation. */
  sensitive: boolean
}

/** A dashboard template from an installed theme pack. */
export type TemplateEntry = {
  pack_id: string
  pack_name: string
  template_id: string
  title: string
  actions: Array<TemplateAction>
  dashboard: Dashboard
}

/** A font from an installed theme pack. */
export type FontPayload = {
  font_id: string
  content_type: 'font/woff2'
  /** The file, in base64. */
  data: string
}

/** An image an installed theme pack carries, for image cards to show. */
export type PackArtwork = {
  asset_id: string
  source: 'pack'
  pack_id: string
  pack_name: string
  /** Its file in the pack (`assets/…`). */
  path: string
  width: number
  height: number
}

/** Where a picture is shown: a dashboard, or a user theme's background. */
export type PictureUse = {
  kind: 'dashboard' | 'theme'
  id: string
  title: string
}

/** A picture someone uploaded to the picture library. */
export type UserPicture = {
  source: 'user'
  used_by: Array<PictureUse>
  /** The sha256 of the kept file: shown as `asset:<asset_id>`. */
  asset_id: string
  name: string
  /** Only ever the type of the image Runewatt encoded. */
  content_type: 'image/png' | 'image/jpeg'
  width: number
  height: number
  bytes: number
  added_at: string
  /**
   * The albums it's in (picture sources of kind `album`, `picture_sources`), by id. Every
   * picture is in "All my pictures" without being listed.
   */
  albums?: Array<string>
}

/** What removing a picture did. */
export type PictureDeleteResult = {
  /** False when it's still shown somewhere and `force` wasn't set: `used_by` says where. */
  deleted: boolean
  used_by: Array<PictureUse>
}

/** A picture from the library or a theme pack. */
export type AssetPayload = {
  asset_id: string
  /** Only ever the type of the image Runewatt encoded. */
  content_type: 'image/png' | 'image/jpeg'
  width: number
  height: number
  /** The file, in base64. */
  data: string
}

/** Where a slideshow's pictures come from. */
export type PictureSource = {
  id: string
  name: string
  kind: 'album' | 'folder' | 'url' | 'eink'
  /** "All my pictures" (`library`) and the e-ink frames' photos (`eink`): always there. */
  builtin: boolean
  count: number
  /** When its folder was last walked or its address fetched. */
  updated?: string
  /** What went wrong the last time. */
  error?: string
  /** A folder with more pictures than are shown. */
  truncated?: boolean
  /** Its folder (for admins only, like the rest). */
  path?: string
  url?: string
  every_minutes?: number
}

/** One picture of a source. */
export type SourceItem = {
  id: string
  name: string
  date?: string
}

/** A source's pictures: each loads from `${path}${id}?w=<width>&token=<token>`. */
export type SourceItems = {
  source: PictureSource
  items: Array<SourceItem>
  path: string
  token: string
  /** Unix seconds when the token stops working. */
  expires: number
}

/** What shows a source's pictures: a dashboard, or an e-ink frame (by name). */
export type SourceUse = {
  kind: 'dashboard' | 'frame'
  id?: string
  title: string
}

/** What removing a source did. */
export type SourceRemoveResult = {
  /** False when it's still shown somewhere and `force` wasn't set: `used_by` says where. */
  removed: boolean
  used_by: Array<SourceUse>
}
