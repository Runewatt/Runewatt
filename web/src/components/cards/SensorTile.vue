<script setup lang="ts">
import { computed, toRef } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import Sparkline from '../Sparkline.vue'
import { useUi } from '@/stores/ui'
import { useNumericHistory } from '@/composables/useHistory'
import { entityName, formatNumber, iconFor, stateLabel, tileCode } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const ui = useUi()
const name = computed(() => entityName(props.entity, props.areaName))
const code = computed(() => tileCode(props.entity.entity_id))
const numeric = computed(() => props.entity.state.trim() !== '' && Number.isFinite(Number(props.entity.state)))
const unit = computed(() => (props.entity.attributes.unit_of_measurement as string | undefined) ?? '')
const { points } = useNumericHistory(toRef(props, 'entity'))

const tone = computed(() => {
  const dc = props.entity.attributes.device_class
  const v = Number(props.entity.state)
  if (dc === 'carbon_dioxide' && v > 1000) return 'var(--warn)'
  if (dc === 'temperature') return 'var(--state-heat)'
  if (dc === 'humidity') return 'var(--state-cool)'
  if (dc === 'power') return 'var(--on)'
  return 'var(--ink-muted)'
})
</script>

<template>
  <article class="tile sensor">
    <button class="tile-main" type="button" @click="ui.openEntity(entity.entity_id)">
      <span class="row">
        <Icon :name="iconFor(entity)" :size="18" class="ic" />
        <span class="tile-name"><span class="tile-tag" aria-hidden="true">{{ code }}</span> {{ name }}</span>
      </span>
      <span v-if="numeric" class="tile-reading">{{ formatNumber(Number(entity.state), unit) }}<small>{{ unit }}</small></span>
      <span v-else class="tile-reading word">{{ stateLabel(entity) }}</span>
      <span class="visually-hidden">, {{ t('dt.hint_history') }}</span>
    </button>
    <Sparkline class="spark" :points="points" :height="36" :color="tone" />
  </article>
</template>

<style scoped>
.sensor {
  min-height: 136px;
  padding-bottom: 0;
}
.row {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--ink-muted);
  width: 100%;
}
.row .tile-name {
  font-size: var(--t-s);
  /* Two lines, like other tiles: on a phone, one line cut "Dishwasher energy" and "Dishwasher
     power" down to the same "Dishwasher…". */
  -webkit-line-clamp: 2;
}
.ic {
  color: var(--ink-faint);
}
.spark {
  margin: auto -14px 0;
  pointer-events: none;
}
</style>
