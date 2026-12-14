<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import GalleryGrid from './GalleryGrid.vue'
import { t } from '@/i18n'
import { previewUrl } from './images'
import type { PluginUi, UiEntity } from '../../../sdk/ui'
import type { GalleryComponent } from './types'
import NewPip from '@/components/NewPip.vue'
import { vBusy } from '@/composables/busy'
import { CALLOUT, artModeKey, canPair, connectionError, connectionKey, connectionOf, deviceName, emptyKey, siblings, usable } from './gallery-status'
const props = defineProps<{api: PluginUi; definition: GalleryComponent}>()
const runewatt = props.api

import { GalleryClient, preparePhoto, type Artwork } from './gallery-client'

const demo = runewatt.context.demo
const compact = runewatt.context.placement === 'card'
const entity = ref<UiEntity>()
const available = computed(() => !!entity.value)
// What the plugin says about the device's link to Runewatt (null: it says nothing, so assume it works).
const connection = computed(() => connectionOf(entity.value))
const ready = computed(() => usable(connection.value))
const name = computed(() => deviceName(entity.value) || t('fg.frame_tv'))
const address = computed(() => typeof entity.value?.attributes.address === 'string' ? entity.value.attributes.address : '')
const detail = computed(() => connection.value === 'refused' ? '' : connectionError(entity.value))
const devices = computed(() => siblings(entity.value))
/** Photos and status were read from this device at least once since the page opened. */
const loaded = ref(false)
const cardStatus = computed(() => {
  const c = connection.value
  if (c && c !== 'paired') return t(connectionKey({ connection: c, art_supported: null }))
  return artMode.value === null ? t('fg.card_not_loaded') : artMode.value ? t('fg.art_on') : t('fg.art_off')
})
const photos = ref<Artwork[]>([])
const previews = ref<Record<string, string>>({})
const failedPreviews = ref(new Set<string>())
const search = ref('')
const filtered = computed(() => photos.value.filter(p => `${p.content_id} ${p.image_date ?? ''}`.toLowerCase().includes(search.value.toLowerCase())))
const error = ref('')
const notice = ref('')
const task = ref('')
/** Which control started the task (its button shows it working); a photo's id for Show. */
const doing = ref('')
const current = ref('')
const artMode = ref<boolean | null>(null)
const minutes = ref(5)
const shuffle = ref(true)
const fileInput = ref<HTMLInputElement>()

let controller = new AbortController()
let client: GalleryClient | undefined

let thumbnails: string[] = []
let previewBusy = false
let epoch = 0
let alive = true
let watcher: ReturnType<typeof setTimeout> | undefined
const confirm = window.confirm.bind(window)
const message = (e: unknown) => e instanceof Error ? e.message : String(e)

function savePreview(id:string,url:string) {
  if(previews.value[id]) URL.revokeObjectURL(previews.value[id]!)
  else if(Object.keys(previews.value).length>=32){const oldest=Object.keys(previews.value)[0]!;URL.revokeObjectURL(previews.value[oldest]!);delete previews.value[oldest]}
  previews.value[id]=url
}
function clear() {
  controller.abort()
  controller = new AbortController()

  thumbnails = []
  for (const url of Object.values(previews.value)) URL.revokeObjectURL(url)
  previews.value = {}
  failedPreviews.value = new Set()
  previewBusy = false
  photos.value = []
  task.value = ''
  doing.value = ''
  error.value = ''
  notice.value = ''
  current.value = ''
  artMode.value = null
  loaded.value = false
  epoch++
}
async function perform(label: string, fn: (c: GalleryClient) => Promise<void>, key = '') {
  if (!client || task.value) return
  const generation = epoch
  task.value = label
  doing.value = key
  error.value = ''
  notice.value = ''
  // An in-flight thumbnail owns the TV channel until it finishes. New controls go next.
  while (previewBusy && generation === epoch) await new Promise(resolve => setTimeout(resolve, 50))
  if (generation !== epoch) return
  try { await fn(client) } catch (e) { if (generation === epoch) error.value = message(e) }
  finally { if (generation === epoch) { task.value = ''; doing.value = ''; void nextPreview() } }
}
async function load(c: GalleryClient) {
  const generation = epoch
  const result = await c.request<{ items: Artwork[] }>('list')
  if (generation !== epoch) return
  if (!Array.isArray(result.items) || result.items.length > 10000) throw new Error(t('fg.bad_list'))
  const ids = new Set<string>()
  loaded.value = true
  photos.value = result.items.filter(p => p && typeof p.content_id === 'string' && p.content_id.length <= 256 && !['__proto__','constructor','prototype'].includes(p.content_id) && !ids.has(p.content_id) && !!ids.add(p.content_id)).map(p => ({content_id:p.content_id,image_date:typeof p.image_date === 'string' ? p.image_date.slice(0,80) : undefined}))

}
async function refresh() {
  if (task.value || !ready.value || !confirm(t('fg.confirm_load'))) return
  failedPreviews.value = new Set()
  const generation = epoch
  await perform(t('fg.reading'), async c => {
    await load(c)
    try {
      const status = await c.request<{ value?: string; status?: string }>('status')
      artMode.value = (status.value ?? status.status) === 'on'
      const artwork = await c.request<{ content_id?: string }>('current')
      current.value = artwork.content_id ?? ''
    } catch (e) { if (generation === epoch) notice.value = t('fg.status_unavailable', { error: message(e) }) }
  }, 'refresh')
  if (compact && generation === epoch) visible([current.value || photos.value[0]?.content_id || ''].filter(Boolean))
}
async function show(photo: Artwork) {
  if (task.value || !confirm(t('fg.confirm_show'))) return
  await perform(t('fg.showing'), async c => {
    const result = await c.request('show', { content_id: photo.content_id })
    if (result.confirmed === false) notice.value = t('fg.sent_unconfirmed')
    else { current.value = photo.content_id; notice.value = t('fg.selected') }
  }, `show:${photo.content_id}`)
}
async function setMode(on: boolean) {
  if (task.value || !confirm(on ? t('fg.confirm_art_on') : t('fg.confirm_art_off'))) return
  await perform(on ? t('fg.art_starting') : t('fg.art_leaving'), async c => {
    await c.request('mode', { on })
    const status = await c.request<{ value?: string; status?: string }>('status')
    artMode.value = (status.value ?? status.status) === 'on'
  }, on ? 'art-on' : 'art-off')
}
async function slideshow(stop = false) {
  if (task.value || !confirm(stop ? t('fg.confirm_slide_stop') : t('fg.confirm_slide_start'))) return
  await perform(stop ? t('fg.slide_stopping') : t('fg.slide_starting'), async c => {
    await c.request('slideshow', { minutes: stop ? 0 : minutes.value, shuffle: shuffle.value })
    notice.value = stop ? t('fg.slide_stopped') : t('fg.slide_started')
  }, stop ? 'slide-stop' : 'slide-start')
}
async function upload(event: Event) {
  const input = event.target as HTMLInputElement
  const files = [...(input.files ?? [])]
  input.value = ''
  if (!files.length) return
  if (files.length > 20) { error.value = t('fg.too_many'); return }
  if (task.value || !confirm(t('fg.confirm_upload', { count: files.length }))) return
  const generation=epoch
  await perform(t('fg.preparing'), async c => {
    let added = 0
    for (const file of files) {
      task.value = t('fg.preparing_file', { name: file.name })
      const bytes = await preparePhoto(file)
      controller.signal.throwIfAborted()
      const result = await c.upload(bytes, percent => { task.value = percent === 100 ? t('fg.sending_file', { name: file.name }) : t('fg.progress', { name: file.name, percent }) })
      if (typeof result.content_id !== 'string' || !result.content_id) throw new Error(t('fg.unconfirmed_upload'))
      if (['__proto__','constructor','prototype'].includes(result.content_id) || result.content_id.length>256) throw new Error(t('fg.bad_id'))
      const url=await previewUrl(bytes,'image/jpeg')
      if(controller.signal.aborted || generation!==epoch){URL.revokeObjectURL(url);return}
      savePreview(result.content_id,url)
      added++
      notice.value = t('fg.added', { count: added })
    }
    await load(c)
  }, 'add')
}
/** Ask the device to accept Runewatt: the TV shows a prompt that someone answers with its remote. */
async function pair() {
  if (task.value || !canPair(connection.value) || !confirm(t('fg.confirm_pair_named', { name: name.value }))) return
  await perform(t('fg.pairing'), async c => {
    await c.call('pair', {})
    notice.value = t('fg.pair_next_named', { name: name.value })
    // Until the next look at the entity says otherwise.
    if (entity.value) entity.value = { ...entity.value, attributes: { ...entity.value.attributes, connection: 'waiting', connection_error: undefined } }
  }, 'pair')
}
/** Keep the pairing state current: the TV answers its prompt in its own time. */
async function watchEntity() {
  watcher = undefined
  try {
    const next = (await runewatt.entities())[0]
    if (!alive) return
    if (next) {
      const was = connection.value
      entity.value = next
      if (was === 'waiting' && connectionOf(next) === 'paired') notice.value = t('fg.paired_now', { name: name.value })
    }
  } catch { /* A closed page is reported by the interface around this gallery. */ }
  if (alive) watcher = setTimeout(() => void watchEntity(), 4000)
}
async function nextPreview() {
  if (previewBusy || task.value || !client) return
  const id = thumbnails.shift()
  if (!id) return
  if (previews.value[id] || failedPreviews.value.has(id)) { void nextPreview(); return }
  const generation = epoch
  previewBusy = true
  try {
    const image = await client.request<{ mime: string; bytes: string }>('thumbnail', { content_id: id })
    if (generation !== epoch) return
    if (typeof image.bytes !== 'string' || image.bytes.length > 2800000 || !['image/jpeg', 'image/png'].includes(image.mime)) throw new Error('Unsupported preview')
    const bytes = Uint8Array.from(atob(image.bytes), c => c.charCodeAt(0))
    const url=await previewUrl(bytes,image.mime)
    if(generation!==epoch){URL.revokeObjectURL(url);return}
    savePreview(id,url)
  } catch { if (generation === epoch) failedPreviews.value.add(id) }
  finally { if (generation === epoch) { previewBusy = false; void nextPreview() } }
}
function visible(ids:string[]) { thumbnails=ids.filter(id=>!previews.value[id]&&!failedPreviews.value.has(id));void nextPreview() }
onMounted(async () => {
  try {
    entity.value = (await runewatt.entities())[0]
    client = new GalleryClient(runewatt, runewatt.context.entityId ?? '', controller.signal, {art_request:props.definition.request,art_job:props.definition.job,art_upload_begin:props.definition.upload_begin,art_upload_chunk:props.definition.upload_chunk,pair:props.definition.pair})
    // Service calls start only after explicit interaction.
  } catch (e) { error.value = message(e) }
  if (alive) watcher = setTimeout(() => void watchEntity(), 4000)
})
onBeforeUnmount(() => { alive = false; clearTimeout(watcher); clear(); controller.abort(); client = undefined })
</script>

<template>
  <section v-if="compact" class="rw-panel compact">
    <h2>{{ name }}</h2>
    <img v-if="previews[current]" :src="previews[current]" :alt="t('fg.selected_alt')" />
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-else>{{ task || cardStatus }}</p>
    <div class="actions"><button v-if="canPair(connection)" class="btn" v-busy="doing === 'pair'" @click="pair">{{ t('fg.pair') }}</button><button v-else class="btn" :disabled="!ready" v-busy="doing === 'refresh'" @click="refresh">{{ t('fg.load') }}</button><button class="btn" @click="runewatt.openPage()">{{ t('fg.open') }}</button><button class="btn" :disabled="!ready" v-busy="doing === 'art-on' || doing === 'art-off'" @click="setMode(!artMode)">{{ artMode ? t('fg.return_tv') : t('fg.show_art') }}</button></div>
  </section>
  <section v-else class="frame-gallery">
    <header class="heading">
      <div><p class="eyebrow">{{ t('fg.eyebrow') }}</p><h1>{{ name }}</h1><p class="muted">{{ t('fg.tagline') }}</p></div>
      <div v-if="available" class="actions">
        <button class="btn" :disabled="!ready" v-busy="doing === 'refresh'" @click="refresh">{{ t('fg.refresh') }}</button>
        <button class="btn btn-primary" :disabled="!ready" v-busy="doing === 'add'" @click="!task && fileInput?.click()">{{ t('fg.add') }}</button>
        <input ref="fileInput" type="file" accept="image/jpeg,image/png,image/webp" multiple hidden @change="upload" />
      </div>
    </header>
    <p v-if="!available" class="panel">{{ t('fg.device_unavailable') }}</p>
    <template v-else>
      <p v-if="demo" class="muted">{{ t('fg.demo') }}</p>
      <section v-if="connection && connection !== 'paired'" class="callout panel" :class="connection" role="status">
        <h2>{{ t(CALLOUT[connection][0], { name }) }}<NewPip id="frame-gallery-tvs" /></h2>
        <p>{{ t(CALLOUT[connection][1], { name, address }) }}</p>
        <p v-if="detail" class="muted">{{ detail }}</p>
        <div v-if="canPair(connection)" class="actions"><button class="btn btn-primary" v-busy="doing === 'pair'" @click="pair">{{ connection === 'refused' ? t('fg.pair_again') : t('fg.pair') }}</button></div>
      </section>
      <section v-if="devices.length > 1" class="tvs panel" :aria-label="t('fg.tvs')">
        <h2>{{ t('fg.tvs') }}<NewPip v-if="connection === 'paired'" id="frame-gallery-tvs" /></h2>
        <ul>
          <li v-for="d in devices" :key="d.entity_id" :class="{ here: d.entity_id === entity?.entity_id }">
            <div><strong>{{ d.name }}</strong><small>{{ t(connectionKey(d)) }}</small></div>
            <span v-if="d.entity_id === entity?.entity_id" class="muted">{{ t('fg.tv_shown') }}</span>
            <button v-else-if="d.gallery" class="btn" @click="runewatt.openPage(d.entity_id)">{{ t('fg.tv_open') }}</button>
          </li>
        </ul>
      </section>
      <section class="controls panel" :aria-label="t('fg.controls')">
        <div><h2>{{ t('fg.art_mode') }} <span class="muted">{{ t(artModeKey(artMode, connection, loaded)) }}</span></h2><div class="actions"><button class="btn" :disabled="!ready" v-busy="doing === 'art-on'" @click="setMode(true)">{{ t('fg.show_art') }}</button><button class="btn" :disabled="!ready" v-busy="doing === 'art-off'" @click="setMode(false)">{{ t('fg.return_tv') }}</button></div></div>
        <div><h2>{{ t('fg.slideshow') }}</h2><div class="actions"><label>{{ t('fg.change_every') }} <select v-model="minutes" class="input" :disabled="!!task || !ready"><option v-for="n in [3,5,10,15,30,60,120,360,720,1440]" :key="n" :value="n">{{ n < 60 ? t('fg.minutes', { count: n }) : t('fg.hours', { count: n / 60 }) }}</option></select></label><label><input v-model="shuffle" type="checkbox" :disabled="!!task || !ready" /> {{ t('fg.shuffle') }}</label><button class="btn" :disabled="!ready || !photos.length" v-busy="doing === 'slide-start'" @click="slideshow()">{{ t('fg.start') }}</button><button class="btn" :disabled="!ready" v-busy="doing === 'slide-stop'" @click="slideshow(true)">{{ t('fg.stop') }}</button></div></div>
      </section>
      <div class="feedback" aria-live="polite"><p v-if="task" role="status">{{ task }}</p><p v-else-if="notice">{{ notice }}</p><p v-if="error" role="alert" class="error">{{ error }}</p></div>
      <div v-if="error && connection === null" class="actions"><button class="btn" v-busy="doing === 'pair-unknown'" @click="!task && confirm(t('fg.confirm_pair')) && perform(t('fg.pairing'), async c => { await c.call('pair', {}); notice = t('fg.pair_next') }, 'pair-unknown')">{{ t('fg.pair') }}</button></div>
      <div class="library-heading"><h2>{{ t('fg.my_photos') }} <span v-if="loaded" class="muted">{{ photos.length }}</span></h2><input v-model="search" class="input" type="search" :placeholder="t('fg.find')" :aria-label="t('fg.find_label')" /></div>
      <GalleryGrid :photos="filtered" :previews="previews" :failed="failedPreviews" :current="current" :busy="!!task" :showing="doing.startsWith('show:') ? doing.slice(5) : ''" @show="show" @visible="visible" />
      <p v-if="!photos.length && !task" class="empty panel">{{ t(emptyKey(connection, loaded), { name }) }}</p>
      <p v-else-if="!filtered.length && photos.length" class="muted">{{ t('fg.no_match') }}</p>
      <p class="muted footnote">{{ t('fg.footnote') }}</p>
    </template>
  </section>
</template>

<style scoped>
.compact { height:100%; display:flex; flex-direction:column; gap:12px; }.compact img { flex:1; min-height:0; width:100%; object-fit:contain; }
.frame-gallery { padding: clamp(16px, 3vw, 40px); padding-bottom: 48px; max-width: 1600px; margin: auto; }
.heading,.actions,.library-heading,.caption { display:flex; align-items:center; gap:12px; flex-wrap:wrap; }
.heading,.library-heading,.caption { justify-content:space-between; }.heading { margin-bottom:24px; }
.eyebrow { color:var(--ink-muted); font-size:var(--t-s); letter-spacing:.1em; text-transform:uppercase; }h1 { margin:4px 0 8px; }h2 { font-size:var(--t-l); margin-bottom:12px; }h2 span { font-size:var(--t-s); font-weight:normal; margin-left:8px; }
.muted,small { color:var(--ink-muted); }.panel,.photo { border:1px solid var(--line); border-radius:var(--radius-l); background:var(--surface); }
.panel { padding:20px; }.callout,.tvs { margin-bottom:20px; }.callout p { max-width:75ch; margin-bottom:8px; }.callout.refused,.callout.unreachable { border-color:var(--danger, var(--line)); }
.tvs ul { list-style:none; margin:0; padding:0; display:grid; gap:8px; }.tvs li { display:flex; align-items:center; justify-content:space-between; gap:12px; padding:8px 12px; border-radius:var(--radius-m, 8px); }
.tvs li.here { background:var(--bg); }.tvs small { display:block; color:var(--ink-muted); font-size:var(--t-s); }.controls { display:flex; gap:36px; flex-wrap:wrap; }.actions label { display:flex; align-items:center; gap:8px; }
.feedback { min-height:44px; padding:12px 0; }.error { color:var(--danger, var(--ink)); }.library-heading { margin:20px 0 16px; }.library-heading h2 { margin:0; }
.library-heading input { min-width:240px; }.photos { display:grid; grid-template-columns:repeat(auto-fill,minmax(min(280px,100%),1fr)); gap:20px; }
input[type=checkbox] { accent-color:var(--selection); width:18px; height:18px; }.actions select { width:auto; }.library-heading input { width:min(100%,320px); }
.photo { overflow:hidden; }.photo.selected { outline:2px solid var(--selection); outline-offset:2px; }.preview { aspect-ratio:16/10; display:grid; place-items:center; padding:16px; background:var(--bg); }.preview img { width:100%; height:100%; min-height:0; object-fit:contain; }
.caption { padding:16px; }.caption strong { overflow-wrap:anywhere; }.caption small { display:block; margin-top:4px; font-size:var(--t-s); }.footnote { margin-top:24px; max-width:75ch; font-size:var(--t-s); }.empty { margin-top:16px; }
@media(max-width:600px) { .controls { gap:24px; }.actions { gap:8px; }.library-heading input { width:100%; } }
</style>
