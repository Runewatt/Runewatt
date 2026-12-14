<script setup lang="ts">
// Settings › Zones: places beyond home (work, a school), for automations and for where people
// are. The sketch is drawn here with no map service: the page may only load images from the
// home's own server, so there are no street tiles (docs/people.md, "Zones").
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import IconPicker from '@/components/IconPicker.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { useAccounts } from '@/stores/accounts'
import { useToasts } from '@/stores/toasts'
import { t, type Key } from '@/i18n'
import { formatDistance, initials, scaleBar } from '@/dashboards/map'
import { useBusy, vBusy } from '@/composables/busy'
import {
  clampRadius,
  coordText,
  DEFAULT_RADIUS,
  draftOf,
  fields,
  fitScale,
  latOf,
  lonOf,
  MAX_NAME,
  MAX_RADIUS,
  MIN_RADIUS,
  peopleWithLocation,
  problem,
  project,
  radiusAt,
  radiusKey,
  zonesOnMap,
  type ZoneDraft,
  type ZoneItem,
} from '@/utils/zones'

const hass = useHass()
const accounts = useAccounts()
const toasts = useToasts()

const zones = ref<ZoneItem[]>([])
const loaded = ref(false)
const error = ref('')
/** The zone being edited: `id` null for a new one. */
const editing = ref<{ id: string | null; draft: ZoneDraft } | null>(null)
const saving = ref(false)
const busy = useBusy()
const tried = ref(false)
const nameInput = ref<HTMLInputElement | null>(null)

/** Members see the zones; only admins change them (the server says so too). */
const canEdit = computed(() => accounts.me?.is_admin !== false)
const imperial = computed(() => hass.config?.unit_system.length === 'mi')
const sorted = computed(() => [...zones.value].sort((a, b) => a.name.localeCompare(b.name)))

async function load() {
  if (!hass.conn) return
  try {
    zones.value = await hass.conn.sendMessagePromise<ZoneItem[]>({ type: 'zone/list' })
    error.value = ''
  } catch (e) {
    error.value = e instanceof Error ? e.message : String((e as { message?: string })?.message ?? e)
  } finally {
    loaded.value = true
  }
}
onMounted(load)

/** The zone's entity, for how many people are in it. */
const entityOf = (z: ZoneItem) => Object.values(hass.entities).find((e) => e.entity_id.startsWith('zone.') && e.attributes.id === z.id)
const peopleIn = (id: string | undefined) => {
  const n = Number(id ? hass.entities[id]?.state : NaN)
  return Number.isFinite(n) ? n : 0
}
const home = computed(() => hass.entities['zone.home'])

function focusName() {
  void nextTick(() => nameInput.value?.focus())
}
function startAdd() {
  const c = hass.config
  editing.value = {
    id: null,
    draft: { name: '', icon: '', latitude: c?.latitude !== undefined ? coordText(c.latitude) : '', longitude: c?.longitude !== undefined ? coordText(c.longitude) : '', radius: DEFAULT_RADIUS, passive: false },
  }
  tried.value = false
  focusName()
}
function startEdit(z: ZoneItem) {
  editing.value = { id: z.id, draft: draftOf(z) }
  tried.value = false
  focusName()
}

const others = computed(() => zones.value.filter((z) => z.id !== editing.value?.id).map((z) => z.name))
const issue = computed(() => (editing.value ? problem(editing.value.draft, others.value) : null))

async function save() {
  const e = editing.value
  if (!e || saving.value) return
  tried.value = true
  if (issue.value) return
  saving.value = true
  try {
    const msg = e.id ? { type: 'zone/update', zone_id: e.id, ...fields(e.draft) } : { type: 'zone/create', ...fields(e.draft) }
    const z = await hass.edit<ZoneItem>(msg)
    toasts.push(t(e.id ? 'zn.saved' : 'zn.added', { name: z?.name ?? e.draft.name.trim() }), 'success')
    editing.value = null
    await load()
  } catch {
    /* toasted */
  } finally {
    saving.value = false
  }
}

async function remove(z: ZoneItem) {
  if (!confirm(t('zn.delete_q', { name: z.name }))) return
  try {
    await hass.edit({ type: 'zone/delete', zone_id: z.id })
    if (editing.value?.id === z.id) editing.value = null
    await load()
  } catch {
    /* toasted */
  }
}

const people = computed(() => peopleWithLocation(hass.entities))
function usePerson(ev: Event) {
  const sel = ev.target as HTMLSelectElement
  const p = people.value.find((x) => x.id === sel.value)
  sel.value = ''
  if (!p || !editing.value) return
  editing.value.draft.latitude = coordText(p.lat)
  editing.value.draft.longitude = coordText(p.lon)
}

// The sketch: a square 2 × HALF wide, the zone in the middle.
const HALF = 160
const center = computed(() => {
  const d = editing.value?.draft
  if (!d) return null
  const lat = latOf(d)
  const lon = lonOf(d)
  return lat !== null && lon !== null ? { lat, lon } : null
})
/** Meters per pixel. Held while the handle is dragged, so the circle follows the pointer. */
const scale = ref(fitScale(DEFAULT_RADIUS, HALF))
const dragging = ref(false)
watch(
  () => editing.value?.draft.radius,
  (r) => {
    if (r !== undefined && !dragging.value) scale.value = fitScale(r, HALF)
  },
  { immediate: true },
)
const radiusPx = computed(() => clampRadius(editing.value?.draft.radius ?? DEFAULT_RADIUS) / scale.value)
const bar = computed(() => {
  const s = scaleBar((HALF / 2) * scale.value, imperial.value)
  return { px: s.m / scale.value, label: s.label }
})
const near = (p: { x: number; y: number }, r = 0) => Math.abs(p.x) - r < HALF * 2 && Math.abs(p.y) - r < HALF * 2
const otherZones = computed(() => {
  const c = center.value
  if (!c) return []
  const own = editing.value?.id ? entityOf({ id: editing.value.id } as ZoneItem)?.entity_id : undefined
  return zonesOnMap(hass.entities)
    .filter((z) => z.id !== own)
    .map((z) => ({ ...z, ...project(c, z, scale.value), r: z.radius / scale.value }))
    .filter((z) => near(z, z.r))
})
const peopleNear = computed(() => {
  const c = center.value
  if (!c) return []
  return people.value.map((p) => ({ ...p, ...project(c, p, scale.value) })).filter((p) => near(p))
})

const sketch = ref<SVGSVGElement | null>(null)
function dragTo(ev: PointerEvent) {
  const svg = sketch.value
  if (!svg || !editing.value) return
  const box = svg.getBoundingClientRect()
  if (!box.width || !box.height) return
  const x = ((ev.clientX - box.left) / box.width) * HALF * 2 - HALF
  const y = ((ev.clientY - box.top) / box.height) * HALF * 2 - HALF
  editing.value.draft.radius = radiusAt(x, y, scale.value)
}
function dragStart(ev: PointerEvent) {
  if (!canEdit.value) return
  dragging.value = true
  ;(ev.currentTarget as Element).setPointerCapture?.(ev.pointerId)
  ev.preventDefault()
}
function dragMove(ev: PointerEvent) {
  if (dragging.value) dragTo(ev)
}
function dragEnd() {
  if (!dragging.value) return
  dragging.value = false
  if (editing.value) scale.value = fitScale(editing.value.draft.radius, HALF)
}
function handleKey(ev: KeyboardEvent) {
  if (!editing.value) return
  const next = radiusKey(ev.key, editing.value.draft.radius)
  if (next === null) return
  ev.preventDefault()
  editing.value.draft.radius = next
}
const radiusText = (m: number) => formatDistance(m, imperial.value)
const problemKey = (p: string) => `zn.problem.${p}` as Key
</script>

<template>
  <div class="zones">
    <section class="card">
      <div class="head">
        <h2>{{ t('settings.page.zones') }}<NewPip id="zones" /></h2>
        <button v-if="canEdit && !editing" type="button" class="btn btn-primary btn-small" data-testid="zone-add" @click="startAdd"><Icon name="plus" :size="16" />{{ t('zn.add') }}</button>
      </div>
      <p class="hint">{{ t('zn.intro') }}</p>
      <p v-if="error" class="hint bad" role="alert">{{ t('zn.load_failed', { error }) }}</p>
      <ul class="list">
        <li v-if="home" data-zone="home">
          <span class="badge"><Icon name="home" :size="18" /></span>
          <div class="what">
            <span class="name">{{ home.attributes.friendly_name ?? t('zn.home') }}</span>
            <span class="sub">{{ t('zn.people', { count: peopleIn('zone.home') }) }} · {{ t('zn.radius_is', { distance: radiusText(Number(home.attributes.radius) || 0) }) }}</span>
          </div>
          <RouterLink class="btn btn-ghost btn-small" to="/settings/home">{{ t('zn.home_edit') }}</RouterLink>
        </li>
        <li v-for="z in sorted" :key="z.id" :data-zone="z.id" :class="{ on: editing?.id === z.id }">
          <span class="badge"><Icon name="map" :size="18" /></span>
          <div class="what">
            <span class="name">{{ z.name }}<span v-if="z.passive" class="tag">{{ t('zn.passive_tag') }}</span></span>
            <span class="sub">{{ t('zn.people', { count: peopleIn(entityOf(z)?.entity_id) }) }} · {{ t('zn.radius_is', { distance: radiusText(z.radius) }) }}</span>
          </div>
          <div v-if="canEdit" class="acts">
            <button type="button" class="icon-btn" :aria-label="t('zn.edit_name', { name: z.name })" data-testid="zone-edit" @click="startEdit(z)"><Icon name="edit" :size="18" /></button>
            <button v-busy="busy.is(`delete:${z.id}`)" type="button" class="icon-btn" :aria-label="t('zn.delete_name', { name: z.name })" data-testid="zone-delete" @click="busy.run(`delete:${z.id}`, () => remove(z))"><Icon name="trash" :size="18" /></button>
          </div>
        </li>
      </ul>
      <p v-if="loaded && !error && !zones.length" class="hint">{{ t('zn.none') }}</p>
      <p v-if="!canEdit" class="hint">{{ t('zn.admin_only') }}</p>
    </section>

    <section v-if="editing" class="card editor" :aria-label="editing.id ? t('zn.edit_name', { name: editing.draft.name }) : t('zn.new')" data-testid="zone-editor">
      <h2>{{ editing.id ? editing.draft.name || t('zn.new') : t('zn.new') }}</h2>
      <form class="form" novalidate @submit.prevent="save">
        <div class="fields">
          <label class="field grow">
            <span>{{ t('nd.name') }}</span>
            <input ref="nameInput" v-model="editing.draft.name" class="input" :maxlength="MAX_NAME" :placeholder="t('zn.work')" data-testid="zone-name" />
          </label>
          <label class="field">
            <span>{{ t('ce.icon') }}</span>
            <IconPicker v-model="editing.draft.icon" />
          </label>
        </div>
        <div class="fields">
          <label class="field grow">
            <span>{{ t('zn.latitude') }}</span>
            <input v-model="editing.draft.latitude" class="input" inputmode="decimal" autocomplete="off" placeholder="52.3731" data-testid="zone-lat" />
          </label>
          <label class="field grow">
            <span>{{ t('zn.longitude') }}</span>
            <input v-model="editing.draft.longitude" class="input" inputmode="decimal" autocomplete="off" placeholder="4.8922" data-testid="zone-lon" />
          </label>
          <label class="field grow">
            <span>{{ t('zn.use_person') }}</span>
            <select class="input" :disabled="!people.length" data-testid="zone-use-person" @change="usePerson">
              <option value="">{{ people.length ? t('zn.pick_person') : t('zn.no_people') }}</option>
              <option v-for="p in people" :key="p.id" :value="p.id">{{ p.name }}</option>
            </select>
          </label>
        </div>
        <div class="fields">
          <label class="field">
            <span>{{ t('zn.radius') }}</span>
            <input v-model.number="editing.draft.radius" class="input radius" type="number" :min="MIN_RADIUS" :max="MAX_RADIUS" step="1" data-testid="zone-radius" />
          </label>
          <label class="check">
            <input v-model="editing.draft.passive" type="checkbox" data-testid="zone-passive" />
            <span>{{ t('zn.passive') }}</span>
          </label>
        </div>

        <figure class="sketch-box">
          <svg
            v-if="center"
            ref="sketch"
            class="sketch"
            :viewBox="`${-HALF} ${-HALF} ${HALF * 2} ${HALF * 2}`"
            role="group"
            :aria-label="t('zn.sketch', { name: editing.draft.name || t('zn.new') })"
            @pointermove="dragMove"
            @pointerup="dragEnd"
            @pointercancel="dragEnd"
          >
            <g class="others" aria-hidden="true">
              <g v-for="z in otherZones" :key="z.id">
                <circle :cx="z.x" :cy="z.y" :r="Math.max(z.r, 3)" />
                <text :x="z.x" :y="z.y - Math.max(z.r, 3) - 4" text-anchor="middle">{{ z.name }}</text>
              </g>
            </g>
            <circle class="zone" cx="0" cy="0" :r="radiusPx" :class="{ passive: editing.draft.passive }" />
            <line class="spoke" x1="0" y1="0" :x2="radiusPx" y2="0" aria-hidden="true" />
            <circle class="center" cx="0" cy="0" r="3" aria-hidden="true" />
            <g class="people" aria-hidden="true">
              <g v-for="p in peopleNear" :key="p.id">
                <circle :cx="p.x" :cy="p.y" r="9" />
                <text :x="p.x" :y="p.y + 3.5" text-anchor="middle">{{ initials(p.name) }}</text>
              </g>
            </g>
            <circle
              class="handle"
              :class="{ dragging }"
              :cx="radiusPx"
              cy="0"
              r="9"
              role="slider"
              :tabindex="canEdit ? 0 : -1"
              :aria-label="t('zn.radius')"
              :aria-valuemin="MIN_RADIUS"
              :aria-valuemax="MAX_RADIUS"
              :aria-valuenow="editing.draft.radius"
              :aria-valuetext="radiusText(editing.draft.radius)"
              data-testid="zone-handle"
              @pointerdown="dragStart"
              @keydown="handleKey"
            />
            <g class="scale" :transform="`translate(${-HALF + 10} ${HALF - 12})`" aria-hidden="true">
              <path :d="`M0 -5V0H${bar.px}V-5`" />
              <text :x="bar.px + 6" y="0">{{ bar.label }}</text>
            </g>
          </svg>
          <p v-else class="hint empty">{{ t('zn.need_coords') }}</p>
          <figcaption class="hint">{{ t('zn.drag_hint') }} {{ t('zn.no_tiles') }}</figcaption>
        </figure>

        <p v-if="tried && issue" class="hint bad" role="alert" data-testid="zone-problem">{{ t(problemKey(issue)) }}</p>
        <div class="buttons">
          <button v-if="editing.id" v-busy="busy.is(`delete:${editing.id}`)" type="button" class="btn btn-ghost btn-danger" @click="busy.run(`delete:${editing.id}`, () => remove(zones.find((z) => z.id === editing!.id)!))">{{ t('gen.delete') }}</button>
          <span class="spacer" />
          <button type="button" class="btn btn-ghost" @click="editing = null">{{ t('gen.cancel') }}</button>
          <button v-busy="saving" type="submit" class="btn btn-primary" data-testid="zone-save">{{ t('gen.save') }}</button>
        </div>
      </form>
    </section>
  </div>
</template>

<style scoped>
.zones {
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
  min-width: 0;
}
.card h2 {
  font-size: var(--t-l);
}
.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.bad {
  color: var(--danger);
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 12px;
  padding: 10px 0;
  border-top: var(--outline);
}
.list li:first-child {
  border-top: 0;
}
.list li.on .name {
  color: var(--accent);
}
.badge {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: 50%;
  background: var(--surface-2);
  color: var(--ink-muted);
}
.what {
  display: grid;
  min-width: 0;
}
.name {
  font-weight: calc(var(--weight-label) + 50);
  overflow-wrap: anywhere;
}
.sub {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
.tag {
  margin-inline-start: 8px;
  padding: 1px 6px;
  border-radius: var(--radius-s);
  border: var(--outline);
  color: var(--ink-muted);
  font-size: var(--t-xs);
  font-weight: normal;
}
.acts {
  display: flex;
  gap: 4px;
}
.form {
  display: grid;
  gap: 14px;
}
.fields {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
}
.grow {
  flex: 1;
  min-width: 160px;
}
.radius {
  width: 9em;
}
.check {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 40px;
  flex: 1;
  min-width: 200px;
}
.sketch-box {
  margin: 0;
  display: grid;
  gap: 8px;
  justify-items: center;
}
.sketch {
  width: 100%;
  max-width: 380px;
  aspect-ratio: 1;
  border-radius: var(--radius-m);
  border: var(--outline);
  background: var(--surface-2);
  touch-action: none;
  user-select: none;
}
.empty {
  display: grid;
  place-items: center;
  width: 100%;
  max-width: 380px;
  aspect-ratio: 1;
  padding: 24px;
  text-align: center;
  border-radius: var(--radius-m);
  border: 1px dashed var(--control-line);
}
.zone {
  fill: color-mix(in srgb, var(--accent) 18%, transparent);
  stroke: var(--accent);
  stroke-width: 2;
}
.zone.passive {
  stroke-dasharray: 6 4;
}
.spoke {
  stroke: var(--accent);
  stroke-width: 1;
  stroke-dasharray: 3 3;
}
.center {
  fill: var(--accent);
}
.handle {
  fill: var(--surface);
  stroke: var(--accent);
  stroke-width: 3;
  cursor: ew-resize;
}
.handle:focus-visible,
.handle.dragging {
  stroke-width: 5;
  outline: none;
}
.others circle {
  fill: color-mix(in srgb, var(--ink-muted) 8%, transparent);
  stroke: var(--ink-muted);
  stroke-width: 1;
  stroke-dasharray: 4 3;
}
.others text,
.scale text {
  fill: var(--ink-muted);
  font-size: 11px;
}
.people circle {
  fill: var(--surface);
  stroke: var(--ink-muted);
  stroke-width: 1.5;
}
.people text {
  fill: var(--ink);
  font-size: 9px;
  font-weight: 600;
}
.scale path {
  fill: none;
  stroke: var(--ink-muted);
  stroke-width: 1.5;
}
.buttons {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}
.spacer {
  flex: 1;
}
@media (max-width: 520px) {
  .card {
    padding: 16px;
  }
}
</style>
