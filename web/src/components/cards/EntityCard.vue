<script setup lang="ts">
import { computed, type Component } from 'vue'
import type { HassEntity } from '@/ha/types'
import { domainOf } from '@/utils/entity'
import LightTile from './LightTile.vue'
import SwitchTile from './SwitchTile.vue'
import SensorTile from './SensorTile.vue'
import BinarySensorTile from './BinarySensorTile.vue'
import ClimateCard from './ClimateCard.vue'
import CoverTile from './CoverTile.vue'
import MediaCard from './MediaCard.vue'
import LockTile from './LockTile.vue'
import GenericTile from './GenericTile.vue'
import CameraTile from './CameraTile.vue'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()

const BY_DOMAIN: Record<string, Component> = {
  light: LightTile,
  switch: SwitchTile,
  input_boolean: SwitchTile,
  fan: SwitchTile,
  sensor: SensorTile,
  binary_sensor: BinarySensorTile,
  climate: ClimateCard,
  cover: CoverTile,
  media_player: MediaCard,
  lock: LockTile,
  camera: CameraTile,
}

const comp = computed(() => BY_DOMAIN[domainOf(props.entity.entity_id)] ?? GenericTile)
</script>

<template>
  <component :is="comp" :entity="entity" :area-name="areaName" />
</template>
