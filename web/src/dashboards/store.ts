import { defineStore } from 'pinia'
import { officialThemeRef } from '@/plugins/identity'
import { computed, reactive, ref, shallowRef, watch } from 'vue'
import { HassCommandError } from '@/ha/client'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { newId, slugify, validateDashboard } from './model'
import { generateHome } from './homeLayout'
import { useThemeStore } from '@/stores/theme'
import { validateDashboardTheme, fromAppTheme } from './theme'
import { t as tr } from '@/i18n'
import type { ArtworkEntry, AssetPayload, Card, Dashboard, DashboardExport, DashboardSummary, DashboardTheme, PictureDeleteResult, Section, TemplateEntry, ThemeEntry, UserPicture } from './types'
import { encodePicture, PictureError } from './pictures'

const unsupported = (e: unknown) => e instanceof HassCommandError && e.code === 'unknown_command'
const msgOf = (e: unknown) => (e instanceof Error ? e.message : String(e))
const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v)) as T
const MAX_UNDO = 60
/** The dashboards kept to show offline (src/utils/lastState.ts): the ones opened most recently. */
const MAX_KEPT = 20
const KEPT = 'dashboards'

/** What the last-known state keeps of the dashboards, so the ones opened before show offline. */
interface KeptDashboards {
  supported: boolean | null
  list: DashboardSummary[]
  /** Oldest first. */
  byId: Record<string, Dashboard>
  /** The themes those dashboards use. */
  themes: ThemeEntry[]
}

export const useDashboards = defineStore('dashboards', () => {
  const hass = useHass()
  const toasts = useToasts()

  /** null = not asked yet; false = this server has no dashboard API (older Runewatt or Home Assistant). */
  const supported = ref<boolean | null>(null)
  const list = ref<DashboardSummary[]>([])
  const stored = shallowRef<Dashboard | null>(null)
  const themes = ref<ThemeEntry[]>([])
  const templates = ref<TemplateEntry[]>([])
  const loading = ref(false)
  const assets = reactive(new Map<string, string>())
  const pendingAssets = new Map<string, Promise<void>>()
  const opened = new Map<string, Dashboard>()
  let openSequence = 0
  let assetEpoch = 0

  const editing = ref(false)
  const draft = ref<Dashboard | null>(null)
  const undoStack = ref<string[]>([])
  const redoStack = ref<string[]>([])
  const dirty = ref(false)
  const saving = ref(false)

  const generatedHome = computed<Dashboard>(() => {
    const { groups, ungrouped } = hass.areaGroups
    return generateHome({ areas: hass.areas, groups, ungrouped })
  })

  /** What's on screen: the draft while editing, else the stored dashboard (or generated home). */
  const current = computed<Dashboard | null>(() => {
    if (editing.value && draft.value) return draft.value
    const s = stored.value
    if (!s) return supported.value === false ? generatedHome.value : null
    return s.generated ? generatedHome.value : s
  })

  const conn = () => {
    const c = hass.conn
    if (!c) throw new Error(tr('aus.not_connected'))
    return c
  }
  const send = <T>(msg: Record<string, unknown>) => conn().sendMessagePromise<T>(msg as { type: string })

  /** The list on screen came from the last-known state: ask for it again once connected. */
  let listKept = false

  /** Keep what's on screen (and `opened`) with the last-known state. */
  function remember(opened?: Dashboard) {
    if (hass.mode !== 'live' || hass.offline) return
    const prev = hass.kept<KeptDashboards>(KEPT)
    const byId = { ...prev?.byId }
    if (opened) {
      delete byId[opened.id]
      byId[opened.id] = opened
    }
    const ids = Object.keys(byId)
    for (const id of ids.slice(0, Math.max(0, ids.length - MAX_KEPT))) delete byId[id]
    const used = new Set(Object.values(byId).map((d) => d.theme))
    const byRef = new Map([...(prev?.themes ?? []), ...themes.value].map((t) => [t.ref, t]))
    hass.keep(KEPT, {
      supported: supported.value,
      list: list.value,
      byId,
      themes: [...byRef.values()].filter((t) => used.has(t.ref)),
    } satisfies KeptDashboards)
  }

  /** Offline: the dashboard as it was last opened on this device (none if it never was). */
  function openKept(id: string) {
    const k = hass.kept<KeptDashboards>(KEPT)
    supported.value = k?.supported ?? null
    list.value = k?.list ?? []
    themes.value = k?.themes ?? []
    stored.value = k?.byId[id] ?? null
    listKept = true
  }

  async function refreshList() {
    try {
      list.value = await send<DashboardSummary[]>({ type: 'runewatt/dashboards/list' })
      supported.value = true
      listKept = false
      remember()
    } catch (e) {
      if (unsupported(e)) {
        supported.value = false
        list.value = [{ dashboard_id: 'home', title: tr('nav.home'), icon: 'home', generated: true, theme: null, cards: 0 }]
        listKept = false
        remember()
      } else toasts.push(msgOf(e), 'error')
    }
  }

  async function refreshThemes() {
    if (supported.value === false) return
    try {
      themes.value = await send<ThemeEntry[]>({ type: 'runewatt/dashboards/themes/list' })
      remember()
      templates.value = await send<TemplateEntry[]>({ type: 'runewatt/dashboards/templates/list' })
    } catch (e) {
      if (!unsupported(e)) toasts.push(msgOf(e), 'error')
    }
  }

  async function open(id: string) {
    const sequence = ++openSequence
    if (opened.has(id)) stored.value = opened.get(id)!
    if (editing.value && draft.value?.id !== id) cancelEdit()
    if (hass.offline) return openKept(id)
    loading.value = true
    try {
      if (supported.value === null || listKept) await refreshList()
      if (supported.value === false) {
        if (sequence !== openSequence) return
        stored.value = { ...generatedHome.value }
        return
      }
      const next = await send<Dashboard>({ type: 'runewatt/dashboards/get', dashboard_id: id })
      if (next.theme && !next.theme.startsWith('app:') && !themeFor(next)) await refreshThemes()
      // The theme's background and the image cards' artwork, fetched before the dashboard shows.
      const refs = JSON.stringify([themeFor(next), next.theme_overrides, next.sections]).match(/asset:[0-9a-f]{64}/g) ?? []
      for (const ref of new Set(refs)) resolveAsset(ref)
      await Promise.all(refs.map((ref) => pendingAssets.get(ref.slice(6))))
      if (sequence !== openSequence) return
      opened.set(id, next)
      if (opened.size > MAX_KEPT) opened.delete(opened.keys().next().value!)
      stored.value = next
      remember(next)
      if (!themes.value.length) void refreshThemes()
    } catch (e) {
      if (sequence !== openSequence) return
      if (e instanceof HassCommandError && e.code === 'not_found') stored.value = null
      else toasts.push(msgOf(e), 'error')
      throw e
    } finally {
      if (sequence === openSequence) loading.value = false
    }
  }

  // ------------------------------------------------------------ themes and assets

  function themeFor(d: { theme?: string | null } | null): DashboardTheme | null {
    if (!d?.theme) return null
    if (d.theme.startsWith('app:')) {
      const app = useThemeStore().sharedTheme(d.theme.slice(4))
      return app ? fromAppTheme(app) : null
    }
    const entry = themes.value.find((t) => officialThemeRef(t.ref) === officialThemeRef(d.theme!))
    // A light pack theme may name its twin for dark mode (`dark`): shown while the app is dark.
    const twin = entry?.theme.dark && useThemeStore().scheme === 'dark' ? themes.value.find((t) => t.source === 'pack' && t.pack_id === entry.pack_id && t.theme.id === entry.theme.dark && t.theme.scheme === 'dark') : undefined
    return (twin ?? entry)?.theme ?? null
  }

  /** `asset:<id>` → a blob URL Runewatt created from bytes the server re-encoded (or null while loading). */
  function resolveAsset(ref: string): string | null {
    const id = ref.startsWith('asset:') ? ref.slice(6) : ''
    if (!/^[0-9a-f]{64}$/.test(id)) return null
    const have = assets.get(id)
    if (have) return have
    // Offline: pictures come back with the connection (the conn watcher doesn't reset it then).
    if (!hass.conn || hass.offline) return null
    if (!pendingAssets.has(id)) {
      const epoch = assetEpoch
      const pending = send<AssetPayload>({ type: 'runewatt/dashboards/asset', asset_id: id })
        .then(async (p) => {
          // Only the two types the server encodes; never trust a type from elsewhere.
          const type = p.content_type === 'image/png' ? 'image/png' : 'image/jpeg'
          const bin = atob(p.data)
          const bytes = new Uint8Array(bin.length)
          for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i)
          const url = URL.createObjectURL(new Blob([bytes], { type }))
          if (typeof Image !== 'undefined') { const image = new Image(); image.src = url; if (typeof image.decode === 'function') await image.decode().catch(() => {}) }
          if (epoch !== assetEpoch) { URL.revokeObjectURL(url); return }
          assets.set(id, url)
        })
        .catch(() => {})
        .finally(() => { if (epoch === assetEpoch) pendingAssets.delete(id) })
      pendingAssets.set(id, pending)
    }
    return null
  }

  /** Images from installed theme packs that an image card can show. */
  async function listArtwork(): Promise<ArtworkEntry[]> {
    try {
      return await send<ArtworkEntry[]>({ type: 'runewatt/dashboards/assets/list' })
    } catch (e) {
      if (!unsupported(e)) toasts.push(msgOf(e), 'error')
      return []
    }
  }

  /** Why a picture couldn't be added, as a toast says it. */
  function pictureError(e: unknown): string {
    if (e instanceof PictureError) return e.reason === 'type' ? tr('pp.not_picture') : tr('pp.unreadable')
    if (unsupported(e)) return tr('pp.unsupported')
    return msgOf(e)
  }

  /** Add a picture to the picture library (the server re-encodes it). Problems are toasts; null then. */
  async function uploadPicture(file: Blob, name: string): Promise<UserPicture | null> {
    try {
      const data = await encodePicture(file)
      return await send<UserPicture>({ type: 'runewatt/dashboards/pictures/upload', data, ...(name ? { name } : {}) })
    } catch (e) {
      toasts.push(pictureError(e), 'error')
      return null
    }
  }

  async function renamePicture(assetId: string, name: string): Promise<UserPicture | null> {
    try {
      return await send<UserPicture>({ type: 'runewatt/dashboards/pictures/rename', asset_id: assetId, name })
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return null
    }
  }

  /** Remove a picture; one still shown somewhere stays unless `force` (the answer says where). */
  async function deletePicture(assetId: string, force: boolean): Promise<PictureDeleteResult | null> {
    try {
      const r = await send<PictureDeleteResult>({ type: 'runewatt/dashboards/pictures/delete', asset_id: assetId, force })
      if (r.deleted) {
        const url = assets.get(assetId)
        assets.delete(assetId)
        if (url) URL.revokeObjectURL(url)
      }
      return r
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return null
    }
  }

  async function saveTheme(t: DashboardTheme): Promise<DashboardTheme | null> {
    const r = validateDashboardTheme(t, null)
    if (!r.ok) {
      toasts.push(r.errors[0] ?? tr('ds.theme_invalid'), 'error')
      return null
    }
    try {
      const saved = await send<DashboardTheme>({ type: 'runewatt/dashboards/themes/save', theme: r.value })
      await refreshThemes()
      toasts.push(tr('ds.saved_theme', { name: saved.name }), 'success')
      return saved
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return null
    }
  }

  async function deleteTheme(id: string) {
    try {
      await send({ type: 'runewatt/dashboards/themes/delete', theme_id: id })
      await refreshThemes()
      return true
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return false
    }
  }

  // ------------------------------------------------------------ editing

  function beginEdit() {
    const d = current.value
    if (!d) return
    const copy = clone(d)
    delete copy.generated
    draft.value = copy
    undoStack.value = []
    redoStack.value = []
    dirty.value = false
    editing.value = true
  }

  function cancelEdit() {
    editing.value = false
    draft.value = null
    dirty.value = false
  }

  /** Apply a change to the draft, recording an undo step. */
  function mutate(fn: (d: Dashboard) => void) {
    if (!draft.value) return
    undoStack.value.push(JSON.stringify(draft.value))
    if (undoStack.value.length > MAX_UNDO) undoStack.value.shift()
    redoStack.value = []
    const next = clone(draft.value)
    fn(next)
    draft.value = next
    dirty.value = true
  }

  function undo() {
    const prev = undoStack.value.pop()
    if (!prev || !draft.value) return
    redoStack.value.push(JSON.stringify(draft.value))
    draft.value = JSON.parse(prev) as Dashboard
    dirty.value = true
  }
  function redo() {
    const next = redoStack.value.pop()
    if (!next || !draft.value) return
    undoStack.value.push(JSON.stringify(draft.value))
    draft.value = JSON.parse(next) as Dashboard
    dirty.value = true
  }

  const allCardIds = (d: Dashboard) => d.sections.flatMap((s) => s.cards.map((c) => c.id))

  function addSection(name?: string) {
    // The id comes from the English name, so it reads the same in every language.
    const title = name ?? tr('ds.new_section')
    mutate((d) => {
      d.sections.push({ id: newId(slugify(name ?? 'New section'), d.sections.map((s) => s.id)), title, columns: 6, cards: [] })
    })
  }
  function updateSection(id: string, patch: Partial<Section>) {
    mutate((d) => {
      const s = d.sections.find((x) => x.id === id)
      if (s) Object.assign(s, patch)
    })
  }
  function moveSection(id: string, delta: number) {
    mutate((d) => {
      const i = d.sections.findIndex((s) => s.id === id)
      const j = i + delta
      if (i < 0 || j < 0 || j >= d.sections.length) return
      const [s] = d.sections.splice(i, 1)
      d.sections.splice(j, 0, s!)
    })
  }
  function removeSection(id: string) {
    mutate((d) => {
      d.sections = d.sections.filter((s) => s.id !== id)
    })
  }
  function upsertCard(sectionId: string, card: Card) {
    mutate((d) => {
      const s = d.sections.find((x) => x.id === sectionId)
      if (!s) return
      const i = s.cards.findIndex((c) => c.id === card.id)
      if (i >= 0) s.cards[i] = card
      else s.cards.push({ ...card, id: card.id || newId('card', allCardIds(d)) })
    })
  }
  function removeCard(sectionId: string, cardId: string) {
    mutate((d) => {
      const s = d.sections.find((x) => x.id === sectionId)
      if (s) s.cards = s.cards.filter((c) => c.id !== cardId)
    })
  }
  /** Move a card within or across sections (to index `to`, or the end). */
  function moveCard(fromSection: string, cardId: string, toSection: string, to?: number) {
    mutate((d) => {
      const a = d.sections.find((s) => s.id === fromSection)
      const b = d.sections.find((s) => s.id === toSection)
      if (!a || !b) return
      const i = a.cards.findIndex((c) => c.id === cardId)
      if (i < 0) return
      const [c] = a.cards.splice(i, 1)
      const at = to === undefined ? b.cards.length : Math.max(0, Math.min(b.cards.length, a === b && to > i ? to - 1 : to))
      b.cards.splice(at, 0, c!)
    })
  }
  /**
   * Move a card one place (`step` ±1), or to the start or end of its section (±Infinity),
   * from the keyboard. One place past either end of a section moves it into the next
   * section along. Returns where it ended up, or null if it didn't move.
   */
  function stepCard(sectionId: string, cardId: string, step: number): { section: Section; index: number } | null {
    const d = draft.value
    const si = d?.sections.findIndex((s) => s.id === sectionId) ?? -1
    const i = si < 0 ? -1 : d!.sections[si]!.cards.findIndex((c) => c.id === cardId)
    if (!d || i < 0) return null
    const n = d.sections[si]!.cards.length
    let to = si
    let at = step === -Infinity ? 0 : step === Infinity ? n - 1 : i + step
    if (at < 0 && si > 0) [to, at] = [si - 1, d.sections[si - 1]!.cards.length]
    else if (at >= n && si < d.sections.length - 1) [to, at] = [si + 1, 0]
    at = Math.max(0, Math.min(at, to === si ? n - 1 : d.sections[to]!.cards.length))
    if (to === si && at === i) return null
    mutate((x) => {
      const [c] = x.sections[si]!.cards.splice(i, 1)
      x.sections[to]!.cards.splice(at, 0, c!)
    })
    return { section: draft.value!.sections[to]!, index: at }
  }
  function resizeCard(sectionId: string, cardId: string, dw: number, dh: number) {
    mutate((d) => {
      const c = d.sections.find((s) => s.id === sectionId)?.cards.find((x) => x.id === cardId)
      if (!c) return
      c.w = Math.max(1, Math.min(12, (c.w ?? 1) + dw))
      c.h = Math.max(1, Math.min(6, (c.h ?? 1) + dh))
    })
  }
  function setTheme(ref: string | null) {
    mutate((d) => {
      if (ref) d.theme = ref
      else delete d.theme
    })
  }

  async function saveDraft(): Promise<boolean> {
    // A save on its way already (a second press, or Ctrl+S meanwhile) is the one that counts.
    if (!draft.value || saving.value) return false
    const r = validateDashboard(draft.value)
    if (!r.ok) {
      toasts.push(r.errors[0] ?? tr('ds.dash_invalid'), 'error')
      return false
    }
    saving.value = true
    try {
      const saved = await send<Dashboard>({ type: 'runewatt/dashboards/save', dashboard: draft.value })
      stored.value = saved
      opened.set(saved.id, saved)
      cancelEdit()
      await refreshList()
      toasts.push(tr('ok.saved_named', { name: saved.title }), 'success')
      return true
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return false
    } finally {
      saving.value = false
    }
  }

  // ------------------------------------------------------------ dashboard CRUD

  async function create(title: string): Promise<Dashboard | null> {
    const taken = new Set(list.value.map((d) => d.dashboard_id))
    let id = slugify(title)
    for (let n = 2; taken.has(id) || id === 'home'; n++) id = `${slugify(title)}-${n}`
    const d: Dashboard = { format: 1, id, title, icon: 'dashboard', sections: [{ id: 'main', title: '', columns: 6, cards: [] }] }
    return saveNew(d)
  }

  async function saveNew(d: Dashboard): Promise<Dashboard | null> {
    try {
      const saved = await send<Dashboard>({ type: 'runewatt/dashboards/save', dashboard: d })
      await refreshList()
      return saved
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return null
    }
  }

  async function duplicate(id: string, title?: string) {
    try {
      const d = await send<Dashboard>({ type: 'runewatt/dashboards/duplicate', dashboard_id: id, ...(title ? { title } : {}) })
      await refreshList()
      return d
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return null
    }
  }

  async function remove(id: string) {
    try {
      await send({ type: 'runewatt/dashboards/delete', dashboard_id: id })
      opened.delete(id)
      await refreshList()
      return true
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return false
    }
  }

  async function adopt(t: TemplateEntry, title?: string) {
    try {
      const d = await send<Dashboard>({ type: 'runewatt/dashboards/templates/adopt', pack_id: t.pack_id, template_id: t.template_id, ...(title ? { title } : {}) })
      await refreshList()
      return d
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return null
    }
  }

  async function exportDoc(id: string): Promise<DashboardExport | null> {
    try {
      return await send<DashboardExport>({ type: 'runewatt/dashboards/export', dashboard_id: id })
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return null
    }
  }

  async function importDoc(text: string): Promise<Dashboard | null> {
    let doc: unknown
    try {
      doc = JSON.parse(text)
    } catch {
      toasts.push(tr('te.bad_json'), 'error')
      return null
    }
    try {
      const d = await send<Dashboard>({ type: 'runewatt/dashboards/import', document: doc })
      await refreshList()
      await refreshThemes()
      toasts.push(tr('ok.imported', { name: d.title }), 'success')
      return d
    } catch (e) {
      toasts.push(msgOf(e), 'error')
      return null
    }
  }

  // Reset when the connection changes (demo ↔ live). Not when an offline session comes back: the
  // dashboard it showed stays on screen until the live one replaces it.
  watch(
    () => hass.conn,
    () => {
      if (hass.offline) return
      supported.value = null
      stored.value = null
      list.value = []
      themes.value = []
      opened.clear()
      ++openSequence
      templates.value = []
      cancelEdit()
      for (const url of assets.values()) URL.revokeObjectURL(url)
      assets.clear()
      ++assetEpoch
      pendingAssets.clear()
    },
  )

  return {
    supported, list, stored, current, themes, templates, loading, editing, draft, dirty, saving, generatedHome,
    canUndo: computed(() => undoStack.value.length > 0),
    canRedo: computed(() => redoStack.value.length > 0),
    refreshList, refreshThemes, open, themeFor, resolveAsset, listArtwork, uploadPicture, renamePicture, deletePicture, saveTheme, deleteTheme,
    beginEdit, cancelEdit, mutate, undo, redo, addSection, updateSection, moveSection, removeSection,
    upsertCard, removeCard, moveCard, stepCard, resizeCard, setTheme, saveDraft,
    create, saveNew, duplicate, remove, adopt, exportDoc, importDoc,
  }
})
