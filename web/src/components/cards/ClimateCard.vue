<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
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
const finite = (v: unknown) => typeof v === 'number' && Number.isFinite(v) ? v : NaN
const min = computed(() => Number.isFinite(finite(a.value.min_temp)) ? Number(a.value.min_temp) : 7)
const max = computed(() => Number.isFinite(finite(a.value.max_temp)) && Number(a.value.max_temp) > min.value ? Number(a.value.max_temp) : min.value + 28)
const step = computed(() => finite(a.value.target_temp_step) > 0 ? Number(a.value.target_temp_step) : 0.5)
const current = computed(() => finite(a.value.current_temperature))
const modes = computed(() => Array.isArray(a.value.hvac_modes) ? a.value.hvac_modes.filter((m): m is string => typeof m === 'string') : [])
const mode = computed(() => props.entity.state)
const action = computed(() => String(a.value.hvac_action ?? ''))
const unit = computed(() => String(a.value.temperature_unit ?? hass.config?.unit_system.temperature ?? '°'))
const features = computed(() => Number(a.value.supported_features) || 0)
const rangeMode = computed(() => !!(features.value & 2) && (!(features.value & 1) || mode.value === 'heat_cool' || (a.value.temperature == null && (a.value.target_temp_low != null || a.value.target_temp_high != null))))
const canAdjust = computed(() => !!(features.value & 1) && !rangeMode.value)
const unavailable = computed(() => props.entity.state === 'unavailable' || !!hass.stale)
const busy = ref(false)
const disabled = computed(() => unavailable.value || busy.value)
const pendingTarget = ref<number | null>(null)
const target = computed(() => pendingTarget.value ?? finite(a.value.temperature))
const startingTarget = computed(() => Number.isFinite(target.value) ? target.value : min.value)
const rangeText = computed(() => `${Number.isFinite(finite(a.value.target_temp_low)) ? num(Number(a.value.target_temp_low), 1) : '–'} – ${Number.isFinite(finite(a.value.target_temp_high)) ? num(Number(a.value.target_temp_high), 1) : '–'}${unit.value}`)
let sendT: ReturnType<typeof setTimeout> | null = null
let resetT: ReturnType<typeof setTimeout> | null = null
let generation = 0
function cancelSend() {
  if (sendT) clearTimeout(sendT)
  if (resetT) clearTimeout(resetT)
  sendT = resetT = null
  pendingTarget.value = null
  busy.value = false
  dragging.value = false
  generation++
}
watch([() => props.entity.entity_id, unavailable, canAdjust], cancelSend)
onBeforeUnmount(cancelSend)
watch(() => a.value.temperature, v => { if (finite(v) === pendingTarget.value) pendingTarget.value = null })
function setTarget(v: number) {
  if (disabled.value || !canAdjust.value || !Number.isFinite(v)) return
  const clamped = Math.min(max.value, Math.max(min.value, Math.round(v / step.value) * step.value))
  pendingTarget.value = Number(clamped.toFixed(3))
  if (sendT) clearTimeout(sendT)
  if (resetT) clearTimeout(resetT)
  const id = props.entity.entity_id, token = generation
  sendT = setTimeout(async () => {
    sendT = null
    const val = pendingTarget.value
    if (token !== generation || val === null || disabled.value) return
    busy.value = true
    try { await hass.callService('climate', 'set_temperature', { temperature: val }, { entity_id: id }) }
    catch { if (token === generation) pendingTarget.value = null }
    finally {
      if (token === generation) {
        busy.value = false
        resetT = setTimeout(() => { if (pendingTarget.value === val) pendingTarget.value = null }, 4000)
      }
    }
  }, 650)
}
async function setMode(m: string) {
  if (disabled.value || !modes.value.includes(m)) return
  cancelSend()
  const token = generation
  busy.value = true
  try { await hass.callService('climate', 'set_hvac_mode', { hvac_mode: m }, { entity_id: props.entity.entity_id }) }
  catch { /* The store displays the error; never retry HVAC commands automatically. */ }
  finally { if (token === generation) busy.value = false }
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
const active = computed(() => !['off', 'unknown', 'unavailable'].includes(mode.value))
const targetAngle = computed(() => angleOf(target.value))
const currentAngle = computed(() => angleOf(Math.min(max.value, Math.max(min.value, current.value))))
const fillPath = computed(() => {
  if (!active.value || !Number.isFinite(target.value) || rangeMode.value) return ''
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
  if (['off', 'unknown', 'unavailable'].includes(mode.value)) return stateWord(mode.value)
  if (rangeMode.value) return rangeText.value
  if (!Number.isFinite(target.value)) return stateWord(mode.value)
  const temp = `${num(target.value, 1)}${unit.value}`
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
  if (disabled.value || !canAdjust.value) return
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
    setTarget(startingTarget.value + map[e.key]! * step.value)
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
        <line v-if="Number.isFinite(current)" :x1="tick[0][0]" :y1="tick[0][1]" :x2="tick[1][0]" :y2="tick[1][1]" class="tick" />
        <g
          v-if="canAdjust && Number.isFinite(target)"
          class="knob"
          role="slider"
          :tabindex="disabled ? -1 : 0"
          :aria-disabled="disabled"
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
      <div v-if="canAdjust" class="stepper" role="group" :aria-label="t('dt.target', { name })">
        <button class="icon-btn big" type="button" :disabled="disabled" :aria-label="t('dt.lower_target')" @click="setTarget(startingTarget - step)"><Icon name="minus" /></button>
        <span class="target" :class="{ dim: !active }">{{ Number.isFinite(target) ? num(target, 1) : '–' }}°</span>
        <button class="icon-btn big" type="button" :disabled="disabled" :aria-label="t('dt.raise_target')" @click="setTarget(startingTarget + step)"><Icon name="plus" /></button>
      </div>
      <div v-if="modes.length" class="modes" role="radiogroup" v-roving.manual :aria-label="t('dt.mode', { name })">
        <button
          v-for="m in modes"
          :key="m"
          type="button"
          role="radio"
          class="mode"
          :disabled="disabled"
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
  font-weight: var(--weight-label);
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
  font-weight: var(--weight-label);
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
  border-radius: var(--radius-pill);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  background: var(--surface-2);
  transition: background-color 200ms, color 200ms;
}
/* Touch screens: a mode is a finger-sized pill (base.css widens the hit area the rest of the way). */
@media (pointer: coarse) {
  .modes {
    gap: 8px;
  }
  .mode {
    min-height: 40px;
    padding: 0 12px;
  }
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
