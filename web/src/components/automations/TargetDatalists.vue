<script setup lang="ts">
// Suggestions for the area, floor and label fields of an action's target (FieldSpec.datalist).
import { useHass } from '@/stores/hass'

const hass = useHass()
</script>

<template>
  <datalist id="runewatt-area-ids">
    <option v-for="a in hass.areas" :key="a.area_id" :value="a.area_id">{{ a.name }}</option>
  </datalist>
  <datalist id="runewatt-floor-ids">
    <option v-for="f in hass.floors" :key="f.floor_id" :value="f.floor_id">{{ f.name }}</option>
  </datalist>
  <datalist id="runewatt-label-ids">
    <option v-for="l in hass.labels" :key="l.label_id" :value="l.label_id">{{ l.name }}</option>
  </datalist>
</template>
