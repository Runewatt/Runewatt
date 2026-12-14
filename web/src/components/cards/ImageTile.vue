<script setup lang="ts">
import type { HassEntity } from '@/ha/types'
import ImageViewer from '../ImageViewer.vue'
import { entityName } from '@/utils/entity'
import { useUi } from '@/stores/ui'
defineProps<{ entity: HassEntity; areaName?: string }>()
const ui = useUi()
</script>
<template>
  <article class="tile span-2 image-tile">
    <button type="button" class="name" @click="ui.openEntity(entity.entity_id)">{{ entityName(entity, areaName) }}</button>
    <ImageViewer :entity="entity" />
  </article>
</template>
<style scoped>
.image-tile { display: grid; align-content: start; gap: 12px; min-width: 0; }
.name { text-align: left; font-weight: var(--weight-strong); overflow-wrap: anywhere; }
</style>
