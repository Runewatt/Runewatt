<script setup lang="ts">
// A choice a device offers (select, input_select): a dehumidifier's mode, a speaker's EQ
// preset, the home's mode. The current choice is a menu right on the tile.
import { computed } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { cap, domainOf, entityName, iconFor, UNAVAILABLE } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()

const name = computed(() => entityName(props.entity, props.areaName))
const options = computed(() => (Array.isArray(props.entity.attributes.options) ? props.entity.attributes.options.map(String) : []))
const off = computed(() => UNAVAILABLE.has(props.entity.state))
/** Machine words (`eco_mode`) read as words; anything a person wrote is shown as written. */
const word = (o: string) => (/^[a-z0-9_]+$/.test(o) ? cap(o.replace(/_/g, ' ')) : o)

function pick(e: Event) {
  const option = (e.target as HTMLSelectElement).value
  const id = props.entity.entity_id
  hass.callService(domainOf(id), 'select_option', { option }, { entity_id: id }, { optimistic: { entity_id: id, state: option } }).catch(() => {})
}
</script>

<template>
  <article class="tile choice">
    <button class="tile-main" type="button" @click="ui.openEntity(entity.entity_id)">
      <span class="tile-icon"><Icon :name="iconFor(entity)" :size="22" /></span>
      <span class="tile-text">
        <span class="tile-name">{{ name }}</span>
      </span>
      <span class="visually-hidden">, {{ t('dt.hint_details') }}</span>
    </button>
    <label class="pick">
      <select :value="entity.state" :disabled="off || !options.length" :aria-label="name" @change="pick">
        <option v-if="!options.includes(entity.state)" :value="entity.state" disabled>{{ off ? '—' : word(entity.state) }}</option>
        <option v-for="o in options" :key="o" :value="o">{{ word(o) }}</option>
      </select>
      <Icon name="mdi:chevron-down" :size="16" />
    </label>
  </article>
</template>

<style scoped>
.pick {
  position: relative;
  display: flex;
  align-items: center;
  margin-top: 8px;
}
.pick select {
  appearance: none;
  width: 100%;
  min-height: 38px;
  padding: 0 32px 0 12px;
  border: 0;
  border-radius: var(--radius-pill);
  font: inherit;
  font-size: var(--t-s);
  font-weight: calc(var(--weight-label) + 50);
  color: var(--ink);
  background: var(--surface-2);
  text-overflow: ellipsis;
  cursor: pointer;
  transition: background-color 200ms;
}
.pick select:hover:not(:disabled) {
  background: var(--surface-3);
}
.pick select:disabled {
  color: var(--ink-muted);
  cursor: default;
}
.pick :deep(svg) {
  position: absolute;
  right: 12px;
  pointer-events: none;
  color: var(--ink-muted);
}
</style>
