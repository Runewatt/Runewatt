<script setup lang="ts">
// The card editor's part for a floor plan (CardSheet.vue): its picture, its floor, and the plan
// itself, where devices and rooms are placed. A device is added from the list below the plan (its
// Add button puts it in the middle; it can also be dragged onto the plan) and then dragged, or
// moved with the arrow keys (Shift for bigger steps); Delete takes it off. A room starts as a
// square, and its corners move the same way; Add corner splits the edge after the chosen one.
// Positions are kept as fractions of the picture (floorplan.ts), so the plan fits any card size.
import { computed, defineAsyncComponent, nextTick, ref, useId } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import IconPicker from '@/components/IconPicker.vue'
import { useHass } from '@/stores/hass'
import { sortFloors } from '@/ha/floorsLabels'
import { entityName } from '@/utils/entity'
import { t } from '@/i18n'
import { markSeen } from '@/news'
import PicturePicker from './PicturePicker.vue'
import TapFields from './TapFields.vue'
import { addCorner as splitWall, dropCorner } from './plan3d/planner'
import { useDashboards } from './store'
import type { Card, PlanItem, PlanRoom } from './types'
import {
  MAX_ITEM_LABEL_LEN,
  MAX_PLAN_ITEMS,
  MAX_PLAN_ROOMS,
  MAX_ROOM_POINTS,
  arrowStep,
  centroid,
  frac,
  itemLook,
  layoutRooms,
  outline,
  placeable,
  pointAt,
  squareAround,
  svgPoints,
} from './floorplan'

// The full-screen planner brings three.js with it, so it's loaded when it's opened.
const FloorPlanner = defineAsyncComponent(() => import('./plan3d/FloorPlanner.vue'))

const props = defineProps<{ card: Card }>()
const hass = useHass()
const dashboards = useDashboards()
const opt = computed(() => (props.card.options ??= {}))
const items = computed(() => (opt.value.items ??= []))
const rooms = computed(() => (opt.value.rooms ??= []))
const hintId = useId()
const roomsId = useId()

// ---- the picture and the floor ----

function setPicture(asset: string | null) {
  if (asset) opt.value.asset = asset
  else delete opt.value.asset
}
const src = computed(() => {
  const url = opt.value.asset ? dashboards.resolveAsset(opt.value.asset) : null
  return url && url.startsWith('blob:') ? url : null
})
const ratio = ref(4 / 3)
function loaded(ev: Event) {
  const img = ev.target as HTMLImageElement
  if (img.naturalWidth && img.naturalHeight) ratio.value = img.naturalWidth / img.naturalHeight
}
const floors = computed(() => sortFloors(hass.floors))
function setFloor(id: string) {
  if (id) opt.value.floor = id
  else delete opt.value.floor
}
function setImage(kind: string) {
  if (kind === 'drawing') opt.value.image = 'drawing'
  else delete opt.value.image
}

const planning = ref(false)
function openPlanner() {
  planning.value = true
  markSeen('floor-plans-3d')
}
function set3d(on: boolean) {
  if (on) opt.value.in_3d = true
  else delete opt.value.in_3d
}

// ---- devices ----

const areaOf = computed(() => {
  const m = new Map<string, string>()
  for (const [area, list] of hass.areaGroups.groups) for (const e of list) m.set(e.entity_id, area)
  return m
})
const floorAreas = computed(() => (opt.value.floor ? new Set(hass.areas.filter((a) => a.floor_id === opt.value.floor).map((a) => a.area_id)) : null))
const query = ref('')
const palette = computed(() => {
  const placed = new Set(items.value.map((i) => i.entity))
  const q = query.value.trim().toLowerCase()
  return placeable(hass.entityList, (id) => areaOf.value.get(id), floorAreas.value)
    .filter((e) => !placed.has(e.entity_id))
    .filter((e) => !q || e.entity_id.includes(q) || entityName(e).toLowerCase().includes(q))
    .slice(0, 30)
})
const full = computed(() => items.value.length >= MAX_PLAN_ITEMS)

const sel = ref<number | null>(null)
const selRoom = ref<number | null>(null)
const selected = computed(() => (sel.value === null ? null : (items.value[sel.value] ?? null)))
const pinEls = new Map<number, HTMLElement>()
const cornerEls = new Map<number, HTMLElement>()
const status = ref('')

const nameOf = (item: PlanItem) => {
  const e = hass.entities[item.entity]
  return item.label || (e ? entityName(e) : item.entity)
}
const pct = (n: number) => Math.round(n * 100)

async function add(entity: string, at: [number, number] = [0.5, 0.5]) {
  if (full.value) return
  // Several added in the middle in a row step aside, so none hides another.
  let [x, y] = at
  while (items.value.some((i) => Math.abs(i.x - x) < 0.005 && Math.abs(i.y - y) < 0.005)) [x, y] = [frac(x + 0.04), frac(y + 0.04)]
  items.value.push({ entity, x: frac(x), y: frac(y) })
  sel.value = items.value.length - 1
  selRoom.value = null
  const item = items.value[sel.value]!
  status.value = t('fp.placed', { name: nameOf(item), x: pct(item.x), y: pct(item.y) })
  await nextTick()
  pinEls.get(sel.value)?.focus()
}

async function removeItem(i: number) {
  const item = items.value[i]
  if (!item) return
  items.value.splice(i, 1)
  status.value = t('fp.removed', { name: nameOf(item) })
  sel.value = null
  await nextTick()
  const next = pinEls.get(Math.min(i, items.value.length - 1))
  if (next) next.focus()
}

function move(item: { x: number; y: number }, dx: number, dy: number) {
  item.x = frac(item.x + dx)
  item.y = frac(item.y + dy)
}

function pinKey(e: KeyboardEvent, i: number) {
  const item = items.value[i]
  if (!item) return
  if (e.key === 'Delete' || e.key === 'Backspace') {
    e.preventDefault()
    void removeItem(i)
    return
  }
  const step = arrowStep(e.key, e.shiftKey)
  if (!step) return
  e.preventDefault()
  sel.value = i
  move(item, step[0], step[1])
  status.value = t('fp.at', { x: pct(item.x), y: pct(item.y) })
}

// ---- dragging on the plan ----

const stage = ref<HTMLElement | null>(null)
type Drag = { kind: 'item'; i: number } | { kind: 'corner'; room: number; corner: number }
let drag: Drag | null = null
function here(e: { clientX: number; clientY: number }): [number, number] {
  return stage.value ? pointAt(stage.value.getBoundingClientRect(), e.clientX, e.clientY) : [0.5, 0.5]
}
function grab(e: PointerEvent, d: Drag) {
  if (e.button !== 0) return
  drag = d
  if (d.kind === 'item') {
    sel.value = d.i
    selRoom.value = null
  }
  ;(e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId)
}
function drag_(e: PointerEvent) {
  if (!drag) return
  const [x, y] = here(e)
  if (drag.kind === 'item') {
    const item = items.value[drag.i]
    if (item) [item.x, item.y] = [x, y]
  } else {
    const pts = rooms.value[drag.room]?.points
    if (pts?.[drag.corner]) pts[drag.corner] = [x, y]
  }
}
function drop_() {
  drag = null
}

/** A device dragged from the list onto the plan. */
const ENTITY_TYPE = 'application/x-runewatt-entity'
function paletteDrag(e: DragEvent, entity: string) {
  e.dataTransfer?.setData(ENTITY_TYPE, entity)
  e.dataTransfer?.setData('text/plain', entity)
  if (e.dataTransfer) e.dataTransfer.effectAllowed = 'copy'
}
function stageOver(e: DragEvent) {
  if (![...(e.dataTransfer?.types ?? [])].includes(ENTITY_TYPE)) return
  e.preventDefault()
  if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy'
}
function stageDrop(e: DragEvent) {
  const entity = e.dataTransfer?.getData(ENTITY_TYPE)
  if (!entity || !hass.entities[entity]) return
  e.preventDefault()
  void add(entity, here(e))
}

// ---- rooms ----

const roomName = (r: PlanRoom) => hass.areas.find((a) => a.area_id === r.area)?.name ?? r.area
const unusedArea = () => {
  const used = new Set(rooms.value.map((r) => r.area))
  const pool = floorAreas.value ? hass.areas.filter((a) => floorAreas.value!.has(a.area_id)) : hass.areas
  return (pool.find((a) => !used.has(a.area_id)) ?? hass.areas.find((a) => !used.has(a.area_id)) ?? hass.areas[0])?.area_id
}
function addRoom() {
  const area = unusedArea()
  if (!area || rooms.value.length >= MAX_PLAN_ROOMS) return
  // Each new room a little further along, so they don't start on top of one another.
  const n = rooms.value.length
  rooms.value.push({ area, points: squareAround(0.3 + 0.15 * (n % 4), 0.3 + 0.2 * (Math.floor(n / 4) % 3)) })
  selRoom.value = rooms.value.length - 1
  sel.value = null
  status.value = t('fp.room_added', { name: roomName(rooms.value[selRoom.value]!) })
}
/** A room for each of the floor's areas (or the home's), in rows, to start a plan from. */
function layOut() {
  const pool = floorAreas.value ? hass.areas.filter((a) => floorAreas.value!.has(a.area_id)) : hass.areas
  const made = layoutRooms(pool.map((a) => a.area_id))
  if (!made.length) return
  rooms.value.splice(0, rooms.value.length, ...made)
  selRoom.value = null
  status.value = t('fp.laid_out', { n: made.length })
}
function removeRoom(i: number) {
  const r = rooms.value[i]
  if (!r) return
  rooms.value.splice(i, 1)
  if (selRoom.value === i) selRoom.value = null
  else if (selRoom.value !== null && selRoom.value > i) selRoom.value--
  status.value = t('fp.removed', { name: roomName(r) })
}
function setTint(r: PlanRoom, tint: string) {
  if (tint === 'lights') delete r.tint
  else r.tint = tint as PlanRoom['tint']
}
const corner = ref(0)
async function addCorner(i: number) {
  const r = rooms.value[i]
  if (!r || r.points.length >= MAX_ROOM_POINTS) return
  selRoom.value = i
  sel.value = null
  const at = Math.min(corner.value, r.points.length - 1)
  splitWall(r, at)
  corner.value = at + 1
  status.value = t('fp.corners', { name: roomName(r), n: r.points.length })
  await nextTick()
  cornerEls.get(corner.value)?.focus()
}
function cornerKey(e: KeyboardEvent, room: number, c: number) {
  const r = rooms.value[room]
  const pt = r?.points[c]
  if (!r || !pt) return
  corner.value = c
  if ((e.key === 'Delete' || e.key === 'Backspace') && r.points.length > 3) {
    e.preventDefault()
    dropCorner(r, c)
    corner.value = Math.max(0, c - 1)
    status.value = t('fp.corners', { name: roomName(r), n: r.points.length })
    void nextTick(() => cornerEls.get(corner.value)?.focus())
    return
  }
  const step = arrowStep(e.key, e.shiftKey)
  if (!step) return
  e.preventDefault()
  r.points[c] = [frac(pt[0] + step[0]), frac(pt[1] + step[1])]
  status.value = t('fp.at', { x: pct(r.points[c]![0]), y: pct(r.points[c]![1]) })
}
function keepEl(map: Map<number, HTMLElement>, i: number, el: unknown) {
  if (el instanceof HTMLElement) map.set(i, el)
  else map.delete(i)
}

// ---- the chosen device's own fields ----

function setLabel(item: PlanItem, v: string) {
  const s = v.replace(/\s+/g, ' ').trimStart().slice(0, MAX_ITEM_LABEL_LEN)
  if (s.trim()) item.label = s
  else delete item.label
}
function setShow(item: PlanItem, v: string) {
  if (v) item.show = v as PlanItem['show']
  else delete item.show
}
function setIcon(item: PlanItem, v: string) {
  if (v) item.icon = v
  else delete item.icon
}
</script>

<template>
  <div class="fp-fields">
    <PicturePicker :model-value="opt.asset" drawings :none-label="t('fp.no_picture_pick')" @pick="setPicture" />
    <div class="row2">
      <label class="field">
        <span>{{ t('fp.floor') }}</span>
        <select :value="opt.floor ?? ''" class="input" data-testid="plan-floor" @change="setFloor(($event.target as HTMLSelectElement).value)">
          <option value="">{{ t('fp.no_floor') }}</option>
          <option v-for="f in floors" :key="f.floor_id" :value="f.floor_id">{{ f.name }}</option>
        </select>
      </label>
      <label class="field">
        <span>{{ t('fp.picture_kind') }}</span>
        <select :value="opt.image ?? 'photo'" class="input" @change="setImage(($event.target as HTMLSelectElement).value)">
          <option value="photo">{{ t('fp.kind_photo') }}</option>
          <option value="drawing">{{ t('fp.kind_drawing') }}</option>
        </select>
      </label>
    </div>

    <section class="box planning">
      <div><button type="button" class="btn btn-primary" data-testid="plan-open" @click="openPlanner"><Icon name="floorplan" :size="16" /> {{ t('fpl.open') }}</button><NewPip id="floor-plans-3d" /></div>
      <p class="hint">{{ t('fpl.open_hint') }}</p>
      <label class="check"><input type="checkbox" :checked="!!opt.in_3d" data-testid="plan-3d-default" @change="set3d(($event.target as HTMLInputElement).checked)" /> <span>{{ t('fpl.starts_3d') }}</span></label>
    </section>
    <FloorPlanner v-if="planning" :card="card" :src="src" :ratio="ratio" @close="planning = false" />

    <div class="field">
      <span>{{ t('fp.plan') }}</span>
      <p :id="hintId" class="hint">{{ t('fp.edit_hint') }}</p>
      <div
        ref="stage"
        class="stage"
        :class="{ blank: !src, drawing: opt.image === 'drawing' }"
        :style="{ '--ar': ratio }"
        data-testid="plan-stage"
        @pointermove="drag_"
        @pointerup="drop_"
        @pointercancel="drop_"
        @dragover="stageOver"
        @drop="stageDrop"
      >
        <img v-if="src" class="picture" :src="src" alt="" draggable="false" @load="loaded" />
        <svg class="rooms" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
          <polygon v-for="(r, i) in rooms" :key="i" :points="svgPoints(outline(r, ratio).points)" class="room" :class="{ on: selRoom === i }" />
        </svg>
        <span v-for="(r, i) in rooms" :key="`n${i}`" class="room-name" :style="{ left: `${centroid(r.points)[0] * 100}%`, top: `${centroid(r.points)[1] * 100}%` }" aria-hidden="true">{{ roomName(r) }}</span>
        <template v-if="selRoom !== null && rooms[selRoom]">
          <button
            v-for="(pt, c) in rooms[selRoom]!.points"
            :key="`c${c}`"
            :ref="(el) => keepEl(cornerEls, c, el)"
            type="button"
            class="corner"
            :class="{ on: corner === c }"
            :style="{ left: `${pt[0] * 100}%`, top: `${pt[1] * 100}%` }"
            :aria-label="t('fp.corner', { n: c + 1, count: rooms[selRoom]!.points.length, name: roomName(rooms[selRoom]!) })"
            :aria-describedby="hintId"
            @focus="corner = c"
            @pointerdown="grab($event, { kind: 'corner', room: selRoom!, corner: c })"
            @keydown="cornerKey($event, selRoom!, c)"
          ></button>
        </template>
        <button
          v-for="(item, i) in items"
          :key="`p${i}`"
          :ref="(el) => keepEl(pinEls, i, el)"
          type="button"
          class="pin"
          :class="{ on: sel === i }"
          :style="{ left: `${item.x * 100}%`, top: `${item.y * 100}%` }"
          :aria-pressed="sel === i"
          :aria-label="t('fp.pin', { name: nameOf(item), x: pct(item.x), y: pct(item.y) })"
          :aria-describedby="hintId"
          data-testid="plan-pin"
          @click="sel = i; selRoom = null"
          @pointerdown="grab($event, { kind: 'item', i })"
          @keydown="pinKey($event, i)"
        >
          <Icon :name="itemLook(hass.entities[item.entity], item.icon).icon" :size="16" />
        </button>
      </div>
      <p class="visually-hidden" role="status" aria-live="polite">{{ status }}</p>
    </div>

    <section v-if="selected && sel !== null" class="box" data-testid="plan-item">
      <div class="box-head">
        <strong>{{ nameOf(selected) }}</strong>
        <button type="button" class="btn btn-small btn-ghost" @click="removeItem(sel)"><Icon name="trash" :size="15" /> {{ t('fp.take_off') }}</button>
      </div>
      <div class="row2">
        <label class="field">
          <span>{{ t('fp.label') }}</span>
          <input :value="selected.label ?? ''" class="input" :maxlength="MAX_ITEM_LABEL_LEN" :placeholder="hass.entities[selected.entity] ? entityName(hass.entities[selected.entity]!) : selected.entity" @input="setLabel(selected, ($event.target as HTMLInputElement).value)" />
        </label>
        <label class="field">
          <span>{{ t('fp.show') }}</span>
          <select :value="selected.show ?? ''" class="input" @change="setShow(selected, ($event.target as HTMLSelectElement).value)">
            <option value="">{{ t('ce.automatic') }}</option>
            <option value="icon">{{ t('fp.show_icon') }}</option>
            <option value="name">{{ t('fp.show_name') }}</option>
            <option value="state">{{ t('fp.show_state') }}</option>
          </select>
        </label>
      </div>
      <label class="field">
        <span>{{ t('ce.icon') }}</span>
        <IconPicker :model-value="selected.icon" @update:model-value="setIcon(selected, $event)" />
      </label>
      <TapFields :target="selected" />
    </section>

    <section class="box">
      <div class="box-head">
        <strong>{{ t('fp.add_devices') }}</strong>
        <span class="count">{{ t('fp.count', { n: items.length, max: MAX_PLAN_ITEMS }) }}</span>
      </div>
      <input v-model="query" class="input" type="search" :placeholder="t('fp.find')" :aria-label="t('fp.find')" />
      <ul class="palette" data-testid="plan-palette">
        <li v-for="e in palette" :key="e.entity_id" draggable="true" @dragstart="paletteDrag($event, e.entity_id)">
          <Icon :name="itemLook(e).icon" :size="16" />
          <span class="pn">{{ entityName(e) }}</span>
          <button type="button" class="btn btn-small" :disabled="full" :aria-label="t('fp.add', { name: entityName(e) })" @click="add(e.entity_id)">{{ t('fp.add_short') }}</button>
        </li>
      </ul>
    </section>

    <section class="box" :aria-labelledby="roomsId">
      <div class="box-head">
        <strong :id="roomsId">{{ t('fp.rooms') }}</strong>
        <button type="button" class="btn btn-small btn-ghost" data-testid="plan-add-room" :disabled="rooms.length >= MAX_PLAN_ROOMS || !hass.areas.length" @click="addRoom">
          <Icon name="plus" :size="15" /> {{ t('fp.add_room') }}
        </button>
      </div>
      <p v-if="!rooms.length" class="hint">{{ t('fp.rooms_hint') }}</p>
      <button v-if="!rooms.length && hass.areas.length" type="button" class="btn btn-small" data-testid="plan-lay-out" @click="layOut">
        <Icon name="floorplan" :size="15" /> {{ t('fp.lay_out') }}
      </button>
      <div v-for="(r, i) in rooms" :key="i" class="room-row" :class="{ on: selRoom === i }">
        <label class="field">
          <span>{{ t('ct.area') }}</span>
          <select v-model="r.area" class="input">
            <option v-for="a in hass.areas" :key="a.area_id" :value="a.area_id">{{ a.name }}</option>
          </select>
        </label>
        <label class="field">
          <span>{{ t('fp.tint') }}</span>
          <select :value="r.tint ?? 'lights'" class="input" @change="setTint(r, ($event.target as HTMLSelectElement).value)">
            <option value="lights">{{ t('fp.tint_lights') }}</option>
            <option value="motion">{{ t('fp.tint_motion') }}</option>
            <option value="temperature">{{ t('fp.tint_temperature') }}</option>
            <option value="none">{{ t('fp.tint_none') }}</option>
          </select>
        </label>
        <div class="room-acts">
          <button type="button" class="btn btn-small btn-ghost" :aria-pressed="selRoom === i" @click="selRoom = selRoom === i ? null : i; sel = null; corner = 0">{{ t('fp.shape') }}</button>
          <button type="button" class="btn btn-small btn-ghost" :disabled="r.points.length >= MAX_ROOM_POINTS" @click="addCorner(i)">{{ t('fp.add_corner') }}</button>
          <button type="button" class="icon-btn" :aria-label="t('fp.remove_room', { name: roomName(r) })" @click="removeRoom(i)"><Icon name="trash" :size="16" /></button>
        </div>
      </div>
    </section>
  </div>
</template>

<style scoped>
.fp-fields {
  display: grid;
  gap: 14px;
}
.row2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.planning .btn {
  justify-self: start;
}
.check {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-s);
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.stage {
  position: relative;
  width: 100%;
  aspect-ratio: var(--ar);
  border-radius: var(--radius-s);
  border: 1px solid var(--line);
  overflow: hidden;
  touch-action: none;
  user-select: none;
  background: var(--surface-2);
}
.stage.blank {
  background-image: linear-gradient(var(--line) 1px, transparent 1px), linear-gradient(90deg, var(--line) 1px, transparent 1px);
  background-size: 10% 10%;
}
.picture {
  display: block;
  width: 100%;
  height: 100%;
  pointer-events: none;
}
[data-scheme='dark'] .drawing .picture {
  filter: invert(1) hue-rotate(180deg);
}
.rooms {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
}
.room {
  fill: color-mix(in oklab, var(--accent) 10%, transparent);
  stroke: color-mix(in oklab, var(--accent) 55%, transparent);
  stroke-width: 1.5px;
  vector-effect: non-scaling-stroke;
}
.room.on {
  fill: color-mix(in oklab, var(--accent) 22%, transparent);
  stroke: var(--accent);
  stroke-dasharray: 5 3;
}
.room-name {
  position: absolute;
  transform: translate(-50%, -50%);
  padding: 0 6px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--surface) 80%, transparent);
  color: var(--ink);
  font-size: var(--t-xs);
  pointer-events: none;
  white-space: nowrap;
}
.pin,
.corner {
  position: absolute;
  transform: translate(-50%, -50%);
  display: grid;
  place-items: center;
  padding: 0;
  border: 2px solid var(--surface);
  cursor: grab;
  touch-action: none;
}
.pin {
  width: 32px;
  height: 32px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink);
  box-shadow: var(--elev-1);
  z-index: 2;
}
.pin.on {
  background: var(--accent);
  color: var(--accent-ink, #fff);
  z-index: 3;
}
.corner {
  width: 24px;
  height: 24px;
  border-radius: 50%;
  background: var(--accent);
  z-index: 4;
}
.corner.on {
  outline: 2px solid var(--ink);
  outline-offset: 1px;
}
.box {
  display: grid;
  gap: 10px;
  padding: 12px;
  border: 1px solid var(--line);
  border-radius: var(--radius-s);
}
.box-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.count {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.palette {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 2px;
  max-height: 220px;
  overflow: auto;
}
.palette li {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 4px 6px;
  border-radius: var(--radius-s);
  cursor: grab;
}
.palette li:hover {
  background: var(--surface-2);
}
.pn {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--t-s);
}
.room-row {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
  padding: 8px;
  border-radius: var(--radius-s);
}
.room-row.on {
  background: var(--surface-2);
}
.room-acts {
  grid-column: 1 / -1;
  display: flex;
  gap: 6px;
  align-items: center;
}
.room-acts .icon-btn {
  margin-left: auto;
}
@media (max-width: 480px) {
  .row2,
  .room-row {
    grid-template-columns: 1fr;
  }
}
</style>
