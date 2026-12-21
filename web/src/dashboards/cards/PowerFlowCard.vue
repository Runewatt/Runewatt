<script setup lang="ts">
// The home's power, live, on a drawing of the house (art/house.ts): solar panels on the roof, a
// battery on the side wall, the grid's pole out back. Each line carries a moving dash in its own
// color, toward the home or back out, faster with more power; idle lines rest. Each reading sits
// beside what it reads, and a tap on one opens that sensor. The drawing takes the theme's colors.
// Sensors come from the card's options, or are found by their power device class (powerflow.ts).
import { computed, h, type VNode } from 'vue'
import '@/art/art.css'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { locale, t } from '@/i18n'
import type { Card } from '../types'
import { ANCHORS, FLOWS, HOUSE_VIEWBOX, drawHouse, type FlowPart } from '@/art/house'
import { findSensors, flowFigures, formatPower, type FlowSensors } from '@/art/powerflow'
import type { Shape } from '@/art/iso'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const opt = computed(() => props.card.options ?? {})

const sensors = computed<FlowSensors>(() =>
  findSensors({ solar: opt.value.solar, grid: opt.value.grid, battery: opt.value.battery, battery_level: opt.value.battery_level, home: opt.value.home }, Object.values(hass.entities)),
)
const fig = computed(() => flowFigures(sensors.value, hass.entities, { grid: opt.value.invert_grid, battery: opt.value.invert_battery }))
const none = computed(() => !fig.value.has.solar && !fig.value.has.grid && !fig.value.has.battery && !sensors.value.home)

const vb = HOUSE_VIEWBOX
const shapes = computed(() => drawHouse({ solar: fig.value.has.solar || none.value, battery: fig.value.has.battery, level: fig.value.level === null ? 0.5 : fig.value.level / 100 }))
const render = (s: Shape): VNode => h(s.el, s.a, s.c?.map(render))
const House = () => shapes.value.map(render)

const parts = computed(() => (['solar', 'grid', 'battery', 'home'] as FlowPart[]).filter((p) => (p === 'home' ? fig.value.flows.home.w !== null : fig.value.has[p])))

/** What a reading's label says under its figure. */
function caption(p: FlowPart): string {
  const f = fig.value.flows[p]
  if (p === 'grid') return f.dir === 'in' ? t('pf.importing') : f.dir === 'out' ? t('pf.exporting') : t('pf.balanced')
  if (p === 'battery') {
    const lvl = fig.value.level !== null ? ` · ${fig.value.level}%` : ''
    return (f.dir === 'in' ? t('pf.discharging') : f.dir === 'out' ? t('pf.charging') : t('pf.idle')) + lvl
  }
  return p === 'solar' ? t('pf.solar') : t('pf.home')
}
const sensorOf = (p: FlowPart) => sensors.value[p]
function label(p: FlowPart): string {
  const w = fig.value.flows[p].w
  return w === null ? '—' : formatPower(w, locale.value)
}
const summary = computed(() => (fig.value.self !== null ? t('pf.self', { pct: fig.value.self }) : ''))
const open = (p: FlowPart) => {
  const id = sensorOf(p)
  if (id) ui.openEntity(id)
}
</script>

<template>
  <div class="dcard powerflow">
    <div class="head">
      <span class="dcard-title">{{ card.title || t('ct.power-flow') }}</span>
      <span v-if="summary" class="dcard-meta">{{ summary }}</span>
    </div>
    <div class="dcard-stage stage">
      <div class="scene" :style="{ '--ar': vb.w / vb.h }">
        <svg class="rw-art house" :viewBox="`${vb.x} ${vb.y} ${vb.w} ${vb.h}`" preserveAspectRatio="xMidYMid meet" aria-hidden="true" focusable="false">
          <House />
          <g class="flows">
            <template v-for="p in parts" :key="p">
              <polyline class="track" :class="p" :points="FLOWS[p]" />
              <polyline
                class="dash"
                :class="[p, fig.flows[p].dir]"
                :points="FLOWS[p]"
                :style="{ animationDuration: `${fig.flows[p].speed}s` }"
              />
            </template>
          </g>
        </svg>
        <button
          v-for="p in parts"
          :key="`l-${p}`"
          type="button"
          class="chip"
          :class="[p, fig.flows[p].dir]"
          :style="{ left: `${ANCHORS[p][0] * 100}%`, top: `${ANCHORS[p][1] * 100}%` }"
          :disabled="!sensorOf(p)"
          @click="open(p)"
        >
          <span class="cap">{{ caption(p) }}</span>
          <span class="val">{{ label(p) }}</span>
        </button>
      </div>
      <p v-if="none" class="empty">{{ t('pf.none') }}</p>
    </div>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.powerflow {
  --flow-solar: var(--state-light, #f5a524);
  --flow-grid: var(--state-cool, #1d6fd8);
  --flow-battery: var(--state-locked, #1f7a4d);
  --flow-home: var(--accent);
}
.head {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 2px 10px;
}
.stage {
  flex: 1;
  container-type: size;
  padding: 6px;
}
.scene {
  position: relative;
  aspect-ratio: var(--ar);
  width: min(100cqw, 100cqh * var(--ar));
}
.house {
  position: absolute;
  inset: 0;
}
.track {
  fill: none;
  stroke-width: 2.6;
  stroke-linecap: round;
  stroke-linejoin: round;
  stroke-opacity: 0.25;
}
.dash {
  fill: none;
  stroke-width: 1.8;
  stroke-linecap: round;
  stroke-linejoin: round;
  stroke-dasharray: 2 5;
  animation: flow linear infinite;
}
.dash.out {
  animation-direction: reverse;
}
.dash.idle {
  animation: none;
  stroke-opacity: 0.35;
  stroke-dasharray: 1 4;
}
@keyframes flow {
  to {
    stroke-dashoffset: -14;
  }
}
@media (prefers-reduced-motion: reduce) {
  .dash {
    animation: none;
  }
}
.solar { stroke: var(--flow-solar); --c: var(--flow-solar); }
.grid { stroke: var(--flow-grid); --c: var(--flow-grid); }
.battery { stroke: var(--flow-battery); --c: var(--flow-battery); }
.home { stroke: var(--flow-home); --c: var(--flow-home); }

.chip {
  position: absolute;
  translate: -50% -50%;
  display: grid;
  justify-items: start;
  gap: 0;
  padding: 3px 8px 4px;
  border: 0;
  border-radius: var(--radius-s);
  background: color-mix(in oklab, var(--surface) 92%, transparent);
  color: var(--ink);
  box-shadow: var(--elev-1), inset 3px 0 0 var(--c);
  font: inherit;
  text-align: start;
  white-space: nowrap;
  cursor: pointer;
}
.chip:disabled {
  cursor: default;
}
.chip:focus-visible {
  outline: 2px solid var(--focus, var(--accent));
  outline-offset: 2px;
}
.chip .cap {
  font-size: 0.66rem;
  color: var(--ink-muted);
  line-height: 1.2;
}
.chip .val {
  font-family: var(--font-numbers, var(--font-display));
  font-weight: var(--weight-strong, 700);
  font-size: clamp(0.8rem, 3.2cqw, 1.05rem);
  font-variant-numeric: tabular-nums;
  line-height: 1.15;
}
.chip.idle .val {
  color: var(--ink-muted);
}
.empty {
  position: absolute;
  inset: auto 12px 10px;
  margin: 0;
  text-align: center;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
@media (forced-colors: active) {
  .chip { border: 1px solid CanvasText; }
  .dash, .track { stroke: CanvasText; }
}
</style>
