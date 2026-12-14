<script setup lang="ts">
// A camera on the entities page: a snapshot that refreshes. Opening it plays the live video.
import { computed } from 'vue'
import type { HassEntity } from '@/ha/types'
import CameraPlayer from '../CameraPlayer.vue'
import { useUi } from '@/stores/ui'
import { entityName, stateLabel } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const ui = useUi()
const name = computed(() => entityName(props.entity, props.areaName))
</script>

<template>
  <article class="tile span-2 camera">
    <CameraPlayer class="view" :entity-id="entity.entity_id" fit="cover" />
    <button class="open" type="button" @click="ui.openEntity(entity.entity_id)">
      <span class="cap">{{ name }}<template v-if="entity.state === 'recording' || entity.state === 'streaming'"> · {{ stateLabel(entity) }}</template></span>
      <span class="visually-hidden">, {{ t('dt.hint_watch') }}</span>
    </button>
  </article>
</template>

<style scoped>
.camera {
  padding: 0;
  min-height: 180px;
  background: #000;
}
.view {
  position: absolute;
  inset: 0;
}
.open {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: flex-end;
  padding: 12px;
  text-align: left;
}
.open:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: -4px;
}
.cap {
  padding: 4px 10px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  color: var(--ink);
  font-weight: var(--weight-strong);
  font-size: var(--t-xs);
}
</style>
