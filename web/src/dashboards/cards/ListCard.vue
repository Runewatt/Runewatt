<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { t } from '@/i18n'
import { domainOf, entityName, isActive, stateLabel, stateWord } from '@/utils/entity'
import { TOGGLE_DOMAINS } from '../model'
import type { IconName } from '@/components/icons'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const rows = computed(() => {
  const all = (props.card.entities ?? []).map((id) => ({ id, e: hass.entities[id] }))
  // Like Lovelace's entity-filter: show only the rows that match, live.
  switch (props.card.options?.filter) {
    case 'active':
      return all.filter((r) => r.e && isActive(r.e))
    case 'inactive':
      return all.filter((r) => r.e && !isActive(r.e) && r.e.state !== 'unavailable')
    case 'unavailable':
      return all.filter((r) => !r.e || r.e.state === 'unavailable' || r.e.state === 'unknown')
    default:
      return all
  }
})
const ICON: Record<string, IconName> = { light: 'bulb', switch: 'power', fan: 'sparkle', sensor: 'gauge', binary_sensor: 'motion', lock: 'lock', cover: 'blinds', climate: 'thermostat', media_player: 'speaker' }

function toggle(id: string, on: boolean) {
  hass.callService(domainOf(id), 'toggle', undefined, { entity_id: id }, { optimistic: { entity_id: id, state: on ? 'off' : 'on' } }).catch(() => {})
}
</script>

<template>
  <div class="dcard list">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <ul>
      <li v-for="r in rows" :key="r.id">
        <span class="ic" :class="{ on: r.e?.state === 'on' }"><Icon :name="ICON[domainOf(r.id)] ?? 'dot'" :size="17" /></span>
        <button class="name" type="button" @click="ui.openEntity(r.id)">{{ r.e ? entityName(r.e) : r.id }}</button>
        <button
          v-if="r.e && TOGGLE_DOMAINS.includes(domainOf(r.id))"
          class="mini"
          :class="{ on: r.e.state === 'on' }"
          type="button"
          role="switch"
          :aria-checked="r.e.state === 'on'"
          :aria-label="`${entityName(r.e)}`"
          @click="toggle(r.id, r.e.state === 'on')"
        >
          <span></span>
        </button>
        <span v-else class="st">{{ r.e ? stateLabel(r.e) : stateWord('unavailable') }}</span>
      </li>
    </ul>
    <p v-if="!rows.length" class="empty">{{ card.options?.empty || t('cm.nothing') }}</p>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
ul {
  list-style: none;
  display: grid;
  gap: 2px;
}
li {
  display: grid;
  grid-template-columns: auto 1fr auto;
  align-items: center;
  gap: 10px;
  min-height: 40px;
}
.ic {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.ic.on {
  background: var(--state-light);
  color: #1b1405;
}
.name {
  text-align: left;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.empty {
  margin: auto 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
  text-align: center;
}
.st {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.mini {
  width: 38px;
  height: 22px;
  border-radius: var(--radius-pill);
  background: var(--surface-3);
  padding: 2px;
}
.mini span {
  display: block;
  width: 18px;
  height: 18px;
  border-radius: var(--radius-dot);
  background: var(--ink-muted);
  transition: transform calc(200ms * var(--motion-k, 1)) var(--ease-spring);
}
.mini.on {
  background: var(--on);
}
.mini.on span {
  transform: translateX(16px);
  background: var(--surface-solid);
}
</style>
