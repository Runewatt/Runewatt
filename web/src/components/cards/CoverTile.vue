<script setup lang="ts">
import { computed } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, iconFor, stateLabel } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()
const name = computed(() => entityName(props.entity, props.areaName))
const pos = computed(() => (typeof props.entity.attributes.current_position === 'number' ? props.entity.attributes.current_position : props.entity.state === 'open' ? 100 : 0))
const moving = computed(() => props.entity.state === 'opening' || props.entity.state === 'closing')
const call = (service: string) => hass.callService('cover', service, undefined, { entity_id: props.entity.entity_id }).catch(() => {})
</script>

<template>
  <article class="tile cover" :class="{ active: pos > 0, pending: moving }">
    <button class="tile-main" type="button" :aria-label="t('dt.state_details', { name, state: stateLabel(entity) })" @click="ui.openEntity(entity.entity_id)">
      <span class="shade" aria-hidden="true">
        <span class="slats" :style="{ height: `${100 - pos}%` }"></span>
        <Icon :name="iconFor(entity)" :size="20" class="shade-ic" />
      </span>
      <span class="tile-text">
        <span class="tile-name">{{ name }}</span>
        <span class="tile-state">{{ stateLabel(entity) }}</span>
      </span>
    </button>
    <div class="tile-controls" role="group" :aria-label="t('dt.controls', { name })">
      <button class="icon-btn" type="button" :aria-label="t('dt.open')" :disabled="pos === 100" @click="call('open_cover')"><Icon name="up" :size="18" /></button>
      <button class="icon-btn" type="button" :aria-label="t('dt.stop')" @click="call('stop_cover')"><Icon name="stop" :size="16" /></button>
      <button class="icon-btn" type="button" :aria-label="t('dt.close')" :disabled="pos === 0" @click="call('close_cover')"><Icon name="down" :size="18" /></button>
    </div>
  </article>
</template>

<style scoped>
.shade {
  position: relative;
  width: 42px;
  height: 42px;
  border-radius: 10px;
  background: linear-gradient(170deg, color-mix(in oklab, var(--glow) 55%, var(--surface-2)), var(--surface-2));
  overflow: hidden;
  display: grid;
  place-items: center;
}
.slats {
  position: absolute;
  inset: 0 0 auto;
  background: repeating-linear-gradient(to bottom, var(--surface-3) 0 5px, color-mix(in oklab, var(--surface-3) 70%, var(--ink)) 5px 6px);
  transition: height 600ms linear;
}
.shade-ic {
  position: relative;
  color: var(--ink);
  opacity: 0.8;
}
.icon-btn[disabled] {
  opacity: 0.35;
  cursor: default;
}
</style>
