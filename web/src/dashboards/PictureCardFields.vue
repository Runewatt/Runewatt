<script setup lang="ts">
// The card editor's part for the picture cards (CardSheet.vue): a device card's drawing, and the
// sensors a power flow card reads. Unset, both choose for themselves (the drawing for the
// device; the power sensors found by their device class and names), and the editor says what
// they found. Either card can show its own picture from the library instead of the drawing; a
// power flow card's readings are then dragged (or moved with the arrow keys) to where they belong.
import { computed, ref } from 'vue'
import { useHass } from '@/stores/hass'
import { domainOf, entityName } from '@/utils/entity'
import { t, type Key } from '@/i18n'
import { ART_KINDS, artFor } from '@/art/art'
import { SPOT_KEYS, findSensors, spotOf, type SpotKey } from '@/art/powerflow'
import PicturePicker from './PicturePicker.vue'
import { useDashboards } from './store'
import { frac, pointAt } from './floorplan'
import type { Card } from './types'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const opt = computed(() => (props.card.options ??= {}))
const dashboards = useDashboards()

// ---- either card's own picture ----
function setPicture(asset: string | null) {
  if (asset) opt.value.asset = asset
  else {
    delete opt.value.asset
    delete opt.value.fit
    delete opt.value.spots
  }
}
function setFit(v: string) {
  if (v === 'cover') opt.value.fit = 'cover'
  else delete opt.value.fit
}
const photo = computed(() => {
  const url = opt.value.asset ? dashboards.resolveAsset(opt.value.asset) : null
  return url && url.startsWith('blob:') ? url : null
})

// ---- device ----
const auto = computed(() => artFor(props.card.entity ? hass.entities[props.card.entity] : undefined))
function setArt(v: string) {
  if (v) opt.value.art = v
  else delete opt.value.art
}

// ---- power flow ----
const PARTS = ['solar', 'grid', 'battery', 'battery_level', 'home'] as const
type Part = (typeof PARTS)[number]
const sensors = computed(() => hass.entityList.filter((e) => domainOf(e.entity_id) === 'sensor'))
const powerSensors = computed(() => sensors.value.filter((e) => e.attributes.device_class === 'power' || /^(m|k)?w$/i.test(String(e.attributes.unit_of_measurement ?? ''))))
const levelSensors = computed(() => sensors.value.filter((e) => e.attributes.device_class === 'battery'))
const found = computed(() => findSensors({}, hass.entityList))
const anySet = computed(() => PARTS.some((p) => !!opt.value[p]))
function nameOf(id?: string): string {
  const e = id ? hass.entities[id] : undefined
  return e ? entityName(e) : (id ?? '')
}
function setPart(p: Part, v: string) {
  if (v) opt.value[p] = v
  else delete opt.value[p]
}
function setFlag(k: 'invert_grid' | 'invert_battery', on: boolean) {
  if (on) opt.value[k] = true
  else delete opt.value[k]
}

// ---- placing the readings on the picture ----
const ratio = ref(4 / 3)
function loaded(ev: Event) {
  const img = ev.target as HTMLImageElement
  if (img.naturalWidth && img.naturalHeight) ratio.value = img.naturalWidth / img.naturalHeight
}
const place = ref<HTMLElement | null>(null)
const status = ref('')
const pct = (n: number) => Math.round(n * 100)
function put(k: SpotKey, x: number, y: number) {
  const at: [number, number] = [frac(Math.min(1, Math.max(0, x))), frac(Math.min(1, Math.max(0, y)))]
  opt.value.spots = { ...(opt.value.spots ?? {}), [k]: at }
  status.value = t('pf.spot_at', { what: t(`pf.spot_${k}` as Key), x: pct(at[0]), y: pct(at[1]) })
}
let held: SpotKey | null = null
function grab(e: PointerEvent, k: SpotKey) {
  if (e.button !== 0) return
  held = k
  ;(e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId)
}
function move(e: PointerEvent) {
  if (!held || !place.value) return
  const [x, y] = pointAt(place.value.getBoundingClientRect(), e.clientX, e.clientY)
  put(held, x, y)
}
const letGo = () => (held = null)
function nudge(e: KeyboardEvent, k: SpotKey) {
  const step = e.shiftKey ? 0.05 : 0.01
  const d: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }
  const by = d[e.key]
  if (!by) return
  e.preventDefault()
  const [x, y] = spotOf(opt.value.spots, k)
  put(k, x + by[0], y + by[1])
}
function resetSpots() {
  delete opt.value.spots
  status.value = t('pf.spots_reset')
}
</script>

<template>
  <div class="field">
    <span>{{ t('pic.own') }}</span>
    <PicturePicker :model-value="opt.asset" :none-label="t(card.type === 'device' ? 'pic.none_device' : 'pic.none_house')" @pick="setPicture" />
  </div>
  <label v-if="card.type === 'device' && opt.asset" class="field">
    <span>{{ t('pic.fit') }}</span>
    <select class="input" :value="opt.fit ?? 'contain'" data-testid="device-fit" @change="setFit(($event.target as HTMLSelectElement).value)">
      <option value="contain">{{ t('pic.fit_contain') }}</option>
      <option value="cover">{{ t('pic.fit_cover') }}</option>
    </select>
  </label>
  <label v-if="card.type === 'device' && !opt.asset" class="field">
    <span>{{ t('devc.art') }}</span>
    <select class="input" :value="opt.art ?? ''" data-testid="device-art" @change="setArt(($event.target as HTMLSelectElement).value)">
      <option value="">{{ auto ? t('devc.art_auto', { name: t(`art.${auto}` as Key) }) : t('devc.art_none') }}</option>
      <option v-for="k in ART_KINDS" :key="k" :value="k">{{ t(`art.${k}` as Key) }}</option>
    </select>
  </label>

  <template v-if="card.type === 'power-flow'">
    <div v-if="photo" class="placing">
      <p class="hint">{{ t('pf.place_hint') }}</p>
      <div ref="place" class="place" :style="{ '--ar': ratio }" @pointermove="move" @pointerup="letGo" @pointercancel="letGo">
        <img :src="photo" alt="" draggable="false" @load="loaded" />
        <button
          v-for="k in SPOT_KEYS"
          :key="k"
          type="button"
          class="spot"
          :class="k"
          :data-testid="`spot-${k}`"
          :style="{ left: `${spotOf(opt.spots, k)[0] * 100}%`, top: `${spotOf(opt.spots, k)[1] * 100}%` }"
          :aria-label="t('pf.spot_move', { what: t(`pf.spot_${k}` as Key) })"
          @pointerdown="grab($event, k)"
          @keydown="nudge($event, k)"
        >
          {{ t(`pf.spot_${k}` as Key) }}
        </button>
      </div>
      <div class="row">
        <span class="status" role="status">{{ status }}</span>
        <button v-if="opt.spots" type="button" class="btn btn-small btn-ghost" data-testid="spots-reset" @click="resetSpots">{{ t('pf.spots_reset_btn') }}</button>
      </div>
    </div>
    <p class="hint">{{ anySet ? t('pf.hint_set') : t('pf.hint_auto') }}</p>
    <label v-for="p in PARTS" :key="p" class="field">
      <span>{{ t(`pf.field_${p}` as Key) }}</span>
      <select class="input" :value="opt[p] ?? ''" :data-testid="`flow-${p}`" @change="setPart(p, ($event.target as HTMLSelectElement).value)">
        <option value="">{{ !anySet && found[p] ? t('pf.auto_found', { name: nameOf(found[p]) }) : t('pf.none_set') }}</option>
        <option v-for="e in p === 'battery_level' ? levelSensors : powerSensors" :key="e.entity_id" :value="e.entity_id">{{ entityName(e) }}</option>
      </select>
    </label>
    <label class="check">
      <input type="checkbox" :checked="!!opt.invert_grid" @change="setFlag('invert_grid', ($event.target as HTMLInputElement).checked)" />
      <span>{{ t('pf.invert_grid') }}</span>
    </label>
    <label class="check">
      <input type="checkbox" :checked="!!opt.invert_battery" @change="setFlag('invert_battery', ($event.target as HTMLInputElement).checked)" />
      <span>{{ t('pf.invert_battery') }}</span>
    </label>
  </template>
</template>

<style scoped>
.placing {
  display: grid;
  gap: 6px;
}
.place {
  position: relative;
  aspect-ratio: var(--ar);
  width: 100%;
  border-radius: var(--radius-s);
  overflow: hidden;
  touch-action: none;
  user-select: none;
}
.place img {
  display: block;
  width: 100%;
  height: 100%;
}
.spot {
  position: absolute;
  translate: -50% -50%;
  padding: 2px 8px;
  border: 2px solid var(--c, var(--accent));
  border-radius: 999px;
  background: var(--surface);
  color: var(--ink);
  font: inherit;
  font-size: var(--t-xs);
  font-weight: 600;
  white-space: nowrap;
  cursor: grab;
  box-shadow: var(--elev-1);
}
.spot:active {
  cursor: grabbing;
}
.spot:focus-visible {
  outline: 2px solid var(--focus, var(--accent));
  outline-offset: 2px;
}
.spot.solar { --c: var(--state-light, #f5a524); }
.spot.grid { --c: var(--state-cool, #1d6fd8); }
.spot.battery { --c: var(--state-locked, #1f7a4d); }
.spot.hub { --c: var(--ink); border-radius: var(--radius-s); }
.row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  min-height: 28px;
}
.status {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.check {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-s);
}
</style>
