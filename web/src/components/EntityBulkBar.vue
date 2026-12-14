<script setup lang="ts">
// The bar that shows while entities are selected on the entities page: how many, select all
// that the filters show, and what to do with them.
import { ref } from 'vue'
import Icon from './Icon.vue'
import NewPip from './NewPip.vue'
import type { BulkAction } from '@/utils/bulkEntities'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'

defineProps<{ count: number; shown: number; removable: number; busy: boolean }>()
const emit = defineEmits<{ act: [action: BulkAction]; all: []; done: [] }>()
const hass = useHass()
const area = ref('')

function moveTo() {
  if (area.value === '') return
  emit('act', { kind: 'area', area_id: area.value === '-' ? null : area.value })
  area.value = ''
}
</script>

<template>
  <section class="bulk" data-testid="bulk-bar" :aria-label="t('bulk.label')">
    <div class="top">
      <strong class="count" aria-live="polite">{{ t('bulk.count', { count }) }}</strong>
      <NewPip id="bulk-entities" />
      <button v-if="count < shown" type="button" class="link" data-testid="bulk-all" @click="emit('all')">{{ t('bulk.all', { count: shown }) }}</button>
      <span class="grow"></span>
      <button type="button" class="icon-btn" :aria-label="t('bulk.done')" :title="t('bulk.done')" data-testid="bulk-done" @click="emit('done')"><Icon name="close" /></button>
    </div>
    <div class="actions">
      <button type="button" class="btn btn-small" :disabled="!count || busy" data-bulk="hide" @click="emit('act', { kind: 'hide' })"><Icon name="eye-off" :size="16" />{{ t('bulk.hide') }}</button>
      <button type="button" class="btn btn-small" :disabled="!count || busy" data-bulk="show" @click="emit('act', { kind: 'show' })"><Icon name="eye" :size="16" />{{ t('bulk.show') }}</button>
      <button type="button" class="btn btn-small" :disabled="!count || busy" data-bulk="disable" @click="emit('act', { kind: 'disable' })"><Icon name="power" :size="16" />{{ t('bulk.disable') }}</button>
      <button type="button" class="btn btn-small" :disabled="!count || busy" data-bulk="enable" @click="emit('act', { kind: 'enable' })"><Icon name="power" :size="16" />{{ t('bulk.enable') }}</button>
      <label class="area">
        <span class="visually-hidden">{{ t('bulk.area') }}</span>
        <select v-model="area" class="input" :disabled="!count || busy" data-bulk="area" @change="moveTo">
          <option value="" disabled>{{ t('bulk.area') }}</option>
          <option value="-">{{ t('dr.no_area') }}</option>
          <option v-for="a in hass.areas" :key="a.area_id" :value="a.area_id">{{ a.name }}</option>
        </select>
      </label>
      <button v-if="removable" type="button" class="btn btn-small btn-danger" :disabled="busy" data-bulk="remove" @click="emit('act', { kind: 'remove' })"><Icon name="trash" :size="16" />{{ t('bulk.remove', { count: removable }) }}</button>
    </div>
  </section>
</template>

<style scoped>
.bulk {
  position: sticky;
  bottom: calc(10px + env(safe-area-inset-bottom));
  z-index: 5;
  margin-top: 14px;
  display: grid;
  gap: 8px;
  padding: 10px 14px;
  border-radius: var(--radius-m);
  border: 1.5px solid var(--accent);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  box-shadow: var(--elev-2);
}
.top,
.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.count {
  font-variant-numeric: tabular-nums;
}
.grow {
  flex: 1;
}
.area .input {
  min-height: 34px;
  padding-block: 0;
  width: auto;
}
@media (max-width: 760px) {
  .actions {
    flex-wrap: nowrap;
    overflow-x: auto;
    scrollbar-width: none;
  }
  .actions > * {
    flex: none;
  }
}
</style>
