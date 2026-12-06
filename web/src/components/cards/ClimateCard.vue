<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, stateWord } from '@/utils/entity'
import { num, t } from '@/i18n'
import { vRoving } from '@/composables/roving'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()

const name = computed(() => entityName(props.entity, props.areaName))
const a = computed(() => props.entity.attributes)
const min = computed(() => Number(a.value.min_temp ?? 7))
const max = computed(() => Number(a.value.max_temp ?? 35))
const step = computed(() => Number(a.value.target_temp_step ?? 0.5))
const current = computed(() => Number(a.value.current_temperature))
const modes = computed(() => (a.value.hvac_modes as string[] | undefined) ?? ['off', 'heat'])
const mode = computed(() => props.entity.state)
const action = computed(() => String(a.value.hvac_action ?? ''))
const unit = computed(() => hass.config?.unit_system.temperature ?? '°')

const pendingTarget = ref<number | null>(null)
const target = computed(() => pendingTarget.value ?? Number(a.value.temperature))
watch(
  () => a.value.temperature,
  (v) => {
    if (pendingTarget.value !== null && Number(v) === pendingTarget.value) pendingTarget.value = null
  },
)

let sendT: ReturnType<typeof setTimeout> | null = null
function setTarget(v: number) {
  const s = step.value
  const clamped = Math.min(max.value, Math.max(min.value, Math.round(v / s) * s))
  pendingTarget.value = Number(clamped.toFixed(1))
  if (sendT) clearTimeout(sendT)
  sendT = setTimeout(() => {
    const val = pendingTarget.value
    hass
      .callService('climate', 'set_temperature', { temperature: val }, { entity_id: props.entity.entity_id })
      .catch(() => (pendingTarget.value = null))
    // fall back to server value if it never echoes
    setTimeout(() => {
      if (pendingTarget.value === val) pendingTarget.value = null
    }, 4000)
  }, 650)
}

function setMode(m: string) {
  hass.callService('climate', 'set_hvac_mode', { hvac_mode: m }, { entity_id: props.entity.entity_id }, { optimistic: { entity_id: props.entity.entity_id, state: m } }).catch(() => {})
}

// ---- dial geometry ----
const C = 100
const R = 78
const START = 135
const SWEEP = 270
const rad = (d: number) => (d * Math.PI) / 180
const pt = (deg: number, r = R) => [C + r * Math.cos(rad(deg)), C + r * Math.sin(rad(deg))] as const
const angleOf = (v: number) => START + ((v - min.value) / (max.value - min.value)) * SWEEP
function arc(a1: number, a2: number, r = R) {
  const [x1, y1] = pt(a1, r)
  const [x2, y2] = pt(a2, r)
  return `M${x1.toFixed(2)} ${y1.toFixed(2)}A${r} ${r} 0 ${a2 - a1 > 180 ? 1 : 0} 1 ${x2.toFixed(2)} ${y2.toFixed(2)}`
}
const track = arc(START, START + SWEEP)
const active = computed(() => mode.value !== 'off')
const targetAngle = computed(() => angleOf(target.value))
const currentAngle = computed(() => angleOf(Math.min(max.value, Math.max(min.value, current.value))))
const fillPath = computed(() => {
  if (!active.value) return ''
  if (mode.value === 'cool') return arc(targetAngle.value, START + SWEEP)
  return arc(START, Math.max(START + 0.01, targetAngle.value))
})
const knob = computed(() => pt(targetAngle.value))
const tick = computed(() => [pt(currentAngle.value, R - 13), pt(currentAngle.value, R - 5)] as const)

const tone = computed(() => {
  if (!active.value) return 'var(--ink-faint)'
  if (mode.value === 'cool' || action.value === 'cooling') return 'var(--state-cool)'
  return 'var(--state-heat)'
})

const status = computed(() => {
  if (mode.value === 'off') return stateWord('off')
  const temp = `${target.value}${unit.value}`
  if (action.value === 'heating') return t('dt.heating_to', { temp })
  if (action.value === 'cooling') return t('dt.cooling_to', { temp })
  return t('dt.holding_at', { temp })
})

const svgEl = ref<SVGSVGElement | null>(null)
const dragging = ref(false)
function pointerToValue(e: PointerEvent) {
  const el = svgEl.value
  if (!el) return
  const r = el.getBoundingClientRect()
  const x = ((e.clientX - r.left) / r.width) * 200 - C
  const y = ((e.clientY - r.top) / r.height) * 200 - C
  let deg = (Math.atan2(y, x) * 180) / Math.PI
  if (deg < 90) deg += 360
  if (deg < START) deg = deg < 112.5 ? START + SWEEP : START // the gap at the bottom snaps to the nearest end
  deg = Math.min(START + SWEEP, deg)
  setTarget(min.value + ((deg - START) / SWEEP) * (max.value - min.value))
}
function onDown(e: PointerEvent) {
  if (!active.value) return
  dragging.value = true
  ;(e.currentTarget as Element).setPointerCapture(e.pointerId)
  pointerToValue(e)
}
function onMove(e: PointerEvent) {
  if (dragging.value) pointerToValue(e)
}
function onUp() {
  dragging.value = false
}
function onKey(e: KeyboardEvent) {
  const map: Record<string, number> = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1, PageUp: 4, PageDown: -4 }
  if (e.key in map) {
    e.preventDefault()
    setTarget(target.value + map[e.key]! * step.value)
  } else if (e.key === 'Home') setTarget(min.value)
  else if (e.key === 'End') setTarget(max.value)
}
const modeIcon = (m: string) => (m === 'heat' ? 'flame' : m === 'cool' ? 'snow' : m === 'off' ? 'power' : 'thermostat')
</script>

<template>
  <article class="tile span-2 climate" :style="{ '--tone': tone }">
    <div class="dial-wrap">
      <svg
        ref="svgEl"
        class="dial"
        :class="{ dragging, off: !active }"
        viewBox="0 0 200 200"
        role="group"
        :aria-label="name"
        @pointerdown="onDown"
        @pointermove="onMove"
        @pointerup="onUp"
        @pointercancel="onUp"
      >
        <path :d="track" class="track" />
        <path v-if="fillPath" :d="fillPath" class="fill" />
        <line :x1="tick[0][0]" :y1="tick[0][1]" :x2="tick[1][0]" :y2="tick[1][1]" class="tick" />
        <g
          v-if="active"
          class="knob"
          role="slider"
          tabindex="0"
          :aria-label="t('dt.target_temp', { name })"
          :aria-valuemin="min"
          :aria-valuemax="max"
          :aria-valuenow="target"
          :aria-valuetext="`${target}${unit}`"
          @keydown="onKey"
        >
          <circle :cx="knob[0]" :cy="knob[1]" r="13" class="knob-halo" />
          <circle :cx="knob[0]" :cy="knob[1]" r="8.5" class="knob-dot" />
        </g>
      </svg>
      <div class="readout" aria-hidden="true">
        <span class="now">{{ Number.isFinite(current) ? num(current, 1) : '–' }}<small>{{ unit }}</small></span>
        <span class="inside">{{ t('dt.inside') }}</span>
      </div>
    </div>

    <div class="side">
      <div class="head">
        <h3 class="title">{{ name }}</h3>
        <button class="icon-btn" type="button" :aria-label="t('dt.details', { name })" @click="ui.openEntity(entity.entity_id)"><Icon name="chevron" :size="18" /></button>
      </div>
      <p class="status" aria-live="polite">
        <Icon v-if="action === 'heating'" name="flame" :size="16" class="flame" />
        {{ status }}
      </p>
      <div class="stepper" role="group" :aria-label="t('dt.target', { name })">
        <button class="icon-btn big" type="button" :disabled="!active" :aria-label="t('dt.lower_target')" @click="setTarget(target - step)"><Icon name="minus" /></button>
        <span class="target" :class="{ dim: !active }">{{ num(target, 1) }}°</span>
        <button class="icon-btn big" type="button" :disabled="!active" :aria-label="t('dt.raise_target')" @click="setTarget(target + step)"><Icon name="plus" /></button>
      </div>
      <div class="modes" role="radiogroup" v-roving.manual :aria-label="t('dt.mode', { name })">
        <button
          v-for="m in modes"
          :key="m"
          type="button"
          role="radio"
          class="mode"
          :aria-checked="m === mode"
          :data-off="m === 'off' ? '' : undefined"
          @click="setMode(m)"
        >
          <Icon :name="modeIcon(m)" :size="15" />{{ stateWord(m) }}
        </button>
      </div>
    </div>
  </article>
</template>

<style scoped>
.climate {
  flex-direction: row;
  align-items: center;
  gap: 14px;
  min-height: 220px;
  background: radial-gradient(90% 120% at 0% 50%, color-mix(in oklab, var(--tone) 14%, var(--surface)), var(--surface) 70%);
}
.dial-wrap {
  position: relative;
  width: min(190px, 46%);
  flex: none;
  aspect-ratio: 1;
}
.dial {
  width: 100%;
  height: 100%;
  touch-action: none;
  cursor: grab;
  overflow: visible;
}
.dial.off {
  cursor: default;
}
.dial.dragging {
  cursor: grabbing;
}
.track {
  fill: none;
  stroke: var(--surface-3);
  stroke-width: 12;
  stroke-linecap: round;
}
.fill {
  fill: none;
  stroke: var(--tone);
  stroke-width: 12;
  stroke-linecap: round;
  transition: stroke 400ms;
  filter: drop-shadow(0 0 calc(6px * var(--glow-k)) color-mix(in oklab, var(--tone) 60%, transparent));
}
.tick {
  stroke: var(--ink);
  stroke-width: 3;
  stroke-linecap: round;
}
.knob {
  outline: none;
  cursor: grab;
}
.knob-halo {
  fill: color-mix(in oklab, var(--tone) 30%, transparent);
  transition: r 200ms var(--ease-spring);
}
.knob-dot {
  fill: var(--ink);
  stroke: var(--tone);
  stroke-width: 3;
}
.knob:focus-visible .knob-halo {
  fill: none;
  stroke: var(--accent);
  stroke-width: 2.5;
}
.dragging .knob-halo {
  r: 17;
}
.readout {
  position: absolute;
  inset: 0;
  display: grid;
  place-content: center;
  text-align: center;
  pointer-events: none;
}
.now {
  font-family: var(--font-display);
  font-stretch: 75%;
  font-weight: 600;
  font-size: var(--t-3xl);
  line-height: 1;
  letter-spacing: -0.03em;
  font-variant-numeric: tabular-nums;
}
.now small {
  font-size: 0.45em;
  color: var(--ink-muted);
  vertical-align: top;
  margin-left: 2px;
}
.inside {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.side {
  flex: 1;
  min-width: 0;
  display: grid;
  gap: 10px;
}
.head {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 6px;
}
.title {
  font-size: var(--t-l);
}
.status {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--ink-muted);
  font-size: var(--t-s);
  min-height: 1.5em;
}
.flame {
  color: var(--tone);
}
.stepper {
  display: flex;
  align-items: center;
  gap: 8px;
}
.big {
  width: 44px;
  height: 44px;
  background: var(--surface-2);
  color: var(--ink);
}
.big[disabled] {
  opacity: 0.4;
  cursor: default;
}
.target {
  font-family: var(--font-display);
  font-weight: 600;
  font-stretch: 80%;
  font-size: var(--t-xl);
  min-width: 3.4ch;
  text-align: center;
  font-variant-numeric: tabular-nums;
}
.target.dim {
  color: var(--ink-faint);
}
.modes {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.mode {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-height: 32px;
  padding: 0 11px;
  border-radius: 99px;
  font-size: var(--t-xs);
  font-weight: 700;
  color: var(--ink-muted);
  background: var(--surface-2);
  transition: background-color 200ms, color 200ms;
}
.mode[aria-checked='true'] {
  background: var(--tone);
  color: var(--bg);
}
.mode[aria-checked='true'][data-off] {
  background: var(--ink);
}
@media (max-width: 520px) {
  .climate {
    flex-direction: column;
    align-items: stretch;
  }
  .dial-wrap {
    width: 62%;
    margin: 0 auto;
  }
}
</style>
