<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { domainOf, entityName } from '@/utils/entity'
import CardMissing from './CardMissing.vue'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const domain = computed(() => (props.card.entity ? domainOf(props.card.entity) : ''))
const attr = computed(() => {
  const a = props.card.options?.attribute
  if (a) return a
  return ({ light: 'brightness', cover: 'position', climate: 'temperature', media_player: 'volume' } as Record<string, string>)[domain.value] ?? 'value'
})

const range = computed(() => {
  const o = props.card.options ?? {}
  const ent = e.value
  const base =
    attr.value === 'temperature'
      ? { min: Number(ent?.attributes.min_temp ?? 7), max: Number(ent?.attributes.max_temp ?? 30), step: 0.5, unit: '°' }
      : attr.value === 'value'
        ? { min: Number(ent?.attributes.min ?? 0), max: Number(ent?.attributes.max ?? 100), step: Number(ent?.attributes.step ?? 1), unit: String(ent?.attributes.unit_of_measurement ?? '') }
        : { min: 0, max: 100, step: 1, unit: '%' }
  return { min: o.min ?? base.min, max: o.max ?? base.max, step: o.step ?? base.step, unit: base.unit }
})

const current = computed(() => {
  const ent = e.value
  if (!ent) return 0
  const a = ent.attributes
  switch (attr.value) {
    case 'brightness':
      return ent.state === 'on' ? Math.round((Number(a.brightness ?? 255) / 255) * 100) : 0
    case 'position':
      return Number(a.current_position ?? 0)
    case 'temperature':
      return Number(a.temperature ?? a.current_temperature ?? 20)
    case 'volume':
      return Math.round(Number(a.volume_level ?? 0) * 100)
    default:
      return Number(ent.state) || 0
  }
})
const local = ref(current.value)
const dragging = ref(false)
watch(current, (v) => {
  if (!dragging.value) local.value = v
})
const pct = computed(() => ((local.value - range.value.min) / (range.value.max - range.value.min || 1)) * 100)

function commit() {
  dragging.value = false
  const ent = e.value
  if (!ent) return
  const v = local.value
  const t = { entity_id: ent.entity_id }
  const call = (d: string, s: string, data: Record<string, unknown>) => hass.callService(d, s, data, t).catch(() => {})
  switch (attr.value) {
    case 'brightness':
      return v <= 0 ? call('light', 'turn_off', {}) : call('light', 'turn_on', { brightness_pct: v })
    case 'position':
      return call('cover', 'set_cover_position', { position: v })
    case 'temperature':
      return call('climate', 'set_temperature', { temperature: v })
    case 'volume':
      return call('media_player', 'volume_set', { volume_level: v / 100 })
    default:
      return call(domain.value, 'set_value', { value: v })
  }
}
</script>

<template>
  <CardMissing v-if="!e" :entity="card.entity" />
  <div v-else class="dcard slider">
    <div class="head">
      <span class="dcard-name">{{ card.title || entityName(e) }}</span>
      <span class="value">{{ local }}<small>{{ range.unit }}</small></span>
    </div>
    <input
      class="range"
      type="range"
      :min="range.min"
      :max="range.max"
      :step="range.step"
      :value="local"
      :style="{ '--pct': `${pct}%`, '--fill': attr === 'brightness' ? 'var(--state-light)' : 'var(--control-on)' }"
      :aria-label="`${card.title || entityName(e)} ${attr}`"
      @input="(ev) => ((dragging = true), (local = Number((ev.target as HTMLInputElement).value)))"
      @change="commit"
    />
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.slider {
  justify-content: space-between;
}
.head {
  display: flex;
  justify-content: space-between;
  align-items: baseline;
  gap: 8px;
}
.value {
  font-family: var(--font-num, var(--font-display));
  font-weight: var(--display-weight, 650);
  font-size: var(--t-2xl);
  font-variant-numeric: tabular-nums;
  line-height: 1;
}
.value small {
  font-size: var(--t-s);
  color: var(--ink-muted);
  margin-left: 2px;
}
.range {
  width: 100%;
}
</style>
