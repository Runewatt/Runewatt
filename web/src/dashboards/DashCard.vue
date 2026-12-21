<script setup lang="ts">
import { computed, type Component } from 'vue'
import Icon from '@/components/Icon.vue'
import EntityCard from '@/components/cards/EntityCard.vue'
import { useHass } from '@/stores/hass'
import type { Card, CardType } from './types'
import type { CompiledTheme } from './theme'
import CardMissing from './cards/CardMissing.vue'
import ToggleCard from './cards/ToggleCard.vue'
import SliderCard from './cards/SliderCard.vue'
import GaugeCard from './cards/GaugeCard.vue'
import ChartCard from './cards/ChartCard.vue'
import ListCard from './cards/ListCard.vue'
import ButtonRowCard from './cards/ButtonRowCard.vue'
import ValueTextCard from './cards/ValueTextCard.vue'
import ImageCard from './cards/ImageCard.vue'
import GlanceCard from './cards/GlanceCard.vue'
import ButtonCard from './cards/ButtonCard.vue'
import AreaCard from './cards/AreaCard.vue'
import WeatherCard from './cards/WeatherCard.vue'
import { fitWidth, kindOf } from './fit'
import MarkdownCard from './cards/MarkdownCard.vue'
import LogbookCard from './cards/LogbookCard.vue'
import StatisticCard from './cards/StatisticCard.vue'
import AlarmPanelCard from './cards/AlarmPanelCard.vue'
import ClockCard from './cards/ClockCard.vue'
import MapCard from './cards/MapCard.vue'
import CalendarCard from './cards/CalendarCard.vue'
import ComingUpCard from './cards/ComingUpCard.vue'
import CodeCard from './cards/CodeCard.vue'
import PluginCard from './cards/PluginCard.vue'
import HomeClimateCard from './cards/HomeClimateCard.vue'
import MoodCard from './cards/MoodCard.vue'
import SlideshowCard from './cards/SlideshowCard.vue'
import TodoCard from './cards/TodoCard.vue'
import PeopleCard from './cards/PeopleCard.vue'
import FloorplanCard from './cards/FloorplanCard.vue'
import DeviceCard from './cards/DeviceCard.vue'
import PowerFlowCard from './cards/PowerFlowCard.vue'
import TapSurface from './TapSurface.vue'
import { TAP_TYPES, allHold, cardTitle, describeConditions } from './model'
import { t } from '@/i18n'
import { useConditionContext } from './useVisibility'

const props = defineProps<{
  card: Card
  compiled: CompiledTheme | null
  cols: number
  /** The columns the section was laid out for; narrower, cards keep their share (fit.ts). */
  design?: number
  editing?: boolean
  areaName?: string
  dragging?: boolean
}>()
const emit = defineEmits<{ settings: []; remove: []; resize: [dw: number, dh: number]; dragstart: [ev: DragEvent]; dragend: []; step: [step: number]; finger: [ev: PointerEvent] }>()
const hass = useHass()

const BY_TYPE: Record<Exclude<CardType, 'tile'>, Component> = {
  toggle: ToggleCard,
  slider: SliderCard,
  gauge: GaugeCard,
  chart: ChartCard,
  list: ListCard,
  'button-row': ButtonRowCard,
  'value-text': ValueTextCard,
  image: ImageCard,
  glance: GlanceCard,
  button: ButtonCard,
  area: AreaCard,
  weather: WeatherCard,
  markdown: MarkdownCard,
  logbook: LogbookCard,
  statistic: StatisticCard,
  'alarm-panel': AlarmPanelCard,
  clock: ClockCard,
  map: MapCard,
  calendar: CalendarCard,
  'coming-up': ComingUpCard,
  code: CodeCard,
  plugin: PluginCard,
  climate: HomeClimateCard,
  mood: MoodCard,
  slideshow: SlideshowCard,
  todo: TodoCard,
  people: PeopleCard,
  floorplan: FloorplanCard,
  device: DeviceCard,
  'power-flow': PowerFlowCard,
}
// Area cards place their own tap surface (their light chip stays a separate control).
const wrapsTap = computed(() => TAP_TYPES.includes(props.card.type) && props.card.type !== 'area')
const cond = useConditionContext()
const shown = computed(() => allHold(props.card.visible, cond.value))

const w = computed(() => fitWidth(props.card.w ?? 1, props.design ?? props.cols, props.cols, kindOf(props.card.type, props.card.entity)))
// A picture beside another on a phone (two columns) would be a tall strip at its full height:
// one row less keeps it a picture. Wider screens and full-width pictures keep their height.
const h = computed(() => {
  const own = props.card.h ?? 1
  return props.card.type === 'image' && props.cols <= 2 && w.value < props.cols && own >= 2 ? own - 1 : own
})
const vars = computed(() => (props.compiled ? props.compiled.card(props.card.type, props.card.theme_overrides) : {}))
const entity = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
// A tile with its own title shows it in place of the entity's name ("Patio Speakers" among others).
const tileEntity = computed(() => {
  const e = entity.value
  return e && props.card.title ? { ...e, attributes: { ...e.attributes, friendly_name: props.card.title } } : e
})
// The grip moves the card from the keyboard too: arrows one place, Home and End to either end.
const STEPS: Record<string, number> = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1, Home: -Infinity, End: Infinity }
function gripKey(ev: KeyboardEvent) {
  const step = STEPS[ev.key]
  if (step === undefined || ev.altKey || ev.ctrlKey || ev.metaKey) return
  ev.preventDefault()
  emit('step', step)
}
const label = computed(() => props.card.title || (entity.value?.attributes.friendly_name as string | undefined) || props.card.entity || cardTitle(props.card.type))
</script>

<template>
  <div
    v-if="shown || editing"
    class="cell"
    :class="{ editing, dragging, [`t-${card.type}`]: true, 'hidden-now': !shown }"
    :style="{ ...vars, gridColumn: `span ${w}`, gridRow: `span ${h}`, '--rows': h }"
    :data-card-id="card.id"
  >
    <div class="content" :inert="editing || undefined">
      <template v-if="card.type === 'tile'">
        <EntityCard v-if="tileEntity" :entity="tileEntity" :area-name="areaName" class="fill" />
        <CardMissing v-else :entity="card.entity" />
      </template>
      <TapSurface v-else-if="wrapsTap" :card="card">
        <component :is="BY_TYPE[card.type]" :card="card" />
      </TapSurface>
      <component :is="BY_TYPE[card.type]" v-else :card="card" />
    </div>
    <span v-if="editing && card.visible" class="vis" :title="describeConditions(card.visible)">
      <Icon name="eye" :size="13" /> {{ shown ? t('dc.shown_when') : t('dc.hidden_now') }}
    </span>
    <div v-if="editing" class="chrome">
      <div class="handle">
        <button
          class="grip"
          type="button"
          draggable="true"
          :aria-label="t('dc.move', { card: label })"
          :title="t('dc.drag_keys')"
          aria-keyshortcuts="ArrowLeft ArrowRight ArrowUp ArrowDown Home End"
          @keydown="gripKey"
          @dragstart="(e) => emit('dragstart', e)"
          @dragend="emit('dragend')"
          @pointerdown="(e) => emit('finger', e)"
        >
          <Icon name="drag" :size="16" />
          <span class="what">{{ cardTitle(card.type) }}</span>
        </button>
      </div>
      <div class="tools">
        <button class="tool" type="button" :aria-label="t('dc.narrower', { card: label })" :disabled="(card.w ?? 1) <= 1" @click="emit('resize', -1, 0)"><Icon name="minus" :size="15" /></button>
        <span class="size" aria-live="polite">{{ card.w ?? 1 }}×{{ card.h ?? 1 }}</span>
        <button class="tool" type="button" :aria-label="t('dc.wider', { card: label })" :disabled="(card.w ?? 1) >= 12" @click="emit('resize', 1, 0)"><Icon name="plus" :size="15" /></button>
        <button class="tool" type="button" :aria-label="t('dc.taller', { card: label })" :disabled="(card.h ?? 1) >= 6" @click="emit('resize', 0, 1)"><Icon name="down" :size="15" /></button>
        <button class="tool" type="button" :aria-label="t('dc.shorter', { card: label })" :disabled="(card.h ?? 1) <= 1" @click="emit('resize', 0, -1)"><Icon name="up" :size="15" /></button>
      </div>
      <div class="corner">
        <button class="tool solid" type="button" :aria-label="t('dc.edit', { card: label })" @click="emit('settings')"><Icon name="edit" :size="15" /></button>
        <button class="tool solid danger" type="button" :aria-label="t('dc.remove', { card: label })" @click="emit('remove')"><Icon name="trash" :size="15" /></button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.cell {
  position: relative;
  min-width: 0;
  /* Rows are as tall as a card's rows need (DashSection's grid sizes rows to their cells). */
  min-height: calc(var(--rows, 1) * var(--row-min, 136px) + (var(--rows, 1) - 1) * var(--dash-gap, 12px));
  display: flex;
  container-type: inline-size;
}
/* A one-row strip of untitled buttons is a toolbar: as tall as its buttons, not a card's row. */
.cell:not(.editing):has(.buttons.chips.untitled) {
  min-height: 0;
}
/* On a phone a floor plan is as tall as its picture at the card's width (FloorplanCard.vue), not its rows. */
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .cell:not(.editing).t-floorplan {
    min-height: 0;
  }
}
/* Narrow cards keep just the grip; the card type is in its accessible name. */
@container (max-width: 230px) {
  .what {
    display: none;
  }
  .grip {
    padding: 0 8px;
  }
}
.content {
  flex: 1;
  display: flex;
  min-width: 0;
}
.content > :deep(*) {
  flex: 1;
  min-width: 0;
}
.content :deep(.tile) {
  height: 100%;
  border-radius: var(--radius-m);
  backdrop-filter: blur(var(--card-blur, 0px));
}
/* Device tiles span via the cell, not their own class. */
.content :deep(.tile.span-2) {
  grid-column: auto;
}
.editing .content {
  opacity: 0.92;
  transition: opacity 160ms;
}
.editing {
  outline: 1.5px dashed color-mix(in oklab, var(--accent) 70%, transparent);
  outline-offset: 3px;
  border-radius: calc(var(--radius-m) + 3px);
}
.editing:hover,
.editing:focus-within {
  outline-style: solid;
  outline-color: var(--accent);
}
.dragging {
  opacity: 0.35;
}
.hidden-now .content {
  opacity: 0.4;
  filter: saturate(0.3);
}
.vis {
  position: absolute;
  left: 50%;
  top: 8px;
  transform: translateX(-50%);
  z-index: 2;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 3px 9px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  color: var(--ink);
  box-shadow: var(--elev-1);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  white-space: nowrap;
  pointer-events: auto;
}
.chrome {
  position: absolute;
  inset: 0;
  display: grid;
  grid-template-rows: auto 1fr auto;
  padding: 8px;
  pointer-events: none;
  border-radius: var(--radius-m);
  /* An even veil so the controls read clearly over any card or theme. */
  background: color-mix(in oklab, var(--bg) 52%, transparent);
}
.chrome > * {
  pointer-events: auto;
}
.handle {
  justify-self: start;
  max-width: calc(100% - 76px);
  min-width: 0;
}
.grip {
  display: flex;
  align-items: center;
  gap: 6px;
  max-width: 100%;
  height: 30px;
  padding: 0 12px 0 8px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  color: var(--ink);
  box-shadow: var(--elev-1);
  cursor: grab;
  /* A finger on the grip moves the card (fingerDrag.ts) instead of scrolling the page. */
  touch-action: none;
}
.grip:active {
  cursor: grabbing;
}
.what {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.tools {
  grid-row: 3;
  justify-self: start;
  display: flex;
  align-items: center;
  gap: 2px;
  padding: 3px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  box-shadow: var(--elev-1);
}
/* Size controls appear on hover or focus; touch screens always show them. */
.tools {
  opacity: 0;
  transform: translateY(4px);
  transition: opacity 140ms, transform 140ms;
}
.cell:hover .tools,
.cell:focus-within .tools {
  opacity: 1;
  transform: none;
}
@media (hover: none) {
  .tools {
    opacity: 1;
    transform: none;
  }
}
@media (prefers-reduced-motion: reduce) {
  .tools {
    transition: none;
  }
}
.size {
  min-width: 34px;
  text-align: center;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  font-variant-numeric: tabular-nums;
}
.corner {
  position: absolute;
  top: 8px;
  right: 8px;
  display: flex;
  gap: 6px;
}
.tool {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border-radius: var(--radius-dot);
  color: var(--ink);
}
.tool:hover {
  background: var(--surface-2);
}
.tool[disabled] {
  opacity: 0.35;
}
.tool.solid {
  background: var(--surface);
  box-shadow: var(--elev-1);
}
.tool.danger:hover {
  background: var(--danger-soft);
  color: var(--danger);
}
</style>
