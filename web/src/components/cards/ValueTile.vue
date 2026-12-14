<script setup lang="ts">
// A number a device lets you set (number, input_number): a fireplace's flame height, a
// speaker's bass, a charger's current limit. A slider when the range is short enough to drag
// through; minus and plus buttons when the device asks for a box or the range is long.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { domainOf, entityName, iconFor, UNAVAILABLE } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()

const name = computed(() => entityName(props.entity, props.areaName))
const a = computed(() => props.entity.attributes)
const num = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) ? v : Number.isFinite(Number(v)) && v !== null && v !== '' ? Number(v) : d)
const min = computed(() => num(a.value.min, 0))
const max = computed(() => Math.max(min.value, num(a.value.max, 100)))
const step = computed(() => {
  const s = num(a.value.step, 1)
  return s > 0 ? s : 1
})
const unit = computed(() => String(a.value.unit_of_measurement ?? ''))
const decimals = computed(() => (String(step.value).split('.')[1] ?? '').length)
const off = computed(() => UNAVAILABLE.has(props.entity.state))
const stepper = computed(() => a.value.mode === 'box' || (a.value.mode !== 'slider' && (max.value - min.value) / step.value > 200))

const snap = (v: number) => {
  const n = Math.round((v - min.value) / step.value) * step.value + min.value
  return Number(Math.min(max.value, Math.max(min.value, n)).toFixed(decimals.value))
}
const current = computed(() => snap(num(props.entity.state, min.value)))
const local = ref(current.value)
let pending: ReturnType<typeof setTimeout> | null = null
watch(current, (v) => {
  if (!pending) local.value = v
})
const pct = computed(() => ((local.value - min.value) / (max.value - min.value || 1)) * 100)
const shown = computed(() => (off.value ? '—' : local.value.toLocaleString(undefined, { minimumFractionDigits: decimals.value, maximumFractionDigits: decimals.value })))

function send() {
  pending = null
  const v = local.value
  const domain = domainOf(props.entity.entity_id)
  hass
    .callService(domain, 'set_value', { value: v }, { entity_id: props.entity.entity_id }, { optimistic: { entity_id: props.entity.entity_id, state: String(v) } })
    .catch(() => {
      local.value = current.value
    })
}
/** Waits for the hand to rest: a drag or a run of taps sends once. */
function later(ms: number) {
  if (pending) clearTimeout(pending)
  pending = setTimeout(send, ms)
}
function onInput(e: Event) {
  local.value = snap(Number((e.target as HTMLInputElement).value))
  later(250)
}
function onChange(e: Event) {
  local.value = snap(Number((e.target as HTMLInputElement).value))
  if (pending) clearTimeout(pending)
  send()
}
function nudge(dir: 1 | -1) {
  local.value = snap(local.value + dir * step.value)
  later(600)
}
onBeforeUnmount(() => {
  if (pending) {
    clearTimeout(pending)
    send()
  }
})
</script>

<template>
  <article class="tile value" :class="{ unavailable: off }">
    <button class="tile-main" type="button" @click="ui.openEntity(entity.entity_id)">
      <span class="tile-icon"><Icon :name="iconFor(entity)" :size="22" /></span>
      <span class="tile-text">
        <span class="tile-reading">{{ shown }}<small v-if="unit && !off">{{ unit }}</small></span>
        <span class="tile-name">{{ name }}</span>
      </span>
      <span class="visually-hidden">, {{ t('dt.hint_details') }}</span>
    </button>
    <div v-if="stepper" class="tile-controls">
      <button class="icon-btn" type="button" :disabled="off || local <= min" :aria-label="t('dt.lower', { name })" @click="nudge(-1)"><Icon name="mdi:minus" :size="18" /></button>
      <button class="icon-btn" type="button" :disabled="off || local >= max" :aria-label="t('dt.raise', { name })" @click="nudge(1)"><Icon name="mdi:plus" :size="18" /></button>
    </div>
    <input
      v-else
      class="range tile-slider"
      type="range"
      :min="min"
      :max="max"
      :step="step"
      :value="local"
      :disabled="off"
      :style="{ '--pct': `${pct}%`, '--fill': 'var(--control-on)' }"
      :aria-label="t('dt.value_of', { name })"
      :aria-valuetext="`${shown}${unit ? ` ${unit}` : ''}`"
      @input="onInput"
      @change="onChange"
    />
  </article>
</template>

<style scoped>
.tile-reading {
  margin-bottom: 2px;
}
.tile-controls {
  justify-content: flex-end;
}
.tile-controls .icon-btn:disabled {
  opacity: 0.4;
}
.unavailable .tile-reading {
  color: var(--ink-muted);
}
</style>
