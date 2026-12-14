<script setup lang="ts">
import IconPicker from '@/components/IconPicker.vue'
import { computed, reactive, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import NewPip from '@/components/NewPip.vue'
import type { AreaRegistryEntry, FloorRegistryEntry, LabelRegistryEntry } from '@/ha/types'
import { areaPhotoUrl, hasPhoto, PHOTO_TYPES, shrinkPhoto } from '@/ha/areaPhotos'
import { floorGroups, labelUses, sortFloors } from '@/ha/floorsLabels'
import { LABEL_COLORS } from '@/ha/labelColors'
import { useBusy, vBusy } from '@/composables/busy'

const hass = useHass()
const toasts = useToasts()
const name = ref('')
const icon = ref('')
const floor = ref('')
const adding = ref(false)
/** Adding a floor or label, and deleting or clearing a photo, while the server answers. */
const work = useBusy()
/** Inline edits still waiting for the server, by area, floor or label id: its row shows a spinner. */
const editing = reactive(new Map<string, number>())
async function edited<T>(id: string, change: () => Promise<T>): Promise<T> {
  editing.set(id, (editing.get(id) ?? 0) + 1)
  try {
    return await change()
  } finally {
    const n = (editing.get(id) ?? 1) - 1
    if (n) editing.set(id, n)
    else editing.delete(id)
  }
}

const counts = computed(() => {
  const n: Record<string, number> = {}
  for (const e of hass.registry) if (e.area_id && !e.disabled_by) n[e.area_id] = (n[e.area_id] ?? 0) + 1
  return n
})
/** What the Entities page lists for each area: its own and its devices' entities. */
const shown = (id: string) => hass.areaGroups.groups.get(id)?.length ?? 0
const groups = computed(() => floorGroups(hass.areas, hass.floors))
const floors = computed(() => sortFloors(hass.floors))

async function add() {
  if (!name.value.trim() || adding.value) return
  adding.value = true
  try {
    await hass.edit({
      type: 'config/area_registry/create',
      name: name.value.trim(),
      ...(icon.value.trim() ? { icon: icon.value.trim() } : {}),
      ...(floor.value ? { floor_id: floor.value } : {}),
    })
    toasts.push(t('ar.added', { name: name.value.trim() }), 'success')
    name.value = ''
    icon.value = ''
  } catch {
    /* toasted */
  } finally {
    adding.value = false
  }
}

async function rename(a: AreaRegistryEntry, ev: Event) {
  const input = ev.target as HTMLInputElement
  const next = input.value.trim()
  if (next === a.name) return
  if (!next) {
    input.value = a.name
    return
  }
  try {
    await edited(a.area_id, () => hass.edit({ type: 'config/area_registry/update', area_id: a.area_id, name: next }))
  } catch {
    input.value = a.name
  }
}

async function setFloor(a: AreaRegistryEntry, value: string) {
  if (value === (a.floor_id ?? '')) return
  await edited(a.area_id, () => hass.edit({ type: 'config/area_registry/update', area_id: a.area_id, floor_id: value || null })).catch(() => {})
}

async function setIcon(a: AreaRegistryEntry, value: string) {
  const next = value.trim()
  if (next === (a.icon ?? '')) return
  await edited(a.area_id, () => hass.edit({ type: 'config/area_registry/update', area_id: a.area_id, icon: next || null })).catch(() => {})
}

const picking = ref<AreaRegistryEntry | null>(null)
const busy = ref<string | null>(null)
const filePick = ref<HTMLInputElement | null>(null)

function pickPhoto(a: AreaRegistryEntry) {
  if (busy.value) return
  picking.value = a
  filePick.value?.click()
}

async function photoPicked(ev: Event) {
  const input = ev.target as HTMLInputElement
  const file = input.files?.[0]
  const a = picking.value
  input.value = ''
  if (!file || !a || busy.value) return
  busy.value = a.area_id
  try {
    let data: string
    try {
      data = await shrinkPhoto(file)
    } catch {
      toasts.push(t('ar.photo_failed'), 'error')
      return
    }
    await hass.edit({ type: 'runewatt/areas/set_photo', area_id: a.area_id, data }).catch(() => {})
  } finally {
    busy.value = null
  }
}

async function clearPhoto(a: AreaRegistryEntry) {
  await hass.edit({ type: 'runewatt/areas/clear_photo', area_id: a.area_id }).catch(() => {})
}

async function remove(a: AreaRegistryEntry) {
  const n = counts.value[a.area_id] ?? 0
  const ask = t('ar.delete_q', { name: a.name })
  if (!confirm(n ? `${ask} ${t('ar.orphans', { count: n })}` : ask)) return
  await hass.edit({ type: 'config/area_registry/delete', area_id: a.area_id }).catch(() => {})
}

// ---- floors ----
const floorName = ref('')
const floorLevel = ref<string | number>('')
const levelOf = (v: string | number) => (String(v).trim() === '' ? null : Number(v))
const levelOk = (v: string | number) => String(v).trim() === '' || (Number.isInteger(Number(v)) && Math.abs(Number(v)) <= 1000)

async function addFloor() {
  const n = floorName.value.trim()
  if (!n || !levelOk(floorLevel.value)) return
  try {
    await hass.edit({ type: 'config/floor_registry/create', name: n, level: levelOf(floorLevel.value) })
    toasts.push(t('ar.added', { name: n }), 'success')
    floorName.value = ''
    floorLevel.value = ''
  } catch {
    /* toasted */
  }
}

async function renameFloor(f: FloorRegistryEntry, ev: Event) {
  const input = ev.target as HTMLInputElement
  const next = input.value.trim()
  if (next === f.name) return
  if (!next) {
    input.value = f.name
    return
  }
  await edited(f.floor_id, () => hass.edit({ type: 'config/floor_registry/update', floor_id: f.floor_id, name: next })).catch(() => (input.value = f.name))
}

async function setLevel(f: FloorRegistryEntry, ev: Event) {
  const input = ev.target as HTMLInputElement
  if (!levelOk(input.value)) {
    input.value = f.level == null ? '' : String(f.level)
    return
  }
  const next = levelOf(input.value)
  if (next === (f.level ?? null)) return
  await edited(f.floor_id, () => hass.edit({ type: 'config/floor_registry/update', floor_id: f.floor_id, level: next })).catch(() => {})
}

async function removeFloor(f: FloorRegistryEntry) {
  const n = hass.areas.filter((a) => a.floor_id === f.floor_id).length
  const ask = t('fl.delete_q', { name: f.name })
  if (!confirm(n ? `${ask} ${t('fl.orphans', { count: n })}` : ask)) return
  await hass.edit({ type: 'config/floor_registry/delete', floor_id: f.floor_id }).catch(() => {})
}

// ---- labels ----
const labelName = ref('')
const labelColor = ref('')
const labels = computed(() => [...hass.labels].sort((a, b) => a.name.localeCompare(b.name)))
const uses = (l: LabelRegistryEntry) => labelUses(l.label_id, hass.registry, hass.devices, hass.areas)

async function addLabel() {
  const n = labelName.value.trim()
  if (!n) return
  try {
    await hass.edit({ type: 'config/label_registry/create', name: n, ...(labelColor.value ? { color: labelColor.value } : {}) })
    toasts.push(t('ar.added', { name: n }), 'success')
    labelName.value = ''
  } catch {
    /* toasted */
  }
}

async function renameLabel(l: LabelRegistryEntry, ev: Event) {
  const input = ev.target as HTMLInputElement
  const next = input.value.trim()
  if (next === l.name) return
  if (!next) {
    input.value = l.name
    return
  }
  await edited(l.label_id, () => hass.edit({ type: 'config/label_registry/update', label_id: l.label_id, name: next })).catch(() => (input.value = l.name))
}

async function setColor(l: LabelRegistryEntry, color: string) {
  if (color === (l.color ?? '')) return
  await edited(l.label_id, () => hass.edit({ type: 'config/label_registry/update', label_id: l.label_id, color: color || null })).catch(() => {})
}

async function removeLabel(l: LabelRegistryEntry) {
  const n = uses(l)
  const ask = t('lb.delete_q', { name: l.name })
  if (!confirm(n ? `${ask} ${t('lb.orphans', { count: n })}` : ask)) return
  await hass.edit({ type: 'config/label_registry/delete', label_id: l.label_id }).catch(() => {})
}
</script>

<template>
  <div class="areas">
    <section class="card" :aria-label="t('ar.add_h')">
      <h2>{{ t('ar.add_h') }}</h2>
      <form class="add" @submit.prevent="add">
        <label class="field grow">
          <span>{{ t('nd.name') }}</span>
          <input v-model="name" class="input" maxlength="255" :placeholder="t('ar.kitchen')" data-testid="area-name" />
        </label>
        <label class="field">
          <span>{{ t('ce.icon') }}</span>
          <IconPicker v-model="icon" />
        </label>
        <label v-if="floors.length" class="field">
          <span>{{ t('fl.floor') }}</span>
          <select v-model="floor" class="input" data-testid="area-floor-new">
            <option value="">{{ t('fl.none') }}</option>
            <option v-for="f in floors" :key="f.floor_id" :value="f.floor_id">{{ f.name }}</option>
          </select>
        </label>
        <button v-busy="adding" type="submit" class="btn btn-primary" :disabled="!name.trim() && !adding" data-testid="area-add"><Icon name="plus" :size="18" />{{ t('ed.add') }}</button>
      </form>
    </section>

    <section class="card">
      <h2>{{ t('settings.page.areas') }}<NewPip id="area-entities" /><NewPip id="area-photos" /></h2>
      <p v-if="!hass.areas.length" class="hint">{{ t('ar.none') }}</p>
      <template v-for="g in groups" :key="g.floor?.floor_id ?? ''">
        <h3 v-if="floors.length" class="floor-h" :data-floor="g.floor?.floor_id ?? ''">{{ g.floor ? g.floor.name : t('fl.no_floor') }}</h3>
        <p v-if="floors.length && !g.areas.length" class="hint">{{ t('fl.empty') }}</p>
        <ul v-if="g.areas.length" class="list">
          <li v-for="a in g.areas" :key="a.area_id" :data-area="a.area_id">
            <IconPicker compact :model-value="a.icon" :label="t('ar.icon_of', { name: a.name })" @update:model-value="setIcon(a, $event)" />
            <div class="photo">
              <button
                type="button"
                class="thumb"
                :class="{ empty: !hasPhoto(a) }"
                :aria-label="t(hasPhoto(a) ? 'ar.photo_change' : 'ar.photo_add', { name: a.name })"
                v-busy="busy === a.area_id"
                data-testid="area-photo"
                @click="pickPhoto(a)"
              >
                <img v-if="areaPhotoUrl(a)" :src="areaPhotoUrl(a)!" alt="" />
                <Icon v-else name="image" :size="18" />
              </button>
              <button
                v-if="hasPhoto(a)"
                v-busy="work.is(`unphoto:${a.area_id}`)"
                type="button"
                class="unphoto"
                :aria-label="t('ar.photo_remove', { name: a.name })"
                data-testid="area-photo-remove"
                @click="work.run(`unphoto:${a.area_id}`, () => clearPhoto(a))"
              >
                <Icon name="close" :size="12" />
              </button>
            </div>
            <div class="what">
              <label class="field">
                <span class="visually-hidden">{{ t('ar.name_of', { name: a.name }) }}</span>
                <input class="input name" :value="a.name" maxlength="255" :aria-busy="editing.has(a.area_id) || undefined" @change="rename(a, $event)" @keydown.enter="($event.target as HTMLInputElement).blur()" />
              </label>
              <div class="sub">
                <RouterLink class="count" :to="{ path: '/entities', query: { area: a.area_id } }">{{ t('sc.entities', { count: shown(a.area_id) }) }}</RouterLink>
                <span class="busy-spinner" :class="{ on: editing.has(a.area_id) }" aria-hidden="true" />
                <select
                  v-if="floors.length"
                  class="input on-floor"
                  :value="a.floor_id ?? ''"
                  :aria-label="t('fl.floor_of', { name: a.name })"
                  data-testid="area-floor"
                  @change="setFloor(a, ($event.target as HTMLSelectElement).value)"
                >
                  <option value="">{{ t('fl.none') }}</option>
                  <option v-for="f in floors" :key="f.floor_id" :value="f.floor_id">{{ f.name }}</option>
                </select>
              </div>
            </div>
            <button v-busy="work.is(`delete:${a.area_id}`)" type="button" class="icon-btn" :aria-label="t('ar.delete_name', { name: a.name })" @click="work.run(`delete:${a.area_id}`, () => remove(a))"><Icon name="trash" :size="18" /></button>
          </li>
        </ul>
      </template>
      <p class="hint">{{ t('ar.where') }} {{ t('ar.photo_hint') }}</p>
      <input ref="filePick" type="file" class="visually-hidden" :accept="PHOTO_TYPES" tabindex="-1" aria-hidden="true" @change="photoPicked" />
    </section>

    <section id="floors" class="card" :aria-label="t('fl.title')">
      <h2>{{ t('fl.title') }}<NewPip id="floors-labels" /></h2>
      <p class="hint">{{ t('fl.hint') }}</p>
      <ul v-if="floors.length" class="list">
        <li v-for="f in floors" :key="f.floor_id" class="row" :data-floor="f.floor_id">
          <label class="field what">
            <span class="visually-hidden">{{ t('ar.name_of', { name: f.name }) }}</span>
            <input class="input name" :value="f.name" maxlength="255" :aria-busy="editing.has(f.floor_id) || undefined" @change="renameFloor(f, $event)" @keydown.enter="($event.target as HTMLInputElement).blur()" />
            <span class="busy-spinner" :class="{ on: editing.has(f.floor_id) }" aria-hidden="true" />
          </label>
          <label class="field level">
            <span class="visually-hidden">{{ t('fl.level_of', { name: f.name }) }}</span>
            <input class="input" type="number" step="1" min="-1000" max="1000" :value="f.level ?? ''" :placeholder="t('fl.level')" @change="setLevel(f, $event)" />
          </label>
          <button v-busy="work.is(`delete:${f.floor_id}`)" type="button" class="icon-btn" :aria-label="t('ar.delete_name', { name: f.name })" @click="work.run(`delete:${f.floor_id}`, () => removeFloor(f))"><Icon name="trash" :size="18" /></button>
        </li>
      </ul>
      <form class="add" @submit.prevent="work.run('add-floor', addFloor)">
        <label class="field grow">
          <span>{{ t('nd.name') }}</span>
          <input v-model="floorName" class="input" maxlength="255" :placeholder="t('fl.upstairs')" data-testid="floor-name" />
        </label>
        <label class="field level">
          <span>{{ t('fl.level') }}</span>
          <input v-model="floorLevel" class="input" type="number" step="1" min="-1000" max="1000" placeholder="0" data-testid="floor-level" />
        </label>
        <button v-busy="work.is('add-floor')" type="submit" class="btn" :disabled="(!floorName.trim() || !levelOk(floorLevel)) && !work.is('add-floor')" data-testid="floor-add"><Icon name="plus" :size="18" />{{ t('fl.add') }}</button>
      </form>
    </section>

    <section id="labels" class="card" :aria-label="t('lb.labels')">
      <h2>{{ t('lb.labels') }}<NewPip id="floors-labels" /></h2>
      <p class="hint">{{ t('lb.hint') }}</p>
      <ul v-if="labels.length" class="list">
        <li v-for="l in labels" :key="l.label_id" class="row" :data-label="l.label_id">
          <span class="dot" :style="l.color ? { background: l.color } : undefined" aria-hidden="true"></span>
          <div class="what">
            <label class="field">
              <span class="visually-hidden">{{ t('ar.name_of', { name: l.name }) }}</span>
              <input class="input name" :value="l.name" maxlength="255" :aria-busy="editing.has(l.label_id) || undefined" @change="renameLabel(l, $event)" @keydown.enter="($event.target as HTMLInputElement).blur()" />
            </label>
            <div class="sub">
              <span class="count">{{ t('lb.uses', { count: uses(l) }) }}</span>
              <span class="busy-spinner" :class="{ on: editing.has(l.label_id) }" aria-hidden="true" />
              <select class="input on-floor" :value="l.color ?? ''" :aria-label="t('lb.color_of', { name: l.name })" @change="setColor(l, ($event.target as HTMLSelectElement).value)">
                <option value="">{{ t('lb.no_color') }}</option>
                <option v-for="c in LABEL_COLORS" :key="c.value" :value="c.value">{{ t(c.label) }}</option>
              </select>
            </div>
          </div>
          <button v-busy="work.is(`delete:${l.label_id}`)" type="button" class="icon-btn" :aria-label="t('ar.delete_name', { name: l.name })" @click="work.run(`delete:${l.label_id}`, () => removeLabel(l))"><Icon name="trash" :size="18" /></button>
        </li>
      </ul>
      <form class="add" @submit.prevent="work.run('add-label', addLabel)">
        <label class="field grow">
          <span>{{ t('nd.name') }}</span>
          <input v-model="labelName" class="input" maxlength="255" :placeholder="t('lb.example')" data-testid="label-name" />
        </label>
        <label class="field">
          <span>{{ t('lb.color') }}</span>
          <select v-model="labelColor" class="input">
            <option value="">{{ t('lb.no_color') }}</option>
            <option v-for="c in LABEL_COLORS" :key="c.value" :value="c.value">{{ t(c.label) }}</option>
          </select>
        </label>
        <button v-busy="work.is('add-label')" type="submit" class="btn" :disabled="!labelName.trim() && !work.is('add-label')" data-testid="label-create"><Icon name="plus" :size="18" />{{ t('lb.create') }}</button>
      </form>
    </section>
  </div>
</template>

<style scoped>
.areas {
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
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.add {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
}
.grow {
  flex: 1;
  min-width: 180px;
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: grid;
  grid-template-columns: auto auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 12px;
  padding: 10px 0;
  border-top: var(--outline);
}
.list li:first-child {
  border-top: 0;
}
.what {
  display: grid;
  gap: 0;
  min-width: 0;
}
/* The name reads as a title until it's hovered or edited. */
.what .name {
  min-height: 36px;
  background: transparent;
  border-color: transparent;
  font-weight: calc(var(--weight-label) + 50);
  padding-inline: 8px;
  width: 100%;
  min-width: 0;
}
.what .name:hover {
  border-color: var(--control-line);
}
.what .name:focus {
  background: var(--surface-2);
  border-color: var(--accent);
}
.what .count {
  justify-self: start;
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
  text-decoration: none;
}
.what .count:hover {
  color: var(--ink);
  text-decoration: underline;
}
.floor-h {
  margin-top: 8px;
  font-size: var(--t-m);
  color: var(--ink-muted);
}
.sub {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px 12px;
  padding-inline: 8px;
}
.on-floor {
  width: auto;
  min-height: 32px;
  padding-block: 2px;
  font-size: var(--t-s);
}
.list li.row {
  grid-template-columns: minmax(0, 1fr) auto auto;
}
/* A floor row has no line under its name: its spinner sits at the end of the name field. */
.list li.row > .what {
  position: relative;
}
.list li.row > .what > .busy-spinner {
  position: absolute;
  inset-inline-end: 8px;
  top: 50%;
  margin-top: -0.5em;
  pointer-events: none;
}
.list li.row:has(.dot) {
  grid-template-columns: auto minmax(0, 1fr) auto;
}
.level {
  width: 7em;
}
.dot {
  width: 14px;
  height: 14px;
  border-radius: var(--radius-dot);
  background: var(--ink-muted);
}
.photo {
  position: relative;
}
.thumb {
  display: grid;
  place-items: center;
  width: 56px;
  height: 40px;
  padding: 0;
  overflow: hidden;
  border-radius: var(--radius-s);
  border: var(--outline);
  background: var(--surface-2);
  color: var(--ink-muted);
  cursor: pointer;
}
.thumb.empty {
  border-style: dashed;
  border-color: var(--control-line);
}
.thumb:hover {
  color: var(--ink);
}
.thumb img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.unphoto {
  position: absolute;
  top: -6px;
  right: -6px;
  display: grid;
  place-items: center;
  width: 20px;
  height: 20px;
  padding: 0;
  border-radius: 50%;
  border: var(--outline);
  background: var(--surface);
  color: var(--ink);
  cursor: pointer;
}
</style>
