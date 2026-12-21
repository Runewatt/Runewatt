<script setup lang="ts">
// The card editor's part for the picture cards (CardSheet.vue): a device card's drawing, and the
// sensors a power flow card reads. Unset, both choose for themselves (the drawing for the
// device; the power sensors found by their device class and names), and the editor says what
// they found.
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { domainOf, entityName } from '@/utils/entity'
import { t, type Key } from '@/i18n'
import { ART_KINDS, artFor } from '@/art/art'
import { findSensors } from '@/art/powerflow'
import type { Card } from './types'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const opt = computed(() => (props.card.options ??= {}))

// ---- device ----
const auto = computed(() => artFor(props.card.entity ? hass.entities[props.card.entity] : undefined))
function setArt(v: string) {
  if (v) opt.value.art = v
  else delete opt.value.art
}

// ---- power flow ----
const PARTS = ['solar', 'grid', 'battery', 'battery_level', 'home'] as const
type Part = (typeof PARTS)[number]
const sensors = computed(() => hass.entityList.filter((e) => domainOf(e.entity_id) === 'sensor'))
const powerSensors = computed(() => sensors.value.filter((e) => e.attributes.device_class === 'power' || /^(m|k)?w$/i.test(String(e.attributes.unit_of_measurement ?? ''))))
const levelSensors = computed(() => sensors.value.filter((e) => e.attributes.device_class === 'battery'))
const found = computed(() => findSensors({}, hass.entityList))
const anySet = computed(() => PARTS.some((p) => !!opt.value[p]))
function nameOf(id?: string): string {
  const e = id ? hass.entities[id] : undefined
  return e ? entityName(e) : (id ?? '')
}
function setPart(p: Part, v: string) {
  if (v) opt.value[p] = v
  else delete opt.value[p]
}
function setFlag(k: 'invert_grid' | 'invert_battery', on: boolean) {
  if (on) opt.value[k] = true
  else delete opt.value[k]
}
</script>

<template>
  <label v-if="card.type === 'device'" class="field">
    <span>{{ t('devc.art') }}</span>
    <select class="input" :value="opt.art ?? ''" data-testid="device-art" @change="setArt(($event.target as HTMLSelectElement).value)">
      <option value="">{{ auto ? t('devc.art_auto', { name: t(`art.${auto}` as Key) }) : t('devc.art_none') }}</option>
      <option v-for="k in ART_KINDS" :key="k" :value="k">{{ t(`art.${k}` as Key) }}</option>
    </select>
  </label>

  <template v-if="card.type === 'power-flow'">
    <p class="hint">{{ anySet ? t('pf.hint_set') : t('pf.hint_auto') }}</p>
    <label v-for="p in PARTS" :key="p" class="field">
      <span>{{ t(`pf.field_${p}` as Key) }}</span>
      <select class="input" :value="opt[p] ?? ''" :data-testid="`flow-${p}`" @change="setPart(p, ($event.target as HTMLSelectElement).value)">
        <option value="">{{ !anySet && found[p] ? t('pf.auto_found', { name: nameOf(found[p]) }) : t('pf.none_set') }}</option>
        <option v-for="e in p === 'battery_level' ? levelSensors : powerSensors" :key="e.entity_id" :value="e.entity_id">{{ entityName(e) }}</option>
      </select>
    </label>
    <label class="check">
      <input type="checkbox" :checked="!!opt.invert_grid" @change="setFlag('invert_grid', ($event.target as HTMLInputElement).checked)" />
      <span>{{ t('pf.invert_grid') }}</span>
    </label>
    <label class="check">
      <input type="checkbox" :checked="!!opt.invert_battery" @change="setFlag('invert_battery', ($event.target as HTMLInputElement).checked)" />
      <span>{{ t('pf.invert_battery') }}</span>
    </label>
  </template>
</template>

<style scoped>
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.check {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-s);
}
</style>
