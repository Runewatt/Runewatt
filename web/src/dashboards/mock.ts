// Demo-mode implementation of `runewatt/dashboards/*` (the in-browser mock server). Mirrors the
// real server's behavior and validation so the editor can be used without a backend.

import packsJson from './demo/packs.json'
import showcaseJson from './demo/showcase.json'
import skylineUrl from './demo/neon-arcade-skyline.jpg?url'
import groundFloorUrl from './demo/plans/ground-floor.png?url'
import { validateDashboard, dashboardActions, slugify } from './model'
import { dashboardFaces, validateDashboardTheme } from './theme'
import { validateTheme, type Theme } from '@/themes/schema'
import { checkFaces, checkPackFaces, type PackFace } from '@/themes/packFonts'
import type { ArtworkEntry, Dashboard, DashboardTheme, PackArtwork, PictureUse, TemplateEntry, ThemeEntry, UserPicture } from './types'
import type { InstalledPlugin, RegistryPlugin } from '@/plugins/types'

interface DemoPack {
  id: string
  name: string
  version: string
  description: string
  keywords: string[]
  themes: unknown[]
  /** App themes (Settings › Appearance), in the app-theme format. */
  app_themes: unknown[]
  templates: unknown[]
  images: string[]
  /** The pack's font files, copied next to packs.json as `file`. */
  fonts?: (PackFace & { file: string })[]
  dir: string
}

export const DEMO_PACKS = packsJson as DemoPack[]

const IMAGE_URLS: Record<string, string> = { 'runewatt.theme_neon_arcade/assets/skyline.jpg': skylineUrl }
/** Demo copies of other pack images (app theme textures and artwork), by file name: `<pack dir>-<file>`. */
const PNG_URLS: Record<string, string> = Object.fromEntries(
  Object.entries(import.meta.glob<string>('./demo/*.{png,webp}', { query: '?url', import: 'default', eager: true })).map(([k, v]) => [k.slice('./demo/'.length), v]),
)
/** The bundled pictures the demo's "Photos" folder source shows: the theme packs' artwork. */
export function demoPhotoUrls(): { name: string; url: string }[] {
  const named = Object.entries(PNG_URLS).map(([file, url]) => ({ name: file.replace(/\.(png|webp)$/, ''), url }))
  return [{ name: 'neon-arcade-skyline', url: skylineUrl }, ...named].sort((a, b) => a.name.localeCompare(b.name))
}
/** Demo copies of pack fonts, by file name (fetched only when a theme that uses one shows). */
const FONT_URLS: Record<string, string> = Object.fromEntries(
  Object.entries(import.meta.glob<string>('./demo/*.woff2', { query: '?url', import: 'default', eager: true })).map(([k, v]) => [k.slice('./demo/'.length), v]),
)

/** A stable 64-hex id per pack image (the real server uses the sha256 of the re-encoded image). */
export function demoAssetId(packId: string, path: string): string {
  let h = 0x811c9dc5
  let out = ''
  for (let round = 0; round < 8; round++) {
    for (const ch of `${packId}/${path}#${round}`) h = Math.imul(h ^ ch.charCodeAt(0), 0x01000193) >>> 0
    out += h.toString(16).padStart(8, '0')
  }
  return out
}

/** The showcase floor plan's picture: the demo serves it as the server would serve a picture the showcase came with. */
export const DEMO_PLAN_ASSET = demoAssetId('showcase', 'plans/ground-floor.png')

async function base64Of(url: string): Promise<string> {
  const buf = new Uint8Array(await (await fetch(url)).arrayBuffer())
  let bin = ''
  for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
  return btoa(bin)
}

export class MockError extends Error {
  constructor(
    public code: string,
    message: string,
  ) {
    super(message)
  }
}

function packThemes(p: DemoPack): DashboardTheme[] {
  return p.themes.flatMap((raw) => {
    const r = validateDashboardTheme(raw, p.images)
    if (!r.ok) return []
    const t = structuredClone(r.value)
    if (t.background?.kind === 'image' && t.background.asset.startsWith('assets/')) t.background.asset = `asset:${demoAssetId(p.id, t.background.asset)}`
    return [t]
  })
}

/** A pack's templates, with their image cards' `assets/…` pointed at asset ids as the server does. */
function packTemplates(p: DemoPack): Dashboard[] {
  return (p.templates as Dashboard[]).map((raw) => {
    const d = structuredClone(raw)
    for (const s of d.sections) for (const c of s.cards) if (c.options?.asset?.startsWith('assets/')) c.options.asset = `asset:${demoAssetId(p.id, c.options.asset)}`
    return d
  })
}

/** Every image card's artwork in a dashboard. */
function cardAssets(d: Dashboard | undefined): string[] {
  return (d?.sections ?? []).flatMap((s) => s.cards.flatMap((c) => (c.options?.asset ? [c.options.asset] : [])))
}

function packAppThemes(p: DemoPack): Theme[] {
  return p.app_themes.flatMap((raw) => {
    // The server serves a texture by its asset id, as it does a dashboard background.
    const t = structuredClone(raw) as { texture?: { image?: unknown } }
    const image = t.texture?.image
    if (typeof image === 'string' && image.startsWith('assets/')) t.texture!.image = `asset:${demoAssetId(p.id, image)}`
    const r = validateTheme(t)
    return r.ok ? [r.theme] : []
  })
}

/** Catalog entries for the demo theme packs (shown in Plugins → Browse with a Theme badge). */
export function demoPackRegistry(): RegistryPlugin[] {
  return DEMO_PACKS.map((p) => {
    const themes = packThemes(p)
    const templates = (p.templates as Dashboard[]).map((d) => ({ id: d.id, title: d.title }))
    const actions = (p.templates as Dashboard[]).flatMap((d) => dashboardActions(d))
    return {
      ref: `${p.id}@${p.version}`,
      id: p.id,
      name: p.name,
      version: p.version,
      publisher: 'Runewatt',
      summary: p.description,
      category: 'theme',
      kind: 'theme',
      capabilities: [],
      theme_pack: {
        themes: [
          ...themes.map((t) => ({ id: t.id, name: t.name, scheme: t.scheme, palette: t.palette, family: t.family, variant: t.variant })),
          ...packAppThemes(p).map((t) => ({ id: t.id, name: t.name, scheme: t.scheme, palette: { ...t.tokens }, family: p.name, variant: t.name === p.name ? null : t.name, app: true })),
        ],
        templates,
        actions: actions.filter((a, i) => actions.findIndex((b) => b.service === a.service) === i),
        images: p.images.length,
      },
      provenance: { tier: 'signed', verified: false, signed: true, signer: 'Runewatt (demo)', claimed_author: 'Runewatt contributors', digest: demoAssetId(p.id, 'pkg') },
      size_bytes: p.dir === 'neon-arcade' ? 238_000 : p.dir === 'linen' ? 14_000 : 6_000,
      updated: '2026-11-25',
    } as RegistryPlugin
  })
}

/** The picture library's limits, as the server has them (crates/runewatt-server/src/dashboard_pictures.rs). */
const MAX_PICTURE_UPLOAD = 3 << 20
const MAX_PICTURES = 100

/** The kind of picture taken, by its first bytes: JPEG, PNG or WebP (never SVG). */
function pictureType(bytes: Uint8Array): 'image/jpeg' | 'image/png' | 'image/webp' | null {
  const at = (i: number, s: string) => [...s].every((c, k) => bytes[i + k] === c.charCodeAt(0))
  if (bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) return 'image/jpeg'
  if (bytes[0] === 0x89 && at(1, 'PNG\r\n\x1a\n')) return 'image/png'
  if (at(0, 'RIFF') && at(8, 'WEBP')) return 'image/webp'
  return null
}

export class DashboardsMock {
  dashboards = new Map<string, Dashboard>()
  themes = new Map<string, DashboardTheme>()
  /** The picture library: newest first, with each picture's bytes as base64 (the demo keeps them as given). */
  pictures: { entry: Omit<UserPicture, 'used_by'>; data: string; type: string }[] = []

  constructor(private installed: () => InstalledPlugin[]) {
    // Showcase dashboards (and their two user themes) so the demo shows what dashboards can do.
    for (const t of showcaseJson.themes as DashboardTheme[]) this.themes.set(t.id, structuredClone(t))
    for (const d of showcaseJson.dashboards as unknown as Dashboard[]) this.dashboards.set(d.id, structuredClone(d))
  }

  private packs(): DemoPack[] {
    const ids = new Set(this.installed().filter((p) => p.kind === 'theme' && p.status !== 'disabled').map((p) => p.id))
    return DEMO_PACKS.filter((p) => ids.has(p.id))
  }

  themeList(): ThemeEntry[] {
    const out: ThemeEntry[] = [...this.themes.values()].map((t) => ({ ref: `user:${t.id}`, source: 'user', theme: t }))
    for (const p of this.packs()) {
      for (const t of packThemes(p)) {
        const fonts = checkFaces(p.fonts ?? [], dashboardFaces(t))
        out.push({ ref: `pack:${p.id}/${t.id}`, source: 'pack', pack_id: p.id, pack_name: p.name, theme: t, ...(fonts.length ? { fonts } : {}) })
      }
    }
    return out
  }

  appThemeList(): { pack_id: string; pack_name: string; theme: Theme; fonts?: PackFace[] }[] {
    return this.packs().flatMap((p) =>
      packAppThemes(p).map((theme) => {
        const fonts = checkPackFaces(p.fonts ?? [], theme)
        return { pack_id: p.id, pack_name: p.name, theme, ...(fonts.length ? { fonts } : {}) }
      }),
    )
  }

  templateList(): TemplateEntry[] {
    return this.packs().flatMap((p) =>
      packTemplates(p).map((d) => ({ pack_id: p.id, pack_name: p.name, template_id: d.id, title: d.title, actions: dashboardActions(d), dashboard: d })),
    )
  }

  private uniqueId(title: string) {
    const base = slugify(title)
    if (base !== 'home' && !this.dashboards.has(base)) return base
    for (let n = 2; ; n++) if (!this.dashboards.has(`${base}-${n}`)) return `${base}-${n}`
  }

  /** What image cards can show: the picture library, then the installed packs' images (not their icons). */
  artworkList(): ArtworkEntry[] {
    const packs = this.packs().flatMap((p) => p.images.map((path): PackArtwork => ({ source: 'pack', asset_id: demoAssetId(p.id, path), pack_id: p.id, pack_name: p.name, path, width: 1600, height: 1000 })))
    return [...this.pictures.map((p) => this.pictureEntry(p.entry)), ...packs]
  }

  private pictureEntry(entry: Omit<UserPicture, 'used_by'>): UserPicture {
    return { ...entry, used_by: this.pictureUsage(entry.asset_id) }
  }

  /** The dashboards and user themes that show a picture. */
  pictureUsage(assetId: string): PictureUse[] {
    const needle = `asset:${assetId}`
    return [
      ...[...this.dashboards.values()].filter((d) => JSON.stringify(d).includes(needle)).map((d): PictureUse => ({ kind: 'dashboard', id: d.id, title: d.title })),
      ...[...this.themes.values()].filter((t) => JSON.stringify(t).includes(needle)).map((t): PictureUse => ({ kind: 'theme', id: t.id, title: t.name })),
    ]
  }

  private picture(msg: Record<string, unknown>) {
    const aid = String(msg.asset_id ?? '')
    const p = this.pictures.find((x) => x.entry.asset_id === aid)
    if (!p) throw new MockError('not_found', 'no such picture')
    return p
  }

  private async addPicture(msg: Record<string, unknown>): Promise<UserPicture> {
    const data = typeof msg.data === 'string' ? msg.data.trim() : ''
    if (!data) throw new MockError('invalid_format', 'data is required')
    let bin: string
    try {
      bin = atob(data)
    } catch {
      throw new MockError('invalid_format', 'data must be base64')
    }
    if (bin.length > MAX_PICTURE_UPLOAD) throw new MockError('invalid_format', 'pictures are limited to 3 MiB')
    const bytes = Uint8Array.from(bin.slice(0, 16), (c) => c.charCodeAt(0))
    const type = pictureType(bytes)
    if (!type) throw new MockError('invalid_format', /<svg|<\?xml/i.test(bin.slice(0, 512)) ? 'this picture can’t be used: SVG images are not allowed' : 'this picture can’t be used: not a PNG, WebP or JPEG image')
    const asset_id = demoAssetId('picture', data)
    const have = this.pictures.find((p) => p.entry.asset_id === asset_id)
    if (have) return this.pictureEntry(have.entry)
    if (this.pictures.length >= MAX_PICTURES) throw new MockError('not_allowed', `the picture library holds at most ${MAX_PICTURES} pictures; remove one first`)
    let width = 0
    let height = 0
    if (typeof createImageBitmap === 'function') {
      try {
        const b = await createImageBitmap(new Blob([Uint8Array.from(bin, (c) => c.charCodeAt(0))], { type }))
        ;({ width, height } = b)
        b.close()
      } catch {
        throw new MockError('invalid_format', 'this picture can’t be used: can’t decode image')
      }
    }
    const name = (typeof msg.name === 'string' ? msg.name : '').replace(/\s+/g, ' ').trim().slice(0, 60) || 'Picture'
    const entry = { source: 'user' as const, asset_id, name, content_type: type === 'image/png' ? ('image/png' as const) : ('image/jpeg' as const), width, height, bytes: bin.length, added_at: new Date().toISOString() }
    this.pictures.unshift({ entry, data, type })
    return this.pictureEntry(entry)
  }

  private save(d: Dashboard, kept?: Dashboard): Dashboard {
    const { generated, ...rest } = d
    void generated
    const r = validateDashboard(rest)
    if (!r.ok) throw new MockError('invalid_format', r.errors.slice(0, 8).join('; '))
    // Image cards show installed pack artwork only, keeping what the dashboard already showed.
    const had = cardAssets(kept ?? this.dashboards.get(rest.id))
    const installed = new Set(this.artworkList().map((a) => `asset:${a.asset_id}`))
    const stray = cardAssets(rest as Dashboard).find((a) => !had.includes(a) && !installed.has(a))
    if (stray) throw new MockError('invalid_format', `a card shows ${stray}, which is not an installed theme-pack image or an uploaded picture`)
    if (rest.theme?.startsWith('user:') && !this.themes.has(rest.theme.slice(5))) throw new MockError('invalid_format', `no user theme ${rest.theme.slice(5)}`)
    if (!this.dashboards.has(rest.id) && this.dashboards.size >= 50) throw new MockError('not_allowed', 'at most 50 dashboards')
    const copy = structuredClone(rest) as Dashboard
    this.dashboards.set(copy.id, copy)
    return structuredClone(copy)
  }

  async handle(msg: Record<string, unknown>): Promise<unknown> {
    const op = String(msg.type).slice('runewatt/dashboards/'.length)
    const id = () => {
      const v = msg.dashboard_id
      if (typeof v !== 'string') throw new MockError('invalid_format', 'dashboard_id is required')
      return v
    }
    switch (op) {
      case 'list': {
        const out = [...this.dashboards.values()].map((d) => ({
          dashboard_id: d.id, title: d.title, icon: d.icon ?? 'dashboard', generated: false, theme: d.theme ?? null,
          cards: d.sections.reduce((n, s) => n + s.cards.length, 0),
        }))
        if (!this.dashboards.has('home')) out.unshift({ dashboard_id: 'home', title: 'Home', icon: 'home', generated: true, theme: null, cards: 0 })
        return out.sort((a, b) => Number(a.dashboard_id !== 'home') - Number(b.dashboard_id !== 'home') || a.title.localeCompare(b.title))
      }
      case 'get': {
        const d = this.dashboards.get(id())
        if (d) return structuredClone(d)
        if (id() === 'home') return { format: 1, id: 'home', title: 'Home', icon: 'home', generated: true, sections: [] }
        throw new MockError('not_found', `no dashboard ${id()}`)
      }
      case 'save':
        return this.save(msg.dashboard as Dashboard)
      case 'delete':
        if (!this.dashboards.delete(id())) throw new MockError('not_found', `no dashboard ${id()}`)
        return null
      case 'duplicate': {
        const src = this.dashboards.get(id())
        if (!src) throw new MockError('not_found', `no dashboard ${id()}`)
        const title = typeof msg.title === 'string' ? msg.title : `${src.title} copy`
        return this.save({ ...structuredClone(src), id: this.uniqueId(title), title }, src)
      }
      case 'export': {
        const d = this.dashboards.get(id())
        if (!d) throw new MockError('not_found', `no dashboard ${id()}`)
        const t = d.theme?.startsWith('user:') ? this.themes.get(d.theme.slice(5)) : undefined
        return { format: 1, kind: 'runewatt-dashboard-export', dashboard: structuredClone(d), themes: t ? [t] : [] }
      }
      case 'import': {
        const doc = msg.document as { dashboard?: Dashboard; themes?: unknown[] } & Dashboard
        const dash = doc.dashboard ?? doc
        for (const raw of doc.dashboard ? (doc.themes ?? []) : []) {
          const r = validateDashboardTheme(raw, null)
          if (!r.ok) throw new MockError('invalid_format', r.errors.join('; '))
          this.themes.set(r.value.id, r.value)
        }
        return this.save({ ...structuredClone(dash), id: this.uniqueId(dash.title ?? 'Imported') })
      }
      case 'themes/list':
        return this.themeList()
      case 'themes/save': {
        const r = validateDashboardTheme(msg.theme, null)
        if (!r.ok) throw new MockError('invalid_format', r.errors.slice(0, 8).join('; '))
        const bg = r.value.background
        if (bg?.kind === 'image' && !this.pictures.some((p) => bg.asset === `asset:${p.entry.asset_id}`) && !this.themeList().some((e) => e.source === 'pack' && e.theme.background?.kind === 'image' && e.theme.background.asset === bg.asset))
          throw new MockError('invalid_format', 'background.asset is not an installed theme-pack image or an uploaded picture')
        this.themes.set(r.value.id, r.value)
        return r.value
      }
      case 'themes/delete': {
        const tid = String(msg.theme_id ?? '')
        if ([...this.dashboards.values()].some((d) => d.theme === `user:${tid}`)) throw new MockError('not_allowed', 'this theme is used by a dashboard; pick another theme there first')
        if (!this.themes.delete(tid)) throw new MockError('not_found', `no theme ${tid}`)
        return null
      }
      case 'templates/list':
        return this.templateList()
      case 'app_themes/list':
        return this.appThemeList()
      case 'assets/list':
        return this.artworkList()
      case 'pictures/upload':
        return this.addPicture(msg)
      case 'pictures/rename': {
        const p = this.picture(msg)
        const name = (typeof msg.name === 'string' ? msg.name : '').replace(/\s+/g, ' ').trim().slice(0, 60)
        if (!name) throw new MockError('invalid_format', 'a picture needs a name')
        p.entry = { ...p.entry, name }
        return this.pictureEntry(p.entry)
      }
      case 'pictures/delete': {
        const p = this.picture(msg)
        const used_by = this.pictureUsage(p.entry.asset_id)
        if (used_by.length && msg.force !== true) return { deleted: false, used_by }
        this.pictures = this.pictures.filter((x) => x !== p)
        return { deleted: true, used_by }
      }
      case 'templates/adopt': {
        const t = this.templateList().find((x) => x.pack_id === msg.pack_id && x.template_id === msg.template_id)
        if (!t) throw new MockError('not_found', 'no such template')
        const title = typeof msg.title === 'string' ? msg.title : t.title
        return this.save({ ...structuredClone(t.dashboard), id: this.uniqueId(title), title })
      }
      case 'asset': {
        const aid = String(msg.asset_id ?? '')
        if (!/^[0-9a-f]{64}$/.test(aid)) throw new MockError('invalid_format', 'asset_id must be a sha256 hex digest')
        const mine = this.pictures.find((p) => p.entry.asset_id === aid)
        if (mine) return { asset_id: aid, content_type: mine.type, width: mine.entry.width, height: mine.entry.height, data: mine.data }
        if (aid === DEMO_PLAN_ASSET) return { asset_id: aid, content_type: 'image/png', width: 1600, height: 1000, data: await base64Of(groundFloorUrl) }
        for (const p of this.packs())
          for (const path of p.images) {
            if (demoAssetId(p.id, path) !== aid) continue
            const url = IMAGE_URLS[`${p.id}/${path}`] ?? PNG_URLS[`${p.dir}-${path.slice('assets/'.length)}`]
            if (!url) break
            const buf = new Uint8Array(await (await fetch(url)).arrayBuffer())
            let bin = ''
            for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
            return { asset_id: aid, content_type: path.endsWith('.png') ? 'image/png' : path.endsWith('.webp') ? 'image/webp' : 'image/jpeg', width: 1600, height: 1000, data: btoa(bin) }
          }
        throw new MockError('not_found', 'no such asset')
      }
      case 'font': {
        const fid = String(msg.font_id ?? '')
        if (!/^[0-9a-f]{64}$/.test(fid)) throw new MockError('invalid_format', 'font_id must be a sha256 hex digest')
        const file = this.packs().flatMap((p) => p.fonts ?? []).find((f) => f.font_id === fid)?.file
        const url = file && FONT_URLS[file]
        if (!url) throw new MockError('not_found', 'no such font')
        const buf = new Uint8Array(await (await fetch(url)).arrayBuffer())
        let bin = ''
        for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
        return { font_id: fid, content_type: 'font/woff2', data: btoa(bin) }
      }
      default:
        throw new MockError('unknown_command', `Unknown command: ${String(msg.type)}`)
    }
  }
}
