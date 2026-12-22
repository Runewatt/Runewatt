<script setup lang="ts">
// A floor plan: a picture of the home from the picture library, its devices placed on it and its
// rooms drawn over it. Positions are fractions of the picture, so the plan scales to the card
// and stays put when the picture is shrunk to fit. Each device is a button (TapSurface, named
// by the device and what it reads) that does what its tap and hold say; a light glows in its
// color as bright as it shines, a sensor shows its value. Rooms tint by their area's lights,
// motion or warmth. The same devices are also a plain list, for small screens and for anyone who
// would rather read than look; with no picture yet the list is all there is. A plan with rooms can
// also be a house in 3D (plan3d/), loaded only then; a screen that can't draw it, or not smoothly,
// keeps the flat plan and says so.
import { computed, defineAsyncComponent, ref, useTemplateRef, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card, PlanItem } from '../types'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { useDashboards } from '../store'
import { entityName, stateLabel } from '@/utils/entity'
import { loadJSON, saveJSON } from '@/utils/storage'
import { t } from '@/i18n'
import TapSurface from '../TapSurface.vue'
import { ZOOMS, centroid, itemCard, itemLook, outline, roomTint, svgPoints } from '../floorplan'

const Plan3d = defineAsyncComponent({ loader: () => import('../plan3d/Plan3d.vue'), onError: (_e, _retry, fail) => (gaveUp('none'), fail()) })

const props = defineProps<{ card: Card }>()
const hass = useHass()
const dashboards = useDashboards()
const opt = computed(() => props.card.options ?? {})

// Only the blob: URL Runewatt made from the bytes the server re-encoded; never a URL from the dashboard.
const src = computed(() => {
  const url = opt.value.asset ? dashboards.resolveAsset(opt.value.asset) : null
  return url && url.startsWith('blob:') ? url : null
})
const drawing = computed(() => opt.value.image === 'drawing')
/** The picture's shape, once it has loaded (a plan is laid over it, so they must match). */
const ratio = ref(4 / 3)
function loaded(ev: Event) {
  const img = ev.target as HTMLImageElement
  if (img.naturalWidth && img.naturalHeight) ratio.value = img.naturalWidth / img.naturalHeight
}

const floor = computed(() => (opt.value.floor ? hass.floors.find((f) => f.floor_id === opt.value.floor) : undefined))
const title = computed(() => props.card.title || floor.value?.name || '')

function nameOf(item: PlanItem, e: HassEntity | undefined): string {
  return item.label || (e ? entityName(e) : item.entity)
}
const items = computed(() =>
  (opt.value.items ?? []).map((item, i) => {
    const e = hass.entities[item.entity]
    const look = itemLook(e, item.icon)
    const name = nameOf(item, e)
    const state = e ? stateLabel(e) : t('fp.missing')
    // Unset: a sensor shows its reading, anything else its icon alone.
    const show = item.show ?? (look.reading ? 'state' : 'icon')
    const text = show === 'name' ? name : show === 'state' ? state : ''
    return { key: `${i}-${item.entity}`, item, e, look, name, state, text, tap: itemCard(props.card.id, i, item, name) }
  }),
)

const rooms = computed(() =>
  (opt.value.rooms ?? []).map((room, i) => {
    const area = hass.areas.find((a) => a.area_id === room.area)
    const tint = roomTint(room, hass.areaGroups.groups.get(room.area) ?? [])
    const [cx, cy] = centroid(room.points)
    return { key: `${i}-${room.area}`, room, name: area?.name ?? room.area.replace(/_/g, ' '), tint, cx, cy, points: svgPoints(outline(room, ratio.value).points) }
  }),
)
/** What a room's tint says, in words, for the list. */
function roomNote(r: (typeof rooms.value)[number]): string {
  const k = r.tint.kind
  if (k === 'lights') return t('fp.room_lit')
  if (k === 'motion') return t('fp.room_motion')
  if (r.tint.temperature !== undefined) return `${r.tint.temperature}${r.tint.unit?.startsWith('°') ? r.tint.unit : ` ${r.tint.unit ?? ''}`}`
  return ''
}

// With no picture, the rooms themselves are the plan: drawn as floors with walls in the theme's
// colors, each named, lighting up the same way.
const drawn = computed(() => !src.value && rooms.value.length > 0)
// The list instead of the plan: chosen, or the only way to show a plan with neither a picture nor rooms.
const asList = ref(false)
const listOnly = computed(() => !src.value && !drawn.value)
const showList = computed(() => asList.value || listOnly.value)
const zoom = ref(0)
watch(src, () => (zoom.value = 0))

// In 3D, once it has rooms to raise: as the card says until it's switched here.
const SLOW = 'runewatt.plan3d.slow'
const chosen = ref<boolean | null>(null)
const slow = ref(loadJSON<boolean>(SLOW, false))
/** Why it's flat when 3D was asked for. */
const why = ref<'slow' | 'lost' | 'none' | null>(slow.value && opt.value.in_3d ? 'slow' : null)
const can3d = computed(() => rooms.value.length > 0)
const in3d = computed(() => can3d.value && !why.value && (chosen.value ?? !!opt.value.in_3d))
const house = useTemplateRef<{ zoom(by: number): void }>('house')
function gaveUp(reason: 'slow' | 'lost' | 'none') {
  why.value = reason
  // Remembered on this device, so a slow wall panel doesn't try again each time it starts.
  if (reason === 'slow') saveJSON(SLOW, (slow.value = true))
}
function set3d(on: boolean) {
  if (on && slow.value) saveJSON(SLOW, (slow.value = false))
  why.value = null
  chosen.value = on
}
const houseRooms = computed(() => rooms.value.map((r) => ({ key: r.key, name: r.name, note: roomNote(r), tint: r.tint })))
</script>

<template>
  <div class="dcard floorplan" :class="{ drawing, drawn }">
    <div class="head">
      <span v-if="title" class="dcard-title">{{ title }}</span>
      <span class="grow"></span>
      <template v-if="!showList">
        <button type="button" class="icon-btn tool" :disabled="!in3d && zoom === 0" :aria-label="t('fp.zoom_out')" @click="in3d ? house?.zoom(0.75) : zoom--"><Icon name="minus" :size="16" /></button>
        <button type="button" class="icon-btn tool" :disabled="!in3d && zoom === ZOOMS.length - 1" :aria-label="t('fp.zoom_in')" @click="in3d ? house?.zoom(1.33) : zoom++"><Icon name="plus" :size="16" /></button>
      </template>
      <button v-if="!listOnly" type="button" class="icon-btn tool" :aria-pressed="asList" :aria-label="t('fp.as_list')" @click="asList = !asList">
        <Icon :name="asList ? 'floorplan' : 'list'" :size="16" />
      </button>
      <button v-if="can3d && !showList" type="button" class="btn btn-small btn-ghost as3d" :aria-pressed="in3d" :aria-label="t('fp.in_3d')" data-testid="plan-in-3d" @click="set3d(!in3d)">3D</button>
    </div>

    <p v-if="why && !showList" class="why" role="status">
      <span>{{ t(why === 'slow' ? 'fp.slow_3d' : 'fp.no_3d') }}</span>
      <button type="button" class="btn btn-small btn-ghost" @click="set3d(true)">{{ t('gen.try_again') }}</button>
    </p>

    <template v-if="!showList && in3d">
      <!-- The plan's shape comes from its picture, though the picture itself isn't shown. -->
      <img v-if="src" class="measure" :src="src" alt="" aria-hidden="true" @load="loaded" />
      <Plan3d ref="house" :opt="opt" :ratio="ratio" :items="items" :rooms="houseRooms" @failed="gaveUp" />
    </template>
    <div v-else-if="!showList" class="viewport" :class="{ zoomed: zoom > 0, 'dcard-stage': drawn }" :style="{ '--ar': ratio }">
      <div class="stage" :style="{ '--zoom': ZOOMS[zoom] }">
        <img v-if="src" class="picture" :src="src" alt="" draggable="false" @load="loaded" />
        <svg v-else class="plan" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
          <polygon v-for="r in rooms" :key="`f-${r.key}`" :points="r.points" class="floor" />
        </svg>
        <svg class="rooms" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
          <polygon v-for="r in rooms" :key="r.key" :points="r.points" class="room" :class="r.tint.kind" :style="{ '--k': r.tint.strength }" />
        </svg>
        <span v-for="r in drawn ? rooms : []" :key="`n-${r.key}`" class="rname" :class="r.tint.kind" :style="{ left: `${r.cx * 100}%`, top: `${r.cy * 100}%` }" aria-hidden="true">
          <span>{{ r.name }}</span>
          <span v-if="r.tint.temperature !== undefined" class="rtemp">{{ roomNote(r) }}</span>
        </span>
        <span v-for="r in drawn ? [] : rooms.filter((x) => x.tint.temperature !== undefined)" :key="`t-${r.key}`" class="temp" :style="{ left: `${r.cx * 100}%`, top: `${r.cy * 100}%` }" aria-hidden="true">
          {{ roomNote(r) }}
        </span>
        <ul class="pins" :aria-label="t('fp.devices')">
          <li v-for="p in items" :key="p.key" class="pin-at" :style="{ left: `${p.item.x * 100}%`, top: `${p.item.y * 100}%` }">
            <TapSurface :card="p.tap">
              <span class="pin" :class="{ on: p.look.on, lit: !!p.look.glow, gone: !p.e }" :style="p.look.glow ? { '--lamp': p.look.glow, '--level': p.look.level } : undefined">
                <span class="dot"><Icon :name="p.look.icon" :size="18" /></span>
                <span v-if="p.text" class="txt" aria-hidden="true">{{ p.text }}</span>
                <span class="visually-hidden">{{ p.name }}: {{ p.state }}</span>
              </span>
            </TapSurface>
          </li>
        </ul>
      </div>
    </div>

    <div v-else class="listing">
      <ul v-if="items.length" class="rows" :aria-label="t('fp.devices')">
        <li v-for="p in items" :key="p.key">
          <TapSurface :card="p.tap">
            <span class="row" :class="{ on: p.look.on }">
              <span class="ri" :class="{ lit: !!p.look.glow }" :style="p.look.glow ? { '--lamp': p.look.glow } : undefined"><Icon :name="p.look.icon" :size="16" /></span>
              <span class="rn">{{ p.name }}</span>
              <span class="rs">{{ p.state }}</span>
            </span>
          </TapSurface>
        </li>
      </ul>
      <ul v-if="rooms.some((r) => roomNote(r))" class="notes" :aria-label="t('fp.rooms')">
        <li v-for="r in rooms.filter((x) => roomNote(x))" :key="r.key"><span class="rn">{{ r.name }}</span> <span class="rs">{{ roomNote(r) }}</span></li>
      </ul>
      <p v-if="!items.length" class="empty">
        <Icon name="floorplan" :size="28" />
        <span>{{ listOnly ? t('fp.no_picture') : t('fp.no_devices') }}</span>
      </p>
    </div>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.floorplan {
  gap: 8px;
}
.head {
  display: flex;
  align-items: center;
  gap: 4px;
  min-height: 28px;
}
.grow {
  flex: 1;
}
.tool {
  width: 32px;
  height: 32px;
  color: var(--ink-muted);
}
.tool[aria-pressed='true'] {
  color: var(--accent);
}

.as3d {
  min-height: 32px;
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.as3d[aria-pressed='true'] {
  color: var(--accent);
}
.why {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.measure {
  position: absolute;
  width: 1px;
  height: 1px;
  opacity: 0;
  pointer-events: none;
}

/* The picture fills what the card has left, keeping its shape; zoomed, it grows and scrolls. */
.viewport {
  flex: 1;
  min-height: 0;
  display: grid;
  place-items: center;
  overflow: hidden;
  container-type: size;
  border-radius: var(--radius-s);
}
.viewport.zoomed {
  place-items: start;
  overflow: auto;
  overscroll-behavior: contain;
}
.stage {
  position: relative;
  aspect-ratio: var(--ar);
  width: calc(min(100cqw, 100cqh * var(--ar)) * var(--zoom, 1));
}
/* On a phone the card is as tall as the plan at its width (DashCard lets it be), rather than a
   short plan in the middle of a tall card; zoomed, the plan scrolls inside that. */
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .viewport {
    flex: none;
    aspect-ratio: var(--ar);
    max-height: 75dvh;
    container-type: inline-size;
  }
  .stage {
    width: calc(100cqw * var(--zoom, 1));
  }
}
.picture {
  display: block;
  width: 100%;
  height: 100%;
  user-select: none;
  border-radius: var(--radius-s);
}
/* A line drawing takes the card's own colors: dark lines on a light card, and turned light on a
   dark one, so the same plan reads in every theme. */
.drawing .picture {
  mix-blend-mode: multiply;
}
[data-scheme='dark'] .drawing .picture {
  filter: invert(1) hue-rotate(180deg);
  mix-blend-mode: screen;
}
[data-scheme='dark'] [data-scheme='light'] .drawing .picture {
  filter: none;
  mix-blend-mode: multiply;
}

/* A plan drawn from its rooms: floors in the stage's paper, thick walls in the ink, the
   rooms' names on them, and the same tints lighting them up. */
.plan {
  display: block;
  width: 100%;
  height: 100%;
}
.floor {
  fill: color-mix(in oklab, var(--surface) 80%, var(--surface-2, var(--surface)));
  stroke: color-mix(in oklab, var(--ink) 70%, transparent);
  stroke-width: 4px;
  stroke-linejoin: round;
  vector-effect: non-scaling-stroke;
}
.drawn .room {
  stroke: none;
}
.drawn .room.lights {
  fill: color-mix(in oklab, var(--state-light) calc(var(--k) * 55% * var(--glow-k, 1)), transparent);
}
.drawn .stage {
  margin: 10px;
  width: calc(min(100cqw, 100cqh * var(--ar)) * var(--zoom, 1) - 20px);
}
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .drawn .stage {
    width: calc(100cqw * var(--zoom, 1) - 20px);
  }
}
.rname {
  position: absolute;
  transform: translate(-50%, -50%);
  display: grid;
  justify-items: center;
  max-width: 30%;
  color: var(--ink-muted);
  font-size: var(--t-xs);
  font-weight: var(--weight-label, 600);
  line-height: 1.2;
  text-align: center;
  pointer-events: none;
  overflow-wrap: anywhere;
}
.rname.lights,
.rname.motion {
  color: var(--ink);
}
.rtemp {
  font-variant-numeric: tabular-nums;
  font-weight: var(--weight-strong);
  color: var(--ink);
}
.rooms {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
}
.room {
  fill: transparent;
  stroke: color-mix(in oklab, var(--ink) 22%, transparent);
  stroke-width: 1px;
  vector-effect: non-scaling-stroke;
  transition: fill calc(400ms * var(--motion-k, 1)) var(--ease-out);
}
.room.lights {
  fill: color-mix(in oklab, var(--state-light) calc(var(--k) * 38% * var(--glow-k, 1)), transparent);
  stroke: color-mix(in oklab, var(--state-light) 60%, transparent);
}
.room.motion {
  fill: color-mix(in oklab, var(--state-motion) 26%, transparent);
  stroke: color-mix(in oklab, var(--state-motion) 70%, transparent);
}
.room.heat {
  fill: color-mix(in oklab, var(--state-heat) calc(var(--k) * 40%), transparent);
}
.room.cool {
  fill: color-mix(in oklab, var(--state-cool) calc(var(--k) * 40%), transparent);
}
.temp {
  position: absolute;
  transform: translate(-50%, -50%);
  padding: 1px 7px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--surface) 82%, transparent);
  color: var(--ink);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  font-variant-numeric: tabular-nums;
  pointer-events: none;
  white-space: nowrap;
}

.pins {
  list-style: none;
  margin: 0;
  padding: 0;
}
.pin-at {
  position: absolute;
  transform: translate(-50%, -50%);
  z-index: 1;
}
.pin-at:focus-within {
  z-index: 2;
}
.pin-at :deep(.tap) {
  border-radius: var(--radius-pill);
}
.pin {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--surface) 88%, transparent);
  box-shadow: var(--elev-1);
  color: var(--ink);
  white-space: nowrap;
}
.dot {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.pin.on .dot {
  background: var(--accent);
  color: var(--accent-ink, #fff);
}
/* A light that's on: its own color, and a glow around it as strong as it shines. */
.pin.lit .dot {
  background: var(--lamp);
  color: #1a1a1a;
}
.pin.lit::before {
  content: '';
  position: absolute;
  left: 17px;
  top: 50%;
  width: calc(44px + 52px * var(--level, 1) * var(--glow-k, 1));
  aspect-ratio: 1;
  transform: translate(-50%, -50%);
  border-radius: 50%;
  background: radial-gradient(closest-side, color-mix(in oklab, var(--lamp) calc(var(--level, 1) * 70%), transparent), transparent);
  pointer-events: none;
  z-index: -1;
}
.pin.gone {
  opacity: 0.6;
}
.txt {
  padding-right: 8px;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  font-variant-numeric: tabular-nums;
}

.listing {
  flex: 1;
  min-height: 0;
  overflow: auto;
  display: grid;
  align-content: start;
  gap: 10px;
}
.rows,
.notes {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 2px;
}
.row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 40px;
  padding: 4px 6px;
  border-radius: var(--radius-s);
}
.ri {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
  flex: none;
}
.row.on .ri {
  background: var(--accent);
  color: var(--accent-ink, #fff);
}
.ri.lit {
  background: var(--lamp);
  color: #1a1a1a;
}
.rn {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.rs {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
.notes li {
  display: flex;
  gap: 8px;
  padding: 0 6px;
}
.notes .rn {
  font-weight: normal;
}
.empty {
  display: grid;
  place-items: center;
  gap: 6px;
  padding: 16px 8px;
  text-align: center;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
@media (prefers-reduced-motion: reduce) {
  .room {
    transition: none;
  }
}
</style>
