<script setup lang="ts">
// The card editor's fields for the climate and mood cards (CardSheet.vue).
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { domainOf, entityName } from '@/utils/entity'
import type { Card } from './types'
import { isHumidity, isTemperature, optionLabel } from './homeCards'
import { MAX_CLIMATE_SENSORS, MAX_MOOD_LABEL_LEN, MAX_MOOD_OPTIONS, MOOD_ENTITY_DOMAINS, MOOD_SELECT_DOMAINS } from './model'
import { t } from '@/i18n'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const opt = computed(() => (props.card.options ??= {}))
const of = (domains: string[]) => hass.entityList.filter((e) => domains.includes(domainOf(e.entity_id)))

// ---- climate ----
const thermostats = computed(() => of(['climate']))
const sensors = computed(() => of(['sensor']).filter((e) => isTemperature(e) || isHumidity(e)))
function setEntity(id: string) {
  if (id) props.card.entity = id
  else delete props.card.entity
  if (props.card.type === 'mood' && id) delete props.card.entities
}
function toggle(id: string, max: number) {
  const list = new Set(props.card.entities ?? [])
  if (list.has(id)) list.delete(id)
  else if (list.size < max) list.add(id)
  if (list.size) props.card.entities = [...list]
  else delete props.card.entities
}
function setNumber(k: 'comfort_low' | 'comfort_high', v: string) {
  const n = Number(v)
  if (v.trim() === '' || !Number.isFinite(n)) delete opt.value[k]
  else opt.value[k] = n
}

// ---- mood ----
const selects = computed(() => of(MOOD_SELECT_DOMAINS))
const scenes = computed(() => of(MOOD_ENTITY_DOMAINS))
const options = computed(() => {
  const e = props.card.entity ? hass.entities[props.card.entity] : undefined
  return Array.isArray(e?.attributes.options) ? (e.attributes.options as unknown[]).filter((o): o is string => typeof o === 'string').slice(0, MAX_MOOD_OPTIONS) : []
})
const shown = (o: string) => !opt.value.show || opt.value.show.includes(o)
function toggleShown(o: string) {
  const now = options.value.filter(shown)
  const next = now.includes(o) ? now.filter((x) => x !== o) : options.value.filter((x) => x === o || now.includes(x))
  if (next.length === options.value.length) delete opt.value.show
  else if (next.length) opt.value.show = next
}
function setLabel(o: string, v: string) {
  const labels = { ...(opt.value.labels ?? {}) }
  if (v.trim()) labels[o] = v.trim()
  else delete labels[o]
  if (Object.keys(labels).length) opt.value.labels = labels
  else delete opt.value.labels
}
</script>

<template>
  <template v-if="card.type === 'climate'">
    <label class="field">
      <span>{{ t('cs.thermostat') }}</span>
      <select class="input" :value="card.entity ?? ''" @change="setEntity(($event.target as HTMLSelectElement).value)">
        <option value="">{{ t('cs.no_thermostat') }}</option>
        <option v-for="e in thermostats" :key="e.entity_id" :value="e.entity_id">{{ entityName(e) }}</option>
      </select>
    </label>
    <fieldset class="field">
      <legend>{{ t('cs.climate_sensors', { max: MAX_CLIMATE_SENSORS }) }}</legend>
      <label v-for="e in sensors" :key="e.entity_id" class="check">
        <input type="checkbox" :checked="(card.entities ?? []).includes(e.entity_id)" @change="toggle(e.entity_id, MAX_CLIMATE_SENSORS)" />
        {{ entityName(e) }} <small>{{ e.entity_id }}</small>
      </label>
      <p v-if="!sensors.length" class="hint">{{ t('cs.no_climate_sensors') }}</p>
    </fieldset>
    <div class="row3">
      <label class="field">
        <span>{{ t('cs.combine') }}</span>
        <select v-model="opt.combine" class="input">
          <option :value="undefined">{{ t('cs.combine_average') }}</option>
          <option value="first">{{ t('cs.combine_first') }}</option>
        </select>
      </label>
      <label class="field"><span>{{ t('cs.comfort_low') }}</span><input class="input" type="number" step="0.5" :value="opt.comfort_low ?? ''" @change="setNumber('comfort_low', ($event.target as HTMLInputElement).value)" /></label>
      <label class="field"><span>{{ t('cs.comfort_high') }}</span><input class="input" type="number" step="0.5" :value="opt.comfort_high ?? ''" @change="setNumber('comfort_high', ($event.target as HTMLInputElement).value)" /></label>
    </div>
  </template>

  <template v-if="card.type === 'mood'">
    <label class="field">
      <span>{{ t('cs.mood_select') }}</span>
      <select class="input" :value="card.entity ?? ''" @change="setEntity(($event.target as HTMLSelectElement).value)">
        <option value="">{{ t('cs.mood_scenes') }}</option>
        <option v-for="e in selects" :key="e.entity_id" :value="e.entity_id">{{ entityName(e) }}</option>
      </select>
    </label>
    <fieldset v-if="card.entity" class="field">
      <legend>{{ t('cs.mood_options') }}</legend>
      <div v-for="o in options" :key="o" class="opt">
        <input type="checkbox" :checked="shown(o)" :aria-label="t('cs.mood_show', { option: o })" @change="toggleShown(o)" />
        <input class="input" :value="opt.labels?.[o] ?? ''" :placeholder="optionLabel(o)" :maxlength="MAX_MOOD_LABEL_LEN" :aria-label="t('cs.mood_label', { option: o })" @change="setLabel(o, ($event.target as HTMLInputElement).value)" />
      </div>
    </fieldset>
    <fieldset v-else class="field">
      <legend>{{ t('cs.mood_pick', { max: MAX_MOOD_OPTIONS }) }}</legend>
      <label v-for="e in scenes" :key="e.entity_id" class="check">
        <input type="checkbox" :checked="(card.entities ?? []).includes(e.entity_id)" @change="toggle(e.entity_id, MAX_MOOD_OPTIONS)" />
        {{ entityName(e) }} <small>{{ e.entity_id }}</small>
      </label>
    </fieldset>
  </template>
</template>

<style scoped>
.field {
  display: grid;
  gap: 6px;
}
label.field > span {
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
fieldset {
  border: 0;
  padding: 0;
  margin: 0;
  display: grid;
  gap: 6px;
  max-height: 220px;
  overflow-y: auto;
}
legend {
  margin-bottom: 6px;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.check {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: var(--t-s);
}
.check small {
  color: var(--ink-muted);
}
.opt {
  display: flex;
  align-items: center;
  gap: 8px;
}
.row3 {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
@media (max-width: 520px) {
  .row3 {
    grid-template-columns: 1fr;
  }
}
</style>
