<script setup lang="ts">
// A fan: tap to turn it on or off, slide for speed when it has speeds. The blades turn while
// it runs, faster at higher speeds (still for anyone who'd rather see less motion).
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, iconFor, stateLabel, stateWord } from '@/utils/entity'
import { FAN, fanCan, fanPct, fanStep } from '@/utils/fan'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()

const on = computed(() => props.entity.state === 'on')
const name = computed(() => entityName(props.entity, props.areaName))
const speeds = computed(() => fanCan(props.entity, FAN.SET_SPEED))
const step = computed(() => fanStep(props.entity))
const disabled = computed(() => props.entity.state === 'unavailable' || !!hass.stale)

const dragging = ref(false)
const local = ref(fanPct(props.entity))
watch(
  () => fanPct(props.entity),
  (v) => {
    if (!dragging.value) local.value = v
  },
)
const pct = computed(() => (dragging.value ? local.value : fanPct(props.entity)))
/** One turn of the blades takes 2.4 s at the slowest speed, 0.5 s at full. */
const turn = computed(() => `${(2.4 - (Math.max(pct.value, 1) / 100) * 1.9).toFixed(2)}s`)

const target = () => ({ entity_id: props.entity.entity_id })
function toggle() {
  if (disabled.value) return
  const next = on.value ? 'off' : 'on'
  hass.callService('fan', on.value ? 'turn_off' : 'turn_on', undefined, target(), { optimistic: { entity_id: props.entity.entity_id, state: next } }).catch(() => {})
}

let sendTimer: ReturnType<typeof setTimeout> | null = null
function cancelSend() {
  if (sendTimer) clearTimeout(sendTimer)
  sendTimer = null
  dragging.value = false
}
onBeforeUnmount(cancelSend)
watch([() => props.entity.entity_id, disabled], cancelSend)
function onInput(e: Event) {
  if (disabled.value) return
  dragging.value = true
  local.value = Number((e.target as HTMLInputElement).value)
  if (sendTimer) clearTimeout(sendTimer)
  sendTimer = setTimeout(() => send(local.value, true), 300)
}
function onChange(e: Event) {
  if (sendTimer) clearTimeout(sendTimer)
  sendTimer = null
  send(Number((e.target as HTMLInputElement).value), false)
  dragging.value = false
}
function send(v: number, quiet: boolean) {
  sendTimer = null
  if (disabled.value) return
  const percentage = Math.min(100, Math.max(0, Math.floor(v + 1e-6)))
  const id = props.entity.entity_id
  const call =
    v <= 0
      ? hass.callService('fan', 'turn_off', undefined, target(), { quiet, optimistic: { entity_id: id, state: 'off', attributes: { ...props.entity.attributes, percentage: 0 } } })
      : hass.callService('fan', 'set_percentage', { percentage }, target(), { quiet, optimistic: { entity_id: id, state: 'on', attributes: { ...props.entity.attributes, percentage } } })
  call.catch(() => {})
}
</script>

<template>
  <article class="tile fan" :class="{ active: on }" :style="{ '--turn': turn }">
    <button class="tile-main" type="button" role="switch" :aria-checked="on" :aria-label="name" :disabled="disabled" @click="toggle">
      <span class="tile-icon"><span class="blades" :class="{ spin: on }"><Icon :name="iconFor(entity)" :size="22" /></span></span>
      <span class="tile-text">
        <span class="tile-name">{{ name }}</span>
        <span class="tile-state">{{ on && speeds && typeof entity.attributes.percentage === 'number' ? `${Math.round(pct)}%` : stateLabel(entity) }}</span>
      </span>
    </button>
    <button class="icon-btn tile-more" type="button" :aria-label="t('dt.details', { name })" @click="ui.openEntity(entity.entity_id)">
      <Icon name="chevron" :size="18" />
    </button>
    <input
      v-if="speeds"
      class="range tile-slider"
      type="range"
      min="0"
      max="100"
      :step="step"
      :disabled="disabled"
      :value="pct"
      :style="{ '--pct': `${pct}%`, '--fill': on ? 'var(--on)' : 'var(--surface-3)' }"
      :aria-label="t('dt.fan_speed', { name })"
      :aria-valuetext="on && entity.attributes.percentage == null ? stateWord('unknown') : `${Math.round(pct)}%`"
      @input="onInput"
      @change="onChange"
    />
  </article>
</template>

<style scoped>
.blades {
  display: grid;
  place-items: center;
}
.blades.spin {
  animation: turn var(--turn) linear infinite;
}
@keyframes turn {
  to {
    transform: rotate(360deg);
  }
}
@media (prefers-reduced-motion: reduce) {
  .blades.spin {
    animation: none;
  }
}
.active {
  background: color-mix(in oklab, var(--surface) 86%, var(--on));
}
</style>
