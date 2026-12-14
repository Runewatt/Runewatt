<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { useBusy, vBusy } from '@/composables/busy'
import { relative } from '@/utils/time'
import { domainOf, entityName } from '@/utils/entity'
import { t } from '@/i18n'
import { sourceName, usePictureSources } from '@/dashboards/pictureSources'

// Settings › E-ink frames (docs/eink.md): pair TRMNL frames by the code they show, add
// OpenEPaperLink tags from their access point, add frames that fetch a picture from a link, and
// keep the photos they show.
const hass = useHass()
const toasts = useToasts()
const pictureSources = usePictureSources()
/** The sources a frame can show besides its own photos (which the built-in `eink` source is). */
const otherSources = computed(() => pictureSources.sources.filter((s) => s.id !== 'eink'))
const live = computed(() => hass.mode === 'live' && !!hass.conn)

interface Frame {
  id: string
  kind: 'trmnl' | 'link' | 'oepl'
  name: string
  added: boolean
  mac: string | null
  ap?: string | null
  code: string
  model: string | null
  firmware: string | null
  width: number
  height: number
  palette: string
  fit: string
  refresh_minutes: number
  shuffle: boolean
  show: 'photos' | 'dashboard'
  /** A picture source to show instead of the photos on this page (null = these photos). */
  source?: string | null
  entities: string[]
  seen: string | null
  battery: number | null
  rssi: number | null
  link: string
  showing: string | null
}
interface Tag {
  mac: string
  alias: string
  hw_type: number
  model: string | null
  width: number | null
  height: number | null
  colors: string[]
  battery: number | null
  rssi: number | null
  last_seen: string | null
  added: boolean
}
interface Photo {
  id: string
  name: string
  width: number
  height: number
  added: string
}

const frames = ref<Frame[]>([])
const photos = ref<Photo[]>([])
const loaded = ref(false)
const loadError = ref('')
const base = ref(location.origin)

const PALETTES = ['mono', 'gray4', 'gray16', 'spectra6', 'color'] as const
const REFRESH = [5, 15, 30, 60, 180, 360, 720, 1440]
const PAGE = 48
const MAX_BOARD = 24

const waiting = computed(() => frames.value.filter((f) => !f.added))
const added = computed(() => frames.value.filter((f) => f.added).sort((a, b) => a.name.localeCompare(b.name)))
const serverUrl = computed(() => base.value.replace(/\/$/, ''))

function why(e: unknown) {
  return e instanceof Error ? e.message : String(e)
}

async function load() {
  if (!live.value) return
  try {
    const r = await hass.conn!.sendMessagePromise<{ frames: Frame[]; photos: Photo[] }>({ type: 'runewatt/eink/list' })
    frames.value = r.frames
    photos.value = r.photos
    loadError.value = ''
    void loadThumbs()
  } catch (e) {
    loadError.value = why(e)
  } finally {
    loaded.value = true
  }
}

let poll: ReturnType<typeof setInterval> | undefined
onMounted(async () => {
  base.value = (await hass.freshHttpSession())?.baseUrl ?? location.origin
  await load()
  if (live.value) void pictureSources.refresh()
  // Waiting frames ask every minute; keep the list current while the page is open.
  poll = setInterval(() => void load(), 20_000)
})
onBeforeUnmount(() => {
  clearInterval(poll)
  for (const url of Object.values(thumbs.value)) URL.revokeObjectURL(url)
})

async function call<T = unknown>(msg: { type: string } & Record<string, unknown>): Promise<T | null> {
  try {
    return await hass.conn!.sendMessagePromise<T>(msg)
  } catch (e) {
    toasts.push(why(e), 'error')
    return null
  }
}

// Which add/remove/next buttons are waiting on the server, by a per-row key.
const work = useBusy()

// ---- adding ----
const names = ref<Record<string, string>>({})
const code = ref('')
function addWaiting(c: string, name: string | undefined, key: string) {
  return work.run(key, async () => {
    const r = await call<Frame>({ type: 'runewatt/eink/add', code: c, ...(name?.trim() ? { name: name.trim() } : {}) })
    if (r) {
      toasts.push(t('ek.added', { name: r.name }), 'success')
      code.value = ''
      await load()
    }
  })
}
const link = ref({ name: '', width: 800, height: 480, palette: 'mono' })
const addingLink = ref(false)
function addLink() {
  return work.run('link', async () => {
    const r = await call<Frame>({ type: 'runewatt/eink/add', ...link.value })
    if (r) {
      addingLink.value = false
      link.value = { name: '', width: 800, height: 480, palette: 'mono' }
      await load()
    }
  })
}

// OpenEPaperLink tags: ask the access point what it knows, then add tags from the list.
const addingTags = ref(false)
const ap = ref('')
const tags = ref<Tag[] | null>(null)
const finding = ref(false)
function openTags() {
  addingTags.value = !addingTags.value
  if (addingTags.value && !ap.value) ap.value = frames.value.find((f) => f.kind === 'oepl' && f.ap)?.ap?.replace(/^http:\/\//, '') ?? ''
}
async function findTags() {
  if (finding.value || !ap.value.trim()) return
  finding.value = true
  try {
    const r = await call<{ ap: string; tags: Tag[] }>({ type: 'runewatt/eink/oepl_tags', ap: ap.value.trim() })
    tags.value = r ? r.tags : null
  } finally {
    finding.value = false
  }
}
function tagName(tag: Tag) {
  return tag.alias || tag.mac
}
function tagAbout(tag: Tag) {
  const parts = [tag.model ?? `#${tag.hw_type}`]
  parts.push(tag.width && tag.height ? `${tag.width} × ${tag.height}` : t('ek.size_unknown'))
  if (tag.colors.length) parts.push(tag.colors.join(', '))
  if (tag.battery != null) parts.push(t('ek.battery', { pct: tag.battery }))
  parts.push(tag.last_seen ? t('ek.seen', { when: relative(tag.last_seen, '') }) : t('ek.never_seen'))
  return parts.join(' · ')
}
function addTag(tag: Tag) {
  return work.run(`tag:${tag.mac}`, async () => {
    const r = await call<Frame>({
      type: 'runewatt/eink/add',
      ap: ap.value.trim(),
      mac: tag.mac,
      name: tag.alias || (tag.model ? `${tag.model} ${tag.mac.slice(-4)}` : tag.mac),
      width: tag.width,
      height: tag.height,
      ...(tag.model ? { model: tag.model } : {}),
    })
    if (r) {
      toasts.push(t('ek.added', { name: r.name }), 'success')
      tag.added = true
      await load()
    }
  })
}

// ---- changing ----
// Frames with a field change on its way to the server, counted so quick edits each show.
const changing = reactive(new Map<string, number>())
async function change(f: Frame, field: string, value: unknown) {
  changing.set(f.id, (changing.get(f.id) ?? 0) + 1)
  try {
    const r = await call<Frame>({ type: 'runewatt/eink/update', id: f.id, [field]: value })
    if (r) await load()
  } finally {
    const n = (changing.get(f.id) ?? 1) - 1
    if (n > 0) changing.set(f.id, n)
    else changing.delete(f.id)
  }
}
function rename(f: Frame, e: Event) {
  const name = (e.target as HTMLInputElement).value.trim()
  if (name && name !== f.name) void change(f, 'name', name)
}
function next(f: Frame) {
  return work.run(`next:${f.id}`, async () => {
    if (await call({ type: 'runewatt/eink/next', id: f.id }) !== null) toasts.push(t('ek.next_done', { name: f.name }), 'success')
  })
}
async function remove(f: Frame) {
  if (work.is(`remove:${f.id}`) || !confirm(t('ek.confirm_remove', { name: f.name }))) return
  await work.run(`remove:${f.id}`, async () => {
    if (await call({ type: 'runewatt/eink/remove', id: f.id }) !== null) await load()
  })
}
async function copy(text: string) {
  try {
    await navigator.clipboard.writeText(text)
    toasts.push(t('ek.copied'), 'success')
  } catch {
    toasts.push(text, 'info')
  }
}

// ---- dashboards ----
const query = ref<Record<string, string>>({})
function matches(f: Frame) {
  const q = (query.value[f.id] ?? '').trim().toLowerCase()
  if (!q) return []
  return hass.entityList
    .filter((e) => !f.entities.includes(e.entity_id) && `${entityName(e)} ${e.entity_id}`.toLowerCase().includes(q))
    .slice(0, 8)
}
function label(id: string) {
  const e = hass.entities[id]
  return e ? entityName(e) : id
}
async function addEntity(f: Frame, id: string) {
  query.value[f.id] = ''
  await change(f, 'entities', [...f.entities, id])
}
async function addFirst(f: Frame) {
  const first = matches(f)[0]
  if (first) await addEntity(f, first.entity_id)
}
async function dropEntity(f: Frame, id: string) {
  await change(f, 'entities', f.entities.filter((x) => x !== id))
}
async function moveEntity(f: Frame, i: number, by: number) {
  const list = [...f.entities]
  const j = i + by
  if (j < 0 || j >= list.length) return
  list.splice(j, 0, ...list.splice(i, 1))
  await change(f, 'entities', list)
}

function paletteName(p: string) {
  return t(`ek.palette.${p}` as Parameters<typeof t>[0])
}
function refreshName(m: number) {
  return m < 60 ? t('ek.minutes', { count: m }) : t('ek.hours', { count: m / 60 })
}
function about(f: Frame) {
  const kind =
    f.kind === 'trmnl' ? (f.model ? `TRMNL ${f.model.toUpperCase()}` : 'TRMNL') : f.kind === 'oepl' ? `OpenEPaperLink${f.model ? ` ${f.model}` : ''}` : t('ek.by_link')
  const parts = [kind, `${f.width} × ${f.height}`]
  if (f.battery != null) parts.push(t('ek.battery', { pct: f.battery }))
  if (f.kind !== 'link') parts.push(f.seen ? t('ek.seen', { when: relative(f.seen, '') }) : t('ek.never_seen'))
  return parts.join(' · ')
}

// ---- photos ----
const thumbs = ref<Record<string, string>>({})
const shownCount = ref(PAGE)
const uploading = ref(0)
const fileInput = ref<HTMLInputElement | null>(null)
const visible = computed(() => [...photos.value].reverse().slice(0, shownCount.value))

async function loadThumbs() {
  const s = await hass.freshHttpSession()
  if (!s) return
  for (const p of visible.value) {
    if (thumbs.value[p.id]) continue
    try {
      const res = await fetch(`${s.baseUrl}/api/runewatt/eink/photos/${encodeURIComponent(p.id)}`, { headers: { Authorization: `Bearer ${s.token}` } })
      if (res.ok) thumbs.value = { ...thumbs.value, [p.id]: URL.createObjectURL(await res.blob()) }
    } catch {
      // Shown without a picture.
    }
  }
}
function showMore() {
  shownCount.value += PAGE
  void loadThumbs()
}

async function upload(e: Event) {
  const input = e.target as HTMLInputElement
  const files = [...(input.files ?? [])]
  input.value = ''
  if (uploading.value || !files.length) return
  uploading.value = files.length
  const s = await hass.freshHttpSession()
  if (!s) {
    uploading.value = 0
    return
  }
  let failed = 0
  for (const file of files) {
    try {
      const res = await fetch(`${s.baseUrl}/api/runewatt/eink/photos?name=${encodeURIComponent(file.name.replace(/\.[^.]+$/, ''))}`, {
        method: 'POST',
        headers: { Authorization: `Bearer ${s.token}`, 'Content-Type': 'application/octet-stream' },
        body: file,
      })
      if (!res.ok) {
        const r = (await res.json().catch(() => ({}))) as { message?: string }
        throw new Error(r.message ?? `${res.status}`)
      }
    } catch (err) {
      failed++
      toasts.push(t('ek.upload_failed', { name: file.name, why: why(err) }), 'error')
    } finally {
      uploading.value--
    }
  }
  if (files.length > failed) toasts.push(t('ek.uploaded', { count: files.length - failed }), 'success')
  await load()
}
async function removePhoto(p: Photo) {
  if (work.is(`photo:${p.id}`) || !confirm(t('ek.confirm_remove_photo', { name: p.name }))) return
  await work.run(`photo:${p.id}`, async () => {
    if (await call({ type: 'runewatt/eink/remove_photo', id: p.id }) !== null) {
      const url = thumbs.value[p.id]
      if (url) URL.revokeObjectURL(url)
      await load()
    }
  })
}
</script>

<template>
  <div class="eink">
    <section v-if="!live" class="card">
      <p class="hint" data-testid="eink-demo">{{ t('ek.demo') }}</p>
    </section>

    <template v-else>
      <section class="card" :aria-label="t('ek.connect')">
        <div class="head">
          <h2>{{ t('ek.connect') }}</h2>
        </div>
        <p class="hint">{{ t('ek.connect_how') }}</p>
        <div class="server">
          <code data-testid="eink-server-url">{{ serverUrl }}</code>
          <button type="button" class="btn btn-small" @click="copy(serverUrl)"><Icon name="copy" :size="15" />{{ t('ek.copy') }}</button>
        </div>
        <form class="row" @submit.prevent="addWaiting(code, undefined, 'code')">
          <label class="field">
            <span>{{ t('ek.code') }}</span>
            <input v-model="code" class="input mono code-in" maxlength="6" autocapitalize="characters" spellcheck="false" placeholder="ABC234" data-testid="eink-code" />
          </label>
          <button v-busy="work.is('code')" type="submit" class="btn btn-primary" :disabled="code.trim().length !== 6 && !work.is('code')">{{ t('ek.add') }}</button>
        </form>

        <div v-if="waiting.length" class="waiting" data-testid="eink-waiting">
          <h3>{{ t('ek.waiting') }}</h3>
          <ul class="list">
            <li v-for="f in waiting" :key="f.id">
              <span class="badge mono">{{ f.code }}</span>
              <span class="meta">{{ about(f) }}<template v-if="f.mac"> · {{ f.mac }}</template></span>
              <input v-model="names[f.id]" class="input name-in" :placeholder="t('ek.name_it')" :aria-label="t('ek.name_for', { code: f.code })" />
              <button v-busy="work.is(`wait:${f.id}`)" type="button" class="btn btn-small btn-primary" @click="addWaiting(f.code, names[f.id], `wait:${f.id}`)">{{ t('ek.add') }}</button>
            </li>
          </ul>
        </div>
      </section>

      <p v-if="loadError" class="err" role="alert">{{ loadError }}</p>

      <section class="card" :aria-label="t('ek.frames')">
        <div class="head">
          <h2>{{ t('ek.frames') }}</h2>
          <div class="head-actions">
            <button type="button" class="btn btn-small" data-testid="eink-add-tags" :aria-expanded="addingTags" @click="openTags"><Icon name="monitor" :size="15" />{{ t('ek.add_tags') }}<NewPip id="eink-oepl" /></button>
            <button type="button" class="btn btn-small" data-testid="eink-add-link" :aria-expanded="addingLink" @click="addingLink = !addingLink"><Icon name="link" :size="15" />{{ t('ek.add_link') }}</button>
          </div>
        </div>
        <div v-if="addingTags" class="tags" data-testid="eink-tags">
          <p class="hint">{{ t('ek.tags_how') }}</p>
          <form class="row" @submit.prevent="findTags">
            <label class="field grow">
              <span>{{ t('ek.ap') }}</span>
              <input v-model="ap" class="input mono" placeholder="192.168.1.40" spellcheck="false" autocapitalize="off" data-testid="eink-ap" />
            </label>
            <button v-busy="finding" type="submit" class="btn btn-primary" :disabled="!ap.trim() && !finding">{{ t('ek.find_tags') }}</button>
          </form>
          <p v-if="tags && !tags.length" class="hint">{{ t('ek.no_tags') }}</p>
          <ul v-if="tags?.length" class="list">
            <li v-for="tag in tags" :key="tag.mac" :data-tag="tag.mac">
              <span class="tag-name">{{ tagName(tag) }}</span>
              <span class="meta">{{ tagAbout(tag) }}</span>
              <span v-if="tag.added" class="badge done">{{ t('ek.tag_added') }}</span>
              <button v-else v-busy="work.is(`tag:${tag.mac}`)" type="button" class="btn btn-small btn-primary" :disabled="!tag.width || !tag.height" @click="addTag(tag)">{{ t('ek.add') }}</button>
            </li>
          </ul>
        </div>
        <form v-if="addingLink" class="row link-form" @submit.prevent="addLink">
          <label class="field grow">
            <span>{{ t('nd.name') }}</span>
            <input v-model="link.name" class="input" maxlength="80" required />
          </label>
          <label class="field">
            <span>{{ t('ek.width') }}</span>
            <input v-model.number="link.width" class="input num" type="number" min="16" max="2560" required />
          </label>
          <label class="field">
            <span>{{ t('ek.height') }}</span>
            <input v-model.number="link.height" class="input num" type="number" min="16" max="2560" required />
          </label>
          <label class="field">
            <span>{{ t('ek.colors') }}</span>
            <select v-model="link.palette" class="input">
              <option v-for="p in PALETTES" :key="p" :value="p">{{ paletteName(p) }}</option>
            </select>
          </label>
          <button v-busy="work.is('link')" type="submit" class="btn btn-primary">{{ t('ek.add') }}</button>
        </form>
        <p v-if="loaded && !added.length" class="hint">{{ t('ek.none') }}</p>
        <article v-for="f in added" :key="f.id" class="frame" :data-frame="f.id" :aria-busy="changing.has(f.id) || undefined">
          <div class="screen" :style="{ aspectRatio: `${f.width} / ${f.height}` }">
            <img v-if="f.showing" :src="`${serverUrl}${f.showing}`" :alt="t('ek.showing', { name: f.name })" />
            <span v-else class="hint">{{ t('ek.not_yet') }}</span>
          </div>
          <div class="details">
            <input class="input title-in" :value="f.name" maxlength="80" :aria-label="t('nd.name')" @change="rename(f, $event)" />
            <p class="meta">{{ about(f) }} <span class="busy-spinner" :class="{ on: changing.has(f.id) }" aria-hidden="true" /></p>
            <div class="row">
              <label class="field">
                <span>{{ t('ek.show') }}<NewPip id="eink-dashboards" /></span>
                <select class="input" :value="f.show" data-testid="eink-show" @change="change(f, 'show', ($event.target as HTMLSelectElement).value)">
                  <option value="photos">{{ t('ek.show.photos') }}</option>
                  <option value="dashboard">{{ t('ek.show.dashboard') }}</option>
                </select>
              </label>
              <label v-if="f.show !== 'dashboard' && (otherSources.length || f.source)" class="field">
                <span>{{ t('ek.source') }}<NewPip id="slideshow" /></span>
                <select class="input" :value="f.source ?? ''" data-testid="eink-source" @change="change(f, 'source', ($event.target as HTMLSelectElement).value)">
                  <option value="">{{ t('ek.source_own') }}</option>
                  <option v-for="s in otherSources" :key="s.id" :value="s.id">{{ sourceName(s) }}</option>
                  <option v-if="f.source && !otherSources.some((s) => s.id === f.source)" :value="f.source">{{ f.source }}</option>
                </select>
              </label>
              <label v-if="f.kind !== 'oepl'" class="field">
                <span>{{ t('ek.colors') }}</span>
                <select class="input" :value="f.palette" data-testid="eink-palette" @change="change(f, 'palette', ($event.target as HTMLSelectElement).value)">
                  <option v-for="p in PALETTES" :key="p" :value="p">{{ paletteName(p) }}</option>
                </select>
              </label>
              <label v-if="f.show !== 'dashboard'" class="field">
                <span>{{ t('ek.fit') }}</span>
                <select class="input" :value="f.fit" @change="change(f, 'fit', ($event.target as HTMLSelectElement).value)">
                  <option value="cover">{{ t('ek.fit.cover') }}</option>
                  <option value="contain">{{ t('ek.fit.contain') }}</option>
                </select>
              </label>
              <label class="field">
                <span>{{ f.show === 'dashboard' ? t('ek.redraw_every') : t('ek.every') }}</span>
                <select class="input" :value="f.refresh_minutes" @change="change(f, 'refresh_minutes', Number(($event.target as HTMLSelectElement).value))">
                  <option v-for="m in REFRESH" :key="m" :value="m">{{ refreshName(m) }}</option>
                  <option v-if="!REFRESH.includes(f.refresh_minutes)" :value="f.refresh_minutes">{{ refreshName(f.refresh_minutes) }}</option>
                </select>
              </label>
              <label v-if="f.show !== 'dashboard'" class="field">
                <span>{{ t('ek.order') }}</span>
                <select class="input" :value="f.shuffle ? 'shuffle' : 'in_order'" @change="change(f, 'shuffle', ($event.target as HTMLSelectElement).value === 'shuffle')">
                  <option value="in_order">{{ t('ek.in_order') }}</option>
                  <option value="shuffle">{{ t('ek.shuffle') }}</option>
                </select>
              </label>
            </div>
            <div v-if="f.show === 'dashboard'" class="board" :data-board="f.id">
              <p class="hint">{{ t('ek.board_how') }}</p>
              <ol v-if="f.entities.length" class="picked">
                <li v-for="(id, i) in f.entities" :key="id">
                  <span class="pn">{{ label(id) }}</span>
                  <span class="pid">{{ domainOf(id) === 'weather' && f.entities.findIndex((x) => domainOf(x) === 'weather') === i ? t('ek.board_big') : id }}</span>
                  <button type="button" class="icon-btn" :disabled="i === 0" :aria-label="t('ek.move_up', { name: label(id) })" @click="moveEntity(f, i, -1)"><Icon name="up" :size="16" /></button>
                  <button type="button" class="icon-btn" :disabled="i === f.entities.length - 1" :aria-label="t('ek.move_down', { name: label(id) })" @click="moveEntity(f, i, 1)"><Icon name="down" :size="16" /></button>
                  <button type="button" class="icon-btn" :aria-label="t('ek.remove_x', { name: label(id) })" @click="dropEntity(f, id)"><Icon name="close" :size="16" /></button>
                </li>
              </ol>
              <div v-if="f.entities.length < MAX_BOARD" class="find">
                <input v-model="query[f.id]" class="input" type="search" :placeholder="t('ek.board_add')" :aria-label="t('ek.board_add')" @keydown.enter.prevent="addFirst(f)" />
                <ul v-if="matches(f).length" class="found">
                  <li v-for="e in matches(f)" :key="e.entity_id">
                    <button type="button" @click="addEntity(f, e.entity_id)"><span class="pn">{{ entityName(e) }}</span><span class="pid">{{ e.entity_id }}</span></button>
                  </li>
                </ul>
              </div>
            </div>
            <div v-if="f.kind === 'link'" class="server">
              <code>{{ serverUrl }}{{ f.link }}</code>
              <button type="button" class="btn btn-small" @click="copy(`${serverUrl}${f.link}`)"><Icon name="copy" :size="15" />{{ t('ek.copy') }}</button>
            </div>
            <div class="foot">
              <button v-if="f.show !== 'dashboard'" v-busy="work.is(`next:${f.id}`)" type="button" class="btn btn-small" :disabled="!photos.length" @click="next(f)"><Icon name="next" :size="15" />{{ t('ek.next') }}</button>
              <span class="grow"></span>
              <button v-busy="work.is(`remove:${f.id}`)" type="button" class="icon-btn" :aria-label="t('ek.remove_x', { name: f.name })" @click="remove(f)"><Icon name="trash" :size="18" /></button>
            </div>
          </div>
        </article>
      </section>

      <section class="card" :aria-label="t('ek.photos')">
        <div class="head">
          <h2>{{ t('ek.photos') }} <span v-if="photos.length" class="count">{{ photos.length }}</span></h2>
          <input ref="fileInput" type="file" accept="image/jpeg,image/png,image/webp" multiple hidden @change="upload" />
          <button v-busy="uploading > 0" type="button" class="btn btn-primary" data-testid="eink-upload" @click="fileInput?.click()">
            <Icon name="upload" :size="18" />{{ t('ek.add_photos') }}
          </button>
        </div>
        <p class="hint">{{ t('ek.photos_how') }}</p>
        <p v-if="loaded && !photos.length" class="hint">{{ t('ek.no_photos') }}</p>
        <ul v-else class="photos">
          <li v-for="p in visible" :key="p.id">
            <img v-if="thumbs[p.id]" :src="thumbs[p.id]" :alt="p.name" loading="lazy" />
            <span v-else class="ph" aria-hidden="true"><Icon name="image" :size="24" /></span>
            <button v-busy="work.is(`photo:${p.id}`)" type="button" class="icon-btn rm" :aria-label="t('ek.remove_x', { name: p.name })" @click="removePhoto(p)"><Icon name="trash" :size="16" /></button>
          </li>
        </ul>
        <button v-if="photos.length > visible.length" type="button" class="btn btn-small more" @click="showMore">{{ t('ek.more', { count: photos.length - visible.length }) }}</button>
      </section>
    </template>
  </div>
</template>

<style scoped>
.eink {
  display: grid;
  gap: 20px;
}
.card {
  display: grid;
  gap: 12px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  font-size: var(--t-l);
}
.card h3 {
  font-size: var(--t-m, 15px);
}
.head,
.row,
.foot,
.server {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
}
.head h2 {
  flex: 1;
}
.head-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.tags {
  display: grid;
  gap: 10px;
  padding: 4px 0 8px;
}
.tag-name {
  font-weight: var(--weight-label);
}
.badge.done {
  letter-spacing: normal;
  font-weight: var(--weight-label);
}
.row {
  align-items: flex-end;
}
.board {
  display: grid;
  gap: 8px;
}
.picked,
.found {
  display: grid;
  gap: 2px;
  margin: 0;
  padding: 0;
  list-style: none;
}
.picked li {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 4px 4px 4px 10px;
  border-radius: var(--radius-s, 8px);
  background: var(--surface-2);
}
.pn {
  font-weight: var(--weight-label);
}
.pid {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--ink-muted);
  font-size: var(--t-s);
  text-overflow: ellipsis;
  white-space: nowrap;
}
.picked .pid {
  margin-left: 6px;
}
.find {
  display: grid;
  gap: 4px;
}
.found button {
  display: flex;
  align-items: baseline;
  gap: 8px;
  width: 100%;
  padding: 6px 10px;
  border: 0;
  border-radius: var(--radius-s, 8px);
  background: none;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.found button:hover,
.found button:focus-visible {
  background: var(--surface-2);
}
.grow {
  flex: 1;
  min-width: 160px;
}
.hint,
.meta {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.err {
  margin: 0;
  color: var(--danger);
  font-size: var(--t-s);
}
.mono,
.server code {
  font-family: var(--font-mono, ui-monospace, monospace);
}
.server code {
  padding: 6px 10px;
  border-radius: var(--radius-s, 8px);
  background: var(--surface-2);
  border: var(--outline);
  font-size: 13px;
  overflow-wrap: anywhere;
}
.code-in {
  width: 9ch;
  text-transform: uppercase;
  letter-spacing: 0.12em;
}
.num {
  width: 8ch;
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 8px 0;
  border-top: var(--outline);
}
.list .meta {
  flex: 1;
  min-width: 160px;
}
.badge {
  padding: 3px 8px;
  border-radius: var(--radius-s, 8px);
  background: color-mix(in oklab, var(--accent) 14%, var(--surface));
  color: var(--ink);
  font-weight: var(--weight-strong);
  letter-spacing: 0.12em;
}
.name-in {
  width: 14em;
}
.frame {
  display: grid;
  grid-template-columns: minmax(160px, 260px) 1fr;
  gap: 18px;
  padding-top: 14px;
  border-top: var(--outline);
}
@media (max-width: 640px) {
  .frame {
    grid-template-columns: 1fr;
  }
}
.screen {
  display: grid;
  place-items: center;
  max-height: 320px;
  border-radius: 6px;
  /* A frame's bezel around the panel. */
  border: 6px solid color-mix(in oklab, var(--ink) 82%, var(--surface));
  background: #f4f2ec;
  overflow: hidden;
}
.screen img {
  width: 100%;
  height: 100%;
  object-fit: contain;
  image-rendering: auto;
}
.details {
  display: grid;
  gap: 10px;
  align-content: start;
  min-width: 0;
}
.title-in {
  font-size: var(--t-m, 15px);
  font-weight: var(--weight-label);
  max-width: 24em;
}
.count {
  margin-left: 6px;
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-weight: 500;
}
.photos {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(112px, 1fr));
  gap: 10px;
}
.photos li {
  position: relative;
  aspect-ratio: 4 / 3;
  border-radius: var(--radius-s, 8px);
  overflow: hidden;
  background: var(--surface-2);
  border: var(--outline);
}
.photos img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.ph {
  display: grid;
  place-items: center;
  height: 100%;
  color: var(--ink-muted);
}
.rm {
  position: absolute;
  top: 4px;
  right: 4px;
  background: color-mix(in oklab, var(--surface) 86%, transparent);
  opacity: 0;
  transition: opacity 0.15s;
}
.photos li:hover .rm,
.photos li:focus-within .rm {
  opacity: 1;
}
@media (hover: none) {
  .rm {
    opacity: 1;
  }
}
.more {
  justify-self: start;
}
</style>
