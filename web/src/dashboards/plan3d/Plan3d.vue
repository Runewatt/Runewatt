<script setup lang="ts">
// The floor plan card in 3D: the house on a canvas (scene.ts), with each device's button laid over the
// spot it's drawn at. The buttons are the same as on the flat plan (TapSurface), so taps, holds,
// confirmations, the keyboard and screen readers work alike; a lamp or a TV is its own picture, so its
// button is clear, and anything with no body of its own keeps its icon. Tapping a floor goes to that
// room. FloorplanCard loads this only when a plan is shown in 3D, as it brings three.js with it.
import { computed, defineComponent, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { useMediaArt } from '@/composables/useMediaArt'
import { t } from '@/i18n'
import TapSurface from '../TapSurface.vue'
import type { ItemLook, RoomTint } from '../floorplan'
import type { Card, CardOptions } from '../types'
import { housePlan, houseState, pretended, type Pretend, type RGB, type V3 } from './plan'
import { HouseScene } from './scene'
import { followPointers, keyed, zoomed } from './view'

const props = defineProps<{
  opt: CardOptions
  ratio: number
  items: { key: string; e: HassEntity | undefined; look: ItemLook; name: string; state: string; text: string; tap: Card }[]
  rooms: { key: string; name: string; note: string; tint: RoomTint }[]
  pretend?: Pretend
}>()
const emit = defineEmits<{ failed: [why: 'slow' | 'lost' | 'none'] }>()
const hass = useHass()

// The house changes with the card and with what kind of thing each device is, not with every reading.
const classes = computed(() => JSON.stringify((props.opt.items ?? []).map((i) => String(hass.entities[i.entity]?.attributes.device_class ?? ''))))
const plan = computed(() => {
  const list = JSON.parse(classes.value) as string[]
  const kinds = Object.fromEntries((props.opt.items ?? []).map((i, n) => [i.entity, { entity_id: i.entity, state: '', attributes: { device_class: list[n] } } as unknown as HassEntity]))
  return housePlan(props.opt, props.ratio, kinds)
})

/** The picture on each TV that has one. */
const art = ref<Record<string, string | null>>({})
const screens = computed(() => [...new Set(plan.value.devices.filter((d) => d.body?.kind === 'tv').map((d) => d.entity))])
const TvArt = defineComponent({
  props: { entity: { type: String, required: true } },
  emits: ['art'],
  setup(p, ctx) {
    const src = useMediaArt(computed(() => hass.entities[p.entity]))
    watch(src, (v) => ctx.emit('art', v), { immediate: true })
    return () => null
  },
})

const minute = ref(new Date())
const state = computed(() => {
  const now = houseState(plan.value, hass.entities, art.value, minute.value)
  return props.pretend ? pretended(plan.value, now, props.pretend) : now
})
const TINTS: Record<string, RGB> = { motion: [92, 170, 255], heat: [240, 110, 70], cool: [80, 150, 240] }
const tints = computed(() => {
  const out: Record<string, { color: RGB; strength: number }> = {}
  props.rooms.forEach((r, i) => {
    const color = TINTS[r.tint.kind]
    if (color) out[i] = { color, strength: 0.15 + 0.3 * r.tint.strength }
  })
  return out
})
const labels = computed(() =>
  plan.value.rooms.map((r) => {
    const n = r.pts.length
    return { id: r.id, room: props.rooms[Number(r.id)], at: [r.pts.reduce((a, p) => a + p[0], 0) / n, 0.02, r.pts.reduce((a, p) => a + p[1], 0) / n] as V3 }
  }),
)

const box = useTemplateRef<HTMLElement>('box')
const canvas = useTemplateRef<HTMLCanvasElement>('canvas')
const pinEls = useTemplateRef<HTMLElement[]>('pins')
const labelEls = useTemplateRef<HTMLElement[]>('names')
let scene: HouseScene | null = null
let undo: (() => void)[] = []
const close = ref(false)

/** Puts each button over the spot its device was just drawn at. */
function place(at: (p: V3) => [number, number]) {
  const el = box.value
  if (!el || !scene) return
  const [w, h] = [el.clientWidth, el.clientHeight]
  const set = (els: HTMLElement[] | null, spots: V3[]) =>
    els?.forEach((x) => {
      const p = spots[Number(x.dataset.i)]
      if (!p) return
      const [a, b] = at(p)
      x.style.transform = `translate(${(a * w).toFixed(1)}px, ${(b * h).toFixed(1)}px) translate(-50%, -50%)`
    })
  set(pinEls.value, plan.value.devices.map((d) => d.at))
  set(labelEls.value, labels.value.map((l) => l.at))
  close.value = scene.current.zoom > 1.15
}

onMounted(() => {
  const still = !!window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
  try {
    scene = new HouseScene(canvas.value!, { drawn: place, failed: (why) => emit('failed', why) }, still)
  } catch {
    emit('failed', 'none')
    return
  }
  const el = box.value!
  const s = scene
  const sized = new ResizeObserver(() => s.resize(el.clientWidth, el.clientHeight))
  sized.observe(el)
  // The sun moves on even when nothing in the house does.
  const clock = setInterval(() => (minute.value = new Date()), 5 * 60_000)
  undo = [
    followPointers(el, () => s.current, (v) => s.look(v)),
    () => sized.disconnect(),
    () => clearInterval(clock),
    watch(plan, (p) => s.setPlan(p), { immediate: true }),
    watch(() => JSON.stringify(state.value), () => s.setState(state.value)),
    watch(tints, (x) => s.setTints(x), { immediate: true }),
  ]
  s.setState(state.value, true)
  s.resize(el.clientWidth, el.clientHeight)
})
onBeforeUnmount(() => {
  for (const f of undo) f()
  scene?.dispose()
  scene = null
})

let room: string | null = null
function tapped(e: MouseEvent) {
  const el = box.value
  if (!el || !scene || (e.target as Element).closest('.pin-at, button')) return
  const r = el.getBoundingClientRect()
  const id = scene.roomUnder((e.clientX - r.left) / r.width, (e.clientY - r.top) / r.height)
  const to = id && id !== room ? scene.roomView(id) : null
  room = to ? id : null
  scene.look(to ?? scene.whole(), true)
}
function key(e: KeyboardEvent) {
  if (!scene || e.target !== e.currentTarget || e.ctrlKey || e.metaKey || e.altKey) return
  const v = e.key === 'Escape' && close.value ? scene.whole() : keyed(scene.current, e.key)
  if (!v) return
  e.preventDefault()
  scene.look(v, true)
}
function zoom(by: number) {
  if (scene) scene.look(zoomed(scene.current, by), true)
}
function whole() {
  room = null
  scene?.look(scene.whole(), true)
}
defineExpose({ zoom, whole })
</script>

<template>
  <div ref="box" class="house" tabindex="0" role="group" :aria-label="t('fp.house')" data-testid="plan-3d" @click="tapped" @keydown="key">
    <canvas ref="canvas" aria-hidden="true"></canvas>
    <TvArt v-for="id in screens" :key="id" :entity="id" @art="art = { ...art, [id]: $event as string | null }" />
    <span v-for="(l, i) in labels" :key="`n${l.id}`" ref="names" class="rname" :data-i="i" aria-hidden="true">
      <span>{{ l.room?.name }}</span>
      <span v-if="l.room?.tint.temperature !== undefined" class="rtemp">{{ l.room.note }}</span>
    </span>
    <ul class="pins" :aria-label="t('fp.devices')">
      <li v-for="(p, i) in items" :key="p.key" ref="pins" class="pin-at" :data-i="i">
        <TapSurface :card="p.tap">
          <span v-if="plan.devices[i]?.body && p.e && !p.text" class="clear"><span class="visually-hidden">{{ p.name }}: {{ p.state }}</span></span>
          <span v-else class="pin" :class="{ on: p.look.on, gone: !p.e }">
            <span class="dot"><Icon :name="p.look.icon" :size="15" /></span>
            <span v-if="p.text" class="txt" aria-hidden="true">{{ p.text }}</span>
            <span class="visually-hidden">{{ p.name }}: {{ p.state }}</span>
          </span>
        </TapSurface>
      </li>
    </ul>
    <button v-if="close" type="button" class="btn btn-small back" @click="whole">{{ t('fp.whole_house') }}</button>
  </div>
</template>

<style scoped>
.house {
  position: relative;
  flex: 1;
  min-height: 0;
  overflow: hidden;
  border-radius: var(--radius-s);
  /* One finger up or down still scrolls the page; view.ts takes the rest. */
  touch-action: pan-y;
  user-select: none;
  cursor: grab;
}
.house:active {
  cursor: grabbing;
}
.house:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: -2px;
}
canvas {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
}
.pins {
  list-style: none;
  margin: 0;
  padding: 0;
}
.pin-at,
.rname {
  position: absolute;
  left: 0;
  top: 0;
  /* Until the first frame says where. */
  transform: translate(-200%, -200%);
}
.pin-at {
  z-index: 1;
}
.pin-at:focus-within {
  z-index: 2;
}
.pin-at :deep(.tap) {
  border-radius: var(--radius-pill);
}
.clear {
  display: block;
  width: 44px;
  height: 44px;
}
.pin {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 2px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--surface) 85%, transparent);
  box-shadow: var(--elev-1);
  color: var(--ink);
  white-space: nowrap;
}
.dot {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border-radius: var(--radius-dot);
  color: var(--ink-muted);
}
.pin.on .dot {
  background: var(--accent);
  color: var(--accent-ink, #fff);
}
.pin.gone {
  opacity: 0.6;
}
.txt {
  padding-right: 7px;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  font-variant-numeric: tabular-nums;
}
.rname {
  display: grid;
  justify-items: center;
  padding: 1px 7px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--surface) 62%, transparent);
  color: var(--ink);
  font-size: var(--t-xs);
  font-weight: var(--weight-label, 600);
  line-height: 1.25;
  white-space: nowrap;
  pointer-events: none;
}
.rtemp {
  font-variant-numeric: tabular-nums;
}
.back {
  position: absolute;
  left: 8px;
  bottom: 8px;
  z-index: 3;
}
/* A phone's card is as tall as what's in it. */
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .house {
    flex: none;
    height: min(100vw, 62dvh);
  }
}
</style>
