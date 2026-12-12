<script setup lang="ts">
import { computed } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { domainOf, entityName, iconFor, stateLabel } from '@/utils/entity'
import { t } from '@/i18n'
import Icon from './Icon.vue'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass(), ui = useUi()
const group = computed(() => props.entity.attributes.mqtt_group === true)
const ids = computed(() => {
  const value = props.entity.attributes.entity_id
  return Array.isArray(value) ? [...new Set(value.filter((id): id is string => typeof id === 'string' && id !== props.entity.entity_id && domainOf(id) === domainOf(props.entity.entity_id)))] : []
})
const members = computed(() => ids.value.map((id) => hass.entities[id]).filter((entity): entity is HassEntity => !!entity))
const incomplete = computed(() => members.value.length !== ids.value.length || Number(props.entity.attributes.mqtt_group_unresolved) > 0)
const error = computed(() => typeof props.entity.attributes.mqtt_group_error === 'string' ? props.entity.attributes.mqtt_group_error : '')
</script>
<template>
  <section v-if="group" class="members" :aria-label="t('gr.members')">
    <h3>{{ t('gr.members') }}</h3>
    <p v-if="error" role="status">{{ error }}</p>
    <p v-else-if="incomplete" class="hint">{{ t('gr.incomplete') }}</p>
    <p v-else-if="!members.length" class="hint">{{ t('gr.empty') }}</p>
    <ul v-if="members.length">
      <li v-for="member in members" :key="member.entity_id">
        <button type="button" @click="ui.openEntity(member.entity_id)">
          <Icon :name="iconFor(member)" :size="18" />
          <span class="name">{{ entityName(member, hass.areaName(member.entity_id)) }}</span>
          <span class="status">{{ stateLabel(member) }}</span>
        </button>
      </li>
    </ul>
  </section>
</template>
<style scoped>
.members { min-width: 0; display: grid; gap: 10px; }
h3 { margin: 0; font-size: 13px; }
p { margin: 0; font-size: 12px; overflow-wrap: anywhere; }
.hint, .status { color: var(--ink-muted); }
ul { margin: 0; padding: 0; list-style: none; display: grid; gap: 4px; }
button { display: flex; align-items: center; gap: 10px; width: 100%; min-width: 0; padding: 10px; border: 0; border-radius: var(--radius-s); background: var(--surface); color: inherit; text-align: left; cursor: pointer; }
button:hover { background: var(--surface-2); }
.name { min-width: 0; flex: 1; overflow-wrap: anywhere; }
.status { max-width: 40%; font-size: 12px; overflow-wrap: anywhere; }
</style>
