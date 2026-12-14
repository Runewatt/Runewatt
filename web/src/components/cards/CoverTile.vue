<script setup lang="ts">
import { computed } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, iconFor, stateLabel } from '@/utils/entity'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()
const name = computed(() => entityName(props.entity, props.areaName))
const pos = computed(() => {
  const n = props.entity.attributes.current_position
  return typeof n === 'number' && Number.isFinite(n) && n >= 0 && n <= 100 ? n : props.entity.state === 'closed' ? 0 : null
})
const features = computed(() => Number(props.entity.attributes.supported_features) || 0)
// One command at a time: the pressed button shows it's working; the others wait.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const disabled = computed(() => props.entity.state === 'unavailable' || !!hass.stale)
const moving = computed(() => props.entity.state === 'opening' || props.entity.state === 'closing')
function call(service: string) {
  if (disabled.value || busy.any.value) return
  const id = props.entity.entity_id
  void busy.run(service, async () => {
    try { await hass.callService('cover', service, undefined, { entity_id: id }) }
    catch { /* The store displays errors; movement commands are never retried. */ }
  })
}
</script>

<template>
  <article class="tile cover" :class="{ active: (pos ?? 0) > 0 || entity.state === 'open', pending: moving || busy.any.value }">
    <button class="tile-main" type="button" @click="ui.openEntity(entity.entity_id)">
      <span class="shade" aria-hidden="true">
        <span class="slats" :style="{ height: `${100 - (pos ?? 50)}%`, opacity: pos === null ? 0.4 : 1 }"></span>
        <Icon :name="iconFor(entity)" :size="20" class="shade-ic" />
      </span>
      <span class="tile-text">
        <span class="tile-name">{{ name }}</span>
        <span class="tile-state">{{ stateLabel(entity) }}</span>
      </span>
      <span class="visually-hidden">, {{ t('dt.hint_details') }}</span>
    </button>
    <div v-if="features & 11" class="tile-controls" role="group" :aria-label="t('dt.controls', { name })">
      <button v-if="features & 1" class="icon-btn" type="button" v-busy="busy.is('open_cover')" :aria-label="t('dt.open')" :disabled="disabled || (pos === 100 && !moving) || other('open_cover')" @click="call('open_cover')"><Icon name="up" :size="18" /></button>
      <button v-if="features & 8" class="icon-btn" type="button" v-busy="busy.is('stop_cover')" :aria-label="t('dt.stop')" :disabled="disabled || other('stop_cover')" @click="call('stop_cover')"><Icon name="stop" :size="16" /></button>
      <button v-if="features & 2" class="icon-btn" type="button" v-busy="busy.is('close_cover')" :aria-label="t('dt.close')" :disabled="disabled || (pos === 0 && !moving) || other('close_cover')" @click="call('close_cover')"><Icon name="down" :size="18" /></button>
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
