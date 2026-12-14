<script setup lang="ts">
// A time trigger's times: each a time of day, or the time held by a date and time helper or a
// timestamp sensor, moved earlier or later by an offset.
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import Icon from '@/components/Icon.vue'
import { atEntries, atValue, timeEntityIds, timeInput, timeOutput, type AtEntry } from '@/automations/timeAt'
import type { Block } from '@/automations/types'
import type { NameOf } from '@/automations/model'

const props = defineProps<{ block: Block; name: NameOf }>()
const emit = defineEmits<{ update: [Block] }>()
const hass = useHass()
const rows = computed(() => atEntries(props.block.at))
const choices = computed(() => timeEntityIds(hass.entities))

function put(next: AtEntry[]) {
  emit('update', { ...props.block, at: atValue(next) })
}
function change(i: number, row: AtEntry) {
  put(rows.value.map((r, j) => (j === i ? row : r)))
}
function kind(i: number, k: string) {
  change(i, k === 'entity' ? { kind: 'entity', entity_id: choices.value[0] ?? '', offset: '' } : { kind: 'time', time: '07:00:00' })
}
function remove(i: number) {
  put(rows.value.filter((_, j) => j !== i))
}
function add() {
  put([...rows.value, { kind: 'time', time: '07:00:00' }])
}
</script>

<template>
  <div class="time-at">
    <fieldset v-for="(r, i) in rows" :key="i" class="row" :data-testid="`time-at-${i}`">
      <legend class="visually-hidden">{{ t('ta.row', { n: i + 1 }) }}</legend>
      <label class="field">
        <span>{{ t('ak.f.at') }}</span>
        <select class="input" :value="r.kind" data-testid="time-at-kind" @change="kind(i, ($event.target as HTMLSelectElement).value)">
          <option value="time">{{ t('ta.a_time') }}</option>
          <option value="entity">{{ t('ta.from_entity') }}</option>
        </select>
      </label>
      <template v-if="r.kind === 'time'">
        <label class="field">
          <span>{{ t('ta.time') }}</span>
          <input
            v-if="timeInput(r.time) || !r.time"
            class="input"
            type="time"
            step="1"
            :value="timeInput(r.time)"
            data-testid="time-at-time"
            @change="change(i, { kind: 'time', time: timeOutput(($event.target as HTMLInputElement).value) })"
          />
          <input v-else class="input" :value="r.time" data-testid="time-at-time" @change="change(i, { kind: 'time', time: ($event.target as HTMLInputElement).value })" />
        </label>
      </template>
      <template v-else>
        <label class="field">
          <span>{{ t('ta.entity') }}</span>
          <select class="input" :value="r.entity_id" data-testid="time-at-entity" @change="change(i, { ...r, entity_id: ($event.target as HTMLSelectElement).value })">
            <option value="" disabled>{{ t('ta.choose') }}</option>
            <option v-if="r.entity_id && !choices.includes(r.entity_id)" :value="r.entity_id">{{ name(r.entity_id) }}</option>
            <option v-for="id in choices" :key="id" :value="id">{{ name(id) }}</option>
          </select>
        </label>
        <label class="field">
          <span>{{ t('ak.f.offset') }}</span>
          <input class="input" :value="r.offset" placeholder="-00:30:00" data-testid="time-at-offset" @change="change(i, { ...r, offset: ($event.target as HTMLInputElement).value })" />
          <small class="help">{{ t('ak.h.offset') }}</small>
        </label>
      </template>
      <button v-if="rows.length > 1" type="button" class="icon-btn" :aria-label="t('ta.remove', { n: i + 1 })" @click="remove(i)"><Icon name="trash" :size="16" /></button>
    </fieldset>
    <p v-if="!choices.length && rows.some((r) => r.kind === 'entity')" class="help">{{ t('ta.none') }}</p>
    <div>
      <button type="button" class="btn btn-small" data-testid="time-at-add" @click="add"><Icon name="plus" :size="16" />{{ t('ta.add') }}</button>
    </div>
  </div>
</template>

<style scoped>
.time-at { display: grid; gap: 12px; min-width: 0; }
.row {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 180px), 1fr)) auto;
  align-items: end;
  gap: 10px 14px;
  margin: 0;
  padding: 0;
  border: 0;
  min-width: 0;
}
.field { display: grid; gap: 6px; min-width: 0; }
.input { min-width: 0; max-width: 100%; }
.help { color: var(--muted); }
</style>
