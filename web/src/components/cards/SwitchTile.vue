<script setup lang="ts">
import { computed } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { domainOf, entityName, iconFor, stateLabel } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()
const on = computed(() => props.entity.state === 'on')
const name = computed(() => entityName(props.entity, props.areaName))

function toggle() {
  const domain = domainOf(props.entity.entity_id)
  hass
    .callService(domain, on.value ? 'turn_off' : 'turn_on', undefined, { entity_id: props.entity.entity_id }, { optimistic: { entity_id: props.entity.entity_id, state: on.value ? 'off' : 'on' } })
    .catch(() => {})
}
</script>

<template>
  <article class="tile switch" :class="{ active: on }">
    <button class="tile-main" type="button" role="switch" :aria-checked="on" @click="toggle">
      <span class="tile-icon"><Icon :name="iconFor(entity)" :size="22" /></span>
      <span class="tile-text">
        <span class="tile-name">{{ name }}</span>
        <span class="tile-state">{{ stateLabel(entity) }}</span>
      </span>
      <span class="knob" aria-hidden="true"><span></span></span>
    </button>
    <button class="icon-btn tile-more" type="button" :aria-label="t('dt.details', { name })" @click="ui.openEntity(entity.entity_id)">
      <Icon name="chevron" :size="18" />
    </button>
  </article>
</template>

<style scoped>
.knob {
  position: absolute;
  right: 14px;
  bottom: 16px;
  width: 40px;
  height: 24px;
  border-radius: var(--radius-pill);
  background: var(--surface-3);
  transition: background-color 240ms;
}
.knob span {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 18px;
  height: 18px;
  border-radius: var(--radius-dot);
  background: var(--ink-muted);
  transition:
    transform 280ms var(--ease-spring),
    background-color 240ms;
}
.active .knob {
  background: var(--on);
}
.active .knob span {
  transform: translateX(16px);
  background: var(--accent-ink);
}
.active {
  background: color-mix(in oklab, var(--surface) 86%, var(--on));
}
</style>
