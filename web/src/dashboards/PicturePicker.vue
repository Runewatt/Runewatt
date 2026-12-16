<script setup lang="ts">
// An image card's Picture field: the device's own picture, the pictures people have added (the picture library) and
// the artwork installed theme packs carry. A picture is added with the Add picture tile, by dropping an image file
// onto the field or by pasting one while the field has focus. Each added picture has a menu to rename or remove it.
// A floor plan's field (`drawings`) also takes SVG drawings, which are made into PNGs before they're sent (pictures.ts).
import { computed, nextTick, onMounted, ref, useId } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { useBusy, vBusy } from '@/composables/busy'
import { vRoving } from '@/composables/roving'
import { useToasts } from '@/stores/toasts'
import { locale, t } from '@/i18n'
import { useDashboards } from './store'
import { firstPicture, nameFromFile, PICTURE_TYPES, SVG_TYPE } from './pictures'
import type { ArtworkEntry, PackArtwork, PictureUse, UserPicture } from './types'

const props = defineProps<{
  /** The card's picture, `asset:<id>`; none for the device's own. */
  modelValue?: string
  /** Take SVG drawings too (a floor plan's field). */
  drawings?: boolean
  /** What the first choice, no picture of the library's, is called (the device's own picture, else). */
  noneLabel?: string
}>()
const accept = computed(() => [...PICTURE_TYPES, ...(props.drawings ? [SVG_TYPE, '.svg'] : [])].join(','))
const emit = defineEmits<{ pick: [asset: string | null] }>()

const dashboards = useDashboards()
const toasts = useToasts()
const busy = useBusy()
const labelId = useId()
const mineId = useId()
const packsId = useId()
const hintId = useId()

const artwork = ref<ArtworkEntry[] | null>(null)
const mine = computed(() => (artwork.value ?? []).filter((a): a is UserPicture => a.source === 'user'))
const packs = computed(() => (artwork.value ?? []).filter((a): a is PackArtwork => a.source !== 'user'))
/** The name of the picture being added, while it is. */
const adding = ref('')
const status = ref('')
const dragging = ref(false)
let depth = 0
const fileInput = ref<HTMLInputElement | null>(null)
const menuFor = ref<string | null>(null)
const moreButtons = new Map<string, HTMLElement>()

onMounted(async () => {
  artwork.value = await dashboards.listArtwork()
})

const refOf = (a: ArtworkEntry) => `asset:${a.asset_id}`
/** A thumbnail: the blob: URL of the re-encoded image, once it has come. */
const thumb = (a: ArtworkEntry) => dashboards.resolveAsset(refOf(a))
const picked = (a: ArtworkEntry) => props.modelValue === refOf(a)

function pick(a: ArtworkEntry | null) {
  emit('pick', a ? refOf(a) : null)
  if (a?.source === 'user') markSeen('picture-library')
  else if (a) markSeen('pack-artwork-cards')
}

const listOf = (uses: PictureUse[]) => new Intl.ListFormat(locale.value, { type: 'conjunction' }).format(uses.map((u) => u.title))

// ---- adding ----

async function add(file: File | null) {
  if (!file) {
    toasts.push(t('pp.not_picture'), 'error')
    return
  }
  const name = nameFromFile(file)
  await busy.run('upload', async () => {
    adding.value = name || t('pp.default_name')
    status.value = t('pp.adding', { name: adding.value })
    try {
      const p = await dashboards.uploadPicture(file, name || t('pp.default_name'))
      if (!p) {
        status.value = ''
        return
      }
      artwork.value = [p, ...(artwork.value ?? []).filter((a) => a.asset_id !== p.asset_id)]
      emit('pick', refOf(p))
      markSeen('picture-library')
      status.value = t('pp.added', { name: p.name })
    } finally {
      adding.value = ''
    }
  })
}

function choose() {
  if (busy.is('upload')) return
  fileInput.value?.click()
}

function chosen(e: Event) {
  const input = e.target as HTMLInputElement
  const file = input.files?.[0] ?? null
  input.value = ''
  if (file) void add(firstPicture([file], props.drawings))
}

const hasFiles = (e: DragEvent) => [...(e.dataTransfer?.types ?? [])].includes('Files')

function dragEnter(e: DragEvent) {
  if (!hasFiles(e)) return
  e.preventDefault()
  depth++
  dragging.value = true
}
function dragOver(e: DragEvent) {
  if (!hasFiles(e)) return
  e.preventDefault()
  if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy'
  dragging.value = true
}
function dragLeave(e: DragEvent) {
  if (!hasFiles(e)) return
  depth = Math.max(0, depth - 1)
  if (!depth) dragging.value = false
}
function drop(e: DragEvent) {
  if (!hasFiles(e)) return
  e.preventDefault()
  depth = 0
  dragging.value = false
  void add(firstPicture(e.dataTransfer?.files ? [...e.dataTransfer.files] : [], props.drawings))
}
function paste(e: ClipboardEvent) {
  const file = firstPicture(e.clipboardData?.files ? [...e.clipboardData.files] : [], props.drawings)
  if (!file) return
  e.preventDefault()
  void add(file)
}

// ---- renaming and removing ----

function openMenu(p: UserPicture) {
  menuFor.value = menuFor.value === p.asset_id ? null : p.asset_id
}
async function closeMenu(refocus = true) {
  const id = menuFor.value
  menuFor.value = null
  if (refocus && id) {
    await nextTick()
    moreButtons.get(id)?.focus()
  }
}
function menuFocusOut(e: FocusEvent) {
  const to = e.relatedTarget as Node | null
  if (!(e.currentTarget as HTMLElement).parentElement?.contains(to)) menuFor.value = null
}
function keepButton(id: string, el: unknown) {
  if (el instanceof HTMLElement) moreButtons.set(id, el)
  else moreButtons.delete(id)
}

async function rename(p: UserPicture) {
  await closeMenu()
  const name = window.prompt(t('pp.rename_q'), p.name)?.trim()
  if (!name || name === p.name) return
  await busy.run(`edit:${p.asset_id}`, async () => {
    const r = await dashboards.renamePicture(p.asset_id, name)
    if (r && artwork.value) artwork.value = artwork.value.map((a) => (a.asset_id === r.asset_id ? r : a))
  })
}

async function remove(p: UserPicture) {
  await closeMenu()
  const ask = (uses: PictureUse[]) =>
    confirm(uses.length ? t('pp.remove_used_q', { name: p.name, where: listOf(uses) }) : t('pp.remove_q', { name: p.name }))
  if (!ask(p.used_by)) return
  await busy.run(`edit:${p.asset_id}`, async () => {
    let r = await dashboards.deletePicture(p.asset_id, p.used_by.length > 0)
    // Shown somewhere since the list was read: say where, and ask again.
    if (r && !r.deleted) r = ask(r.used_by) ? await dashboards.deletePicture(p.asset_id, true) : null
    if (!r?.deleted) return
    if (artwork.value) artwork.value = artwork.value.filter((a) => a.asset_id !== p.asset_id)
    if (picked(p)) emit('pick', null)
    status.value = t('pp.removed', { name: p.name })
  })
}
</script>

<template>
  <div class="field">
    <span :id="labelId">{{ t('cs.picture') }}<NewPip id="pack-artwork-cards" /></span>
    <div
      class="drop"
      :class="{ dragging }"
      data-testid="picture-drop"
      @dragenter="dragEnter"
      @dragover="dragOver"
      @dragleave="dragLeave"
      @drop="drop"
      @paste="paste"
    >
      <div class="groups" role="radiogroup" v-roving.manual :aria-labelledby="labelId" :aria-describedby="hintId">
        <div class="art">
          <button type="button" role="radio" class="art-pick" :class="{ picked: !modelValue }" :aria-checked="!modelValue" @click="pick(null)">
            <span class="art-thumb none-thumb"><Icon name="image" :size="22" /></span>
            <span class="art-name">{{ noneLabel ?? t('cs.device_picture') }}</span>
          </button>
        </div>

        <div class="group" role="group" :aria-labelledby="mineId">
          <h4 :id="mineId" class="group-h">{{ t('pp.yours') }}<NewPip id="picture-library" /></h4>
          <div class="art">
            <button type="button" class="art-pick art-add" data-testid="picture-add" v-busy="busy.is('upload')" :aria-describedby="hintId" @click="choose">
              <span class="art-thumb add-thumb"><Icon name="plus" :size="22" /></span>
              <span class="art-name">{{ t('pp.add') }}</span>
            </button>
            <div v-if="adding" class="art-pick pending" aria-hidden="true">
              <span class="art-thumb"><span class="busy-spinner on" /></span>
              <span class="art-name">{{ adding }}</span>
            </div>
            <div v-for="p in mine" :key="p.asset_id" class="art-item">
              <button
                type="button"
                role="radio"
                class="art-pick"
                :class="{ picked: picked(p) }"
                :aria-checked="picked(p)"
                :title="p.used_by.length ? t('pp.used_on', { where: listOf(p.used_by) }) : undefined"
                @click="pick(p)"
              >
                <span class="art-thumb"><img v-if="thumb(p)" :src="thumb(p)!" alt="" /></span>
                <span class="art-name">{{ p.name }}</span>
              </button>
              <button
                :ref="(el) => keepButton(p.asset_id, el)"
                type="button"
                class="art-more"
                aria-haspopup="menu"
                :aria-expanded="menuFor === p.asset_id"
                :aria-label="t('pp.actions', { name: p.name })"
                v-busy="busy.is(`edit:${p.asset_id}`)"
                @click="openMenu(p)"
              >
                <Icon name="more" :size="16" />
              </button>
              <div v-if="menuFor === p.asset_id" class="art-menu" role="menu" :aria-label="t('pp.actions', { name: p.name })" v-roving @keydown.esc.stop="closeMenu()" @focusout="menuFocusOut">
                <button type="button" role="menuitem" @click="rename(p)"><Icon name="edit" :size="16" />{{ t('pp.rename') }}</button>
                <button type="button" role="menuitem" class="danger" @click="remove(p)"><Icon name="trash" :size="16" />{{ t('pp.remove') }}</button>
              </div>
            </div>
          </div>
        </div>

        <div v-if="packs.length" class="group" role="group" :aria-labelledby="packsId">
          <h4 :id="packsId" class="group-h">{{ t('pp.from_packs') }}</h4>
          <div class="art">
            <button
              v-for="a in packs"
              :key="a.asset_id"
              type="button"
              role="radio"
              class="art-pick"
              :class="{ picked: picked(a) }"
              :aria-checked="picked(a)"
              @click="pick(a)"
            >
              <span class="art-thumb"><img v-if="thumb(a)" :src="thumb(a)!" alt="" /></span>
              <span class="art-name">{{ a.pack_name }}</span>
            </button>
          </div>
        </div>
      </div>
      <div v-if="dragging" class="drop-label" data-testid="picture-drop-label" aria-hidden="true"><Icon name="upload" :size="20" />{{ t('pp.drop') }}</div>
    </div>
    <p :id="hintId" class="hint">{{ drawings ? t('pp.hint_drawings') : t('pp.hint') }}</p>
    <p v-if="artwork && !packs.length" class="hint">{{ t('cs.no_artwork') }}</p>
    <p class="visually-hidden" role="status">{{ status }}</p>
    <input ref="fileInput" type="file" class="visually-hidden" tabindex="-1" aria-hidden="true" :accept="accept" data-testid="picture-file" @change="chosen" />
  </div>
</template>

<style scoped>
.drop {
  position: relative;
  border-radius: var(--radius-s);
  outline: 2px dashed transparent;
  outline-offset: 4px;
  transition: outline-color 0.12s, background-color 0.12s;
}
.drop.dragging {
  outline-color: var(--accent);
  background: color-mix(in srgb, var(--accent) 8%, transparent);
}
.drop-label {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  border-radius: var(--radius-s);
  background: color-mix(in srgb, var(--surface) 82%, transparent);
  color: var(--accent);
  font-weight: var(--weight-strong);
  pointer-events: none;
}
.groups {
  display: grid;
  gap: 10px;
}
.group {
  display: grid;
  gap: 6px;
}
.group-h {
  margin: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.art {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(112px, 1fr));
  gap: 8px;
}
.art-item {
  position: relative;
  display: grid;
}
.art-pick {
  display: grid;
  gap: 6px;
  padding: 6px;
  border-radius: var(--radius-s);
  border: 1px solid var(--line);
  text-align: left;
  min-width: 0;
}
.art-pick:hover {
  background: var(--surface-2);
}
.art-pick.picked {
  background: var(--accent-soft);
  border-color: var(--accent);
}
.art-add {
  border-style: dashed;
  color: var(--accent);
}
.pending {
  color: var(--ink-muted);
}
.art-thumb {
  display: grid;
  place-items: center;
  aspect-ratio: 16 / 10;
  overflow: hidden;
  border-radius: calc(var(--radius-s) - 2px);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.add-thumb {
  background: transparent;
  color: var(--accent);
}
.art-thumb img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.art-name {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.art-item .art-name {
  padding-right: 26px;
}
.art-more {
  position: absolute;
  right: 4px;
  bottom: 4px;
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  border-radius: 50%;
  color: var(--ink-muted);
}
.art-more:hover,
.art-more[aria-expanded='true'] {
  background: var(--surface-3);
  color: var(--ink);
}
.art-menu {
  position: absolute;
  z-index: 3;
  right: 4px;
  top: calc(100% - 2px);
  min-width: 150px;
  display: grid;
  padding: 4px;
  border-radius: var(--radius-s);
  border: 1px solid var(--line);
  background: var(--surface);
  box-shadow: var(--shadow, 0 6px 20px rgb(0 0 0 / 0.18));
}
.art-menu button {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 10px;
  border-radius: calc(var(--radius-s) - 2px);
  text-align: left;
  font-size: var(--t-s);
}
.art-menu button:hover,
.art-menu button:focus-visible {
  background: var(--surface-2);
}
.art-menu .danger {
  color: var(--danger);
}
.hint {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  line-height: 1.5;
  margin: 0;
}
</style>
