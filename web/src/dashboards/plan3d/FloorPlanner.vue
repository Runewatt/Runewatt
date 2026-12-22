<script setup lang="ts">
// The floor planner: a full-screen editor for a floor plan card, with the plan on one side and the house
// it makes in 3D on the other. Rooms are drawn by dragging, corners snap into line and are shared with the
// next room, and a wall bends by the handle in its middle. Doors and windows slide along the walls;
// furniture stands against them. What's chosen is shaped in the panel (ElementFields.vue). It works on the
// card's own options as they are, so closing it leaves the card's editor with the result to save.
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, useTemplateRef, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import Sheet from '@/components/Sheet.vue'
import { useHass } from '@/stores/hass'
import { usePhone } from '@/composables/usePhone'
import { entityName } from '@/utils/entity'
import { t, type Key } from '@/i18n'
import type { Card, CardOptions, PlanBody, PlanElement, PlanRoom } from '../types'
import { DEFAULT_WIDTH_M, MAX_FURNITURE, MAX_OPENINGS, MAX_PLAN_ITEMS, MAX_PLAN_ROOMS, MAX_ROOM_POINTS, ROOM_FLOORS, arrowStep, centroid, frac, itemLook, outline, placeable, roomTint } from '../floorplan'
import ElementFields from './ElementFields.vue'
import Plan3d from './Plan3d.vue'
import { kindOf, kindsOf, leavesOf, setValue, valuesOf, type Group } from './elements'
import { lookOf } from './furniture'
import { sketch } from './sketch'
import { usualBody, type Pretend } from './plan'
import { History, addCorner, againstWall, bend, curveTo, dropCorner, footprintOf, frontView, meters, onWall, rescaled, sharedCorners, shown, snap, toF, toM, turnTo, wallLength, wallMiddle, type Size, type Unit, type XY } from './planner'

const props = defineProps<{ card: Card; src: string | null; ratio: number }>()
const emit = defineEmits<{ close: [] }>()
const hass = useHass()
const phone = usePhone()
const opt = computed(() => (props.card.options ??= {}))
const list = <K extends 'rooms' | 'openings' | 'furniture' | 'items'>(k: K) => {
  opt.value[k] ??= []
  // Read back, as what was just put there isn't watched.
  return opt.value[k] as NonNullable<CardOptions[K]>
}
const rooms = computed(() => list('rooms'))
const openings = computed(() => list('openings'))
const furniture = computed(() => list('furniture'))
const items = computed(() => list('items'))
const size = computed<Size>(() => {
  const w = opt.value.width_m ?? DEFAULT_WIDTH_M
  return { w, d: w / (props.ratio > 0 ? props.ratio : 4 / 3) }
})
const unit = computed<Unit>(() => (hass.config?.unit_system?.length === 'mi' ? 'ft' : 'm'))
const say = (prefix: string, key: string) => t(`${prefix}.${key.replace(/-/g, '_')}` as Key)
const long = (m: number) => `${shown(m, unit.value).toFixed(unit.value === 'ft' ? 1 : 2)} ${unit.value}`

// ---- what's chosen ----

type What = 'room' | 'opening' | 'furniture' | 'item'
const sel = ref<{ what: What; i: number } | null>(null)
const wall = ref(0)
const room = computed(() => (sel.value?.what === 'room' ? (rooms.value[sel.value.i] ?? null) : null))
const opening = computed(() => (sel.value?.what === 'opening' ? (openings.value[sel.value.i] ?? null) : null))
const piece = computed(() => (sel.value?.what === 'furniture' ? (furniture.value[sel.value.i] ?? null) : null))
const item = computed(() => (sel.value?.what === 'item' ? (items.value[sel.value.i] ?? null) : null))
const status = ref('')
const stage = useTemplateRef<HTMLElement>('stage')

const roomName = (r: PlanRoom) => hass.areas.find((a) => a.area_id === r.area)?.name ?? r.area.replace(/_/g, ' ')
const itemName = (i: { entity: string; label?: string }) => i.label || (hass.entities[i.entity] ? entityName(hass.entities[i.entity]!) : i.entity)
const nameOf = (e: PlanElement, group: Group) => {
  const first = Object.keys(kindOf(group, e.kind).styles)[0]
  return group === 'opening' && (e.style ?? first) ? `${say('fpk', e.kind)}, ${say('fps', e.style ?? first!)}` : say('fpk', e.kind)
}
function choose(what: What, i: number) {
  if (what === 'room' && (sel.value?.what !== 'room' || sel.value.i !== i)) wall.value = 0
  sel.value = { what, i }
  tab.value = 'edit'
}

/** The body a device has here, made its own the first time one of its settings changes. */
const body = computed(() => {
  const it = item.value
  if (!it) return null
  if (it.body) return it.body
  const kind = usualBody(it.entity, String(hass.entities[it.entity]?.attributes.device_class ?? ''))
  if (!kind) return null
  const made: PlanBody = { kind }
  return new Proxy(made, {
    set(target, k, v) {
      target[k as string] = v
      it.body = { ...target }
      return true
    },
  })
})
/** Anything on the plan can stand for a lamp, say a smart plug; or go back to its icon. */
function setBody(kind: string) {
  const it = item.value!
  if (kind && kind !== usualBody(it.entity, String(hass.entities[it.entity]?.attributes.device_class ?? ''))) it.body = { kind }
  else delete it.body
}

// ---- undo ----

const text = () => JSON.stringify({ rooms: rooms.value, openings: openings.value, furniture: furniture.value, items: items.value, width_m: opt.value.width_m })
const history = new History(text())
const undoable = ref([false, false])
let settle: ReturnType<typeof setTimeout> | undefined
/** What the 3D side is made from: a copy a moment behind, so a drag stays quick. */
const preview = shallowRef<CardOptions>(JSON.parse(JSON.stringify(opt.value)) as CardOptions)
let behind: ReturnType<typeof setTimeout> | undefined
watch(
  opt,
  () => {
    behind ??= setTimeout(() => {
      behind = undefined
      preview.value = JSON.parse(JSON.stringify(opt.value)) as CardOptions
    }, 120)
    clearTimeout(settle)
    settle = setTimeout(remember, 350)
  },
  { deep: true },
)
onBeforeUnmount(() => {
  clearTimeout(settle)
  clearTimeout(behind)
})
function remember() {
  if (drag) return
  history.push(text())
  undoable.value = [history.canUndo, history.canRedo]
}
function go(back: boolean) {
  remember()
  const to = back ? history.undo() : history.redo()
  if (!to) return
  const was = JSON.parse(to) as CardOptions
  Object.assign(opt.value, { rooms: was.rooms, openings: was.openings, furniture: was.furniture, items: was.items })
  if (was.width_m === undefined) delete opt.value.width_m
  else opt.value.width_m = was.width_m
  sel.value = null
  undoable.value = [history.canUndo, history.canRedo]
}

// ---- adding ----

const tab = ref<'add' | 'edit'>('add')
type Shelf = 'rooms' | 'openings' | 'furniture' | 'devices'
const SHELVES: Shelf[] = ['rooms', 'openings', 'furniture', 'devices']
const shelf = ref<Shelf>(rooms.value.length ? 'openings' : 'rooms')
/** What the next tap on the plan puts there. */
type Make = { what: 'room' } | { what: 'opening' | 'furniture'; kind: string; style?: string } | { what: 'item'; entity: string }
const making = shallowRef<Make | null>(null)
const doorsAndWindows = computed(() => kindsOf('opening').flatMap((kind) => {
  const styles = Object.keys(kindOf('opening', kind).styles)
  const one = (style: string | undefined, name: string) => ({ kind, style, name, look: frontView(kind, style) })
  return styles.length ? styles.map((style, n) => one(n ? style : undefined, say('fps', style))) : [one(undefined, say('fpk', kind))]
}))
const query = ref('')
const pieces = computed(() => {
  const q = query.value.trim().toLowerCase()
  const has = (name: string) => name.toLowerCase().includes(q)
  return kindsOf('furniture').flatMap((kind): { kind: string; style?: string; name: string }[] => {
    const name = say('fpk', kind)
    if (!q) return [{ kind, name }]
    // A search finds every style: "plant" has all of them, "cactus" just those.
    const styles = Object.keys(kindOf('furniture', kind).styles)
    if (styles.length < 2) return has(name) ? [{ kind, name }] : []
    return styles.map((style, n) => ({ kind, style: n ? style : undefined, name: `${name}: ${say('fps', style)}` })).filter((p) => has(p.name))
  })
})
const areaOf = computed(() => {
  const m = new Map<string, string>()
  for (const [area, all] of hass.areaGroups.groups) for (const e of all) m.set(e.entity_id, area)
  return m
})
const devices = computed(() => {
  const placed = new Set(items.value.map((i) => i.entity))
  const q = query.value.trim().toLowerCase()
  const floor = opt.value.floor ? new Set(hass.areas.filter((a) => a.floor_id === opt.value.floor).map((a) => a.area_id)) : null
  return placeable(hass.entityList, (id) => areaOf.value.get(id), floor).filter((e) => !placed.has(e.entity_id) && (!q || e.entity_id.includes(q) || entityName(e).toLowerCase().includes(q)))
})
const same = (a: Make | null, b: Make) => JSON.stringify(a) === JSON.stringify(b)
const full = (w: What) => ({ room: rooms.value.length >= MAX_PLAN_ROOMS || !hass.areas.length, opening: openings.value.length >= MAX_OPENINGS, furniture: furniture.value.length >= MAX_FURNITURE, item: items.value.length >= MAX_PLAN_ITEMS })[w]

/** A tile was pressed: by hand, the next tap on the plan places it; from the keyboard it's placed at once. */
function pick(m: Make, ev: MouseEvent) {
  if (full(m.what)) return
  if (ev.detail === 0) return void put(m, middle())
  making.value = same(making.value, m) ? null : m
  status.value = making.value ? t(m.what === 'room' ? 'fpl.draw_hint' : 'fpl.place_hint') : ''
}
const middle = (): XY => {
  const c = room.value ? centroid(room.value.points) : ([0.5, 0.5] as XY)
  return toM(size.value, c)
}
async function put(m: Make, p: XY, to?: XY) {
  making.value = null
  if (full(m.what)) return
  const s = size.value
  if (m.what === 'room') {
    const used = new Set(rooms.value.map((r) => r.area))
    const area = (hass.areas.find((a) => !used.has(a.area_id) && (!opt.value.floor || a.floor_id === opt.value.floor)) ?? hass.areas.find((a) => !used.has(a.area_id)) ?? hass.areas[0])?.area_id
    if (!area) return
    // A tap, or a drag too small to be a room, makes a usual one.
    const q: XY = to && Math.abs(to[0] - p[0]) > 0.6 && Math.abs(to[1] - p[1]) > 0.6 ? to : [Math.min(s.w, p[0] + 1.8), Math.min(s.d, p[1] + 1.5)]
    const from: XY = q === to ? p : [Math.max(0, p[0] - 1.8), Math.max(0, p[1] - 1.5)]
    const [x0, x1, y0, y1] = [Math.min(from[0], q[0]), Math.max(from[0], q[0]), Math.min(from[1], q[1]), Math.max(from[1], q[1])]
    rooms.value.push({ area, points: [toF(s, [x0, y0]), toF(s, [x1, y0]), toF(s, [x1, y1]), toF(s, [x0, y1])] })
    choose('room', rooms.value.length - 1)
  } else if (m.what === 'item') {
    const [x, y] = toF(s, p)
    items.value.push({ entity: m.entity, x, y })
    choose('item', items.value.length - 1)
  } else {
    const spot = m.what === 'opening' ? onWall(rooms.value, s, p) : null
    if (m.what === 'opening' && !spot) return void (status.value = t('fpl.no_wall'))
    const [x, y] = toF(s, spot ? spot.at : p)
    const el: PlanElement = { kind: m.kind, ...(m.style ? { style: m.style } : {}), x, y }
    if (m.what === 'furniture') {
      const by = againstWall(rooms.value, s, el, p, 0.5)
      if (by) {
        ;[el.x, el.y] = toF(s, by.at)
        setValue('furniture', el, 'turn', by.turn)
      }
      furniture.value.push(el)
      choose('furniture', furniture.value.length - 1)
    } else {
      openings.value.push(el)
      choose('opening', openings.value.length - 1)
    }
  }
  const at = sel.value!
  remember()
  status.value = t('fp.room_added', { name: label(at.what, at.i) })
  await nextTick()
  stage.value?.querySelector<HTMLElement>(`[data-at="${at.what}-${at.i}"]`)?.focus()
}
function label(what: What, i: number): string {
  if (what === 'room') return roomName(rooms.value[i]!)
  if (what === 'item') return itemName(items.value[i]!)
  return what === 'opening' ? nameOf(openings.value[i]!, 'opening') : nameOf(furniture.value[i]!, 'furniture')
}
function remove() {
  const s = sel.value
  if (!s) return
  status.value = t('fp.removed', { name: label(s.what, s.i) })
  ;({ room: rooms.value, opening: openings.value, furniture: furniture.value, item: items.value })[s.what].splice(s.i, 1)
  sel.value = null
  stage.value?.focus()
}
function copy() {
  const e = piece.value ?? opening.value
  if (!e || full(sel.value!.what)) return
  const all = piece.value ? furniture.value : openings.value
  const s = size.value
  const p = toM(s, [e.x, e.y])
  const next = { ...e }
  const moved: XY = [p[0] + 0.5, p[1] + (piece.value ? 0.3 : 0)]
  ;[next.x, next.y] = toF(s, piece.value ? moved : (onWall(rooms.value, s, moved)?.at ?? moved))
  all.push(next)
  choose(sel.value!.what, all.length - 1)
}

// ---- moving things by hand ----

type Drag =
  | { kind: 'corner'; at: [number, number][] }
  | { kind: 'bend'; room: number; wall: number }
  | { kind: 'room'; room: number; from: XY; points: XY[]; moved: boolean }
  | { kind: 'opening' | 'furniture' | 'item'; i: number; off: XY; from: XY; moved: boolean }
  | { kind: 'turn'; i: number }
  | { kind: 'draw'; from: XY }
  | { kind: 'pan'; x: number; y: number; left: number; top: number }
let drag: Drag | null = null
const guide = ref<{ x?: number; y?: number } | null>(null)
const ghost = ref<{ x: number; y: number; w: number; h: number } | null>(null)

function here(e: { clientX: number; clientY: number }): XY {
  const r = stage.value!.getBoundingClientRect()
  if (!r.width || !r.height) return [size.value.w / 2, size.value.d / 2]
  const c = (n: number, max: number) => Math.min(max, Math.max(0, n))
  return [c((e.clientX - r.left) / r.width, 1) * size.value.w, c((e.clientY - r.top) / r.height, 1) * size.value.d]
}
/** How close counts as on it: some twelve pixels, whatever the zoom. */
const reach = () => {
  const r = stage.value?.getBoundingClientRect()
  return r?.width ? (12 / r.width) * size.value.w : 0.15
}
function grab(e: PointerEvent, d: Drag) {
  if (e.button !== 0 || making.value) return
  e.stopPropagation()
  drag = d
  stage.value?.setPointerCapture?.(e.pointerId)
}
/** Moves the view about, when zoomed in. */
function pan(e: PointerEvent) {
  const el = stage.value?.parentElement
  if (el) grab(e, { kind: 'pan', x: e.clientX, y: e.clientY, left: el.scrollLeft, top: el.scrollTop })
}
// Two fingers zoom, whatever they're on.
const fingers = new Map<number, XY>()
let apart: { was: number; zoom: number } | null = null
const spread = () => {
  const [a, b] = [...fingers.values()]
  return a && b ? Math.max(1, dist2(a, b)) : 1
}
const dist2 = (a: XY, b: XY) => Math.hypot(a[0] - b[0], a[1] - b[1])
const zoomTo = (z: number) => (zoom.value = Math.min(4, Math.max(1, z)))
function finger(e: PointerEvent) {
  if (e.pointerType !== 'touch') return
  fingers.set(e.pointerId, [e.clientX, e.clientY])
  if (fingers.size !== 2) return
  e.stopPropagation()
  drag = null
  guide.value = null
  ghost.value = null
  apart = { was: spread(), zoom: zoom.value }
}
function lift(e: PointerEvent) {
  fingers.delete(e.pointerId)
  if (fingers.size < 2) apart = null
}
function wheel(e: WheelEvent) {
  if (!e.ctrlKey && !e.metaKey) return
  e.preventDefault()
  zoomTo(zoom.value * Math.exp(-e.deltaY / 400))
}
function down(e: PointerEvent) {
  if (e.button !== 0) return
  const p = here(e)
  if (making.value?.what === 'room') {
    const all = rooms.value.flatMap((r) => r.points.map((q) => toM(size.value, q)))
    drag = { kind: 'draw', from: snap(p, all, reach()).at }
    stage.value?.setPointerCapture?.(e.pointerId)
  } else if (making.value) void put(making.value, p)
  else {
    sel.value = null
    pan(e)
  }
}
function move(e: PointerEvent) {
  if (fingers.has(e.pointerId)) fingers.set(e.pointerId, [e.clientX, e.clientY])
  if (apart) return void zoomTo((apart.zoom * spread()) / apart.was)
  if (!drag) return
  const s = size.value
  const p = here(e)
  const others = (skip: (i: number, j: number) => boolean) => rooms.value.flatMap((r, i) => r.points.flatMap((q, j) => (skip(i, j) ? [] : [toM(s, q)])))
  if (drag.kind === 'pan') {
    stage.value!.parentElement!.scrollTo(drag.left + drag.x - e.clientX, drag.top + drag.y - e.clientY)
  } else if (drag.kind === 'draw') {
    const to = snap(p, others(() => false), reach())
    guide.value = to
    const f = drag.from
    ghost.value = { x: Math.min(f[0], to.at[0]), y: Math.min(f[1], to.at[1]), w: Math.abs(to.at[0] - f[0]), h: Math.abs(to.at[1] - f[1]) }
  } else if (drag.kind === 'corner') {
    const mine = drag.at
    // Alt moves it freely.
    const to = e.altKey ? { at: p } : snap(p, others((i, j) => mine.some(([a, b]) => a === i && b === j)), reach())
    guide.value = to
    for (const [i, j] of mine) rooms.value[i]!.points[j] = toF(s, to.at)
  } else if (drag.kind === 'bend') bend(rooms.value, drag.room, drag.wall, curveTo(rooms.value[drag.room]!, drag.wall, s, p))
  else if (drag.kind === 'room') {
    const d = drag
    const by: XY = [p[0] - d.from[0], p[1] - d.from[1]]
    if (!d.moved && Math.hypot(...by) < reach() / 2) return
    d.moved = true
    let pts = d.points.map(([x, y]): XY => [x + by[0], y + by[1]])
    // The first of its corners to fall into place takes the rest along.
    const rest = others((i) => i === d.room)
    for (const q of pts) {
      const to = snap(q, rest, reach())
      if (to.x === undefined && to.y === undefined) continue
      const off: XY = [to.at[0] - q[0], to.at[1] - q[1]]
      pts = pts.map(([x, y]) => [x + off[0], y + off[1]])
      break
    }
    rooms.value[d.room]!.points = pts.map((q) => toF(s, q))
  } else if (drag.kind === 'turn') {
    const f = furniture.value[drag.i]!
    setValue('furniture', f, 'turn', turnTo(toM(s, [f.x, f.y]), p, e.altKey))
  } else {
    const d = drag
    if (!d.moved && Math.hypot(p[0] - d.from[0], p[1] - d.from[1]) < reach() / 2) return
    d.moved = true
    const q: XY = [p[0] - d.off[0], p[1] - d.off[1]]
    if (d.kind === 'item') [items.value[d.i]!.x, items.value[d.i]!.y] = toF(s, q)
    else if (d.kind === 'opening') {
      const spot = onWall(rooms.value, s, p)
      if (spot) [openings.value[d.i]!.x, openings.value[d.i]!.y] = toF(s, spot.at)
    } else {
      const f = furniture.value[d.i]!
      const by = e.altKey ? null : againstWall(rooms.value, s, f, q)
      ;[f.x, f.y] = toF(s, by ? by.at : q)
      if (by) setValue('furniture', f, 'turn', by.turn)
    }
  }
}
function up(e: PointerEvent) {
  const d = drag
  drag = null
  guide.value = null
  if (d?.kind === 'draw') {
    const g = ghost.value
    ghost.value = null
    void put({ what: 'room' }, d.from, g && e.type === 'pointerup' ? [d.from[0] === g.x ? g.x + g.w : g.x, d.from[1] === g.y ? g.y + g.h : g.y] : undefined)
  }
  if (d && d.kind !== 'pan') remember()
}
function take(e: PointerEvent, kind: 'opening' | 'furniture' | 'item', i: number) {
  if (making.value) return
  choose(kind, i)
  const at = kind === 'opening' ? openings.value[i]! : kind === 'furniture' ? furniture.value[i]! : items.value[i]!
  const [p, m] = [here(e), toM(size.value, [at.x, at.y])]
  grab(e, { kind, i, off: [p[0] - m[0], p[1] - m[1]], from: p, moved: false })
}
/** A room moves by its name, or by its floor once it's chosen; until then a drag moves the view. */
function takeRoom(e: PointerEvent, i: number, byName = false) {
  if (making.value) return
  const mine = byName || (sel.value?.what === 'room' && sel.value.i === i)
  choose('room', i)
  if (!mine) return pan(e)
  grab(e, { kind: 'room', room: i, from: here(e), points: rooms.value[i]!.points.map((q) => toM(size.value, q)), moved: false })
}

// ---- by keyboard ----

function thingKey(e: KeyboardEvent, what: What, i: number) {
  if (e.key === 'Delete' || e.key === 'Backspace') {
    e.preventDefault()
    choose(what, i)
    return remove()
  }
  const step = arrowStep(e.key, e.shiftKey)
  if (!step) return
  e.preventDefault()
  const [dx, dy] = step
  if (what === 'room') rooms.value[i]!.points = rooms.value[i]!.points.map(([x, y]) => [frac(x + dx), frac(y + dy)])
  else {
    const at = what === 'opening' ? openings.value[i]! : what === 'furniture' ? furniture.value[i]! : items.value[i]!
    const next: XY = [frac(at.x + dx), frac(at.y + dy)]
    const spot = what === 'opening' ? onWall(rooms.value, size.value, toM(size.value, next)) : null
    ;[at.x, at.y] = spot ? toF(size.value, spot.at) : next
    status.value = t('fp.at', { x: Math.round(at.x * 100), y: Math.round(at.y * 100) })
  }
}
function cornerKey(e: KeyboardEvent, i: number, j: number) {
  const r = rooms.value[i]!
  if ((e.key === 'Delete' || e.key === 'Backspace') && r.points.length > 3) {
    e.preventDefault()
    dropCorner(r, j)
    return
  }
  const step = arrowStep(e.key, e.shiftKey)
  if (!step) return
  e.preventDefault()
  for (const [a, b] of sharedCorners(rooms.value, i, j)) {
    const q = rooms.value[a]!.points[b]!
    rooms.value[a]!.points[b] = [frac(q[0] + step[0]), frac(q[1] + step[1])]
  }
}
function bendKey(e: KeyboardEvent, i: number, w: number) {
  const by = { ArrowUp: 0.05, ArrowRight: 0.05, ArrowDown: -0.05, ArrowLeft: -0.05 }[e.key]
  if (!by) return
  e.preventDefault()
  bend(rooms.value, i, w, (rooms.value[i]!.curves?.[w] ?? 0) + by)
}
function keys(e: KeyboardEvent) {
  if (e.key === 'Escape' && making.value) {
    e.stopPropagation()
    making.value = null
  } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z' && !(e.target as Element).matches('input:not([type=color]), textarea')) {
    e.preventDefault()
    go(!e.shiftKey)
  }
}

// ---- what's drawn ----

const path = (r: PlanRoom) => outline(r, props.ratio).points.map((q) => toM(size.value, q).join(',')).join(' ')
const drawnOpenings = computed(() =>
  openings.value.map((o) => {
    const v = valuesOf('opening', o)
    const spot = onWall(rooms.value, size.value, toM(size.value, [o.x, o.y]), v.width as number)
    const p = spot && spot.dist < 0.6 ? spot : { at: toM(size.value, [o.x, o.y]), angle: 0, bow: 0 }
    const w = v.width as number
    const leaves = o.kind !== 'door' ? [] : leavesOf(v, v.way === 'sliding' ? 0.12 : 0.55).map((l) => ({ x1: l.x - (Math.cos(l.turn) * l.width) / 2, y1: l.z + (Math.sin(l.turn) * l.width) / 2, x2: l.x + (Math.cos(l.turn) * l.width) / 2, y2: l.z - (Math.sin(l.turn) * l.width) / 2 }))
    const bars = o.kind !== 'window' ? [] : Array.from({ length: (v.panels as number) + 1 }, (_, k) => -w / 2 + (w * k) / (v.panels as number))
    // Over the wall it's cut in, all the way out when that's a curved one.
    const hole = { y: -0.11 - Math.max(0, p.bow * 1.05), height: 0.22 + Math.abs(p.bow * 1.05) }
    return { o, at: p.at, angle: p.angle, w, leaves, bars, hole }
  }),
)
const drawnPieces = computed(() =>
  furniture.value.map((f) => {
    const look = lookOf(f)
    return { f, at: toM(size.value, [f.x, f.y]), turn: look.turn, foot: footprintOf(f), color: look.colors[0], picture: sketch(look, 'above') }
  }),
)
/** For drawing: what lies on the floor goes under the rest. */
const rugsFirst = computed(() => [...drawnPieces.value].sort((a, b) => Number(b.f.kind === 'rug') - Number(a.f.kind === 'rug')))
const pct = (p: XY) => ({ left: `${(p[0] / size.value.w) * 100}%`, top: `${(p[1] / size.value.d) * 100}%` })
const boxAt = (p: XY, w: number, h: number, angle: number) => ({ ...pct(p), width: `${(w / size.value.w) * 100}%`, height: `${(h / size.value.d) * 100}%`, transform: `translate(-50%, -50%) rotate(${angle}deg)` })
const turnHandle = computed(() => {
  const s = sel.value?.what === 'furniture' ? drawnPieces.value[sel.value.i] : null
  if (!s) return null
  const a = (s.turn * Math.PI) / 180
  const r = s.foot.d / 2 + reach() * 2.2
  return pct([s.at[0] - Math.sin(a) * r, s.at[1] + Math.cos(a) * r])
})
const zoom = ref(1)
const picture = ref(true)
const real = computed(() => (room.value ? wallLength(room.value, Math.min(wall.value, room.value.points.length - 1), size.value) : 0))
function setReal(ev: Event) {
  const n = Number((ev.target as HTMLInputElement).value)
  if (n > 0) opt.value.width_m = rescaled(size.value.w, real.value, meters(n, unit.value))
}
function setRoom(key: 'material' | 'tint' | 'wall_color' | 'floor_color', value: string, usual = '') {
  const r = room.value as unknown as Record<string, unknown>
  if (value === usual) delete r[key]
  else r[key] = value
}
function setOpen(on: boolean) {
  if (on) room.value!.open = true
  else delete room.value!.open
}

// ---- the 3D side ----

const side = ref<'plan' | '3d'>('plan')
const no3d = ref(false)
const time = ref<'now' | 'day' | 'night'>('now')
const things = ref<'now' | 'on' | 'off'>('now')
const pretend = computed<Pretend>(() => ({ sun: time.value === 'now' ? undefined : time.value, on: things.value === 'now' ? undefined : things.value === 'on' }))
const previewRooms = computed(() => (preview.value.rooms ?? []).map((r, i) => ({ key: `${i}`, name: roomName(r), note: '', tint: roomTint({ ...r, tint: 'none' }, []) })))
</script>

<template>
  <Sheet :open="true" fullscreen labelledby="planner-title" @close="emit('close')">
    <div class="planner" :class="{ phone }" data-testid="planner" @keydown="keys">
      <div class="bar">
        <h2 id="planner-title">{{ t('fpl.title') }}</h2>
        <button type="button" class="icon-btn" :disabled="!undoable[0]" :aria-label="t('fpl.undo')" @click="go(true)"><Icon name="undo" :size="18" /></button>
        <button type="button" class="icon-btn" :disabled="!undoable[1]" :aria-label="t('fpl.redo')" @click="go(false)"><Icon name="redo" :size="18" /></button>
        <span class="grow"></span>
        <template v-if="!phone || side === 'plan'">
          <button v-if="src" type="button" class="btn btn-small btn-ghost" :aria-pressed="picture" @click="picture = !picture">{{ t('fpl.picture') }}</button>
          <button type="button" class="icon-btn" :disabled="zoom <= 1" :aria-label="t('fp.zoom_out')" @click="zoomTo(zoom / 1.4)"><Icon name="minus" :size="18" /></button>
          <button type="button" class="icon-btn" :disabled="zoom >= 4" :aria-label="t('fp.zoom_in')" @click="zoomTo(zoom * 1.4)"><Icon name="plus" :size="18" /></button>
        </template>
        <button v-if="phone" type="button" class="btn btn-small" :aria-pressed="side === '3d'" @click="side = side === '3d' ? 'plan' : '3d'">{{ side === '3d' ? t('fp.plan') : '3D' }}</button>
        <button type="button" class="btn btn-primary btn-small" data-testid="planner-done" @click="emit('close')">{{ t('fpl.done') }}</button>
      </div>

      <div v-show="!phone || side === 'plan'" class="paper">
        <div
          ref="stage"
          class="stage"
          :class="{ making }"
          :style="{ '--ar': ratio, '--zoom': zoom, '--m': `${100 / size.w}%` }"
          tabindex="-1"
          data-testid="planner-stage"
          @pointerdown.capture="finger"
          @pointerup.capture="lift"
          @pointercancel.capture="lift"
          @wheel="wheel"
          @pointerdown="down"
          @pointermove="move"
          @pointerup="up"
          @pointercancel="up"
        >
          <img v-if="src && picture" class="picture" :src="src" alt="" draggable="false" />
          <svg class="drawing" :viewBox="`0 0 ${size.w} ${size.d}`" preserveAspectRatio="none" aria-hidden="true">
            <polygon v-for="(r, i) in rooms" :key="`r${i}`" :points="path(r)" class="room" :class="{ on: sel?.what === 'room' && sel.i === i, open: r.open }" :style="r.floor_color ? { fill: r.floor_color } : undefined" @pointerdown="takeRoom($event, i)" />
            <g v-for="(p, i) in rugsFirst" :key="`f${i}`" class="piece" :transform="`translate(${p.at[0]} ${p.at[1]}) rotate(${p.turn})`">
              <image v-if="p.picture" :href="p.picture" :x="-p.foot.w / 2" :y="-p.foot.d / 2" :width="p.foot.w" :height="p.foot.d" preserveAspectRatio="none" />
              <rect v-else :x="-p.foot.w / 2" :y="-p.foot.d / 2" :width="p.foot.w" :height="p.foot.d" :fill="p.color" rx="0.03" />
            </g>
            <g v-for="(d, i) in drawnOpenings" :key="`o${i}`" class="opening" :class="[d.o.kind, { on: sel?.what === 'opening' && sel.i === i }]" :transform="`translate(${d.at[0]} ${d.at[1]}) rotate(${d.angle})`">
              <rect :x="-d.w / 2" :y="d.hole.y" :width="d.w" :height="d.hole.height" class="hole" />
              <line v-for="(l, k) in d.leaves" :key="k" v-bind="l" class="leaf" />
              <template v-if="d.o.kind === 'window'">
                <line :x1="-d.w / 2" y1="0" :x2="d.w / 2" y2="0" class="leaf" />
                <line v-for="(x, k) in d.bars" :key="k" :x1="x" y1="-0.11" :x2="x" y2="0.11" class="leaf" />
              </template>
            </g>
            <rect v-if="ghost" :x="ghost.x" :y="ghost.y" :width="ghost.w" :height="ghost.h" class="ghost" />
            <line v-if="guide?.x !== undefined" :x1="guide.x" y1="0" :x2="guide.x" :y2="size.d" class="guide" />
            <line v-if="guide?.y !== undefined" x1="0" :y1="guide.y" :x2="size.w" :y2="guide.y" class="guide" />
          </svg>

          <button v-for="(r, i) in rooms" :key="`rb${i}`" type="button" class="rname" :data-at="`room-${i}`" :class="{ on: sel?.what === 'room' && sel.i === i }" :style="pct(toM(size, centroid(r.points)))" :aria-pressed="sel?.what === 'room' && sel.i === i" @pointerdown="takeRoom($event, i, true)" @click="choose('room', i)" @keydown="thingKey($event, 'room', i)">{{ roomName(r) }}</button>
          <button
            v-for="(p, i) in drawnPieces"
            :key="`fb${i}`"
            type="button"
            class="thing"
            :class="{ on: sel?.what === 'furniture' && sel.i === i, rug: p.f.kind === 'rug' }"
            :data-at="`furniture-${i}`"
            :style="boxAt(p.at, p.foot.w, p.foot.d, p.turn)"
            :aria-pressed="sel?.what === 'furniture' && sel.i === i"
            :aria-label="nameOf(p.f, 'furniture')"
            @pointerdown="take($event, 'furniture', i)"
            @click="choose('furniture', i)"
            @keydown="thingKey($event, 'furniture', i)"
          ></button>
          <button
            v-for="(d, i) in drawnOpenings"
            :key="`ob${i}`"
            type="button"
            class="thing wall"
            :class="{ on: sel?.what === 'opening' && sel.i === i }"
            :data-at="`opening-${i}`"
            :style="boxAt(d.at, d.w, 0.42, d.angle)"
            :aria-pressed="sel?.what === 'opening' && sel.i === i"
            :aria-label="nameOf(d.o, 'opening')"
            @pointerdown="take($event, 'opening', i)"
            @click="choose('opening', i)"
            @keydown="thingKey($event, 'opening', i)"
          ></button>
          <button
            v-for="(it, i) in items"
            :key="`ib${i}`"
            type="button"
            class="pin"
            :class="{ on: sel?.what === 'item' && sel.i === i }"
            :data-at="`item-${i}`"
            :style="pct(toM(size, [it.x, it.y]))"
            :aria-pressed="sel?.what === 'item' && sel.i === i"
            :aria-label="itemName(it)"
            @pointerdown="take($event, 'item', i)"
            @click="choose('item', i)"
            @keydown="thingKey($event, 'item', i)"
          >
            <Icon :name="itemLook(hass.entities[it.entity], it.icon).icon" :size="14" />
          </button>
          <template v-if="room && sel">
            <button
              v-for="(_, w) in room.points"
              :key="`b${w}`"
              type="button"
              class="bend"
              :class="{ on: wall === w }"
              :style="pct(wallMiddle(room, w, size))"
              :aria-label="t('fpl.bend', { n: w + 1 })"
              data-testid="plan-bend"
              @focus="wall = w"
              @pointerdown="wall = w; grab($event, { kind: 'bend', room: sel.i, wall: w })"
              @keydown="bendKey($event, sel.i, w)"
            ><span aria-hidden="true">{{ long(wallLength(room, w, size)) }}</span></button>
            <button
              v-for="(q, c) in room.points"
              :key="`c${c}`"
              type="button"
              class="corner"
              :style="pct(toM(size, q))"
              :aria-label="t('fp.corner', { n: c + 1, count: room.points.length, name: roomName(room) })"
              @pointerdown="grab($event, { kind: 'corner', at: sharedCorners(rooms, sel.i, c) })"
              @keydown="cornerKey($event, sel.i, c)"
            ></button>
          </template>
          <span v-if="turnHandle && sel" class="turn" :style="turnHandle" aria-hidden="true" @pointerdown="grab($event, { kind: 'turn', i: sel.i })"><Icon name="restart" :size="13" /></span>
        </div>
      </div>

      <section v-if="!phone || side === '3d'" class="house" :aria-label="t('fpl.preview')">
        <Plan3d v-if="!no3d" :opt="preview" :ratio="ratio" :items="[]" :rooms="previewRooms" :pretend="pretend" @failed="(w) => (no3d = w !== 'slow')" />
        <p v-else class="hint">{{ t('fp.no_3d') }}</p>
        <div v-if="!no3d" class="try">
          <select v-model="time" class="input" :aria-label="t('fpl.light')">
            <option value="now">{{ t('fpl.time_now') }}</option>
            <option value="day">{{ t('fpl.time_day') }}</option>
            <option value="night">{{ t('fpl.time_night') }}</option>
          </select>
          <select v-model="things" class="input" :aria-label="t('fpl.things')">
            <option value="now">{{ t('fpl.things_now') }}</option>
            <option value="on">{{ t('fpl.things_on') }}</option>
            <option value="off">{{ t('fpl.things_off') }}</option>
          </select>
        </div>
      </section>

      <div class="side">
        <div class="tabs" role="group" :aria-label="t('fpl.title')">
          <button type="button" :aria-pressed="tab === 'add'" :class="{ on: tab === 'add' }" @click="tab = 'add'">{{ t('fp.add_short') }}</button>
          <button type="button" :aria-pressed="tab === 'edit'" :class="{ on: tab === 'edit' }" @click="tab = 'edit'">{{ sel ? label(sel.what, sel.i) : t('fpl.settings') }}</button>
        </div>
        <p v-if="making" class="hint making" data-testid="planner-hint">{{ t(making.what === 'room' ? 'fpl.draw_hint' : 'fpl.place_hint') }}</p>
        <p class="visually-hidden" role="status" aria-live="polite">{{ status }}</p>

        <div v-if="tab === 'add'" class="panel">
          <div class="shelves" role="group" :aria-label="t('fp.add_short')">
            <button v-for="s in SHELVES" :key="s" type="button" class="chip" :aria-pressed="shelf === s" :class="{ on: shelf === s }" :data-testid="`shelf-${s}`" @click="shelf = s; query = ''">{{ say('fpl.shelf', s) }}</button>
          </div>
          <template v-if="shelf === 'rooms'">
            <p class="hint">{{ t('fpl.rooms_hint') }}</p>
            <button type="button" class="btn btn-small" :class="{ armed: making?.what === 'room' }" :disabled="full('room')" data-testid="planner-room" @click="pick({ what: 'room' }, $event)"><Icon name="plus" :size="15" /> {{ t('fpl.draw_room') }}</button>
          </template>
          <div v-else-if="shelf === 'openings'" class="tiles">
            <p v-if="!rooms.length" class="hint wide">{{ t('fpl.no_wall') }}</p>
            <button v-for="d in doorsAndWindows" :key="d.kind + d.style" type="button" class="tile" :disabled="full('opening') || !rooms.length" :class="{ armed: same(making, { what: 'opening', kind: d.kind, style: d.style }) }" :data-testid="`make-${d.kind}-${d.style ?? 'usual'}`" @click="pick({ what: 'opening', kind: d.kind, style: d.style }, $event)">
              <svg class="thumb" :viewBox="`${-d.look.w / 2 - 0.1} ${-d.look.h - 0.1} ${d.look.w + 0.2} ${d.look.h + 0.2}`" aria-hidden="true">
                <rect v-for="(r, k) in d.look.parts" :key="k" v-bind="r" class="part" />
              </svg>
              <span>{{ d.name }}</span>
            </button>
          </div>
          <template v-else-if="shelf === 'furniture'">
            <input v-model="query" class="input" type="search" :placeholder="t('fpl.find')" :aria-label="t('fpl.find')" />
            <div class="tiles">
              <button v-for="p in pieces" :key="p.kind + p.style" type="button" class="tile" :disabled="full('furniture')" :class="{ armed: same(making, { what: 'furniture', kind: p.kind, style: p.style }) }" :data-testid="`make-${p.kind}${p.style ? `-${p.style}` : ''}`" @click="pick({ what: 'furniture', kind: p.kind, style: p.style }, $event)">
                <img class="thumb look" :src="sketch(lookOf(p), 'corner') || undefined" alt="" draggable="false" />
                <span>{{ p.name }}</span>
              </button>
            </div>
          </template>
          <template v-else>
            <input v-model="query" class="input" type="search" :placeholder="t('fp.find')" :aria-label="t('fp.find')" />
            <ul class="devices">
              <li v-for="e in devices" :key="e.entity_id">
                <button type="button" class="device" :disabled="full('item')" :class="{ armed: same(making, { what: 'item', entity: e.entity_id }) }" @click="pick({ what: 'item', entity: e.entity_id }, $event)">
                  <Icon :name="itemLook(e).icon" :size="16" /> <span>{{ entityName(e) }}</span>
                </button>
              </li>
            </ul>
          </template>
        </div>

        <div v-else class="panel" data-testid="planner-fields">
          <p v-if="!sel" class="hint">{{ t('fpl.nothing') }}</p>
          <template v-if="room">
            <label class="field"><span>{{ t('ct.area') }}</span>
              <select v-model="room.area" class="input"><option v-for="a in hass.areas" :key="a.area_id" :value="a.area_id">{{ a.name }}</option></select>
            </label>
            <div class="row2">
              <label class="field"><span>{{ t('fpl.floor') }}</span>
                <select class="input" :value="room.material ?? 'wood'" @change="setRoom('material', ($event.target as HTMLSelectElement).value, 'wood')"><option v-for="f in ROOM_FLOORS" :key="f" :value="f">{{ say('fpl.floor', f) }}</option></select>
              </label>
              <label class="field"><span>{{ t('fpl.floor_color') }}</span><input class="color" type="color" :value="room.floor_color ?? '#b98a60'" @input="setRoom('floor_color', ($event.target as HTMLInputElement).value)" /></label>
              <label class="field"><span>{{ t('fpl.wall_color') }}</span><input class="color" type="color" :value="room.wall_color ?? '#dcd4c8'" @input="setRoom('wall_color', ($event.target as HTMLInputElement).value)" /></label>
              <label class="field"><span>{{ t('fp.tint') }}</span>
                <select class="input" :value="room.tint ?? 'lights'" @change="setRoom('tint', ($event.target as HTMLSelectElement).value, 'lights')">
                  <option value="lights">{{ t('fp.tint_lights') }}</option><option value="motion">{{ t('fp.tint_motion') }}</option><option value="temperature">{{ t('fp.tint_temperature') }}</option><option value="none">{{ t('fp.tint_none') }}</option>
                </select>
              </label>
            </div>
            <label class="check"><input type="checkbox" :checked="!!room.open" @change="setOpen(($event.target as HTMLInputElement).checked)" /> <span>{{ t('fpl.no_walls') }}</span></label>
            <section class="box">
              <strong>{{ t('fpl.wall', { n: Math.min(wall, room.points.length - 1) + 1 }) }}</strong>
              <label class="field"><span>{{ t('fpl.curve') }}</span>
                <input type="range" min="-1" max="1" step="0.05" :value="room.curves?.[wall] ?? 0" data-testid="plan-curve" @input="bend(rooms, sel!.i, wall, Number(($event.target as HTMLInputElement).value))" />
              </label>
              <label class="field"><span>{{ t('fpl.real', { unit }) }}</span>
                <input class="input" type="number" inputmode="decimal" min="0.1" step="0.01" :value="shown(real, unit)" data-testid="plan-real" @change="setReal" />
              </label>
              <p class="hint">{{ t('fpl.real_hint') }}</p>
              <button type="button" class="btn btn-small btn-ghost" :disabled="room.points.length >= MAX_ROOM_POINTS" @click="addCorner(room, wall)">{{ t('fp.add_corner') }}</button>
            </section>
          </template>
          <ElementFields v-else-if="opening" group="opening" :el="opening" :unit="unit" />
          <ElementFields v-else-if="piece" group="furniture" :el="piece" :unit="unit" />
          <template v-else-if="item">
            <label class="field"><span>{{ t('fpl.looks_like') }}</span>
              <select class="input" :value="body?.kind ?? ''" data-testid="plan-body" @change="setBody(($event.target as HTMLSelectElement).value)">
                <option v-if="!body" value="">{{ t('fpl.icon_only') }}</option>
                <option v-for="k in kindsOf('body')" :key="k" :value="k">{{ say('fpk', k) }}</option>
              </select>
            </label>
            <ElementFields v-if="body" group="body" :el="body" :unit="unit" />
            <p v-else class="hint">{{ t('fpl.attach_hint') }}</p>
          </template>
          <div v-if="sel" class="acts">
            <button v-if="opening || piece" type="button" class="btn btn-small" @click="copy">{{ t('fpl.copy') }}</button>
            <button type="button" class="btn btn-small btn-ghost" data-testid="planner-remove" @click="remove"><Icon name="trash" :size="15" /> {{ t('fp.take_off') }}</button>
          </div>
        </div>
      </div>
    </div>
  </Sheet>
</template>

<style scoped>
.planner {
  display: grid;
  grid-template: auto minmax(0, 1fr) minmax(0, 1fr) / minmax(0, 1fr) 380px;
  grid-template-areas: 'head head' 'paper house' 'paper side';
  height: 100%;
  background: var(--bg);
  color: var(--ink);
}
.bar {
  grid-area: head;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 14px;
  border-bottom: 1px solid var(--line);
}
.bar h2 {
  margin: 0 8px 0 0;
  font-size: var(--t-l, 1.15rem);
  white-space: nowrap;
}
@media (min-width: 1500px) {
  .planner:not(.phone) {
    grid-template-columns: minmax(0, 1fr) 520px;
  }
}
.grow {
  flex: 1;
}
.paper {
  grid-area: paper;
  display: grid;
  place-items: safe center;
  min-width: 0;
  min-height: 0;
  overflow: auto;
  container-type: size;
  padding: 18px;
}
.stage {
  position: relative;
  width: calc((min(100cqw, 100cqh * var(--ar)) - 36px) * var(--zoom, 1));
  aspect-ratio: var(--ar);
  border-radius: var(--radius-s);
  outline: 1px solid var(--line);
  background-color: var(--surface);
  background-image: linear-gradient(color-mix(in oklab, var(--line) 60%, transparent) 1px, transparent 1px), linear-gradient(90deg, color-mix(in oklab, var(--line) 60%, transparent) 1px, transparent 1px);
  /* A square is a meter. */
  background-size: var(--m) calc(var(--m) * var(--ar));
  touch-action: none;
  user-select: none;
}
.stage.making {
  cursor: crosshair;
}
.stage.making button {
  pointer-events: none;
}
.picture,
.drawing {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
}
.picture {
  opacity: 0.45;
  pointer-events: none;
}
.room {
  fill: color-mix(in oklab, var(--accent) 9%, transparent);
  fill-opacity: 0.6;
  stroke: var(--ink);
  stroke-width: 6px;
  stroke-linejoin: round;
  vector-effect: non-scaling-stroke;
  cursor: move;
}
.making .room {
  pointer-events: none;
}
.room.open {
  stroke-width: 1.5px;
  stroke-dasharray: 6 5;
}
.room.on {
  stroke: var(--accent);
}
.piece {
  opacity: 0.92;
  pointer-events: none;
}
.opening {
  pointer-events: none;
}
.hole {
  fill: var(--surface);
}
.gap .hole {
  stroke: var(--ink-muted);
  stroke-dasharray: 4 4;
  stroke-width: 1px;
  vector-effect: non-scaling-stroke;
}
.leaf {
  stroke: var(--ink);
  stroke-width: 2.5px;
  vector-effect: non-scaling-stroke;
}
.window .leaf {
  stroke: color-mix(in oklab, var(--accent) 60%, var(--ink));
  stroke-width: 2px;
}
.opening.on .leaf {
  stroke: var(--accent);
}
.ghost {
  fill: color-mix(in oklab, var(--accent) 20%, transparent);
  stroke: var(--accent);
  stroke-width: 2px;
  vector-effect: non-scaling-stroke;
}
.guide {
  stroke: var(--accent);
  stroke-width: 1px;
  stroke-dasharray: 4 4;
  vector-effect: non-scaling-stroke;
}
.stage button,
.turn {
  position: absolute;
  touch-action: none;
}
.rname {
  transform: translate(-50%, -50%);
  padding: 2px 8px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--surface) 82%, transparent);
  color: var(--ink);
  font-size: var(--t-xs);
  cursor: move;
}
.rname.on {
  background: var(--accent);
  color: var(--accent-ink, #fff);
}
.thing {
  min-width: 14px;
  min-height: 14px;
  border-radius: 4px;
  cursor: move;
}
.thing.on {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}
.thing.wall {
  z-index: 2;
}
.pin {
  z-index: 3;
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  transform: translate(-50%, -50%);
  border: 2px solid var(--surface);
  border-radius: var(--radius-dot);
  background: var(--surface-3, var(--surface-2));
  color: var(--ink);
  box-shadow: var(--elev-1);
  cursor: move;
}
.pin.on {
  background: var(--accent);
  color: var(--accent-ink, #fff);
}
.corner,
.bend {
  z-index: 4;
  transform: translate(-50%, -50%);
}
.corner {
  width: 20px;
  height: 20px;
  border: 3px solid var(--surface);
  border-radius: 50%;
  background: var(--accent);
  cursor: grab;
}
.bend {
  padding: 1px 7px;
  border: 1.5px solid var(--accent);
  border-radius: var(--radius-pill);
  background: var(--surface);
  color: var(--ink);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
  cursor: ns-resize;
}
.bend.on {
  background: var(--accent);
  color: var(--accent-ink, #fff);
}
/* A finger needs more than a mouse does. */
@media (pointer: coarse) {
  .stage .corner::after,
  .stage .bend::after,
  .turn::after {
    content: '';
    position: absolute;
    inset: -11px;
  }
  /* Less for these: they crowd doors and one another. */
  .stage .pin::after {
    content: '';
    position: absolute;
    inset: -5px;
  }
}
.turn {
  z-index: 5;
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  transform: translate(-50%, -50%);
  border: 2px solid var(--surface);
  border-radius: 50%;
  background: var(--accent);
  color: var(--accent-ink, #fff);
  cursor: grab;
}
.house {
  grid-area: house;
  position: relative;
  display: flex;
  min-height: 0;
  border-left: 1px solid var(--line);
  border-bottom: 1px solid var(--line);
}
.house > :deep(.house) {
  height: auto;
  flex: 1;
}
.try {
  position: absolute;
  right: 8px;
  top: 8px;
  z-index: 4;
  display: flex;
  gap: 6px;
}
.try .input {
  min-height: 34px;
  width: auto;
  font-size: var(--t-xs);
}
.side {
  grid-area: side;
  display: flex;
  flex-direction: column;
  min-height: 0;
  border-left: 1px solid var(--line);
}
.tabs {
  display: flex;
  border-bottom: 1px solid var(--line);
}
.tabs button {
  flex: 1;
  min-width: 0;
  min-height: 44px;
  padding: 0 10px;
  overflow: hidden;
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tabs button.on {
  color: var(--ink);
  box-shadow: inset 0 -2px var(--accent);
}
.panel {
  flex: 1;
  min-height: 0;
  overflow: auto;
  overscroll-behavior: contain;
  display: grid;
  align-content: start;
  gap: 12px;
  padding: 14px;
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.hint.making {
  padding: 8px 14px;
  background: color-mix(in oklab, var(--accent) 14%, var(--surface));
  color: var(--ink);
}
.shelves,
.acts {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.chip {
  min-height: 34px;
  padding: 0 0.85em;
  border: 1px solid var(--control-line, var(--line));
  border-radius: var(--radius-pill);
  font-size: var(--t-s);
}
.chip.on {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--accent-ink, #fff);
}
.tiles {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
}
.wide {
  grid-column: 1 / -1;
}
.tile {
  display: grid;
  justify-items: center;
  align-content: center;
  gap: 4px;
  min-height: 62px;
  padding: 8px 4px;
  border: 1px solid var(--line);
  border-radius: var(--radius-s);
  background: var(--surface);
  color: var(--ink);
  font-size: var(--t-xs);
  text-align: center;
}
.tile span {
  color: var(--ink-muted);
}
.tile:disabled {
  opacity: 0.5;
}
.part {
  stroke: var(--ink-muted);
  stroke-width: 1px;
  vector-effect: non-scaling-stroke;
}
.thumb {
  width: 48px;
  height: 40px;
}
.thumb.look {
  width: 60px;
  height: 48px;
}
.armed {
  outline: 2px solid var(--accent);
  outline-offset: -1px;
}
.devices {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.device {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  min-height: 40px;
  padding: 4px 8px;
  border-radius: var(--radius-s);
  text-align: left;
}
.device:hover {
  background: var(--surface-2);
}
.row2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.color {
  width: 100%;
  height: 40px;
  padding: 3px;
  border: 1px solid var(--line);
  border-radius: var(--radius-s);
  background: var(--surface);
}
.check {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-s);
}
.box {
  display: grid;
  gap: 10px;
  padding: 12px;
  border: 1px solid var(--line);
  border-radius: var(--radius-s);
}
.planner.phone {
  grid-template: auto minmax(0, 46%) minmax(0, 1fr) / minmax(0, 1fr);
  grid-template-areas: 'head' 'paper' 'side';
}
.phone .house {
  grid-area: paper;
}
.phone .house,
.phone .side {
  border-left: 0;
}
.phone .paper {
  padding: 10px;
}
.phone .stage {
  width: calc((min(100cqw, 100cqh * var(--ar)) - 20px) * var(--zoom, 1));
}
.phone .bar {
  gap: 2px;
  padding: 6px 10px;
}
.phone .bar h2 {
  margin: 0;
  font-size: var(--t-s);
}
</style>
