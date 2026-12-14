<script setup lang="ts">
// The card editor's fields for the slideshow card (CardSheet.vue): its picture source, which it can
// also make here (an album from the picture library; a server folder or an image address for admins).
import { computed, onMounted, reactive, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { useAccounts } from '@/stores/accounts'
import { useDashboards } from './store'
import { sourceName, usePictureSources, type NewSource } from './pictureSources'
import { MAX_SLIDE_SECONDS, MIN_SLIDE_SECONDS } from './model'
import type { Card, UserPicture } from './types'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const accounts = useAccounts()
const dashboards = useDashboards()
const sources = usePictureSources()
const opt = computed(() => (props.card.options ??= {}))
const admin = computed(() => hass.mode === 'demo' || !!accounts.me?.is_admin)
const current = computed(() => sources.sources.find((s) => s.id === opt.value.source))

const making = ref(false)
const saving = ref(false)
const form = reactive({ kind: 'album' as NewSource['kind'], name: '', path: '', url: '', every: 10, pictures: [] as string[] })
const library = ref<UserPicture[]>([])

onMounted(() => {
  void sources.refresh()
  if (!accounts.me) accounts.refresh().catch(() => {})
})

async function startMaking() {
  making.value = true
  Object.assign(form, { kind: 'album', name: '', path: '', url: '', every: 10, pictures: [] })
  library.value = (await dashboards.listArtwork()).filter((a): a is UserPicture => a.source === 'user')
}

function togglePicture(id: string) {
  const i = form.pictures.indexOf(id)
  if (i === -1) form.pictures.push(id)
  else form.pictures.splice(i, 1)
}

const ready = computed(() => {
  if (!form.name.trim()) return false
  if (form.kind === 'folder') return !!form.path.trim()
  if (form.kind === 'url') return /^https?:\/\//i.test(form.url.trim())
  return true
})

async function create() {
  const name = form.name.trim()
  const input: NewSource =
    form.kind === 'folder'
      ? { kind: 'folder', name, path: form.path.trim() }
      : form.kind === 'url'
        ? { kind: 'url', name, url: form.url.trim(), every_minutes: form.every }
        : { kind: 'album', name, pictures: form.pictures }
  saving.value = true
  const made = await sources.add(input).finally(() => (saving.value = false))
  if (!made) return
  opt.value.source = made.id
  making.value = false
}

function setInterval(v: string) {
  const n = Math.round(Number(v))
  if (Number.isFinite(n)) opt.value.interval = Math.min(MAX_SLIDE_SECONDS, Math.max(MIN_SLIDE_SECONDS, n))
}
function setChoice(k: 'caption' | 'clock', v: string) {
  if (v) opt.value[k] = v as never
  else delete opt.value[k]
}
</script>

<template>
  <label class="field">
    <span>{{ t('slide.source') }}</span>
    <select class="input" :value="opt.source ?? ''" data-testid="slideshow-source" @change="opt.source = ($event.target as HTMLSelectElement).value">
      <option v-if="opt.source && !current" :value="opt.source">{{ opt.source }}</option>
      <option v-for="s in sources.sources" :key="s.id" :value="s.id">{{ sourceName(s) }} ({{ t('slide.count', { count: s.count }) }})</option>
    </select>
  </label>
  <p v-if="current?.error" class="hint warn"><Icon name="alert" :size="14" /> {{ current.error }}</p>
  <p v-else-if="current?.truncated" class="hint">{{ t('slide.truncated') }}</p>

  <button v-if="!making" class="btn btn-small btn-ghost" type="button" data-testid="slideshow-new-source" @click="startMaking"><Icon name="plus" :size="15" /> {{ t('slide.new_source') }}</button>
  <fieldset v-else class="make" data-testid="slideshow-make">
    <legend>{{ t('slide.new_source') }}</legend>
    <div class="kinds" role="group" :aria-label="t('slide.kind')">
      <label class="check"><input v-model="form.kind" type="radio" name="slide-kind" value="album" /> {{ t('slide.kind_album') }}</label>
      <label v-if="admin" class="check"><input v-model="form.kind" type="radio" name="slide-kind" value="folder" /> {{ t('slide.kind_folder') }}</label>
      <label v-if="admin" class="check"><input v-model="form.kind" type="radio" name="slide-kind" value="url" /> {{ t('slide.kind_url') }}</label>
    </div>
    <label class="field"><span>{{ t('slide.name') }}</span><input v-model="form.name" class="input" maxlength="60" /></label>
    <template v-if="form.kind === 'folder'">
      <label class="field"><span>{{ t('slide.folder') }}</span><input v-model="form.path" class="input" placeholder="/pictures/holidays" /></label>
      <p class="hint">{{ t('slide.folder_hint') }}</p>
    </template>
    <template v-else-if="form.kind === 'url'">
      <label class="field"><span>{{ t('slide.url') }}</span><input v-model="form.url" class="input" type="url" placeholder="https://" /></label>
      <label class="field"><span>{{ t('slide.every') }}</span><input v-model.number="form.every" class="input" type="number" min="1" max="1440" /></label>
      <p class="hint">{{ t('slide.url_hint') }}</p>
    </template>
    <div v-else class="pics">
      <p v-if="!library.length" class="hint">{{ t('slide.no_library') }}</p>
      <label v-for="p in library" :key="p.asset_id" class="check">
        <input type="checkbox" :checked="form.pictures.includes(p.asset_id)" @change="togglePicture(p.asset_id)" /> {{ p.name }}
      </label>
    </div>
    <div class="acts">
      <button class="btn btn-small btn-ghost" type="button" @click="making = false">{{ t('gen.cancel') }}</button>
      <button class="btn btn-small btn-primary" type="button" :disabled="!ready" v-busy="saving" data-testid="slideshow-create" @click="create">{{ t('slide.create') }}</button>
    </div>
  </fieldset>

  <div class="row3">
    <label class="field">
      <span>{{ t('slide.interval') }}</span>
      <input class="input" type="number" :min="MIN_SLIDE_SECONDS" :max="MAX_SLIDE_SECONDS" :value="opt.interval ?? 30" @change="setInterval(($event.target as HTMLInputElement).value)" />
    </label>
    <label class="field">
      <span>{{ t('slide.order') }}</span>
      <select v-model="opt.order" class="input">
        <option value="shuffle">{{ t('slide.order_shuffle') }}</option>
        <option value="name">{{ t('slide.order_name') }}</option>
        <option value="newest">{{ t('slide.order_newest') }}</option>
      </select>
    </label>
    <label class="field">
      <span>{{ t('slide.fit') }}</span>
      <select class="input" :value="opt.fit ?? 'cover'" @change="opt.fit = ($event.target as HTMLSelectElement).value as 'cover' | 'contain'">
        <option value="cover">{{ t('slide.fit_cover') }}</option>
        <option value="contain">{{ t('slide.fit_contain') }}</option>
      </select>
    </label>
  </div>
  <div class="row3">
    <label class="field">
      <span>{{ t('slide.caption') }}</span>
      <select class="input" :value="opt.caption ?? ''" @change="setChoice('caption', ($event.target as HTMLSelectElement).value)">
        <option value="">{{ t('slide.none') }}</option>
        <option value="name">{{ t('slide.caption_name') }}</option>
        <option value="date">{{ t('slide.caption_date') }}</option>
        <option value="both">{{ t('slide.caption_both') }}</option>
      </select>
    </label>
    <label class="field">
      <span>{{ t('slide.clock') }}</span>
      <select class="input" :value="opt.clock ?? ''" @change="setChoice('clock', ($event.target as HTMLSelectElement).value)">
        <option value="">{{ t('slide.none') }}</option>
        <option value="time">{{ t('slide.clock_time') }}</option>
        <option value="date">{{ t('slide.clock_date') }}</option>
        <option value="both">{{ t('slide.clock_both') }}</option>
      </select>
    </label>
    <label class="check end"><input type="checkbox" :checked="opt.crossfade !== false" @change="opt.crossfade = ($event.target as HTMLInputElement).checked" /> {{ t('slide.crossfade') }}</label>
  </div>
</template>

<style scoped>
.field {
  display: grid;
  gap: 6px;
}
label.field > span {
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.make {
  display: grid;
  gap: 10px;
  margin: 0;
  padding: 12px;
  border: 1px solid var(--line);
  border-radius: var(--radius-m);
}
legend {
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.kinds,
.acts {
  display: flex;
  flex-wrap: wrap;
  gap: 8px 16px;
}
.acts {
  justify-content: flex-end;
}
.pics {
  display: grid;
  gap: 6px;
  max-height: 200px;
  overflow-y: auto;
}
.check {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: var(--t-s);
}
.check.end {
  align-self: end;
  padding-bottom: 10px;
}
.row3 {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.hint.warn {
  color: var(--warn);
}
@media (max-width: 560px) {
  .row3 {
    grid-template-columns: 1fr;
  }
}
</style>
