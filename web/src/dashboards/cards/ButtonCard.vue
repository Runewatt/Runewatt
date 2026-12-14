<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import { type IconName } from '@/components/icons'
import type { Card } from '../types'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { entityName, iconFor, isActive, stateLabel } from '@/utils/entity'

// The tap and hold behavior comes from the <TapSurface> DashCard wraps this in.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const icon = computed<IconName>(() => {
  const i = props.card.options?.icon
  if (typeof i === 'string' && i) return i as IconName
  return e.value ? iconFor(e.value) : 'sparkle'
})
const name = computed(() => props.card.title || (e.value ? entityName(e.value) : props.card.tap_action?.action === 'navigate' ? props.card.tap_action.dashboard : t('ct.button')))
const on = computed(() => !!e.value && isActive(e.value))
</script>

<template>
  <div class="dcard button" :class="{ on }">
    <span class="ic"><Icon :name="icon" :size="30" /></span>
    <span class="dcard-name">{{ name }}</span>
    <span v-if="e && card.options?.show_state !== false" class="dcard-state">{{ stateLabel(e) }}</span>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.button {
  align-items: center;
  justify-content: center;
  text-align: center;
  gap: 8px;
}
.ic {
  display: grid;
  place-items: center;
  width: 56px;
  height: 56px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
  transition: background-color 200ms, color 200ms, box-shadow 200ms;
}
.on .ic {
  background: var(--lit, var(--state-light, var(--accent)));
  color: var(--lit-ink, #1b1405);
  box-shadow: 0 0 calc(24px * var(--glow-k, 1)) color-mix(in oklab, var(--state-light, var(--accent)) 55%, transparent);
}
</style>
