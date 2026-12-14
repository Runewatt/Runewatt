// Demo-mode implementation of `runewatt/pictures/sources/*`. Mirrors the server
// (crates/runewatt-server/src/picture_sources): "All my pictures" is the demo's picture library,
// a "Photos" folder source shows the bundled theme-pack artwork, and new folder and address
// sources show bundled pictures too (the demo has no server folders and fetches nothing).

import { demoPhotoUrls, MockError, type DashboardsMock } from './mock'
import type { PictureSource, SourceItem, SourceRemoveResult } from './types'

type Kind = { kind: 'album' } | { kind: 'folder'; path: string } | { kind: 'url'; url: string; every_minutes: number }
type Saved = { id: string; name: string; created: string; updated?: string } & Kind

/** The server's limits (picture_sources/mod.rs). */
const MAX_SOURCES = 32
const MIN_EVERY = 1
const MAX_EVERY = 1440
/** The folders the demo "server" lets admins add from (Settings › Server › Pictures). */
const DEMO_ROOTS = ['/pictures', '/config/pictures']

export class PictureSourcesMock {
  saved: Saved[] = [{ id: 'photos', name: 'Photos', kind: 'folder', path: '/pictures', created: '2026-12-01T09:00:00Z' }]

  constructor(private dash: DashboardsMock) {}

  private find(id: string): Saved | undefined {
    return this.saved.find((s) => s.id === id)
  }

  /** A source's pictures; demo items carry `src`, the bundled image (or the library picture's data URL). */
  private items(id: string): (SourceItem & { src: string })[] {
    const library = (album?: string) =>
      this.dash.pictures
        .filter((p) => !album || (p.entry.albums ?? []).includes(album))
        .map((p) => ({ id: p.entry.asset_id.slice(0, 16), name: p.entry.name, date: p.entry.added_at, src: `data:${p.type};base64,${p.data}` }))
    if (id === 'library') return library()
    const s = this.find(id)
    if (!s) throw new MockError('not_found', 'no such picture source')
    if (s.kind === 'album') return library(s.id)
    const photos = demoPhotoUrls().map((p, i) => ({ id: `demo${String(i).padStart(12, '0')}`, name: p.name, date: '2026-11-0' + ((i % 9) + 1) + 'T12:00:00Z', src: p.url }))
    return s.kind === 'url' ? photos.slice(0, 1) : photos
  }

  private view(s: Saved): PictureSource {
    const base = { id: s.id, name: s.name, kind: s.kind, builtin: false, count: this.items(s.id).length, updated: s.updated ?? s.created, error: null, truncated: false }
    if (s.kind === 'folder') return { ...base, path: s.path }
    if (s.kind === 'url') return { ...base, url: s.url, every_minutes: s.every_minutes }
    return base
  }

  list(): PictureSource[] {
    return [{ id: 'library', name: 'All my pictures', kind: 'album', builtin: true, count: this.items('library').length }, ...this.saved.map((s) => this.view(s))]
  }

  private viewOf(id: string): PictureSource {
    const v = this.list().find((s) => s.id === id)
    if (!v) throw new MockError('not_found', 'no such picture source')
    return v
  }

  private uniqueId(name: string): string {
    const base = name.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 40) || 'pictures'
    const taken = (id: string) => id === 'library' || id === 'eink' || !!this.find(id)
    if (!taken(base)) return base
    for (let n = 2; ; n++) if (!taken(`${base}_${n}`)) return `${base}_${n}`
  }

  private static nameOf(msg: Record<string, unknown>): string | undefined {
    if (msg.name === undefined) return undefined
    const name = String(msg.name).replace(/\s+/g, ' ').trim().slice(0, 60)
    if (!name) throw new MockError('invalid_format', 'a source needs a name')
    return name
  }

  private static folder(raw: unknown): string {
    const path = typeof raw === 'string' ? raw.trim() : ''
    if (!path) throw new MockError('invalid_format', 'path is required')
    if (!DEMO_ROOTS.some((r) => path === r || path.startsWith(`${r}/`)) || path.split('/').includes('..'))
      throw new MockError('not_allowed', 'this folder is not inside a picture folder (Settings › Server › Pictures)')
    return path
  }

  private static address(rawUrl: unknown, rawEvery: unknown): { url: string; every_minutes: number } {
    const url = typeof rawUrl === 'string' ? rawUrl.trim() : ''
    let ok = false
    try {
      ok = ['http:', 'https:'].includes(new URL(url).protocol)
    } catch {
      ok = false
    }
    if (!ok) throw new MockError('invalid_format', 'url must be an http or https address')
    const every = rawEvery === undefined ? 10 : Number(rawEvery)
    if (!Number.isInteger(every) || every < MIN_EVERY || every > MAX_EVERY) throw new MockError('invalid_format', `every_minutes is ${MIN_EVERY} to ${MAX_EVERY}`)
    return { url, every_minutes: every }
  }

  /** Put an album's pictures (by library id) in it, and take the rest out. */
  private setAlbum(id: string, pictures: unknown) {
    if (!Array.isArray(pictures)) throw new MockError('invalid_format', 'pictures must be a list of picture ids')
    const want = new Set(pictures.map(String))
    for (const w of want) if (!this.dash.pictures.some((p) => p.entry.asset_id === w)) throw new MockError('not_found', 'no such picture in the library')
    for (const p of this.dash.pictures) {
      const albums = (p.entry.albums ?? []).filter((a) => a !== id)
      if (want.has(p.entry.asset_id)) albums.push(id)
      p.entry = { ...p.entry, albums }
    }
  }

  /** The dashboards whose slideshow cards show source `id`. */
  private usage(id: string): SourceRemoveResult['used_by'] {
    return [...this.dash.dashboards.values()]
      .filter((d) => d.sections.some((s) => s.cards.some((c) => c.type === 'slideshow' && c.options?.source === id)))
      .map((d) => ({ kind: 'dashboard' as const, id: d.id, title: d.title }))
  }

  handle(msg: Record<string, unknown>): unknown {
    const op = String(msg.type).slice('runewatt/pictures/sources/'.length)
    const sid = () => {
      const v = msg.source_id
      if (typeof v !== 'string') throw new MockError('invalid_format', 'source_id is required')
      return v
    }
    const mine = () => {
      const id = sid()
      const s = this.find(id)
      if (!s) throw id === 'library' || id === 'eink' ? new MockError('not_allowed', 'built-in sources can’t be changed') : new MockError('not_found', 'no such picture source')
      return s
    }
    switch (op) {
      case 'list':
        return this.list()
      case 'items': {
        const source = this.viewOf(sid())
        return { source, items: this.items(source.id), path: `/api/runewatt/pictures/${source.id}/`, token: 'demo', expires: Math.floor(Date.now() / 1000) + 3600 }
      }
      case 'add': {
        const name = PictureSourcesMock.nameOf(msg)
        if (!name) throw new MockError('invalid_format', 'a source needs a name')
        if (this.saved.length >= MAX_SOURCES) throw new MockError('not_allowed', `at most ${MAX_SOURCES} picture sources`)
        const base = { id: this.uniqueId(name), name, created: new Date().toISOString() }
        let s: Saved
        if (msg.kind === 'album') s = { ...base, kind: 'album' }
        else if (msg.kind === 'folder') s = { ...base, kind: 'folder', path: PictureSourcesMock.folder(msg.path) }
        else if (msg.kind === 'url') s = { ...base, kind: 'url', ...PictureSourcesMock.address(msg.url, msg.every_minutes) }
        else throw new MockError('invalid_format', 'kind is album, folder or url')
        if (s.kind === 'album' && msg.pictures !== undefined) this.setAlbum(s.id, msg.pictures)
        this.saved.push(s)
        return this.view(s)
      }
      case 'update': {
        const s = mine()
        const name = PictureSourcesMock.nameOf(msg)
        let next: Saved = { ...s, ...(name ? { name } : {}) }
        if (s.kind === 'folder' && msg.path !== undefined) next = { ...next, kind: 'folder', path: PictureSourcesMock.folder(msg.path) }
        if (s.kind === 'url' && (msg.url !== undefined || msg.every_minutes !== undefined))
          next = { ...next, kind: 'url', ...PictureSourcesMock.address(msg.url ?? s.url, msg.every_minutes ?? s.every_minutes) }
        if (msg.pictures !== undefined) {
          if (s.kind !== 'album') throw new MockError('invalid_format', 'only an album holds library pictures')
          this.setAlbum(s.id, msg.pictures)
        }
        this.saved = this.saved.map((x) => (x === s ? next : x))
        return this.view(next)
      }
      case 'remove': {
        const s = mine()
        const used_by = this.usage(s.id)
        if (used_by.length && msg.force !== true) return { removed: false, used_by }
        this.saved = this.saved.filter((x) => x !== s)
        if (s.kind === 'album') this.setAlbum(s.id, [])
        return { removed: true, used_by }
      }
      case 'rescan': {
        const s = mine()
        s.updated = new Date().toISOString()
        return this.view(s)
      }
      default:
        throw new MockError('unknown_command', `Unknown command: ${String(msg.type)}`)
    }
  }
}
