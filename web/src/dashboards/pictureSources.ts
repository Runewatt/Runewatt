// Picture sources (`runewatt/pictures/sources/*`): albums from the picture library, folders on
// the server and image addresses, which slideshow cards and e-ink frames show. The server decodes
// and re-encodes every picture; the browser loads them from
// `/api/runewatt/pictures/<source>/<item>?w=<width>&token=<token>` with the token `items` hands out.
import { defineStore } from 'pinia'
import { ref } from 'vue'
import { HassCommandError } from '@/ha/client'
import { safePicture } from '@/camera/stream'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { t as tr } from '@/i18n'
import type { PictureSource, SourceItem, SourceItems, SourceRemoveResult } from './types'

/** The widths the server makes pictures at (it snaps up to the next). */
export const PICTURE_WIDTHS = [480, 960, 1440, 2048]

/** The width to ask for, for a box `css` pixels wide on this screen. */
export function pictureWidth(css: number, dpr = typeof window === 'undefined' ? 1 : window.devicePixelRatio || 1): number {
  const want = Math.max(1, Math.round(css * dpr))
  return PICTURE_WIDTHS.find((w) => w >= want) ?? PICTURE_WIDTHS[PICTURE_WIDTHS.length - 1]!
}

/** A built-in source's name in the app's language; others keep theirs. */
export function sourceName(s: Pick<PictureSource, 'id' | 'name' | 'builtin'>): string {
  if (s.builtin && s.id === 'library') return tr('psrc.library')
  if (s.builtin && s.id === 'eink') return tr('psrc.eink')
  return s.name
}

/** Where a source's picture loads from: only a same-server path (or, in the demo, a bundled image). */
export function pictureSrc(list: SourceItems, item: SourceItem & { src?: string }, width: number, base?: string): string | null {
  if (item.src) return safePicture(item.src)
  const path = `${list.path}${encodeURIComponent(item.id)}?w=${width}&token=${encodeURIComponent(list.token)}`
  return safePicture(path, base)
}

export type NewSource =
  | { kind: 'album'; name: string; pictures?: string[] }
  | { kind: 'folder'; name: string; path: string }
  | { kind: 'url'; name: string; url: string; every_minutes?: number }

export const usePictureSources = defineStore('pictureSources', () => {
  const hass = useHass()
  const toasts = useToasts()
  const sources = ref<PictureSource[]>([])
  /** null = not asked yet; false = this server has no picture sources. */
  const supported = ref<boolean | null>(null)

  const send = <T>(msg: Record<string, unknown>) => {
    const c = hass.conn
    if (!c) return Promise.reject(new Error(tr('aus.not_connected')))
    return c.sendMessagePromise<T>(msg as { type: string })
  }
  const failed = (e: unknown) => {
    if (e instanceof HassCommandError && e.code === 'unknown_command') supported.value = false
    else toasts.push(e instanceof Error ? e.message : String(e), 'error')
  }

  async function refresh(): Promise<PictureSource[]> {
    try {
      sources.value = await send<PictureSource[]>({ type: 'runewatt/pictures/sources/list' })
      supported.value = true
    } catch (e) {
      if (e instanceof HassCommandError && e.code === 'unknown_command') supported.value = false
    }
    return sources.value
  }

  /** A source's pictures and how to load them; null when it can't be shown (gone, or not this link's). */
  async function items(id: string): Promise<SourceItems | null> {
    try {
      return await send<SourceItems>({ type: 'runewatt/pictures/sources/items', source_id: id })
    } catch {
      return null
    }
  }

  async function add(input: NewSource): Promise<PictureSource | null> {
    try {
      const s = await send<PictureSource>({ type: 'runewatt/pictures/sources/add', ...input })
      await refresh()
      return s
    } catch (e) {
      failed(e)
      return null
    }
  }

  async function update(id: string, patch: Record<string, unknown>): Promise<PictureSource | null> {
    try {
      const s = await send<PictureSource>({ type: 'runewatt/pictures/sources/update', source_id: id, ...patch })
      await refresh()
      return s
    } catch (e) {
      failed(e)
      return null
    }
  }

  /** Remove a source; one shown somewhere stays unless `force` (the answer says where). */
  async function remove(id: string, force: boolean): Promise<SourceRemoveResult | null> {
    try {
      const r = await send<SourceRemoveResult>({ type: 'runewatt/pictures/sources/remove', source_id: id, force })
      if (r.removed) await refresh()
      return r
    } catch (e) {
      failed(e)
      return null
    }
  }

  async function rescan(id: string): Promise<PictureSource | null> {
    try {
      const s = await send<PictureSource>({ type: 'runewatt/pictures/sources/rescan', source_id: id })
      await refresh()
      return s
    } catch (e) {
      failed(e)
      return null
    }
  }

  return { sources, supported, refresh, items, add, update, remove, rescan }
})
