// Deleting automations, scripts and scenes can be undone: the server keeps what was deleted for
// 30 days ("Recently deleted"), the toast after a delete offers Undo, and Duplicate makes an
// editable copy under a new id. Shared by the three stores.
import { ref } from 'vue'
import type { Editor } from '@/automations/types'
import { slugify } from '@/automations/model'
import { useToasts } from '@/stores/toasts'
import { t } from '@/i18n'

export interface TrashedItem {
  id: string
  name: string
  deleted: Editor
  /** When it's dropped for good. */
  expires: string
  /** Automations: whether it was on. */
  enabled?: boolean
}

export type TrashKind = 'automations' | 'scripts' | 'scenes'

/** How long the Undo toast stays. */
export const UNDO_MS = 8000

const ID_KEY: Record<TrashKind, string> = { automations: 'automation_id', scripts: 'script_id', scenes: 'scene_id' }
const message = (e: unknown) => (e instanceof Error ? e.message : String(e))

/** "<name> copy". */
export const copyName = (name: string) => t('dup.name', { name })

/** An id from `name` that none of `taken` has: `movie_time_copy`, then `movie_time_copy_2`, … */
export function freeId(name: string, taken: (id: string) => boolean, fallback = 'copy'): string {
  // slugify falls back to "automation" for a name with no letters or digits; use the kind's word.
  const base = (/[a-z0-9]/i.test(name.normalize('NFKD')) ? slugify(name) : fallback).slice(0, 58)
  if (!taken(base)) return base
  for (let n = 2; n < 10_000; n++) {
    const id = `${base}_${n}`
    if (!taken(id)) return id
  }
  return `${base}_${Date.now().toString(36)}`.slice(0, 64)
}

/** Recently deleted, restore and delete-with-undo for one kind. */
export function useTrash(kind: TrashKind, send: <T>(msg: Record<string, unknown>) => Promise<T>, refresh: () => Promise<void> | void) {
  const toasts = useToasts()
  const items = ref<TrashedItem[]>([])
  const key = ID_KEY[kind]

  let asked = 0
  async function load() {
    const mine = ++asked
    let got: TrashedItem[]
    try {
      got = await send<TrashedItem[]>({ type: `runewatt/${kind}/trash` })
    } catch {
      // An older server keeps nothing: there's nothing to list.
      got = []
    }
    // An older answer arriving after a newer one doesn't put back what's gone.
    if (mine === asked) items.value = got
  }

  async function restore(id: string): Promise<boolean> {
    try {
      await send({ type: `runewatt/${kind}/restore`, [key]: id })
      toasts.push(t('trash.restored'), 'success')
      await Promise.all([refresh(), load()])
      return true
    } catch (e) {
      toasts.push(message(e), 'error')
      return false
    }
  }

  async function purge(id: string): Promise<boolean> {
    try {
      await send({ type: `runewatt/${kind}/purge`, [key]: id })
      items.value = items.value.filter((x) => x.id !== id)
      return true
    } catch (e) {
      toasts.push(message(e), 'error')
      return false
    }
  }

  /** Delete, with Undo in the toast while it shows. */
  async function remove(id: string, name: string): Promise<boolean> {
    try {
      const r = await send<{ restorable?: boolean }>({ type: `runewatt/${kind}/delete`, [key]: id })
      if (r?.restorable) toasts.push(t('trash.deleted', { name }), 'info', { label: t('trash.undo'), run: () => void restore(id) }, UNDO_MS)
      else toasts.push(t('aus.deleted'), 'success')
      await Promise.all([refresh(), load()])
      return true
    } catch (e) {
      toasts.push(message(e), 'error')
      return false
    }
  }

  return { items, load, restore, purge, remove }
}
