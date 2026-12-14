<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { domainOf, entityName, stateLabel } from '@/utils/entity'
import CardMissing from './CardMissing.vue'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const on = computed(() => e.value?.state === 'on')
const domain = computed(() => (props.card.entity ? domainOf(props.card.entity) : 'switch'))
const icon = computed(() => (domain.value === 'light' ? 'bulb' : domain.value === 'fan' ? 'sparkle' : 'power'))

function toggle() {
  const ent = e.value
  if (!ent) return
  hass
    .callService(domain.value, 'toggle', undefined, { entity_id: ent.entity_id }, { optimistic: { entity_id: ent.entity_id, state: on.value ? 'off' : 'on' } })
    .catch(() => {})
}
</script>

<template>
  <CardMissing v-if="!e" :entity="card.entity" />
  <button v-else class="dcard toggle" :class="{ on }" type="button" :aria-pressed="on" :aria-label="`${card.title || entityName(e)}: ${stateLabel(e)}`" @click="toggle">
    <span class="knob-row">
      <span class="icon"><Icon :name="icon" :size="22" /></span>
      <span class="switch" aria-hidden="true"><span class="thumb"></span></span>
    </span>
    <span class="text">
      <span class="dcard-name">{{ card.title || entityName(e) }}</span>
      <span class="dcard-state">{{ stateLabel(e) }}</span>
    </span>
  </button>
</template>

<style src="./card.css"></style>
<style scoped>
.toggle {
  text-align: left;
  justify-content: space-between;
  cursor: pointer;
  transition: background-color 260ms var(--ease-out), transform 160ms var(--ease-spring);
}
.toggle:active {
  transform: scale(0.98);
}
.toggle.on {
  background: color-mix(in oklab, var(--state-light) calc(22% * var(--glow-k, 1)), var(--surface));
}
/* On dark surfaces a warm tint turns muddy, so "on" is a lit edge and a glow instead. */
[data-scheme='dark'] .toggle.on {
  background: var(--surface);
  box-shadow:
    inset 0 0 0 1.5px color-mix(in oklab, var(--state-light) 70%, transparent),
    0 0 calc(28px * var(--glow-k, 1)) -8px var(--state-light);
}
.knob-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
.icon {
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.on .icon {
  background: var(--lit);
  color: var(--lit-ink);
}
.switch {
  width: 52px;
  height: 30px;
  border-radius: var(--radius-pill);
  background: var(--control-off);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--control-edge);
  padding: 3px;
  transition: background-color 200ms;
}
.thumb {
  display: block;
  width: 24px;
  height: 24px;
  border-radius: var(--radius-dot);
  background: var(--control-knob);
  transition: transform calc(220ms * var(--motion-k, 1)) var(--ease-spring), background-color 200ms;
}
.on .switch {
  background: var(--switch-on-bg);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--switch-on-edge), var(--control-glow, 0 0 transparent);
}
.on .thumb {
  transform: translateX(22px);
  background: var(--switch-on-knob);
  box-shadow: var(--knob-glow, none);
}
.text {
  display: grid;
  gap: 2px;
}
</style>
