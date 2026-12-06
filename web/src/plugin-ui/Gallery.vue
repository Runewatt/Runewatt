<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import GalleryGrid from './GalleryGrid.vue'
import { previewUrl } from './images'
import type { PluginUi, UiEntity } from '../../../sdk/ui'
import type { GalleryComponent } from './types'
const props = defineProps<{api: PluginUi; definition: GalleryComponent}>()
const runewatt = props.api

const entityName = (e: UiEntity) => String(e.attributes.friendly_name ?? e.entity_id)
import { GalleryClient, preparePhoto, type Artwork } from './gallery-client'

const demo = runewatt.context.demo
const compact = runewatt.context.placement === 'card'
const entity = ref<UiEntity>()
const available = computed(() => !!entity.value)
const photos = ref<Artwork[]>([])
const previews = ref<Record<string, string>>({})
const failedPreviews = ref(new Set<string>())
const search = ref('')
const filtered = computed(() => photos.value.filter(p => `${p.content_id} ${p.image_date ?? ''}`.toLowerCase().includes(search.value.toLowerCase())))
const error = ref('')
const notice = ref('')
const task = ref('')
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
  error.value = ''
  notice.value = ''
  current.value = ''
  artMode.value = null
  epoch++
}
async function perform(label: string, fn: (c: GalleryClient) => Promise<void>) {
  if (!client || task.value) return
  const generation = epoch
  task.value = label
  error.value = ''
  notice.value = ''
  // An in-flight thumbnail owns the TV channel until it finishes. New controls go next.
  while (previewBusy && generation === epoch) await new Promise(resolve => setTimeout(resolve, 50))
  if (generation !== epoch) return
  try { await fn(client) } catch (e) { if (generation === epoch) error.value = message(e) }
  finally { if (generation === epoch) { task.value = ''; void nextPreview() } }
}
async function load(c: GalleryClient) {
  const generation = epoch
  const result = await c.request<{ items: Artwork[] }>('list')
  if (generation !== epoch) return
  if (!Array.isArray(result.items) || result.items.length > 10000) throw new Error('Invalid or oversized gallery')
  const ids = new Set<string>()
  photos.value = result.items.filter(p => p && typeof p.content_id === 'string' && p.content_id.length <= 256 && !['__proto__','constructor','prototype'].includes(p.content_id) && !ids.has(p.content_id) && !!ids.add(p.content_id)).map(p => ({content_id:p.content_id,image_date:typeof p.image_date === 'string' ? p.image_date.slice(0,80) : undefined}))

}
async function refresh() {
  if (!confirm('Load photos and status from this device using the plugin’s gallery services?')) return
  failedPreviews.value = new Set()
  const generation = epoch
  await perform('Reading photos from the TV…', async c => {
    await load(c)
    try {
      const status = await c.request<{ value?: string; status?: string }>('status')
      artMode.value = (status.value ?? status.status) === 'on'
      const artwork = await c.request<{ content_id?: string }>('current')
      current.value = artwork.content_id ?? ''
    } catch (e) { if (generation === epoch) notice.value = `Photos loaded; current TV status is unavailable. ${message(e)}` }
  })
  if (compact && generation === epoch) visible([current.value || photos.value[0]?.content_id || ''].filter(Boolean))
}
async function show(photo: Artwork) {
  if (!confirm('Display this photo on the selected device?')) return
  await perform('Displaying photo…', async c => {
    const result = await c.request('show', { content_id: photo.content_id })
    if (result.confirmed === false) notice.value = 'Sent to the TV. This model did not confirm the change.'
    else { current.value = photo.content_id; notice.value = 'Photo selected on the TV.' }
  })
}
async function setMode(on: boolean) {
  if (!confirm(on ? 'Enable Art Mode?' : 'Leave Art Mode?')) return
  await perform(on ? 'Starting Art Mode…' : 'Leaving Art Mode…', async c => {
    await c.request('mode', { on })
    const status = await c.request<{ value?: string; status?: string }>('status')
    artMode.value = (status.value ?? status.status) === 'on'
  })
}
async function slideshow(stop = false) {
  if (!confirm(stop ? 'Stop the slideshow?' : 'Start a slideshow?')) return
  await perform(stop ? 'Stopping slideshow…' : 'Starting slideshow…', async c => {
    await c.request('slideshow', { minutes: stop ? 0 : minutes.value, shuffle: shuffle.value })
    notice.value = stop ? 'Slideshow stopped.' : 'The TV will rotate through My Photos. It keeps running when you close Runewatt.'
  })
}
async function upload(event: Event) {
  const input = event.target as HTMLInputElement
  const files = [...(input.files ?? [])]
  input.value = ''
  if (!files.length) return
  if (files.length > 20) { error.value = 'Choose up to 20 photos at once.'; return }
  if (!confirm(`Upload ${files.length} photo(s) to this device?`)) return
  const generation=epoch
  await perform('Preparing photos…', async c => {
    let added = 0
    for (const file of files) {
      task.value = `Preparing ${file.name}…`
      const bytes = await preparePhoto(file)
      controller.signal.throwIfAborted()
      const result = await c.upload(bytes, percent => { task.value = percent === 100 ? `Sending ${file.name} to the TV…` : `${file.name} · ${percent}% sent to Runewatt` })
      if (typeof result.content_id !== 'string' || !result.content_id) throw new Error('The TV did not confirm the uploaded photo. Refresh before retrying to avoid duplicates.')
      if (['__proto__','constructor','prototype'].includes(result.content_id) || result.content_id.length>256) throw new Error('Invalid image ID')
      const url=await previewUrl(bytes,'image/jpeg')
      if(controller.signal.aborted || generation!==epoch){URL.revokeObjectURL(url);return}
      savePreview(result.content_id,url)
      added++
      notice.value = `${added} ${added === 1 ? 'photo' : 'photos'} added to the TV.`
    }
    await load(c)
  })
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
})
onBeforeUnmount(() => { clear(); controller.abort(); client = undefined })
</script>

<template>
  <section v-if="compact" class="rw-panel compact">
    <h2>{{ entity ? entityName(entity) : 'Frame' }}</h2>
    <img v-if="previews[current]" :src="previews[current]" alt="Selected artwork" />
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-else>{{ task || (artMode ? 'Art Mode on' : 'Art Mode off') }}</p>
    <div class="actions"><button class="btn" :disabled="!!task" @click="refresh">Load photos</button><button class="btn" @click="runewatt.openPage()">Open gallery</button><button class="btn" :disabled="!!task" @click="setMode(!artMode)">{{ artMode ? 'Return to TV' : 'Show art' }}</button></div>
  </section>
  <main v-else class="frame-gallery">
    <header class="heading">
      <div><p class="eyebrow">PHOTO GALLERY</p><h1>{{ entity ? entityName(entity) : 'Frame TV' }}</h1><p class="muted">Your photos, on your TV. Transfers stay on your local network.</p></div>
      <div v-if="available" class="actions">
        <button class="btn" :disabled="!!task" @click="refresh">Refresh</button>
        <button class="btn btn-primary" :disabled="!!task" @click="fileInput?.click()">Add photos</button>
        <input ref="fileInput" type="file" accept="image/jpeg,image/png,image/webp" multiple hidden @change="upload" />
      </div>
    </header>
    <p v-if="!available" class="panel">This device is unavailable.</p>
    <template v-else>
      <p v-if="demo" class="muted">Demo gallery — uploads stay in this browser session and never reach a TV.</p>
      <section class="controls panel" aria-label="TV controls">
        <div><h2>Art Mode <span class="muted">{{ artMode === null ? 'Status unknown' : artMode ? 'On' : 'Off' }}</span></h2><div class="actions"><button class="btn" :disabled="!!task" @click="setMode(true)">Show art</button><button class="btn" :disabled="!!task" @click="setMode(false)">Return to TV</button></div></div>
        <div><h2>Slideshow</h2><div class="actions"><label>Change every <select v-model="minutes" class="input" :disabled="!!task"><option v-for="n in [3,5,10,15,30,60,120,360,720,1440]" :key="n" :value="n">{{ n < 60 ? `${n} minutes` : n === 60 ? '1 hour' : `${n / 60} hours` }}</option></select></label><label><input v-model="shuffle" type="checkbox" :disabled="!!task" /> Shuffle</label><button class="btn" :disabled="!!task || !photos.length" @click="slideshow()">Start</button><button class="btn" :disabled="!!task" @click="slideshow(true)">Stop</button></div></div>
      </section>
      <div class="feedback" aria-live="polite"><p v-if="task" role="status">{{ task }}</p><p v-else-if="notice">{{ notice }}</p><p v-if="error" role="alert" class="error">{{ error }}</p></div>
      <div v-if="error" class="actions"><button class="btn" :disabled="!!task" @click="perform('Starting pairing…', async c => { if (!confirm('Start pairing with this device?')) return; await c.call('pair', {}); notice = 'Accept Runewatt on the TV, then refresh the gallery.' })">Pair with this TV</button></div>
      <div class="library-heading"><h2>My photos <span class="muted">{{ photos.length }}</span></h2><input v-model="search" class="input" type="search" placeholder="Find a photo by ID or date" aria-label="Find a photo" /></div>
      <GalleryGrid :photos="filtered" :previews="previews" :failed="failedPreviews" :current="current" :busy="!!task" @show="show" @visible="visible" />
      <p v-if="!photos.length && !task && !error" class="empty panel">Add your first photo. Runewatt prepares a JPEG for the Frame and removes location metadata before sending it.</p>
      <p v-else-if="!filtered.length && photos.length" class="muted">No matching photos.</p>
      <p class="muted footnote">JPEG, PNG and WebP · up to 25 MB each. Photos are resized to fit 4K without cropping. Uploads and controls use the selected device’s plugin.</p>
    </template>
  </main>
</template>

<style scoped>
.compact { height:100%; display:flex; flex-direction:column; gap:12px; }.compact img { flex:1; min-height:0; width:100%; object-fit:contain; }
.frame-gallery { padding: clamp(16px, 3vw, 40px); padding-bottom: 48px; max-width: 1600px; margin: auto; }
.heading,.actions,.library-heading,.caption { display:flex; align-items:center; gap:12px; flex-wrap:wrap; }
.heading,.library-heading,.caption { justify-content:space-between; }.heading { margin-bottom:24px; }
.eyebrow { color:var(--ink-muted); font-size:var(--t-s); letter-spacing:.1em; }h1 { margin:4px 0 8px; }h2 { font-size:var(--t-l); margin-bottom:12px; }h2 span { font-size:var(--t-s); font-weight:normal; margin-left:8px; }
.muted,small { color:var(--ink-muted); }.panel,.photo { border:1px solid var(--line); border-radius:var(--radius-l); background:var(--surface); }
.panel { padding:20px; }.controls { display:flex; gap:36px; flex-wrap:wrap; }.actions label { display:flex; align-items:center; gap:8px; }
.feedback { min-height:44px; padding:12px 0; }.error { color:var(--danger, var(--ink)); }.library-heading { margin:20px 0 16px; }.library-heading h2 { margin:0; }
.library-heading input { min-width:240px; }.photos { display:grid; grid-template-columns:repeat(auto-fill,minmax(min(280px,100%),1fr)); gap:20px; }
input[type=checkbox] { accent-color:var(--selection); width:18px; height:18px; }.actions select { width:auto; }.library-heading input { width:min(100%,320px); }
.photo { overflow:hidden; }.photo.selected { outline:2px solid var(--selection); outline-offset:2px; }.preview { aspect-ratio:16/10; display:grid; place-items:center; padding:16px; background:var(--bg); }.preview img { width:100%; height:100%; min-height:0; object-fit:contain; }
.caption { padding:16px; }.caption strong { overflow-wrap:anywhere; }.caption small { display:block; margin-top:4px; font-size:var(--t-s); }.footnote { margin-top:24px; max-width:75ch; font-size:var(--t-s); }.empty { margin-top:16px; }
@media(max-width:600px) { .controls { gap:24px; }.actions { gap:8px; }.library-heading input { width:100%; } }
</style>
