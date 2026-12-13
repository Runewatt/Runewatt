<script setup lang="ts">
import { computed } from 'vue'
import { t } from '@/i18n'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useUi } from '@/stores/ui'
import { domainOf, entityName, iconFor, isActive, stateLabel } from '@/utils/entity'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const ui = useUi()
const name = computed(() => entityName(props.entity, props.areaName))
const extra = computed(() => {
  if (domainOf(props.entity.entity_id) === 'weather' && typeof props.entity.attributes.temperature === 'number') {
    return `${props.entity.attributes.temperature}${props.entity.attributes.temperature_unit ?? '°'}`
  }
  return null
})
</script>

<template>
  <article class="tile generic" :class="{ active: isActive(entity) }">
    <button class="tile-main" type="button" @click="ui.openEntity(entity.entity_id)">
      <span class="tile-icon"><Icon :name="iconFor(entity)" :size="22" /></span>
      <span class="tile-text">
        <span v-if="extra" class="tile-reading">{{ extra }}</span>
        <span class="tile-name">{{ name }}</span>
        <span class="tile-state">{{ stateLabel(entity) }}</span>
      </span>
      <span class="visually-hidden">, {{ t('dt.hint_details') }}</span>
    </button>
  </article>
</template>
