<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { brightnessPct, entityName, lightColor, stateLabel, tileCode } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()

const on = computed(() => props.entity.state === 'on')
const name = computed(() => entityName(props.entity, props.areaName))
const code = computed(() => tileCode(props.entity.entity_id))
const color = computed(() => lightColor(props.entity))
const dimmable = computed(() => {
  const modes = props.entity.attributes.supported_color_modes
  return Array.isArray(modes) && modes.some((m) => m !== 'onoff')
})

// Local brightness while dragging so the slider never fights incoming updates.
const dragging = ref(false)
const localPct = ref(brightnessPct(props.entity))
watch(
  () => brightnessPct(props.entity),
  (v) => {
    if (!dragging.value) localPct.value = v
  },
)
const pct = computed(() => (dragging.value ? localPct.value : brightnessPct(props.entity)))

function toggle() {
  const next = on.value ? 'off' : 'on'
  hass
    .callService('light', on.value ? 'turn_off' : 'turn_on', undefined, { entity_id: props.entity.entity_id }, { optimistic: { entity_id: props.entity.entity_id, state: next } })
    .catch(() => {})
}

let sendTimer: ReturnType<typeof setTimeout> | null = null
function onInput(e: Event) {
  dragging.value = true
  localPct.value = Number((e.target as HTMLInputElement).value)
  if (sendTimer) return
  sendTimer = setTimeout(() => {
    sendTimer = null
    send(localPct.value, true)
  }, 220)
}
function onChange(e: Event) {
  const v = Number((e.target as HTMLInputElement).value)
  if (sendTimer) clearTimeout(sendTimer)
  sendTimer = null
  send(v, false)
  dragging.value = false
}
function send(v: number, quiet: boolean) {
  const id = props.entity.entity_id
  const call = v <= 0 ? hass.callService('light', 'turn_off', undefined, { entity_id: id }, { quiet }) : hass.callService('light', 'turn_on', { brightness_pct: v }, { entity_id: id }, { quiet, optimistic: { entity_id: id, state: 'on', attributes: { brightness: Math.round((v / 100) * 255) } } })
  call.catch(() => {})
}
</script>

<template>
  <article
    class="tile light"
    :class="{ lit: on }"
    :style="{ '--lc': color ?? undefined, '--lb': on ? 0.35 + (pct / 100) * 0.65 : 0 }"
  >
    <button class="tile-main" type="button" :aria-pressed="on" @click="toggle">
      <span class="tile-icon"><Icon name="bulb" :size="22" :filled="on" /></span>
      <span class="tile-text">
        <span class="tile-name"><span class="tile-tag" aria-hidden="true">{{ code }}</span> {{ name }}</span>
        <span class="tile-state">{{ on && dimmable ? `${pct}%` : stateLabel(entity) }}</span>
      </span>
    </button>
    <button class="icon-btn tile-more" type="button" :aria-label="t('dt.details', { name })" @click="ui.openEntity(entity.entity_id)">
      <Icon name="chevron" :size="18" />
    </button>
    <input
      v-if="dimmable"
      class="range tile-slider"
      type="range"
      min="0"
      max="100"
      step="1"
      :value="pct"
      :style="{ '--pct': `${pct}%`, '--fill': on ? (color ?? 'var(--glow)') : 'var(--control-off)' }"
      :aria-label="t('dt.brightness', { name })"
      :aria-valuetext="`${pct}%`"
      @input="onInput"
      @change="onChange"
    />
  </article>
</template>
