<script setup lang="ts">
import { computed } from 'vue'
import { t } from '@/i18n'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useUi } from '@/stores/ui'
import { entityName, iconFor, relativeTime, stateLabel } from '@/utils/entity'
import { useNow } from '@/composables/useNow'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const ui = useUi()
const now = useNow(15_000)
const name = computed(() => entityName(props.entity, props.areaName))
const on = computed(() => props.entity.state === 'on')
const isMotion = computed(() => ['motion', 'occupancy', 'presence'].includes(String(props.entity.attributes.device_class)))
</script>

<template>
  <article class="tile binary" :class="{ alert: on && !isMotion, active: on && isMotion }">
    <button class="tile-main" type="button" @click="ui.openEntity(entity.entity_id)">
      <span class="tile-icon" :class="{ pulse: on && isMotion }"><Icon :name="iconFor(entity)" :size="22" /></span>
      <span class="tile-text">
        <span class="tile-name">{{ name }}</span>
        <span class="tile-state">{{ stateLabel(entity) }}, {{ relativeTime(entity.last_changed, now) }}</span>
      </span>
      <span class="visually-hidden">, {{ t('dt.hint_details') }}</span>
    </button>
  </article>
</template>

<style scoped>
.pulse {
  position: relative;
}
.pulse::after {
  content: '';
  position: absolute;
  inset: -4px;
  border-radius: var(--radius-dot);
  border: 2px solid var(--state-motion);
  animation: ring 1.6s var(--ease-out) infinite;
}
@keyframes ring {
  from {
    transform: scale(0.9);
    opacity: 0.9;
  }
  to {
    transform: scale(1.5);
    opacity: 0;
  }
}
</style>
